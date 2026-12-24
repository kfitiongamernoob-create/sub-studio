use crate::presets::ModelPreset;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use tokio::process::Command;
use tokio::time::{sleep, Duration};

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

pub async fn run_transcribe_and_translate(
    video_path: &str,
    source_lang: &str,
    whisper_args: Vec<String>,
    preset: &ModelPreset,
    translate: bool,
) -> Result<PipelineResult, String> {
    // ขั้นที่ 1: ถอดซับด้วย Faster-Whisper-XXL (GPU)
    let mut w = Command::new("faster-whisper-xxl")
        .arg(video_path)
        .arg("--model")
        .arg("large-v3")
        .arg("--language")
        .arg(source_lang)
        .arg("--output_format")
        .arg("srt")
        .args(&whisper_args)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("ไม่พบ faster-whisper-xxl: {}", e))?;

    let st = w.wait().await.map_err(|e| e.to_string())?;
    drop(w);
    if !st.success() {
        return Err("ถอดเสียงไม่สำเร็จ".into());
    }
    // รอให้ GPU คืน VRAM จาก Whisper ให้หมดสนิท
    sleep(Duration::from_millis(800)).await;

    // ขั้นที่ 2: อ่านและจัดรูปซับ SRT
    let srt_path = Path::new(video_path).with_extension("srt");
    let raw = fs::read_to_string(&srt_path)
        .map_err(|e| format!("อ่านไฟล์ SRT ไม่ได้: {}", e))?;
    let mut items = parse_srt(&raw);

    // ขั้นที่ 3: แปลภาษาตามลำดับ + คืน VRAM ทันทีเมื่อจบ
    if translate {
        if preset.engine_type == "local_gguf" && !preset.model_path.is_empty() {
            let port = 8089;
            let mut srv = Command::new("llama-server")
                .args(preset.to_llama_server_args(port))
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| format!("ไม่พบ llama-server: {}", e))?;

            sleep(Duration::from_secs(3)).await;
            let url = format!("http://127.0.0.1:{}/v1/chat/completions", port);
            let res = translate_api(&url, "", "local", &mut items, preset).await;

            // บังคับปิดโมเดลและเคลียร์ VRAM 100%
            let _ = srv.kill().await;
            let _ = srv.wait().await;
            drop(srv);
            sleep(Duration::from_millis(800)).await;
            res?;
        } else if preset.engine_type == "api" && !preset.api_url.is_empty() {
            translate_api(
                &preset.api_url,
                &preset.api_key,
                &preset.api_model,
                &mut items,
                preset,
            )
            .await?;
        }
    }

    let total_words = items
        .iter()
        .map(|i| i.translated.split_whitespace().count())
        .sum();

    Ok(PipelineResult {
        subtitles: items,
        total_words,
    })
}

fn parse_srt(content: &str) -> Vec<SubtitleItem> {
    let mut items = Vec::new();
    for block in content.replace("\r\n", "\n").split("\n\n") {
        let lines: Vec<&str> = block.lines().collect();
        if let [id_line, time_line, text_lines @ ..] = lines.as_slice() {
            if text_lines.is_empty() {
                continue;
            }
            let id = id_line.trim().parse().unwrap_or(items.len() + 1);
            let times: Vec<&str> = time_line.split("-->").collect();
            if let [start, end] = times.as_slice() {
                let text = text_lines.join("\n");
                items.push(SubtitleItem {
                    id,
                    start: start.trim().into(),
                    end: end.trim().into(),
                    original: text.clone(),
                    translated: text,
                });
            }
        }
    }
    items
}

async fn translate_api(
    url: &str,
    key: &str,
    model: &str,
    items: &mut [SubtitleItem],
    preset: &ModelPreset,
) -> Result<(), String> {
    let client = reqwest::Client::new();
    for item in items.iter_mut() {
        let body = serde_json::json!({
            "model": model,
            "temperature": preset.temperature,
            "top_p": preset.top_p,
            "messages": [
                { "role": "system", "content": preset.system_prompt },
                { "role": "user", "content": format!("แปลเป็นภาษาไทย (ตอบเฉพาะคำแปล): {}", item.original) }
            ]
        });
        let mut req = client.post(url).json(&body);
        if !key.is_empty() {
            req = req.bearer_auth(key);
        }
        if let Ok(resp) = req.send().await {
            if let Ok(j) = resp.json::<serde_json::Value>().await {
                if let Some(t) = j["choices"][0]["message"]["content"].as_str() {
                    item.translated = t.trim().into();
                }
            }
        }
    }
    Ok(())
}
