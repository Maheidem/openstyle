//! Prompts and catalogs from the Electron app. `tools/electron-db/export.mjs` writes `data.json`.

use serde::Deserialize;
use serde_json::{Map, Value};
use std::{collections::HashMap, sync::LazyLock};

#[derive(Deserialize)]
pub struct Data {
    pub prompts: Prompts,
    pub routing: Routing,
    pub language_labels: HashMap<String, String>,
    pub language_names: HashMap<String, String>,
    pub asr_models: Vec<AsrModel>,
    pub whisper_models: Vec<WhisperModel>,
    pub coreml_models: Vec<CoreMlModel>,
    pub llm_models: Vec<LlmModel>,
    pub retired_models: HashMap<String, String>,
    pub presets: Vec<Preset>,
    pub instruct_profiles: HashMap<String, Map<String, Value>>,
}

#[derive(Deserialize)]
pub struct Prompts {
    pub cleanup: String,
    pub polish: String,
    pub tone: String,
    pub custom_fallback: String,
    pub transcript_user: String,
    pub auto_language: String,
    pub destination_priority: String,
    pub tones: Tones,
    pub user_blocks: UserBlocks,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tones {
    pub personal: HashMap<String, String>,
    pub work: HashMap<String, String>,
    pub email: HashMap<String, String>,
    pub overall: HashMap<String, String>,
    pub discord_casual_overlay: String,
    pub email_structure: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserBlocks {
    pub personal_very_casual: String,
    pub personal_casual_discord: String,
    pub personal_casual_default: String,
    pub email: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Routing {
    pub email_app_names: Vec<String>,
    pub work_app_names: Vec<String>,
    pub personal_app_names: Vec<String>,
    pub email_patterns: Vec<String>,
    pub work_patterns: Vec<String>,
    pub personal_patterns: Vec<String>,
    pub discord_patterns: Vec<String>,
}

#[derive(Deserialize)]
pub struct AsrModel {
    pub id: String,
    pub hf_id: String,
    pub family: String,
}

#[derive(Deserialize)]
pub struct WhisperModel {
    pub id: String,
    pub file: String,
}

#[derive(Deserialize)]
pub struct CoreMlModel {
    pub id: String,
    pub backend: String,
    pub family: String,
    /// It finds the language by itself.
    pub auto_language: bool,
    /// It takes the terms of the person.
    pub vocabulary: bool,
    pub languages: Vec<String>,
}

#[derive(Deserialize)]
pub struct LlmModel {
    pub id: String,
    pub hf_id: String,
    pub context_tokens: u32,
}

/// Built-in values that a person can link to a model.
#[derive(Deserialize)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub params: Map<String, Value>,
}

pub static DATA: LazyLock<Data> =
    LazyLock::new(|| serde_json::from_str(include_str!("data.json")).expect("data.json"));
