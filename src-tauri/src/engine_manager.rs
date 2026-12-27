use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

const APP_VERSION: &str = "0.5.4";
const GITHUB_REPO: &str = "kfitiongamernoob-create/sub-studio";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineStatus {
    pub ffmpeg: bool, pub whisper: bool, pub llama: bool,
    pub engines_dir: String, pub models_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub target: String, pub downloaded: u64, pub total: u64,
    pub percent: f64, pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String, pub latest_version: String,
    pub has_update: bool, pub download_url: String, pub notes: String,
}

pub fn engines_dir(app: &AppHandle) -> PathBuf {
    let dir = app.path().app_data_dir().unwrap_or_else(|_| PathBuf::from(".")).join("engines");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn models_dir(app: &AppHandle) -> PathBuf {
    let dir = app.path().app_data_dir().unwrap_or_else(|_| PathBuf::from(".")).join("models");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn find_binary_recursive(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    if !dir.exists() { return None; }
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_binary_recursive(&p, names) { return Some(found); }
        } else if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
            if names.iter().any(|&t| fname.eq_ignore_ascii_case(t)) { return Some(p); }
        }
    }
    None
}

fn exists_in_path(cmd: &str) -> bool {
    std::process::Command::new(cmd).arg("--version")
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .status().is_ok()
}

pub fn resolve_binary(app: &AppHandle, engine: &str) -> String {
    let base = engines_dir(app);
    let (sub, names, fallback): (&str, Vec<&str>, &str) = match engine {
        "ffmpeg" => ("ffmpeg", vec!["ffmpeg.exe", "ffmpeg"], "ffmpeg"),
        "whisper" => ("whisper", vec!["faster-whisper-xxl.exe", "faster-whisper-xxl", "whisper-faster-xxl.exe", "whisper-faster-xxl"], "faster-whisper-xxl"),
        "llama" => ("llama", vec!["llama-server.exe", "llama-server"], "llama-server"),
        _ => return engine.to_string(),
    };
    find_binary_recursive(&base.join(sub), &names)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| fallback.to_string())
}

pub fn get_status(app: &AppHandle) -> EngineStatus {
    let base = engines_dir(app);
    let mdir = models_dir(app);
    EngineStatus {
        ffmpeg: find_binary_recursive(&base.join("ffmpeg"), &["ffmpeg.exe", "ffmpeg"]).is_some() || exists_in_path("ffmpeg"),
        whisper: find_binary_recursive(&base.join("whisper"), &["faster-whisper-xxl.exe", "faster-whisper-xxl", "whisper-faster-xxl.exe", "whisper-faster-xxl"]).is_some() || exists_in_path("faster-whisper-xxl"),
        llama: find_binary_recursive(&base.join("llama"), &["llama-server.exe", "llama-server"]).is_some() || exists_in_path("llama-server"),
        engines_dir: base.to_string_lossy().to_string(),
        models_dir: mdir.to_string_lossy().to_string(),
    }
}

pub fn list_downloaded_models(app: &AppHandle) -> Vec<String> {
    let mut list = Vec::new();
    if let Ok(entries) = fs::read_dir(models_dir(app)) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("gguf")).unwrap_or(false) {
                list.push(p.to_string_lossy().to_string());
            }
        }
    }
    list.sort();
    list
}

async fn stream_download(app: &AppHandle, target: &str, url: &str, dest: &Path) -> Result<(), String> {
    let client = reqwest::Client::builder().user_agent("SubStudio/0.5.4").build().map_err(|e| e.to_string())?;
    let resp = client.get(url).send().await.map_err(|e| format!("ดาวน์โหลดไม่สำเร็จ: {}", e))?;
    if !resp.status().is_success() { return Err(format!("เซิร์ฟเวอร์ตอบกลับสถานะผิดพลาด: {}", resp.status())); }
    let total = resp.content_length().unwrap_or(0);
    if let Some(parent) = dest.parent() { fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
    let mut file = File::create(dest).map_err(|e| e.to_string())?;
    let (mut downloaded, mut last_emit) = (0u64, 0u64);
    let mut stream = resp.bytes_stream();
    let _ = app.emit("download-progress", DownloadProgress {
        target: target.into(), downloaded: 0, total, percent: 0.0, status: "downloading".into(),
    });
    while let Some(item) = stream.next().await {
        let chunk = item.map_err(|e| format!("การเชื่อมต่อขาดหาย: {}", e))?;
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        downloaded += chunk.len() as u64;
        if downloaded - last_emit >= 128 * 1024 || (total > 0 && downloaded >= total) {
            last_emit = downloaded;
            let percent = if total > 0 { (downloaded as f64 / total as f64) * 100.0 } else { 0.0 };
            let _ = app.emit("download-progress", DownloadProgress {
                target: target.into(), downloaded, total, percent, status: "downloading".into(),
            });
        }
    }
    let _ = file.flush();
    Ok(())
}

fn try_native_7z(archive_path: &Path, dest_dir: &Path) -> bool {
    let out_arg = format!("-o{}", dest_dir.to_string_lossy());
    for bin in ["7z", "7zz", "7za", r"C:\Program Files\7-Zip\7z.exe", r"C:\Program Files (x86)\7-Zip\7z.exe"] {
        if let Ok(st) = std::process::Command::new(bin).args(["x"]).arg(archive_path).arg(&out_arg).arg("-y")
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status()
        {
            if st.success() { return true; }
        }
    }
    false
}

fn extract_archive(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let name = archive_path.to_string_lossy().to_lowercase();
    if name.ends_with(".zip") {
        let mut archive = zip::ZipArchive::new(File::open(archive_path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        archive.extract(dest_dir).map_err(|e| e.to_string())?;
    } else if name.ends_with(".7z") {
        if !try_native_7z(archive_path, dest_dir) {
            sevenz_rust::decompress_file(archive_path, dest_dir)
                .map_err(|e| format!("แตกไฟล์ .7z ไม่สำเร็จ ({}) — บน Linux กรุณาลง p7zip-full ก่อนครับ", e))?;
        }
    } else {
        let st = std::process::Command::new("tar").arg("-xf").arg(archive_path).arg("-C").arg(dest_dir)
            .status().map_err(|e| format!("แตกไฟล์ tar ไม่สำเร็จ: {}", e))?;
        if !st.success() { return Err("คำสั่ง tar แตกไฟล์ไม่สำเร็จ".into()); }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for bin in ["ffmpeg", "llama-server", "faster-whisper-xxl", "whisper-faster-xxl"] {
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

fn is_archive_file(l: &str) -> bool {
    l.ends_with(".zip") || l.ends_with(".tar.gz") || l.ends_with(".tgz") || l.ends_with(".tar.xz") || l.ends_with(".7z")
}

async fn find_github_asset_candidates(api_url: &str, candidates: &[&[&str]]) -> Result<(String, String), String> {
    let client = reqwest::Client::builder().user_agent("SubStudio/0.5.4").build().map_err(|e| e.to_string())?;
    let json: serde_json::Value = client.get(api_url).send().await
        .map_err(|e| format!("เชื่อมต่อ GitHub ไม่สำเร็จ: {}", e))?
        .json().await.map_err(|e| format!("อ่านข้อมูล Release ไม่สำเร็จ: {}", e))?;
    let releases: Vec<&serde_json::Value> = if let Some(arr) = json.as_array() { arr.iter().collect() } else { vec![&json] };
    for keys in candidates {
        for rel in &releases {
            if let Some(assets) = rel["assets"].as_array() {
                for asset in assets {
                    if let (Some(name), Some(url)) = (asset["name"].as_str(), asset["browser_download_url"].as_str()) {
                        let l = name.to_lowercase();
                        if !is_archive_file(&l) || l.contains("cudart") || l.contains("arm64") || l.contains("aarch64") || l.contains("s390x") || l.contains("riscv") { continue; }
                        if keys.iter().all(|k| l.contains(&k.to_lowercase())) { return Ok((name.into(), url.into())); }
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
        "ffmpeg" => if is_win {
            ("ffmpeg.zip".into(), "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip".into(), "ffmpeg")
        } else {
            ("ffmpeg.tar.xz".into(), "https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz".into(), "ffmpeg")
        },
        "llama" => {
            let cands: Vec<&[&str]> = if is_win {
                vec![&["win", "vulkan", "x64"], &["win", "cuda", "x64"], &["win", "avx2", "x64"], &["win", "x64"]]
            } else {
                vec![&["ubuntu", "vulkan", "x64"], &["ubuntu", "vulkan", "x86_64"], &["ubuntu", "x64"], &["ubuntu", "x86_64"], &["linux", "vulkan", "x64"], &["linux", "x64"], &["linux", "x86_64"], &["ubuntu"]]
            };
            let (n, u) = find_github_asset_candidates("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=5", &cands).await?;
            (n, u, "llama")
        }
        "whisper" => {
            let cands: Vec<&[&str]> = if is_win { vec![&["faster-whisper-xxl", "windows"], &["faster-whisper-xxl", "win"]] } else { vec![&["faster-whisper-xxl", "linux"]] };
            let (n, u) = find_github_asset_candidates("https://api.github.com/repos/Purfview/whisper-standalone-win/releases", &cands).await?;
            (n, u, "whisper")
        }
        _ => return Err("ไม่รู้จักเครื่องมือที่ระบุ".into()),
    };
    let base = engines_dir(app);
    let (archive_path, dest_dir) = (base.join(&filename), base.join(sub));
    stream_download(app, engine, &url, &archive_path).await?;
    let _ = app.emit("download-progress", DownloadProgress { target: engine.into(), downloaded: 0, total: 0, percent: 100.0, status: "extracting".into() });
    let (a, d) = (archive_path.clone(), dest_dir.clone());
    tokio::task::spawn_blocking(move || extract_archive(&a, &d)).await.map_err(|e| format!("เกิดข้อผิดพลาดระหว่างแตกไฟล์: {}", e))??;
    let _ = fs::remove_file(&archive_path);
    let _ = app.emit("download-progress", DownloadProgress { target: engine.into(), downloaded: 0, total: 0, percent: 100.0, status: "done".into() });
    Ok(resolve_binary(app, engine))
}

pub async fn download_model_from_url(app: &AppHandle, url: &str) -> Result<String, String> {
    let clean_url = url.trim();
    if !clean_url.starts_with("http://") && !clean_url.starts_with("https://") {
        return Err("กรุณาวางลิงก์ที่ขึ้นต้นด้วย http:// หรือ https://".into());
    }
    let raw_name = clean_url.split('?').next().unwrap_or(clean_url).split('/').last().unwrap_or("downloaded_model.gguf");
    let filename = if raw_name.to_lowercase().ends_with(".gguf") { raw_name.into() } else { format!("{}.gguf", raw_name) };
    let dest = models_dir(app).join(&filename);
    stream_download(app, "model", clean_url, &dest).await?;
    let _ = app.emit("download-progress", DownloadProgress { target: "model".into(), downloaded: 0, total: 0, percent: 100.0, status: "done".into() });
    Ok(dest.to_string_lossy().to_string())
}

pub async fn check_app_update() -> Result<UpdateInfo, String> {
    let url = format!("https://api.github.com/repos/{}/releases/latest", GITHUB_REPO);
    let client = reqwest::Client::builder().user_agent("SubStudio/0.5.4").build().map_err(|e| e.to_string())?;
    let resp = client.get(&url).send().await.map_err(|e| format!("เช็กอัปเดตไม่สำเร็จ: {}", e))?;
    if !resp.status().is_success() { return Err("ยังไม่มีเวอร์ชันที่เผยแพร่ (Release) บน GitHub หรือ Repo ตั้งเป็น Private อยู่ครับ".into()); }
    let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let tag = json["tag_name"].as_str().unwrap_or("0.0.0").trim_start_matches('v').to_string();
    let notes = json["body"].as_str().unwrap_or("").to_string();
    let (is_win, is_appimage) = (cfg!(target_os = "windows"), std::env::var("APPIMAGE").is_ok());
    let (mut download_url, mut fallback_linux) = (String::new(), String::new());
    if let Some(assets) = json["assets"].as_array() {
        for a in assets {
            if let (Some(n), Some(u)) = (a["name"].as_str(), a["browser_download_url"].as_str()) {
                let l = n.to_lowercase();
                if is_win && l.ends_with(".exe") { download_url = u.into(); break; }
                else if !is_win {
                    if is_appimage && l.ends_with(".appimage") { download_url = u.into(); break; }
                    else if !is_appimage && l.ends_with(".deb") { download_url = u.into(); break; }
                    else if l.ends_with(".deb") || l.ends_with(".appimage") { fallback_linux = u.into(); }
                }
            }
        }
    }
    if download_url.is_empty() { download_url = fallback_linux; }
    Ok(UpdateInfo {
        current_version: APP_VERSION.into(), latest_version: tag.clone(),
        has_update: tag != APP_VERSION && !download_url.is_empty(), download_url, notes,
    })
}

pub async fn download_and_run_update(app: &AppHandle, url: &str) -> Result<String, String> {
    let fname = url.split('/').last().unwrap_or("SubStudio_Update");
    let dest = std::env::temp_dir().join(fname);
    stream_download(app, "update", url, &dest).await?;
    let _ = app.emit("download-progress", DownloadProgress { target: "update".into(), downloaded: 0, total: 0, percent: 100.0, status: "installing".into() });

    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new(&dest).spawn();
        let _ = app.emit("download-progress", DownloadProgress { target: "update".into(), downloaded: 0, total: 0, percent: 100.0, status: "restarting".into() });
        tokio::time::sleep(Duration::from_millis(500)).await;
        app.exit(0);
    }

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        let lower = fname.to_lowercase();
        if lower.ends_with(".appimage") {
            if let Ok(meta) = fs::metadata(&dest) {
                let mut perms = meta.permissions();
                perms.set_mode(0o755);
                let _ = fs::set_permissions(&dest, perms);
            }
            if let Ok(curr) = std::env::var("APPIMAGE") {
                let curr_path = PathBuf::from(&curr);
                let tmp_new = curr_path.with_extension("AppImage.new");
                if fs::copy(&dest, &tmp_new).is_ok() && fs::rename(&tmp_new, &curr_path).is_ok() {
                    let _ = fs::remove_file(&dest);
                    let _ = app.emit("download-progress", DownloadProgress { target: "update".into(), downloaded: 0, total: 0, percent: 100.0, status: "restarting".into() });
                    let _ = std::process::Command::new(&curr_path).spawn();
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    app.exit(0);
                }
            }
            let _ = std::process::Command::new(&dest).spawn();
            tokio::time::sleep(Duration::from_millis(500)).await;
            app.exit(0);
        } else if lower.ends_with(".deb") {
            let dest_c = dest.clone();
            let installed = tokio::task::spawn_blocking(move || {
                std::process::Command::new("pkexec").args(["dpkg", "-i"]).arg(&dest_c).status().map(|s| s.success()).unwrap_or(false)
            }).await.unwrap_or(false);
            if installed {
                let _ = fs::remove_file(&dest);
                let _ = app.emit("download-progress", DownloadProgress { target: "update".into(), downloaded: 0, total: 0, percent: 100.0, status: "restarting".into() });
                if let Ok(exe) = std::env::current_exe() { let _ = std::process::Command::new(exe).spawn(); }
                else { let _ = std::process::Command::new("sub-studio").spawn(); }
                tokio::time::sleep(Duration::from_millis(500)).await;
                app.exit(0);
            } else {
                let _ = std::process::Command::new("xdg-open").arg(&dest).spawn();
            }
        } else {
            let _ = std::process::Command::new("xdg-open").arg(&dest).spawn();
        }
    }
    Ok(dest.to_string_lossy().to_string())
}
// END OF FILE
