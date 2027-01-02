//! SQLite of the app, in schema 68 of the Electron app: the same tables and the same rows, so the
//! cutover changes no data. The caller gives every path. There is no default, so no test and no
//! development build can open the data of the released app by mistake.

pub mod agents;
pub mod ask;
pub mod enhance;
pub mod index;
pub mod library;
mod meetings;
pub mod overview;
pub mod people;
mod record;
pub mod runs;
mod store;
pub mod takeover;
pub mod threads;
mod transcript;

pub use meetings::{Event, Meeting, NewMeeting, Source, State};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior, backup::Backup};
use std::{path::Path, time::Duration};
pub use store::{History, Model, NewHistory, Page, Server, Vocabulary};
pub use transcript::{Label, Part, Segment, Speaker, SpeakerRow, Split};

/// Not `freestyle.db`: that file belongs to the Electron app until the cutover.
pub const FILE: &str = "openstyle-native.sqlite";
/// The version is in the table `schema_version`. `PRAGMA user_version` is 0 in this database.
pub const SCHEMA: i64 = 68;
/// The version that the Electron app ships and that wrote the `vec0` tables.
pub const VEC_VERSION: &str = "v0.1.9";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("{0}")]
    File(#[from] std::io::Error),
    #[error("the schema is {0} and not {SCHEMA}")]
    Schema(i64),
    #[error("sqlite-vec is {0} and not {VEC_VERSION}")]
    Vec(String),
    #[error("the database is damaged: {0}")]
    Damaged(String),
    /// The person can correct it.
    #[error("{0}")]
    Invalid(&'static str),
    /// There is a row with this id.
    #[error("{0}")]
    Exists(&'static str),
}

pub struct Db {
    pub conn: Connection,
}

impl Db {
    /// Opens the database of the native app in `dir`, and makes it the first time.
    pub fn open_or_create(dir: &Path, vec0: &Path) -> Result<Self, Error> {
        let file = dir.join(FILE);
        let mut conn = Connection::open(&file)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        load_vec(&conn, vec0)?;
        // One transaction: after a crash there is all of the schema or nothing.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let new = tx.query_row("SELECT count(*) = 0 FROM sqlite_schema", [], |r| r.get(0))?;
        if new {
            tx.execute_batch(include_str!("schema68.sql"))?;
        }
        tx.commit()?;
        drop(conn);
        Self::open(&file, vec0)
    }

    /// Opens an existing database. It never creates one, and it refuses each other schema version.
    pub fn open(file: &Path, vec0: &Path) -> Result<Self, Error> {
        let conn = Connection::open_with_flags(
            file,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_secs(5))?;
        // Before the first write of any kind: another version stays as it is.
        let version = schema_version(&conn)?;
        if version != SCHEMA {
            return Err(Error::Schema(version));
        }
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        load_vec(&conn, vec0)?;
        check_keys(&conn)?;
        Ok(Self { conn })
    }

    /// Copies all committed rows, also those that are still in the WAL, into a new file and checks it.
    pub fn back_up(&self, to: &Path) -> Result<(), Error> {
        std::fs::File::create_new(to)?; // never over an older backup
        let mut copy = Connection::open(to)?;
        copy_all(&self.conn, &mut copy)?;
        check(&copy)
    }

    /// Runs `step` in one transaction. After an error, the database is as it was before.
    pub fn migrate(
        &mut self,
        to: i64,
        step: impl FnOnce(&Transaction) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        step(&tx)?;
        tx.execute("UPDATE schema_version SET version = ?1 WHERE id = 1", [to])?;
        check(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Puts a backup back. SQLite writes it as one transaction: no old `-wal` file can mix with it.
    pub fn restore(&mut self, from: &Path) -> Result<(), Error> {
        let source = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        check(&source)?;
        copy_all(&source, &mut self.conn)?;
        check(&self.conn)
    }

    pub fn journal_mode(&self) -> Result<String, Error> {
        Ok(self
            .conn
            .pragma_query_value(None, "journal_mode", |r| r.get(0))?)
    }

    pub fn schema_version(&self) -> Result<i64, Error> {
        Ok(schema_version(&self.conn)?)
    }
}

fn schema_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT version FROM schema_version WHERE id = 1", [], |r| {
        r.get(0)
    })
}

fn copy_all(from: &Connection, to: &mut Connection) -> rusqlite::Result<()> {
    // All pages in one step: a writer cannot change the source between two steps.
    Backup::new(from, to)?.run_to_completion(i32::MAX, Duration::from_millis(50), None)
}

/// SQLite's own check of pages and indexes, and the foreign keys.
pub fn check(conn: &Connection) -> Result<(), Error> {
    let text: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if text != "ok" {
        return Err(Error::Damaged(text));
    }
    check_keys(conn)
}

/// A row that belongs to a row that is gone.
fn check_keys(conn: &Connection) -> Result<(), Error> {
    if conn.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(Error::Damaged("a foreign key has no row".into()));
    }
    Ok(())
}

/// Loads `vec0.dylib`, then turns the loading of extensions off again.
fn load_vec(conn: &Connection, vec0: &Path) -> Result<(), Error> {
    // SAFETY: this runs native code from the file. The caller gives the library of the app itself.
    unsafe {
        let _guard = rusqlite::LoadExtensionGuard::new(conn)?;
        // SQLite adds ".dylib" itself, and its error tells only about the last name that it tried.
        // With the full name, that is "vec0.dylib.dylib", and the real cause stays hidden.
        conn.load_extension(vec0.with_extension(""), None::<&str>)?;
    }
    let version: String = conn.query_row("SELECT vec_version()", [], |r| r.get(0))?;
    if version != VEC_VERSION {
        return Err(Error::Vec(version));
    }
    Ok(())
}

pub fn sqlite_version() -> &'static str {
    rusqlite::version()
}
