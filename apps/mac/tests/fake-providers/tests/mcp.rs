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
        let core = || {
            let data = data.to_string_lossy().into_owned();
            OpenstyleCore::new(data, VEC0.into(), Programs::default(), Arc::new(NoSecrets)).unwrap()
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
        let vague = real["wrong"] == "Error (400): HTTP 400";
        let says = own["wrong"].as_str().unwrap_or_default();
        let named = vague && says.starts_with("Error (400): ") && says.len() > 20;
        let mut both = [real, own.clone()];
        for (value, names) in both.iter_mut().zip(&mut self.names) {
            names.plain(value, self.started);
        }
        // As text: the order of the keys counts too.
        let [real, plain] = both.map(|v| v.to_string());
        if !named && real != plain {
            self.other
                .push(format!("{tool} {args}\n  real {real}\n  own  {plain}"));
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
                    .push(format!("rows of {table}\n  real {real}\n  own  {own}"));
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
        json!({ "vocabulary_id": 4, "notes": "" }),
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
