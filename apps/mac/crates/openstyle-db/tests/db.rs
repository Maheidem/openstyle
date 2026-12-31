use openstyle_db::{Db, Error, FILE, NewHistory, check};
use std::path::PathBuf;

fn vec0() -> PathBuf {
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
    )
    .into()
}

fn new() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_or_create(dir.path(), &vec0()).unwrap();
    (dir, db)
}

#[test]
fn makes_schema_68_one_time_and_in_the_given_folder_only() {
    let other = tempfile::tempdir().unwrap();
    let (dir, db) = new();
    assert_eq!(db.schema_version().unwrap(), 68);
    assert_eq!(db.journal_mode().unwrap(), "wal");
    check(&db.conn).unwrap();
    db.set_setting("theme", Some("dark")).unwrap();
    drop(db);
    let db = Db::open_or_create(dir.path(), &vec0()).unwrap();
    assert_eq!(db.setting("theme").unwrap().as_deref(), Some("dark"));
    assert_eq!(db.settings().unwrap().len(), 1);
    assert!(!other.path().join(FILE).exists());
}

#[test]
fn vocabulary_rows() {
    let (_dir, mut db) = new();
    let id = db.add_vocabulary(" Ana ", Some(" ")).unwrap();
    db.add_vocabulary("Openstyle", Some("the app")).unwrap();
    for wrong in ["", "  ", "Ana", &"x".repeat(201)] {
        assert!(
            matches!(db.add_vocabulary(wrong, None), Err(Error::Invalid(_))),
            "{wrong}"
        );
    }
    let page = db.vocabulary("", (50, 0)).unwrap();
    assert_eq!(
        (page.total, page.items[0].term.as_str()),
        (2, "Openstyle"),
        "newest first"
    );
    assert_eq!(page.items[1].notes, None);
    assert_eq!(
        db.vocabulary("app", (50, 0)).unwrap().total,
        1,
        "also in the notes"
    );
    assert_eq!(db.vocabulary("", (1, 1)).unwrap().items[0].id, id);
    assert_eq!(
        db.vocabulary_terms()
            .unwrap()
            .iter()
            .map(|(term, _)| term.as_str())
            .collect::<Vec<_>>(),
        ["Openstyle", "Ana"],
        "the longest first"
    );
    assert!(
        db.change_vocabulary(id, Some("Ana Lima"), Some(" a person "))
            .unwrap()
    );
    let row = |db: &Db| {
        let row = db.vocabulary("Ana", (1, 0)).unwrap().items.remove(0);
        (row.term, row.notes)
    };
    let note = Some("a person".to_owned());
    assert_eq!(row(&db), ("Ana Lima".into(), note.clone()));
    // Only the term, then only the note. The other part stays.
    assert!(db.change_vocabulary(id, Some("Ana Li"), None).unwrap());
    assert_eq!(row(&db), ("Ana Li".into(), note));
    assert!(db.change_vocabulary(id, None, Some("")).unwrap());
    assert_eq!(row(&db), ("Ana Li".into(), None));
    assert!(matches!(
        db.change_vocabulary(id, Some(" "), None),
        Err(Error::Invalid(_))
    ));
    assert!(!db.change_vocabulary(99, Some("x"), None).unwrap());
    assert!(matches!(
        db.change_vocabulary(id, Some("Openstyle"), None),
        Err(Error::Invalid(_))
    ));
    assert_eq!(db.remove_vocabulary(&[id, id, 99]).unwrap(), 1);
}

fn dictation(text: &str) -> NewHistory {
    NewHistory {
        raw_text: text.into(),
        voice_provider: "server".into(),
        voice_model: "whisper-x".into(),
        ..NewHistory::default()
    }
}

#[test]
fn history_search_pause_and_retention() {
    let (_dir, db) = new();
    for text in ["o girassol amarelo", "say \"hi\" to Bo", "third"] {
        db.save_history(&dictation(text)).unwrap().unwrap();
    }
    let find = |text: &str| -> Vec<String> {
        let page = db.history(text, None, (50, 0)).unwrap();
        assert_eq!(page.total as usize, page.items.len());
        page.items.into_iter().map(|h| h.raw_text).collect()
    };
    assert_eq!(find("").len(), 3);
    assert_eq!(find("")[0], "third", "newest first");
    assert_eq!(find("rasso"), ["o girassol amarelo"], "a part of a word");
    assert_eq!(
        find("Bo"),
        ["say \"hi\" to Bo"],
        "two characters have no index"
    );
    assert_eq!(find("\"hi\""), ["say \"hi\" to Bo"]);
    assert_eq!(find("whisper").len(), 3, "also the model");
    assert!(find("zebra").is_empty());

    db.conn
        .execute(
            "UPDATE transcription_history SET created_at = datetime('now', '-9 days') WHERE id = 1",
            [],
        )
        .unwrap();
    let since = |search: &str, days: &str| {
        let sql = "SELECT datetime('now', ?1)";
        let day: String = db.conn.query_row(sql, [days], |r| r.get(0)).unwrap();
        db.history(search, Some(&day), (50, 0)).unwrap().total
    };
    assert_eq!((since("", "-7 days"), since("", "-10 days")), (2, 3));
    // Each of the three ways to search has the limit of the time.
    assert_eq!((since("ol", "-7 days"), since("ol", "-10 days")), (0, 1));
    assert_eq!(
        (since("girassol", "-7 days"), since("girassol", "-10 days")),
        (0, 1)
    );
    assert_eq!(db.purge_history().unwrap(), 0, "no setting: nothing goes");
    for wrong in [
        "0",
        "+1",
        "-1",
        "1.5",
        "1 day",
        "٣",
        "",
        "3651",
        "99999999999",
    ] {
        db.set_setting("history_retention_days", Some(wrong))
            .unwrap();
        assert_eq!(db.purge_history().unwrap(), 0, "{wrong}");
    }
    db.set_setting("history_retention_days", Some("7")).unwrap();
    assert_eq!(db.purge_history().unwrap(), 1);
    assert!(db.remove_history(2).unwrap());
    assert!(!db.remove_history(2).unwrap());
    assert!(
        find("hi\" to").is_empty(),
        "also from the index of the search"
    );
    db.set_setting("history_paused", Some("true")).unwrap();
    assert_eq!(db.save_history(&dictation("secret")).unwrap(), None);
    assert_eq!(find("").len(), 1);
}
