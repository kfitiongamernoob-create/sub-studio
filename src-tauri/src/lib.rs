mod presets;
mod pipeline;
mod exporter;
mod fonts;
mod engine_manager;

use exporter::SubtitleStyle;
use pipeline::SubtitleItem;
use presets::ModelPreset;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

#[tauri::command]
async fn start_sub_and_translate(
    app: AppHandle,
    video_path: String,
    source_lang: String,
    whisper_args: Vec<String>,
    preset: ModelPreset,
    translate: bool,
) -> Result<pipeline::PipelineResult, String> {
    let whisper_bin = engine_manager::resolve_binary(&app, "whisper");
    let llama_bin = engine_manager::resolve_binary(&app, "llama");
    pipeline::run_transcribe_and_translate(
        &app, &whisper_bin, &llama_bin, &video_path, &source_lang, whisper_args, &preset, translate,
    ).await
}

#[tauri::command]
async fn translate_selected_subtitles(
    app: AppHandle,
    subtitles: Vec<SubtitleItem>,
    selected_ids: Vec<usize>,
    preset: ModelPreset,
) -> Result<Vec<SubtitleItem>, String> {
    let llama_bin = engine_manager::resolve_binary(&app, "llama");
    pipeline::translate_subset(&app, &llama_bin, subtitles, selected_ids, &preset).await
}

#[tauri::command]
fn save_text_file(path: String, content: String) -> Result<(), String> {
    std::fs::write(&path, content).map_err(|e| format!("บันทึกไฟล์ไม่สำเร็จ: {}", e))
}

#[tauri::command]
fn read_text_file(path: String) -> Result<String, String> {
    std::fs::read_to_string(&path).map_err(|e| format!("อ่านไฟล์ไม่สำเร็จ: {}", e))
}

#[tauri::command]
fn cancel_pipeline() {
    pipeline::cancel_current_pipeline();
}

#[tauri::command]
async fn export_video_manual(
    app: AppHandle,
    video_path: String,
    subtitles: Vec<SubtitleItem>,
    output_path: String,
    use_gpu: bool,
    encoder_preset: String,
    style: SubtitleStyle,
) -> Result<String, String> {
    let ffmpeg_bin = engine_manager::resolve_binary(&app, "ffmpeg");
    exporter::run_ffmpeg_export(
        &app, &ffmpeg_bin, &video_path, &subtitles, &output_path, use_gpu, &encoder_preset, &style,
    ).await
}

#[tauri::command]
fn list_system_fonts() -> Vec<String> { fonts::get_installed_fonts() }

#[tauri::command]
fn check_engines_status(app: AppHandle) -> engine_manager::EngineStatus { engine_manager::get_status(&app) }

#[tauri::command]
async fn install_engine(app: AppHandle, engine: String) -> Result<String, String> { engine_manager::install_engine(&app, &engine).await }

#[tauri::command]
async fn download_model_from_url(app: AppHandle, url: String) -> Result<String, String> { engine_manager::download_model_from_url(&app, &url).await }

#[tauri::command]
fn list_local_models(app: AppHandle) -> Vec<String> { engine_manager::list_downloaded_models(&app) }

#[tauri::command]
async fn check_app_update() -> Result<engine_manager::UpdateInfo, String> { engine_manager::check_app_update().await }

#[tauri::command]
async fn download_and_run_update(app: AppHandle, url: String) -> Result<String, String> { engine_manager::download_and_run_update(&app, &url).await }

#[tauri::command]
fn save_model_preset(app: AppHandle, preset: ModelPreset) -> Result<(), String> {
    let dir = app.path().app_config_dir().unwrap_or_else(|_| PathBuf::from(".")).join("presets");
    preset.save_to_disk(&dir)
}

#[tauri::command]
fn load_model_presets(app: AppHandle) -> Vec<ModelPreset> {
    let dir = app.path().app_config_dir().unwrap_or_else(|_| PathBuf::from(".")).join("presets");
    ModelPreset::load_all(&dir)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_shell::init())
        .invoke_handler(tauri::generate_handler![
            start_sub_and_translate,
            translate_selected_subtitles,
            save_text_file,
            read_text_file,
            cancel_pipeline,
            export_video_manual,
            list_system_fonts,
            check_engines_status,
            install_engine,
            download_model_from_url,
            list_local_models,
            check_app_update,
            download_and_run_update,
            save_model_preset,
            load_model_presets
        ])
        .run(tauri::generate_context!())
        .expect("error running SubStudio");
}
