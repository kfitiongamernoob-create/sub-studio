mod presets; mod pipeline; mod exporter; mod fonts;
use presets::ModelPreset; use pipeline::SubtitleItem; use exporter::SubtitleStyle;
use std::path::PathBuf; use tauri::Manager;

#[tauri::command]
async fn start_sub_and_translate(video_path: String, source_lang: String, whisper_args: Vec<String>, preset: ModelPreset, translate: bool) -> Result<pipeline::PipelineResult, String> {
    pipeline::run_transcribe_and_translate(&video_path, &source_lang, whisper_args, &preset, translate).await
}

#[tauri::command]
async fn export_video_manual(video_path: String, subtitles: Vec<SubtitleItem>, output_path: String, use_gpu: bool, encoder_preset: String, style: SubtitleStyle) -> Result<String, String> {
    exporter::run_ffmpeg_export(&video_path, &subtitles, &output_path, use_gpu, &encoder_preset, &style).await
}

#[tauri::command]
fn list_system_fonts() -> Vec<String> { fonts::get_installed_fonts() }

#[tauri::command]
fn save_model_preset(app: tauri::AppHandle, preset: ModelPreset) -> Result<(), String> {
    let dir = app.path().app_config_dir().unwrap_or_else(|_| PathBuf::from(".")).join("presets");
    preset.save_to_disk(&dir)
}

#[tauri::command]
fn load_model_presets(app: tauri::AppHandle) -> Vec<ModelPreset> {
    let dir = app.path().app_config_dir().unwrap_or_else(|_| PathBuf::from(".")).join("presets");
    ModelPreset::load_all(&dir)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_shell::init())
        .invoke_handler(tauri::generate_handler![start_sub_and_translate, export_video_manual, list_system_fonts, save_model_preset, load_model_presets])
        .run(tauri::generate_context!()).expect("error running SubStudio");
}