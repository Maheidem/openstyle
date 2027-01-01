//! The records and errors that Rust and Swift share.

pub mod secrets;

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
    /// The folder with `macos-meeting-capture`, `macos-calendar` and `fluidaudio-diarize`.
    #[uniffi(default)]
    pub helpers: Option<String>,
    /// The folder with the models of `fluidaudio-diarize`.
    #[uniffi(default)]
    pub voice_models: Option<String>,
    #[uniffi(default)]
    pub ffmpeg: Option<String>,
    /// No download and no question to models.dev. The variable `HF_HUB_OFFLINE` does the same.
    #[uniffi(default)]
    pub offline: bool,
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
    /// There is something with this id already, and it stays as it is.
    #[error("{text}")]
    Conflict { text: String },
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MeetingState {
    Recording,
    /// The app went away in the middle of the recording. Its sound is saved.
    Interrupted,
    Recorded,
    Transcribing,
    Transcribed,
    Summarized,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingGuest {
    pub name: String,
    pub email: String,
    pub is_organizer: bool,
}

/// An event of the calendar. All times here are milliseconds since 1970.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingEvent {
    pub id: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
    /// Of the video call.
    pub url: Option<String>,
    pub guests: Vec<MeetingGuest>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Meeting {
    pub id: String,
    pub title: Option<String>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    /// Without the pauses.
    pub duration_ms: Option<i64>,
    pub state: MeetingState,
    /// False after the time that the person chose for the sound.
    pub has_audio: bool,
    pub error: Option<String>,
    pub folder: Option<String>,
    pub event: Option<MeetingEvent>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingPage {
    pub items: Vec<Meeting>,
    pub total: i64,
}

/// What a recording or an import knows at its start.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct MeetingOptions {
    #[uniffi(default)]
    pub title: Option<String>,
    #[uniffi(default)]
    pub folder: Option<String>,
    /// `None`: a recording takes the event that runs now, when the person turned the calendar on.
    #[uniffi(default)]
    pub event: Option<MeetingEvent>,
    /// Only for an import: when the meeting was. `None`: the start of the event, or now.
    #[uniffi(default)]
    pub started_at: Option<i64>,
    /// Only for a recording: the name of the microphone. `None`: that of macOS.
    #[uniffi(default)]
    pub microphone: Option<String>,
    /// Only for a recording: `key` of the devices that the person confirmed.
    #[uniffi(default)]
    pub confirmed: Option<String>,
}

/// The devices of the next recording.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingDevices {
    pub microphone: Option<String>,
    pub speaker: Option<String>,
    /// The microphone of the Bluetooth headset, which macOS chose by itself. It is not used.
    pub skipped: Option<String>,
    /// Not the devices of the last meeting: the person must confirm them.
    pub changed: bool,
    pub last_microphone: Option<String>,
    pub last_speaker: Option<String>,
    /// For `MeetingOptions.confirmed`.
    pub key: String,
}

/// A recording that runs.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct RecordingState {
    /// `now - started_at` is the recorded time, also after a pause.
    pub started_at: i64,
    /// The clock stands still since then.
    pub paused_at: Option<i64>,
    /// How loud the channels are, from 0 to 1.
    pub microphone: f64,
    pub speaker: f64,
    /// The microphone is gone, and the sound of the Mac goes on.
    pub microphone_lost: bool,
}

/// What macOS allows for the calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CalendarAccess {
    NotAsked,
    /// The person or the administrator refused, or macOS lets the app only write.
    Refused,
    Allowed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MeetingJobKind {
    Transcribe,
    /// Only the pieces that failed.
    Retry,
    /// Only who speaks.
    Speakers,
    /// Better words, names, a summary, tags and a title.
    Enhance,
    /// Only the summary and a title.
    Summarize,
}

/// What a language model does for a meeting now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MeetingStep {
    Preparing,
    Correcting,
    Speakers,
    Summarizing,
    Saving,
    Tags,
    Title,
}

/// A task from a meeting.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingTask {
    pub text: String,
    /// `None`: nobody was named.
    pub owner: Option<String>,
    /// As somebody said it: "next Friday".
    pub due: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingSummary {
    pub overview: String,
    pub key_points: Vec<String>,
    pub decisions: Vec<String>,
    pub tasks: Vec<MeetingTask>,
    pub open_questions: Vec<String>,
    /// All of it as text.
    pub markdown: String,
}

/// How the newest run of Enhance or Summarize ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MeetingRunState {
    Running,
    Succeeded,
    /// Some results are there.
    Partial,
    Failed,
    Cancelled,
    /// The app stopped in the middle. `resume_meeting` goes on.
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingRun {
    pub state: MeetingRunState,
    /// False: only the summary.
    pub enhance: bool,
    /// The first fault, for the person. `None`: there was none.
    pub error: Option<String>,
    /// Its kind: `model_missing`, `provider_auth`, `length` and others.
    pub error_kind: Option<String>,
}

/// What the language model wrote about a meeting.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingNotes {
    pub summary: Option<MeetingSummary>,
    pub tags: Vec<String>,
    pub run: Option<MeetingRun>,
    /// The end of the app interrupted a run, maybe an older one than `run`. `resume_meeting` goes on with it.
    pub can_go_on: bool,
}

/// The work on one meeting that runs now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingJob {
    pub kind: MeetingJobKind,
    /// It looks for the voices, before the first piece.
    pub finds_speakers: bool,
    /// Pieces of the sound.
    pub done: u32,
    pub total: u32,
    pub failed: u32,
    /// The person cancelled, and the last piece comes to its end.
    pub cancelled: bool,
    /// Only for Enhance and Summarize.
    pub step: Option<MeetingStep>,
}

impl MeetingJob {
    /// At its start.
    pub fn new(kind: MeetingJobKind) -> Self {
        Self {
            kind,
            finds_speakers: false,
            done: 0,
            total: 0,
            failed: 0,
            cancelled: false,
            step: None,
        }
    }
}

/// One text of a meeting, by its time.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TranscriptLine {
    pub id: String,
    /// The person at this Mac. Else somebody in the sound of the Mac.
    pub is_me: bool,
    /// The number of the voice. `None`: nobody knows it.
    pub speaker: Option<String>,
    /// The name that the person confirmed.
    pub name: Option<String>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    /// The text after Enhance, when it changed something.
    pub enhanced: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingSpeaker {
    /// Its number, from "1".
    pub label: String,
    pub texts: u32,
    /// The start of its longest text.
    pub quote: Option<String>,
    pub name: Option<String>,
    /// The person said that this voice is the same as another one.
    pub merged_into: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Transcript {
    pub lines: Vec<TranscriptLine>,
    pub speakers: Vec<MeetingSpeaker>,
    /// Pieces that a new try can still hear.
    pub failed: u32,
    pub language: Option<String>,
    /// Names that the person gave, and that the last run could not keep.
    pub lost_names: Vec<String>,
}
