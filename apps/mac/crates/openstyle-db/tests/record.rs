//! The record of the model calls: Rust reads the same rows as the routes of the Electron app and tells the same.
//! All data is fictional, and some of it is damaged.

use openstyle_db::Db;
use openstyle_model::{LlmCall, LlmCalls, LlmRun};
use serde_json::{Value, json};
use std::{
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
    fn pick<'t>(&mut self, from: &[&'t str]) -> &'t str {
        from[self.below(from.len())]
    }
    /// A number or NULL.
    fn some(&mut self) -> Option<i64> {
        (self.below(4) > 0).then(|| self.below(500) as i64)
    }
}

fn routes(file: &Path, paths: &[String]) -> Vec<Value> {
    let mut child = Command::new("node")
        .arg(Path::new(ROOT).join("tools/electron-db/meeting-rows.mjs"))
        .arg(file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("node");
    let lines: String = paths
        .iter()
        .map(|p| format!("{}\n", json!(["GET", p, null])))
        .collect();
    let mut stdin = child.stdin.take().unwrap();
    let write = std::thread::spawn(move || stdin.write_all(lines.as_bytes()));
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "run pnpm install first");
    write.join().unwrap().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    let all: Vec<Value> = out
        .lines()
        .filter(|l| l.starts_with('['))
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert_eq!(all.len(), paths.len(), "{out}");
    all
}

/// As `input-hash.ts` makes it for the one text of the meeting.
const NOW: &str = "the fingerprint";

fn seed(db: &Db, random: &mut Random) {
    let sql = "INSERT INTO meetings (id, status) VALUES ('a', 'summarized'), ('b', 'summarized');
        INSERT INTO meeting_summaries (meeting_id, markdown, created_at) VALUES ('a', 'x', 77);
        INSERT INTO meeting_speakers (meeting_id, speaker_label, suggested_name, updated_at) VALUES ('a', '1', 'Ana', 1), ('a', '2', 'Bea', 1);";
    db.conn.execute_batch(sql).unwrap();
    for n in 0..4 {
        let sql = "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, enhanced_text) VALUES (?1, 'a', 'mic', ?2, 0, 1, 'hi', 'failed', ?3)";
        db.conn
            .execute(sql, (format!("s{n}"), n as i64, ["t0", "t1", "t2", ""][n]))
            .unwrap();
    }
    let errors = ["length", "schema", "skipped", "strange", "provider_auth"];
    let nodes = [
        "correctChunk",
        "identifySpeakers",
        "summarize",
        "suggestTags",
        "suggestTitle",
        "save",
        "verify",
    ];
    let json_of = ["{\"a\":1}", "null", "{broken", "[1,2]", "\"x\""];
    for n in 0..14 {
        let result = [
            None,
            Some(r#"{"correctedCount":3,"droppedCount":"x","suggestionCount":0}"#),
            Some("{broken"),
            Some(r#"{"retrieval":{"modelId":"m","meetingIds":["a",5],"chunkIds":[1,"x",2.5,3]}}"#),
            Some(r#"{"retrieval":{"modelId":5}}"#),
        ][random.below(5)];
        let error = (random.below(3) == 0).then(|| random.pick(&errors));
        db.conn
            .execute(
                "INSERT INTO llm_runs (id, scope, scope_id, meeting_id, kind, started_by, status, graph_version, input_hash, resume_count, result_json, lost_records, error_kind, error_detail, started_at, updated_at, finished_at)
                 VALUES (?1, 'meeting', ?2, ?2, ?3, ?4, ?5, 11, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 1, ?13)",
                rusqlite::params![
                    format!("r{n}"),
                    random.pick(&["a", "a", "a", "b"]),
                    random.pick(&["enhance", "summarize", "title"]),
                    random.pick(&["button", "auto", "chat"]),
                    random.pick(&["running", "succeeded", "partial", "failed", "cancelled", "interrupted", "strange"]),
                    [None, Some("old")][random.below(2)],
                    random.below(3) as i64,
                    result,
                    random.below(2) as i64,
                    error,
                    error.map(|_| "why"),
                    random.below(6) as i64,
                    random.some(),
                ],
            )
            .unwrap();
        for (seq, key) in ["chunk:0", "chunk:1", "candidates", "decisions", "save"]
            .iter()
            .enumerate()
        {
            let error = (random.below(2) == 0).then(|| random.pick(&errors));
            db.conn
                .execute(
                    "INSERT INTO llm_run_steps (run_id, step_key, node, seq, status, attempts, error_kind, error_detail, started_at, finished_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    rusqlite::params![
                        format!("r{n}"),
                        key,
                        random.pick(&nodes),
                        seq as i64,
                        random.pick(&["pending", "running", "succeeded", "partial", "failed", "skipped", "cancelled", "interrupted", "strange"]),
                        random.below(3) as i64,
                        error,
                        random.pick(&["stopped", "no_labels", "other"]),
                        random.some(),
                        random.some(),
                    ],
                )
                .unwrap();
        }
    }
    for id in 1..=90 {
        let run = format!("r{}", random.below(14));
        let error = (random.below(4) == 0).then(|| random.pick(&errors));
        let messages = [
            r#"[{"role":"system","content":"Be brief."},{"role":"user","content":"é"}]"#,
            "{}",
            "[{broken",
        ][random.below(3)];
        db.conn
            .execute(
                "INSERT INTO llm_calls (id, run_id, scope, scope_id, step_key, node, attempt, retry_reason, provider, requested_model, served_model, messages_json, schema_name, schema_version, schema_json, params_json, raw_text, parsed_json, finish_unified, finish_raw, input_tokens, output_tokens, reasoning_tokens, cached_tokens, reasoning_chars, queued_ms, latency_ms, error_kind, error_detail, started_at, finished_at)
                 SELECT ?1, id, 'meeting', scope_id, ?3, ?4, ?5, ?6, 'server', 'm', ?7, ?8, 'tags', 1, ?9, ?10, ?11, ?12, 'stop', 'stop', ?13, ?14, ?15, ?16, ?17, 1, ?18, ?19, ?20, ?21, 9 FROM llm_runs WHERE id = ?2",
                rusqlite::params![
                    id,
                    run,
                    random.pick(&["chunk:0", "chunk:0/a", "chunk:0/b", "chunk:01", "chunk:1", "candidates", "decisions"]),
                    random.pick(&nodes),
                    1 + random.below(2) as i64,
                    [None, Some("schema")][random.below(2)],
                    [None, Some("m-1")][random.below(2)],
                    messages,
                    random.pick(&json_of),
                    random.pick(&json_of),
                    [None, Some("raw é")][random.below(2)],
                    [None, Some(random.pick(&json_of))][random.below(2)],
                    random.some(),
                    random.some(),
                    random.some(),
                    random.some(),
                    random.some(),
                    random.some(),
                    error,
                    error.map(|_| "why"),
                    random.below(40) as i64,
                ],
            )
            .unwrap();
        for seq in 0..random.below(4) {
            let (target, target_id, text) = match random.below(3) {
                0 => (
                    "segment",
                    format!("s{}", random.below(4)),
                    format!("t{}", random.below(3)),
                ),
                1 => (
                    "speaker",
                    random.pick(&["1", "2", "3"]).into(),
                    random.pick(&["Ana", "Bea", "Eve"]).into(),
                ),
                _ => ("summary", "a".into(), random.pick(&["77", "76"]).into()),
            };
            db.conn
                .execute(
                    "INSERT OR IGNORE INTO llm_call_links (call_id, scope, scope_id, target_type, target_id, seq, outcome, reason, applied_text, verdict_json, created_at)
                     SELECT ?1, 'meeting', scope_id, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9 FROM llm_calls WHERE id = ?1",
                    rusqlite::params![
                        id,
                        target,
                        target_id,
                        seq as i64,
                        random.pick(&["applied", "applied", "dropped", "strange"]),
                        [None, Some("no_quote")][random.below(2)],
                        text,
                        [None, Some(random.pick(&json_of))][random.below(2)],
                        random.below(5) as i64,
                    ],
                )
                .unwrap();
        }
    }
}

fn parsed(text: Option<&String>) -> Value {
    text.map_or(Value::Null, |t| serde_json::from_str(t).unwrap())
}

/// In the words of the Electron app.
fn run(r: &LlmRun) -> Value {
    let steps = r.steps.iter().map(|s| json!({ "key": s.key, "node": s.node, "status": s.state, "attempts": s.attempts, "recordedCalls": s.calls,
        "errorKind": s.error_kind, "errorDetail": s.error, "skipReason": s.skipped, "startedAt": s.started_at, "finishedAt": s.finished_at }));
    json!({ "id": r.id, "kind": r.kind, "startedBy": if r.by_button { "button" } else { "auto" }, "status": r.state, "resumeCount": r.resumes,
        "startedAt": r.started_at, "finishedAt": r.finished_at, "errorKind": r.error_kind, "errorDetail": r.error, "callCount": r.calls,
        "failedCallCount": r.failed_calls, "llmStepCount": r.model_steps, "failedStepCount": r.failed_steps, "correctedCount": r.corrected,
        "droppedCount": r.dropped, "suggestionCount": r.suggested, "retrieval": parsed(r.retrieval.as_ref()), "lostRecords": r.lost,
        "inputTokens": r.input_tokens, "outputTokens": r.output_tokens, "reasoningTokens": r.reasoning_tokens, "steps": steps.collect::<Vec<_>>() })
}

fn call(c: &LlmCall) -> Value {
    let links = c.links.iter().map(|l| json!({ "id": l.id, "callId": c.id, "targetType": l.target, "targetId": l.target_id,
        "outcome": l.applied.map_or("unknown", |a| if a { "applied" } else { "dropped" }), "reason": l.reason, "appliedText": l.text,
        "verdict": parsed(l.verdict.as_ref()), "staleLabels": l.stale }));
    let mut all = json!({ "id": c.id, "runId": c.run, "stepKey": c.step, "node": c.node, "attempt": c.attempt, "retryReason": c.again,
        "provider": c.provider, "requestedModel": c.requested, "servedModel": c.served, "finishUnified": c.finish, "finishRaw": c.finish_raw,
        "inputTokens": c.input_tokens, "outputTokens": c.output_tokens, "reasoningTokens": c.reasoning_tokens, "cachedTokens": c.cached_tokens,
        "queuedMs": c.queued_ms, "latencyMs": c.latency_ms, "errorKind": c.error_kind, "errorDetail": c.error, "startedAt": c.started_at,
        "finishedAt": c.finished_at, "links": links.collect::<Vec<_>>() });
    if let Some(t) = &c.text {
        all["messages"] = t
            .messages
            .iter()
            .map(|m| json!({ "role": m.role, "content": m.content }))
            .collect();
        all["schema"] = json!({ "name": t.schema_name, "version": t.schema_version, "json": parsed(t.schema.as_ref()) });
        all["params"] = parsed(t.params.as_ref());
        all["rawText"] = json!(t.raw);
        all["parsed"] = parsed(t.parsed.as_ref());
        all["reasoningChars"] = json!(t.reasoning_chars);
        all["attempts"] = t.attempts.iter().map(|a| json!({ "callId": a.id, "attempt": a.attempt, "finishUnified": a.finish, "errorKind": a.error_kind, "latencyMs": a.latency_ms })).collect();
    }
    all
}

/// Without the fields that the native app has no use for.
fn theirs(mut of: Value) -> Value {
    let map = of.as_object_mut().unwrap();
    for name in ["scope", "scopeId", "graphVersion"] {
        map.remove(name);
    }
    for step in map
        .get_mut("steps")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        step.as_object_mut().unwrap().remove("seq");
    }
    of
}

#[test]
fn the_same_record_as_the_electron_app() {
    let seeds: u64 = std::env::var("SEEDS").map_or(4, |n| n.parse().unwrap());
    let mut count = [0; 3];
    for number in 1..=seeds {
        let dir = tempfile::tempdir().unwrap();
        let vec0 =
            Path::new(ROOT).join("../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
        let db = Db::open_or_create(dir.path(), &vec0).unwrap();
        seed(&db, &mut Random(number * 7_919));
        let mut paths = vec![
            "/a/llm-runs?limit=50".to_owned(),
            "/a/llm-runs?limit=3".into(),
        ];
        let mut own = vec![];
        for most in [50, 3] {
            own.push(
                db.llm_runs("a", most)
                    .unwrap()
                    .iter()
                    .map(run)
                    .collect::<Vec<_>>(),
            );
        }
        let mut which = vec![
            (LlmCalls::All, String::new()),
            (LlmCalls::Failed, "&failed=1".into()),
            (LlmCalls::Summary, "&target_type=summary".into()),
        ];
        for n in 0..14 {
            let id = format!("r{n}");
            let found = db.llm_run("a", &id).unwrap();
            if let Some(found) = found {
                paths.push(format!("/a/llm-runs?run_id={id}"));
                own.push(vec![run(&found)]);
            }
            which.push((LlmCalls::Run { run: id.clone() }, format!("&run_id={id}")));
            let key = "chunk:0".to_owned();
            which.push((
                LlmCalls::Step {
                    run: id.clone(),
                    key,
                },
                format!("&run_id={id}&step_key=chunk:0"),
            ));
        }
        which.extend(
            (1..=90)
                .step_by(7)
                .map(|id| (LlmCalls::One { id }, format!("&call_id={id}"))),
        );
        which.extend((0..5).map(|n| {
            (
                LlmCalls::Segment {
                    id: format!("s{n}"),
                },
                format!("&target_type=segment&target_id=s{n}"),
            )
        }));
        which.extend(["1", "2", "3", "9"].map(|l| {
            (
                LlmCalls::Speaker { label: l.into() },
                format!("&target_type=speaker&target_id={l}"),
            )
        }));
        for (which, query) in which {
            paths.push(format!("/a/llm-calls?limit=50{query}"));
            own.push(
                db.llm_calls("a", &which, false, 50, &[NOW.into()])
                    .unwrap()
                    .iter()
                    .map(call)
                    .collect(),
            );
            // The server gives whole calls only for a small choice.
            if !matches!(
                which,
                LlmCalls::All | LlmCalls::Failed | LlmCalls::Run { .. }
            ) {
                paths.push(format!("/a/llm-calls?limit=10&detail=full{query}"));
                own.push(
                    db.llm_calls("a", &which, true, 10, &[NOW.into()])
                        .unwrap()
                        .iter()
                        .map(call)
                        .collect(),
                );
            }
        }
        let answers = routes(&dir.path().join("openstyle-native.sqlite"), &paths);
        for ((path, own), answer) in paths.iter().zip(own).zip(answers) {
            assert_eq!(answer[0], 200, "{path} {answer}");
            let runs = path.contains("llm-runs");
            let all = answer[1][if runs { "runs" } else { "calls" }]
                .as_array()
                .unwrap()
                .clone();
            assert_eq!(own.len(), all.len(), "{number} {path}");
            for (own, other) in own.into_iter().zip(all) {
                count[usize::from(!runs) + usize::from(path.contains("full"))] += 1;
                assert_eq!(own, theirs(other), "{number} {path}");
            }
        }
    }
    println!("{count:?} runs, calls and whole calls");
    assert!(count.iter().all(|c| *c > 20));
}

/// The calls of the summary that is there now, and not of an older or newer try.
#[test]
fn the_calls_of_this_summary() {
    let dir = tempfile::tempdir().unwrap();
    let vec0 = Path::new(ROOT).join("../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
    let db = Db::open_or_create(dir.path(), &vec0).unwrap();
    db.conn
        .execute_batch(
            "INSERT INTO meetings (id, status) VALUES ('a', 'summarized');
        INSERT INTO meeting_summaries (meeting_id, created_at) VALUES ('a', 77);",
        )
        .unwrap();
    for (n, text) in [(1, "76"), (2, "77"), (3, "78")] {
        db.conn.execute_batch(&format!("INSERT INTO llm_runs (id, scope, scope_id, meeting_id, kind, started_by, status, graph_version, resume_count, lost_records, started_at, updated_at) VALUES ('r{n}', 'meeting', 'a', 'a', 'summarize', 'auto', 'succeeded', 1, 0, 0, {n}, 1);
            INSERT INTO llm_calls (id, run_id, scope, scope_id, step_key, node, attempt, messages_json, schema_name, schema_version, schema_json, params_json, started_at, finished_at) VALUES ({n}, 'r{n}', 'meeting', 'a', 'overview', 'summarize', 1, '[]', 'x', 1, '{{}}', '{{}}', {n}, 1);
            INSERT INTO llm_call_links (call_id, scope, scope_id, target_type, target_id, seq, outcome, applied_text, created_at) VALUES ({n}, 'meeting', 'a', 'summary', 'a', 0, 'applied', '{text}', {n});")).unwrap();
    }
    let own = db
        .llm_calls("a", &LlmCalls::Summary, false, 9, &[])
        .unwrap();
    assert_eq!(own.iter().map(|c| c.id).collect::<Vec<_>>(), [2]);
    let theirs = routes(
        &dir.path().join("openstyle-native.sqlite"),
        &["/a/llm-calls?target_type=summary".into()],
    );
    assert_eq!(theirs[0][1]["calls"][0]["id"], 2);
}

/// A name from voices that changed is marked, and one from the voices of now is not.
#[test]
fn names_of_older_voices() {
    let dir = tempfile::tempdir().unwrap();
    let vec0 = Path::new(ROOT).join("../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
    let db = Db::open_or_create(dir.path(), &vec0).unwrap();
    seed(&db, &mut Random(7_919));
    let stale = |now: &str| {
        let all = db
            .llm_calls("a", &LlmCalls::All, false, 99, &[now.into()])
            .unwrap();
        let links = all.into_iter().flat_map(|c| c.links).filter(|l| l.stale);
        links.map(|l| assert_eq!(l.target, "speaker")).count()
    };
    assert!(
        stale("old") < stale("new") && stale("old") > 0,
        "a run without a fingerprint is always old"
    );
}
