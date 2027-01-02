//! The first start after the Electron app, and the way back. The server code of the Electron app makes the data and reads it
//! afterwards (tools/electron-db). All data is fictional.

use openstyle_db::{
    Db, Error, FILE,
    takeover::{Took, take_over},
};
use rusqlite::Connection;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn vec0() -> PathBuf {
    let file = Path::new(ROOT).join("../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
    file.canonicalize().expect("run pnpm install first")
}

fn node(mode: &str, file: &Path) -> String {
    let out = Command::new("node")
        .arg(Path::new(ROOT).join("tools/electron-db/electron-db.mjs"))
        .arg(mode)
        .arg(file)
        .env("TMPDIR", std::env::temp_dir())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .last()
        .unwrap_or_default()
        .into()
}

struct Case(tempfile::TempDir);

impl Case {
    fn new() -> Self {
        let case = Self(tempfile::tempdir().unwrap());
        node("make", &case.path("freestyle.db"));
        case
    }
    fn dir(&self) -> &Path {
        self.0.path()
    }
    fn path(&self, name: &str) -> PathBuf {
        self.dir().join(name)
    }
    fn take(&self) -> Result<Took, Error> {
        take_over(self.dir(), &vec0())
    }
    fn open(&self) -> Db {
        Db::open_or_create(self.dir(), &vec0()).unwrap()
    }
    /// Each file of the Electron app with its bytes.
    fn old(&self) -> BTreeMap<String, Vec<u8>> {
        let all = fs::read_dir(self.dir()).unwrap().map(|e| e.unwrap());
        let old = all.filter(|e| !e.file_name().to_string_lossy().contains("openstyle"));
        old.map(|e| {
            (
                e.file_name().to_string_lossy().into(),
                fs::read(e.path()).unwrap(),
            )
        })
        .collect()
    }
    fn names(&self) -> Vec<String> {
        let all = fs::read_dir(self.dir()).unwrap();
        let mut all: Vec<String> = all
            .map(|e| e.unwrap().file_name().to_string_lossy().into())
            .collect();
        all.sort();
        all
    }
}

fn setting(db: &Db, key: &str) -> Option<String> {
    db.setting(key).unwrap()
}

/// All rows of all tables, as text. Not those that the takeover adds.
fn rows(conn: &Connection) -> BTreeMap<String, Vec<String>> {
    let mut names = conn.prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND sql NOT LIKE 'CREATE VIRTUAL%'").unwrap();
    let names: Vec<String> = names
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let all = names.into_iter().map(|name| {
        let ours = if name == "settings" {
            "WHERE key NOT LIKE 'native_%' AND key NOT LIKE 'app_%'"
        } else {
            ""
        };
        let mut query = conn
            .prepare(&format!("SELECT * FROM \"{name}\" {ours}"))
            .unwrap();
        let count = query.column_count();
        let text = query.query_map([], |r| {
            Ok((0..count)
                .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
                .collect::<Vec<_>>()
                .join("|"))
        });
        let mut text: Vec<String> = text.unwrap().map(Result::unwrap).collect();
        text.sort();
        (name, text)
    });
    all.collect()
}

#[test]
fn all_rows_come_and_no_byte_of_the_old_files_changes() {
    let case = Case::new();
    let settings = r#"{"autoUpdate":false,"updateChannel":"dev","pillPosition":"top-right","serverToken":"secret"}"#;
    fs::write(case.path("settings.json"), settings).unwrap();
    // A row that is only in the WAL, because the Electron app is still open.
    let electron = Connection::open(case.path("freestyle.db")).unwrap();
    electron.execute_batch("PRAGMA journal_mode = WAL; INSERT INTO settings (key, value) VALUES ('owner_name', 'Zoe');").unwrap();
    assert!(fs::metadata(case.path("freestyle.db-wal")).unwrap().len() > 0);
    let wanted = rows(&electron);
    let before = case.old();
    assert!(wanted.values().map(Vec::len).sum::<usize>() > 200);

    assert_eq!(case.take().unwrap(), Took::Data);
    assert!(case.old() == before, "a byte changed");
    let db = case.open();
    assert_eq!(rows(&db.conn), wanted);
    assert_eq!(setting(&db, "owner_name").as_deref(), Some("Zoe"));
    let own = [
        "app_auto_update",
        "app_update_channel",
        "app_pill_position",
        "native_setup_done",
    ]
    .map(|k| setting(&db, k).unwrap());
    assert_eq!(own, ["false", "dev", "top-right", "true"]);
    assert!(
        !fs::read(case.path(FILE))
            .unwrap()
            .windows(6)
            .any(|w| w == b"secret")
    );
    // The next starts take nothing, also after the Electron app closed its file.
    db.set_setting("theme", Some("dark")).unwrap();
    drop(db);
    assert_eq!(case.take().unwrap(), Took::Nothing);
    assert_eq!(setting(&case.open(), "theme").as_deref(), Some("dark"));
    assert!(!case.names().iter().any(|n| n.contains("takeover")));
}

/// This app worked, and the person goes back. The Electron app reads what it had, and nothing of this app.
#[test]
fn the_way_back_to_the_electron_app() {
    let case = Case::new();
    let (before, reads) = (case.old(), node("check", &case.path("freestyle.db")));
    // The check of the Electron app opens the file, so only now the real one begins.
    let before = if case.old() == before {
        before
    } else {
        case.old()
    };
    assert_eq!(case.take().unwrap(), Took::Data);
    let db = case.open();
    db.conn.execute_batch("DELETE FROM meeting_segments; UPDATE meetings SET title = 'Changed here'; DELETE FROM vocabulary;").unwrap();
    drop(db);
    assert_eq!(case.old(), before);
    assert_eq!(node("check", &case.path("freestyle.db")), reads);

    // It works there, and then this app comes again: the newest work counts, and the other one stays in a file.
    let electron = Connection::open(case.path("freestyle.db")).unwrap();
    electron
        .execute(
            "INSERT INTO settings (key, value) VALUES ('owner_name', 'After the way back')",
            [],
        )
        .unwrap();
    drop(electron);
    let old = case.old();
    let Took::Again(aside) = case.take().unwrap() else {
        panic!("it took nothing")
    };
    assert_eq!(case.old(), old);
    let db = case.open();
    assert_eq!(
        setting(&db, "owner_name").as_deref(),
        Some("After the way back")
    );
    let titles = |c: &Connection| {
        c.query_row(
            "SELECT count(*) FROM meetings WHERE title = 'Changed here'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert_eq!(titles(&db.conn), 0);
    assert!(titles(&Connection::open(aside).unwrap()) > 0);
    drop(db);
    assert_eq!(case.take().unwrap(), Took::Nothing);
}

#[test]
fn a_fault_leaves_nothing_half() {
    // No Electron app: a new person.
    let empty = Case(tempfile::tempdir().unwrap());
    assert_eq!(empty.take().unwrap(), Took::Nothing);
    assert!(empty.names().is_empty());

    for (what, sql) in [
        ("older", "UPDATE schema_version SET version = 60"),
        ("newer", "UPDATE schema_version SET version = 69"),
        (
            "key",
            "PRAGMA foreign_keys = OFF; INSERT INTO meeting_tags (meeting_id, tag_id, source, created_at) VALUES ('gone', 99, 'user', 1)",
        ),
    ] {
        let case = Case::new();
        Connection::open(case.path("freestyle.db"))
            .unwrap()
            .execute_batch(sql)
            .unwrap();
        let before = case.old();
        let fault = case.take().unwrap_err();
        match what {
            "older" => assert!(matches!(fault, Error::Schema(60))),
            "newer" => assert!(matches!(fault, Error::Schema(69))),
            _ => assert!(matches!(fault, Error::Damaged(_)), "{fault}"),
        }
        assert_eq!(case.old(), before, "{what}");
        assert!(
            !case.names().iter().any(|n| n.contains("openstyle")),
            "{what}: {:?}",
            case.names()
        );
    }
    // A damaged file, and a crash in the middle of an earlier try.
    let case = Case::new();
    fs::create_dir(case.path(".openstyle-takeover")).unwrap();
    fs::write(case.path(".openstyle-takeover/new"), "half").unwrap();
    assert_eq!(case.take().unwrap(), Took::Data);
    let case = Case::new();
    let mut bytes = fs::read(case.path("freestyle.db")).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle..middle + 20_000].fill(0xff);
    fs::write(case.path("freestyle.db"), &bytes).unwrap();
    assert!(case.take().is_err());
    assert_eq!(fs::read(case.path("freestyle.db")).unwrap(), bytes);
    assert!(!case.path(FILE).exists());
}

/// The Electron app crashed: its newest rows are only in the WAL, and nobody has the file open. Whoever opens it with
/// SQLite now moves these rows and removes the WAL. This app must not.
#[test]
fn after_a_crash_of_the_electron_app() {
    let (open, case) = (Case::new(), Case(tempfile::tempdir().unwrap()));
    let electron = Connection::open(open.path("freestyle.db")).unwrap();
    let sql = "PRAGMA journal_mode = WAL; INSERT INTO settings (key, value) VALUES ('owner_name', 'Zoe');";
    electron.execute_batch(sql).unwrap();
    for name in ["freestyle.db", "freestyle.db-wal"] {
        fs::write(case.path(name), fs::read(open.path(name)).unwrap()).unwrap();
    }
    let before = case.old();
    assert_eq!(before.len(), 2);
    assert_eq!(case.take().unwrap(), Took::Data);
    assert!(case.old() == before, "the old files changed");
    let db = case.open();
    assert_eq!(setting(&db, "owner_name").as_deref(), Some("Zoe"));
    assert_eq!(rows(&db.conn), rows(&electron));
}
