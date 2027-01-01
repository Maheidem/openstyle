//! Enhance and Summarize through the API that Swift uses. The first test compares all rows with those of the
//! real workflow of the Electron app. All names and words are made.

mod common;

use common::Fake;
use openstyle_core::*;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: String) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
        Ok(())
    }
}

struct Case {
    dir: tempfile::TempDir,
    fake: Fake,
    core: Arc<OpenstyleCore>,
    server: String,
}

fn open(data: &Path, fake: &Fake) -> Arc<OpenstyleCore> {
    let programs = Programs {
        false_cloud: Some(format!("{}/v1", fake.url)),
        ..Programs::default()
    };
    let vec0 = format!("{ROOT}/../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
    let data = data.to_string_lossy().into_owned();
    OpenstyleCore::new(data, vec0, programs, Arc::new(NoSecrets)).unwrap()
}

impl Case {
    fn new() -> Self {
        let (dir, fake) = (tempfile::tempdir().unwrap(), Fake::start());
        let core = open(&dir.path().join("data"), &fake);
        let server = core.add_server(fake.url.clone(), None).unwrap();
        let case = Self {
            dir,
            fake,
            core,
            server,
        };
        case.model("notes");
        case
    }
    fn model(&self, name: &str) {
        let model = ModelChoice {
            provider: "server".into(),
            id: format!("server/{}/{name}", self.server),
            name: name.into(),
        };
        self.core.set_default_model(ModelKind::Llm, model).unwrap();
    }
    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }
    fn sql(&self, text: &str) -> Vec<Value> {
        sql(&self.data(), text)
    }
    /// A meeting with these texts: the voice and the words. An empty voice is the person at this Mac.
    fn meeting(&self, id: &str, texts: &[(&str, &str)]) {
        let folder = self.data().join("meetings").join(id);
        fs::create_dir_all(&folder).unwrap();
        let mut all = format!(
            "INSERT INTO meetings (id, status, audio_dir, title, title_source, created_at) VALUES ('{id}', 'transcribed', '{}', 'Meeting {id}', 'default', 5);",
            folder.display()
        );
        for (i, (voice, text)) in texts.iter().enumerate() {
            let (source, label) = match *voice {
                "" => ("mic", "NULL".into()),
                "?" => ("system", "NULL".into()),
                v => ("system", format!("'{v}'")),
            };
            let text = text.replace('\'', "''");
            all += &format!(
                "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label) VALUES ('{id}-{i}', '{id}', '{source}', {i}, {}, {}, '{text}', 'ok', {label});",
                i * 5_000,
                i * 5_000 + 4_000
            );
        }
        self.sql(&all);
    }
    async fn wait(&self, id: &str) -> Vec<MeetingJob> {
        let (began, mut seen) = (Instant::now(), vec![]);
        while let Some(job) = self.core.meeting_job(id.into()) {
            assert!(began.elapsed() < Duration::from_secs(60), "{job:?}");
            if seen.last() != Some(&job) {
                seen.push(job);
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        seen
    }
    fn run(&self, id: &str) -> MeetingRun {
        self.core.meeting_notes(id.into()).unwrap().run.unwrap()
    }
}

fn sql(data: &Path, text: &str) -> Vec<Value> {
    let mut child = Command::new("/usr/bin/sqlite3")
        .args(["-json", "-cmd", ".timeout 5000"])
        .arg(data.join("openstyle-native.sqlite"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let text = format!("PRAGMA trusted_schema = ON; PRAGMA foreign_keys = ON; {text}");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && error.is_empty(), "{error}");
    let text = String::from_utf8(out.stdout).unwrap();
    serde_json::from_str(&text).unwrap_or_default()
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        match entry.file_type().unwrap().is_dir() {
            true => copy(&entry.path(), &to),
            false => _ = fs::copy(entry.path(), to).unwrap(),
        }
    }
}

/// The routes of the Electron app start each run and wait for its end.
fn theirs(data: &Path, runs: &[(String, &str)]) {
    let mut child = Command::new("node")
        .arg(format!("{ROOT}/tools/electron-db/meeting-rows.mjs"))
        .arg(data.join("openstyle-native.sqlite"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("node");
    let mut stdin = child.stdin.take().unwrap();
    for (id, kind) in runs {
        writeln!(stdin, "{}", json!(["POST", format!("/{id}/{kind}"), {}])).unwrap();
        writeln!(stdin, "{}", json!(["GET", format!("wait/{id}"), null])).unwrap();
    }
    drop(stdin);
    let out = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    let answers = out.lines().filter(|l| l.starts_with('['));
    let answers: Vec<Value> = answers
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert_eq!(answers.len(), runs.len() * 2, "{out}");
    for (answer, (id, kind)) in answers.iter().step_by(2).zip(runs) {
        assert_eq!(answer[0], 202, "{id} {kind} {answer}");
    }
}

/// All that a run writes, without times and numbers of rows.
fn state(data: &Path) -> Vec<(&'static str, Vec<Value>)> {
    const CALL: &str = "SELECT r.scope_id, r.kind, c.step_key, c.attempt";
    let tables = [
        ("texts", "SELECT id, enhanced_text FROM meeting_segments ORDER BY id".to_owned()),
        ("voices", "SELECT meeting_id, speaker_label, display_name, suggested_name, suggested_evidence, suggested_kind, confirmed_at FROM meeting_speakers ORDER BY 1, 2".into()),
        ("summaries", "SELECT meeting_id, markdown, summary_json, llm_provider, llm_model, input_tokens, output_tokens, cost_usd, partial FROM meeting_summaries ORDER BY 1".into()),
        ("versions", "SELECT meeting_id, markdown, summary_json FROM meeting_summary_versions ORDER BY id".into()),
        ("meetings", "SELECT id, status, title, title_source, enhanced_at IS NULL AS open FROM meetings ORDER BY id".into()),
        ("tags", "SELECT m.meeting_id, t.name, m.source FROM meeting_tags m JOIN tags t ON t.id = m.tag_id ORDER BY 1, 2".into()),
        ("runs", "SELECT scope_id, kind, started_by, status, input_hash, resume_count, result_json, lost_records, error_kind, error_detail FROM llm_runs WHERE scope = 'meeting' ORDER BY scope_id, started_at, rowid".into()),
        ("steps", "SELECT r.scope_id, r.kind, s.step_key, s.node, s.status, s.attempts, s.error_kind, s.error_detail FROM llm_run_steps s JOIN llm_runs r ON r.id = s.run_id WHERE r.scope = 'meeting' ORDER BY r.scope_id, r.started_at, s.step_key".into()),
        ("calls", format!("{CALL}, c.node, c.retry_reason, c.provider, c.requested_model, c.served_model, c.messages_json, c.schema_name, c.schema_version, c.schema_json, c.params_json, c.raw_text, c.parsed_json, c.finish_unified, c.finish_raw, c.input_tokens, c.output_tokens, c.reasoning_tokens, c.cached_tokens, c.reasoning_chars, c.error_kind, c.error_detail FROM llm_calls c JOIN llm_runs r ON r.id = c.run_id WHERE r.scope = 'meeting' ORDER BY r.scope_id, r.started_at, c.step_key, c.attempt")),
        ("links", format!("{CALL}, l.target_type, l.target_id, l.seq, l.outcome, l.reason, l.applied_text, l.verdict_json FROM llm_call_links l JOIN llm_calls c ON c.id = l.call_id JOIN llm_runs r ON r.id = c.run_id WHERE r.scope = 'meeting' ORDER BY r.scope_id, r.started_at, c.step_key, c.attempt, l.target_type, l.target_id, l.seq")),
        ("save points", "SELECT thread_id FROM llm_checkpoints".into()),
    ];
    let clean = |mut row: Value| {
        let all = row.as_object_mut().unwrap();
        for (name, value) in all.iter_mut() {
            let json = value.as_str().filter(|_| name.ends_with("_json"));
            if let Some(json) = json.and_then(|t| serde_json::from_str::<Value>(t).ok()) {
                *value = json;
            }
        }
        if all.get("target_type").is_some_and(|t| t == "summary") {
            all["applied_text"] = json!("a time");
        }
        for name in ["llmCallId", "winnerCallId"] {
            if let Some(verdict) = all.get_mut("verdict_json").and_then(Value::as_object_mut) {
                let value = verdict.entry(name).or_insert(Value::Null);
                *value = json!(!value.is_null());
            }
        }
        row
    };
    tables
        .into_iter()
        .map(|(name, query)| (name, sql(data, &query).into_iter().map(clean).collect()))
        .collect()
}

/// Sentences with names, tasks, decisions, questions and wrong words.
fn talk(seed: usize, count: usize) -> Vec<(&'static str, String)> {
    const WHO: [&str; 5] = ["", "1", "2", "3", "?"];
    const SAID: [&str; 16] = [
        "we moved the web cluster to cooper netties last week.",
        "I am Ana and I look after the garden.",
        "Thanks, Bea. That was good.",
        "then we decided to start the new plan on Friday.",
        "I will send the list of trees to Tom tomorrow.",
        "can we ship teh beta this week?",
        "yes yes yes, that is fine for me.",
        "the garden needs water and the plan needs time.",
        "I will call the bakery now.",
        "who tells the others about it?",
        "we decided that nobody works on Monday.",
        "hmm.",
        "I am Carl, hello.",
        "Opnstyle is the name of the app.",
        "I will write the notes for the plan.",
        "the water is cold and the garden is large, so we need more people for it.",
    ];
    (0..count)
        .map(|i| {
            let n = (i * 7 + seed * 13 + i * i * (seed + 1)) % 997;
            (WHO[(n / 16 + i / 3) % 5], format!("{} ({i})", SAID[n % 16]))
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_runs_as_the_electron_app() {
    let case = Case::new();
    let set = |key: &str, value: &str| {
        case.core
            .set_setting(key.into(), Some(value.into()))
            .unwrap()
    };
    case.core.add_vocabulary("Openstyle".into(), None).unwrap();
    case.core.add_vocabulary("Kubernetes".into(), None).unwrap();
    set("owner_name", "Dora Lind");
    set("meeting_summary_context_budget", "1100");
    set("meeting_summary_instructions", "Write short sentences.");
    case.sql(
        "INSERT INTO meeting_folders (id, name, description, parent_id, created_at, updated_at) VALUES ('p', 'Work', 'All of it', NULL, 1, 1), ('f', 'Garden', 'Trees', 'p', 1, 1);
         INSERT INTO tags (id, name, created_at) VALUES ('t1', 'web', 1), ('t2', 'budget', 1);",
    );
    let count: usize = std::env::var("RUNS").map_or(24, |n| n.parse().unwrap());
    let ids: Vec<String> = (0..count).map(|n| format!("m{n:02}")).collect();
    for (n, id) in ids.iter().enumerate() {
        let size = [2, 9, 25, 60, 130, 14][n % 6];
        let texts = talk(n, size);
        let texts: Vec<(&str, &str)> = texts.iter().map(|(who, text)| (*who, &**text)).collect();
        case.meeting(id, &texts);
        if n % 3 == 0 {
            case.sql(&format!("UPDATE meetings SET folder_id = 'f', context = 'About the garden', language = 'en', calendar_attendees = '[{{\"name\":\"Ana Souza\",\"email\":\"a@example.com\"}},{{\"name\":\" \"}}]' WHERE id = '{id}'"));
        }
        if n % 4 == 1 {
            case.sql(&format!("INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, merged_into, updated_at, confirmed_at) VALUES ('{id}', '1', 'Eve', NULL, 1, 1), ('{id}', '3', NULL, '2', 1, 1)"));
        }
        if n % 5 == 2 {
            case.sql(&format!("UPDATE meeting_segments SET enhanced_text = 'an older text' WHERE meeting_id = '{id}' AND idx % 4 = 0; UPDATE meetings SET title_source = 'user' WHERE id = '{id}'"));
        }
    }
    let data = case.dir.path().join("theirs");
    copy(&case.data(), &data);
    sql(
        &data,
        &format!(
            "UPDATE meetings SET audio_dir = replace(audio_dir, '{}', '{}')",
            case.data().display(),
            data.display()
        ),
    );

    // Each second meeting gets a summary again.
    let mut runs = vec![];
    for (n, id) in ids.iter().enumerate() {
        runs.push((id.clone(), if n % 4 == 3 { "summarize" } else { "enhance" }));
        if n % 2 == 0 {
            runs.push((id.clone(), "summarize"));
        }
    }
    for (id, kind) in &runs {
        match *kind {
            "enhance" => case.core.enhance_meeting(id.clone()).unwrap(),
            _ => case.core.summarize_meeting(id.clone()).unwrap(),
        }
        case.wait(id).await;
    }
    theirs(&data, &runs);
    let (own, other) = (state(&case.data()), state(&data));
    let mut differ = 0;
    for ((name, a), (_, b)) in own.iter().zip(&other) {
        println!("{name}: {} rows, {} theirs", a.len(), b.len());
        let wrong = a.iter().zip(b).filter(|(a, b)| a != b);
        let wrong: Vec<_> = wrong.collect();
        differ += wrong.len() + a.len().abs_diff(b.len());
        for (a, b) in wrong.iter().take(2) {
            let (a, b) = (a.as_object().unwrap(), b.as_object().unwrap());
            println!(
                "DIFFER {name} {} of {}: {:?} {:?}",
                wrong.len(),
                own.len(),
                a.values().next(),
                a.get("step_key")
            );
            for (key, value) in a.iter().filter(|(key, value)| b[*key] != **value) {
                println!(
                    "    {key}\n      server: {:.700}\n      rust:   {:.700}",
                    b[key].to_string(),
                    value.to_string()
                );
            }
        }
    }
    for id in &ids {
        for file in ["transcript.md", "transcript-enhanced.md"] {
            let read =
                |data: &Path| fs::read_to_string(data.join("meetings").join(id).join(file)).ok();
            assert_eq!(read(&case.data()), read(&data), "{id} {file}");
        }
    }
    let runs = &own.iter().find(|(n, _)| *n == "runs").unwrap().1;
    let states: std::collections::BTreeSet<_> =
        runs.iter().map(|r| r["status"].to_string()).collect();
    println!("runs: {states:?}");
    assert_eq!(differ, 0);
    assert!(states.len() > 1);
}

fn short(texts: &[(&'static str, String)]) -> Vec<(&'static str, &'static str)> {
    texts
        .iter()
        .map(|(who, text)| (*who, &*text.clone().leak()))
        .collect()
}

impl Case {
    /// The questions that the model got.
    fn asked(&self) -> usize {
        self.fake
            .seen()
            .iter()
            .filter(|r| r["path"] == "chat")
            .count()
    }
    fn points(&self) -> Vec<Value> {
        self.sql("SELECT checkpoint_ns AS ns, type FROM llm_checkpoints")
    }
    async fn until(&self, what: &str, done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(20), "{what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    /// The app ends, and starts again with the same data.
    async fn restart(&mut self, between: impl FnOnce(&Self)) {
        let core = self.core.clone();
        tokio::task::spawn_blocking(move || core.stop())
            .await
            .unwrap();
        between(self);
        self.core = open(&self.data(), &self.fake);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_as_the_person_sees_it() {
    let case = Case::new();
    case.meeting("a", &short(&talk(5, 30)));
    case.core.enhance_meeting("a".into()).unwrap();
    let twice = case.core.summarize_meeting("a".into()).unwrap_err();
    assert_eq!(twice.to_string(), "Openstyle enhances this meeting now.");
    let seen = case.wait("a").await;
    let mut steps: Vec<MeetingStep> = seen.iter().filter_map(|j| j.step).collect();
    steps.dedup();
    assert!(
        steps.contains(&MeetingStep::Correcting) && steps.contains(&MeetingStep::Summarizing),
        "{steps:?}"
    );
    assert!(
        seen.iter()
            .all(|j| j.done <= j.total && j.kind == MeetingJobKind::Enhance)
    );
    let notes = case.core.meeting_notes("a".into()).unwrap();
    let summary = notes.summary.unwrap();
    assert!(
        summary.overview.starts_with("The team talked")
            && summary.markdown.contains(&summary.overview)
    );
    assert!(!summary.decisions.is_empty() && !summary.tasks.is_empty());
    assert!(notes.tags.contains(&"machine learning".into()));
    let meeting = case.core.meeting("a".into()).unwrap();
    assert_eq!(meeting.state, MeetingState::Summarized);
    assert!(meeting.title.unwrap().starts_with("The plan"));

    // What the person must do first.
    case.sql(
        "INSERT INTO meetings (id, status) VALUES ('new', 'recorded'), ('none', 'transcribed')",
    );
    for (id, text) in [
        ("new", "This meeting has no transcript yet."),
        ("none", "The transcript is empty."),
        ("gone", "This meeting is not there any more."),
    ] {
        assert_eq!(
            case.core
                .enhance_meeting(id.into())
                .unwrap_err()
                .to_string(),
            text
        );
    }
    case.sql("DELETE FROM model_configs");
    assert!(matches!(
        case.core.enhance_meeting("a".into()),
        Err(CoreError::Setup { .. })
    ));
    assert!(case.core.meeting_job("a".into()).is_none());
}

/// A wrong key: one question, and then the person knows why.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_cannot_answer() {
    let case = Case::new();
    case.meeting("a", &short(&talk(5, 130)));
    case.model("refused");
    case.core.enhance_meeting("a".into()).unwrap();
    case.wait("a").await;
    let run = case.run("a");
    assert_eq!(
        (run.state, run.error_kind.as_deref()),
        (MeetingRunState::Failed, Some("provider_auth"))
    );
    assert_eq!(
        run.error.as_deref(),
        Some("Provider error: auth (HTTP 401)")
    );
    assert_eq!(case.asked(), 1);
    assert!(
        case.core
            .meeting_notes("a".into())
            .unwrap()
            .summary
            .is_none()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_keeps_what_is_there() {
    let case = Case::new();
    case.meeting("a", &short(&talk(5, 130)));
    case.model("notes-150");
    case.core.enhance_meeting("a".into()).unwrap();
    case.until("two pieces", || {
        case.core.meeting_job("a".into()).unwrap().done >= 2
    })
    .await;
    let began = Instant::now();
    assert!(case.core.cancel_meeting_job("a".into()));
    case.wait("a").await;
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(case.run("a").state, MeetingRunState::Cancelled);
    let fixed =
        case.sql("SELECT count(*) AS n FROM meeting_segments WHERE enhanced_text IS NOT NULL");
    assert!(
        fixed[0]["n"].as_u64() > Some(0),
        "the finished pieces are saved"
    );
    assert!(case.points().is_empty());
    // No open step, and the next run starts at once.
    assert!(
        case.sql("SELECT 1 FROM llm_run_steps WHERE status = 'running'")
            .is_empty()
    );
    case.model("notes");
    case.core.summarize_meeting("a".into()).unwrap();
    case.wait("a").await;
    assert_eq!(case.run("a").state, MeetingRunState::Succeeded);
}

/// The app ends in the middle. The next start goes on, and asks no question twice.
#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_the_app_in_the_middle() {
    let texts = short(&talk(5, 130));
    let (whole, mut case) = (Case::new(), Case::new());
    for case in [&whole, &case] {
        case.meeting("a", &texts);
    }
    whole.core.enhance_meeting("a".into()).unwrap();
    whole.wait("a").await;

    case.model("notes-60");
    case.core.enhance_meeting("a".into()).unwrap();
    case.until("two pieces", || {
        case.core.meeting_job("a".into()).unwrap().done >= 2
    })
    .await;
    case.restart(|case| {
        let run = case.sql("SELECT status FROM llm_runs");
        assert_eq!(run[0]["status"], "running", "nobody cancelled it");
        assert_eq!(
            case.points(),
            [json!({ "ns": "openstyle-native", "type": "openstyle-native/1001" })]
        );
    })
    .await;
    case.until("it goes on", || case.core.meeting_job("a".into()).is_some())
        .await;
    case.wait("a").await;
    // Only the question that was in the middle goes out again.
    let (asked, all) = (case.asked(), whole.asked());
    assert!(
        all > 10 && (all..=all + 1).contains(&asked),
        "{asked} {all}"
    );
    for sql in [
        "SELECT enhanced_text FROM meeting_segments ORDER BY idx",
        "SELECT suggested_name FROM meeting_speakers ORDER BY speaker_label",
        "SELECT markdown, input_tokens, output_tokens FROM meeting_summaries",
        "SELECT title FROM meetings",
        "SELECT status, result_json FROM llm_runs",
        "SELECT step_key, status FROM llm_run_steps ORDER BY step_key",
    ] {
        assert_eq!(case.sql(sql), whole.sql(sql), "{sql}");
    }
    assert_eq!(
        case.sql("SELECT resume_count FROM llm_runs")[0]["resume_count"],
        1
    );
    assert!(case.points().is_empty());
}

/// A run goes on by itself only once. Then the person decides.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_the_app_interrupted_twice() {
    let mut case = Case::new();
    case.meeting("a", &short(&talk(5, 130)));
    case.model("notes-60");
    case.core.enhance_meeting("a".into()).unwrap();
    for n in 1..=2 {
        case.until("a piece", || {
            case.core
                .meeting_job("a".into())
                .is_some_and(|j| j.done >= n)
        })
        .await;
        case.restart(|_| {}).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(case.core.meeting_job("a".into()).is_none());
    assert_eq!(case.run("a").state, MeetingRunState::Interrupted);
    case.core.resume_meeting("a".into()).unwrap();
    case.wait("a").await;
    assert_ne!(case.run("a").state, MeetingRunState::Interrupted);
    assert!(case.core.resume_meeting("a".into()).is_err(), "it is over");
}

/// An open run of the Electron app, with a save point of LangGraph. It is no crash and no damage: the run
/// ends, its results stay, and a new one works.
#[tokio::test(flavor = "multi_thread")]
async fn a_save_point_of_the_electron_app() {
    let mut case = Case::new();
    case.meeting("a", &short(&talk(5, 20)));
    case.meeting("b", &short(&talk(6, 20)));
    let insert = |id: &str, version: u32| {
        format!(
            "INSERT INTO llm_runs (id, scope, scope_id, meeting_id, kind, started_by, status, graph_version, resume_count, lost_records, started_at, updated_at) VALUES ('{id}', 'meeting', '{id}', '{id}', 'enhance', 'button', 'running', {version}, 0, 0, 1, 1);
             INSERT INTO llm_run_steps (run_id, step_key, node, seq, status, attempts, started_at) VALUES ('{id}', 'chunk:0', 'correctChunk', 1, 'running', 1, 1);
             INSERT INTO llm_checkpoints (thread_id, checkpoint_ns, checkpoint_id, type, checkpoint, metadata) VALUES ('{id}', '', '1f0', 'json', x'7b2276223a347d', x'7b7d');
             INSERT INTO llm_checkpoint_writes (thread_id, checkpoint_ns, checkpoint_id, task_id, idx, task_path, channel, type, value) VALUES ('{id}', '', '1f0', 't', 0, '', 'corrections', 'json', x'5b5d');"
        )
    };
    case.restart(|case| {
        // The second one even has our number.
        case.sql(&(insert("a", 11) + &insert("b", 1_001)));
        case.sql("UPDATE meeting_segments SET enhanced_text = 'stays' WHERE id = 'a-0'");
    })
    .await;
    for id in ["a", "b"] {
        case.until("it ends", || case.run(id).state == MeetingRunState::Failed)
            .await;
        let run = case.run(id);
        assert_eq!(run.error_kind.as_deref(), Some("graph_changed"));
        assert_eq!(
            run.error.as_deref(),
            Some("The app changed since this run started. Start again.")
        );
    }
    assert!(case.points().is_empty() && case.sql("SELECT 1 FROM llm_checkpoint_writes").is_empty());
    assert_eq!(case.asked(), 0);
    assert_eq!(
        case.sql("SELECT enhanced_text FROM meeting_segments WHERE id = 'a-0'")[0]["enhanced_text"],
        "stays"
    );
    case.core.enhance_meeting("a".into()).unwrap();
    case.wait("a").await;
    assert!(
        case.core
            .meeting_notes("a".into())
            .unwrap()
            .summary
            .is_some()
    );
}

/// The person changed a name while the app was closed.
#[tokio::test(flavor = "multi_thread")]
async fn a_transcript_that_changed() {
    let mut case = Case::new();
    case.meeting("a", &short(&talk(5, 130)));
    case.model("notes-60");
    case.core.enhance_meeting("a".into()).unwrap();
    case.until("a piece", || {
        case.core.meeting_job("a".into()).unwrap().done >= 1
    })
    .await;
    case.restart(|case| {
        case.sql("UPDATE meeting_segments SET text = 'something else' WHERE id = 'a-3'");
    })
    .await;
    case.until("it ends", || case.run("a").state == MeetingRunState::Failed)
        .await;
    assert_eq!(
        case.run("a").error_kind.as_deref(),
        Some("transcript_changed")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_that_is_deleted_in_the_middle() {
    let case = Case::new();
    case.meeting("a", &short(&talk(5, 60)));
    case.model("notes-60");
    case.core.enhance_meeting("a".into()).unwrap();
    case.until("a piece", || {
        case.core.meeting_job("a".into()).unwrap().done >= 1
    })
    .await;
    case.sql("DELETE FROM meetings WHERE id = 'a'");
    case.wait("a").await;
    for table in [
        "llm_runs",
        "llm_calls",
        "llm_checkpoints",
        "meeting_summaries",
        "meeting_segments",
    ] {
        assert!(
            case.sql(&format!("SELECT 1 FROM {table}")).is_empty(),
            "{table}"
        );
    }
}

impl Case {
    /// A run in the middle of its pieces, and then the app ends.
    async fn interrupted(&mut self, between: impl FnOnce(&Self)) {
        self.meeting("a", &short(&talk(5, 130)));
        self.model("notes-60");
        self.core.enhance_meeting("a".into()).unwrap();
        self.until("a piece", || {
            self.core
                .meeting_job("a".into())
                .is_some_and(|j| j.done >= 1)
        })
        .await;
        self.restart(between).await;
    }
    fn count(&self, table: &str) -> u64 {
        self.sql(&format!("SELECT count(*) AS n FROM {table}"))[0]["n"]
            .as_u64()
            .unwrap()
    }
}

/// An interrupted Enhance stays reachable behind a newer summary.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_run_goes_on() {
    let mut case = Case::new();
    case.interrupted(|case| {
        case.sql("UPDATE llm_runs SET resume_count = 1"); // it does not go on by itself
    })
    .await;
    let notes = || case.core.meeting_notes("a".into()).unwrap();
    assert!(notes().can_go_on);
    case.model("notes");
    case.core.summarize_meeting("a".into()).unwrap();
    case.wait("a").await;
    let run = notes().run.unwrap();
    assert!(!run.enhance && run.state == MeetingRunState::Succeeded && notes().can_go_on);
    case.core.resume_meeting("a".into()).unwrap();
    case.wait("a").await;
    let all = case.sql("SELECT kind, status, resume_count FROM llm_runs ORDER BY started_at");
    assert_eq!(
        (&all[0]["kind"], &all[0]["resume_count"]),
        (&json!("enhance"), &json!(2))
    );
    assert!(
        ["succeeded", "partial"].contains(&all[0]["status"].as_str().unwrap()),
        "{all:?}"
    );
    assert!(!notes().can_go_on && case.points().is_empty());
}

/// The app ends after the summary is written and before the next save point. The same run writes it again.
#[tokio::test(flavor = "multi_thread")]
async fn a_summary_is_written_once() {
    let mut case = Case::new();
    case.meeting("a", &short(&talk(5, 30)));
    case.core.enhance_meeting("a".into()).unwrap();
    case.wait("a").await;
    assert_eq!(case.count("meeting_summaries"), 1);
    case.sql(
        "CREATE TRIGGER lost BEFORE INSERT ON llm_checkpoints
           WHEN (SELECT count(*) FROM meeting_summary_versions) > 0 BEGIN SELECT RAISE(ABORT, 'lost'); END",
    );
    case.model("notes-100");
    case.core.enhance_meeting("a".into()).unwrap();
    case.until("the new summary", || {
        case.count("meeting_summary_versions") == 1
    })
    .await;
    case.restart(|case| {
        case.sql("DROP TRIGGER lost");
    })
    .await;
    case.until("it goes on", || case.core.meeting_job("a".into()).is_some())
        .await;
    case.wait("a").await;
    assert_ne!(case.run("a").state, MeetingRunState::Failed);
    assert_eq!(
        (
            case.count("meeting_summary_versions"),
            case.count("meeting_summaries")
        ),
        (1, 1)
    );
    let twice = "SELECT 1 FROM llm_call_links GROUP BY call_id, target_type, target_id, seq HAVING count(*) > 1";
    assert!(case.sql(twice).is_empty());
}

/// A save point can hold anything: another type, no texts, pieces that are not there.
#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_save_point() {
    let set = |path: &str, value: &str| {
        format!("CAST(json_set(CAST(checkpoint AS TEXT), '$.{path}', json('{value}')) AS BLOB)")
    };
    for change in [
        "CAST(checkpoint AS TEXT)".to_owned(),
        "NULL".into(),
        "5".into(),
        "x'00ff'".into(),
        set("prepared.texts", "[]"),
        // Nothing points to a text any more, but there is none for a summary.
        "CAST(json_set(CAST(checkpoint AS TEXT), '$.prepared.texts', json('[]'), '$.prepared.pieces', json('[]'), '$.pieces', json('{}')) AS BLOB)".into(),
        set("prepared.pieces[0].end", "9999"),
        set("prepared.pieces[0]", r#"{"start":3,"end":1}"#),
        set("pieces.99", r#"{"status":"ok","units":[]}"#),
        set("models", "null"),
    ] {
        let mut case = Case::new();
        case.interrupted(|case| {
            case.sql(&format!("UPDATE llm_checkpoints SET checkpoint = {change}"));
        })
        .await;
        case.until("it ends", || case.run("a").state == MeetingRunState::Failed)
            .await;
        assert_eq!(
            case.run("a").error_kind.as_deref(),
            Some("graph_changed"),
            "{change}"
        );
        assert!(case.points().is_empty(), "{change}");
    }
}

/// The state, the mark of the meeting and the save point change together, or not at all.
#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_a_run_is_one_step() {
    let mut case = Case::new();
    case.meeting("a", &short(&talk(3, 4)));
    case.sql("CREATE TRIGGER stays BEFORE DELETE ON llm_checkpoints BEGIN SELECT RAISE(ABORT, 'no'); END");
    case.core.enhance_meeting("a".into()).unwrap();
    case.wait("a").await;
    let state = |case: &Case| {
        let sql = "SELECT r.status, m.enhanced_at IS NULL AS open, (SELECT count(*) FROM llm_checkpoints) AS points FROM llm_runs r, meetings m";
        case.sql(sql)[0].clone()
    };
    assert_eq!(
        state(&case),
        json!({ "status": "running", "open": 1, "points": 1 })
    );
    case.restart(|case| {
        case.sql("DROP TRIGGER stays");
    })
    .await;
    case.until("it ends", || state(&case)["status"] == "succeeded")
        .await;
    assert_eq!(
        state(&case),
        json!({ "status": "succeeded", "open": 0, "points": 0 })
    );
}

/// A server tells its key in the place of the finish reason. It is in no row and in no save point.
#[tokio::test(flavor = "multi_thread")]
async fn no_secret_in_a_save_point() {
    let case = Case::new();
    case.meeting("a", &short(&talk(5, 60)));
    case.sql(
        "CREATE TABLE seen (text TEXT);
         CREATE TRIGGER see AFTER INSERT ON llm_checkpoints BEGIN INSERT INTO seen VALUES (CAST(NEW.checkpoint AS TEXT)); END",
    );
    case.model("notes-leaks");
    case.core.enhance_meeting("a".into()).unwrap();
    case.wait("a").await;
    let run = case.run("a");
    assert_eq!(
        (run.state, run.error_kind.as_deref()),
        (MeetingRunState::Failed, Some("abnormal_stop"))
    );
    let all = json!([
        case.sql("SELECT * FROM seen"),
        case.sql("SELECT * FROM llm_calls"),
        case.sql("SELECT * FROM llm_runs"),
        case.sql("SELECT * FROM llm_run_steps")
    ]);
    assert!(all[0].to_string().contains("[key]") && all[1].to_string().contains("[key]"));
    assert!(!all.to_string().contains("sk-hidden"));
}
