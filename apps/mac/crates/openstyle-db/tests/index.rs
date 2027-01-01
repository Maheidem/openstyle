//! The index of the search: the same questions to the code of the Electron app and to Rust, on one database.
//! All data is fictional.

use openstyle_db::{
    Db,
    index::{Find, NewPiece},
};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const MODEL: &str = "fictional-embedder";

fn node(mode: &str, file: &Path, input: &str) -> String {
    let mut child = Command::new("node")
        .arg(Path::new(ROOT).join("tools/electron-db/electron-db.mjs"))
        .arg(mode)
        .arg(file)
        .args((mode == "make").then_some("400"))
        .env("TMPDIR", std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("node");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "run pnpm install first");
    String::from_utf8(out.stdout).unwrap()
}

fn electron(file: &Path, questions: &[Value]) -> Vec<Value> {
    let input: String = questions.iter().map(|q| format!("{q}\n")).collect();
    let out = node("find", file, &input);
    let answers = out.lines().filter_map(|l| l.strip_prefix('\u{1e}'));
    let answers: Vec<Value> = answers.map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(answers.len(), questions.len());
    answers
}

fn new() -> (tempfile::TempDir, PathBuf, Db) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("freestyle.db");
    node("make", &file, "");
    let vec0 = Path::new(ROOT).join("../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
    let db = Db::open(&file, &vec0).unwrap();
    (dir, file, db)
}

/// The same rule as `vector` in electron-db.mjs.
fn vector(id: i64) -> Vec<i8> {
    (0..768)
        .map(|i| (((id * 31 + i * i * (id % 7 + 1)) % 255) - 127) as i8)
        .collect()
}

fn texts(all: &[&str]) -> Vec<String> {
    all.iter().map(|t| t.to_string()).collect()
}

fn count(db: &Db, sql: &str) -> i64 {
    db.conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// `vec0` gives numbers of 32 bits. The reader of JSON is not exact in the last digit of 64.
fn short(value: &Value) -> Value {
    match value {
        Value::Array(all) => all.iter().map(short).collect(),
        Value::Number(n) => json!(n.as_f64().unwrap() as f32),
        other => other.clone(),
    }
}

/// Each question in both apps.
fn compare(file: &Path, db: &Db) {
    let (mut questions, mut own) = (vec![], vec![]);
    let only: [Option<Vec<String>>; 4] = [
        None,
        Some(texts(&["m1"])),
        Some(texts(&["m2", "m3", "no"])),
        Some(vec![]),
    ];
    for only in &only {
        for not in [vec![], texts(&["m2"])] {
            let find = |count| Find {
                model: MODEL,
                count,
                only: only.as_deref(),
                not: &not,
            };
            for folder in [None, Some(""), Some("f1"), Some("gone")] {
                for of in [3, 41, 900] {
                    let mut q = json!({"rule": "nearest", "of": of, "k": 9, "modelId": MODEL, "excludeMeetingIds": not});
                    if let Some(f) = folder {
                        q["folderKey"] = json!(f);
                    }
                    if let Some(o) = only {
                        q["meetingIds"] = json!(o);
                    }
                    questions.push(q);
                    own.push(json!(db.nearest(&vector(of), folder, &find(9)).unwrap()));
                }
                for words in [
                    "\"gravacao\" OR \"girafa\"",
                    "\"trecho\" OR \"7\" OR \"12\"",
                    "\"nada\"",
                    "\"zebra\" OR \"farol\"",
                ] {
                    let text = words.replace(" OR ", " ").replace('"', "");
                    let mut q = json!({"rule": "words", "text": text, "k": 20, "modelId": MODEL, "excludeMeetingIds": not});
                    let folders = folder.map(|f| texts(&[f]));
                    if let Some(f) = &folders {
                        q["folderKeys"] = json!(f);
                    }
                    if let Some(o) = only {
                        q["allowMeetingIds"] = json!(o);
                    }
                    questions.push(q);
                    let found = db.with_words(words, folders.as_deref(), &find(20)).unwrap();
                    let found = found
                        .iter()
                        .map(|p| json!([p.id, p.meeting, p.ordinal, p.kind, p.start_ms]));
                    own.push(found.collect());
                }
            }
        }
    }
    let theirs = electron(file, &questions);
    let full = theirs
        .iter()
        .filter(|a| !a.as_array().unwrap().is_empty())
        .count();
    assert!(full > 50, "only {full} questions have an answer");
    for ((q, own), theirs) in questions.iter().zip(&own).zip(&theirs) {
        assert_eq!(short(own), short(theirs), "{q}");
    }
}

fn whole(db: &Db) {
    let pieces = count(db, "SELECT count(*) FROM meeting_chunks");
    assert_eq!(count(db, "SELECT count(*) FROM meeting_chunk_vec"), pieces);
    assert_eq!(count(db, "SELECT count(*) FROM meeting_chunks_fts"), pieces);
    assert_eq!(count(db, "SELECT count(*) FROM meeting_chunk_gc"), 0);
}

fn new_piece(id: Option<i64>, of: i64, text: &str) -> NewPiece {
    NewPiece {
        id,
        kind: "summary",
        segments: "[]".into(),
        start: 0,
        end: Some(5),
        start_ms: None,
        end_ms: None,
        tokens: 4,
        hash: format!("new-{of}"),
        text: text.into(),
        vector: if id.is_none() { vector(of) } else { vec![] },
    }
}

#[test]
fn both_apps_find_the_same() {
    let (_dir, file, db) = new();
    compare(&file, &db);

    // m1 keeps two pieces and gets two new ones. Its title is another one too.
    let kept = db.piece_hashes("m1", MODEL).unwrap();
    assert_eq!(kept.len(), 133);
    db.rename_meeting("m1", "Zebra").unwrap();
    let pieces = [
        new_piece(Some(kept[5].0), 0, "uma gravação que fica"),
        new_piece(None, 900, "trecho novo"),
        new_piece(Some(kept[0].0), 0, "outra"),
        new_piece(None, 901, "girafa 12"),
    ];
    db.write_index("m1", MODEL, "hash", 77, &pieces).unwrap();
    whole(&db);
    let state = db.index_state("m1").unwrap().unwrap();
    assert_eq!(
        (state.pieces, state.at, state.error, &*state.folder),
        (4, 77, None, "f1")
    );
    let find = Find {
        model: MODEL,
        count: 50,
        ..Find::default()
    };
    assert_eq!(db.nearest(&vector(900), None, &find).unwrap()[0].1, "m1");
    assert_eq!(
        db.with_words("\"zebra\"", None, &find).unwrap().len(),
        4,
        "the new title"
    );
    compare(&file, &db);
}

#[test]
fn the_vectors_go_with_the_meeting() {
    let (_dir, file, db) = new();
    let own = db.piece_hashes("m3", MODEL).unwrap()[0].0;
    let find = Find {
        model: MODEL,
        count: 1,
        ..Find::default()
    };
    assert_ne!(
        db.nearest(&vector(own), Some("f1"), &find).unwrap()[0].0,
        own
    );
    db.move_meetings(&texts(&["m3"]), Some("f1")).unwrap();
    assert_eq!(
        db.nearest(&vector(own), Some("f1"), &find).unwrap()[0].0,
        own
    );
    assert_eq!(db.nearest(&vector(own), Some(""), &find).unwrap(), []);
    assert_eq!(db.piece(own, MODEL).unwrap().unwrap().folder, "f1");
    whole(&db);
    compare(&file, &db);
    // A move that fails changes nothing.
    db.move_meetings(&texts(&["m3", "no such meeting"]), None)
        .unwrap_err();
    assert_eq!(
        db.nearest(&vector(own), Some("f1"), &find).unwrap()[0].0,
        own
    );
    // Another program moved the meeting, without its vectors.
    db.conn
        .execute("UPDATE meetings SET folder_id = NULL WHERE id = 'm3'", [])
        .unwrap();
    db.follow_folder("m3").unwrap();
    assert_eq!(db.nearest(&vector(own), Some(""), &find).unwrap()[0].0, own);
    whole(&db);
}

#[test]
fn what_goes_away_leaves_nothing() {
    let (_dir, file, db) = new();
    assert!(db.delete_meeting("m2").unwrap());
    assert!(count(&db, "SELECT count(*) FROM meeting_chunk_gc") > 0);
    db.clean_index().unwrap();
    whole(&db);
    compare(&file, &db);

    db.write_index("m3", "another model", "h", 5, &[new_piece(None, 900, "x")])
        .unwrap();
    assert_eq!(
        db.piece_hashes("m3", MODEL).unwrap(),
        [],
        "one model for each meeting"
    );
    db.forget_model(MODEL).unwrap();
    whole(&db);
    assert_eq!(count(&db, "SELECT count(*) FROM meeting_chunks"), 1);
    assert!(db.index_state("m3").unwrap().is_some());
}

#[test]
fn a_failure_keeps_the_older_index() {
    let (_dir, _file, db) = new();
    for attempts in 1..=2 {
        db.fail_index("m1", MODEL, "h", attempts * 10, "worker_unavailable")
            .unwrap();
        let state = db.index_state("m1").unwrap().unwrap();
        assert_eq!((state.attempts, state.at), (attempts, attempts * 10));
        assert_eq!(state.error.as_deref(), Some("worker_unavailable"));
    }
    db.fail_index("no such meeting", MODEL, "h", 1, "x")
        .unwrap();
    assert_eq!(db.piece_hashes("m1", MODEL).unwrap().len(), 133);
    db.write_index("m1", MODEL, "h", 30, &[]).unwrap();
    let state = db.index_state("m1").unwrap().unwrap();
    assert_eq!((state.attempts, state.error, state.pieces), (0, None, 0));
    whole(&db);
}
