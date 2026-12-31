//! SQLite of the native app. The caller always gives the folder: there is no default path,
//! so no test and no development build can open the data of the released app by mistake.

pub mod electron;

pub use rusqlite::Error;
use rusqlite::{Connection, Result};
use std::{path::Path, time::Duration};

/// Not `freestyle.db`: that file belongs to the Electron app until the cutover.
pub const FILE: &str = "openstyle-native.sqlite";

pub struct Db {
    pub conn: Connection,
}

impl Db {
    /// Opens or creates the database in `dir`. The pragmas are the same as in the Electron app.
    pub fn open(dir: &Path) -> Result<Self> {
        let conn = Connection::open(dir.join(FILE))?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Ok(Self { conn })
    }

    pub fn journal_mode(&self) -> Result<String> {
        self.conn
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
    }

    pub fn user_version(&self) -> Result<i64> {
        self.conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
    }

    pub fn set_user_version(&self, version: i64) -> Result<()> {
        self.conn.pragma_update(None, "user_version", version)
    }

    /// True when this SQLite build has FTS5.
    pub fn fts5(&self) -> Result<bool> {
        self.conn
            .query_row("SELECT sqlite_compileoption_used('ENABLE_FTS5')", [], |r| {
                r.get(0)
            })
    }
}

pub fn sqlite_version() -> &'static str {
    rusqlite::version()
}
