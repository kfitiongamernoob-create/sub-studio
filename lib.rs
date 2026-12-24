mod presets;
mod pipeline;
mod exporter;
mod fonts;
mod engine_manager;

use presets::ModelPreset;

#[tauri::command]
async fn start_sub_and_translate(
    video_path: String,
    source_lang: String,
    whisper_args: Vec<String>,
    preset: ModelPreset,
) -> Result<serde_json::Value, String> {
    let result = pipeline::run_transcribe_and_translate(
        &video_path,
        &source_lang,
        whisper_args,
        &preset,
    )
    .await?;
    Ok(serde_json::json!({
        "raw_srt": result.raw_srt_path,
        "translated_srt": result.translated_srt_path,
        "total_words": result.total_words
    }))
}

#[tauri::command]
async fn export_video_manual(
    video_path: String,
    ass_subtitle_path: String,
    output_path: String,
    use_gpu: bool,
    encoder_preset: String,
) -> Result<String, String> {
    exporter::run_ffmpeg_export(
        &video_path,
        &ass_subtitle_path,
        &output_path,
        use_gpu,
        &encoder_preset,
    )
    .await
}

#[tauri::command]
fn list_system_fonts() -> Vec<String> {
    fonts::get_installed_fonts()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_shell::init())
        .invoke_handler(tauri::generate_handler![
            start_sub_and_translate,
            export_video_manual,
            list_system_fonts
        ])
        .run(tauri::generate_context!())
        .expect("error while running SubStudio");
}
