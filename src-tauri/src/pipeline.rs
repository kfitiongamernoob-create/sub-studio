use crate::presets::ModelPreset;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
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

fn parse_srt(content: &str) -> Vec<SubtitleItem> {
    let mut items = Vec::new();
    let normalized = content.replace("\r\n", "\n");
    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
        if lines.len() >= 3 {
            let time_line = lines[1];
            if let Some((start, end)) = time_line.split_once("-->") {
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

fn find_first_srt(dir: &PathBuf) -> Option<PathBuf> {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("srt")).unwrap_or(false) {
                return Some(p);
            }
        }
    }
    None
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

    emit_progress(app, 5.0, "ขั้นที่ 1/3: กำลังเตรียมถอดเสียงด้วย Whisper (GPU)...", "กำลังเริ่มต้น Faster-Whisper-XXL...");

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

        let mut pct = 10.0_f64;
        if let Some(stdout) = child.stdout.take() {
            let reader = BufReader::new(stdout);
            for line in reader.lines().flatten() {
                if CANCEL_FLAG.load(Ordering::SeqCst) {
                    let _ = child.kill();
                    return Err("ผู้ใช้ยกเลิกการทำงาน".into());
                }
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    if pct < 48.0 {
                        pct += 0.4;
                    }
                    emit_progress(&app_clone, pct, "ขั้นที่ 1/3: กำลังถอดเสียง (GPU)...", trimmed);
                }
            }
        }

        let status = child.wait().map_err(|e| e.to_string())?;
        ACTIVE_PID.store(0, Ordering::SeqCst);

        if CANCEL_FLAG.load(Ordering::SeqCst) {
            return Err("ผู้ใช้ยกเลิกการทำงาน".into());
        }
        if !status.success() {
            return Err("ถอดเสียงไม่สำเร็จ (Whisper จบการทำงานผิดพลาด)".into());
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?;

    status_res?;

    emit_progress(app, 50.0, "ขั้นที่ 2/3: เคลียร์ VRAM และอ่านไฟล์ซับไตเติล...", "ถอดเสียงเสร็จสมบูรณ์ กำลังอ่านไฟล์ .srt");

    let srt_path = find_first_srt(&out_dir)
        .ok_or_else(|| "ไม่พบไฟล์ .srt หลังถอดเสียงเสร็จ".to_string())?;
    let srt_content = fs::read_to_string(&srt_path)
        .map_err(|e| format!("อ่านไฟล์ SRT ไม่ได้: {}", e))?;
    let _ = fs::remove_dir_all(&out_dir);

    let mut subtitles = parse_srt(&srt_content);
    let total_words: usize = subtitles.iter().map(|s| s.original.split_whitespace().count()).sum();

    if !translate || subtitles.is_empty() {
        emit_progress(app, 100.0, "เสร็จสมบูรณ์!", "พร้อมเข้าสู่หน้าแก้ไขซับไตเติล");
        return Ok(PipelineResult { subtitles, total_words });
    }

    // --- ขั้นที่ 3: แปลภาษา ---
    emit_progress(app, 55.0, "ขั้นที่ 3/3: กำลังเตรียมระบบแปลภาษา...", "กำลังเชื่อมต่อโมเดลแปลภาษา...");

    let mut llama_child_pid: u32 = 0;
    let endpoint = if preset.engine_type == "local_gguf" {
        if preset.model_path.trim().is_empty() {
            return Err("กรุณาเลือกไฟล์โมเดล .gguf ก่อนเริ่มแปล".into());
        }
        emit_progress(app, 58.0, "ขั้นที่ 3/3: กำลังโหลดโมเดล .gguf ขึ้น GPU...", &preset.model_path);
        let child = Command::new(llama_bin)
            .args([
                "-m", &preset.model_path,
                "--port", "18080",
                "-ngl", &preset.gpu_layers.to_string(),
                "-c", &preset.context_length.to_string(),
                "-t", &preset.cpu_threads.to_string(),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("เปิด llama-server ไม่สำเร็จ: {}", e))?;
        llama_child_pid = child.id();
        ACTIVE_PID.store(llama_child_pid, Ordering::SeqCst);

        // รอให้ llama-server พร้อมทำงาน
        let client = reqwest::Client::new();
        for _ in 0..30 {
            if CANCEL_FLAG.load(Ordering::SeqCst) {
                kill_pid(llama_child_pid);
                return Err("ผู้ใช้ยกเลิกการทำงาน".into());
            }
            if let Ok(r) = client.get("http://127.0.0.1:18080/health").send().await {
                if r.status().is_success() {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        "http://127.0.0.1:18080/v1/chat/completions".to_string()
    } else {
        preset.api_url.clone()
    };

    let client = reqwest::Client::new();
    let total = subtitles.len();
    for (idx, sub) in subtitles.iter_mut().enumerate() {
        if CANCEL_FLAG.load(Ordering::SeqCst) {
            kill_pid(llama_child_pid);
            ACTIVE_PID.store(0, Ordering::SeqCst);
            return Err("ผู้ใช้ยกเลิกการทำงาน".into());
        }
        let pct = 60.0 + ((idx + 1) as f64 / total as f64) * 38.0;
        emit_progress(
            app,
            pct,
            &format!("ขั้นที่ 3/3: กำลังแปลภาษา ({}/{})", idx + 1, total),
            &format!("#{}: {}", sub.id, sub.original),
        );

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

        if let Ok(resp) = req.send().await {
            if let Ok(json) = resp.json::<serde_json::Value>().await {
                if let Some(txt) = json["choices"][0]["message"]["content"].as_str() {
                    sub.translated = txt.trim().to_string();
                }
            }
        }
    }

    // เคลียร์ VRAM หลังแปลเสร็จ
    kill_pid(llama_child_pid);
    ACTIVE_PID.store(0, Ordering::SeqCst);

    emit_progress(app, 100.0, "เสร็จสมบูรณ์! เคลียร์ VRAM เรียบร้อย", "กำลังเปิดหน้าแก้ไขซับไตเติล...");
    Ok(PipelineResult { subtitles, total_words })
}
