use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TranslationMode { Fast, DeepThink }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelPreset {
    pub preset_name: String, pub engine_type: String, pub model_path: String,
    pub api_url: String, pub api_key: String, pub api_model: String,
    pub gpu_layers: i32, pub context_length: u32, pub flash_attention: bool,
    pub kv_cache_type: String, pub batch_size: u32, pub cpu_threads: u32,
    pub temperature: f32, pub top_p: f32, pub top_k: u32, pub min_p: f32,
    pub repeat_penalty: f32, pub mode: TranslationMode, pub system_prompt: String,
}

impl ModelPreset {
    pub fn to_llama_server_args(&self, port: u16) -> Vec<String> {
        let mut args = vec![
            "-m".into(), self.model_path.clone(), "--port".into(), port.to_string(),
            "-ngl".into(), self.gpu_layers.to_string(), "-c".into(), self.context_length.to_string(),
            "-b".into(), self.batch_size.to_string(), "-t".into(), self.cpu_threads.to_string(),
            "-ctk".into(), self.kv_cache_type.clone(), "-ctv".into(), self.kv_cache_type.clone(),
        ];
        if self.flash_attention { args.push("-fa".into()); }
        args
    }
    pub fn save_to_disk(&self, dir: &PathBuf) -> Result<(), String> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let name = self.preset_name.replace(['/', '\\', ':'], "_");
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(dir.join(format!("{}.json", name)), json).map_err(|e| e.to_string())
    }
    pub fn load_all(dir: &PathBuf) -> Vec<ModelPreset> {
        let mut list = Vec::new();
        if let Ok(entries) = fs::read_dir(dir) {
            for e in entries.flatten() {
                if let Ok(c) = fs::read_to_string(e.path()) {
                    if let Ok(p) = serde_json::from_str::<ModelPreset>(&c) { list.push(p); }
                }
            }
        }
        list
    }
}