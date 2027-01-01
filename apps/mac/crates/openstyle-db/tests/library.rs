//! Folders, tags and the changes of a meeting: the same random actions through Rust and through the routes of
//! the Electron app. All data is fictional.

use openstyle_db::{
    Db, Error, Event,
    library::{COLORS, Stage, Within},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct Random(u64);
impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())].clone()
    }
}

fn open(folder: &Path) -> Db {
    let vec0 = Path::new(ROOT).join("../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
    Db::open_or_create(folder, &vec0).unwrap()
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
    let write = std::thread::spawn(move || stdin.write_all(lines.as_bytes()));
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "run pnpm install first");
    write.join().unwrap().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    let answers = out.lines().filter(|l| l.starts_with('['));
    let answers: Vec<Value> = answers
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert_eq!(answers.len(), requests.len(), "{out}");
    answers
}

const MEETINGS: usize = 24;

fn seed(db: &Db) {
    for n in 0..MEETINGS {
        let source = [
            "'default'",
            "'user'",
            "'file'",
            "NULL",
            "'calendar'",
            "'ai'",
            "'user'",
        ][n % 7];
        let title = ["NULL", "'Old'", "' '", "'Weekly'"][n % 4];
        let (event, of) = match n % 3 {
            0 => ("NULL", "NULL"),
            1 => ("'e'", "'Weekly'"),
            _ => ("'e'", "'Old'"),
        };
        let state = ["transcribed", "summarized", "recorded"][n % 3];
        db.conn
            .execute_batch(&format!(
                "INSERT INTO meetings (id, title, title_source, status, started_at, duration_ms, created_at, calendar_event_id, calendar_title)
                   VALUES ('m{n}', {title}, {source}, '{state}', {}, {n}, {}, {event}, {of});
                 INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, enhanced_text)
                   VALUES ('s{n}', 'm{n}', 'mic', 0, 0, 1, 'hi', 'ok', {});
                 INSERT INTO meeting_summaries (meeting_id, markdown, partial, created_at) VALUES ('m{n}', 'x', {}, 1);
                 INSERT INTO meeting_summary_versions (meeting_id, markdown, llm_model, replaced_at, partial) VALUES ('m{n}', 'v1', 'a', 5, 1), ('m{n}', NULL, NULL, 6, NULL);",
                1000 - n,
                100 + n / 2,
                ["NULL", "''", "'Hi.'"][n % 3],
                ["NULL", "0", "1"][(n / 2) % 3],
            ))
            .unwrap();
    }
}

/// The rows of both, with the names of the folders in the place of their ids.
fn state(db: &Db) -> Value {
    let rows = |sql: &str| -> Vec<Vec<Value>> {
        let mut query = db.conn.prepare(sql).unwrap();
        let count = query.column_count();
        let row = |r: &rusqlite::Row| {
            (0..count)
                .map(|i| {
                    Ok(match r.get_ref(i)? {
                        rusqlite::types::ValueRef::Integer(n) => json!(n),
                        rusqlite::types::ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                        _ => Value::Null,
                    })
                })
                .collect()
        };
        let all = query.query_map([], row).unwrap();
        all.collect::<Result<_, _>>().unwrap()
    };
    json!([
        rows("SELECT f.name, f.description, f.color, p.name FROM meeting_folders f LEFT JOIN meeting_folders p ON p.id = f.parent_id ORDER BY 1, 4"),
        rows("SELECT m.id, m.title, m.title_source, m.context, f.name, p.name, calendar_event_id, calendar_title, calendar_start, calendar_end, calendar_url, calendar_attendees
              FROM meetings m LEFT JOIN meeting_folders f ON f.id = m.folder_id LEFT JOIN meeting_folders p ON p.id = f.parent_id ORDER BY 1"),
        rows("SELECT mt.meeting_id, t.name, mt.source FROM meeting_tags mt JOIN tags t ON t.id = mt.tag_id ORDER BY 1, 2"),
        rows("SELECT name FROM tags ORDER BY 1"),
    ])
}

fn code(result: &Result<(), Error>) -> bool {
    match result {
        Ok(()) => true,
        Err(Error::Invalid(_) | Error::Exists(_)) => false,
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn the_same_changes_as_the_electron_app() {
    let tests: usize = std::env::var("CHANGES").map_or(600, |n| n.parse().unwrap());
    let seed_of = std::env::var("SEED").map_or(7, |n| n.parse().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let (own, other) = (dir.path().join("own"), dir.path().join("other"));
    for folder in [&own, &other] {
        std::fs::create_dir_all(folder).unwrap();
        seed(&open(folder));
    }
    let db = open(&own);
    let mut random = Random(seed_of);
    let names = [
        "Work", "work ", "WORK", "Büro", "BÜRO", "A/B", "", "  ", "Home", "Trees", "x", "Garden",
    ];
    let long = "n".repeat(61);
    let edge = "é".repeat(60);
    let mut names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
    names.extend([long, edge, "\u{1f333}".repeat(31)]);
    let tag_names = [
        "web",
        " Web ",
        "two  words",
        "Two\tWords",
        "",
        "é",
        "É",
        "plan",
        "a",
        "b",
    ];
    let mut tag_names: Vec<String> = tag_names.iter().map(|n| (*n).to_owned()).collect();
    tag_names.extend(["t".repeat(40), "t".repeat(41), "\u{1f333}".repeat(21)]);
    tag_names.extend((0..25).map(|n| format!("tag {n}")));

    // What Rust did, and the same as a request. A folder is the number of the request that made it.
    let mut ids: HashMap<usize, String> = HashMap::new();
    let (mut requests, mut good, mut lists) = (vec![], vec![], vec![]);
    for n in 0..tests {
        let now = ids.clone();
        let mut made: Vec<usize> = now.keys().copied().collect();
        made.sort_unstable();
        let folder = |random: &mut Random| match made.is_empty() || random.below(12) == 0 {
            true => (usize::MAX, "none".to_owned()),
            false => {
                let at = random.pick(&made);
                (at, now[&at].clone())
            }
        };
        let text = |at: usize| match at {
            usize::MAX => "none".to_owned(),
            at => format!("${at}$"),
        };
        let meeting = match random.below(20) {
            0 => "gone".to_owned(),
            _ => format!("m{}", random.below(MEETINGS)),
        };
        let (request, result) = match random.below(13) {
            0 | 1 => {
                let name = random.pick(&names);
                let color =
                    (random.below(2) == 0).then(|| random.pick(&["red", "pink", "teal", "slate"]));
                let about = (random.below(2) == 0).then_some(" About it ");
                let parent = (random.below(2) == 0).then(|| folder(&mut random));
                let result = db.add_folder(&name, about, color, parent.as_ref().map(|p| &*p.1));
                let parent = parent.map(|p| text(p.0));
                let request = json!(["POST", "/folders", { "name": name, "color": color, "description": about, "parent_id": parent }]);
                if let Ok(id) = &result {
                    ids.insert(requests.len(), id.clone());
                }
                (request, result.map(|_| ()))
            }
            2 => {
                let ((at, id), name) = (folder(&mut random), random.pick(&names));
                let request = json!(["PATCH", format!("/folders/{}", text(at)), { "name": name }]);
                (request, db.rename_folder(&id, &name))
            }
            3 => {
                let (at, id) = folder(&mut random);
                let color = random.pick(&[None, Some("amber"), Some("violet"), Some("sage")]);
                let request =
                    json!(["PATCH", format!("/folders/{}", text(at)), { "color": color }]);
                (request, db.color_folder(&id, color))
            }
            4 => {
                let (at, id) = folder(&mut random);
                let about = random.pick(&[None, Some(""), Some("new")]);
                let request =
                    json!(["PATCH", format!("/folders/{}", text(at)), { "description": about }]);
                (request, db.describe_folder(&id, about))
            }
            5 => {
                let (at, id) = folder(&mut random);
                let parent = (random.below(3) > 0).then(|| folder(&mut random));
                let request = json!(["PATCH", format!("/folders/{}", text(at)), { "parent_id": parent.as_ref().map(|p| text(p.0)) }]);
                (request, db.move_folder(&id, parent.as_ref().map(|p| &*p.1)))
            }
            6 => {
                let (at, id) = folder(&mut random);
                let result = db.delete_folder(&id);
                if result.is_ok() {
                    ids.remove(&at);
                }
                (
                    json!(["DELETE", format!("/folders/{}", text(at)), null]),
                    result,
                )
            }
            7 | 8 => {
                let count = random.below(4);
                let all: Vec<String> = (0..count)
                    .map(|_| format!("m{}", random.below(MEETINGS + 1)))
                    .collect();
                let to = (random.below(4) > 0).then(|| folder(&mut random));
                let request = json!(["POST", "/move", { "meeting_ids": all, "folder_id": to.as_ref().map(|t| text(t.0)) }]);
                (request, db.move_meetings(&all, to.as_ref().map(|t| &*t.1)))
            }
            9 => {
                let count = random.pick(&[0, 1, 2, 3, 24]);
                let all: Vec<String> = (0..count).map(|_| random.pick(&tag_names)).collect();
                let request = json!(["PUT", format!("/{meeting}/tags"), { "tags": all }]);
                (request, db.set_tags(&meeting, &all).map(|_| ()))
            }
            10 => match random.below(2) {
                0 => {
                    let title = random
                        .pick(&["New", " Weekly ", "", " ", "\u{feff}x"])
                        .to_owned();
                    let title = if random.below(9) == 0 {
                        "t".repeat(513)
                    } else {
                        title
                    };
                    (
                        json!(["PATCH", format!("/{meeting}"), { "title": title }]),
                        db.rename_meeting(&meeting, &title),
                    )
                }
                _ => {
                    let about = random.pick(&["", " About ", "two\nlines"]).to_owned();
                    let about = if random.below(9) == 0 {
                        "c".repeat(2_001)
                    } else {
                        about
                    };
                    (
                        json!(["PATCH", format!("/{meeting}"), { "context": about }]),
                        db.set_context(&meeting, &about),
                    )
                }
            },
            11 => {
                let title = random.pick(&["Weekly", "Old", "", " ", " Daily "]);
                let guests =
                    json!([{ "name": "Ana", "email": "ana@example.com", "isOrganizer": true }]);
                let event = Event {
                    id: "e2".into(),
                    title: title.into(),
                    start: 1,
                    end: 2,
                    url: None,
                    attendees: guests.to_string(),
                };
                let request = json!(["PUT", format!("/{meeting}/calendar"), { "id": "e2", "title": title, "start": 1, "end": 2, "url": null, "attendees": guests }]);
                (request, db.set_event(&meeting, Some(&event)))
            }
            _ => (
                json!(["DELETE", format!("/{meeting}/calendar"), null]),
                db.set_event(&meeting, None),
            ),
        };
        good.push(code(&result));
        requests.push(request);
        // Now and then both tell all that the list shows.
        if n % 10 == 9 {
            let (at, id) = folder(&mut random);
            let pick = random.below(3);
            let (query, within) = match pick {
                0 => (String::new(), Within::All),
                1 => ("&folder_id=none".into(), Within::NoFolder),
                _ if at == usize::MAX => (String::new(), Within::All),
                _ => (format!("&folder_id={}", text(at)), Within::Folder(&id)),
            };
            let page = db.meetings(within, 5, 1).unwrap();
            let items: Vec<Value> = page
                .items
                .iter()
                .map(|m| json!([m.id, m.title, m.tags]))
                .collect();
            let all: Vec<Value> = db
                .folders()
                .unwrap()
                .iter()
                .map(|f| {
                    json!([
                        f.name,
                        f.description,
                        f.color,
                        f.folders,
                        f.meetings,
                        f.first_at,
                        f.last_at,
                        f.duration_ms
                    ])
                })
                .collect();
            let tags: Vec<Value> = db
                .tags()
                .unwrap()
                .iter()
                .map(|t| json!([t.name, t.meetings]))
                .collect();
            lists.push((
                requests.len(),
                json!({ "items": items, "total": page.total }),
                all,
                tags,
            ));
            requests.push(json!(["GET", format!("/?limit=5&offset=1{query}"), null]));
            requests.push(json!(["GET", "/folders", null]));
            requests.push(json!(["GET", "/tags", null]));
            good.extend([true; 3]);
        }
    }
    let answers = routes(&other.join("openstyle-native.sqlite"), &requests);
    for (n, (answer, request)) in answers.iter().zip(&requests).enumerate() {
        let status = answer[0].as_u64().unwrap();
        assert!(status < 500, "{request} {answer}");
        assert_eq!(good[n], status < 300, "{n} {request} {answer}");
    }
    for (at, page, folders, tags) in lists {
        let theirs = &answers[at][1];
        let items: Vec<Value> = theirs["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| json!([m["id"], m["title"], m["tags"]]))
            .collect();
        assert_eq!(
            page,
            json!({ "items": items, "total": theirs["total"] }),
            "{}",
            requests[at]
        );
        let all: Vec<Value> = answers[at + 1][1]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                json!([
                    f["name"],
                    f["description"],
                    f["color"],
                    f["child_count"],
                    f["meeting_count"],
                    f["first_meeting_at"],
                    f["last_meeting_at"],
                    f["total_duration_ms"]
                ])
            })
            .collect();
        // Two folders with the same name in two places come in the order of their ids.
        let sorted = |mut all: Vec<Value>| {
            all.sort_by_key(Value::to_string);
            all
        };
        assert_eq!(sorted(folders), sorted(all));
        let all: Vec<Value> = answers[at + 2][1]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| json!([t["name"], t["meeting_count"]]))
            .collect();
        assert_eq!(tags, all);
    }
    assert_eq!(state(&db), state(&open(&other)));
    let refused = good.iter().filter(|g| !**g).count();
    println!("{} requests, {refused} refused", requests.len());
    assert!(refused > tests / 10);
}

#[test]
fn what_the_list_says_about_a_meeting() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(dir.path());
    seed(&db);
    let requests: Vec<Value> = (0..MEETINGS)
        .flat_map(|n| {
            [
                json!(["GET", format!("/m{n}"), null]),
                json!(["GET", format!("/m{n}/summary-versions"), null]),
            ]
        })
        .collect();
    let answers = routes(&dir.path().join("openstyle-native.sqlite"), &requests);
    for n in 0..MEETINGS {
        let own = db.meeting(&format!("m{n}")).unwrap().unwrap();
        let theirs = &answers[2 * n][1];
        use openstyle_db::State::{Summarized, Transcribed};
        let shown = match own.state {
            Transcribed if own.enhanced => "enhanced",
            Summarized if own.enhanced && own.partial => "enhanced",
            Transcribed => "transcribed",
            Summarized => "summarized",
            _ => "recorded",
        };
        assert_eq!(theirs["display_status"], shown, "m{n}");
        assert_eq!(theirs["summary"]["partial"], own.partial, "m{n}");
        let versions = db.summary_versions(&own.id).unwrap();
        let versions: Vec<Value> = versions.iter().map(|v| json!({ "id": v.id, "markdown": v.markdown, "llm_provider": v.provider, "llm_model": v.model, "created_at": v.created_at, "replaced_at": v.replaced_at, "partial": v.partial })).collect();
        assert_eq!(answers[2 * n + 1][1]["items"], json!(versions));
    }
}

/// A meeting of the person without a title and without an event: there is nothing to take away.
#[test]
fn no_event_to_take_away() {
    let dir = tempfile::tempdir().unwrap();
    let (own, other) = (dir.path().join("own"), dir.path().join("other"));
    let sql = "INSERT INTO meetings (id, status, title_source) VALUES ('a', 'recorded', 'user')";
    for folder in [&own, &other] {
        std::fs::create_dir_all(folder).unwrap();
        open(folder).conn.execute(sql, []).unwrap();
    }
    open(&own).set_event("a", None).unwrap();
    routes(
        &other.join("openstyle-native.sqlite"),
        &[json!(["DELETE", "/a/calendar", null])],
    );
    assert_eq!(state(&open(&own)), state(&open(&other)));
}

/// A new name keeps a color that this app never shows, and a delete takes all with it.
#[test]
fn a_color_stays_and_a_meeting_goes() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(dir.path());
    seed(&db);
    for color in COLORS {
        let id = db.add_folder(color, None, Some(color), None).unwrap();
        db.rename_folder(&id, &format!("{color} new")).unwrap();
        db.describe_folder(&id, Some("x")).unwrap();
        db.move_folder(&id, None).unwrap();
        let all = db.folders().unwrap();
        assert_eq!(
            all.iter().find(|f| f.id == id).unwrap().color.as_deref(),
            Some(color)
        );
    }
    db.conn
        .execute(
            "UPDATE meeting_folders SET color = 'gold' WHERE color = 'red'",
            [],
        )
        .unwrap();
    assert!(db.folders().unwrap().iter().any(|f| f.color.is_none()));
    db.set_tags("m1", &["web".into()]).unwrap();
    assert!(db.delete_meeting("m1").unwrap() && !db.delete_meeting("m1").unwrap());
    for table in [
        "meeting_segments",
        "meeting_summaries",
        "meeting_summary_versions",
        "meeting_tags",
    ] {
        let sql = format!("SELECT count(*) FROM {table} WHERE meeting_id = 'm1'");
        let count: i64 = db.conn.query_row(&sql, [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0, "{table}");
    }
}

/// Each meeting has its own folder, so the counts of the Electron app say what each one needs.
#[test]
fn what_is_left_to_do_as_in_the_electron_app() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(dir.path());
    let mut random = Random(0x0057_A6E5);
    let count = 400;
    let mut all = String::from("BEGIN;");
    for n in 0..count {
        let states = [
            "recording",
            "interrupted",
            "recorded",
            "transcribing",
            "transcribed",
            "summarized",
            "failed",
        ];
        let state = random.pick(&states);
        let source = random.pick(&[
            "NULL",
            "'default'",
            "'file'",
            "'user'",
            "'ai'",
            "'calendar'",
        ]);
        let sound = random.pick(&["NULL", "'/x'"]);
        let enhanced = random.pick(&["NULL", "NULL", "5"]);
        all += &format!(
            "INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES ('f{n}', 'F {n}', 1, 1);
             INSERT INTO meetings (id, status, title_source, audio_dir, enhanced_at, folder_id, started_at, created_at)
               VALUES ('m{n}', '{state}', {source}, {sound}, {enhanced}, 'f{n}', {n}, {n});"
        );
        for i in 0..random.below(3) {
            let text = random.pick(&["NULL", "''", "'hi'", "'hi'"]);
            let better = random.pick(&["NULL", "NULL", "''", "'Hi.'"]);
            let status = random.pick(&["ok", "ok", "failed", "empty"]);
            all += &format!(
                "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, enhanced_text) VALUES ('s{n}-{i}', 'm{n}', 'mic', {i}, 0, 1, {text}, '{status}', {better});"
            );
        }
        if random.below(2) == 0 {
            let (json, markdown) = (
                random.pick(&["NULL", "''", "'{}'"]),
                random.pick(&["NULL", "''", "'x'"]),
            );
            let partial = random.pick(&["NULL", "0", "1"]);
            all += &format!(
                "INSERT INTO meeting_summaries (meeting_id, summary_json, markdown, partial, created_at) VALUES ('m{n}', {json}, {markdown}, {partial}, 1);"
            );
        }
    }
    all += "COMMIT;";
    db.conn.execute_batch(&all).unwrap();
    for model in [false, true] {
        if model {
            db.conn.execute_batch("INSERT INTO model_configs (provider, model_id, model_name, type, is_default) VALUES ('openai', 'gpt', 'gpt', 'llm', 1)").unwrap();
        }
        let copy = dir.path().join(format!("electron-{model}.sqlite"));
        db.conn
            .execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
            .unwrap();
        let answer = routes(&copy, &[json!(["GET", "/folders", null])]).remove(0);
        let folders = answer[1]["items"].as_array().unwrap().clone();
        assert_eq!(folders.len(), count);
        let mut sums = HashMap::new();
        for folder in folders {
            let id = folder["id"].as_str().unwrap();
            for (stage, name) in [
                (Stage::Transcribe, "transcribe"),
                (Stage::Enhance, "enhance"),
                (Stage::Summarize, "summarize"),
                (Stage::Title, "title"),
            ] {
                let theirs = &folder["stage_counts"][name];
                let (ready, blocked) = (
                    theirs["ready"].as_i64().unwrap(),
                    theirs["blocked"].as_i64().unwrap(),
                );
                let (all, silent) = db.count_needing(id, stage).unwrap();
                assert_eq!(all, ready + blocked, "{id} {name}");
                if stage == Stage::Transcribe {
                    assert_eq!(silent, blocked, "{id}");
                }
                let meeting = id.replace('f', "m");
                assert_eq!(db.needs(&meeting, stage).unwrap(), all == 1, "{id} {name}");
                assert_eq!(db.needing(id, stage).unwrap().len() as i64, all);
                *sums.entry(stage).or_insert(0) += all;
            }
        }
        assert!(
            sums.len() == 4 && sums.values().all(|n| (10..390).contains(n)),
            "all rules are at work: {sums:?}"
        );
    }
}
