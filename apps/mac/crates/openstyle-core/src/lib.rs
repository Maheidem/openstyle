//! What Swift can ask from the core.

mod agents;
mod ask;
mod batch;
mod dictation;
mod enhance;
mod helpers;
mod keys;
mod library;
mod meetings;
mod overview;
mod people;
pub mod search;
mod setup;
mod transcripts;

pub use agents::AgentListener;
pub use dictation::LiveSound;
pub use helpers::{Helpers, Hotkey, HotkeyListener};
pub use meetings::{MeetingListener, MeetingRecording, MeetingStart};

use openstyle_db::{Db, Error, Model, takeover};
pub use openstyle_model::*;
use openstyle_providers::worker::{Managed, Release};
use openstyle_providers::{
    cleanup::Cleanup, finder::Finder, gateway::Gateway, http, lanes::Lanes, local, models::Models,
    pool::Pool, servers, speech::Speech,
};
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex, MutexGuard, Weak},
    time::Duration,
};

uniffi::setup_scaffolding!("openstyle_core");

/// The core has its own threads: its work goes on when no window waits for it.
/// The hotkey of a person who chose none: Control and Option.
const HOTKEY: &str = "Control+Alt";
/// The setting for the hotkey of Ask, and the usual one.
const ASK_HOTKEY: (&str, &str) = ("chat_hotkey", "Control+Alt+K");

static RT: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .thread_name("openstyle-core")
        .build()
        .expect("runtime")
});

/// Keys and other secrets. Swift keeps them. The core never writes them to disk or to a log.
#[uniffi::export(with_foreign)]
pub trait SecretStore: Send + Sync {
    /// `None`: there is no such secret. An error is something else: then nobody may take an older key.
    fn get(&self, name: String) -> Result<Option<String>, CoreError>;
    /// `None` removes the secret. An error means that it is not stored, so the person can read it.
    fn set(&self, name: String, value: Option<String>) -> Result<(), CoreError>;
}

#[derive(uniffi::Object)]
pub struct OpenstyleCore(Arc<Core>);

struct Core {
    dir: PathBuf,
    /// Never held during a request or a wait.
    db: Mutex<Db>,
    secrets: Arc<dyn SecretStore>,
    speech: Speech,
    cleanup: Cleanup,
    pool: Arc<Pool>,
    gateway: Gateway,
    http: http::Http,
    apps: agents::apps::Apps,
    /// Where the agents come in. `None`: not open yet, or the app ends.
    door: Mutex<Option<openstyle_agents::door::Door>>,
    models: Arc<Models>,
    /// Only in tests: the address of each cloud.
    cloud: Option<String>,
    phases: Mutex<dictation::Phases>,
    /// `None` after the stop: no dictation starts any more.
    running: Mutex<Option<Vec<Weak<Cancel>>>>,
    meetings: meetings::Meetings,
    jobs: transcripts::Jobs,
    batch: Mutex<batch::Batch>,
    finder: Finder,
    search: search::Search,
    folders: enhance::folder::Folders,
    scans: people::voice::Scans,
    turns: ask::engine::Turns,
}

impl Core {
    fn running(&self) -> MutexGuard<'_, Option<Vec<Weak<Cancel>>>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn db(&self) -> MutexGuard<'_, Db> {
        // After a panic, SQLite has rolled the transaction back, so the database is good.
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The end of one dictation by the person. Swift makes it before the dictation, so that a cancel
/// also counts before Rust has started.
#[derive(Default, uniffi::Object)]
pub struct Cancel(Mutex<CancelState>);

#[derive(Default)]
struct CancelState {
    cancelled: bool,
    work: Option<tokio::task::AbortHandle>,
    /// For a work that ends by itself, because it must take something away first.
    tell: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Cancel {
    fn state(&self) -> MutexGuard<'_, CancelState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ends with the cancel. `None`: somebody cancelled already, also before the work began.
    fn told(&self) -> Option<tokio::sync::oneshot::Receiver<()>> {
        let (tell, told) = tokio::sync::oneshot::channel();
        let mut state = self.state();
        state.tell = Some(tell);
        (!state.cancelled).then_some(told)
    }

    /// Runs `write` only when nobody cancelled. A cancel waits for its end, so after a cancel
    /// nothing is written any more.
    fn unless_cancelled<T>(&self, write: impl FnOnce() -> T) -> Option<T> {
        let state = self.state();
        (!state.cancelled).then(write)
    }
}

#[uniffi::export]
impl Cancel {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub fn cancel(&self) {
        let mut state = self.state();
        state.cancelled = true;
        if let Some(work) = state.work.take() {
            work.abort();
        }
        state.tell = None;
    }
}

/// Cancels when the caller does not wait any more.
struct Waits(Arc<Cancel>);

impl Drop for Waits {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

fn data_dir(text: impl ToString) -> CoreError {
    CoreError::DataDir {
        text: text.to_string(),
    }
}

fn database(error: Error) -> CoreError {
    let text = error.to_string();
    match error {
        Error::Invalid(_) => CoreError::Invalid { text },
        Error::Exists(_) => CoreError::Conflict { text },
        _ => CoreError::Database { text },
    }
}

fn kind(kind: ModelKind) -> &'static str {
    match kind {
        ModelKind::Voice => "voice",
        ModelKind::Llm => "llm",
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// `data_dir` is an absolute path and has no default. A folder with the database of the
    /// released app is refused. `vec0` is the sqlite-vec library in the app: macOS loads it only
    /// with the signature of the app.
    #[uniffi::constructor]
    pub fn new(
        data_dir: String,
        vec0: String,
        programs: Programs,
        secrets: Arc<dyn SecretStore>,
    ) -> Result<Arc<Self>, CoreError> {
        let dir = PathBuf::from(&data_dir);
        if !dir.is_absolute() {
            return Err(self::data_dir("give an absolute path"));
        }
        if !programs.takes_over && dir.join(takeover::OLD).exists() {
            return Err(self::data_dir("it holds the data of the released app"));
        }
        std::fs::create_dir_all(&dir).map_err(self::data_dir)?;
        if programs.takes_over {
            takeover::take_over(&dir, vec0.as_ref()).map_err(|e| match e {
                Error::Schema(v) if v < openstyle_db::SCHEMA => {
                    let text = "Your data is from an older Openstyle. Install Openstyle 3.3.0, open it once, and then install this one again. Nothing changed.";
                    CoreError::Setup { text: text.into() }
                }
                e => database(e),
            })?;
        }
        let mut db = Db::open_or_create(&dir, vec0.as_ref()).map_err(database)?;
        db.purge_history().map_err(database)?;
        let http = http::Http::new(Duration::from_secs(2));
        let cloud = programs.false_cloud.clone();
        let quick = cloud.is_some();
        let meetings = meetings::Meetings::new(&dir, &programs);
        meetings.recover(&db)?;
        db.recover_runs().map_err(database)?;
        let apps = agents::apps::Apps::new(programs.agents.clone());
        let programs = local::Programs {
            mlx: programs.mlx_worker.map(Into::into),
            worker: programs
                .mlx_release
                .as_ref()
                .zip(programs.mlx_cache)
                .and_then(|(file, folder)| {
                    Some(Managed::new(folder.into(), Release::read(file.as_ref())?))
                }),
            whisper: programs.whisper_server.map(Into::into),
            whisper_models: programs.whisper_models.map(Into::into),
            coreml: programs.coreml_worker.map(Into::into),
            coreml_models: programs.coreml_models.map(Into::into),
            models: programs.hf_home.map(Into::into),
            offline: programs.offline
                || local::is_offline(std::env::var("HF_HUB_OFFLINE").ok().as_deref()),
            hub: cloud.as_ref().map(|c| c.trim_end_matches("/v1").into()),
            ram: None,
        };
        let speech = Speech::new(http.clone(), programs.clone());
        let pool = Arc::new(Pool::new(programs.clone(), speech.mlx_model()));
        let lanes = Arc::<Lanes>::default();
        let gateway = Gateway::new(http.clone(), pool.clone(), lanes.clone(), &programs);
        let core = Arc::new(Core {
            dir,
            db: Mutex::new(db),
            secrets,
            speech,
            finder: Finder::new(http.clone(), programs.clone(), pool.clone()),
            search: search::Search::new(quick),
            folders: enhance::folder::Folders::new(quick),
            scans: Default::default(),
            turns: Default::default(),
            models: Arc::new(Models::new(programs)),
            cleanup: Cleanup::new(http.clone(), pool.clone(), lanes.clone()),
            gateway,
            pool,
            http,
            cloud,
            phases: Mutex::default(),
            running: Mutex::new(Some(vec![])),
            meetings,
            jobs: transcripts::Jobs::new(quick),
            batch: Mutex::default(),
            door: Mutex::default(),
            apps,
        });
        core.renew_worker();
        core.go_on();
        core.keep_index();
        Ok(Arc::new(Self(core)))
    }

    pub fn foundation_status(&self) -> Result<FoundationStatus, CoreError> {
        let db = self.0.db();
        Ok(FoundationStatus {
            core_version: env!("CARGO_PKG_VERSION").into(),
            data_dir: self.0.dir.to_string_lossy().into_owned(),
            sqlite_version: openstyle_db::sqlite_version().into(),
            journal_mode: db.journal_mode().map_err(database)?,
            schema_version: db.schema_version().map_err(database)?,
            vec_version: openstyle_db::VEC_VERSION.into(), // the database refuses each other one
        })
    }

    /// From a finished 16 kHz mono WAV recording to the text and the history. `cancel` ends it with
    /// `Cancelled`, and then it leaves no row in the history.
    pub async fn dictate(
        &self,
        wav: Vec<u8>,
        options: DictationOptions,
        cancel: Arc<Cancel>,
        live: Option<Arc<LiveSound>>,
    ) -> Result<Dictation, CoreError> {
        let core = self.0.clone();
        let work = {
            // In this order: a cancel or a stop at each moment finds the work, or stops it here.
            let mut running = self.0.running();
            let running = running.as_mut().ok_or(CoreError::Cancelled)?;
            let mut state = cancel.state();
            if state.cancelled {
                return Err(CoreError::Cancelled);
            }
            let token = cancel.clone();
            let work = RT.spawn(async move { core.dictate(wav, options, &token, live).await });
            state.work = Some(work.abort_handle());
            running.retain(|r| r.strong_count() > 0);
            running.push(Arc::downgrade(&cancel));
            work
        };
        let _waits = Waits(cancel);
        match work.await {
            Ok(result) => result,
            Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
            Err(_) => Err(CoreError::Cancelled),
        }
    }

    /// Call it at the start of a recording, give it the sound, and then give it to `dictate` with the
    /// file. `None` when the speech model takes only files. It returns at once.
    pub fn listen_live(&self, options: DictationOptions) -> Option<Arc<LiveSound>> {
        self.0.live(&options).map(Arc::new)
    }

    /// Cancels each running dictation.
    pub fn cancel_dictations(&self) {
        let running = self.0.running().clone().unwrap_or_default();
        running
            .iter()
            .filter_map(Weak::upgrade)
            .for_each(|c| c.cancel());
    }

    pub fn dictation_status(&self) -> DictationStatus {
        self.0.status()
    }

    /// Cancels the dictations, the downloads and the work on the meetings, starts nothing new, saves the
    /// recording, and stops the local models. The app calls it before it ends.
    pub fn stop(&self) {
        let running = self.0.running().take().unwrap_or_default();
        running
            .iter()
            .filter_map(Weak::upgrade)
            .for_each(|c| c.cancel());
        // No agent comes in any more, and no work for one goes on.
        drop(self.0.door().take());
        // In this order, so that no job can start unseen.
        self.0.meetings.refuse();
        self.0.batch().leave();
        self.0.jobs.stop();
        self.0.models.stop();
        RT.block_on(async {
            let meetings = async {
                self.0.meetings.stop().await;
                // No job can start a model again.
                self.0.speech.stop().await;
            };
            // The models of the search are in the pool too.
            tokio::join!(meetings, self.0.pool.stop());
        });
    }

    pub fn setting(&self, key: String) -> Result<Option<String>, CoreError> {
        self.0.db().setting(&key).map_err(database)
    }

    /// The hotkey of the settings first, then those of the languages. A language does not get a hotkey
    /// that is already in use.
    pub fn dictation_hotkeys(&self) -> Result<Vec<DictationHotkey>, CoreError> {
        let own = self.setting("hotkey".into())?;
        let own = own.filter(|h| keys::valid(h)).unwrap_or(HOTKEY.into());
        let mut all = vec![DictationHotkey {
            accelerator: keys::normalize(&own),
            language: None,
        }];
        let languages = self.setting("language_hotkeys".into())?.unwrap_or_default();
        let languages: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&languages).unwrap_or_default();
        for (language, hotkey) in languages {
            let Some(hotkey) = hotkey.as_str().filter(|h| keys::valid(h)) else {
                continue;
            };
            let accelerator = keys::normalize(hotkey);
            if all.iter().all(|h| h.accelerator != accelerator) {
                all.push(DictationHotkey {
                    accelerator,
                    language: Some(language),
                });
            }
        }
        Ok(all)
    }

    /// Off until the person turns it on, as in the Electron app.
    pub fn ask_hotkey(&self) -> Result<AskHotkey, CoreError> {
        let good = |h: &String| keys::valid(h) && keys::has_key(h);
        let own = self.setting(ASK_HOTKEY.0.into())?.filter(good);
        let accelerator = keys::normalize(own.as_deref().unwrap_or(ASK_HOTKEY.1));
        let all = self.dictation_hotkeys()?.into_iter().map(|h| h.accelerator);
        let all: Vec<String> = all.collect();
        Ok(AskHotkey {
            is_on: self.setting("meeting_chat_enabled".into())?.as_deref() == Some("true"),
            is_taken: all.iter().any(|h| keys::same(h, &accelerator)),
            after: all
                .into_iter()
                .filter(|h| keys::comes_before(h, &accelerator))
                .collect(),
            accelerator,
        })
    }

    /// `None`: the usual one.
    pub fn set_ask_hotkey(&self, accelerator: Option<String>) -> Result<(), CoreError> {
        let invalid = |text: &str| Err(CoreError::Invalid { text: text.into() });
        if let Some(new) = &accelerator {
            if !keys::valid(new) || !keys::has_key(new) {
                return invalid(
                    "This shortcut needs a modifier and a key, for example Control, Option and K.",
                );
            }
            let all = self.dictation_hotkeys()?;
            if all.iter().any(|h| keys::same(&h.accelerator, new)) {
                return invalid("A dictation has this shortcut already.");
            }
        }
        let new = accelerator.map(|a| keys::normalize(&a));
        self.set_setting(ASK_HOTKEY.0.into(), new)
    }

    /// The keys and values are those of the Electron app. `None` gives the default back.
    pub fn set_setting(&self, key: String, value: Option<String>) -> Result<(), CoreError> {
        let fault = value
            .as_deref()
            .and_then(|v| servers::setting_fault(&key, v));
        if let Some(text) = fault {
            return Err(CoreError::Invalid {
                text: text.into_owned(),
            });
        }
        let db = self.0.db();
        db.set_setting(&key, value.as_deref()).map_err(database)?;
        if key == "history_retention_days" {
            db.purge_history().map_err(database)?;
        }
        drop(db); // a call that ends now can hold it
        if key == "mcp_enabled" && value.as_deref() == Some("false") {
            self.0.agents_off();
        }
        Ok(())
    }

    pub fn default_model(&self, kind: ModelKind) -> Result<Option<ModelChoice>, CoreError> {
        let model = self.0.db().default_model(self::kind(kind));
        Ok(model.map_err(database)?.map(|m| ModelChoice {
            provider: m.provider,
            id: m.id,
            name: m.name,
        }))
    }

    pub fn set_default_model(&self, kind: ModelKind, model: ModelChoice) -> Result<(), CoreError> {
        let model = Model {
            provider: model.provider,
            id: model.id,
            name: model.name,
        };
        let mut db = self.0.db();
        db.set_default_model(self::kind(kind), &model)
            .map_err(database)
    }

    /// False when the entry does not exist any more.
    pub fn remove_history(&self, id: i64) -> Result<bool, CoreError> {
        self.0.db().remove_history(id).map_err(database)
    }

    /// Newest first. `limit` is at most 200. `since`: UTC, `YYYY-MM-DD HH:MM:SS`.
    pub fn vocabulary(
        &self,
        search: String,
        limit: u32,
        offset: u32,
    ) -> Result<VocabularyPage, CoreError> {
        let page = self.0.db().vocabulary(&search, (limit, offset));
        let page = page.map_err(database)?;
        let entry = |v: openstyle_db::Vocabulary| VocabularyEntry {
            id: v.id,
            term: v.term,
            notes: v.notes,
            created_at: v.created_at,
            updated_at: v.updated_at,
        };
        Ok(VocabularyPage {
            items: page.items.into_iter().map(entry).collect(),
            total: page.total,
        })
    }

    pub fn add_vocabulary(&self, term: String, notes: Option<String>) -> Result<i64, CoreError> {
        let db = self.0.db();
        db.add_vocabulary(&term, notes.as_deref()).map_err(database)
    }

    /// `None` keeps what is there, and an empty note removes the note. False when the entry does not
    /// exist any more.
    pub fn change_vocabulary(
        &self,
        id: i64,
        term: Option<String>,
        notes: Option<String>,
    ) -> Result<bool, CoreError> {
        let db = self.0.db();
        db.change_vocabulary(id, term.as_deref(), notes.as_deref())
            .map_err(database)
    }

    /// The number of entries that are gone.
    pub fn remove_vocabulary(&self, ids: Vec<i64>) -> Result<u32, CoreError> {
        self.0.db().remove_vocabulary(&ids).map_err(database)
    }

    /// Newest first. `limit` is at most 200. `since`: UTC, `YYYY-MM-DD HH:MM:SS`.
    pub fn history(
        &self,
        search: String,
        since: Option<String>,
        limit: u32,
        offset: u32,
    ) -> Result<HistoryPage, CoreError> {
        let page = self
            .0
            .db()
            .history(&search, since.as_deref(), (limit, offset));
        let page = page.map_err(database)?;
        let entry = |h: openstyle_db::History| HistoryEntry {
            id: h.id,
            raw: h.raw_text,
            cleaned: h.cleaned_text,
            voice_provider: h.voice_provider,
            voice_model: h.voice_model,
            llm_provider: h.llm_provider,
            llm_model: h.llm_model,
            duration_ms: h.duration_ms,
            audio_ms: h.audio_duration_ms,
            fixes: h.fixes_count,
            cleanup_skipped: h.cleanup_skipped,
            language: h.language,
            created_at: h.created_at,
        };
        Ok(HistoryPage {
            items: page.items.into_iter().map(entry).collect(),
            total: page.total,
        })
    }
}
