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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub download_url: String,
    pub notes: String,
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
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(found) = find_binary_recursive(&path, names) {
                    return Some(found);
                }
            } else if let Some(fname) = path.file_name().and_then(|n| n.to_str()) {
                if names.iter().any(|&t| fname.eq_ignore_ascii_case(t)) {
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
        "whisper" => ("whisper", vec!["faster-whisper-xxl.exe", "faster-whisper-xxl", "whisper-faster-xxl.exe", "whisper-faster-xxl"], "faster-whisper-xxl"),
        "llama" => ("llama", vec!["llama-server.exe", "llama-server"], "llama-server"),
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
    let has_ffmpeg = find_binary_recursive(&base.join("ffmpeg"), &["ffmpeg.exe", "ffmpeg"]).is_some() || exists_in_path("ffmpeg");
    let has_whisper = find_binary_recursive(&base.join("whisper"), &["faster-whisper-xxl.exe", "faster-whisper-xxl", "whisper-faster-xxl.exe", "whisper-faster-xxl"]).is_some() || exists_in_path("faster-whisper-xxl");
    let has_llama = find_binary_recursive(&base.join("llama"), &["llama-server.exe", "llama-server"]).is_some() || exists_in_path("llama-server");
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
    if !resp.status().is_success() {
        return Err(format!("เซิร์ฟเวอร์ตอบกลับสถานะผิดพลาด: {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(0);
    if let Some(parent) = dest.parent() { fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
    let mut file = File::create(dest).map_err(|e| e.to_string())?;
    let mut downloaded: u64 = 0;
    let mut last_emit: u64 = 0;
    let mut stream = resp.bytes_stream();

    let _ = app.emit("download-progress", DownloadProgress {
        target: target.to_string(), downloaded: 0, total, percent: 0.0, status: "downloading".into(),
    });

    while let Some(item) = stream.next().await {
        let chunk = item.map_err(|e| format!("การเชื่อมต่อขาดหาย: {}", e))?;
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        downloaded += chunk.len() as u64;
        if downloaded - last_emit >= 128 * 1024 || (total > 0 && downloaded >= total) {
            last_emit = downloaded;
            let percent = if total > 0 { (downloaded as f64 / total as f64) * 100.0 } else { 0.0 };
            let _ = app.emit("download-progress", DownloadProgress {
                target: target.to_string(), downloaded, total, percent, status: "downloading".into(),
            });
        }
    }
    let _ = file.flush();
    Ok(())
}

fn try_native_7z(archive_path: &Path, dest_dir: &Path) -> bool {
    let out_arg = format!("-o{}", dest_dir.to_string_lossy());
    let bins = ["7z", "7zz", "7za", r"C:\Program Files\7-Zip\7z.exe", r"C:\Program Files (x86)\7-Zip\7z.exe"];
    for bin in bins {
        if let Ok(st) = std::process::Command::new(bin)
            .arg("x").arg(archive_path).arg(&out_arg).arg("-y")
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .status()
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
        let file = File::open(archive_path).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        archive.extract(dest_dir).map_err(|e| e.to_string())?;
    } else if name.ends_with(".7z") {
        if !try_native_7z(archive_path, dest_dir) {
            sevenz_rust::decompress_file(archive_path, dest_dir)
                .map_err(|e| format!("แตกไฟล์ .7z ไม่สำเร็จ ({}) — บน Linux กรุณาลง p7zip-full ก่อนครับ", e))?;
        }
    } else {
        let st = std::process::Command::new("tar")
            .arg("-xf").arg(archive_path).arg("-C").arg(dest_dir)
            .status().map_err(|e| format!("แตกไฟล์ tar ไม่สำเร็จ: {}", e))?;
        if !st.success() { return Err("คำสั่ง tar แตกไฟล์ไม่สำเร็จ".into()); }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for bin in ["ffmpeg", "llama-server", "faster-whisper-xxl", "whisper-faster-xxl"] {
            if let Some(p) = find_b
