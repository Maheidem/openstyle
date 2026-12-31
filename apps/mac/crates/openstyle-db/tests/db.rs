use openstyle_db::{Db, FILE};
use rusqlite::{Connection, backup::Backup};
use std::time::Duration;

#[test]
fn opens_in_wal_mode_in_the_given_folder_only() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let db = Db::open(a.path()).unwrap();
    db.conn.execute_batch("CREATE TABLE t (x)").unwrap();
    assert_eq!(db.journal_mode().unwrap(), "wal");
    assert!(a.path().join(FILE).exists());
    assert!(
        !b.path().join(FILE).exists(),
        "another folder stays untouched"
    );
}

#[test]
fn keeps_the_user_version() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path()).unwrap();
    assert_eq!(db.user_version().unwrap(), 0);
    db.set_user_version(7).unwrap();
    drop(db);
    assert_eq!(Db::open(dir.path()).unwrap().user_version().unwrap(), 7);
}

/// The two tokenizers that schema 68 of the Electron app uses.
#[test]
fn searches_with_both_fts5_tokenizers() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path()).unwrap();
    assert!(db.fts5().unwrap());
    db.conn
        .execute_batch(
            "CREATE VIRTUAL TABLE tri USING fts5(t, tokenize='trigram');
             CREATE VIRTUAL TABLE uni USING fts5(t, content='', contentless_delete=1, tokenize='unicode61 remove_diacritics 2');
             INSERT INTO tri VALUES ('transcription');
             INSERT INTO uni(rowid, t) VALUES (1, 'reunião de gravação');",
        )
        .unwrap();
    let count = |sql: &str| db.conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(
        count("SELECT count(*) FROM tri WHERE tri MATCH 'script'"),
        1,
        "a part of a word"
    );
    assert_eq!(
        count("SELECT count(*) FROM uni WHERE uni MATCH 'gravacao'"),
        1,
        "without accents"
    );
}

#[test]
fn a_backup_has_the_rows_that_are_still_in_the_wal() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path()).unwrap();
    db.conn
        .execute_batch(
            "PRAGMA wal_autocheckpoint = 0; CREATE TABLE t (x); INSERT INTO t VALUES (42);",
        )
        .unwrap();
    let mut copy = Connection::open(dir.path().join("copy.sqlite")).unwrap();
    Backup::new(&db.conn, &mut copy)
        .unwrap()
        .run_to_completion(100, Duration::ZERO, None)
        .unwrap();
    let x: i64 = copy.query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
    assert_eq!(x, 42);
}
