//! The overview of a folder through the API of Swift, against the code of the Electron app on the same database.
//! All texts are made.

mod common;

use common::Fake;
use openstyle_core::*;
use openstyle_meetings::standing::shown;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: String) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
        Ok(())
    }
}

struct Random(u64);
impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn pick<'t, T: ?Sized>(&mut self, from: &[&'t T]) -> &'t T {
        from[self.below(from.len())]
    }
}

const ITEMS: [&str; 14] = [
    "We ship the new release on Friday.",
    "Agreed to ship the new release on friday with the team.",
    "The price of the lamp goes up to 90 euros",
    "The price of the lamp goes up to 95 euros",
    "Send the contract to the client",
    "Ana sends the contract to the client",
    "Enviar  o contrato ao cliente na segunda",
    "Who pays for the garden and the gate?",
    "Who pays for the garden?",
    "The office in Lisbon opens in March",
    "会議は金曜日です。",
    "It's the client's choice",
    "Ok",
    " ",
];
const PEOPLE: [&str; 7] = [
    "Ana Souza",
    "ana souza",
    "Søren",
    "Émile",
    "Zoe",
    "elena",
    "Bartholomew",
];
const FOLDERS: [&str; 4] = ["work", "inner", "home", "empty"];

fn open(dir: &Path, programs: Programs) -> Arc<OpenstyleCore> {
    let vec0 = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
    );
    let data = dir.to_string_lossy().into_owned();
    OpenstyleCore::new(data, vec0.into(), programs, Arc::new(NoSecrets)).unwrap()
}

fn pipe(mut command: Command, input: &str) -> String {
    let child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = child.unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn sql(file: &Path, sql: &str) {
    let mut command = Command::new("/usr/bin/sqlite3");
    command.arg(file);
    pipe(
        command,
        &format!("PRAGMA trusted_schema = ON; PRAGMA foreign_keys = ON;\n{sql}"),
    );
}

fn electron(file: &Path, steps: &[Value]) -> Vec<Value> {
    let mut command = Command::new("node");
    let tool = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/electron-db/overview.mjs"
    );
    command
        .arg(tool)
        .arg(file)
        .env("TMPDIR", std::env::temp_dir());
    let steps: String = steps.iter().map(|s| format!("{s}\n")).collect();
    let out = pipe(command, &steps);
    let lines = out.lines().filter_map(|l| l.strip_prefix('\u{1e}'));
    lines.map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn fill(random: &mut Random) -> String {
    let quoted = |t: &str| format!("'{}'", t.replace('\'', "''"));
    let mut sql = String::from(
        "BEGIN; INSERT INTO meeting_folders (id, name, description, parent_id, created_at, updated_at) VALUES
           ('work', 'Work', '  All about work. ', NULL, 1, 1), ('inner', 'Inner', NULL, 'work', 1, 1), ('home', 'Home', '', NULL, 1, 1), ('empty', 'Empty', NULL, NULL, 1, 1);
         INSERT INTO tags (id, name, created_at) VALUES ('t0', 'money', 1), ('t1', 'urgent', 1), ('t2', 'art', 1);\n",
    );
    for m in 0..26 {
        let folder = ["'work'", "'inner'", "'home'", "NULL"][random.below(4)];
        let title = ["NULL".into(), quoted(&format!("Talk {m}"))][random.below(2)].clone();
        let start = if random.below(8) == 0 {
            "NULL".into()
        } else {
            (random.below(20) * 86_400_000).to_string()
        };
        // Old rows can have no time.
        let came = if m % 6 == 5 {
            "NULL".into()
        } else {
            m.to_string()
        };
        let start = if m % 12 == 5 { "NULL".into() } else { start };
        let guests: Vec<Value> = (0..random.below(4))
            .map(|_| json!({"name": random.pick(&PEOPLE), "email": "x@example.com"}))
            .collect();
        let guests = if random.below(4) == 0 {
            json!([{"name": " ", "email": "guest@example.com"}, 3])
        } else {
            json!(guests)
        };
        let language = ["NULL", "'en'", "'pt'"][random.below(3)];
        sql += &format!(
            "INSERT INTO meetings (id, title, status, started_at, created_at, duration_ms, folder_id, language, calendar_attendees) VALUES ('m{m:02}', {title}, 'summarized', {start}, {came}, {}, {folder}, {language}, {});\n",
            m * 1000,
            quoted(&guests.to_string())
        );
        for (label, name) in [("1", random.pick(&PEOPLE)), ("2", "")] {
            sql += &format!(
                "INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, updated_at) VALUES ('m{m:02}', '{label}', {}, 1);\n",
                quoted(name)
            );
        }
        sql += &format!(
            "INSERT INTO meeting_tags (meeting_id, tag_id, source, created_at) VALUES ('m{m:02}', 't{}', 'user', 1);\n",
            random.below(3)
        );
        let list = |r: &mut Random| {
            (0..r.below(4))
                .map(|_| json!(r.pick(&ITEMS)))
                .collect::<Value>()
        };
        let tasks: Value = (0..random.below(4)).map(|_| json!({"task": random.pick(&ITEMS), "owner": ([None, Some("Ana"), Some("Zoe")][random.below(3)]), "due": ([None, Some("Friday")][random.below(2)])})).collect();
        let summary = json!({"overview": format!("{} And more.", random.pick(&ITEMS)), "keyPoints": list(random), "decisions": list(random), "openQuestions": list(random), "actionItems": tasks});
        let (summary, markdown) = match random.below(6) {
            0 => continue,
            1 => ("NULL".into(), "'# Old\n\n- One line.'"),
            _ => (quoted(&summary.to_string()), "'x'"),
        };
        sql += &format!(
            "INSERT INTO meeting_summaries (meeting_id, summary_json, markdown, created_at) VALUES ('m{m:02}', {summary}, {markdown}, {});\n",
            if m % 5 == 3 {
                "NULL".into()
            } else {
                m.to_string()
            }
        );
    }
    sql + "COMMIT;"
}

/// Our answer with the names of the Electron app.
fn as_electron(o: &FolderOverview) -> Value {
    let meeting =
        |m: &ItemMeeting| json!({"meeting_id": m.id, "title": m.title, "started_at": m.started_at});
    let items = |all: &[FolderItem]| {
        let all = all.iter().map(|i| json!({"key": i.key, "text": i.text, "sources": i.meetings.iter().map(meeting).collect::<Vec<_>>()}));
        all.collect::<Vec<_>>()
    };
    let tasks = o.tasks.iter().zip(items(&o.tasks)).map(|(t, mut v)| {
        v["owner"] = json!(t.owner);
        v["due"] = json!(t.due);
        v["done"] = json!(t.done);
        v
    });
    let moments = o.moments.iter().map(|m| {
        let mut v = meeting(&m.meeting);
        v["duration_ms"] = json!(m.duration_ms);
        v["gist"] = json!(m.text);
        v
    });
    let counts = |all: &[FolderCount]| {
        all.iter()
            .map(|c| json!({"name": c.name, "meeting_count": c.meetings}))
            .collect::<Vec<_>>()
    };
    json!({
        "summarized": o.summarized, "action_items": tasks.collect::<Vec<_>>(), "decisions": items(&o.decisions), "open_questions": items(&o.questions),
        "curated": o.curated, "timeline": moments.collect::<Vec<_>>(), "people": counts(&o.people), "tags": counts(&o.tags),
        "standing": o.standing.as_ref().map(|s| json!({"bullets": s.points, "generated_at": s.written_at, "stale": s.is_old})), "can_generate": o.can_write,
    })
}

struct Case {
    _dir: tempfile::TempDir,
    core: Arc<OpenstyleCore>,
    file: PathBuf,
    copy: PathBuf,
}

impl Case {
    fn new(seed: u64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let core = open(&dir.path().join("data"), Programs::default());
        let (file, copy) = (
            dir.path().join("data/openstyle-native.sqlite"),
            dir.path().join("copy.db"),
        );
        sql(&file, &fill(&mut Random(seed)));
        sql(&file, &format!("VACUUM INTO '{}';", copy.display()));
        Self {
            _dir: dir,
            core,
            file,
            copy,
        }
    }

    async fn compare(&self, when: &str) {
        let steps = FOLDERS
            .iter()
            .flat_map(|f| [json!(["overview", f]), json!(["standing", f])]);
        let theirs = electron(&self.copy, &steps.collect::<Vec<_>>());
        for (folder, theirs) in FOLDERS.iter().zip(theirs.chunks(2)) {
            let own = as_electron(&self.core.folder_overview(folder.to_string()).await.unwrap());
            let (o, s) = (&theirs[0], &theirs[1]);
            let theirs = json!({
                "summarized": o["counts"]["summarized"], "action_items": o["action_items"], "decisions": o["decisions"], "open_questions": o["open_questions"],
                "curated": o["curated"]["active"], "timeline": o["timeline"], "people": o["people"], "tags": o["tags"],
                "standing": s["standing"], "can_generate": s["can_generate"],
            });
            for (part, own) in own.as_object().unwrap() {
                assert_eq!(own, &theirs[part], "{when}: {part} of {folder}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_overview_as_the_electron_app() {
    let mut marked = 0;
    for seed in 1..=6 {
        let case = Case::new(seed);
        case.compare("new").await;
        let mut steps = vec![];
        for folder in ["work", "inner"] {
            let all = case.core.folder_overview(folder.into()).await.unwrap();
            for task in all.tasks.iter().step_by(2) {
                case.core
                    .finish_folder_task(folder.into(), task.key.clone(), true)
                    .unwrap();
                steps.push(json!(["done", folder, task.key, true]));
            }
            for (kind, name, items) in [
                (FolderItemKind::Decision, "decision", &all.decisions),
                (FolderItemKind::Question, "question", &all.questions),
            ] {
                for item in items.iter().step_by(3) {
                    case.core
                        .hide_folder_item(folder.into(), kind, item.key.clone(), true)
                        .unwrap();
                    steps.push(json!(["hide", folder, name, item.key, true]));
                }
            }
        }
        marked += steps.len();
        assert!(electron(&case.copy, &steps).iter().all(|done| done == true));
        case.compare("after the marks").await;

        // A model wrote about the folder: some of its items are about a meeting that is not here.
        let list = r#"[{"text":" The lamp costs 95 euros. ","source_ids":["m01","m02","m03","m04","m05","gone"]},{"text":"Nobody said it","source_ids":["gone"]},{"text":"the lamp costs 95  euros.","source_ids":["m01","m02","m03","m04","m05"]},{"text":"","source_ids":[]}]"#;
        for file in [&case.file, &case.copy] {
            sql(
                file,
                &format!(
                    "INSERT INTO folder_standing (folder_id, input_hash, bullets_json, decisions_json, questions_json, generated_at) VALUES ('work', 'old', '[\"- One  point\",\"one point\",\"2. Two\",\"\"]', '{list}', '[]', 77), ('home', 'old', '[\"One\"]', NULL, NULL, 78);"
                ),
            );
        }
        case.compare("after a model").await;
        let written = case.core.folder_overview("work".into()).await.unwrap();
        assert!(written.curated && written.standing.unwrap().is_old);
        if let Some(item) = written.decisions.first() {
            for hidden in [true, false] {
                case.core
                    .hide_folder_item(
                        "work".into(),
                        FolderItemKind::Decision,
                        item.key.clone(),
                        hidden,
                    )
                    .unwrap();
                assert_eq!(
                    electron(
                        &case.copy,
                        &[json!(["hide", "work", "decision", item.key, hidden])]
                    ),
                    [json!(true)]
                );
                case.compare("a curated item").await;
            }
        }
    }
    assert!(marked > 60, "{marked} marks");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_not_there() {
    let case = Case::new(3);
    let core = &case.core;
    assert!(core.folder_overview("gone".into()).await.is_err());
    assert!(
        core.finish_folder_task("work".into(), "0123456789abcdef".into(), true)
            .is_err()
    );
    for kind in [FolderItemKind::Decision, FolderItemKind::Question] {
        assert!(
            core.hide_folder_item("work".into(), kind, "0123456789abcdef".into(), true)
                .is_err()
        );
    }
    let empty = core.folder_overview("empty".into()).await.unwrap();
    assert!(!empty.can_write && empty.tasks.is_empty() && empty.standing.is_none());
}

fn rows(file: &Path, sql: &str) -> Vec<Value> {
    let mut command = Command::new("/usr/bin/sqlite3");
    command.args(["-json", "-cmd", ".timeout 5000"]).arg(file);
    let all: Vec<Value> = serde_json::from_str(&pipe(command, sql)).unwrap_or_default();
    let clean = |mut row: Value| {
        for (name, value) in row.as_object_mut().unwrap() {
            let json = value.as_str().filter(|_| name.ends_with("_json"));
            if let Some(json) = json.and_then(|t| serde_json::from_str::<Value>(t).ok()) {
                *value = json;
            }
        }
        row
    };
    all.into_iter().map(clean).collect()
}

/// A core with the false model, and folders with many meetings.
struct Model {
    _dir: tempfile::TempDir,
    core: Arc<OpenstyleCore>,
    _fake: Fake,
    file: PathBuf,
    server: String,
}

impl Model {
    fn new(seed: u64) -> Self {
        let (dir, fake) = (tempfile::tempdir().unwrap(), Fake::start());
        // With a false cloud, nothing waits as long as for a person.
        let programs = Programs {
            false_cloud: Some(format!("{}/v1", fake.url)),
            ..Programs::default()
        };
        let core = open(&dir.path().join("data"), programs);
        let server = core.add_server(fake.url.clone(), None).unwrap();
        let file = dir.path().join("data/openstyle-native.sqlite");
        sql(&file, &fill(&mut Random(seed)));
        let all = Self {
            _dir: dir,
            core,
            _fake: fake,
            file,
            server,
        };
        all.model("notes");
        all
    }
    fn model(&self, name: &str) {
        let model = ModelChoice {
            provider: "server".into(),
            id: format!("server/{}/{name}", self.server),
            name: name.into(),
        };
        self.core.set_default_model(ModelKind::Llm, model).unwrap();
    }
    fn runs(&self) -> Vec<Value> {
        rows(
            &self.file,
            "SELECT scope_id, kind, started_by, status FROM llm_runs ORDER BY rowid",
        )
    }
}

/// More than one question can hold.
fn long(seed: u64) -> String {
    const WORDS: [&str; 12] = [
        "river", "piano", "ladder", "window", "basket", "candle", "harbour", "engine", "meadow",
        "pencil", "bridge", "violin",
    ];
    let random = &mut Random(seed * 77);
    let mut item = |label: &str| {
        let words: Vec<String> = (0..28)
            .map(|_| format!("{}{}", WORDS[random.below(12)], random.below(90)))
            .collect();
        format!("{label} {}", words.join(" "))
    };
    let mut all = String::new();
    for m in 0..30 {
        let summary = json!({"overview": item("About"), "keyPoints": [item("Point")], "decisions": [item("Decision")], "openQuestions": [item("Question")], "actionItems": [{"task": item("Task"), "owner": null, "due": null}]});
        all += &format!(
            "INSERT INTO meetings (id, title, status, started_at, created_at, folder_id) VALUES ('long{m:02}', 'Long {m}', 'summarized', {m}, {m}, 'work'); INSERT INTO meeting_summaries (meeting_id, summary_json, markdown, created_at) VALUES ('long{m:02}', '{summary}', 'x', 1);\n"
        );
    }
    all
}

/// The same questions in the same order, and the same rows from the same answers.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_texts_as_the_electron_app() {
    const TABLES: [&str; 4] = [
        "SELECT folder_id, input_hash, bullets_json, decisions_json, questions_json FROM folder_standing ORDER BY folder_id",
        "SELECT scope, scope_id, meeting_id, kind, started_by, status, graph_version, result_json, lost_records, error_kind FROM llm_runs ORDER BY rowid",
        "SELECT r.scope_id, r.kind, s.step_key, s.node, s.status, s.attempts, s.error_kind FROM llm_run_steps s JOIN llm_runs r ON r.id = s.run_id ORDER BY r.rowid, s.step_key",
        "SELECT r.scope_id, r.kind, c.step_key, c.attempt, c.node, c.retry_reason, c.requested_model, c.messages_json, c.schema_name, c.schema_version, c.schema_json, c.params_json, c.raw_text, c.parsed_json, c.finish_unified, c.input_tokens, c.output_tokens, c.error_kind FROM llm_calls c JOIN llm_runs r ON r.id = c.run_id ORDER BY r.rowid, c.step_key, c.attempt",
    ];
    let (mut calls, mut parts, mut good, mut failed, mut marks) = (0, 0, 0, 0, 0);
    for seed in 1..=10 {
        let case = Model::new(seed);
        if seed % 2 == 0 {
            sql(&case.file, &long(seed));
        }
        let copy = case.file.with_file_name("copy.db");
        sql(&case.file, &format!("VACUUM INTO '{}';", copy.display()));
        let (mut own, mut steps) = (vec![], vec![]);
        for folder in FOLDERS {
            let text = case.core.write_folder_standing(folder.into()).await;
            let text = text.ok().map(|s| json!(s.points));
            own.push(text);
            steps.push(json!(["write", folder]));
            own.push(
                case.core
                    .suggest_folder_description(folder.into())
                    .await
                    .ok()
                    .map(|t| json!(t)),
            );
            steps.push(json!(["suggest", folder]));
        }
        let theirs = electron(&copy, &steps);
        for ((own, theirs), step) in own.iter().zip(&theirs).zip(&steps) {
            // The Electron app also shows the names that only the model knows.
            let text = match &theirs["text"] {
                Value::Array(all) => all.iter().map(|t| shown(t.as_str().unwrap())).collect(),
                text => text.clone(),
            };
            marks += usize::from(text != theirs["text"]);
            assert_eq!(
                own.clone().unwrap_or_default(),
                text,
                "{seed} {step} {theirs}"
            );
            good += usize::from(own.is_some());
            failed += usize::from(theirs["status"] == "failed");
        }
        for table in TABLES {
            let (own, theirs) = (rows(&case.file, table), rows(&copy, table));
            for (own, theirs) in own.iter().zip(&theirs) {
                for (name, own) in own.as_object().unwrap() {
                    assert_eq!(own, &theirs[name], "{seed} {name}: {}", theirs["scope_id"]);
                }
            }
            assert_eq!(own.len(), theirs.len(), "{table}");
        }
        let all = rows(&case.file, TABLES[3]);
        calls += all.len();
        parts += all.iter().filter(|c| c["step_key"] != "reduce").count();
    }
    println!("{calls} questions, {parts} about a part; {good} texts, {failed} failed");
    assert!(
        parts > 10 && good > 30 && failed > 0 && marks > 0,
        "{marks}"
    );
}

/// After a move of a meeting with a summary, both folders get their text, and only once.
#[tokio::test(flavor = "multi_thread")]
async fn a_text_that_comes_by_itself() {
    let case = Model::new(2);
    let has = "SELECT m.id FROM meetings m JOIN meeting_summaries s ON s.meeting_id = m.id WHERE s.summary_json IS NOT NULL AND m.folder_id IS NOT 'inner' LIMIT 3";
    let ids: Vec<String> = rows(&case.file, has)
        .iter()
        .map(|r| r["id"].as_str().unwrap().into())
        .collect();
    let until = async |count: usize| {
        let began = std::time::Instant::now();
        while case
            .runs()
            .iter()
            .filter(|r| r["status"] != "running")
            .count()
            < count
        {
            assert!(began.elapsed().as_secs() < 20, "{:?}", case.runs());
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        case.runs()
    };
    for id in &ids {
        case.core
            .move_meetings(vec![id.clone()], Some("inner".into()))
            .unwrap();
        // Shorter than the wait of a text: only the last move counts.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let runs = until(2).await;
    assert_eq!(
        runs.len(),
        2,
        "three moves, one text for each folder: {runs:?}"
    );
    for folder in ["work", "inner"] {
        assert!(
            runs.iter()
                .any(|r| r["scope_id"] == folder && r["started_by"] == "auto")
        );
    }
    // What is written stays, and a folder without a change does not ask again.
    let standing = case.core.folder_overview("inner".into()).await.unwrap();
    assert!(standing.curated && !standing.is_writing && !standing.standing.unwrap().is_old);
    case.core
        .move_meetings(vec![ids[0].clone()], Some("inner".into()))
        .unwrap();
    assert_eq!(until(2).await.len(), 2);

    // Nobody waits any more.
    case.model("notes-5000");
    let wait = std::time::Duration::from_millis(400);
    let text = case.core.write_folder_standing("home".into());
    assert!(tokio::time::timeout(wait, text).await.is_err());
    assert_eq!(until(3).await[2]["status"], "cancelled");
    assert!(
        case.core
            .folder_overview("home".into())
            .await
            .unwrap()
            .standing
            .is_none()
    );
    // The person cancels.
    let (text, ()) = tokio::join!(case.core.write_folder_standing("home".into()), async {
        tokio::time::sleep(wait).await;
        assert!(
            case.core
                .folder_overview("home".into())
                .await
                .unwrap()
                .is_writing
        );
        case.core.cancel_folder_text("home".into());
    });
    assert!(matches!(text, Err(CoreError::Cancelled)), "{text:?}");
    assert_eq!(until(4).await[3]["status"], "cancelled");
    sql(&case.file, "DELETE FROM model_configs;");
    let text = case.core.write_folder_standing("home".into()).await;
    assert!(matches!(text, Err(CoreError::Setup { .. })));
}

/// The person deletes the folder while a model writes about it.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_goes_away() {
    let case = Model::new(2);
    case.model("notes-700");
    let core = case.core.clone();
    let text = tokio::spawn(async move { core.write_folder_standing("home".into()).await });
    while !case
        .core
        .folder_overview("home".into())
        .await
        .unwrap()
        .is_writing
    {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    sql(
        &case.file,
        "UPDATE meetings SET folder_id = NULL WHERE folder_id = 'home';",
    );
    case.core.delete_meeting_folder("home".into()).unwrap();
    let text = text.await.unwrap().unwrap_err().to_string();
    assert!(
        text.contains("This folder is not there any more."),
        "{text}"
    );
    let run = &rows(&case.file, "SELECT status, error_kind FROM llm_runs")[0];
    assert_eq!(
        (&run["status"], &run["error_kind"]),
        (&json!("failed"), &json!("folder_standing_failed"))
    );
    assert!(rows(&case.file, "SELECT * FROM folder_standing").is_empty());
}

/// Each text that comes can be cancelled, also when another one of the same folder came after it or ended before it.
#[tokio::test(flavor = "multi_thread")]
async fn two_descriptions_at_the_same_time() {
    let case = Model::new(2);
    let wait = async |ms| tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
    let writes = async || {
        case.core
            .folder_overview("home".into())
            .await
            .unwrap()
            .is_writing
    };
    let suggest = || {
        let core = case.core.clone();
        tokio::spawn(async move { core.suggest_folder_description("home".into()).await })
    };
    let ended = async |n: usize| {
        for _ in 0..1_000 {
            if case
                .runs()
                .iter()
                .filter(|r| r["status"] != "running")
                .count()
                >= n
            {
                return;
            }
            wait(10).await;
        }
        panic!("{:?}", case.runs());
    };
    case.model("notes-1500");
    let first = suggest();
    wait(300).await;
    let second = suggest();
    // The second one takes the place of the first one, and its end does not hide the second one.
    assert!(matches!(first.await.unwrap(), Err(CoreError::Cancelled)));
    ended(1).await;
    assert!(writes().await, "the second one still comes");
    assert!(second.await.unwrap().is_ok());
    ended(2).await;
    assert!(!writes().await);

    // The form closes: only its text ends, and the text about the folder goes on.
    let core = case.core.clone();
    let standing = tokio::spawn(async move { core.write_folder_standing("home".into()).await });
    wait(300).await;
    let third = suggest();
    wait(300).await;
    case.core.cancel_folder_description("home".into());
    assert!(matches!(third.await.unwrap(), Err(CoreError::Cancelled)));
    assert!(writes().await, "the text about the folder");
    assert!(standing.await.unwrap().is_ok());

    // All of them.
    case.model("notes-5000");
    let core = case.core.clone();
    let standing = tokio::spawn(async move { core.write_folder_standing("home".into()).await });
    wait(300).await;
    let fourth = suggest();
    wait(300).await;
    case.core.cancel_folder_text("home".into());
    assert!(matches!(standing.await.unwrap(), Err(CoreError::Cancelled)));
    assert!(matches!(fourth.await.unwrap(), Err(CoreError::Cancelled)));
    ended(6).await;
    assert!(!writes().await);

    // The app ends.
    let fifth = suggest();
    wait(300).await;
    let core = case.core.clone();
    tokio::task::spawn_blocking(move || core.stop())
        .await
        .unwrap();
    assert!(fifth.await.unwrap().is_err());
    let all = case.runs();
    assert!(all.iter().all(|r| r["status"] != "running"), "{all:?}");
}

/// The same with a real model on the fictional meetings of the old chat eval, in both engines. By hand, with the GPU
/// lock, as `real_searches` in `search.rs`. It prints the texts, for a person to read.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the real worker, a real model and the GPU"]
async fn real_texts() {
    use openstyle_providers::{local, models};
    const ID: &str = "gemma-4-e2b-qat-4bit";
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let (worker, home) = (var("OPENSTYLE_REAL_WORKER"), var("OPENSTYLE_REAL_HF_HOME"));
    let downloads = Arc::new(models::Models::new(local::Programs {
        models: Some(home.clone().into()),
        ..Default::default()
    }));
    downloads.download("local-mlx-llm", ID).unwrap();
    let end = loop {
        match downloads.state("local-mlx-llm", ID).unwrap() {
            models::State::Downloading { .. } => {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await
            }
            end => break end,
        }
    };
    assert_eq!(end, models::State::Ready);
    let dir = tempfile::tempdir().unwrap();
    let programs = Programs {
        mlx_worker: Some(worker),
        hf_home: Some(home),
        ..Programs::default()
    };
    let vec0 = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
    );
    let data = dir.path().join("data").to_string_lossy().into_owned();
    let core = OpenstyleCore::new(data, vec0.into(), programs, Arc::new(NoSecrets)).unwrap();
    let file = dir.path().join("data/openstyle-native.sqlite");
    let mut corpus = Command::new("node");
    corpus
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/electron-db/chat-corpus.mjs"
        ))
        .arg(&file)
        .env("TMPDIR", std::env::temp_dir());
    pipe(corpus, "");
    let model = ModelChoice {
        provider: "local-mlx-llm".into(),
        id: format!("local-mlx-llm/{ID}"),
        name: ID.into(),
    };
    core.set_default_model(ModelKind::Llm, model).unwrap();
    let copy = dir.path().join("copy.db");
    sql(&file, &format!("VACUUM INTO '{}';", copy.display()));
    let folders = core.meeting_folders().unwrap();
    let mut steps = vec![];
    for f in &folders {
        let began = std::time::Instant::now();
        let text = core.write_folder_standing(f.id.clone()).await;
        println!(
            "== {} ({} meetings), {:.1?}",
            f.name,
            f.meetings,
            began.elapsed()
        );
        match text {
            Ok(s) => s.points.iter().for_each(|p| println!("  - {p}")),
            Err(e) => println!("  {e}"),
        }
        let all = core.folder_overview(f.id.clone()).await.unwrap();
        println!(
            "  {} decisions, {} questions",
            all.decisions.len(),
            all.questions.len()
        );
        all.decisions.iter().take(4).for_each(|d| {
            println!(
                "  D {} {:?}",
                d.text,
                d.meetings.iter().map(|m| &m.id).collect::<Vec<_>>()
            )
        });
        all.questions
            .iter()
            .take(3)
            .for_each(|d| println!("  Q {}", d.text));
        println!(
            "  about: {:?}",
            core.suggest_folder_description(f.id.clone())
                .await
                .map_err(|e| e.to_string())
        );
        steps.extend([json!(["write", f.id]), json!(["suggest", f.id])]);
    }
    let end = core.clone();
    tokio::task::spawn_blocking(move || end.stop())
        .await
        .unwrap();
    for (step, theirs) in steps.iter().zip(electron(&copy, &steps)) {
        println!("ELECTRON {step} {theirs}");
    }
    const ASKED: &str = "SELECT r.scope_id, r.kind, c.step_key, c.attempt, c.messages_json, c.params_json, c.schema_json, c.raw_text, c.finish_unified FROM llm_calls c JOIN llm_runs r ON r.id = c.run_id WHERE c.step_key = 'reduce' OR c.step_key LIKE 'map/1/%' ORDER BY r.rowid, c.step_key, c.attempt";
    let (own, theirs) = (rows(&file, ASKED), rows(&copy, ASKED));
    assert_eq!(own.len(), theirs.len());
    let (mut asked, mut answered) = (0, 0);
    for (own, theirs) in own.iter().zip(&theirs) {
        asked += usize::from(
            ["messages_json", "params_json", "schema_json"]
                .iter()
                .all(|k| own[k] == theirs[k]),
        );
        answered += usize::from(own["raw_text"] == theirs["raw_text"]);
    }
    println!(
        "{} questions: {asked} the same, {answered} with the same answer; params {}",
        own.len(),
        own[0]["params_json"]
    );
}

#[test]
fn no_marks_of_the_model() {
    for (written, plain) in [
        (
            "The cutover is on Sunday [M5, M7].",
            "The cutover is on Sunday.",
        ),
        (
            "Only payments (M1); not all [M2] systems",
            "Only payments; not all systems",
        ),
        (
            "The M1 chip and [Model 3] stay",
            "The M1 chip and [Model 3] stay",
        ),
        ("[M1]", "[M1]"),
    ] {
        assert_eq!(shown(written), plain);
    }
}
