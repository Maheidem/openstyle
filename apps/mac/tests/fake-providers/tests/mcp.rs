//! The tools for the agents against the real MCP server of the Electron app (tools/electron-db/mcp.mjs).
use openstyle_agents::{
    check,
    door::{Answer, Question},
    tool, tools,
};
use openstyle_core::*;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::Arc,
};

const MAC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

const VEC0: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
);

/// The real server on the database of this folder.
struct Electron {
    child: Child,
    to: Option<ChildStdin>,
    from: BufReader<ChildStdout>,
}

impl Electron {
    fn start(folder: &Path, mode: &str) -> Self {
        let mut child = Command::new("node")
            .arg(format!("{MAC}/tools/electron-db/mcp.mjs"))
            .arg(mode)
            // The server looks for models and settings in the home folder.
            .env("HOME", folder)
            .env("OPENSTYLE_DB_PATH", folder.join("openstyle.db"))
            .env("OPENSTYLE_SQLITE_VEC_PATH", VEC0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self {
            to: child.stdin.take(),
            from: BufReader::new(child.stdout.take().unwrap()),
            child,
        }
    }

    fn hear(&mut self) -> Value {
        loop {
            let mut line = String::new();
            assert_ne!(
                self.from.read_line(&mut line).unwrap(),
                0,
                "the server ended"
            );
            if let Some(answer) = line.strip_prefix('\u{1e}') {
                return serde_json::from_str(answer).unwrap();
            }
        }
    }

    /// The text of the answer, and if it is an error.
    fn call(&mut self, tool: &str, args: &Value) -> (String, bool) {
        let to = self.to.as_mut().unwrap();
        writeln!(to, "{}", json!([tool, args])).unwrap();
        let answer = self.hear();
        let text = answer["content"][0]["text"].as_str();
        let text = text.unwrap_or_else(|| panic!("{tool} {args}: {answer}"));
        (text.into(), answer["isError"] == true)
    }
}

impl Drop for Electron {
    fn drop(&mut self) {
        self.to = None;
        let _ = self.child.wait();
    }
}

#[test]
fn the_tools_are_the_ones_of_the_electron_app() {
    let folder = tempfile::tempdir().unwrap();
    let real = Electron::start(folder.path(), "list").hear();
    assert_eq!(real.as_array().unwrap().len(), 50);
    assert_eq!(real, json!(tools()));
}

fn real_part(schema: &Value) -> &Value {
    schema["anyOf"].get(0).unwrap_or(schema)
}

/// A good value with each field.
fn good(schema: &Value) -> Value {
    let schema = real_part(schema);
    if let Some(first) = schema["enum"].get(0) {
        return first.clone();
    }
    match schema["type"].as_str().unwrap() {
        "string" => "ab".into(),
        "integer" => 1.into(),
        "boolean" => false.into(),
        "array" => json!([good(&schema["items"])]),
        _ => {
            let all = schema["properties"].as_object().unwrap();
            all.iter().map(|(k, s)| (k.clone(), good(s))).collect()
        }
    }
}

/// `value` with each other value at each place of the schema.
fn variants(schema: &Value, value: &Value, out: &mut Vec<Value>) {
    let part = real_part(schema);
    let any = [
        json!(null),
        json!(""),
        json!("a"),
        json!("x".repeat(9)),
        json!(0),
        json!(-1),
        json!(1.5),
        json!(2.0),
        json!(51),
        json!(1e300),
        json!(-1e300),
        json!(true),
        json!([]),
        json!({}),
        json!([null, 1]),
    ];
    out.extend(any);
    for (key, unit) in [("maxLength", "🎧"), ("maxLength", "é")] {
        if let Some(most) = part[key].as_u64() {
            // 🎧 counts as two characters in JavaScript.
            let most = most as usize / unit.encode_utf16().count();
            out.extend([json!(unit.repeat(most)), json!(unit.repeat(most + 1))]);
        }
    }
    for key in ["minimum", "maximum"] {
        if let Some(limit) = part[key].as_i64().filter(|l| l.abs() < 1 << 40) {
            out.extend([json!(limit - 1), json!(limit), json!(limit + 1)]);
        }
    }
    if let Some(items) = part.get("items") {
        let one = &value[0];
        if let Some(most) = part["maxItems"].as_u64().filter(|m| *m < 1000) {
            out.push(vec![one.clone(); most as usize + 1].into());
        }
        let mut inner = vec![];
        variants(items, one, &mut inner);
        out.extend(inner.into_iter().map(|v| json!([one, v])));
    }
    let Some(known) = part["properties"].as_object() else {
        return;
    };
    for (key, schema) in known {
        let with = |v: Option<Value>| {
            let mut object = value.as_object().unwrap().clone();
            object.shift_remove(key);
            object.extend(v.map(|v| (key.clone(), v)));
            Value::Object(object)
        };
        out.push(with(None));
        let mut inner = vec![];
        variants(schema, &value[key], &mut inner);
        out.extend(inner.into_iter().map(|v| with(Some(v))));
    }
    let mut more = value.clone();
    more["zz"] = 1.into();
    more["a \"b\""] = 2.into();
    out.push(more);
}

#[test]
fn a_wrong_input_gets_the_sentence_of_the_electron_app() {
    const WRONG: &str = "Input validation error: ";
    let folder = tempfile::tempdir().unwrap();
    let mut real = Electron::start(folder.path(), "call");
    let (mut all, mut wrong, mut other) = (0, 0, vec![]);
    for tool in tools() {
        let name = tool["name"].as_str().unwrap();
        let schema = &tool["inputSchema"];
        let mut cases = vec![];
        variants(schema, &good(schema), &mut cases);
        // MCP gives an object always.
        for args in cases.into_iter().filter(Value::is_object) {
            let (text, _) = real.call(name, &args);
            let real = text.starts_with(WRONG).then_some(text);
            let own = check::input(tool, &args).err();
            all += 1;
            wrong += usize::from(real.is_some());
            if own != real {
                let args: String = args.to_string().chars().take(300).collect();
                other.push(format!("{name} {args}\n  real {real:?}\n  own  {own:?}"));
            }
        }
    }
    println!("{all} inputs, {wrong} wrong");
    let first: Vec<_> = other.iter().take(25).cloned().collect();
    assert!(
        other.is_empty(),
        "{} of {all}:\n{}",
        other.len(),
        first.join("\n")
    );
    assert!(wrong > 1000);
}

#[test]
fn the_check_takes_away_what_the_tool_does_not_know() {
    let tool = tool("list_tags").unwrap();
    let clean = check::input(tool, &json!({ "limit": 2.0, "zz": 1 }));
    assert_eq!(clean, Ok(json!({ "limit": 2 })));
}

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: String) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
        Ok(())
    }
}

fn sql(file: &Path, sql: &str) -> Vec<Value> {
    let mut child = Command::new("/usr/bin/sqlite3")
        .args(["-bail", "-json", "-cmd", ".timeout 5000"])
        .arg(file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let start = "PRAGMA trusted_schema = ON; PRAGMA foreign_keys = ON;";
    let text = format!("{start}\n{sql}");
    let mut to = child.stdin.take().unwrap();
    to.write_all(text.as_bytes()).unwrap();
    drop(to);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{sql}");
    serde_json::from_slice(&out.stdout).unwrap_or_default()
}

/// What is new in each app has another id and another time. This gives both the same names.
#[derive(Default)]
struct Names(HashMap<String, String>);

impl Names {
    fn plain(&mut self, value: &mut Value, started: i64) {
        match value {
            Value::Object(all) => all.values_mut().for_each(|v| self.plain(v, started)),
            Value::Array(all) => all.iter_mut().for_each(|v| self.plain(v, started)),
            Value::Number(n) if n.as_i64().is_some_and(|n| n >= started) => *value = "now".into(),
            Value::String(text) => {
                let dashes = [8, 13, 18, 23].map(|i| text.as_bytes().get(i) == Some(&b'-'));
                if text.len() == 36 && dashes == [true; 4] {
                    let next = format!("id {}", self.0.len());
                    *text = self.0.entry(text.clone()).or_insert(next).clone();
                } else if text.len() == 19 && text.starts_with("20") && !text.starts_with("2026-") {
                    // The fictional rows are of 2026.
                    *text = "now".into();
                }
            }
            _ => {}
        }
    }
}

/// Both texts around the first place where they differ.
fn differ(real: &str, own: &str) -> String {
    let same = real.chars().zip(own.chars()).take_while(|(a, b)| a == b);
    let from = same.count().saturating_sub(150);
    let part = |text: &str| text.chars().skip(from).take(450).collect::<String>();
    format!("  real {}\n  own  {}", part(real), part(own))
}

/// Both apps, each with its copy of one database.
struct Both {
    _folder: tempfile::TempDir,
    real: Electron,
    core: Arc<OpenstyleCore>,
    files: [PathBuf; 2],
    names: [Names; 2],
    started: i64,
    /// What is not equal.
    other: Vec<String>,
    calls: usize,
}

impl Both {
    fn new(rows: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let data = folder.path().join("data");
        // Never the models of the person at this Mac.
        let models = folder.path().join("models").display().to_string();
        let core = || {
            let data = data.to_string_lossy().into_owned();
            let programs = Programs {
                hf_home: Some(models.clone()),
                ..Programs::default()
            };
            OpenstyleCore::new(data, VEC0.into(), programs, Arc::new(NoSecrets)).unwrap()
        };
        drop(core());
        let file = data.join("openstyle-native.sqlite");
        sql(&file, &format!("BEGIN;{rows}COMMIT;"));
        let home = folder.path().join("electron");
        std::fs::create_dir(&home).unwrap();
        let copy = home.join("openstyle.db");
        sql(&file, &format!("VACUUM INTO '{}';", copy.display()));
        let now = std::time::UNIX_EPOCH.elapsed().unwrap();
        Self {
            real: Electron::start(&home, "call"),
            core: core(),
            files: [copy, file],
            _folder: folder,
            names: Default::default(),
            started: now.as_millis() as i64 - 1000,
            other: vec![],
            calls: 0,
        }
    }

    /// Calls the tool in both, and gives the answer of the new app.
    async fn call(&mut self, tool: &str, args: Value) -> Value {
        self.calls += 1;
        let (text, wrong) = self.real.call(tool, &args);
        let read = |text: String, wrong: bool| {
            let data = serde_json::from_str(&text).unwrap_or(Value::Null);
            if wrong {
                json!({ "wrong": text })
            } else {
                data
            }
        };
        let real = read(text, wrong);
        let asked = Question {
            agent: "parity/1".into(),
            tool: Some(tool.into()),
            args: args.clone(),
        };
        let own = match self.core.answer_agent(asked).await {
            Answer::Done(text) => read(text, false),
            Answer::Wrong(text) => read(text, true),
            Answer::Off(text) => panic!("{text}"),
        };
        // The Electron app gives no reason when the route refuses the input. The new app gives one.
        let vague = ["Error (400): HTTP 400", "Error (400): Invalid request"];
        let vague = vague.iter().any(|v| real["wrong"] == *v);
        let says = own["wrong"].as_str().unwrap_or_default();
        // The sentences of this app end with a point.
        let point = |v: &Value| {
            v["wrong"]
                .as_str()
                .map(|t| t.trim_end_matches('.').to_owned())
        };
        let same = point(&real).is_some() && point(&real) == point(&own);
        let named = same || vague && says.starts_with("Error (400): ") && says.len() > 20;
        let mut both = [real, own.clone()];
        for (value, names) in both.iter_mut().zip(&mut self.names) {
            names.plain(value, self.started);
        }
        // As text: the order of the keys counts too.
        let [mut real, plain] = both.map(|v| v.to_string());
        if tool.starts_with("get_folder") {
            // Only the model knew the names that it gave the meetings. The new app does not show them.
            real = real.replace(" [M1]", "").replace(" [M2]", "");
        }
        if !named && real != plain {
            self.other
                .push(format!("{tool} {args}\n{}", differ(&real, &plain)));
        }
        own
    }

    /// Compares the rows too. Each part is a table and the columns that count.
    fn end(mut self, tables: &[(&str, &str)]) {
        for (table, columns) in tables {
            let query = format!("SELECT {columns} FROM {table} ORDER BY {columns};");
            let mut both = self.files.clone().map(|f| Value::from(sql(&f, &query)));
            for (rows, names) in both.iter_mut().zip(&mut self.names) {
                names.plain(rows, self.started);
            }
            let [real, own] = both.map(|v| v.to_string());
            if real != own {
                self.other
                    .push(format!("rows of {table}\n{}", differ(&real, &own)));
            }
        }
        println!("{} calls", self.calls);
        let all = self.other.join("\n");
        assert!(
            self.other.is_empty(),
            "{} are not equal:\n{all}",
            self.other.len()
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn vocabulary_and_dictations_are_the_ones_of_the_electron_app() {
    let mut rows = String::new();
    for i in 0..25 {
        let note = ["NULL", "'a note'", "'Ação'"][i % 3];
        rows += &format!(
            "INSERT INTO vocabulary (term, notes, created_at, updated_at) VALUES ('Term {i:02}', {note}, '2026-05-{:02} 10:00:00', '2026-06-01 10:00:00');\n",
            1 + i
        );
        let clean = ["NULL", "'Clean ação 100%'", "'Zoe said \"hi\"'"][i % 3];
        rows += &format!(
            "INSERT INTO transcription_history (raw_text, cleaned_text, voice_provider, voice_model, duration_ms, audio_duration_ms, cost_usd, language, created_at) VALUES ('raw words {i}', {clean}, 'mlx', 'voice-{}', {i}, 2000, {}, NULL, '2026-05-{:02} {:02}:30:00');\n",
            i % 2,
            [0.0, 0.25, 2.0][i % 3],
            1 + i / 2,
            (i * 5) % 24
        );
    }
    let mut both = Both::new(&rows);
    for args in [
        json!({}),
        json!({ "limit": 3, "offset": 20 }),
        json!({ "limit": 7, "offset": 21 }),
        json!({ "offset": 99 }),
        json!({ "search": " term 1 " }),
        json!({ "search": "AÇÃO" }),
        json!({ "search": "%" }),
    ] {
        both.call("list_vocabulary", args).await;
    }
    let long = "é".repeat(201);
    for entries in [
        json!([{ "term": " Kubernetes " }, { "term": "Term 01", "notes": "x" }, { "term": "kubernetes", "notes": null }]),
        json!([{ "term": "  " }]),
        json!([{ "term": long }]),
        json!([{ "term": "New", "notes": "y".repeat(2001) }]),
        json!([{ "term": "New", "notes": "  " }, { "term": "New" }]),
        json!(vec![json!({ "term": "many" }); 1001]),
    ] {
        both.call("add_vocabulary", json!({ "entries": entries }))
            .await;
    }
    for args in [
        json!({ "vocabulary_id": 3, "term": " Third " }),
        json!({ "vocabulary_id": 2, "notes": "" }),
        json!({ "vocabulary_id": 5, "term": "Term 06" }),
        json!({ "vocabulary_id": 6, "term": " " }),
        json!({ "vocabulary_id": 7 }),
        json!({ "vocabulary_id": 999, "term": "x" }),
    ] {
        both.call("update_vocabulary", args).await;
    }
    for args in [
        json!({ "vocabulary_id": 8 }),
        json!({ "vocabulary_id": 8, "confirm": false }),
        json!({ "vocabulary_id": 8, "confirm": true }),
        json!({ "vocabulary_id": 8, "confirm": true }),
    ] {
        both.call("delete_vocabulary", args).await;
    }
    for args in [
        json!({}),
        json!({ "search": "ação" }),
        json!({ "search": "\"hi\"" }),
        json!({ "search": "hi" }),
        json!({ "search": "-1" }),
        json!({ "start_date": "2026-05-04", "end_date": "2026-05-06" }),
        json!({ "search": "raw", "end_date": "2026-05-03", "limit": 2 }),
        json!({ "search": "ra", "start_date": "2026-05-11" }),
        json!({ "start_date": "yesterday", "end_date": "2026-5-3", "limit": 1 }),
    ] {
        both.call("list_dictations", args).await;
    }
    for (tool, args) in [
        ("get_dictation", json!({ "dictation_id": 2 })),
        ("get_dictation", json!({ "dictation_id": 999 })),
        ("delete_dictation", json!({ "dictation_id": 2 })),
        (
            "delete_dictation",
            json!({ "dictation_id": 2, "confirm": true }),
        ),
        (
            "delete_dictation",
            json!({ "dictation_id": 2, "confirm": true }),
        ),
        ("get_dictation", json!({ "dictation_id": 2 })),
    ] {
        both.call(tool, args).await;
    }
    both.end(&[
        ("vocabulary", "id, term, notes, updated_at"),
        ("transcription_history", "id, raw_text"),
    ]);
}

/// Folders in two levels, and meetings with each state, summary and sound.
fn library() -> String {
    let mut rows = String::from(
        "INSERT INTO meeting_folders (id, name, description, color, parent_id, created_at, updated_at) VALUES
           ('work', 'Work', 'All of it', 'teal', NULL, 1767000000000, 1767000000001),
           ('art', 'art', NULL, NULL, NULL, 1767000000002, 1767000000002),
           ('album', 'Álbum', NULL, 'puce', NULL, 1767000000003, 1767000000003),
           ('plan', 'Plan', NULL, 'red', 'work', 1767000000004, 1767000000004),
           ('empty', 'Empty', '', NULL, 'work', 1767000000005, 1767000000005);
         INSERT INTO tags (id, name, created_at) VALUES (1, 'budget', 1), (2, 'ação', 1);\n",
    );
    for i in 0..24 {
        let id = format!("m{i:02}");
        let folder = ["NULL", "'work'", "'plan'", "'art'", "'plan'"][i % 5];
        let status = [
            "recorded",
            "transcribed",
            "summarized",
            "failed",
            "summarized",
            "interrupted",
        ][i % 6];
        let sound = if i % 4 == 0 { "NULL" } else { "'/nowhere'" };
        let title = ["'Weekly plan'", "NULL", "'Review é'", "'Audio 12'"][i % 4];
        let guests = json!([{ "name": "Ana Souza", "email": "a@example.com" }, { "name": "", "email": "b@example.com" }]);
        let at = 1_768_000_000_000i64 + i as i64 * 3_600_000;
        rows += &format!(
            "INSERT INTO meetings (id, title, title_source, status, audio_dir, folder_id, started_at, duration_ms, created_at, calendar_attendees, language)
             VALUES ('{id}', {title}, '{}', '{status}', {sound}, {folder}, {at}, {}, {at}, '{}', 'en');\n",
            ["default", "user", "file"][i % 3],
            60_000 * (i + 1),
            if i % 3 == 0 { guests } else { json!([]) },
        );
        for (s, text) in [
            "Ana will send the new budget on Friday.",
            "We decided to ship in May,",
            "because São Paulo is ready.",
        ]
        .iter()
        .enumerate()
        {
            let state = if i % 7 == 3 && s == 1 { "failed" } else { "ok" };
            let better = if s == 2 {
                "'because São Paulo is really ready.'"
            } else {
                "NULL"
            };
            rows += &format!(
                "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, enhanced_text, status, speaker_label)
                 VALUES ('{id}-{s}', '{id}', 'system', {s}, {}, {}, '{text}', {better}, '{state}', 'S{}');\n",
                s * 5000,
                s * 5000 + 4000,
                1 + s % 2
            );
        }
        rows += &format!(
            "INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, updated_at) VALUES ('{id}', 'S1', '{}', 1);\n",
            ["Zoe", "ana souza", "Émile"][i % 3]
        );
        rows += &format!(
            "INSERT INTO meeting_tags (meeting_id, tag_id, source, created_at) VALUES ('{id}', {}, 'user', 1);\n",
            1 + i % 2
        );
        if status == "summarized" {
            let summary = json!({
                "overview": "The team looked at the budget.",
                "keyPoints": ["Budget"],
                "decisions": ["Ship in May", format!("Only here {i}")],
                "actionItems": [{ "task": "Send the budget", "owner": "Ana", "due": "Friday" }, { "task": format!("Own task {i}"), "owner": null, "due": null }],
                "openQuestions": ["Who pays?"],
            });
            rows += &format!(
                "INSERT INTO meeting_summaries (meeting_id, summary_json, markdown, created_at) VALUES ('{id}', '{summary}', '# Notes {i}', {});\n",
                at + 90_000_000
            );
        }
    }
    rows
}

#[tokio::test(flavor = "multi_thread")]
async fn the_folders_are_the_ones_of_the_electron_app() {
    let list = |kind: &str| {
        json!([
            { "text": format!("A {kind} of two [M1]"), "source_ids": ["m02", "m04"] },
            { "text": "Of a meeting that is gone", "source_ids": ["m99"] },
        ])
    };
    let rows = format!(
        "{}INSERT INTO folder_standing (folder_id, input_hash, bullets_json, decisions_json, questions_json, generated_at)
         VALUES ('work', 'old', '[\"It goes on [M2]\"]', '{}', '{}', 1769000000000);\n",
        library(),
        list("decision"),
        list("question")
    );
    let mut both = Both::new(&rows);
    for args in [
        json!({}),
        json!({ "limit": 2, "offset": 1 }),
        json!({ "offset": 9 }),
    ] {
        both.call("list_folders", args).await;
    }
    let refs = [
        json!({ "folder_id": "work" }),
        json!({ "path": "WORK" }),
        json!({ "path": " work / plan " }),
        json!({ "path": "álbum" }),
        json!({ "path": "Plan" }),
        json!({ "path": "a/b/c" }),
        json!({ "path": "Work/" }),
        json!({ "folder_id": "nope" }),
        json!({ "folder_id": "work", "path": "Work" }),
        json!({}),
    ];
    for args in &refs {
        both.call("get_folder_overview", args.clone()).await;
        both.call("get_folder_standing", args.clone()).await;
    }
    let long = "x".repeat(61);
    for args in [
        json!({ "name": " New " }),
        json!({ "name": "new" }),
        json!({ "name": "New", "parent": "work", "color": "pink", "description": "  text " }),
        json!({ "name": "Deep", "parent": "Work/Plan" }),
        json!({ "name": "Deep", "parent": "nowhere" }),
        json!({ "name": "a/b" }),
        json!({ "name": " " }),
        json!({ "name": long }),
    ] {
        both.call("create_folder", args).await;
    }
    for args in [
        json!({ "folder_id": "art", "name": "Art", "description": "New", "color": "blue" }),
        json!({ "folder_id": "art", "description": null, "color": null }),
        json!({ "folder_id": "art", "name": "work" }),
        json!({ "folder_id": "art" }),
        json!({ "path": "Work/Plan", "parent": "Art" }),
        json!({ "path": "Art/Plan", "parent": "", "name": "Top plan" }),
        json!({ "folder_id": "plan", "parent": "plan" }),
        json!({ "folder_id": "work", "parent": "art" }),
        json!({ "folder_id": "plan", "parent": "work", "name": "empty" }),
        json!({ "folder_id": "plan", "parent": "work" }),
        json!({ "folder_id": "nope", "name": "x" }),
        json!({ "path": "New", "parent": "Work" }),
    ] {
        both.call("update_folder", args).await;
    }
    for args in [
        json!({ "folder_id": "work" }),
        json!({ "folder_id": "work", "confirm": true }),
        json!({ "folder_id": "plan", "confirm": true }),
        json!({ "folder_id": "empty", "confirm": true }),
        json!({ "folder_id": "empty", "confirm": true }),
    ] {
        both.call("delete_folder", args).await;
    }
    let bullets = json!([
        "- One  line",
        "2. one line",
        "Two [M1]",
        " ",
        "y".repeat(240)
    ]);
    for args in [
        json!({ "folder_id": "work", "bullets": bullets }),
        json!({ "folder_id": "album", "bullets": ["Nothing yet"] }),
        json!({ "folder_id": "work", "bullets": [" ", "- "] }),
        json!({ "folder_id": "nope", "bullets": ["x"] }),
    ] {
        both.call("set_folder_standing", args).await;
    }
    for folder in ["work", "album"] {
        both.call("get_folder_standing", json!({ "folder_id": folder }))
            .await;
    }
    let view = both
        .call("get_folder_overview", json!({ "folder_id": "work" }))
        .await;
    let tasks = view["action_items"].as_array().unwrap().clone();
    assert!(tasks.len() > 3);
    for (key, done) in [
        (&tasks[0]["key"], true),
        (&tasks[1]["key"], true),
        (&tasks[1]["key"], false),
        (&json!("0123456789abcdef"), true),
        (&json!("no key"), true),
    ] {
        both.call(
            "set_action_item_done",
            json!({ "folder_id": "work", "key": key, "done": done }),
        )
        .await;
    }
    both.call("get_folder_overview", json!({ "folder_id": "work" }))
        .await;
    // A change after the text makes it old.
    both.call(
        "update_folder",
        json!({ "folder_id": "work", "description": "Other" }),
    )
    .await;
    both.call("get_folder_standing", json!({ "folder_id": "work" }))
        .await;
    both.end(&[
        (
            "meeting_folders",
            "name, description, color, created_at, updated_at, parent_id IS NULL",
        ),
        (
            "folder_standing",
            "folder_id, input_hash, bullets_json, decisions_json, generated_at",
        ),
        (
            "folder_action_item_state",
            "folder_id, item_key, done, updated_at",
        ),
    ]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_open_items_are_the_ones_of_the_electron_app() {
    let mut rows = library();
    for (i, kind) in ["action", "decision", "question", "action"]
        .iter()
        .enumerate()
    {
        let (folder, meeting) = [
            ("'plan'", "m02"),
            ("'work'", "m01"),
            ("NULL", "m00"),
            ("'plan'", "m04"),
        ][i];
        rows += &format!(
            "INSERT INTO ledger_items VALUES ('i{i}', {folder}, '{kind}', 'Item {i}', '{meeting}', {});\n",
            1_768_000_000_000i64 - i as i64
        );
        let states = [
            ["raised", "done"],
            ["raised", "open"],
            ["raised", "changed"],
            ["raised", "dropped"],
        ][i];
        for (k, state) in states.iter().enumerate() {
            let owner = if k == 1 { "'Ana'" } else { "NULL" };
            rows += &format!(
                "INSERT INTO ledger_marks VALUES ('k{i}{k}', 'i{i}', '{meeting}', {}, '{state}', {owner}, NULL, NULL, 'a quote', NULL, {k}, 'x', {k});\n",
                1_768_000_000_000i64 + (i % 3 * 10 + k) as i64
            );
        }
    }
    let mut both = Both::new(&rows);
    for args in [
        json!({}),
        json!({ "status": "all" }),
        json!({ "status": "all", "limit": 1, "offset": 1 }),
        json!({ "status": "done", "path": "work" }),
        json!({ "folder_id": "none" }),
        json!({ "folder_id": "nope" }),
        json!({ "kind": "action", "status": "all" }),
        json!({ "folder_id": "work", "path": "work" }),
    ] {
        both.call("list_open_items", args).await;
    }
    let quotes = [
        "send the NEW budget",
        "ship in May, because Sao Paulo",
        "sao paulo is really ready",
        "budget",
        "nobody said this line",
        " ",
    ];
    for (i, quote) in quotes.iter().enumerate() {
        let meeting = ["m06", "m07", "m02", "m03", "m10"][i % 5];
        let args = json!({ "meeting_id": meeting, "kind": "action", "text": format!(" New {i} "), "quote": quote, "owner": "Zoe " });
        both.call("create_open_item", args).await;
    }
    for args in [
        json!({ "meeting_id": "nope", "kind": "action", "text": "x", "quote": "a good quote" }),
        json!({ "meeting_id": "m01", "kind": "decision", "text": "  ", "quote": "a good quote" }),
        json!({ "meeting_id": "m01", "kind": "decision", "text": "x", "quote": "a good quote", "owner": " " }),
    ] {
        both.call("create_open_item", args).await;
    }
    for args in [
        json!({ "item_id": "i0", "text": " Better " }),
        json!({ "item_id": "i0", "kind": "question" }),
        json!({ "item_id": "i0" }),
        json!({ "item_id": "nope", "text": "x" }),
    ] {
        both.call("update_open_item", args).await;
    }
    for (item, meeting) in [
        ("i1", "m01"),
        ("i1", "m02"),
        ("i0", "m01"),
        ("i0", "m02"),
        ("i2", "m05"),
        ("i2", "m01"),
        ("i1", "m00"),
        ("nope", "m01"),
        ("i1", "nope"),
    ] {
        let args = json!({ "item_id": item, "meeting_id": meeting, "status": "changed", "quote": "We decided to ship", "reason": " Later " });
        both.call("add_open_item_mark", args).await;
    }
    for args in [
        json!({ "item_id": "i3" }),
        json!({ "item_id": "i3", "confirm": true }),
        json!({ "item_id": "i3", "confirm": true }),
    ] {
        both.call("delete_open_item", args).await;
    }
    both.call(
        "list_open_items",
        json!({ "status": "all", "folder_id": "work" }),
    )
    .await;
    both.end(&[
        ("ledger_items", "text, kind, folder_id, first_meeting_id, created_at"),
        ("ledger_marks", "meeting_id, meeting_date, status, owner, reason, quote, quote_start_ms, quote_ok, writer_model, item_id IS NULL"),
    ]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_meetings_are_the_ones_of_the_electron_app() {
    let rows = library()
        + "INSERT INTO meeting_speakers (meeting_id, speaker_label, suggested_name, suggested_evidence, suggested_kind, auto_assigned, auto_source, auto_confidence, updated_at, confirmed_at) VALUES ('m04', 'S2', 'Ana', 'says so', 'role', 1, 'voiceprint', 0.75, 1, 1767000000000);
           INSERT INTO meeting_speakers (meeting_id, speaker_label, merged_into, updated_at) VALUES ('m02', 'S2', 'S1', 1);
           UPDATE meeting_segments SET speaker_label = NULL WHERE id = 'm05-1';
           UPDATE meeting_segments SET source = 'mic', speaker_label = NULL WHERE id = 'm06-0';
           UPDATE meetings SET speaker_names_lost = '[\"Zoe\"]', retention_exempt = 1, context = 'About it' WHERE id = 'm05';
           UPDATE meeting_summaries SET partial = 1 WHERE meeting_id = 'm04';
           UPDATE meetings SET audio_dir = NULL WHERE id = 'm01';";
    let mut both = Both::new(&rows);
    for args in [
        json!({}),
        json!({ "limit": 5, "offset": 21 }),
        json!({ "folder_id": "none" }),
        json!({ "path": "Work", "limit": 3 }),
        json!({ "folder_id": "nope" }),
        json!({ "path": "nope" }),
    ] {
        both.call("list_meetings", args).await;
    }
    for id in ["m00", "m01", "m02", "m03", "m04", "m05", "m06", "nope"] {
        for tool in ["get_meeting", "get_transcript", "get_summary_versions"] {
            both.call(tool, json!({ "meeting_id": id })).await;
        }
    }
    let part = json!({ "meeting_id": "m02", "offset": 1, "limit": 1 });
    both.call("get_transcript", part).await;
    both.call(
        "get_transcript",
        json!({ "meeting_id": "m02", "offset": 9 }),
    )
    .await;
    both.call("list_tags", json!({ "limit": 1 })).await;
    for args in [
        json!({ "title": " New " }),
        json!({ "title": "  " }),
        json!({}),
        json!({ "context": "  a ", "language": null }),
        json!({ "context": null }),
        json!({ "context": "" }),
        json!({ "language": " pt " }),
        json!({ "language": "   " }),
    ] {
        let mut args = args;
        args["meeting_id"] = json!("m02");
        both.call("update_meeting", args).await;
    }
    both.call(
        "update_meeting",
        json!({ "meeting_id": "nope", "title": "x" }),
    )
    .await;
    let event = |title: &str| json!({ "id": "e", "title": title, "start": 1, "end": 2, "url": "https://x", "attendees": [{ "name": "A", "email": "a@x", "isOrganizer": true }] });
    // `m02` has a title of the person, `m01` has none, and `m03` has the one of a file or of nobody.
    for id in ["m01", "m02", "m03", "nope"] {
        for event in [event("Event"), event(" "), event("Other"), json!(null)] {
            let args = json!({ "meeting_id": id, "event": event });
            both.call("set_calendar_link", args).await;
            both.call("get_meeting", json!({ "meeting_id": id })).await;
        }
    }
    for (id, all) in [
        (
            "m01",
            json!([{ "name": " Bo " }, { "name": "C", "email": " c@x " }]),
        ),
        ("m02", json!([])),
        ("m03", json!([{ "name": "  " }])),
        ("nope", json!([])),
    ] {
        both.call(
            "set_attendees",
            json!({ "meeting_id": id, "attendees": all }),
        )
        .await;
    }
    let many: Vec<String> = (0..21).map(|n| format!("t{n}")).collect();
    for (id, tags) in [
        ("m01", json!(["B  x", "a", "A "])),
        ("m02", json!([])),
        ("m03", json!(many)),
        ("nope", json!(["a"])),
    ] {
        both.call(
            "set_meeting_tags",
            json!({ "meeting_id": id, "tags": tags }),
        )
        .await;
    }
    for args in [
        json!({ "meeting_ids": ["m01", "m02", "m01"], "path": "art" }),
        json!({ "meeting_ids": ["m02"], "folder_id": null }),
        json!({ "meeting_ids": ["m03"], "folder_id": "nope" }),
        json!({ "meeting_ids": ["m03", "nope"], "folder_id": "art" }),
        json!({ "meeting_ids": ["m03"] }),
        json!({ "meeting_ids": ["m03"], "folder_id": "art", "path": "art" }),
    ] {
        both.call("move_meetings", args).await;
    }
    for args in [
        json!({ "label": "S1", "display_name": " Bo " }),
        json!({ "label": "S2", "merged_into": "S1" }),
        json!({ "label": "S2", "merged_into": null, "display_name": "Cy" }),
        json!({ "label": "S1", "display_name": null }),
        json!({ "label": "S9", "display_name": "x" }),
        json!({ "label": "S1", "merged_into": "S9" }),
        json!({ "label": "S1" }),
    ] {
        let mut args = args;
        args["meeting_id"] = json!("m06");
        both.call("update_speaker", args).await;
    }
    for (id, all) in [
        (
            "m01",
            json!([{ "id": "m01-0", "enhanced_text": " x " }, { "id": "m01-2", "enhanced_text": null }]),
        ),
        (
            "m01",
            json!([{ "id": "m01-1", "enhanced_text": "y" }, { "id": "m02-0", "enhanced_text": "z" }]),
        ),
        ("nope", json!([{ "id": "a", "enhanced_text": null }])),
    ] {
        both.call(
            "set_enhanced_segments",
            json!({ "meeting_id": id, "segments": all }),
        )
        .await;
    }
    let fields = json!({ "openQuestions": ["Who?"], "overview": "o", "keyPoints": ["k"], "decisions": [], "actionItems": [{ "task": "t", "owner": null, "due": "Friday" }] });
    for (id, text) in [
        ("m02", " # One "),
        ("m02", "# Two"),
        ("m00", "# New"),
        ("m02", "  "),
        ("nope", "x"),
    ] {
        let args = json!({ "meeting_id": id, "markdown": text, "summary_json": fields });
        both.call("set_summary", args).await;
        both.call("get_summary_versions", json!({ "meeting_id": id }))
            .await;
        both.call("get_meeting", json!({ "meeting_id": id })).await;
    }
    for args in [
        json!({ "meeting_id": "m07" }),
        json!({ "meeting_id": "m07", "confirm": true }),
        json!({ "meeting_id": "m07", "confirm": true }),
    ] {
        both.call("delete_meeting", args).await;
    }
    both.call("cancel_meeting_job", json!({ "meeting_id": "m01" }))
        .await;
    both.call("cancel_meeting_job", json!({ "meeting_id": "nope" }))
        .await;
    both.call(
        "start_meeting_job",
        json!({ "meeting_id": "nope", "kind": "enhance" }),
    )
    .await;
    both.end(&[
        ("meetings", "id, title, title_source, status, folder_id, language, context, calendar_event_id, calendar_title, calendar_start, calendar_url, calendar_attendees"),
        ("meeting_tags JOIN tags ON tags.id = tag_id", "meeting_id, name, source"),
        ("meeting_segments", "id, text, enhanced_text"),
        ("meeting_speakers", "meeting_id, speaker_label, display_name, suggested_name, merged_into, auto_assigned, auto_source, confirmed_at"),
        ("meeting_summaries", "meeting_id, markdown, summary_json, llm_provider, llm_model, input_tokens, cost_usd, partial, created_at"),
        ("meeting_summary_versions", "meeting_id, markdown, summary_json, llm_provider, replaced_at"),
    ]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_conversations_are_the_ones_of_the_electron_app() {
    let trace = json!({"scope": {"kind": "all"}, "intent": null, "router": "skipped", "steps": [{"stage": "answer", "name": "direct", "rows": 1, "ms": 5, "note": null}],
        "calls": 1, "sources_dropped": [], "history_turns_dropped": 0, "source_tokens": 5});
    let cite = json!([{"label": "S1", "kind": "summary", "meeting_id": "m02", "title": "Review é", "started_at": 5, "start_ms": null, "item_id": null, "text": "x"}]);
    let blocks = json!([{"kind": "markdown", "text": "On Friday [S1].", "cites": ["S1"]}]);
    let rows = library()
        + &format!(
            "INSERT INTO chat_threads (id, meeting_id, folder_id, title, created_at, updated_at) VALUES ('t1', NULL, NULL, 'When?', 1, 5), ('t2', NULL, NULL, NULL, 2, 9), ('t3', 'm02', NULL, 'Of a meeting', 3, 3), ('t4', NULL, 'plan', 'Of a folder', 4, 4);
             INSERT INTO chat_messages (thread_id, role, content, blocks_json, cites_json, trace_json, run_id, model_id, provider, ms, created_at) VALUES
               ('t1', 'user', 'When do we ship?', '[]', '[]', NULL, NULL, NULL, NULL, NULL, 1), ('t1', 'assistant', 'On Friday [S1].', '{blocks}', '{cite}', '{trace}', 'r', 'gemma', 'server', 1400, 2),
               ('t1', 'user', 'And?', NULL, NULL, NULL, NULL, NULL, NULL, NULL, 3), ('t1', 'assistant', 'broken', '{{', '[]', NULL, NULL, NULL, NULL, NULL, 4);\n"
        );
    let mut both = Both::new(&rows);
    for args in [
        json!({}),
        json!({ "limit": 1 }),
        json!({ "meeting_id": "m02" }),
        json!({ "meeting_id": "nope" }),
        json!({ "path": "work/plan" }),
        json!({ "folder_id": "work" }),
        json!({ "folder_id": "work", "path": "work" }),
    ] {
        both.call("list_ask_threads", args).await;
    }
    for id in ["t1", "t2", "t3", "t4", "nope"] {
        both.call("get_ask_thread", json!({ "thread_id": id }))
            .await;
    }
    for (id, title) in [("t1", " Ship "), ("t2", "  "), ("nope", "x")] {
        both.call(
            "rename_ask_thread",
            json!({ "thread_id": id, "title": title }),
        )
        .await;
    }
    for args in [
        json!({ "thread_id": "t3" }),
        json!({ "thread_id": "t3", "confirm": true }),
        json!({ "thread_id": "t3", "confirm": true }),
    ] {
        both.call("delete_ask_thread", args).await;
    }
    both.call("search_meetings", json!({ "query": "budget" }))
        .await;
    both.call(
        "search_meetings",
        json!({ "query": "budget", "path": "nope" }),
    )
    .await;
    both.end(&[
        (
            "chat_threads",
            "id, title, meeting_id, folder_id, updated_at",
        ),
        ("chat_messages", "thread_id, content, blocks_json"),
    ]);
}

/// These do nothing in this app, so an agent does not see them.
const NOT_HERE: [&str; 7] = [
    "live_captions_pill",
    "live_chat_enabled",
    "llm_task_assignments",
    "meeting_asr_context",
    "meeting_folder_show_action_items",
    "mlx_llm_keep_ready",
    "pill_cancel_button",
];

impl Both {
    /// Both answers, when they are not equal on purpose.
    async fn two(&mut self, tool: &str, args: Value) -> [Value; 2] {
        let (real, _) = self.real.call(tool, &args);
        let asked = Question {
            agent: "parity/1".into(),
            tool: Some(tool.into()),
            args,
        };
        let own = match self.core.answer_agent(asked).await {
            Answer::Done(text) | Answer::Wrong(text) | Answer::Off(text) => text,
        };
        [real, own].map(|t| serde_json::from_str(&t).unwrap_or(Value::String(t)))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_settings_and_models_are_the_ones_of_the_electron_app() {
    let rows = "INSERT INTO model_configs (provider, model_id, model_name, type, is_default, created_at) VALUES
            ('openai', 'gpt', 'GPT', 'llm', 0, '2026-05-01 10:00:00'), ('local-mlx-llm', 'local-mlx-llm/gemma-4-e2b-qat-4bit', 'Gemma', 'llm', 1, '2026-04-01 10:00:00'),
            ('local-mlx', 'local-mlx/qwen3-0.6b-8bit', 'Qwen', 'voice', 1, '2026-05-02 10:00:00');
        INSERT INTO settings (key, value) VALUES ('theme', 'dark'), ('owner_name', 'Zoe'), ('mcp_enabled', 'true'), ('llm_task_assignments', '{\"cleanup\":{\"mode\":\"auto\"}}');\n";
    let mut both = Both::new(rows);

    let [real, own] = both.two("list_settings", json!({})).await;
    let mut real = real.as_array().unwrap().clone();
    let all = real.len();
    real.retain(|e| !NOT_HERE.iter().any(|k| e["key"] == *k));
    assert_eq!(real.len() + NOT_HERE.len(), all);
    for (real, own) in real.iter_mut().zip(own.as_array().unwrap()) {
        if real["key"] == "meeting_chat_enabled" {
            real["description"] = own["description"].clone(); // here it is the small window
        }
        assert_eq!(real.to_string(), own.to_string());
    }
    assert_eq!(real.len(), own.as_array().unwrap().len());

    for entry in &real {
        let key = &entry["key"];
        for value in [
            "", "true", "false", "7", "-1", " 30 ", "-", "1.5", "{}", "[1", "off", "dark", "low",
            "x",
        ] {
            let args = json!({ "key": key, "value": value });
            both.call("set_setting", args).await;
        }
    }
    for key in [
        "mcp_enabled",
        "chat_auto_allow_folders",
        "network_proxy_url",
        "nope",
        "toString",
    ] {
        both.call("set_setting", json!({ "key": key, "value": "true" }))
            .await;
    }
    for key in NOT_HERE {
        let [_, own] = both
            .two("set_setting", json!({ "key": key, "value": "" }))
            .await;
        let text = own.as_str().unwrap();
        assert!(text.starts_with("Unknown or protected setting: "), "{text}");
    }
    both.call("set_app_settings", json!({})).await;
    for (tool, args) in [
        ("get_app_settings", json!({})),
        ("set_app_settings", json!({ "auto_update": true })),
    ] {
        let [_, own] = both.two(tool, args).await;
        let text = own.as_str().unwrap();
        assert!(
            text.starts_with("This version of Openstyle does not have"),
            "{text}"
        );
    }

    let plain = |model: &mut Value| {
        let model = model.as_object_mut().unwrap();
        // The old app also tells how much memory it would give to the model.
        assert!(model.shift_remove("fit").is_some() && model.shift_remove("family").is_some());
        // It recommends one by the memory of the Mac. The page Models of this app always has the same one.
        model["recommended"] = (model["model"] == "gemma-4-e2b-qat-4bit").into();
    };
    let [mut real, own] = both.two("list_models", json!({})).await;
    for model in real["builtin"]["models"].as_array_mut().unwrap() {
        plain(model);
    }
    assert_eq!(
        real["configured"].to_string(),
        own["configured"].to_string()
    );
    let lists = [&real, &own].map(|l| l["builtin"]["models"].as_array().unwrap());
    for (real, own) in lists[0].iter().zip(lists[1]) {
        assert_eq!(real.to_string(), own.to_string());
    }
    assert_eq!(lists[0].len(), lists[1].len());
    let ids = own["builtin"]["models"].as_array().unwrap().clone();
    assert!(!ids.is_empty());
    for model in ids {
        let args = json!({ "model_id": model["model"] });
        let [mut real, own] = both.two("get_download_status", args).await;
        plain(&mut real);
        assert_eq!(real, own);
    }
    for tool in ["get_download_status", "download_model"] {
        both.call(tool, json!({ "model_id": "nope" })).await;
    }
    both.call("list_jobs", json!({})).await;
    let keys = NOT_HERE.map(|k| format!("'{k}'")).join(", ");
    let table = format!("settings WHERE key NOT IN ({keys}) AND key NOT LIKE 'llm_profile_links%'");
    both.end(&[(&table, "key, value")]);
}

#[derive(Default)]
struct Heard(std::sync::atomic::AtomicUsize);

impl AgentListener for Heard {
    fn changed(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn the_door_is_open_until_the_app_ends() {
    let folder = tempfile::tempdir_in("/tmp").unwrap();
    let data = folder.path().join("data");
    let core = || {
        let data = data.to_string_lossy().into_owned();
        OpenstyleCore::new(data, VEC0.into(), Programs::default(), Arc::new(NoSecrets)).unwrap()
    };
    let (own, heard) = (core(), Arc::new(Heard::default()));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let ask = |tool: &str, args: Value| {
        let question = Question {
            agent: "test/1".into(),
            tool: Some(tool.into()),
            args,
        };
        rt.block_on(openstyle_agents::door::ask(&data, &question))
    };
    let count = || heard.0.load(std::sync::atomic::Ordering::SeqCst);
    let closed = Answer::Off(openstyle_agents::NOT_RUNNING.into());
    assert_eq!(ask("list_folders", json!({})), closed);

    own.open_to_agents(heard.clone()).unwrap();
    own.open_to_agents(heard.clone()).unwrap();
    assert!(matches!(ask("list_folders", json!({})), Answer::Done(_)));
    assert_eq!(count(), 0, "a look is no change");
    assert!(matches!(
        ask("create_folder", json!({ "name": "  " })),
        Answer::Wrong(_)
    ));
    assert_eq!(count(), 0, "a fault is no change");
    assert!(matches!(
        ask("create_folder", json!({ "name": "New" })),
        Answer::Done(_)
    ));
    assert_eq!(count(), 1);

    // A second app with the same data does not take the door.
    let other = core();
    let fault = other.open_to_agents(heard.clone()).unwrap_err();
    assert!(fault.to_string().contains("Another Openstyle"), "{fault}");
    other.stop();
    assert!(matches!(ask("list_folders", json!({})), Answer::Done(_)));

    own.set_setting("mcp_enabled".into(), Some("false".into()))
        .unwrap();
    assert_eq!(
        ask("list_folders", json!({})),
        Answer::Off(openstyle_agents::ACCESS_OFF.into())
    );
    own.stop();
    assert!(!data.join("agents/app.sock").exists());
    assert_eq!(ask("list_folders", json!({})), closed);
    own.open_to_agents(heard.clone()).unwrap();
    assert!(!data.join("agents/app.sock").exists(), "the app ends");
}

/// A tool is at work when the app ends, or when the person turns the access off. Then nothing of it goes on.
#[test]
fn no_work_for_an_agent_goes_on_after_the_end() {
    use std::os::unix::fs::PermissionsExt;
    for off in [false, true] {
        let folder = tempfile::tempdir_in("/tmp").unwrap();
        let path = |name: &str| folder.path().join(name);
        // It finds the voices of a meeting, and never comes to an end.
        std::fs::create_dir(path("helpers")).unwrap();
        let helper = path("helpers/fluidaudio-diarize");
        let text = format!(
            "#!/bin/sh\ntouch '{}'\nexec sleep 600\n",
            path("began").display()
        );
        std::fs::write(&helper, text).unwrap();
        std::fs::set_permissions(&helper, PermissionsExt::from_mode(0o755)).unwrap();
        let (data, text) = (path("data"), |p: PathBuf| p.to_string_lossy().into_owned());
        let programs = Programs {
            helpers: Some(text(path("helpers"))),
            voice_models: Some(text(path("helpers"))),
            ..Programs::default()
        };
        let core = OpenstyleCore::new(
            text(data.clone()),
            VEC0.into(),
            programs,
            Arc::new(NoSecrets),
        )
        .unwrap();
        let meeting = data.join("meetings/m1");
        std::fs::create_dir_all(&meeting).unwrap();
        let mut wav =
            b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data"
                .to_vec();
        wav.extend(64_000u32.to_le_bytes());
        wav.resize(44 + 64_000, 1);
        std::fs::write(meeting.join("system.wav"), wav).unwrap();
        let file = data.join("openstyle-native.sqlite");
        sql(&file, &format!("INSERT INTO meetings (id, title, status, audio_dir, created_at) VALUES ('m1', 'One', 'transcribed', '{}', 1);
            INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label) VALUES ('s', 'm1', 'system', 0, 0, 1000, 'Hello.', 'ok', '1');", meeting.display()));
        let heard = Arc::new(Heard::default());
        core.open_to_agents(heard.clone()).unwrap();
        let count = || heard.0.load(std::sync::atomic::Ordering::SeqCst);
        let rows = || {
            sql(
                &file,
                "SELECT m.status, m.title, s.speaker_label FROM meetings m JOIN meeting_segments s ON s.meeting_id = m.id;",
            )
        };
        let before = rows();

        let (to, began) = (data.clone(), std::time::Instant::now());
        let asked = std::thread::spawn(move || {
            let question = Question {
                agent: "test/1".into(),
                tool: Some("start_meeting_job".into()),
                args: json!({ "meeting_id": "m1", "kind": "diarize" }),
            };
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(openstyle_agents::door::ask(&to, &question))
        });
        while !path("began").exists() {
            assert!(
                !asked.is_finished() && began.elapsed().as_secs() < 20,
                "{:?}",
                asked.join()
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let why = match off {
            true => {
                core.set_setting("mcp_enabled".into(), Some("false".into()))
                    .unwrap();
                openstyle_agents::ACCESS_OFF
            }
            false => {
                core.stop();
                openstyle_agents::NOT_RUNNING
            }
        };
        assert_eq!(asked.join().unwrap(), Answer::Off(why.into()));
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!((count(), rows()), (0, before), "off: {off}");
        core.stop();
    }
}

/// By hand, because it needs Claude Code on this Mac. Its settings are in an empty folder, never those of the person, and
/// it asks no model:   cargo nextest run -p fake-providers --test mcp --run-ignored only real_clients --no-capture
#[test]
#[ignore = "needs Claude Code"]
fn real_clients_reach_the_app() {
    let folder = tempfile::tempdir_in("/tmp").unwrap();
    let data = folder.path().join("data");
    let text = data.to_string_lossy().into_owned();
    let core =
        OpenstyleCore::new(text, VEC0.into(), Programs::default(), Arc::new(NoSecrets)).unwrap();
    let heard = Arc::new(Heard::default());
    core.open_to_agents(heard.clone()).unwrap();
    let program = format!("{MAC}/target/debug/openstyle-mcp");

    let output = Command::new("node")
        .arg(format!("{MAC}/tools/electron-db/client.mjs"))
        .args([program.as_ref(), data.as_os_str()])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let said: Value = serde_json::from_str(&text)
        .unwrap_or_else(|_| panic!("{text}{}", String::from_utf8_lossy(&output.stderr)));
    println!("{said}");
    assert_eq!(
        [&said["server"], &said["tools"]],
        [&json!("openstyle"), &json!(50)]
    );
    assert_ne!(said["made"]["isError"], true);
    let list = said["list"]["content"][0]["text"].as_str().unwrap();
    assert!(list.contains("From a client"), "{list}");
    assert_eq!(said["wrong"]["isError"], true);
    assert_eq!(heard.0.load(std::sync::atomic::Ordering::SeqCst), 1);

    let (own, here) = (
        folder.path().join("claude"),
        folder.path().canonicalize().unwrap(),
    );
    std::fs::create_dir(&own).unwrap();
    let settings = json!({
        "hasCompletedOnboarding": true,
        "projects": { here.to_string_lossy(): { "hasTrustDialogAccepted": true } },
        "mcpServers": { "openstyle": { "type": "stdio", "command": program, "args": ["--user-data", data] } },
    });
    std::fs::write(own.join(".claude.json"), settings.to_string()).unwrap();
    let claude = || {
        let output = Command::new("claude")
            .args(["mcp", "list"])
            .current_dir(&here)
            .env("CLAUDE_CONFIG_DIR", &own)
            .env("DISABLE_AUTOUPDATER", "1")
            .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let open = claude();
    println!("{open}");
    assert!(
        open.contains("openstyle") && open.contains("Connected"),
        "{open}"
    );
    core.stop();
}
