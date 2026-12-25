use crate::presets::ModelPreset;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubsetProgress {
    pub percent: f64,
    pub current: usize,
    pub total: usize,
    pub stage: String,
    pub log: String,
}

fn emit_progress(app: &AppHandle, percent: f64, stage: &str, log: &str) {
    let _ = app.emit("pipeline-progress", PipelineProgress { percent, stage: stage.into(), log: log.into() });
}

fn emit_subset(app: &AppHandle, percent: f64, current: usize, total: usize, stage: &str, log: &str) {
    let _ = app.emit("subset-progress", SubsetProgress { percent, current, total, stage: stage.into(), log: log.into() });
}

fn kill_pid(pid: u32) {
    if pid == 0 { return; }
    #[cfg(target_os = "windows")]
    { let _ = Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status(); }
    #[cfg(not(target_os = "windows"))]
    { let _ = Command::new("kill").args(["-9", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status(); }
}

pub fn cancel_current_pipeline() {
    CANCEL_FLAG.store(true, Ordering::SeqCst);
    kill_pid(ACTIVE_PID.swap(0, Ordering::SeqCst));
}

fn strip_think_tags(raw: &str) -> String {
    let mut s = raw.to_string();
    while let (Some(a), Some(b)) = (s.find("<think>"), s.find("</think>")) {
        if b > a { s.replace_range(a..b + 8, ""); } else { break; }
    }
    s.trim().trim_matches('"').trim_matches('\'').to_string()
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
                if let Some(found) = find_first_srt(&p) { return Some(found); }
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
        .query(&[("client", "gtx"), ("sl", "auto"), ("tl", "th"), ("dt", "t"), ("q", text)])
        .send()
        .await
        .map_err(|e| format!("เชื่อมต่อระบบแปลฟรีไม่ได้: {}", e))?;
    if !resp.status().is_success() { return Err(format!("สถานะผิดพลาด: {}", resp.status())); }
    let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let mut out = String::new();
    if let Some(arr) = json[0].as_array() {
        for seg in arr {
            if let Some(part) = seg[0].as_str() { out.push_str(part); }
        }
    }
    Ok(if out.trim().is_empty() { text.to_string() } else { out.trim().to_string() })
}

async fn start_llama_if_needed(
    app: &AppHandle,
    client: &reqwest::Client,
    llama_bin: &str,
    preset: &ModelPreset,
    is_subset: bool,
    total_subset: usize,
) -> Result<(String, u32), String> {
    if preset.engine_type != "local_gguf" {
        if preset.api_url.trim().is_empty() { return Err("กรุณากรอก API URL ก่อนเริ่มแปล".into()); }
        return Ok((preset.api_url.clone(), 0));
    }
    if preset.model_path.trim().is_empty() { return Err("กรุณาเลือกไฟล์โมเดล .gguf ก่อนเริ่มแปล".into()); }

    kill_pid(ACTIVE_PID.swap(0, Ordering::SeqCst));
    tokio::time::sleep(Duration::from_millis(500)).await;

    if is_subset {
        emit_subset(app, 8.0, 0, total_subset, "กำลังโหลดโมเดล .gguf ขึ้น GPU...", &preset.model_path);
    } else {
        emit_progress(app, 56.0, "ขั้นที่ 3/3: กำลังโหลดโมเดล .gguf ขึ้น GPU...", &preset.model_path);
    }

    let mut cmd = Command::new(llama_bin);
    if let Some(parent) = Path::new(llama_bin).parent() {
        cmd.current_dir(parent);
        #[cfg(target_os = "linux")]
        {
            let old_ld = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
            let new_ld = if old_ld.is_empty() { parent.to_string_lossy().to_string() } else { format!("{}:{}", parent.to_string_lossy(), old_ld) };
            cmd.env("LD_LIBRARY_PATH", new_ld);
        }
    }
    cmd.args([
        "-m", &preset.model_path,
        "--host", "127.0.0.1",
        "--port", "18080",
        "-ngl", &preset.gpu_layers.to_string(),
        "-c", &preset.context_length.to_string(),
        "-b", &preset.batch_size.max(64).to_string(),
        "-t", &preset.cpu_threads.max(1).to_string(),
    ]);
    if preset.flash_attention && preset.kv_cache_type != "f16" {
        cmd.args(["-ctk", &preset.kv_cache_type, "-ctv", &preset.kv_cache_type]);
    }
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("เปิด llama-server ไม่สำเร็จ: {}", e))?;
    let pid = child.id();
    ACTIVE_PID.store(pid, Ordering::SeqCst);

    let last_err = Arc::new(Mutex::new(String::new()));
    if let Some(stderr) = child.stderr.take() {
        let err_buf = Arc::clone(&last_err);
        let app_err = app.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().flatten() {
                let t = line.trim();
                if !t.is_empty() {
                    if let Ok(mut g) = err_buf.lock() { *g = t.to_string(); }
                    if t.to_lowercase().contains("error") || t.contains("loaded") || t.contains("listening") {
                        if is_subset {
                            emit_subset(&app_err, 12.0, 0, total_subset, "กำลังโหลดโมเดล .gguf ขึ้น GPU...", t);
                        } else {
                            emit_progress(&app_err, 58.0, "ขั้นที่ 3/3: กำลังโหลดโมเดล .gguf ขึ้น GPU...", t);
                        }
                    }
                }
            }
        });
    }

    // รอได้สูงสุด 300 วินาที (5 นาที) พร้อมอัปเดตเวลาทุก 2 วินาที
    for tick in 0..600 {
        if CANCEL_FLAG.load(Ordering::SeqCst) { kill_pid(pid); return Err("ผู้ใช้ยกเลิกการทำงาน".into()); }
        if let Ok(Some(exit_st)) = child.try_wait() {
            let err_txt = last_err.lock().map(|g| g.clone()).unwrap_or_default();
            return Err(format!("llama-server หยุดทำงานกลางคัน ({}): {}", exit_st, err_txt));
        }
        if let Ok(r) = client.get("http://127.0.0.1:18080/health").send().await {
            if r.status().is_success() {
                return Ok(("http://127.0.0.1:18080/v1/chat/completions".into(), pid));
            }
        }
        if tick > 0 && tick % 4 == 0 {
            let sec = tick / 2;
            let msg = format!("กำลังโหลดโมเดลขึ้น GPU... ({} วิ)", sec);
            if is_subset {
                emit_subset(app, 15.0, 0, total_subset, &msg, "");
            } else {
                emit_progress(app, 58.0, &format!("ขั้นที่ 3/3: {}", msg), "");
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    kill_pid(pid);
    let err_txt = last_err.lock().map(|g| g.clone()).unwrap_or_default();
    Err(format!("llama-server โหลดโมเดลไม่ทันเวลา (เกิน 5 นาที): {}", err_txt))
}

pub async fn translate_subset(
    app: &AppHandle,
    llama_bin: &str,
    mut subtitles: Vec<SubtitleItem>,
    selected_ids: Vec<usize>,
    preset: &ModelPreset,
) -> Result<Vec<SubtitleItem>, String> {
    CANCEL_FLAG.store(false, Ordering::SeqCst);
    let target_set: HashSet<usize> = selected_ids.into_iter().collect();
    let total_sel = target_set.len();
    if total_sel == 0 { return Ok(subtitles); }

    emit_subset(app, 5.0, 0, total_sel, "กำลังเตรียมระบบแปล...", &format!("เลือกไว้ทั้งหมด {} ประโยค", total_sel));

    let client = reqwest::Client::builder().timeout(Duration::from_secs(120)).user_agent("SubStudio/0.5.0").build().map_err(|e| e.to_string())?;

    if preset.engine_type == "normal" {
        let mut done = 0usize;
        for sub in subtitles.iter_mut() {
            if !target_set.contains(&sub.id) { continue; }
            if CANCEL_FLAG.load(Ordering::SeqCst) { return Err("ผู้ใช้ยกเลิกการทำงาน".into()); }
            if let Ok(th) = translate_google_free(&client, &sub.original).await {
                sub.translated = th;
            }
            done += 1;
            let pct = 15.0 + (done as f64 / total_sel as f64) * 83.0;
            emit_subset(app, pct, done, total_sel, &format!("กำลังแปล ({}/{})", done, total_sel), &format!("#{}: {} → {}", sub.id, sub.original, sub.translated));
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        emit_subset(app, 100.0, total_sel, total_sel, "แปลเสร็จสมบูรณ์!", "อัปเดตข้อความซับเรียบร้อยแล้ว");
        return Ok(subtitles);
    }

    let (endpoint, llama_pid) = start_llama_if_needed(app, &client, llama_bin, preset, true, total_sel).await?;
    emit_subset(app, 20.0, 0, total_sel, "โมเดลพร้อมแล้ว กำลังเริ่มแปล...", "เชื่อมต่อสำเร็จ");

    let originals: Vec<String> = subtitles.iter().map(|s| s.original.clone()).collect();
    let total = subtitles.len();
    let mut done = 0usize;
    let mut consecutive_errors = 0usize;

    for (idx, sub) in subtitles.iter_mut().enumerate() {
        if !target_set.contains(&sub.id) { continue; }
        if CANCEL_FLAG.load(Ordering::SeqCst) {
            kill_pid(llama_pid); ACTIVE_PID.store(0, Ordering::SeqCst);
            return Err("ผู้ใช้ยกเลิกการทำงาน".into());
        }
        let prev_ctx = if idx > 0 { originals[idx - 1].as_str() } else { "(เริ่มต้นคลิป)" };
        let next_ctx = if idx + 1 < total { originals[idx + 1].as_str() } else { "(จบคลิป)" };
        let user_prompt = format!("บริบทก่อนหน้า: {}\n[แปลประโยคนี้]: {}\nบริบทถัดไป: {}", prev_ctx, sub.original, next_ctx);

        let body = serde_json::json!({
            "model": if preset.engine_type == "api" { &preset.api_model } else { "local" },
            "temperature": preset.temperature,
            "top_p": preset.top_p,
            "top_k": preset.top_k,
            "min_p": preset.min_p,
            "repeat_penalty": preset.repeat_penalty,
            "messages": [
                { "role": "system", "content": format!("{} แปลเฉพาะบรรทัด [แปลประโยคนี้] เป็นภาษาไทยที่ลื่นไหลเป็นธรรมชาติ ตอบเฉพาะคำแปลภาษาไทยเท่านั้น ห้ามอธิบายเพิ่ม ห้ามใส่คำว่า [แปลประโยคนี้]", preset.system_prompt) },
                { "role": "user", "content": user_prompt }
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
                        if !cleaned.is_empty() { sub.translated = cleaned; }
                    }
                }
                done += 1;
                let pct = 20.0 + (done as f64 / total_sel as f64) * 78.0;
                emit_subset(app, pct, done, total_sel, &format!("กำลังแปล ({}/{})", done, total_sel), &format!("#{}: {} → {}", sub.id, sub.original, sub.translated));
            }
            Ok(resp) => {
                consecutive_errors += 1;
                let st = resp.status();
                emit_subset(app, 20.0 + (done as f64 / total_sel as f64) * 78.0, done, total_sel, "พบข้อผิดพลาดชั่วคราว", &format!("#{} HTTP {}", sub.id, st));
                if consecutive_errors >= 3 {
                    kill_pid(llama_pid); ACTIVE_PID.store(0, Ordering::SeqCst);
                    return Err(format!("แปลภาษาไม่สำเร็จ (HTTP {})", st));
                }
            }
            Err(e) => {
                consecutive_errors += 1;
                emit_subset(app, 20.0 + (done as f64 / total_sel as f64) * 78.0, done, total_sel, "เชื่อมต่อไม่สำเร็จ", &format!("#{} {}", sub.id, e));
                if consecutive_errors >= 3 {
                    kill_pid(llama_pid); ACTIVE_PID.store(0, Ordering::SeqCst);
                    return Err(format!("เชื่อมต่อระบบแปลไม่ได้: {}", e));
                }
            }
        }
    }

    kill_pid(llama_pid);
    ACTIVE_PID.store(0, Ordering::SeqCst);
    emit_subset(app, 100.0, total_sel, total_sel, "แปลเสร็จสมบูรณ์! เคลียร์ VRAM เรียบร้อย", "อัปเดตข้อความซับทั้งหมดแล้ว");
    Ok(subtitles)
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
        cmd.arg(&v_path).args(["--model", "large-v3", "--language", &lang, "--output_format", "srt"]).arg("--output_dir").arg(&o_dir);
        for a in whisper_args { cmd.arg(a); }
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
                if CANCEL_FLAG.load(Ordering::SeqCst) { let _ = child.kill(); return Err("ผู้ใช้ยกเลิกการทำงาน".into()); }
                let t = line.trim();
                if !t.is_empty() {
                    if pct < 48.0 { pct += 0.4; }
                    emit_progress(&app_clone, pct, "ขั้นที่ 1/3: กำลังถอดเสียง (GPU)...", t);
                }
            }
        }

        let status = child.wait().map_err(|e| e.to_string())?;
        ACTIVE_PID.store(0, Ordering::SeqCst);
        let last_err = stderr_handle.and_then(|h| h.join().ok()).unwrap_or_default();

        if CANCEL_FLAG.load(Ordering::SeqCst) { return Err("ผู้ใช้ยกเลิกการทำงาน".into()); }
        if !status.success() { return Err(format!("ถอดเสียงไม่สำเร็จ: {}", last_err)); }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?;
    status_res?;

    emit_progress(app, 52.0, "ขั้นที่ 2/3: เคลียร์ VRAM และอ่านไฟล์ซับไตเติล...", "รอการ์ดจอคืนหน่วยความจำ VRAM 1.5 วินาที...");
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let srt_path = find_first_srt(&out_dir).ok_or_else(|| "ไม่พบไฟล์ .srt หลังถอดเสียงเสร็จ".to_string())?;
    let srt_content = fs::read_to_string(&srt_path).map_err(|e| format!("อ่านไฟล์ SRT ไม่ได้: {}", e))?;
    let _ = fs::remove_dir_all(&out_dir);

    let mut subtitles = parse_srt(&srt_content);
    let total_words: usize = subtitles.iter().map(|s| s.original.split_whitespace().count()).sum();

    if !translate || subtitles.is_empty() {
        emit_progress(app, 100.0, "เสร็จสมบูรณ์!", "พร้อมเข้าสู่หน้าแก้ไขซับไตเติล");
        return Ok(PipelineResult { subtitles, total_words });
    }

    let client = reqwest::Client::builder().timeout(Duration::from_secs(120)).user_agent("SubStudio/0.5.0").build().map_err(|e| e.to_string())?;

    if preset.engine_type == "normal" {
        emit_progress(app, 55.0, "ขั้นที่ 3/3: กำลังแปลภาษาด้วยโหมดแปลปกติ...", "เชื่อมต่อระบบแปลภาษาไทย...");
        let total = subtitles.len();
        for (idx, sub) in subtitles.iter_mut().enumerate() {
            if CANCEL_FLAG.load(Ordering::SeqCst) { return Err("ผู้ใช้ยกเลิกการทำงาน".into()); }
            let pct = 55.0 + ((idx + 1) as f64 / total as f64) * 43.0;
            if let Ok(th) = translate_google_free(&client, &sub.original).await {
                sub.translated = th.clone();
                emit_progress(app, pct, &format!("ขั้นที่ 3/3: กำลังแปลภาษา ({}/{})", idx + 1, total), &format!("#{}: {} → {}", sub.id, sub.original, th));
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        emit_progress(app, 100.0, "เสร็จสมบูรณ์!", "กำลังเปิดหน้าแก้ไขซับไตเติล...");
        return Ok(PipelineResult { subtitles, total_words });
    }

    let (endpoint, llama_pid) = start_llama_if_needed(app, &client, llama_bin, preset, false, 0).await?;
    let originals: Vec<String> = subtitles.iter().map(|s| s.original.clone()).collect();
    let total = subtitles.len();
    let mut consecutive_errors = 0usize;

    for (idx, sub) in subtitles.iter_mut().enumerate() {
        if CANCEL_FLAG.load(Ordering::SeqCst) {
            kill_pid(llama_pid); ACTIVE_PID.store(0, Ordering::SeqCst);
            return Err("ผู้ใช้ยกเลิกการทำงาน".into());
        }
        let pct = 60.0 + ((idx + 1) as f64 / total as f64) * 38.0;
        let prev_ctx = if idx > 0 { originals[idx - 1].as_str() } else { "(เริ่มต้นคลิป)" };
        let next_ctx = if idx + 1 < total { originals[idx + 1].as_str() } else { "(จบคลิป)" };
        let user_prompt = format!("บริบทก่อนหน้า: {}\n[แปลประโยคนี้]: {}\nบริบทถัดไป: {}", prev_ctx, sub.original, next_ctx);

        let body = serde_json::json!({
            "model": if preset.engine_type == "api" { &preset.api_model } else { "local" },
            "temperature": preset.temperature,
            "top_p": preset.top_p,
            "top_k": preset.top_k,
            "min_p": preset.min_p,
            "repeat_penalty": preset.repeat_penalty,
            "messages": [
                { "role": "system", "content": format!("{} แปลเฉพาะบรรทัด [แปลประโยคนี้] เป็นภาษาไทยที่ลื่นไหลเป็นธรรมชาติ ตอบเฉพาะคำแปลภาษาไทยเท่านั้น ห้ามอธิบายเพิ่ม ห้ามใส่คำว่า [แปลประโยคนี้]", preset.system_prompt) },
                { "role": "user", "content": user_prompt }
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
                        if !cleaned.is_empty() { sub.translated = cleaned; }
                    }
                }
                emit_progress(app, pct, &format!("ขั้นที่ 3/3: กำลังแปลภาษา ({}/{})", idx + 1, total), &format!("#{}: {} → {}", sub.id, sub.original, sub.translated));
            }
            Ok(resp) => {
                consecutive_errors += 1;
                let st = resp.status();
                emit_progress(app, pct, &format!("ขั้นที่ 3/3: กำลังแปลภาษา ({}/{})", idx + 1, total), &format!("#{} ผิดพลาด: HTTP {}", sub.id, st));
                if consecutive_errors >= 3 {
                    kill_pid(llama_pid); ACTIVE_PID.store(0, Ordering::SeqCst);
                    return Err(format!("แปลภาษาไม่สำเร็จ (HTTP {})", st));
                }
            }
            Err(e) => {
                consecutive_errors += 1;
                emit_progress(app, pct, &format!("ขั้นที่ 3/3: กำลังแปลภาษา ({}/{})", idx + 1, total), &format!("#{} เชื่อมต่อไม่ได้: {}", sub.id, e));
                if consecutive_errors >= 3 {
                    kill_pid(llama_pid); ACTIVE_PID.store(0, Ordering::SeqCst);
                    return Err(format!("เชื่อมต่อระบบแปลไม่ได้: {}", e));
                }
            }
        }
    }

    kill_pid(llama_pid);
    ACTIVE_PID.store(0, Ordering::SeqCst);
    emit_progress(app, 100.0, "เสร็จสมบูรณ์! เคลียร์ VRAM เรียบร้อย", "กำลังเปิดหน้าแก้ไขซับไตเติล...");
    Ok(PipelineResult { subtitles, total_words })
}
