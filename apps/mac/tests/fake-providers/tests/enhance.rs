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

/// The request for a new title. It answers after its end.
const TITLE: &str = "title/generate";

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
        let good = if *kind == TITLE { [200, 502] } else { [202; 2] };
        let status = answer[0].as_u64().unwrap();
        assert!(good.contains(&status), "{id} {kind} {answer}");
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
        // JavaScript puts its word in front of the text of this run.
        if all.get("kind").is_some_and(|k| k == "title")
            && let Some(Value::String(text)) = all.get_mut("error_detail")
        {
            *text = text.trim_start_matches("Error: ").into();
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
    common::copy(&case.data(), &data);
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
    let has_summary = |id: &str| {
        let sql = format!("SELECT 1 FROM meeting_summaries WHERE meeting_id = '{id}'");
        !case.sql(&sql).is_empty()
    };
    runs.extend(ids.iter().step_by(3).map(|id| (id.clone(), TITLE)));
    let mut done = vec![];
    for (id, kind) in &runs {
        if *kind == TITLE && !has_summary(id) {
            continue;
        }
        done.push((id.clone(), *kind));
        match *kind {
            TITLE => {
                let title = case.core.new_meeting_title(id.clone()).await;
                let now = case.core.meeting(id.clone()).unwrap().title;
                assert!(title.is_err() || title.ok() == now);
            }
            "enhance" => case.core.enhance_meeting(id.clone()).unwrap(),
            _ => case.core.summarize_meeting(id.clone()).unwrap(),
        }
        case.wait(id).await;
    }
    let runs = done;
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

impl Case {
    /// As an agent asks. The second value is true for an error.
    async fn agent(&self, tool: &str, args: Value) -> (Value, bool) {
        use openstyle_agents::door::{Answer, Question};
        let question = Question {
            agent: "test/1".into(),
            tool: Some(tool.into()),
            args,
        };
        match self.core.answer_agent(question).await {
            Answer::Done(text) => (serde_json::from_str(&text).unwrap(), false),
            Answer::Wrong(text) | Answer::Off(text) => (text.into(), true),
        }
    }
}

/// An agent starts the work, sees it, cannot change the meeting under it, and stops it.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_works_on_a_meeting() {
    let case = Case::new();
    case.meeting("a", &short(&talk(5, 400)));
    case.model("notes-150");
    let a = json!({ "meeting_id": "a" });
    let start = |kind: &str| json!({ "meeting_id": "a", "kind": kind });
    let ok = json!({ "ok": true, "id": "a" });
    assert_eq!(
        case.agent("start_meeting_job", start("enhance")).await,
        (ok.clone(), false)
    );
    case.until("the first pieces", || {
        let job = case.core.meeting_job("a".into()).unwrap();
        job.done >= 1 && job.step == Some(MeetingStep::Correcting)
    })
    .await;
    let (jobs, _) = case.agent("list_jobs", json!({})).await;
    let job = &jobs["meetings"][0];
    assert_eq!(jobs["meetings"].as_array().unwrap().len(), 1);
    assert_eq!(
        [
            &job["meeting_id"],
            &job["title"],
            &job["kind"],
            &job["phase"],
            &job["waits"]
        ]
        .map(Value::to_string),
        [
            "\"a\"",
            "\"Meeting a\"",
            "\"enhance\"",
            "\"reading\"",
            "false"
        ]
    );
    assert!(
        job["done"].as_u64() >= Some(1) && job["total"].as_u64() > job["done"].as_u64(),
        "{job}"
    );
    let (meeting, _) = case.agent("get_meeting", a.clone()).await;
    assert_eq!(meeting["job"]["kind"], "enhance");
    for (tool, args) in [
        ("start_meeting_job", start("summarize")),
        ("update_meeting", json!({ "meeting_id": "a", "title": "x" })),
        (
            "move_meetings",
            json!({ "meeting_ids": ["a"], "folder_id": null }),
        ),
        (
            "set_enhanced_segments",
            json!({ "meeting_id": "a", "segments": [{ "id": "a-0", "enhanced_text": "x" }] }),
        ),
    ] {
        let (text, wrong) = case.agent(tool, args).await;
        let text = text.as_str().unwrap();
        assert!(
            wrong && text.starts_with("Conflict (409): A job runs on this meeting."),
            "{tool}: {text}"
        );
    }
    assert_eq!(
        case.agent("cancel_meeting_job", a.clone()).await,
        (ok.clone(), false)
    );
    case.wait("a").await;
    assert_eq!(case.run("a").state, MeetingRunState::Cancelled);
    let (jobs, _) = case.agent("list_jobs", json!({})).await;
    assert_eq!(jobs["meetings"], json!([]));

    case.model("notes");
    case.meeting("b", &short(&talk(5, 130)));
    let start = |kind: &str| json!({ "meeting_id": "b", "kind": kind });
    let ok = json!({ "ok": true, "id": "b" });
    assert_eq!(
        case.agent("start_meeting_job", start("summarize")).await,
        (ok, false)
    );
    case.wait("b").await;
    assert_eq!(case.run("b").state, MeetingRunState::Succeeded);
    let (meeting, _) = case
        .agent("get_meeting", json!({ "meeting_id": "b" }))
        .await;
    assert_eq!(meeting["status"], "summarized");
    // A new transcript cannot come: first without a voice model, then without a sound. The old one stays.
    let count = || {
        case.sql("SELECT count(*) AS n FROM meeting_segments WHERE meeting_id = 'b'")[0]["n"]
            .clone()
    };
    let before = count();
    for why in [
        "No voice model is set up yet.",
        "The sound of this meeting is not there any more.",
    ] {
        let (text, wrong) = case.agent("start_meeting_job", start("transcribe")).await;
        assert!(wrong && text == format!("Conflict (409): {why}"), "{text}");
        assert_eq!(count(), before);
        let (meeting, _) = case
            .agent("get_meeting", json!({ "meeting_id": "b" }))
            .await;
        assert_eq!(
            [&meeting["status"], &meeting["job"]],
            [&json!("summarized"), &Value::Null]
        );
        let voice = ModelChoice {
            provider: "server".into(),
            id: format!("server/{}/voice", case.server),
            name: "voice".into(),
        };
        case.core
            .set_default_model(ModelKind::Voice, voice)
            .unwrap();
    }
    let (text, wrong) = case.agent("start_meeting_job", start("diarize")).await;
    assert!(
        wrong && text.as_str().unwrap().starts_with("Conflict (409): "),
        "{text}"
    );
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

/// The person asks for a title: it goes over their own one, and it can be cancelled.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_title() {
    let case = Case::new();
    case.meeting("a", &short(&talk(5, 30)));
    let text = |e: CoreError| e.to_string();
    let title = |id: &str| case.core.new_meeting_title(id.into());
    assert_eq!(
        text(title("gone").await.unwrap_err()),
        "This meeting is not there any more."
    );
    assert_eq!(
        text(title("a").await.unwrap_err()),
        "The meeting has no summary yet."
    );
    case.core.enhance_meeting("a".into()).unwrap();
    case.wait("a").await;
    let before = case.run("a");
    case.core.rename_meeting("a".into(), "Mine".into()).unwrap();
    case.model("notes-5000");
    // Somebody cancels, and somebody goes away.
    let (cancelled, ()) = tokio::join!(title("a"), async {
        case.until("it runs", || {
            case.core
                .meeting_job("a".into())
                .is_some_and(|j| j.step == Some(MeetingStep::Title))
        })
        .await;
        assert_eq!(
            case.core.meeting_job("a".into()).unwrap().kind,
            MeetingJobKind::Title
        );
        assert!(case.core.cancel_meeting_job("a".into()));
    });
    assert!(matches!(cancelled, Err(CoreError::Cancelled)));
    assert!(
        tokio::time::timeout(Duration::from_millis(300), title("a"))
            .await
            .is_err()
    );
    case.until("it ends", || case.core.meeting_job("a".into()).is_none())
        .await;
    assert_eq!(
        case.core.meeting("a".into()).unwrap().title.as_deref(),
        Some("Mine")
    );
    case.model("refused");
    assert!(text(title("a").await.unwrap_err()).contains("could not write a title"));
    case.model("notes");
    let new = title("a").await.unwrap();
    assert!(new.starts_with("The plan"), "{new}");
    assert_eq!(case.core.meeting("a".into()).unwrap().title, Some(new));
    let states = case.sql("SELECT status FROM llm_runs WHERE kind = 'title' ORDER BY rowid");
    let states: Vec<&str> = states
        .iter()
        .map(|r| r["status"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["cancelled", "cancelled", "failed", "succeeded"]);
    assert_eq!(
        case.run("a"),
        before,
        "the page still shows the run of Enhance"
    );
    case.sql("DELETE FROM model_configs");
    assert!(matches!(title("a").await, Err(CoreError::Setup { .. })));
}

/// The record through the API, and the mark of a name from older voices.
#[tokio::test(flavor = "multi_thread")]
async fn the_record_of_a_run() {
    let case = Case::new();
    case.meeting("a", &short(&talk(5, 30)));
    case.core.enhance_meeting("a".into()).unwrap();
    case.wait("a").await;
    let runs = case.core.llm_runs("a".into(), 9).unwrap();
    assert_eq!(
        (runs.len(), &*runs[0].kind, runs[0].by_button),
        (1, "enhance", true)
    );
    let run = case
        .core
        .llm_run("a".into(), runs[0].id.clone())
        .unwrap()
        .unwrap();
    assert!(run.steps.len() > runs[0].steps.len() && run.calls as usize == case.asked());
    let calls = |which: LlmCalls| case.core.llm_calls("a".into(), which, true, 50).unwrap();
    let all = calls(LlmCalls::Run {
        run: run.id.clone(),
    });
    assert_eq!(all.len(), case.asked());
    let text = all[0].text.as_ref().unwrap();
    assert!(text.messages.len() >= 2 && text.params.is_some());
    assert!(!calls(LlmCalls::Summary).is_empty());
    let names = all
        .iter()
        .flat_map(|c| &c.links)
        .filter(|l| l.target == "speaker")
        .count();
    assert!(names > 0);
    let stale = || {
        calls(LlmCalls::All)
            .iter()
            .flat_map(|c| &c.links)
            .filter(|l| l.stale)
            .count()
    };
    assert_eq!(stale(), 0);
    case.sql("UPDATE meeting_segments SET speaker_label = '9' WHERE id = 'a-3'");
    assert_eq!(stale(), names);
}

/// With the work on it, its sound and all its rows. Nothing is left that nobody sees.
#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_goes_away() {
    use std::os::unix::fs::PermissionsExt;
    let case = Case::new();
    let folder = |id: &str| case.data().join("meetings").join(id);
    let delete = |id: &str| case.core.delete_meeting(id.into());
    for id in ["a", "b", "c", "d"] {
        case.meeting(id, &short(&talk(5, 60)));
        fs::write(folder(id).join("mic.wav"), "sound").unwrap();
    }
    case.model("notes-5000");
    case.core.enhance_meeting("a".into()).unwrap();
    case.until("it asks", || case.asked() > 0).await;
    let began = Instant::now();
    delete("a").await.unwrap();
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "{:?}",
        began.elapsed()
    );
    assert!(!folder("a").exists() && case.core.meeting("a".into()).is_err());
    assert!(case.core.meeting_job("a".into()).is_none());
    for table in ["llm_runs", "llm_checkpoints", "llm_calls"] {
        assert_eq!(case.count(table), 0, "{table}");
    }
    assert!(
        case.sql("SELECT 1 FROM meeting_segments WHERE meeting_id = 'a'")
            .is_empty()
    );
    delete("a").await.unwrap(); // it is gone already

    // While it is recorded, nothing is deleted.
    case.sql("UPDATE meetings SET status = 'recording' WHERE id = 'b'");
    assert!(
        delete("b")
            .await
            .unwrap_err()
            .to_string()
            .contains("recorded now")
    );
    assert!(folder("b").join("mic.wav").exists() && case.core.meeting("b".into()).is_ok());

    // The sound cannot go: the meeting stays in the list, and the next try works.
    let locked = |mode| fs::set_permissions(folder("c"), fs::Permissions::from_mode(mode)).unwrap();
    locked(0o500);
    assert!(
        delete("c")
            .await
            .unwrap_err()
            .to_string()
            .contains("could not be deleted")
    );
    assert!(case.core.meeting("c".into()).is_ok() && folder("c").join("mic.wav").exists());
    locked(0o700);
    delete("c").await.unwrap();
    assert!(!folder("c").exists());

    // A copied database names the folder of another app. Only the row goes.
    let other = case.dir.path().join("other/d");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("mic.wav"), "precious").unwrap();
    case.sql(&format!(
        "UPDATE meetings SET audio_dir = '{}' WHERE id = 'd'",
        other.display()
    ));
    delete("d").await.unwrap();
    assert!(other.join("mic.wav").exists() && case.core.meeting("d".into()).is_err());
}

/// A link at the place of the meeting: its own sound can be next to it, so the meeting stays in the list.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_stops_the_delete() {
    use std::os::unix::fs::symlink;
    let case = Case::new();
    let folder = |id: &str| case.data().join("meetings").join(id);
    let delete = |id: &str| case.core.delete_meeting(id.into());
    let outside = case.dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("system.wav"), "precious").unwrap();
    for id in ["file", "all", "text", "gone"] {
        case.meeting(id, &short(&talk(5, 60)));
        fs::write(folder(id).join("mic.wav"), "sound").unwrap();
    }
    symlink(
        outside.join("system.wav"),
        folder("file").join("system.wav"),
    )
    .unwrap();
    fs::remove_dir_all(folder("all")).unwrap();
    symlink(&outside, folder("all")).unwrap();
    for id in ["file", "all"] {
        let error = delete(id).await.unwrap_err().to_string();
        assert!(error.contains("is or holds a link"), "{error}");
        assert!(case.core.meeting(id.into()).is_ok(), "{id}");
        assert!(case.core.meeting_job(id.into()).is_none(), "{id}");
    }
    assert!(folder("file").join("mic.wav").exists());

    // Without the link, the next try deletes all of it, and nothing of the other folder.
    fs::remove_file(folder("file").join("system.wav")).unwrap();
    fs::remove_file(folder("all")).unwrap();
    for id in ["file", "all"] {
        delete(id).await.unwrap();
        assert!(!folder(id).exists() && case.core.meeting(id.into()).is_err());
    }
    assert!(outside.join("system.wav").exists());

    // The sound is gone after some weeks, but the text of the transcript is still in the folder.
    fs::write(folder("text").join("transcript.md"), "words").unwrap();
    case.sql("UPDATE meetings SET audio_dir = NULL WHERE id = 'text'");
    fs::remove_dir_all(folder("gone")).unwrap();
    for id in ["text", "gone"] {
        delete(id).await.unwrap();
        assert!(!folder(id).exists() && case.core.meeting(id.into()).is_err());
    }
}

/// The folder of all meetings is a link, or nobody can read it, and the row has another name for the place.
#[tokio::test(flavor = "multi_thread")]
async fn no_name_of_the_folder_hides_the_sound() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let case = Case::new();
    let meetings = case.data().join("meetings");
    case.meeting("a", &short(&talk(5, 60)));
    fs::write(meetings.join("a/mic.wav"), "sound").unwrap();
    fs::create_dir(meetings.join("x")).unwrap();
    let names = ["a", "x/../a", "missing/../a", "./a", "a/.", "../meetings/a"];
    let stays = async |how: &str| {
        for name in names {
            let text = format!("{}/{name}", meetings.display());
            case.sql(&format!(
                "UPDATE meetings SET audio_dir = '{text}' WHERE id = 'a'"
            ));
            let error = case.core.delete_meeting("a".into()).await;
            let error = error.expect_err(name).to_string();
            assert!(
                error.contains("could not be deleted"),
                "{how} {name}: {error}"
            );
            assert!(case.core.meeting("a".into()).is_ok(), "{how} {name}");
        }
    };
    let moved = case.dir.path().join("moved");
    fs::rename(&meetings, &moved).unwrap();
    symlink(&moved, &meetings).unwrap();
    stays("a link").await;
    assert!(moved.join("a/mic.wav").exists());

    fs::remove_file(&meetings).unwrap();
    fs::rename(&moved, &meetings).unwrap();
    let mode = |mode| fs::set_permissions(&meetings, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o000);
    stays("unreadable").await;
    mode(0o700);
    assert!(meetings.join("a/mic.wav").exists());

    // All is well again. The last name that the row got still means this folder.
    case.core.delete_meeting("a".into()).await.unwrap();
    assert!(!meetings.join("a").exists() && case.core.meeting("a".into()).is_err());
}

/// Folders, tags and the fields of a meeting as Swift gets them.
#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_in_its_folder() {
    let case = Case::new();
    let core = &case.core;
    for id in ["a", "b"] {
        case.meeting(id, &[("", "hi")]);
    }
    let work = core
        .add_meeting_folder("Work".into(), Some("All".into()), Some("teal".into()), None)
        .unwrap();
    let garden = core
        .add_meeting_folder("Garden".into(), None, None, Some(work.clone()))
        .unwrap();
    let twice = core.add_meeting_folder("WORK".into(), None, None, None);
    assert!(matches!(twice, Err(CoreError::Conflict { .. })));
    core.move_meetings(vec!["a".into()], Some(garden.clone()))
        .unwrap();
    core.rename_meeting_folder(work.clone(), "Office".into())
        .unwrap();
    let all = core.meeting_folders().unwrap();
    let office = all.iter().find(|f| f.id == work).unwrap();
    assert_eq!(
        (
            &*office.name,
            office.color.as_deref(),
            office.folders,
            office.meetings
        ),
        ("Office", Some("teal"), 1, 1)
    );
    let ids = |within| {
        core.meetings(within, 9, 0)
            .unwrap()
            .items
            .into_iter()
            .map(|m| m.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(MeetingsIn::Folder { id: work.clone() }), ["a"]);
    assert_eq!(ids(MeetingsIn::NoFolder), ["b"]);
    assert!(core.delete_meeting_folder(garden.clone()).is_err());
    core.move_meetings(vec!["a".into()], None).unwrap();
    core.move_meeting_folder(garden.clone(), None).unwrap();
    core.color_meeting_folder(garden.clone(), Some("pink".into()))
        .unwrap();
    core.describe_meeting_folder(garden.clone(), Some("Trees".into()))
        .unwrap();
    core.delete_meeting_folder(work).unwrap();
    let left = core.meeting_folders().unwrap();
    assert_eq!(
        (
            left.len(),
            left[0].color.as_deref(),
            left[0].description.as_deref()
        ),
        (1, Some("pink"), Some("Trees"))
    );

    assert_eq!(
        core.set_meeting_tags(
            "a".into(),
            vec![" Web ".into(), "plan".into(), "web".into()]
        )
        .unwrap(),
        ["plan", "web"]
    );
    assert_eq!(core.meeting_tags().unwrap().len(), 2);
    core.set_meeting_context("a".into(), " About trees ".into())
        .unwrap();
    let event = MeetingEvent {
        id: "e".into(),
        title: "Weekly".into(),
        start: 1,
        end: 2,
        url: None,
        guests: vec![],
    };
    core.set_meeting_event("a".into(), Some(event.clone()))
        .unwrap();
    let meeting = core.meeting("a".into()).unwrap();
    assert_eq!(
        (
            meeting.title.as_deref(),
            meeting.context.as_deref(),
            meeting.event,
            meeting.tags.len()
        ),
        (Some("Weekly"), Some("About trees"), Some(event), 2)
    );
    core.rename_meeting("a".into(), "Mine".into()).unwrap();
    core.set_meeting_event("a".into(), None).unwrap();
    let meeting = core.meeting("a".into()).unwrap();
    assert_eq!(
        (meeting.title.as_deref(), meeting.event),
        (Some("Mine"), None)
    );
    assert!(core.summary_versions("a".into()).unwrap().is_empty());
}

async fn batch_ends(case: &Case) -> MeetingBatch {
    case.until("the batch ends", || !case.core.meeting_batch().active)
        .await;
    case.core.meeting_batch()
}

/// One after the other, each with its own end. What is done is left out of a folder, and runs again when the
/// person chose it.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_work_on_a_folder() {
    let case = Case::new();
    let core = &case.core;
    let work = core
        .add_meeting_folder("Work".into(), None, None, None)
        .unwrap();
    for id in ["a", "b", "done", "empty", "busy"] {
        let texts = short(&talk(5, 60));
        case.meeting(id, if id == "empty" { &[] } else { &texts });
    }
    let ids = ["a", "b", "done", "empty", "busy"].map(String::from);
    core.move_meetings(ids.to_vec(), Some(work.clone()))
        .unwrap();
    case.sql("UPDATE meetings SET started_at = CASE id WHEN 'b' THEN 1 ELSE 2 END");
    core.summarize_meeting("done".into()).unwrap();
    case.wait("done").await;
    let left = |kind| {
        let all = core.folder_work(work.clone()).unwrap();
        let one = all.into_iter().find(|w| w.work == kind).unwrap();
        (one.ready, one.blocked)
    };
    assert_eq!(left(MeetingWork::Summarize), (3, 0));
    assert_eq!(left(MeetingWork::Transcribe), (0, 0));

    let of = BatchOf::Folder { id: work.clone() };
    let first = core
        .start_meeting_batch(MeetingWork::Summarize, of.clone())
        .unwrap();
    assert_eq!((first.number, first.active, first.total), (1, true, 3));
    // The same again adds nothing.
    let again = core
        .start_meeting_batch(MeetingWork::Summarize, of.clone())
        .unwrap();
    assert_eq!((again.number, again.total), (1, 3));
    let (mut order, mut most) = (vec![], 0);
    while core.meeting_batch().active {
        let now = core.meeting_batch();
        if let Some(id) = now.current.filter(|id| order.last() != Some(id)) {
            order.push(id);
        }
        let jobs = ids
            .iter()
            .filter(|id| core.meeting_job((*id).clone()).is_some());
        most = most.max(jobs.count());
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert_eq!(order, ["b", "a", "busy"], "the oldest first");
    assert_eq!(most, 1, "one at a time");
    let end = core.meeting_batch();
    assert_eq!((end.done, end.cancelled, end.total), (3, 0, 3), "{end:?}");
    assert!(end.skipped.is_empty() && end.failed.is_empty(), "{end:?}");
    assert_eq!(left(MeetingWork::Summarize), (0, 0));

    // What the person chose runs also when it is done. The others say why they did not run.
    let of = BatchOf::Meetings {
        ids: ["done", "empty", "gone", "done"].map(String::from).to_vec(),
    };
    let before = case
        .sql("SELECT id FROM llm_runs WHERE scope_id = 'done'")
        .len();
    core.start_meeting_batch(MeetingWork::Summarize, of)
        .unwrap();
    let end = batch_ends(&case).await;
    assert_eq!((end.number, end.total, end.done), (2, 3, 1), "{end:?}");
    let mut skipped = end.skipped.iter().map(|s| (s.reason, s.meetings));
    assert_eq!(skipped.next(), Some((BatchSkip::NoTranscript, 1)));
    assert_eq!(skipped.next(), Some((BatchSkip::Gone, 1)));
    let after = case
        .sql("SELECT id FROM llm_runs WHERE scope_id = 'done'")
        .len();
    assert_eq!(after, before + 1);
}

/// A run that fails counts as failed, with its reason, and the next meeting still gets its turn. A title that
/// the person gave stays.
#[tokio::test(flavor = "multi_thread")]
async fn the_ends_of_a_batch() {
    let case = Case::new();
    let core = &case.core;
    for id in ["a", "b"] {
        case.meeting(id, &short(&talk(5, 60)));
    }
    let both = || BatchOf::Meetings {
        ids: vec!["a".into(), "b".into()],
    };
    case.model("refused");
    core.start_meeting_batch(MeetingWork::Summarize, both())
        .unwrap();
    let end = batch_ends(&case).await;
    assert_eq!((end.done, end.failed.len()), (0, 1), "{end:?}");
    assert_eq!(end.failed[0].meetings, 2);
    assert!(end.failed[0].kind != "run_failed", "{end:?}");

    case.sql("DELETE FROM model_configs WHERE type = 'llm'");
    core.start_meeting_batch(MeetingWork::Enhance, both())
        .unwrap();
    let end = batch_ends(&case).await;
    let none = BatchSkipped {
        reason: BatchSkip::NoModel,
        meetings: 2,
    };
    assert_eq!(end.skipped, [none], "{end:?}");
    core.start_meeting_batch(MeetingWork::Title, both())
        .unwrap();
    let end = batch_ends(&case).await;
    assert_eq!(end.skipped[0].reason, BatchSkip::NoSummary);
    case.sql("UPDATE meetings SET audio_dir = NULL WHERE id = 'a'; UPDATE meetings SET status = 'recording' WHERE id = 'b'");
    core.start_meeting_batch(MeetingWork::Transcribe, both())
        .unwrap();
    let end = batch_ends(&case).await;
    let reasons: Vec<_> = end.skipped.iter().map(|s| s.reason).collect();
    assert_eq!(reasons, [BatchSkip::NoSound, BatchSkip::Busy]);
}

/// Only a meeting without a title gets one, also when the person chose it. A model that refuses is a failure
/// with its reason, and not a meeting that was left out.
#[tokio::test(flavor = "multi_thread")]
async fn titles_for_many_meetings() {
    let case = Case::new();
    let core = &case.core;
    let ids = ["new", "file", "user", "ai", "calendar"];
    for id in ids {
        case.meeting(id, &short(&talk(5, 60)));
        core.summarize_meeting(id.into()).unwrap();
        case.wait(id).await;
    }
    case.sql("UPDATE meetings SET title = 'Own ' || id, title_source = CASE id WHEN 'new' THEN 'default' ELSE id END");
    case.model("refused");
    let asked = || {
        case.sql("SELECT id FROM llm_calls WHERE node = 'suggestTitle'")
            .len()
    };
    let before = asked();
    let all = || BatchOf::Meetings {
        ids: ids.map(String::from).to_vec(),
    };
    core.start_meeting_batch(MeetingWork::Title, all()).unwrap();
    let end = batch_ends(&case).await;
    let done = BatchSkipped {
        reason: BatchSkip::NotNeeded,
        meetings: 3,
    };
    assert_eq!(
        (end.done, &*end.skipped),
        (0, &[done.clone()][..]),
        "{end:?}"
    );
    assert_eq!(end.failed.len(), 1, "{end:?}");
    assert_eq!(
        (&*end.failed[0].kind, end.failed[0].meetings),
        ("provider_auth", 2)
    );
    assert!(asked() > before);

    case.model("notes");
    let before = asked();
    core.start_meeting_batch(MeetingWork::Title, all()).unwrap();
    let end = batch_ends(&case).await;
    assert_eq!((end.done, &*end.skipped), (2, &[done][..]), "{end:?}");
    assert_eq!(asked(), before + 2, "nobody asks for the others");
    for id in ["user", "ai", "calendar"] {
        let title = core.meeting(id.into()).unwrap().title;
        assert_eq!(title, Some(format!("Own {id}")));
    }

    // A cancel reaches the title that is written now.
    case.sql("UPDATE meetings SET title_source = 'file'");
    case.model("silent");
    let before = case.asked();
    core.start_meeting_batch(MeetingWork::Title, all()).unwrap();
    case.until("it asks", || case.asked() > before).await;
    core.cancel_meeting_batch();
    let end = batch_ends(&case).await;
    assert_eq!((end.done, end.cancelled), (0, 5), "{end:?}");
}

/// A folder or a meeting that is gone says so, and nothing starts.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_gone_is_not_empty() {
    let case = Case::new();
    let of = BatchOf::Folder { id: "gone".into() };
    let error = case.core.start_meeting_batch(MeetingWork::Summarize, of);
    assert_eq!(
        error.unwrap_err().to_string(),
        "This folder is not there any more."
    );
    assert_eq!(case.core.meeting_batch().number, 0);
    let error = case.core.summary_versions("gone".into()).unwrap_err();
    assert_eq!(error.to_string(), "This meeting is not there any more.");
}

/// The person deletes the meeting, or cancels it and starts it again. The batch tells the end of its own run.
#[tokio::test(flavor = "multi_thread")]
async fn a_batch_knows_its_own_run() {
    let case = Case::new();
    let core = &case.core;
    for id in ["a", "b"] {
        case.meeting(id, &short(&talk(5, 60)));
    }
    let one = |id: &str| BatchOf::Meetings {
        ids: vec![id.into()],
    };
    case.model("silent");
    core.start_meeting_batch(MeetingWork::Summarize, one("a"))
        .unwrap();
    case.until("it asks", || case.asked() > 0).await;
    // A newer run of the same kind, which went well.
    case.sql("INSERT INTO llm_runs (id, scope, scope_id, meeting_id, kind, started_by, status, graph_version, resume_count, lost_records, started_at, updated_at) VALUES ('later', 'meeting', 'a', 'a', 'summarize', 'button', 'succeeded', 1, 0, 0, 99999999999999, 1)");
    core.cancel_meeting_job("a".into());
    let end = batch_ends(&case).await;
    assert_eq!((end.done, end.cancelled), (0, 1), "{end:?}");

    let before = case.asked();
    core.start_meeting_batch(MeetingWork::Summarize, one("b"))
        .unwrap();
    case.until("it asks", || case.asked() > before).await;
    core.delete_meeting("b".into()).await.unwrap();
    let end = batch_ends(&case).await;
    assert_eq!(
        (end.done, end.cancelled, end.failed.len()),
        (0, 1, 0),
        "{end:?}"
    );
}

/// A cancel ends the current one and leaves out the rest. So does the end of the app.
#[tokio::test(flavor = "multi_thread")]
async fn a_batch_that_ends_early() {
    let case = Case::new();
    let core = &case.core;
    for id in ["a", "b", "c"] {
        case.meeting(id, &short(&talk(5, 60)));
    }
    let all = || BatchOf::Meetings {
        ids: ["a", "b", "c"].map(String::from).to_vec(),
    };
    case.model("silent");
    core.start_meeting_batch(MeetingWork::Summarize, all())
        .unwrap();
    case.until("the first one asks", || case.asked() > 0).await;
    let now = core.meeting_batch();
    assert_eq!(now.current.as_deref(), Some("a"));
    assert_eq!(now.waiting, ["b", "c"]);
    core.cancel_meeting_batch();
    let end = batch_ends(&case).await;
    assert_eq!((end.done, end.cancelled), (0, 3), "{end:?}");

    core.start_meeting_batch(MeetingWork::Summarize, all())
        .unwrap();
    case.until("again", || core.meeting_job("a".into()).is_some())
        .await;
    let (began, other) = (Instant::now(), core.clone());
    tokio::task::spawn_blocking(move || other.stop())
        .await
        .unwrap();
    assert!(began.elapsed() < Duration::from_secs(5));
    assert!(!core.meeting_batch().active);
    assert!(
        core.start_meeting_batch(MeetingWork::Summarize, all())
            .is_err()
    );
}

/// The person does it on the page while it still waits in the batch. Then the folder leaves it out.
#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_that_is_done_before_its_turn() {
    let case = Case::new();
    let core = &case.core;
    let folder = core
        .add_meeting_folder("Work".into(), None, None, None)
        .unwrap();
    for id in ["a", "b"] {
        case.meeting(id, &short(&talk(5, 60)));
    }
    case.sql("UPDATE meetings SET started_at = CASE id WHEN 'a' THEN 1 ELSE 2 END");
    core.move_meetings(vec!["a".into(), "b".into()], Some(folder.clone()))
        .unwrap();
    case.model("silent");
    core.start_meeting_batch(MeetingWork::Summarize, BatchOf::Folder { id: folder })
        .unwrap();
    case.until("the first one asks", || case.asked() > 0).await;
    case.sql("UPDATE meetings SET status = 'summarized' WHERE id = 'b'");
    // Only this meeting, and not the batch.
    core.cancel_meeting_job("a".into());
    let end = batch_ends(&case).await;
    let done = BatchSkipped {
        reason: BatchSkip::NotNeeded,
        meetings: 1,
    };
    assert_eq!((end.cancelled, &*end.skipped), (1, &[done][..]), "{end:?}");
}

/// One question of the run is at work, and the next ones stand in line behind it. The meeting does not wait.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_job_works_while_its_parts_wait() {
    let case = Case::new();
    case.meeting("a", &short(&talk(400, 60)));
    case.model("silent");
    let job = || case.core.meeting_job("a".into());
    case.core.enhance_meeting("a".into()).unwrap();
    case.until("it asks", || case.asked() > 0).await;
    for _ in 0..40 {
        assert!(job().is_some_and(|j| !j.waits), "{:?}", job());
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    case.core.cancel_meeting_job("a".into());
    case.until("the end", || job().is_none()).await;
}

/// A server of the person answers one question at a time. The second meeting stands in line and says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_stands_in_line() {
    let case = Case::new();
    for id in ["a", "b"] {
        case.meeting(id, &short(&talk(5, 60)));
    }
    case.model("silent");
    let waits = |id: &str| case.core.meeting_job(id.into()).is_some_and(|j| j.waits);
    case.core.summarize_meeting("a".into()).unwrap();
    case.until("the first one asks", || case.asked() > 0).await;
    assert!(!waits("a"));
    case.core.summarize_meeting("b".into()).unwrap();
    case.until("the second one waits", || waits("b")).await;
    assert!(!waits("a"));
    case.core.cancel_meeting_job("a".into());
    case.until("its turn", || !waits("b")).await;
    assert!(case.core.meeting_job("b".into()).is_some());
    case.core.cancel_meeting_job("b".into());
    case.until("the end", || case.core.meeting_job("b".into()).is_none())
        .await;
}
