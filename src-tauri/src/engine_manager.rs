use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineStatus {
    pub ffmpeg: bool,
    pub whisper: bool,
    pub llama: bool,
    pub engines_dir: String,
    pub models_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub target: String,
    pub downloaded: u64,
    pub total: u64,
    pub percent: f64,
    pub status: String,
}

pub fn engines_dir(app: &AppHandle) -> PathBuf {
    let dir = app
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("engines");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn models_dir(app: &AppHandle) -> PathBuf {
    let dir = app
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("models");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn find_binary_recursive(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    if !dir.exists() {
        return None;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(found) = find_binary_recursive(&path, names) {
                    return Some(found);
                }
            } else if let Some(fname) = path.file_name().and_then(|n| n.to_str()) {
                if names.iter().any(|&target| fname.eq_ignore_ascii_case(target)) {
                    return Some(path);
                }
            }
        }
    }
    None
}

fn exists_in_path(cmd: &str) -> bool {
    std::process::Command::new(cmd)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok()
}

pub fn resolve_binary(app: &AppHandle, engine: &str) -> String {
    let base = engines_dir(app);
    let (sub, names, fallback): (&str, Vec<&str>, &str) = match engine {
        "ffmpeg" => ("ffmpeg", vec!["ffmpeg.exe", "ffmpeg"], "ffmpeg"),
        "whisper" => (
            "whisper",
            vec!["faster-whisper-xxl.exe", "faster-whisper-xxl"],
            "faster-whisper-xxl",
        ),
        "llama" => (
            "llama",
            vec!["llama-server.exe", "llama-server"],
            "llama-server",
        ),
        _ => return engine.to_string(),
    };
    if let Some(found) = find_binary_recursive(&base.join(sub), &names) {
        return found.to_string_lossy().to_string();
    }
    fallback.to_string()
}

pub fn get_status(app: &AppHandle) -> EngineStatus {
    let base = engines_dir(app);
    let mdir = models_dir(app);
    let has_ffmpeg =
        find_binary_recursive(&base.join("ffmpeg"), &["ffmpeg.exe", "ffmpeg"]).is_some()
            || exists_in_path("ffmpeg");
    let has_whisper = find_binary_recursive(
        &base.join("whisper"),
        &["faster-whisper-xxl.exe", "faster-whisper-xxl"],
    )
    .is_some()
        || exists_in_path("faster-whisper-xxl");
    let has_llama = find_binary_recursive(
        &base.join("llama"),
        &["llama-server.exe", "llama-server"],
    )
    .is_some()
        || exists_in_path("llama-server");

    EngineStatus {
        ffmpeg: has_ffmpeg,
        whisper: has_whisper,
        llama: has_llama,
        engines_dir: base.to_string_lossy().to_string(),
        models_dir: mdir.to_string_lossy().to_string(),
    }
}

pub fn list_downloaded_models(app: &AppHandle) -> Vec<String> {
    let mut list = Vec::new();
    if let Ok(entries) = fs::read_dir(models_dir(app)) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("gguf"))
                .unwrap_or(false)
            {
                list.push(p.to_string_lossy().to_string());
            }
        }
    }
    list.sort();
    list
}

async fn stream_download(
    app: &AppHandle,
    target: &str,
    url: &str,
    dest: &Path,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .user_agent("SubStudio/0.2.1")
        .build()
        .map_err(|e| e.to_string())?;

    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("ดาวน์โหลดไม่สำเร็จ: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!("เซิร์ฟเวอร์ตอบกลับสถานะผิดพลาด: {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(0);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut file = File::create(dest).map_err(|e| e.to_string())?;
    let mut downloaded: u64 = 0;
    let mut last_emit: u64 = 0;
    let mut stream = resp.bytes_stream();

    while let Some(item) = stream.next().await {
        let chunk = item.map_err(|e| format!("การเชื่อมต่อขาดหาย: {}", e))?;
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        downloaded += chunk.len() as u64;
        if downloaded - last_emit >= 512 * 1024 || (total > 0 && downloaded >= total) {
            last_emit = downloaded;
            let percent = if total > 0 {
                (downloaded as f64 / total as f64) * 100.0
            } else {
                0.0
            };
            let _ = app.emit(
                "download-progress",
                DownloadProgress {
                    target: target.to_string(),
                    downloaded,
                    total,
                    percent,
                    status: "downloading".into(),
                },
            );
        }
    }
    Ok(())
}

fn try_native_7z(archive_path: &Path, dest_dir: &Path) -> bool {
    let out_arg = format!("-o{}", dest_dir.to_string_lossy());
    let bins = [
        "7z",
        "7zz",
        "7za",
        r"C:\Program Files\7-Zip\7z.exe",
        r"C:\Program Files (x86)\7-Zip\7z.exe",
    ];
    for bin in bins {
        if let Ok(st) = std::process::Command::new(bin)
            .arg("x")
            .arg(archive_path)
            .arg(&out_arg)
            .arg("-y")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            if st.success() {
                return true;
            }
        }
    }
    false
}

fn extract_archive(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let name = archive_path.to_string_lossy().to_lowercase();

    if name.ends_with(".zip") {
        let file = File::open(archive_path).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        archive.extract(dest_dir).map_err(|e| e.to_string())?;
    } else if name.ends_with(".7z") {
        // ลำดับ 1: ใช้ 7z ของระบบ (เร็วและรองรับไฟล์ใหญ่ทุกแบบ)
        if !try_native_7z(archive_path, dest_dir) {
            // ลำดับ 2: ลองใช้ tar (รองรับ .7z บน Windows 11 และบาง Linux)
            let tar_ok = std::process::Command::new("tar")
                .arg("-xf")
                .arg(archive_path)
                .arg("-C")
                .arg(dest_dir)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);

            // ลำดับ 3: ใช้ sevenz-rust เป็นตัวสำรองสุดท้าย
            if !tar_ok {
                sevenz_rust::decompress_file(archive_path, dest_dir).map_err(|e| {
                    format!(
                        "แตกไฟล์ .7z ไม่สำเร็จ ({}) — บน Linux แนะนำให้ลง p7zip-full ด้วยคำสั่ง: sudo apt install -y p7zip-full แล้วกดติดตั้งใหม่ครับ",
                        e
                    )
                })?;
            }
        }
    } else {
        // รองรับ .tar.gz, .tgz, .tar.xz, .tar
        let st = std::process::Command::new("tar")
            .arg("-xf")
            .arg(archive_path)
            .arg("-C")
            .arg(dest_dir)
            .status()
            .map_err(|e| format!("แตกไฟล์ tar ไม่สำเร็จ: {}", e))?;
        if !st.success() {
            return Err("คำสั่ง tar แตกไฟล์ไม่สำเร็จ".into());
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for bin in ["ffmpeg", "llama-server", "faster-whisper-xxl"] {
            if let Some(p) = find_binary_recursive(dest_dir, &[bin]) {
                if let Ok(meta) = fs::metadata(&p) {
                    let mut perms = meta.permissions();
                    perms.set_mode(0o755);
                    let _ = fs::set_permissions(&p, perms);
                }
            }
        }
    }
    Ok(())
}

async fn find_github_asset_candidates(
    api_url: &str,
    candidates: &[&[&str]],
) -> Result<(String, String), String> {
    let client = reqwest::Client::builder()
        .user_agent("SubStudio/0.2.1")
        .build()
        .map_err(|e| e.to_string())?;
    let json: serde_json::Value = client
        .get(api_url)
        .send()
        .await
        .map_err(|e| format!("เชื่อมต่อ GitHub ไม่สำเร็จ: {}", e))?
        .json()
        .await
        .map_err(|e| format!("อ่านข้อมูล Release ไม่สำเร็จ: {}", e))?;

    let releases: Vec<&serde_json::Value> = if let Some(arr) = json.as_array() {
        arr.iter().collect()
    } else {
        vec![&json]
    };

    for keys in candidates {
        for rel in &releases {
            if let Some(assets) = rel["assets"].as_array() {
                for asset in assets {
                    if let (Some(name), Some(url)) =
                        (asset["name"].as_str(), asset["browser_download_url"].as_str())
                    {
                        let lower = name.to_lowercase();
                        if lower.ends_with(".sha256") || lower.contains("cudart") {
                            continue;
                        }
                        if keys.iter().all(|k| lower.contains(&k.to_lowercase())) {
                            return Ok((name.to_string(), url.to_string()));
                        }
                    }
                }
            }
        }
    }
    Err("ไม่พบไฟล์ดาวน์โหลดที่ตรงกับระบบปฏิบัติการนี้บน GitHub Releases".into())
}

pub async fn install_engine(app: &AppHandle, engine: &str) -> Result<String, String> {
    let is_win = cfg!(target_os = "windows");
    let (filename, url, sub) = match engine {
        "ffmpeg" => {
            if is_win {
                (
                    "ffmpeg.zip".to_string(),
                    "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip".to_string(),
                    "ffmpeg",
                )
            } else {
                (
                    "ffmpeg.tar.xz".to_string(),
                    "https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz"
                        .to_string(),
                    "ffmpeg",
                )
            }
        }
        "llama" => {
            let candidates: Vec<&[&str]> = if is_win {
                vec![
                    &["win", "vulkan", "x64", ".zip"],
                    &["win", "cuda", "x64", ".zip"],
                    &["win", "x64", ".zip"],
                ]
            } else {
                vec![
                    &["ubuntu", "vulkan", "x64", ".tar.gz"],
                    &["ubuntu", "x64", ".tar.gz"],
                    &["ubuntu", "vulkan", "x64", ".zip"],
                    &["ubuntu", "x64", ".zip"],
                ]
            };
            let (n, u) = find_github_asset_candidates(
                "https://api.github.com/repos/ggml-org/llama.cpp/releases/latest",
                &candidates,
            )
            .await?;
            (n, u, "llama")
        }
        "whisper" => {
            let candidates: Vec<&[&str]> = if is_win {
                vec![
                    &["faster-whisper-xxl", "windows", ".7z"],
                    &["faster-whisper-xxl", "win", ".7z"],
                ]
            } else {
                vec![
                    &["faster-whisper-xxl", "linux", ".7z"],
                    &["faster-whisper-xxl", "linux", ".tar"],
                ]
            };
            let (n, u) = find_github_asset_candidates(
                "https://api.github.com/repos/Purfview/whisper-standalone-win/releases",
                &candidates,
            )
            .await?;
            (n, u, "whisper")
        }
        _ => return Err("ไม่รู้จักเครื่องมือที่ระบุ".into()),
    };

    let base = engines_dir(app);
    let archive_path = base.join(&filename);
    let dest_dir = base.join(sub);

    stream_download(app, engine, &url, &archive_path).await?;
    let _ = app.emit(
        "download-progress",
        DownloadProgress {
            target: engine.into(),
            downloaded: 0,
            total: 0,
            percent: 100.0,
            status: "extracting".into(),
        },
    );

    let archive_clone = archive_path.clone();
    let dest_clone = dest_dir.clone();
    tokio::task::spawn_blocking(move || extract_archive(&archive_clone, &dest_clone))
        .await
        .map_err(|e| format!("เกิดข้อผิดพลาดระหว่างแตกไฟล์: {}", e))??;

    let _ = fs::remove_file(&archive_path);
    let _ = app.emit(
        "download-progress",
        DownloadProgress {
            target: engine.into(),
            downloaded: 0,
            total: 0,
            percent: 100.0,
            status: "done".into(),
        },
    );
    Ok(resolve_binary(app, engine))
}

pub async fn download_model_from_url(app: &AppHandle, url: &str) -> Result<String, String> {
    let clean_url = url.trim();
    if !clean_url.starts_with("http://") && !clean_url.starts_with("https://") {
        return Err("กรุณาวางลิงก์ที่ขึ้นต้นด้วย http:// หรือ https://".into());
    }
    let raw_name = clean_url
        .split('?')
        .next()
        .unwrap_or(clean_url)
        .split('/')
        .last()
        .unwrap_or("downloaded_model.gguf");
    let filename = if raw_name.to_lowercase().ends_with(".gguf") {
        raw_name.to_string()
    } else {
        format!(
            "{}.gguf",
            raw_name.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_")
        )
    };
    let dest = models_dir(app).join(&filename);
    stream_download(app, "model", clean_url, &dest).await?;
    let _ = app.emit(
        "download-progress",
        DownloadProgress {
            target: "model".into(),
            downloaded: 0,
            total: 0,
            percent: 100.0,
            status: "done".into(),
        },
    );
    Ok(dest.to_string_lossy().to_string())
}
