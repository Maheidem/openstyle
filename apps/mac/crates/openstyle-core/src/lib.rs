//! What Swift can ask from the core.

use openstyle_db::{Db, electron};
pub use openstyle_model::{CoreError, FoundationStatus};
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock},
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
pub struct OpenstyleCore {
    dir: PathBuf,
    vec0: PathBuf,
    secrets: Arc<dyn SecretStore>,
}

fn data_dir(text: impl Into<String>) -> CoreError {
    CoreError::DataDir { text: text.into() }
}

#[uniffi::export]
impl OpenstyleCore {
    /// `data_dir` is an absolute path and has no default.
    /// A folder with the database of the released app is refused.
    /// `vec0` is the sqlite-vec library in the app. macOS loads it only with the signature of the app.
    #[uniffi::constructor]
    pub fn new(
        data_dir: String,
        vec0: String,
        secrets: Arc<dyn SecretStore>,
    ) -> Result<Arc<Self>, CoreError> {
        let dir = PathBuf::from(&data_dir);
        if !dir.is_absolute() {
            return Err(self::data_dir("give an absolute path"));
        }
        if dir.join("freestyle.db").exists() {
            return Err(self::data_dir("it holds the data of the released app"));
        }
        std::fs::create_dir_all(&dir).map_err(|e| self::data_dir(e.to_string()))?;
        Ok(Arc::new(Self {
            dir,
            vec0: vec0.into(),
            secrets,
        }))
    }

    pub fn ping(&self) -> String {
        "pong".into()
    }

    pub fn has_secret(&self, name: String) -> bool {
        self.secrets.get(name).is_some()
    }

    /// Opens the database on a thread of the core, away from the thread of the caller.
    pub async fn foundation_status(&self) -> Result<FoundationStatus, CoreError> {
        let (dir, vec0) = (self.dir.clone(), self.vec0.clone());
        let read = move || {
            let db = Db::open(&dir)?;
            electron::load_vec(&db.conn, &vec0)?;
            Ok(FoundationStatus {
                core_version: env!("CARGO_PKG_VERSION").into(),
                data_dir: dir.to_string_lossy().into_owned(),
                sqlite_version: openstyle_db::sqlite_version().into(),
                journal_mode: db.journal_mode()?,
                fts5: db.fts5()?,
                user_version: db.user_version()?,
                vec_version: electron::VEC_VERSION.into(), // load_vec refuses each other one
            })
        };
        match RT.spawn_blocking(read).await {
            Ok(status) => status.map_err(|e: electron::Error| CoreError::Database {
                text: e.to_string(),
            }),
            Err(e) => std::panic::resume_unwind(e.into_panic()),
        }
    }
}
