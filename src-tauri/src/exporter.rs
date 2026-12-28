use crate::pipeline::SubtitleItem;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

fn default_outline_w() -> f32 { 2.5 }
fn default_shadow() -> f32 { 1.0 }
fn default_align() -> u8 { 2 }
fn default_margin_v() -> u32 { 45 }
fn default_margin_h() -> u32 { 80 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleStyle {
    pub font_name: String,
    pub font_size: u32,
    pub font_color: String,
    pub outline_color: String,
    #[serde(default)] pub bold: bool,
    #[serde(default)] pub italic: bool,
    #[serde(default = "default_outline_w")] pub outline_width: f32,
    #[serde(default = "default_shadow")] pub shadow: f32,
    #[serde(default)] pub bg_box: bool,
    #[serde(default = "default_align")] pub alignment: u8,
    #[serde(default = "default_margin_v")] pub margin_v: u32,
    #[serde(default = "default_margin_h")] pub margin_h: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportProgress {
    pub percent: f64,
    pub speed: String,
    pub status: String,
}

fn hex_to_ass_color(hex: &str, alpha_hex: &str) -> String {
    let clean = hex.trim_start_matches('#');
    if clean.len() == 6 {
        format!("&H{}{}{}{}", alpha_hex, &clean[4..6], &clean[2..4], &clean[0..2]).to_uppercase()
    } else {
        format!("&H{}FFFFFF", alpha_hex)
    }
}

fn srt_time_to_ass(t: &str) -> String {
    let norm = t.trim().replace(',', ".");
    let parts: Vec<&str> = norm.split(':').collect();
    if parts.len() == 3 {
        let h: u32 = parts.first().and_then(|v| v.parse().ok()).unwrap_or(0);
        let m = parts.get(1).copied().unwrap_or("00");
        let sec_raw = parts.get(2).copied().unwrap_or("00.00");
        let sec_parts: Vec<&str> = sec_raw.split('.').collect();
        let s = sec_parts.first().copied().unwrap_or("00");
        let ms = sec_parts.get(1).copied().unwrap_or("00");
        let cs = if ms.len() >= 2 { &ms[0..2] } else { "00" };
        format!("{}:{}:{}.{}", h, m, s, cs)
    } else {
        "0:00:00.00".to_string()
    }
}

fn build_ass_content(subtitles: &[SubtitleItem], style: &SubtitleStyle) -> String {
    let primary = hex_to_ass_color(&style.font_color, "00");
    let outline = hex_to_ass_color(&style.outline_color, "00");
    let back = if style.bg_box { "&H80000000" } else { "&H60000000" };
    let border_style = if style.bg_box { 3 } else { 1 };
    let bold_flag = if style.bold { -1 } else { 0 };
    let italic_flag = if style.italic { -1 } else { 0 };
    let scaled_size = (style.font_size as f32 * 1.6).round() as u32;

    let mut out = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\nWrapStyle: 0\nScaledBorderAndShadow: yes\n\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,{},{},{},&H000000FF,{},{},{},{},0,0,100,100,0,0,{},{:.1},{:.1},{},{},{},{},1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        style.font_name, scaled_size, primary, outline, back, bold_flag, italic_flag,
        border_style, style.outline_width, style.shadow, style.alignment,
        style.margin_h, style.margin_h, style.margin_v
    );
    for sub in subtitles {
        let start = srt_time_to_ass(&sub.start);
        let end = srt_time_to_ass(&sub.end);
        let text = sub.translated.replace('\r', "").replace('\n', "\\N");
        out.push_str(&format!("Dialogue: 0,{},{},Default,,0,0,0,,{}\n", start, end, text));
    }
    out
}

fn probe_duration_us(ffmpeg_bin: &str, video_path: &str) -> u64 {
    if let Ok(output) = Command::new(ffmpeg_bin).args(["-i", video_path]).output() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if let Some(pos) = stderr.find("Duration: ") {
            let slice = &stderr[pos + 10..];
            if let Some(end) = slice.find(',') {
                let parts: Vec<&str> = slice[..end].trim().split(':').collect();
                if parts.len() == 3 {
                    let h: f64 = parts.first().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                    let m: f64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0.0);
                    let s: f64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0.0);
                    return ((h * 3600.0 + m * 60.0 + s) * 1_000_000.0) as u64;
                }
            }
        }
    }
    0
}

fn map_preset<'a>(codec: &str, preset: &'a str) -> &'a str {
    if codec == "h264_nvenc" {
        match preset {
            "ultrafast" => "p1",
            "fast" => "p3",
            "medium" => "p5",
            "slow" => "p7",
            _ => "p3",
        }
    } else {
        preset
    }
}

fn run_ffmpeg_once(
    app: &AppHandle, ffmpeg_bin: &str, video_path: &str, ass_filter: &str,
    output_path: &str, codec: &str, encoder_preset: &str, total_us: u64,
) -> Result<(), String> {
    let preset_val = map_preset(codec, encoder_preset);
    let mut child = Command::new(ffmpeg_bin)
        .args([
            "-y", "-i", video_path,
            "-vf", ass_filter,
            "-c:v", codec,
            "-preset", preset_val,
            "-pix_fmt", "yuv420p",
            "-c:a", "aac", "-b:a", "192k",
            "-movflags", "+faststart",
            "-progress", "pipe:1", "-nostats",
            output_path,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("เรียกใช้ FFmpeg ไม่สำเร็จ: {}", e))?;

    let stderr_handle = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            let mut lines: Vec<String> = Vec::new();
            for l in BufReader::new(err).lines().flatten() {
                let t = l.trim().to_string();
                if !t.is_empty() { lines.push(t); }
                if lines.len() > 6 { lines.remove(0); }
            }
            lines.join(" | ")
        })
    });

    let mut last_speed = String::from("1.0x");
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().flatten() {
            if let Some(spd) = line.strip_prefix("speed=") {
                last_speed = spd.trim().to_string();
            } else if let Some(us_str) = line.strip_prefix("out_time_us=") {
                if let Ok(us) = us_str.trim().parse::<u64>() {
                    let pct = if total_us > 0 { ((us as f64 / total_us as f64) * 100.0).min(99.5) } else { 0.0 };
                    let _ = app.emit("export-progress", ExportProgress {
                        percent: pct, speed: last_speed.clone(), status: format!("กำลัง Export ({})...", codec),
                    });
                }
            }
        }
    }

    let status = child.wait().map_err(|e| e.to_string())?;
    let err_tail = stderr_handle.and_then(|h| h.join().ok()).unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(format!("FFmpeg ({}) ผิดพลาด: {}", codec, err_tail))
    }
}

pub async fn run_ffmpeg_export(
    app: &AppHandle, ffmpeg_bin: &str, video_path: &str, subtitles: &[SubtitleItem],
    output_path: &str, use_gpu: bool, encoder_preset: &str, style: &SubtitleStyle,
) -> Result<String, String> {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    let ass_path = std::env::temp_dir().join(format!("substudio_exp_{}.ass", ts));
    fs::write(&ass_path, build_ass_content(subtitles, style))
        .map_err(|e| format!("สร้างไฟล์ซับ .ass ไม่ได้: {}", e))?;

    let escaped_ass = ass_path.to_string_lossy()
        .replace('\\', "/").replace(':', "\\:").replace('\'', "\\'");
    let ass_filter = format!("ass='{}'", escaped_ass);

    let (app_c, ff, vp, op, ep, af) = (
        app.clone(), ffmpeg_bin.to_string(), video_path.to_string(),
        output_path.to_string(), encoder_preset.to_string(), ass_filter,
    );

    let res = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let total_us = probe_duration_us(&ff, &vp);
        let _ = app_c.emit("export-progress", ExportProgress { percent: 1.0, speed: "-".into(), status: "กำลังเริ่ม Export...".into() });

        if use_gpu {
            if run_ffmpeg_once(&app_c, &ff, &vp, &af, &op, "h264_nvenc", &ep, total_us).is_ok() {
                return Ok(());
            }
            if ff != "ffmpeg" && run_ffmpeg_once(&app_c, "ffmpeg", &vp, &af, &op, "h264_nvenc", &ep, total_us).is_ok() {
                return Ok(());
            }
            let _ = app_c.emit("export-progress", ExportProgress { percent: 1.0, speed: "-".into(), status: "GPU ไม่รองรับ กำลังสลับไปใช้ CPU (libx264)...".into() });
        }

        match run_ffmpeg_once(&app_c, &ff, &vp, &af, &op, "libx264", &ep, total_us) {
            Ok(()) => Ok(()),
            Err(e1) => {
                if ff != "ffmpeg" {
                    run_ffmpeg_once(&app_c, "ffmpeg", &vp, &af, &op, "libx264", &ep, total_us).map_err(|_| e1)
                } else {
                    Err(e1)
                }
            }
        }
    }).await.map_err(|e| e.to_string())?;

    let _ = fs::remove_file(&ass_path);
    if let Err(e) = res {
        let _ = app.emit("export-progress", ExportProgress { percent: 0.0, speed: "Error".into(), status: e.clone() });
        return Err(e);
    }

    let _ = app.emit("export-progress", ExportProgress { percent: 100.0, speed: "เสร็จแล้ว".into(), status: "Export เสร็จสมบูรณ์!".into() });
    Ok(output_path.to_string())
}
// END OF FILE
