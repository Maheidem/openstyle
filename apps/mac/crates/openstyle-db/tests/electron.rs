//! Spike 0.1: Rust and the Electron app on the same database. The server code of the Electron app
//! makes the database in a temporary folder (tools/electron-db). All data is fictional.

use openstyle_db::{Db, Error, Model, NewHistory, SCHEMA, check};
use rusqlite::{Connection, params};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const MODEL: &str = "fictional-embedder";

fn vec0() -> PathBuf {
    Path::new(ROOT)
        .join("../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib")
        .canonicalize()
        .expect("run pnpm install first")
}

fn node(args: &[&str]) -> String {
    let out = Command::new("node")
        .arg(Path::new(ROOT).join("tools/electron-db/electron-db.mjs"))
        .args(args)
        .env("TMPDIR", std::env::temp_dir()) // Node has another default than Rust
        .output()
        .expect("node");
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    String::from_utf8(out.stdout).unwrap()
}

struct Case {
    dir: tempfile::TempDir,
}

impl Case {
    fn new(chunks: u32) -> Self {
        let case = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        node(&["make", case.file().to_str().unwrap(), &chunks.to_string()]);
        case
    }
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn file(&self) -> PathBuf {
        self.path("freestyle.db")
    }
    fn open(&self) -> Db {
        Db::open(&self.file(), &vec0()).unwrap()
    }
    /// What the server code of the Electron app reads.
    fn electron(&self) -> serde_json::Value {
        let out = node(&["check", self.file().to_str().unwrap()]);
        serde_json::from_str(out.lines().last().unwrap()).unwrap()
    }
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// The same rule as `vector` in electron-db.mjs.
fn vector(id: i64) -> Vec<u8> {
    (0..768)
        .map(|i| (((id * 31 + i * i * (id % 7 + 1)) % 255) - 127) as i8 as u8)
        .collect()
}

fn nearest(conn: &Connection, id: i64, k: i64, folder: Option<&str>) -> Vec<(i64, f64)> {
    conn.prepare(
        "SELECT chunk_id, distance FROM meeting_chunk_vec
          WHERE embedding MATCH vec_int8(?1) AND k = ?2 AND model_id = ?3
            AND folder_id = coalesce(?4, folder_id) ORDER BY distance",
    )
    .unwrap()
    .query_map(params![vector(id), k, MODEL, folder], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

fn write_chunk(conn: &Connection, id: i64, folder: &str, meeting: &str, text: &str) {
    conn.execute(
        "INSERT INTO meeting_chunks (id, meeting_id, ordinal, segment_ids, char_start, token_estimate, text_hash, model_id, created_at)
         VALUES (?1, ?2, ?1, '[]', 0, 10, 'rust', ?3, 1)",
        params![id, meeting, MODEL],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO meeting_chunk_vec (chunk_id, folder_id, embedding, meeting_id, model_id)
         VALUES (?1, ?2, vec_int8(?3), ?4, ?5)",
        params![id, folder, vector(id), meeting, MODEL],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO meeting_chunks_fts (rowid, text, title) VALUES (?1, ?2, '')",
        params![id, text],
    )
    .unwrap();
}

#[test]
fn reads_what_the_electron_app_wrote() {
    let case = Case::new(200);
    let db = case.open();
    assert_eq!(db.schema_version().unwrap(), 68);
    assert_eq!(
        count(&db.conn, "PRAGMA user_version"),
        0,
        "the Electron app does not use it"
    );
    check(&db.conn).unwrap();
    for (table, rows) in [
        ("meetings", 3),
        ("meeting_segments", 12),
        ("meeting_chunks", 200),
        ("meeting_chunk_vec", 200),
        ("vocabulary", 2),
        ("transcription_history", 2),
    ] {
        assert_eq!(
            count(&db.conn, &format!("SELECT count(*) FROM {table}")),
            rows,
            "{table}"
        );
    }
    // trigram: a part of a word. unicode61: a word without its accents.
    assert_eq!(
        count(
            &db.conn,
            "SELECT rowid FROM transcription_history_fts WHERE transcription_history_fts MATCH 'rasso'"
        ),
        1
    );
    assert_eq!(
        count(
            &db.conn,
            "SELECT rowid FROM meeting_chunks_fts WHERE meeting_chunks_fts MATCH 'decisao gravacao'"
        ),
        7
    );
    let hits = nearest(&db.conn, 42, 5, None);
    assert_eq!((hits[0].0, hits.len()), (42, 5));
    assert!(hits[0].1.abs() < 1e-5, "the same vector: {}", hits[0].1);
}

#[test]
fn the_electron_app_reads_what_rust_wrote() {
    let case = Case::new(200);
    let db = case.open();
    write_chunk(&db.conn, 201, "f1", "m1", "uma zebra no farol");
    // The triggers of the Electron schema fill the index of the history.
    db.conn
        .execute_batch(
            "INSERT INTO transcription_history (raw_text, voice_provider, voice_model) VALUES ('a zebra', 'local', 'x');
             UPDATE transcription_history SET raw_text = 'nada' WHERE id = 1;
             INSERT INTO vocabulary (term) VALUES ('Rust');
             DELETE FROM meeting_chunk_vec WHERE chunk_id = 1;
             DELETE FROM meeting_chunks_fts WHERE rowid = 1;
             DELETE FROM meeting_chunks WHERE id = 1;",
        )
        .unwrap();
    assert_eq!(nearest(&db.conn, 201, 1, None)[0].0, 201);
    drop(db);
    let seen = case.electron();
    assert_eq!(
        seen,
        serde_json::json!({
            "schema": 68, "integrity": "ok", "chunks": 200, "vectors": 200, "last_chunk": 201,
            "nearest": [201], "words": [201], "part_of_word": [3],
            "terms": ["Openstyle", "farol", "Rust"],
        })
    );
}

/// A folder is a partition of vec0. SQLite cannot change it in place: delete and insert.
#[test]
fn a_vector_moves_to_another_folder_with_delete_and_insert() {
    let case = Case::new(30);
    let db = case.open();
    assert!(
        db.conn
            .execute(
                "UPDATE meeting_chunk_vec SET folder_id = 'f1' WHERE chunk_id = 2",
                []
            )
            .is_err()
    );
    assert!(
        nearest(&db.conn, 2, 30, Some("f1"))
            .iter()
            .all(|h| h.0 != 2)
    );
    let (bytes, meeting): (Vec<u8>, String) = db
        .conn
        .query_row(
            "SELECT embedding, meeting_id FROM meeting_chunk_vec WHERE chunk_id = 2",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(bytes, vector(2), "Rust and JavaScript give the same bytes");
    db.conn
        .execute("DELETE FROM meeting_chunk_vec WHERE chunk_id = 2", [])
        .unwrap();
    db.conn
        .execute(
            "INSERT INTO meeting_chunk_vec (chunk_id, folder_id, embedding, meeting_id, model_id) VALUES (2, 'f1', vec_int8(?1), ?2, ?3)",
            params![bytes, meeting, MODEL],
        )
        .unwrap();
    assert_eq!(nearest(&db.conn, 2, 1, Some("f1"))[0].0, 2);
}

#[test]
fn a_backup_has_the_wal_and_a_file_copy_does_not() {
    let case = Case::new(30);
    let db = case.open();
    db.conn
        .pragma_update(None, "wal_autocheckpoint", 0)
        .unwrap();
    write_chunk(&db.conn, 31, "", "m3", "somente no wal");
    db.back_up(&case.path("backup.db")).unwrap();
    std::fs::copy(case.file(), case.path("only-the-main-file.db")).unwrap();
    let rows = |name: &str| {
        let copy = Db::open(&case.path(name), &vec0()).unwrap();
        (
            count(&copy.conn, "SELECT count(*) FROM meeting_chunks"),
            nearest(&copy.conn, 31, 1, None)[0].0,
        )
    };
    assert_eq!(rows("backup.db"), (31, 31));
    assert_eq!(
        rows("only-the-main-file.db").0,
        30,
        "a copy of the main file loses rows"
    );
    assert!(
        db.back_up(&case.path("backup.db")).is_err(),
        "never over an older backup"
    );
}

fn add_things(tx: &rusqlite::Transaction) -> Result<(), Error> {
    tx.execute_batch(
        "ALTER TABLE meetings ADD COLUMN native_note TEXT;
         CREATE TABLE native_only (id INTEGER PRIMARY KEY);
         UPDATE meetings SET native_note = 'x';",
    )?;
    Ok(tx
        .execute("DELETE FROM meeting_chunk_vec WHERE chunk_id = 5", [])
        .map(drop)?)
}

fn is_as_before(db: &Db) {
    check(&db.conn).unwrap();
    assert_eq!(db.schema_version().unwrap(), SCHEMA);
    assert_eq!(
        count(
            &db.conn,
            "SELECT count(*) FROM sqlite_schema WHERE name = 'native_only' OR sql LIKE '%native_note%'"
        ),
        0
    );
    assert_eq!(nearest(&db.conn, 5, 1, None)[0].0, 5);
}

#[test]
fn a_failed_migration_changes_nothing() {
    let case = Case::new(30);
    let mut db = case.open();
    let failed = db.migrate(69, |tx| {
        add_things(tx)?;
        Ok(tx.execute_batch("INSERT INTO no_such_table VALUES (1)")?)
    });
    assert!(failed.is_err());
    is_as_before(&db);
    // A foreign key that points to nothing also stops the commit.
    db.conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
    let failed = db.migrate(69, |tx| {
        add_things(tx)?;
        Ok(tx.execute_batch("DELETE FROM meetings WHERE id = 'm1'")?)
    });
    assert!(matches!(failed, Err(Error::Damaged(_))), "{failed:?}");
    is_as_before(&db);
    drop(db);
    assert_eq!(case.electron()["integrity"], "ok");
}

#[test]
fn a_backup_undoes_a_finished_migration() {
    let case = Case::new(30);
    let mut db = case.open();
    db.back_up(&case.path("backup.db")).unwrap();
    db.migrate(69, add_things).unwrap();
    assert_eq!(db.schema_version().unwrap(), 69);
    assert_ne!(nearest(&db.conn, 5, 1, None)[0].0, 5);
    db.restore(&case.path("backup.db")).unwrap();
    is_as_before(&db);
    drop(db);
    let seen = case.electron();
    assert_eq!(
        (&seen["schema"], &seen["vectors"]),
        (&68.into(), &30.into())
    );
}

#[test]
fn refuses_another_schema_and_a_missing_file() {
    let case = Case::new(1);
    assert!(Db::open(&case.path("missing.db"), &vec0()).is_err());
    assert!(!case.path("missing.db").exists());
    case.open().migrate(67, |_| Ok(())).unwrap();
    assert!(matches!(
        Db::open(&case.file(), &vec0()),
        Err(Error::Schema(67))
    ));
}

/// A new database of this app has the same tables, indexes and triggers as one of the Electron app.
#[test]
fn a_new_database_is_that_of_the_electron_app() {
    let case = Case::new(1);
    let folder = tempfile::tempdir().unwrap();
    let own = Db::open_or_create(folder.path(), &vec0()).unwrap();
    let parts = |db: &Db| -> Vec<(String, String, Option<String>)> {
        let sql = "SELECT type, name, sql FROM sqlite_schema ORDER BY type, name";
        let mut query = db.conn.prepare(sql).unwrap();
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
        let parts: Vec<_> = rows.unwrap().map(Result::unwrap).collect();
        let lines = |s: String| {
            s.trim_end()
                .lines()
                .map(str::trim_end)
                .collect::<Vec<_>>()
                .join("\n")
        };
        parts
            .into_iter()
            .map(|(t, n, s): (_, _, Option<String>)| (t, n, s.map(lines)))
            .collect()
    };
    let (own, electron) = (parts(&own), parts(&case.open()));
    assert!(own.len() > 90);
    let differ: Vec<_> = own.iter().zip(&electron).filter(|(a, b)| a != b).collect();
    assert!(differ.is_empty(), "{differ:#?}");
    assert_eq!(own.len(), electron.len());
}

/// The dictation rows of this app as the server code of the Electron app reads them.
#[test]
fn the_electron_app_reads_a_dictation_of_rust() {
    let case = Case::new(1);
    let mut db = case.open();
    db.set_setting("languages", Some(r#"["pt","en"]"#)).unwrap();
    db.set_setting("theme", Some("dark")).unwrap();
    db.set_setting("theme", None).unwrap();
    db.add_vocabulary(" Fluxograma ", Some("a chart")).unwrap();
    let model = |id: &str| Model {
        provider: "server".into(),
        id: id.into(),
        name: "N".into(),
    };
    db.set_default_model("voice", &model("server/a/old"))
        .unwrap();
    db.set_default_model("voice", &model("server/a/new"))
        .unwrap();
    let (id, url) = (db.new_server_id().unwrap(), "http://127.0.0.1:1");
    db.add_server(&id, url, url).unwrap();
    assert_eq!(db.server_with(url).unwrap(), Some(id.clone()));
    let row = NewHistory {
        raw_text: "um a zebra".into(),
        cleaned_text: Some("A zebra.".into()),
        voice_provider: "server".into(),
        voice_model: "server/a/new".into(),
        audio_duration_ms: 1500,
        fixes_count: 3,
        cleanup_skipped: Some("model_missing".into()),
        language: Some("pt".into()),
        ..NewHistory::default()
    };
    assert_eq!(db.save_history(&row).unwrap(), Some(3));
    drop(db);
    let out = node(&["dictation", case.file().to_str().unwrap()]);
    let seen: serde_json::Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
    assert_eq!(
        seen,
        serde_json::json!({
            "languages": ["pt", "en"], "theme": null, "fixes": 3,
            "vocabulary": [
                { "term": "Fluxograma", "notes": "a chart" },
                { "term": "Openstyle", "notes": null }, { "term": "farol", "notes": null },
            ],
            "voice": { "provider": "server", "model_id": "server/a/new", "model_name": "N" },
            "server": { "id": id, "base_url": "http://127.0.0.1:1", "api_key": null,
                        "flavor": null, "server_key": "http://127.0.0.1:1" },
            "history": { "raw_text": "um a zebra", "cleaned_text": "A zebra.", "language": "pt",
                         "voice_model": "server/a/new", "audio_duration_ms": 1500, "fixes_count": 3, "cleanup_skipped": "model_missing" },
        })
    );
}

/// Prints the times for the evidence note: cargo nextest run --run-ignored only --no-capture times
#[test]
#[ignore = "a measurement, not a check"]
fn times() {
    let case = Case::new(20_000);
    let size = std::fs::metadata(case.file()).unwrap().len() / 1024 / 1024;
    println!("SQLite {}, 20000 chunks, {size} MB", rusqlite::version());
    let time = |name: &str, f: &mut dyn FnMut()| {
        let start = Instant::now();
        f();
        println!("{name}: {:.1} ms", start.elapsed().as_secs_f64() * 1000.0);
    };
    let mut db = case.open();
    time("open with vec0", &mut || drop(case.open()));
    time("20 nearest of all", &mut || {
        nearest(&db.conn, 42, 20, None);
    });
    time("20 nearest in one folder", &mut || {
        nearest(&db.conn, 42, 20, Some("f1"));
    });
    time("word search", &mut || {
        count(
            &db.conn,
            "SELECT rowid FROM meeting_chunks_fts WHERE meeting_chunks_fts MATCH 'girafa'",
        );
    });
    time("write one chunk", &mut || {
        write_chunk(&db.conn, 20_001, "f1", "m1", "zebra")
    });
    time("backup and check", &mut || {
        db.back_up(&case.path("b.db")).unwrap()
    });
    time("migration and check", &mut || {
        db.migrate(69, add_things).unwrap()
    });
    time("restore and check", &mut || {
        db.restore(&case.path("b.db")).unwrap()
    });
}

/// A row that belongs to a meeting that is gone: nothing works with such a file.
#[test]
fn a_file_with_a_damaged_key() {
    let case = Case::new(3);
    let dir = case.file().parent().unwrap().to_owned();
    std::fs::copy(case.file(), dir.join(openstyle_db::FILE)).unwrap();
    let file = dir.join(openstyle_db::FILE);
    drop(Db::open_or_create(&dir, &vec0()).unwrap());
    let db = Db::open(&file, &vec0()).unwrap();
    db.conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
    db.conn
        .execute("DELETE FROM meetings WHERE id = 'm1'", [])
        .unwrap();
    drop(db);
    for opened in [Db::open(&file, &vec0()), Db::open_or_create(&dir, &vec0())] {
        assert!(matches!(opened.err(), Some(Error::Damaged(_))));
    }
}

/// A name that came after the new labels is about one of them.
#[test]
fn a_name_after_the_new_labels() {
    let case = Case::new(3);
    let mut db = case.open();
    db.conn.execute("DELETE FROM meeting_speakers", []).unwrap();
    db.confirm_voice("m1", "1", "Before", 5).unwrap();
    let seen = db.speaker_rows("m1").unwrap();
    db.confirm_voice("m1", "2", "After", 6).unwrap();
    let mut carried = seen[0].clone();
    carried.label = "2".into();
    let lost = vec!["After".to_owned(), "Tom".to_owned()];
    db.keep_speakers("m1", &[carried], lost, &seen).unwrap();
    let left = db.speaker_rows("m1").unwrap();
    let left: Vec<_> = left
        .iter()
        .map(|r| (&*r.label, r.name.as_deref()))
        .collect();
    assert_eq!(left, [("2", Some("After"))]);
    assert_eq!(db.lost_names("m1").unwrap(), ["Tom"]);
}
