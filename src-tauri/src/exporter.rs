use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use tokio::process::Command;
use crate::pipeline::SubtitleItem;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleStyle { pub font_name: String, pub font_size: u32, pub font_color: String, pub outline_color: String }

pub async fn run_ffmpeg_export(
    ffmpeg_bin: &str, video_path: &str, subtitles: &[SubtitleItem], output_path: &str,
    use_gpu: bool, encoder_preset: &str, style: &SubtitleStyle
) -> Result<String, String> {
    let tmp = Path::new(output_path).with_extension("temp_export.srt");
    let mut srt = String::new();
    for s in subtitles { srt.push_str(&format!("{}\n{} --> {}\n{}\n\n", s.id, s.start, s.end, s.translated)); }
    fs::write(&tmp, srt).map_err(|e| e.to_string())?;
    let esc = tmp.to_string_lossy().replace('\\', "/").replace(':', "\\:");
    let vf = format!("subtitles='{}':force_style='FontName={},FontSize={}'", esc, style.font_name, style.font_size);
    let codec = if use_gpu { "h264_nvenc" } else { "libx264" };
    let st = Command::new(ffmpeg_bin).arg("-y").arg("-i").arg(video_path).arg("-vf").arg(&vf)
        .arg("-c:v").arg(codec).arg("-preset").arg(encoder_preset).arg("-c:a").arg("copy").arg(output_path)
        .status().await.map_err(|e| format!("ไม่พบ FFmpeg (กรุณากดติดตั้งเครื่องมือด้านบนก่อน): {}", e))?;
    let _ = fs::remove_file(&tmp);
    if st.success() { Ok(output_path.into()) } else { Err("FFmpeg Export ล้มเหลว (ลองสลับเป็นโหมด CPU)".into()) }
}