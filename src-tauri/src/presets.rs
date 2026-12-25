use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

fn default_true() -> bool { true }
fn default_gpu_layers() -> i32 { 37 }
fn default_ctx() -> u32 { 4096 }
fn default_kv() -> String { "q8_0".to_string() }
fn default_batch() -> u32 { 512 }
fn default_threads() -> u32 { 8 }
fn default_temp() -> f32 { 0.1 }
fn default_top_p() -> f32 { 0.95 }
fn default_top_k() -> i32 { 40 }
fn default_min_p() -> f32 { 0.05 }
fn default_rep() -> f32 { 1.1 }
fn default_mode() -> String { "DeepThink".to_string() }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelPreset {
    pub preset_name: String,
    pub engine_type: String,
    #[serde(default)]
    pub model_path: String,
    #[serde(default)]
    pub api_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub api_model: String,
    #[serde(default = "default_gpu_layers")]
    pub gpu_layers: i32,
    #[serde(default = "default_ctx")]
    pub context_length: u32,
    #[serde(default = "default_true")]
    pub flash_attention: bool,
    #[serde(default = "default_kv")]
    pub kv_cache_type: String,
    #[serde(default = "default_batch")]
    pub batch_size: u32,
    #[serde(default = "default_threads")]
    pub cpu_threads: u32,
    #[serde(default = "default_temp")]
    pub temperature: f32,
    #[serde(default = "default_top_p")]
    pub top_p: f32,
    #[serde(default = "default_top_k")]
    pub top_k: i32,
    #[serde(default = "default_min_p")]
    pub min_p: f32,
    #[serde(default = "default_rep")]
    pub repeat_penalty: f32,
    #[serde(default = "default_true")]
    pub enable_thinking: bool,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default)]
    pub system_prompt: String,
}

impl ModelPreset {
    pub fn save_to_disk(&self, dir: &Path) -> Result<(), String> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let safe_name: String = self
            .preset_name
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let file_name = if safe_name.is_empty() { "preset".to_string() } else { safe_name };
        let path = dir.join(format!("{}.json", file_name));
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, json).map_err(|e| e.to_string())
    }

    pub fn load_all(dir: &Path) -> Vec<ModelPreset> {
        let mut list = Vec::new();
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) == Some("json") {
                    if let Ok(raw) = fs::read_to_string(&p) {
                        if let Ok(preset) = serde_json::from_str::<ModelPreset>(&raw) {
                            list.push(preset);
                        }
                    }
                }
            }
        }
        list
    }
}
