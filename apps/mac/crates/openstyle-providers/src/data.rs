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
    /// Gives the time of each word of a text. Nobody chooses it, and it writes no text.
    pub aligner: AsrModel,
    pub cloud_models: Vec<CloudModel>,
    pub whisper_models: Vec<WhisperModel>,
    pub coreml_models: Vec<CoreMlModel>,
    pub llm_models: Vec<LlmModel>,
    pub embed_models: Vec<FindModel>,
    /// Nobody chooses it: Ask uses it when it is there.
    pub rerank_model: FindModel,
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
    /// The start of an own prompt: `low`, `medium` and `high`.
    pub presets: HashMap<String, String>,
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
    #[serde(flatten)]
    pub card: Card,
}

/// What a person reads about a local model.
#[derive(Clone, Deserialize)]
pub struct Card {
    pub name: String,
    pub size: u64,
    pub ram: Option<String>,
    pub speed: Option<String>,
    pub quality: Option<String>,
    /// Not in the list any more, but it can still be on the disk.
    pub legacy: bool,
    pub recommended: bool,
}

#[derive(Deserialize)]
pub struct CloudModel {
    pub provider: String,
    pub provider_name: String,
    pub id: String,
    pub name: String,
    /// `voice` or `llm`.
    pub kind: String,
    pub notice: Option<String>,
}

#[derive(Deserialize)]
pub struct WhisperModel {
    pub id: String,
    pub file: String,
    #[serde(flatten)]
    pub card: Card,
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
    /// It tells the time of each word.
    pub word_times: bool,
    pub languages: Vec<String>,
    pub hf_id: String,
    /// The folder of the model in its repository.
    pub subfolder: Option<String>,
    pub files: Option<Vec<String>>,
    pub folders: Option<Vec<String>>,
    pub weights_sha256: Option<String>,
    #[serde(flatten)]
    pub card: Card,
}

impl CoreMlModel {
    /// The app needs this file of the repository.
    pub fn wants(&self, path: &str) -> bool {
        if self.files.is_some() || self.folders.is_some() {
            let files = self.files.iter().flatten().any(|f| f == path);
            return files || self.folders.iter().flatten().any(|f| path.starts_with(f));
        }
        let text = path.ends_with(".json") || path.ends_with(".txt");
        path.contains(".mlmodelc/") || (text && !path.contains('/'))
    }
}

#[derive(Deserialize)]
pub struct LlmModel {
    pub id: String,
    pub hf_id: String,
    pub context_tokens: u32,
    pub max_output_tokens: u32,
    /// The most memory that it needs.
    pub peak_bytes: u64,
    /// It makes the model faster. The download takes both.
    pub draft_hf_id: Option<String>,
    #[serde(flatten)]
    pub card: Card,
}

/// A model of the search.
#[derive(Deserialize)]
pub struct FindModel {
    pub id: String,
    pub hf_id: String,
    /// Only this commit: the vectors of another one do not fit to those in the index.
    pub revision: String,
    pub files: Vec<String>,
    /// How many numbers a vector has.
    #[serde(default)]
    pub dims: usize,
    #[serde(flatten)]
    pub card: Card,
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
