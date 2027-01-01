//! The rows of meetings, written by Rust and by the routes of the Electron app. All data is fictional.

use openstyle_db::{Db, Error, Event, NewMeeting, State};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn vec0() -> std::path::PathBuf {
    Path::new(ROOT).join("../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib")
}

fn routes(file: &Path, requests: &[Value]) -> Vec<Value> {
    let mut child = Command::new("node")
        .arg(Path::new(ROOT).join("tools/electron-db/meeting-rows.mjs"))
        .arg(file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("node");
    let lines: String = requests.iter().map(|r| format!("{r}\n")).collect();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(lines.as_bytes()).unwrap();
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "run pnpm install first");
    let out = String::from_utf8(out.stdout).unwrap();
    // The log of the server is also there.
    let answers = out.lines().filter(|l| l.starts_with('['));
    let answers: Vec<Value> = answers
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert_eq!(answers.len(), requests.len(), "{out}");
    answers
}

/// All columns of all meetings, without the time of the row.
fn rows(db: &Db) -> Vec<Value> {
    let mut query = db
        .conn
        .prepare("SELECT * FROM meetings ORDER BY id")
        .unwrap();
    let names: Vec<String> = query.column_names().map(Into::into).collect();
    let row = |r: &rusqlite::Row| {
        let cell = |(i, name): (usize, &String)| {
            use rusqlite::types::ValueRef::{Integer, Text};
            let value = match r.get_ref(i).unwrap() {
                Integer(_) if name == "created_at" => json!("a time"),
                Integer(n) => json!(n),
                Text(t) => json!(std::str::from_utf8(t).unwrap()),
                _ => Value::Null,
            };
            (name.clone(), value)
        };
        Ok(Value::Object(names.iter().enumerate().map(cell).collect()))
    };
    let all = query.query_map([], row).unwrap();
    all.collect::<Result<_, _>>().unwrap()
}

fn event(title: &str) -> (Event, Value) {
    let guests = json!([{ "name": "Ana Lima", "email": "ana@acme.com", "isOrganizer": true }]);
    let own = Event {
        id: "e1".into(),
        title: title.into(),
        start: 5_000,
        end: 9_000,
        url: Some("https://meet.google.com/x".into()),
        attendees: guests.to_string(),
    };
    let theirs = json!({ "id": "e1", "title": title, "start": 5_000, "end": 9_000, "url": own.url, "attendees": guests });
    (own, theirs)
}

struct Case(tempfile::TempDir);

impl Case {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
    fn open(&self, name: &str) -> Db {
        let folder = self.0.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        Db::open_or_create(&folder, &vec0()).unwrap()
    }
}

const FOLDER: &str =
    "INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES ('f1', 'Work', 1, 1)";

#[test]
fn both_apps_write_the_same_rows() {
    let case = Case::new();
    let (own, theirs) = (case.open("own"), case.open("theirs"));
    for db in [&own, &theirs] {
        db.conn.execute(FOLDER, []).unwrap();
    }
    let id = |n: u32| format!("00000000-0000-4000-8000-{n:012}");
    let folder = |n: u32| case.0.path().join("sound").join(id(n));
    let mut requests = vec![];
    // Recordings: each title, with and without an event and a folder.
    let titles = [None, Some(""), Some("  "), Some("Mine")];
    let events = [None, Some("Weekly"), Some("  ")];
    let mut n = 0;
    for title in titles {
        for event_title in events {
            n += 1;
            let event = event_title.map(event);
            let to = (n % 2 == 0).then_some("f1");
            let dir = folder(n).to_string_lossy().into_owned();
            let mut body =
                json!({ "id": id(n), "audio_dir": dir, "started_at": 1_000 + n, "folder_id": to });
            if let Some(title) = title {
                body["title"] = json!(title);
            }
            if let Some((_, theirs)) = &event {
                body["calendar"] = theirs.clone();
            }
            requests.push(json!(["POST", "/start", body]));
            own.add_meeting(&NewMeeting {
                id: id(n),
                title: title.map(Into::into),
                file: None,
                event: event.map(|e| e.0),
                folder: to.map(Into::into),
                audio_dir: dir,
                started_at: 1_000 + i64::from(n),
                duration_ms: None,
            })
            .unwrap();
        }
    }
    // Four of them end, two were left by a crash, and two were in the transcription.
    for (n, failed, error) in [
        (1, false, None),
        (2, false, Some("the microphone was lost")),
        (3, true, Some("disk")),
        (4, true, None),
    ] {
        let status = if failed { "failed" } else { "recorded" };
        let mut body = json!({ "ended_at": 9_000, "duration_ms": 777, "status": status });
        if let Some(error) = error {
            body["error"] = json!(error);
        }
        requests.push(json!(["POST", format!("/{}/stop", id(n)), body]));
        own.end_meeting(&id(n), 9_000, 777, failed, error).unwrap();
    }
    // Imports. An empty name of a file gives no title.
    for (title, event_title, file) in [
        (None, None, "memo.2.wav"),
        (None, None, ".wav"),
        (Some("Mine"), Some("Weekly"), "memo.wav"),
        (None, Some("Weekly"), "memo.wav"),
    ] {
        n += 1;
        let event = event_title.map(event);
        let dir = folder(n).to_string_lossy().into_owned();
        let mut body = json!({ "id": id(n), "audio_dir": dir, "started_at": "4000", "file": file });
        if let Some(title) = title {
            body["title"] = json!(title);
        }
        if let Some((_, theirs)) = &event {
            body["calendar"] = json!(theirs.to_string());
        }
        requests.push(json!(["POST", "import", body]));
        own.add_meeting(&NewMeeting {
            id: id(n),
            title: title.map(Into::into),
            file: file.strip_suffix(".wav").map(Into::into),
            event: event.map(|e| e.0),
            folder: None,
            audio_dir: dir,
            started_at: 4_000,
            duration_ms: Some(1_000),
        })
        .unwrap();
    }
    let file = case.0.path().join("theirs").join(openstyle_db::FILE);
    let answers = routes(&file, &requests);
    for (request, answer) in requests.iter().zip(&answers) {
        assert!(
            [200, 201].contains(&answer[0].as_u64().unwrap()),
            "{request} {answer}"
        );
    }
    let (mut own, mut theirs) = (rows(&own), rows(&theirs));
    assert_eq!(own.len(), 16);
    // After a good stop, the server also starts a transcription. Without a model that fails at once.
    for (n, error) in [(0, Value::Null), (1, json!("the microphone was lost"))] {
        assert_eq!(
            (&own[n]["status"], &own[n]["error"]),
            (&json!("recorded"), &error)
        );
        for row in [&mut own[n], &mut theirs[n]] {
            row["status"].take();
            row["error"].take();
        }
    }
    for (a, b) in own.iter().zip(&theirs) {
        assert_eq!(a, b);
    }
}

#[test]
fn a_crash_leaves_no_meeting_that_runs() {
    let case = Case::new();
    let (own, theirs) = (case.open("own"), case.open("theirs"));
    let id = |n: u32| format!("00000000-0000-4000-8000-{n:012}");
    let states = [
        "recording",
        "recording",
        "transcribing",
        "recorded",
        "failed",
    ];
    for db in [&own, &theirs] {
        for (n, state) in states.iter().enumerate() {
            let sql =
                "INSERT INTO meetings (id, status, audio_dir, duration_ms) VALUES (?1, ?2, ?3, ?4)";
            let dir = (n != 1).then(|| format!("/x/{n}"));
            db.conn
                .execute(sql, (id(n as u32), state, dir, n as i64))
                .unwrap();
        }
    }
    let asked = RefCell::new(vec![]);
    own.recover_meetings(|_, dir| {
        asked.borrow_mut().push(dir.to_owned());
        Some(Some(4_321))
    })
    .unwrap();
    assert_eq!(
        asked.into_inner(),
        ["/x/0"],
        "only the sound of the open recording"
    );
    let file = case.0.path().join("theirs").join(openstyle_db::FILE);
    routes(
        &file,
        &[
            json!(["POST", format!("/{}/interrupted", id(0)), { "duration_ms": 4_321 }]),
            json!(["POST", format!("/{}/interrupted", id(1)), {}]),
            json!(["POST", format!("/{}/transcribe-interrupted", id(2)), {}]),
        ],
    );
    assert_eq!(rows(&own), rows(&theirs));
}

#[test]
fn a_meeting_that_still_runs_stays() {
    let case = Case::new();
    let db = case.open("own");
    let sql = "INSERT INTO meetings (id, status, audio_dir) VALUES ('a', 'recording', '/x')";
    db.conn.execute(sql, []).unwrap();
    db.recover_meetings(|_, _| None).unwrap();
    assert_eq!(db.meeting("a").unwrap().unwrap().state, State::Recording);
    // It ends while its sound is repaired: the end counts.
    db.recover_meetings(|id, _| {
        db.end_meeting(id, 9, 5, false, None).unwrap();
        Some(Some(1))
    })
    .unwrap();
    let row = db.meeting("a").unwrap().unwrap();
    assert_eq!((row.state, row.duration_ms), (State::Recorded, Some(5)));
}

/// The rows of a recording that starts, and of one that never did.
#[test]
fn a_row_before_the_microphone() {
    let case = Case::new();
    let db = case.open("own");
    let new = NewMeeting {
        id: "a".into(),
        title: Some("\u{feff} \u{a0}Weekly\u{85} ".into()),
        file: None,
        event: None,
        folder: None,
        audio_dir: "/x/a".into(),
        started_at: 10,
        duration_ms: None,
    };
    db.add_meeting(&new).unwrap();
    assert!(matches!(
        db.add_meeting(&new),
        Err(openstyle_db::Error::Exists(_))
    ));
    db.meeting_started("a", 25).unwrap();
    let row = db.meeting("a").unwrap().unwrap();
    // The spaces of JavaScript: a byte order mark is one, and U+0085 is none.
    assert_eq!(
        (row.title.as_deref(), row.started_at),
        (Some("Weekly\u{85}"), Some(25))
    );
    db.end_meeting("a", 30, 5, false, None).unwrap();
    db.forget_meeting("a").unwrap();
    assert!(
        db.meeting("a").unwrap().is_some(),
        "only one that still starts"
    );
    db.add_meeting(&NewMeeting {
        id: "b".into(),
        ..new
    })
    .unwrap();
    db.forget_meeting("b").unwrap();
    assert!(db.meeting("b").unwrap().is_none());
}

#[test]
fn meetings_as_a_list() {
    let case = Case::new();
    let db = case.open("own");
    db.conn.execute(FOLDER, []).unwrap();
    let new = |n: i64, folder: &str| NewMeeting {
        id: db.new_meeting_id().unwrap(),
        title: Some(format!("m{n}")),
        file: None,
        event: (n == 2).then(|| event("Weekly").0),
        folder: Some(folder.into()),
        audio_dir: format!("/x/{n}"),
        started_at: n,
        duration_ms: Some(10),
    };
    let all: Vec<NewMeeting> = (0..3).map(|n| new(n, "f1")).collect();
    for (n, m) in all.iter().enumerate() {
        db.add_meeting(m).unwrap();
        let sql = "UPDATE meetings SET created_at = ?2 WHERE id = ?1";
        db.conn.execute(sql, (&m.id, n as i64)).unwrap();
    }
    assert!(matches!(
        db.add_meeting(&new(9, "gone")),
        Err(Error::Invalid(_))
    ));
    let page = db
        .meetings(openstyle_db::library::Within::All, 2, 0)
        .unwrap();
    let titles: Vec<_> = page
        .items
        .iter()
        .map(|m| m.title.clone().unwrap())
        .collect();
    assert_eq!((titles, page.total), (vec!["m2".into(), "m1".into()], 3));
    let one = db.meeting(&all[2].id).unwrap().unwrap();
    assert_eq!(
        (one.event, one.state),
        (all[2].event.clone(), State::Recorded)
    );
    assert_eq!(
        (one.ended_at, one.folder.as_deref()),
        (Some(12), Some("f1"))
    );
    assert_eq!(db.meeting("x").unwrap(), None);
    // The form that the Electron app asks for.
    let id = &all[0].id;
    let parts: Vec<usize> = id.split('-').map(str::len).collect();
    assert_eq!(parts, [8, 4, 4, 4, 12]);
    assert!(
        id.as_bytes()[14] == b'4' && b"89ab".contains(&id.as_bytes()[19]),
        "{id}"
    );
    assert_ne!(all[0].id, all[1].id);
}

#[test]
fn old_sound_goes_and_the_text_stays() {
    let case = Case::new();
    let db = case.open("own");
    let days = |n: i64| {
        let sql = "SELECT CAST(unixepoch('subsec') * 1000 AS INTEGER) - ?1 * 86400000";
        db.conn.query_row(sql, [n], |r| r.get::<_, i64>(0)).unwrap()
    };
    let fill = || {
        db.conn.execute("DELETE FROM meetings", []).unwrap();
        for (id, state, age, exempt) in [
            ("new", "recorded", 6, 0),
            ("old", "summarized", 31, 0),
            ("week", "failed", 8, 0),
            ("gold", "recorded", 400, 1),
            ("live", "recording", 400, 0),
        ] {
            let sql = "INSERT INTO meetings (id, status, audio_dir, created_at, retention_exempt) VALUES (?1, ?2, ?1, ?3, ?4)";
            db.conn
                .execute(sql, (id, state, days(age), exempt))
                .unwrap();
        }
    };
    let purge = |setting: Option<&str>, works: bool| {
        fill();
        db.set_setting("meeting_retention_days", setting).unwrap();
        let gone = RefCell::new(vec![]);
        db.purge_meeting_audio(|_, dir| {
            gone.borrow_mut().push(dir.to_owned());
            works
        })
        .unwrap();
        let sql = "SELECT count(*) FROM meetings WHERE audio_dir IS NULL";
        let marked: i64 = db.conn.query_row(sql, [], |r| r.get(0)).unwrap();
        let mut gone = gone.into_inner();
        gone.sort();
        assert_eq!(marked, if works { gone.len() as i64 } else { 0 });
        gone
    };
    for bad in [
        None,
        Some("x"),
        Some("3651"),
        Some("-1"),
        Some("+7"),
        Some("7.5"),
    ] {
        assert_eq!(purge(bad, true), ["old"], "{bad:?}: 30 days");
    }
    assert_eq!(purge(Some(" 7 "), true), ["old", "week"]);
    assert_eq!(
        purge(Some("7"), false),
        ["old", "week"],
        "it tries again the next time"
    );
    for never in ["never", "0", " Never "] {
        assert!(purge(Some(never), true).is_empty());
    }
    for (setting, hours) in [
        (None, 4),
        (Some("2"), 2),
        (Some("24"), 24),
        (Some("25"), 4),
        (Some("0"), 4),
        (Some("x"), 4),
    ] {
        db.set_setting("meeting_max_duration_hours", setting)
            .unwrap();
        assert_eq!(db.longest_meeting_hours().unwrap(), hours);
    }
}

/// A transcript never starts for a meeting that is gone, and nothing is written for it.
#[test]
fn no_transcript_without_its_meeting() {
    let case = Case::new();
    let mut db = case.open("one");
    db.conn
        .execute_batch("INSERT INTO meetings (id, status) VALUES ('a', 'recorded')")
        .unwrap();
    assert!(db.begin_transcript("b").unwrap().is_none());
    assert_eq!(db.meeting("a").unwrap().unwrap().state, State::Recorded);
    assert!(db.begin_transcript("a").unwrap().is_some());
    assert_eq!(db.meeting("a").unwrap().unwrap().state, State::Transcribing);
}
