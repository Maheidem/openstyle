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
    /// The file in the app that names the MLX worker of this build, and the folder where the app keeps it. Both or
    /// none. `mlx_worker` goes first.
    #[uniffi(default)]
    pub mlx_release: Option<String>,
    #[uniffi(default)]
    pub mlx_cache: Option<String>,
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
    /// Only the app that people have: the data folder is that of the Electron app, and the first start takes its data.
    /// Each other build refuses such a folder.
    #[uniffi(default)]
    pub takes_over: bool,
    /// How the AI apps of the person start our program. `None`: Openstyle looks for none of them.
    #[uniffi(default)]
    pub agents: Option<AgentProgram>,
    /// No download and no question to models.dev. The variable `HF_HUB_OFFLINE` does the same.
    #[uniffi(default)]
    pub offline: bool,
}

/// What an AI app of the person gets to know about this app.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentProgram {
    /// The name of the entry.
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    /// Only for tests: the folders with the commands, in the place of those of the person.
    #[uniffi(default)]
    pub path: Option<String>,
    /// Only for tests: the folder with the settings of pi.
    #[uniffi(default)]
    pub pi: Option<String>,
    /// Only for tests: the folder with the settings of Claude Code.
    #[uniffi(default)]
    pub claude: Option<String>,
}

/// Another AI app that can use this one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum AgentApp {
    Claude,
    Pi,
    Codex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AgentAppState {
    /// The app is not on this Mac.
    NotFound,
    NotAdded,
    /// It has our name, but with another program.
    Other,
    Added,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentAppRow {
    pub app: AgentApp,
    pub state: AgentAppState,
    /// The commands for Terminal.
    pub add: String,
    pub remove: String,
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

/// The hotkey that opens the small window for a question.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AskHotkey {
    pub accelerator: String,
    /// The person wants it.
    pub is_on: bool,
    /// A dictation has the same keys, and it goes first.
    pub is_taken: bool,
    /// The hotkeys of a dictation that go down before this one: Control and Option before Control, Option and K. Such
    /// a dictation must wait a moment for the last key.
    pub after: Vec<String>,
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
    pub language: Option<String>,
    /// What the person wrote about it, for the models.
    pub context: Option<String>,
    /// It has corrected texts.
    pub enhanced: bool,
    /// A part of its summary is missing.
    pub partial: bool,
    /// By name.
    pub tags: Vec<String>,
}

/// Which meetings a list has.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MeetingsIn {
    All,
    NoFolder,
    /// Also those of the folders in it.
    Folder {
        id: String,
    },
}

/// The numbers and times count the meetings of its own folders too.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingFolder {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// The name in the database. It can be one that the app shows like another color, so write it only after
    /// the person chose one.
    pub color: Option<String>,
    /// `None`: it is at the top. There are only two levels.
    pub parent: Option<String>,
    pub folders: i64,
    pub meetings: i64,
    pub first_at: Option<i64>,
    pub last_at: Option<i64>,
    pub duration_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingTag {
    pub name: String,
    pub meetings: i64,
}

/// A summary that a newer one replaced.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SummaryVersion {
    pub id: i64,
    pub markdown: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub created_at: Option<i64>,
    pub replaced_at: i64,
    pub partial: bool,
}

/// The sound files of a meeting, for the player. `None`: this one is not there.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingSound {
    pub microphone: Option<String>,
    /// The others, or the whole sound of an import.
    pub others: Option<String>,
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
    /// A new title that the person asked for.
    Title,
    Delete,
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
    /// The person confirmed a name after this summary.
    pub old_names: bool,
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
    /// It stands in line for the language model, and nothing of it runs.
    pub waits: bool,
}

/// What the person can start for many meetings at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum MeetingWork {
    Transcribe,
    /// Also a new summary.
    Enhance,
    Summarize,
    /// Only for a meeting without a title, or with the name of a file.
    Title,
}

/// The meetings of a folder that still need this work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FolderWork {
    pub work: MeetingWork,
    /// They can start now.
    pub ready: i64,
    /// The sound is deleted, or there is no language model.
    pub blocked: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BatchOf {
    /// Those of the folder, and of the folders in it, that still need it.
    Folder { id: String },
    /// These, also when they are done already.
    Meetings { ids: Vec<String> },
}

/// Why a meeting did not get the work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum BatchSkip {
    Gone,
    Busy,
    NotNeeded,
    NoSound,
    NoTranscript,
    NoSummary,
    NoModel,
    Refused,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BatchSkipped {
    pub reason: BatchSkip,
    pub meetings: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BatchFailed {
    /// The kind of the fault, as in a run. `run_failed` or `partly_done` when there is none.
    pub kind: String,
    pub meetings: u32,
}

/// The work on many meetings, one after the other. It is only in memory: after the end of the app, the
/// folder shows what is left.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MeetingBatch {
    /// Another number for each batch. 0: there was none yet.
    pub number: u32,
    pub active: bool,
    pub total: u32,
    pub done: u32,
    pub cancelled: u32,
    pub skipped: Vec<BatchSkipped>,
    pub failed: Vec<BatchFailed>,
    /// The id of the meeting that gets it now.
    pub current: Option<String>,
    pub work: Option<MeetingWork>,
    /// Those that wait, in their order.
    pub waiting: Vec<String>,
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
            waits: false,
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
    /// A model thinks that it is this person. Nobody confirmed it.
    pub suggested: Option<String>,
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

/// A run of a language model, for the page that shows the calls.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LlmRun {
    pub id: String,
    /// `enhance`, `summarize` or `title`.
    pub kind: String,
    /// The person started it with a button.
    pub by_button: bool,
    /// As `MeetingRunState`, or `unknown`.
    pub state: String,
    pub resumes: i64,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    /// `unknown` for a kind that this version does not know.
    pub error_kind: Option<String>,
    pub error: Option<String>,
    pub calls: i64,
    pub failed_calls: i64,
    /// The steps that ask a model, and those of them that failed or failed in parts.
    pub model_steps: i64,
    pub failed_steps: i64,
    pub corrected: Option<i64>,
    pub dropped: Option<i64>,
    pub suggested: Option<i64>,
    /// The parts of earlier meetings that the run read: JSON with `modelId`, `meetingIds` and `chunkIds`.
    pub retrieval: Option<String>,
    /// Calls without a row.
    pub lost: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub reasoning_tokens: i64,
    /// All steps of one run, and only the open and the bad ones in a list of runs.
    pub steps: Vec<LlmStep>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LlmStep {
    /// `chunk:3`, `decisions` and others.
    pub key: String,
    pub node: String,
    pub state: String,
    pub attempts: i64,
    pub calls: i64,
    pub error_kind: Option<String>,
    pub error: Option<String>,
    /// Why it did not run.
    pub skipped: Option<String>,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

/// What came of a call: one text, one voice or the summary.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LlmLink {
    pub id: i64,
    /// `segment`, `speaker` or `summary`.
    pub target: String,
    pub target_id: String,
    /// `None`: this version does not know the word in the database.
    pub applied: Option<bool>,
    pub reason: Option<String>,
    pub text: Option<String>,
    /// JSON: why a name counts or not.
    pub verdict: Option<String>,
    /// The voices changed since the run.
    pub stale: bool,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LlmCall {
    pub id: i64,
    pub run: String,
    pub step: String,
    pub node: String,
    pub attempt: i64,
    /// Why it was asked again.
    pub again: Option<String>,
    pub provider: Option<String>,
    pub requested: Option<String>,
    pub served: Option<String>,
    pub finish: Option<String>,
    pub finish_raw: Option<String>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub reasoning_tokens: Option<i64>,
    pub cached_tokens: Option<i64>,
    pub queued_ms: Option<i64>,
    pub latency_ms: Option<i64>,
    pub error_kind: Option<String>,
    pub error: Option<String>,
    pub started_at: i64,
    pub finished_at: i64,
    pub links: Vec<LlmLink>,
    /// Only when the whole call was asked for.
    pub text: Option<LlmCallText>,
}

/// The question and the answer.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LlmCallText {
    pub messages: Vec<LlmMessage>,
    pub schema_name: String,
    pub schema_version: i64,
    /// JSON. `None`: it is damaged, for example cut.
    pub schema: Option<String>,
    pub params: Option<String>,
    pub raw: Option<String>,
    pub parsed: Option<String>,
    pub reasoning_chars: Option<i64>,
    /// All tries of the same question.
    pub attempts: Vec<LlmAttempt>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LlmMessage {
    pub role: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LlmAttempt {
    pub id: i64,
    pub attempt: i64,
    pub finish: Option<String>,
    pub error_kind: Option<String>,
    pub latency_ms: Option<i64>,
}

/// Which calls of a meeting.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum LlmCalls {
    /// The newest first.
    All,
    Failed,
    One {
        id: i64,
    },
    Run {
        run: String,
    },
    /// Also the questions that the step was split into.
    Step {
        run: String,
        key: String,
    },
    /// The call that made the corrected text which is there now.
    Segment {
        id: String,
    },
    /// The calls of the run that suggested the name which is there now, or of the newest run that tried.
    Speaker {
        label: String,
    },
    /// The calls of the run that made the summary which is there now.
    Summary,
}

/// A place in a meeting that a search found.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct SearchHit {
    pub id: i64,
    pub meeting: String,
    pub title: Option<String>,
    pub started_at: Option<i64>,
    pub folder: Option<String>,
    pub place: SearchPlace,
    /// The texts of the transcript there. Empty for a title and a summary.
    pub segments: Vec<String>,
    /// At most 400 characters of the text there.
    pub text: String,
    /// How near it is to the question: 1 is the same.
    pub score: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SearchPlace {
    Transcript {
        start_ms: i64,
        end_ms: i64,
    },
    /// The title and the tags.
    Title,
    Summary,
}

/// What the search can do now.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SearchStatus {
    /// The model of the search. `None`: the person has chosen none, or it is not on this Mac.
    pub model: Option<String>,
    /// Meetings that can be found, and all that have a text.
    pub ready: u32,
    pub meetings: u32,
    /// Those that did not work. Openstyle tries them again.
    pub failed: u32,
}

/// A model that makes the search possible.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SearchModel {
    /// For `use_search_model`. Its provider for `download_model` is `local-mlx-embed`.
    pub id: String,
    pub name: String,
    pub size_bytes: u64,
    pub chosen: bool,
    pub state: ModelState,
}

/// A meeting that an item of a folder comes from.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ItemMeeting {
    pub id: String,
    pub title: Option<String>,
    pub started_at: Option<i64>,
}

/// A decision, a question or a task of a folder. One or more meetings say it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FolderItem {
    /// For `finish_folder_task` and `hide_folder_item`.
    pub key: String,
    pub text: String,
    /// Only of a task.
    pub owner: Option<String>,
    pub due: Option<String>,
    pub done: bool,
    /// The newest first.
    pub meetings: Vec<ItemMeeting>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum FolderItemKind {
    Decision,
    Question,
}

/// One line about a meeting of the folder.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FolderMoment {
    pub meeting: ItemMeeting,
    pub duration_ms: Option<i64>,
    pub text: Option<String>,
}

/// A person or a tag, and in how many meetings.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FolderCount {
    pub name: String,
    pub meetings: u32,
}

/// Where the folder stands, in the words of a model.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FolderStanding {
    pub points: Vec<String>,
    pub written_at: i64,
    /// Something of the folder changed after that.
    pub is_old: bool,
}

/// What the meetings of a folder say together. A folder has the meetings of the folders in it too.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct FolderOverview {
    pub standing: Option<FolderStanding>,
    /// There is something that a model can write about.
    pub can_write: bool,
    /// A model writes about it now.
    pub is_writing: bool,
    /// How many meetings have a summary.
    pub summarized: u32,
    pub tasks: Vec<FolderItem>,
    pub decisions: Vec<FolderItem>,
    pub questions: Vec<FolderItem>,
    /// A model put the decisions and the questions together. Else they are those of each summary.
    pub curated: bool,
    /// The newest first.
    pub moments: Vec<FolderMoment>,
    pub people: Vec<FolderCount>,
    pub tags: Vec<FolderCount>,
}

/// How well the app knows a voice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum VoiceStrength {
    Weak,
    Good,
    Strong,
}

/// A person whose voice the app knows. The voice never leaves this Mac.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// Other names of the same person.
    pub aliases: Vec<String>,
    /// The person at this Mac.
    pub is_owner: bool,
    pub strength: VoiceStrength,
    /// The speech that the app learned from, and from how many meetings.
    pub speech_ms: i64,
    pub samples: u32,
    pub meetings: u32,
    pub folders: Vec<String>,
    pub has_sound: bool,
    pub last_seen_at: Option<i64>,
}

/// Two persons with almost the same voice.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PersonPair {
    pub first: String,
    pub first_name: String,
    pub second: String,
    pub second_name: String,
    /// From 0 to 1.
    pub likeness: f64,
    /// Probably one person with two names.
    pub is_same: bool,
}

/// A voice in a meeting.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoicePlace {
    pub meeting: String,
    pub title: Option<String>,
    pub started_at: Option<i64>,
    pub folder: Option<String>,
    pub label: String,
    pub speech_ms: i64,
    pub has_sound: bool,
}

/// A name that the app found for a voice. The person says if it is right.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct VoiceQuestion {
    pub place: VoicePlace,
    pub name: String,
    pub likeness: Option<f64>,
}

/// A voice without a name that comes in some meetings.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct UnknownVoice {
    /// The newest first.
    pub places: Vec<VoicePlace>,
    pub speech_ms: i64,
    pub folders: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct People {
    pub persons: Vec<Person>,
    pub pairs: Vec<PersonPair>,
    pub questions: Vec<VoiceQuestion>,
    pub unknown: Vec<UnknownVoice>,
    /// Meetings with a sound whose voices the app never looked at.
    pub not_looked_at: u32,
}

/// Who said the name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum NameState {
    /// The person at this Mac.
    Confirmed,
    /// The app, by itself.
    Found,
    /// The app, and it waits for the person.
    Asked,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PersonMeeting {
    pub place: VoicePlace,
    pub duration_ms: i64,
    pub state: NameState,
    pub likeness: Option<f64>,
    /// How much of the speech, in percent.
    pub share: Option<u32>,
}

/// All about one person.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PersonDetail {
    pub person: Person,
    pub first_seen_at: Option<i64>,
    pub average_share: Option<u32>,
    pub folders: Vec<FolderCount>,
    /// The newest first.
    pub meetings: Vec<PersonMeeting>,
    pub similar: Vec<PersonPair>,
}

/// What came of a name that the person confirmed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum VoiceLearned {
    Learned,
    /// "Candidate" is no person.
    Role,
    TooShort,
    /// The app never looked at the voices of this meeting.
    NoVoice,
    /// It does not sound like this person. The name stays, but the voice is not learned.
    OtherVoice,
}

/// What a look for the known persons found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct VoicesFound {
    pub meetings: u32,
    /// Voices with a name now, and voices with a question for the person.
    pub named: u32,
    pub asked: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ProfileSection {
    Expertise,
    Style,
    /// What this person has to do.
    Theirs,
    /// What the person at this Mac has to do for this person.
    Yours,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ProfileItem {
    pub id: String,
    pub text: String,
    /// Where it comes from.
    pub meetings: Vec<ItemMeeting>,
}

/// An item of a profile that went away, for the way back.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct HiddenItem {
    /// As it was in the database.
    pub item: String,
    pub at: u32,
    /// It was not away before.
    pub is_new: bool,
}

/// What a model wrote about a person from the meetings, and the own notes.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PersonProfile {
    pub role: String,
    pub expertise: Vec<ProfileItem>,
    pub style: Vec<ProfileItem>,
    pub theirs: Vec<ProfileItem>,
    pub yours: Vec<ProfileItem>,
    pub notes: String,
    pub written_at: Option<i64>,
    /// Something in the meetings changed after that.
    pub is_old: bool,
    /// There is a meeting to write about.
    pub can_write: bool,
    pub is_writing: bool,
}

/// The look through older meetings for voices.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct VoiceScan {
    pub runs: bool,
    /// Meetings.
    pub done: u32,
    pub total: u32,
    /// The meeting that it looks at now.
    pub title: Option<String>,
    /// Meetings with a voice.
    pub heard: u32,
    /// Voices that the app learned from names of the person.
    pub learned: u32,
    pub found: VoicesFound,
    /// `None` before the first one, and while it runs.
    pub ended: Option<ScanEnd>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ScanEnd {
    Done,
    Cancelled,
    Failed,
}

/// What a conversation of Ask is about.
#[derive(Clone, Debug, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum AskScope {
    Meeting {
        id: String,
    },
    /// With the folders in it.
    Folder {
        id: String,
    },
    All,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AskThread {
    pub id: String,
    pub scope: AskScope,
    /// `None`: nobody asked anything yet.
    pub title: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AskSourceKind {
    Transcript,
    Summary,
    Task,
    Decision,
    /// Nobody answered it yet.
    Question,
}

/// The place behind a mark such as `[S1]`.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AskSource {
    /// `S1`
    pub label: String,
    pub kind: AskSourceKind,
    pub meeting: String,
    pub title: Option<String>,
    pub started_at: Option<i64>,
    /// Only in a transcript.
    pub start_ms: Option<i64>,
    /// The first words of the place.
    pub text: String,
    /// False: the person deleted the meeting.
    pub is_there: bool,
}

/// What Ask wants to change.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AskChange {
    FinishTask {
        task: String,
        done: bool,
    },
    Tags {
        meeting: Option<String>,
        add: Vec<String>,
        remove: Vec<String>,
    },
    Move {
        meetings: Vec<String>,
        /// `None`: out of their folders.
        folder: Option<String>,
        is_new: bool,
    },
    RenameMeeting {
        from: Option<String>,
        to: String,
    },
    NameSpeaker {
        from: String,
        to: String,
    },
    /// Two voices are one person.
    JoinSpeakers {
        from: String,
        into: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AskChangeState {
    Waits,
    /// `by_itself`: the person always allows it in this folder.
    Done {
        by_itself: bool,
    },
    Refused,
    Failed {
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AskProposal {
    pub id: String,
    pub change: AskChange,
    pub state: AskChangeState,
    /// The folder that "always allow" means. `None`: there is none.
    pub folder: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AskEnd {
    Complete,
    /// The person stopped it.
    Stopped,
    /// The model did not come to its end.
    Cut,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AskMessage {
    pub id: i64,
    pub is_user: bool,
    /// Markdown, with the marks of its sources.
    pub text: String,
    pub sources: Vec<AskSource>,
    pub proposals: Vec<AskProposal>,
    pub end: AskEnd,
    pub model: Option<String>,
    pub ms: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AskConversation {
    pub thread: AskThread,
    pub messages: Vec<AskMessage>,
    /// An answer comes now: see `ask_live`.
    pub is_answering: bool,
    /// Why the last question has no answer.
    pub failure: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Enum)]
pub enum AskStage {
    /// It reads the meetings.
    #[default]
    Reading,
    /// The model starts, or it thinks.
    Thinking,
    /// The model looks for more. `what`: the words that it looks for.
    Searching { what: Option<String> },
}

/// An answer that still comes.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct AskLive {
    /// Goes up with each change.
    pub number: u64,
    pub stage: AskStage,
    pub text: String,
    pub sources: Vec<AskSource>,
}

/// A folder where Ask changes things without a question.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AskFolder {
    pub id: String,
    pub name: String,
}
