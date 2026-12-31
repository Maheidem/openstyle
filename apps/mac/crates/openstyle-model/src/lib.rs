//! The records and errors that Rust and Swift share.

uniffi::setup_scaffolding!("openstyle_model");

/// What the core can prove about itself and its database.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FoundationStatus {
    pub core_version: String,
    pub data_dir: String,
    pub sqlite_version: String,
    /// `wal` in a correct database.
    pub journal_mode: String,
    pub schema_version: i64,
    /// The version of sqlite-vec that the database loaded.
    pub vec_version: String,
}

/// The programs and folders of the app that the core uses. `None`: this build does not have it.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct Programs {
    #[uniffi(default)]
    pub mlx_worker: Option<String>,
    #[uniffi(default)]
    pub whisper_server: Option<String>,
    /// The folder with the `ggml-….bin` files.
    #[uniffi(default)]
    pub whisper_models: Option<String>,
    #[uniffi(default)]
    pub coreml_worker: Option<String>,
    /// The folder with one folder for each Core ML model.
    #[uniffi(default)]
    pub coreml_models: Option<String>,
    /// Only for tests: this address, up to `/v1`, in the place of each cloud.
    #[uniffi(default)]
    pub false_cloud: Option<String>,
    /// The Hugging Face folder. A development build gives its own one here.
    #[uniffi(default)]
    pub hf_home: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct DictationOptions {
    /// The language of a language hotkey. It counts only when the person has it in the settings.
    #[uniffi(default)]
    pub language: Option<String>,
    /// The app in front, as JSON: `app`, `windowTitle`, `url`. It chooses the tone.
    #[uniffi(default)]
    pub app_context: Option<String>,
    /// Only the text of the speech engine.
    #[uniffi(default)]
    pub skip_cleanup: bool,
}

/// One finished dictation.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Dictation {
    /// The text of the speech engine. Empty when nobody spoke.
    pub raw: String,
    /// The text for the person.
    pub text: String,
    pub voice_model: String,
    /// `None` when no language model helped.
    pub llm_model: Option<String>,
    pub audio_ms: i64,
    pub duration_ms: i64,
    /// The cleanup did not run, because its model is not on this Mac.
    pub cleanup_model_missing: bool,
    /// Why the cleanup did not work. The text is then the raw text or its light format.
    pub cleanup_fault: Option<String>,
    /// `None`: the history is paused, or there was no text.
    pub history_id: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Enum)]
pub enum DictationPhase {
    #[default]
    Idle,
    Transcribing,
    Cleaning,
}

/// Swift asks for it as often as it draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct DictationStatus {
    pub phase: DictationPhase,
    /// Since the start of the phase.
    pub elapsed_ms: u64,
    /// A local model starts now. That can take many seconds.
    pub loading: bool,
}

/// What happens to the sound of the other apps while a person dictates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum HeldSound {
    /// Quieter.
    Duck,
    /// Quieter, and the media stops.
    Pause,
}

/// A hotkey that starts a dictation.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DictationHotkey {
    /// For example `Control+Alt`.
    pub accelerator: String,
    /// `None`: the languages of the settings.
    pub language: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ModelKind {
    Voice,
    Llm,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ModelChoice {
    pub provider: String,
    pub id: String,
    pub name: String,
}

/// Where a model is.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ModelState {
    /// It can answer.
    Ready,
    /// A local model that is not on this Mac.
    NotDownloaded,
    Downloading {
        done: u64,
        /// 0 until the size is known.
        total: u64,
        bytes_per_second: u64,
    },
    /// The download did not work. The text is for the person.
    Failed { text: String },
    /// A cloud without an API key.
    NeedsKey,
}

/// One line of the model list.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ModelEntry {
    pub kind: ModelKind,
    /// For `set_default_model`.
    pub choice: ModelChoice,
    pub provider_name: String,
    /// It runs on this Mac.
    pub local: bool,
    pub size_bytes: Option<u64>,
    /// For example `~2 GB`.
    pub ram: Option<String>,
    pub speed: Option<String>,
    pub quality: Option<String>,
    pub recommended: bool,
    /// A note about a model that its provider removes soon.
    pub notice: Option<String>,
    /// This build has the program that runs it.
    pub runs_here: bool,
    pub state: ModelState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ServerModelKind {
    Speech,
    Llm,
    Embedding,
    Rerank,
    Tts,
    Other,
    /// The name does not tell it.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ServerModel {
    pub id: String,
    pub kind: ServerModelKind,
}

/// A server of the person, as it is stored.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct OwnServer {
    pub id: String,
    pub address: String,
    pub has_key: bool,
    /// Its key cannot be read, so nobody knows whether it has one.
    pub key_fault: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ServerAnswer {
    Omlx,
    OpenAiCompatible,
    Unreachable,
    /// It wants a key, or another one.
    Unauthorized,
    /// Something is there, but it has no model list.
    NotAServer,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ServerCheck {
    pub answer: ServerAnswer,
    pub models: Vec<ServerModel>,
}

/// A cloud with a key. The key itself never comes back.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ApiKey {
    pub provider: String,
    /// The end of the key, for example `…a1b2`.
    pub hint: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ToneTarget {
    Overall,
    Personal,
    Work,
    Email,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Language {
    /// ISO 639-1, for example `pt`.
    pub code: String,
    pub name: String,
}

/// An app or a site that the person gave a tone.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ToneRule {
    /// The name of the app, or a part of the address.
    pub pattern: String,
    pub label: String,
    pub is_site: bool,
    pub target: ToneTarget,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VocabularyEntry {
    pub id: i64,
    pub term: String,
    pub notes: Option<String>,
    /// UTC, `YYYY-MM-DD HH:MM:SS`.
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VocabularyPage {
    pub items: Vec<VocabularyEntry>,
    pub total: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct HistoryEntry {
    pub id: i64,
    pub raw: String,
    /// `None` when the cleanup changed nothing.
    pub cleaned: Option<String>,
    pub voice_provider: String,
    pub voice_model: String,
    pub llm_provider: Option<String>,
    pub llm_model: Option<String>,
    pub duration_ms: i64,
    pub audio_ms: i64,
    /// The words that the cleanup changed.
    pub fixes: i64,
    /// `model_missing`: the cleanup did not run, because its model is not on this Mac.
    pub cleanup_skipped: Option<String>,
    pub language: Option<String>,
    /// UTC, `YYYY-MM-DD HH:MM:SS`.
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct HistoryPage {
    pub items: Vec<HistoryEntry>,
    pub total: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    #[error("The data folder is not valid: {text}")]
    DataDir { text: String },
    #[error("The database failed: {text}")]
    Database { text: String },
    /// What the person typed cannot be saved. The text says why.
    #[error("{text}")]
    Invalid { text: String },
    /// A setting is missing: a model, a key, or a program.
    #[error("{text}")]
    Setup { text: String },
    /// The recording gave no text. Nothing is in the history.
    #[error("{text}")]
    Transcription {
        text: String,
        /// The technical text, for the log only.
        detail: String,
    },
    /// A program of the app that talks to macOS did not work.
    #[error("macOS did not do it: {text}")]
    Helper { text: String },
    #[error("The dictation was cancelled.")]
    Cancelled,
}
