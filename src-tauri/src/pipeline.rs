use crate::presets::ModelPreset;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

static CANCEL_FLAG: AtomicBool = AtomicBool::new(false);
static ACTIVE_PID: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleItem {
    pub id: usize,
    pub start: String,
    pub end: String,
    pub original: String,
    pub translated: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineResult {
    pub subtitles: Vec<SubtitleItem>,
    pub total_words: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineProgress {
    pub percent: f64,
    pub stage: String,
    pub log: String,
}

fn emit_progress(app: &AppHandle, percent: f64, stage: &str, log: &str) {
    let _ = app.emit(
        "pipeline-progress",
        PipelineProgress {
            percent,
            stage: stage.to_string(),
            log: log.to_string(),
        },
    );
}

fn kill_pid(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

pub fn cancel_current_pipeline() {
    CANCEL_FLAG.store(true, Ordering::SeqCst);
    let pid = ACTIVE_PID.swap(0, Ordering::SeqCst);
    kill_pid(pid);
}

fn strip_think_tags(raw: &str) -> String {
    let mut s = raw.to_string();
    while let (Some(a), Some(b)) = (s.find("<think>"), s.find("</think>")) {
        if b > a {
            s.replace_range(a..b + 8, "");
        } else {
            break;
        }
    }
    s.trim().to_string()
}

fn parse_srt(content: &str) -> Vec<SubtitleItem> {
    let mut items = Vec::new();
    let normalized = content.replace("\r\n", "\n");
    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
        if lines.len() >= 3 {
            if let Some((start, end)) = lines.get(1).and_then(|s| s.split_once("-->")) {
                let text = lines[2..].join("\n");
                items.push(SubtitleItem {
                    id: items.len() + 1,
                    start: start.trim().to_string(),
                    end: end.trim().to_string(),
                    original: text.clone(),
                    translated: text,
                });
            }
        }
    }
    items
}

fn find_first_srt(dir: &Path) -> Option<PathBuf> {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(found) = find_first_srt(&p) {
                    return Some(found);
                }
            } else if p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("srt")).unwrap_or(false) {
                return Some(p);
            }
        }
    }
    None
}

async fn translate_google_free(client: &reqwest::Client, text: &str) -> Result<String, String> {
    let resp = client
        .get("https://translate.googleapis.com/translate_a/single")
        .query(&[
            ("client", "gtx"),
            ("sl", "auto"),
            ("tl", "th"),
            ("dt", "t"),
            ("q", text),
        ])
        .send()
        .await
        .map_err(|e| format!("เชื่อมต่อระบบแปลฟรีไม่ได้: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("ระบบแปลฟรีตอบกลับสถานะผิดพลาด: {}", resp.status()));
    }
    let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let mut out = String::new();
    if let Some(arr) = json[0].as_array() {
        for seg in arr {
            if let Some(part) = seg[0].as_str() {
                out.push_str(part);
            }
        }
    }
    if out.trim().is_empty() {
        Ok(text.to_string())
    } else {
        Ok(out.trim().to_string())
    }
}

pub async fn run_transcribe_and_translate(
    app: &AppHandle,
    whisper_bin: &str,
    llama_bin: &str,
    video_path: &str,
    source_lang: &str,
    whisper_args: Vec<String>,
    preset: &ModelPreset,
    translate: bool,
) -> Result<PipelineResult, String> {
    CANCEL_FLAG.store(false, Ordering::SeqCst);
    ACTIVE_PID.store(0, Ordering::SeqCst);

    let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    let out_dir = std::env::temp_dir().join(format!("substudio_srt_{}", ts));
    fs::create_dir_all(&out_dir).map_err(|e| format!("สร้างโฟลเดอร์ชั่วคราวไม่ได้: {}", e))?;

    emit_progress(app, 5.0, "ขั้นที่ 1/3: กำลังเตรียมถอดเสียงด้วย Whisper (GPU)...", "เริ่มต้น Faster-Whisper-XXL...");

    let w_bin = whisper_bin.to_string();
    let v_path = video_path.to_string();
    let lang = source_lang.to_string();
    let o_dir = out_dir.clone();
    let app_clone = app.clone();

    let status_res = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let mut cmd = Command::new(&w_bin);
        cmd.arg(&v_path)
            .args(["--model", "large-v3"])
            .args(["--language", &lang])
            .args(["--output_format", "srt"])
            .arg("--output_dir")
            .arg(&o_dir);
        for a in whisper_args {
            cmd.arg(a);
        }
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| format!("เรียกใช้ Whisper ไม่ได้: {}", e))?;
        ACTIVE_PID.store(child.id(), Ordering::SeqCst);

        let stderr_handle = child.stderr.take().map(|stderr| {
            let app_err = app_clone.clone();
            std::thread::spawn(move || {
                let mut last_err = String::new();
                for line in BufReader::new(stderr).lines().flatten() {
                    let t = line.trim();
                    if !t.is_empty() {
                        last_err = t.to_string();
                        emit_progress(&app_err, 25.0, "ขั้นที่ 1/3: กำลังถอดเสียง (GPU)...", t);
                    }
                }
                last_err
            })
        });

        let mut pct = 10.0_f64;
        if let Some(stdout) = child.stdout.take() {
            for line in BufReader::new(stdout).lines().flatten() {
                if CANCEL_FLAG.load(Ordering::SeqCst) {
                    let _ = child.kill();
                    return Err("ผู้ใช้ยกเลิกการทำงาน".into());
                }
                let t = line.trim();
                if !t.is_empty() {
                    if pct < 48.0 {
                        pct += 0.4;
                    }
                    emit_progress(&app_clone, pct, "ขั้นที่ 1/3: กำลังถอดเสียง (GPU)...", t);
                }
            }
        }

        let status = child.wait().map_err(|e| e.to_string())?;
        ACTIVE_PID.store(0, Ordering::SeqCst);
        let last_err = stderr_handle.and_then(|h| h.join().ok()).unwrap_or_default();

        if CANCEL_FLAG.load(Ordering::SeqCst) {
            return Err("ผู้ใช้ยกเลิกการทำงาน".into());
        }
        if !status.success() {
            return Err(format!("ถอดเสียงไม่สำเร็จ: {}", last_err));
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?;

    status_res?;

    emit_progress(app, 50.0, "ขั้นที่ 2/3: เคลียร์ VRAM และอ่านไฟล์ซับไตเติล...", "ถอดเสียงเสร็จสมบูรณ์ กำลังอ่านไฟล์ .srt");

    let srt_path = find_first_srt(&out_dir).ok_or_else(|| "ไม่พบไฟล์ .srt หลังถอดเสียงเสร็จ".to_string())?;
    let srt_content = fs::read_to_string(&srt_path).map_err(|e| format!("อ่านไฟล์ SRT ไม่ได้: {}", e))?;
    let _ = fs::remove_dir_all(&out_dir);

    let mut subtitles = parse_srt(&srt_content);
    let total_words: usize = subtitles.iter().map(|s| s.original.split_whitespace().count()).sum();

    if !translate || subtitles.is_empty() {
        emit_progress(app, 100.0, "เสร็จสมบูรณ์!", "พร้อมเข้าสู่หน้าแก้ไขซับไตเติล");
        return Ok(PipelineResult { subtitles, total_words });
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent("SubStudio/0.2.5")
        .build()
        .map_err(|e| e.to_string())?;

    // --- โหมดแปลปกติ (Google Translate ฟรี) ---
    if preset.engine_type == "normal" {
        emit_progress(app, 55.0, "ขั้นที่ 3/3: กำลังแปลภาษาด้วยโหมดแปลปกติ...", "เชื่อมต่อระบบแปลภาษาไทย...");
        let total = subtitles.len();
        for (idx, sub) in subtitles.iter_mut().enumerate() {
            if CANCEL_FLAG.load(Ordering::SeqCst) {
                return Err("ผู้ใช้ยกเลิกการทำงาน".into());
            }
            let pct = 55.0 + ((idx + 1) as f64 / total as f64) * 43.0;
            match translate_google_free(&client, &sub.original).await {
                Ok(th) => {
                    sub.translated = th.clone();
                    emit_progress(
                        app,
                        pct,
                        &format!("ขั้นที่ 3/3: กำลังแปลภาษา ({}/{})", idx + 1, total),
                        &format!("#{}: {} → {}", sub.id, sub.original, th),
                    );
                }
                Err(e) => {
                    emit_progress(app, pct, &format!("ขั้นที่ 3/3: กำลังแปลภาษา ({}/{})", idx + 1, total), &format!("#{} ผิดพลาด: {}", sub.id, e));
                }
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        emit_progress(app, 100.0, "เสร็จสมบูรณ์!", "กำลังเปิดหน้าแก้ไขซับไตเติล...");
        return Ok(PipelineResult { subtitles, total_words });
    }

    // --- โหมดโมเดลในเครื่อง (.gguf) หรือ API ---
    let mut llama_child_pid: u32 = 0;
    let endpoint = if preset.engine_type == "local_gguf" {
        if preset.model_path.trim().is_empty() {
            return Err("กรุณาเลือกไฟล์โมเดล .gguf ก่อนเริ่มแปล".into());
        }
        emit_progress(app, 56.0, "ขั้นที่ 3/3: กำลังโหลดโมเดล .gguf ขึ้น GPU...", &preset.model_path);

        let mut cmd = Command::new(llama_bin);
        if let Some(parent) = Path::new(llama_bin).parent() {
            cmd.current_dir(parent);
            #[cfg(target_os = "linux")]
            {
                let old_ld = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
                let new_ld = if old_ld.is_empty() {
                    parent.to_string_lossy().to_string()
                } else {
                    format!("{}:{}", parent.to_string_lossy(), old_ld)
                };
                cmd.env("LD_LIBRARY_PATH", new_ld);
            }
        }
        cmd.args([
            "-m", &preset.model_path,
            "--host", "127.0.0.1",
            "--port", "18080",
            "-ngl", &preset.gpu_layers.to_string(),
            "-c", &preset.context_length.to_string(),
            "-t", &preset.cpu_threads.to_string(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| format!("เปิด llama-server ไม่สำเร็จ: {}", e))?;
        llama_child_pid = child.id();
        ACTIVE_PID.store(llama_child_pid, Ordering::SeqCst);

        let last_llama_err = Arc::new(Mutex::new(String::new()));
        if let Some(stderr) = child.stderr.take() {
            let err_buf = Arc::clone(&last_llama_err);
            let app_err = app.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines().flatten() {
                    let t = line.trim();
                    if !t.is_empty() {
                        if let Ok(mut g) = err_buf.lock() {
                            *g = t.to_string();
                        }
                        if t.to_lowercase().contains("error") || t.contains("loaded") || t.contains("listening") {
                            emit_progress(&app_err, 58.0, "ขั้นที่ 3/3: กำลังโหลดโมเดล .gguf ขึ้น GPU...", t);
                        }
                    }
                }
            });
        }

        let mut ready = false;
        for _ in 0..120 {
            if CANCEL_FLAG.load(Ordering::SeqCst) {
                kill_pid(llama_child_pid);
                return Err("ผู้ใช้ยกเลิกการทำงาน".into());
            }
            if let Ok(Some(exit_st)) = child.try_wait() {
                let err_txt = last_llama_err.lock().map(|g| g.clone()).unwrap_or_default();
                return Err(format!("llama-server หยุดทำงานกลางคัน ({}): {}", exit_st, err_txt));
            }
            if let Ok(r) = client.get("http://127.0.0.1:18080/health").send().await {
                if r.status().is_success() {
                    ready = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if !ready {
            kill_pid(llama_child_pid);
            let err_txt = last_llama_err.lock().map(|g| g.clone()).unwrap_or_default();
            return Err(format!("llama-server โหลดโมเดลไม่ทันเวลา (60 วิ): {}", err_txt));
        }
        "http://127.0.0.1:18080/v1/chat/completions".to_string()
    } else {
        if preset.api_url.trim().is_empty() {
            return Err("กรุณากรอก API URL ก่อนเริ่มแปล".into());
        }
        preset.api_url.clone()
    };

    let total = subtitles.len();
    let mut consecutive_errors = 0usize;
    for (idx, sub) in subtitles.iter_mut().enumerate() {
        if CANCEL_FLAG.load(Ordering::SeqCst) {
            kill_pid(llama_child_pid);
            ACTIVE_PID.store(0, Ordering::SeqCst);
            return Err("ผู้ใช้ยกเลิกการทำงาน".into());
        }
        let pct = 60.0 + ((idx + 1) as f64 / total as f64) * 38.0;
        let body = serde_json::json!({
            "model": if preset.engine_type == "api" { &preset.api_model } else { "local" },
            "temperature": preset.temperature,
            "messages": [
                { "role": "system", "content": format!("{} ตอบเฉพาะคำแปลภาษาไทยสั้นๆ กระชับ ไม่ต้องอธิบายเพิ่ม", preset.system_prompt) },
                { "role": "user", "content": sub.original }
            ]
        });

        let mut req = client.post(&endpoint).json(&body);
        if preset.engine_type == "api" && !preset.api_key.trim().is_empty() {
            req = req.bearer_auth(preset.api_key.trim());
        }

        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                consecutive_errors = 0;
                if let Ok(json) = resp.json::<serde_json::Value>().await {
                    if let Some(txt) = json["choices"][0]["message"]["content"].as_str() {
                        let cleaned = strip_think_tags(txt);
                        if !cleaned.is_empty() {
                            sub.translated = cleaned;
                        }
                    }
                }
                emit_progress(
                    app,
                    pct,
                    &format!("ขั้นที่ 3/3: กำลังแปลภาษา ({}/{})", idx + 1, total),
                    &format!("#{}: {} → {}", sub.id, sub.original, sub.translated),
                );
            }
            Ok(resp) => {
                consecutive_errors += 1;
                let st = resp.status();
                emit_progress(app, pct, &format!("ขั้นที่ 3/3: กำลังแปลภาษา ({}/{})", idx + 1, total), &format!("#{} เซิร์ฟเวอร์ตอบกลับผิดพลาด: {}", sub.id, st));
                if consecutive_errors >= 3 {
                    kill_pid(llama_child_pid);
                    ACTIVE_PID.store(0, Ordering::SeqCst);
                    return Err(format!("แปลภาษาไม่สำเร็จ (สถานะ HTTP {})", st));
                }
            }
            Err(e) => {
                consecutive_errors += 1;
                emit_progress(app, pct, &format!("ขั้นที่ 3/3: กำลังแปลภาษา ({}/{})", idx + 1, total), &format!("#{} เชื่อมต่อไม่ได้: {}", sub.id, e));
                if consecutive_errors >= 3 {
                    kill_pid(llama_child_pid);
                    ACTIVE_PID.store(0, Ordering::SeqCst);
                    return Err(format!("เชื่อมต่อระบบแปลภาษาไม่ได้: {}", e));
                }
            }
        }
    }

    kill_pid(llama_child_pid);
    ACTIVE_PID.store(0, Ordering::SeqCst);
    emit_progress(app, 100.0, "เสร็จสมบูรณ์! เคลียร์ VRAM เรียบร้อย", "กำลังเปิดหน้าแก้ไขซับไตเติล...");

    Ok(PipelineResult { subtitles, total_words })
}
