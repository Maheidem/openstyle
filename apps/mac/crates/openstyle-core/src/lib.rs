//! What Swift can ask from the core.

mod dictation;

use openstyle_db::{Db, Error, Model};
pub use openstyle_model::*;
use openstyle_providers::{cleanup::Cleanup, http, local, speech::Speech};
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex, MutexGuard},
    time::Duration,
};

uniffi::setup_scaffolding!("openstyle_core");

/// The core has its own threads: its work goes on when no window waits for it.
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
    fn get(&self, name: String) -> Option<String>;
    /// `None` removes the secret.
    fn set(&self, name: String, value: Option<String>);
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
    phase: Mutex<dictation::Phase>,
    running: Mutex<Vec<tokio::task::AbortHandle>>,
}

impl Core {
    fn running(&self) -> MutexGuard<'_, Vec<tokio::task::AbortHandle>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn db(&self) -> MutexGuard<'_, Db> {
        // After a panic, SQLite has rolled the transaction back, so the database is good.
        self.db.lock().unwrap_or_else(|e| e.into_inner())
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
        if dir.join("freestyle.db").exists() {
            return Err(self::data_dir("it holds the data of the released app"));
        }
        std::fs::create_dir_all(&dir).map_err(self::data_dir)?;
        let db = Db::open_or_create(&dir, vec0.as_ref()).map_err(database)?;
        db.purge_history().map_err(database)?;
        let http = http::Http::new(Duration::from_secs(2));
        let programs = local::Programs {
            mlx: programs.mlx_worker.map(Into::into),
            whisper: programs.whisper_server.map(Into::into),
            whisper_models: programs.whisper_models.map(Into::into),
            models: programs.hf_home.map(Into::into),
        };
        Ok(Arc::new(Self(Arc::new(Core {
            dir,
            db: Mutex::new(db),
            secrets,
            speech: Speech::new(http.clone(), programs.clone()),
            cleanup: Cleanup::new(http, programs),
            phase: Mutex::default(),
            running: Mutex::default(),
        }))))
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

    /// From a finished 16 kHz mono WAV recording to the text and the history.
    pub async fn dictate(
        &self,
        wav: Vec<u8>,
        options: DictationOptions,
    ) -> Result<Dictation, CoreError> {
        let core = self.0.clone();
        let work = RT.spawn(async move { core.dictate(wav, options).await });
        {
            let mut running = self.0.running();
            running.retain(|r| !r.is_finished());
            running.push(work.abort_handle());
        }
        match work.await {
            Ok(result) => result,
            Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
            Err(_) => Err(CoreError::Cancelled),
        }
    }

    /// Ends each running dictation with `Cancelled`. It leaves no row in the history.
    pub fn cancel_dictation(&self) {
        self.0.running().drain(..).for_each(|r| r.abort());
    }

    pub fn dictation_status(&self) -> DictationStatus {
        self.0.status()
    }

    /// Stops the dictation and the local models. The app calls it before it ends.
    pub fn stop(&self) {
        self.cancel_dictation();
        RT.block_on(async {
            tokio::join!(self.0.speech.stop(), self.0.cleanup.stop());
        });
    }

    pub fn setting(&self, key: String) -> Result<Option<String>, CoreError> {
        self.0.db().setting(&key).map_err(database)
    }

    /// The keys and values are those of the Electron app. `None` gives the default back.
    pub fn set_setting(&self, key: String, value: Option<String>) -> Result<(), CoreError> {
        let db = self.0.db();
        db.set_setting(&key, value.as_deref()).map_err(database)?;
        if key == "history_retention_days" {
            db.purge_history().map_err(database)?;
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

    /// Adds a server of the person and gives its id. A model of it is `server/<id>/<model>`.
    pub fn add_server(&self, address: String) -> Result<String, CoreError> {
        let key = http::server_key(&address).ok_or_else(|| CoreError::Invalid {
            text: "Write an address that starts with http:// or https://.".into(),
        })?;
        let base = http::server_base(&address);
        let base = base.strip_suffix("/v1").unwrap_or(&base);
        self.0.db().add_server(base, &key).map_err(database)
    }

    /// Newest first. `limit` is at most 200.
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

    /// False when the entry does not exist any more.
    pub fn change_vocabulary(
        &self,
        id: i64,
        term: String,
        notes: Option<String>,
    ) -> Result<bool, CoreError> {
        let db = self.0.db();
        db.change_vocabulary(id, &term, notes.as_deref())
            .map_err(database)
    }

    /// The number of entries that are gone.
    pub fn remove_vocabulary(&self, ids: Vec<i64>) -> Result<u32, CoreError> {
        self.0.db().remove_vocabulary(&ids).map_err(database)
    }

    /// Newest first. `limit` is at most 200.
    pub fn history(
        &self,
        search: String,
        limit: u32,
        offset: u32,
    ) -> Result<HistoryPage, CoreError> {
        let page = self.0.db().history(&search, (limit, offset));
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
            language: h.language,
            created_at: h.created_at,
        };
        Ok(HistoryPage {
            items: page.items.into_iter().map(entry).collect(),
            total: page.total,
        })
    }
}
