//! The records of the language models, written by Rust and by the recorder of the Electron app. All data is
//! fictional.

use openstyle_db::{
    Db,
    runs::{Call, End, Fault, Link, NewRun, Usage},
};
use rusqlite::types::ValueRef;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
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
    fn pick<'t, T: ?Sized>(&mut self, from: &[&'t T]) -> &'t T {
        from[self.below(from.len())]
    }
    fn some<T>(&mut self, value: T) -> Option<T> {
        (self.below(3) > 0).then_some(value)
    }
}

fn open(folder: &Path) -> Db {
    std::fs::create_dir_all(folder).unwrap();
    let vec0 = Path::new(ROOT).join("../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
    let db = Db::open_or_create(folder, &vec0).unwrap();
    let sql = "INSERT INTO meetings (id, status) VALUES ('a', 'transcribed'), ('b', 'transcribed')";
    db.conn.execute(sql, []).unwrap();
    db
}

fn recorder(file: &PathBuf, calls: &[Value]) -> Vec<Value> {
    let mut child = Command::new("node")
        .arg(Path::new(ROOT).join("tools/electron-db/runs.mjs"))
        .arg(file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("node");
    let lines: String = calls.iter().map(|c| format!("{c}\n")).collect();
    let mut stdin = child.stdin.take().unwrap();
    let write = std::thread::spawn(move || stdin.write_all(lines.as_bytes()));
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "run pnpm install first");
    write.join().unwrap().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    let answers = out.lines().filter_map(|l| l.strip_prefix('\u{1e}'));
    let answers: Vec<Value> = answers.map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(answers.len(), calls.len());
    answers
}

/// All rows of all tables. JSON counts by its value, and of a time only whether it is there.
fn rows(db: &Db) -> Vec<Value> {
    let mut all = vec![];
    for (table, order) in [
        ("llm_runs", "id"),
        ("llm_run_steps", "run_id, seq"),
        ("llm_calls", "id"),
        ("llm_call_links", "id"),
        ("llm_checkpoints", "thread_id"),
        ("llm_checkpoint_writes", "thread_id"),
    ] {
        let mut query = db
            .conn
            .prepare(&format!("SELECT * FROM {table} ORDER BY {order}"))
            .unwrap();
        let names: Vec<String> = query.column_names().map(Into::into).collect();
        let found = query.query_map([], |r| {
            let cell = |(i, name): (usize, &String)| {
                let value = match r.get_ref(i).unwrap() {
                    ValueRef::Integer(n) if n > 1_000_000_000_000 => json!("now"),
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Text(t) => {
                        let text = std::str::from_utf8(t).unwrap();
                        let json = name
                            .ends_with("_json")
                            .then(|| serde_json::from_str(text).ok());
                        json.flatten().unwrap_or(json!(text))
                    }
                    _ => Value::Null,
                };
                (name.clone(), value)
            };
            Ok(json!([
                table,
                Value::Object(names.iter().enumerate().map(cell).collect())
            ]))
        });
        all.extend(found.unwrap().map(Result::unwrap));
    }
    all
}

fn fault(random: &mut Random) -> Option<Fault> {
    random.some(Fault {
        kind: "length".into(),
        detail: "cut at the limit — é".into(),
    })
}

#[test]
fn the_same_rows_as_the_electron_app() {
    let folder = tempfile::tempdir().unwrap();
    let (ours, theirs) = (folder.path().join("ours"), folder.path().join("theirs"));
    let mut db = open(&ours);
    drop(open(&theirs));
    let mut random = Random(7);
    let (mut calls, mut answers) = (vec![], vec![]);
    // More than the longest text, in the units of JavaScript.
    let huge = format!("👍{}{}", "é".repeat(499_990), "x".repeat(40));
    let keys = [
        "prepare",
        "chunk:1",
        "chunk:1/0",
        "chunk:1/1",
        "chunk:11",
        "decisions",
    ];
    let mut last_call = 0;
    for n in 0..1_500i64 {
        let run = format!("r{}", random.below(12));
        let key = random.pick(&keys);
        let scope = if random.below(3) == 0 {
            "folder"
        } else {
            "meeting"
        };
        let mut add = |call: Value, answer: Value| {
            calls.push(call);
            answers.push(answer);
        };
        match random.below(16) {
            0 | 1 => {
                // "gone" is no meeting. A run that is there already is a fault.
                let (id, scope_id) = (format!("r{}", n % 40), random.pick(&["a", "b", "gone"]));
                let new = NewRun {
                    id: id.clone(),
                    scope: scope.into(),
                    scope_id: scope_id.into(),
                    kind: random.pick(&["enhance", "summarize"]).into(),
                    started_by: "button".into(),
                    graph_version: 11,
                    started_at: n,
                };
                let own = match db.start_run(&new) {
                    Ok(true) => "ok",
                    Ok(false) => "no_scope",
                    Err(_) => "error",
                };
                add(
                    json!(["startRun", { "id": id, "scope": scope, "scopeId": scope_id, "kind": new.kind, "startedBy": "button", "graphVersion": 11, "startedAt": n }]),
                    json!(own),
                );
            }
            2 => {
                let status = random.pick(&["succeeded", "interrupted", "interrupted", "failed"]);
                let end = End {
                    status: status.into(),
                    error: fault(&mut random),
                    result: random.some(json!({ "ok": [1, null] })),
                    lost: 2,
                    at: n,
                };
                db.finish_run(&run, &end).unwrap();
                add(
                    json!(["finishRun", run, status, { "errorKind": end.error.as_ref().map(|e| &e.kind), "errorDetail": end.error.as_ref().map(|e| &e.detail), "result": end.result, "lostRecords": 2, "finishedAt": n }]),
                    Value::Null,
                );
            }
            3 => {
                db.set_input_hash(&run, "abc").unwrap();
                add(json!(["setInputHash", run, "abc"]), Value::Null);
            }
            4 => {
                db.resume_run(&run).unwrap();
                add(json!(["markResumed", run]), Value::Null);
            }
            5 | 6 => {
                // Without its run, the step is a fault, and only the log of the other app says so.
                let _ = db.start_step(&run, key, "node");
                add(
                    json!(["startStep", run, { "key": key, "node": "node" }]),
                    Value::Null,
                );
            }
            7 => {
                db.start_attempt(&run, key).unwrap();
                add(
                    json!(["startAttempt", { "runId": run, "stepKey": key }]),
                    Value::Null,
                );
            }
            8 => {
                let error = fault(&mut random);
                db.finish_step(&run, key, "failed", error.as_ref()).unwrap();
                add(
                    json!([
                        "finishStep",
                        run,
                        key,
                        "failed",
                        error.map(|e| json!({ "kind": e.kind, "detail": e.detail }))
                    ]),
                    Value::Null,
                );
            }
            9..=11 => {
                let text = if random.below(60) == 0 {
                    huge.clone()
                } else {
                    "{\"a\": 1}".into()
                };
                let usage = Usage {
                    input: random.some(5),
                    output: random.some(6),
                    reasoning: None,
                    cached: random.some(0),
                    cache_write: random.some(9),
                };
                let messages = json!([{ "role": "system", "content": "be brief" }, { "role": "user", "content": text }]);
                let params = json!({ "topLevel": { "Authorization": "Bearer x", "nested": [{ "api_key": "k", "API-Key": 5, "key": "stays" }] }, "extraBody": { "apiKey": null } });
                let long = random.below(40) == 0;
                let parsed =
                    random.some(json!({ "a": if long { huge.clone() } else { "b".into() } }));
                let error = (random.below(3) == 0).then(|| Fault {
                    kind: "schema".into(),
                    detail: text.clone(),
                });
                let call = Call {
                    run: run.clone(),
                    step: key.into(),
                    node: "node".into(),
                    retry_reason: random.some("schema".into()),
                    provider: random.some("server".into()),
                    requested: random.some("m".into()),
                    served: random.some("m-1".into()),
                    messages,
                    schema: ("name".into(), 3, json!({ "type": "object" })),
                    params: params.clone(),
                    raw: random.some(text.clone()),
                    parsed,
                    reasoning_chars: random.some(0),
                    finish: random.some("stop".into()),
                    finish_raw: random.some("end_turn".into()),
                    usage,
                    queued_ms: Some(1),
                    latency_ms: random.some(20),
                    error,
                    started_at: n,
                    finished_at: n + 5,
                };
                let own = db.add_call(&call).unwrap();
                if let Some((id, _)) = own {
                    last_call = id;
                }
                let their = json!({
                    "runId": run, "unitKey": key, "node": "node", "retryReason": call.retry_reason, "provider": call.provider,
                    "modelRequested": call.requested, "modelServed": call.served, "instructions": "be brief",
                    "messages": [{ "role": "user", "content": text }],
                    "schema": { "name": "name", "version": 3, "json": { "type": "object" } }, "params": params,
                    "rawText": call.raw, "parsed": call.parsed, "reasoningChars": call.reasoning_chars,
                    "finishUnified": call.finish, "finishRaw": call.finish_raw,
                    "usage": { "input": usage.input, "output": usage.output, "reasoning": null, "cached": usage.cached, "cacheWrite": usage.cache_write },
                    "queuedMs": 1, "latencyMs": call.latency_ms, "errorKind": call.error.as_ref().map(|e| &e.kind),
                    "errorDetail": call.error.as_ref().map(|e| &e.detail), "startedAt": n, "finishedAt": n + 5,
                });
                add(
                    json!(["recordCall", their]),
                    own.map_or(
                        Value::Null,
                        |(id, attempt)| json!({ "id": id, "attempt": attempt }),
                    ),
                );
            }
            12 => {
                let done = db.finished_call(&run, key).unwrap();
                let own = done.map(|d| {
                    json!([
                        d.id,
                        d.attempt,
                        d.parsed,
                        d.finish_raw,
                        d.usage.input,
                        d.usage.cached,
                        d.requested,
                        d.served
                    ])
                });
                add(json!(["finishedCall", run, key]), json!(own));
            }
            13 => {
                let link = Link {
                    target: "segment".into(),
                    target_id: random.pick(&["s1", "s2"]).into(),
                    seq: random.below(2) as i64,
                    applied: random.below(2) == 0,
                    reason: random.some("unchanged".into()),
                    text: random.some("new".into()),
                    verdict: random.some(json!({ "v": 1 })),
                };
                let call = last_call + random.below(2) as i64; // perhaps one that is not there
                let tx = db.conn.transaction().unwrap();
                Db::link_call(&tx, call, &link).unwrap();
                tx.commit().unwrap();
                add(
                    json!(["linkCall", call, [{ "targetType": "segment", "targetId": link.target_id, "seq": link.seq, "outcome": if link.applied { "applied" } else { "dropped" }, "reason": link.reason, "appliedText": link.text, "verdict": link.verdict }]]),
                    Value::Null,
                );
            }
            14 => {
                let error = fault(&mut random);
                db.close_steps(&run, "cancelled", error.as_ref()).unwrap();
                add(
                    json!([
                        "closeOpenSteps",
                        run,
                        "cancelled",
                        error.map(|e| json!({ "kind": e.kind, "detail": e.detail }))
                    ]),
                    Value::Null,
                );
            }
            _ if random.below(3) == 0 => {
                let (interrupted, failed) = db.recover_runs().unwrap();
                add(
                    json!(["sweepOrphans"]),
                    json!({ "interrupted": interrupted, "failed": failed }),
                );
            }
            _ => {
                let all = db.resumable_runs(2).unwrap();
                let own: Vec<Value> = all.iter().map(|r| json!({ "id": r.id, "scope": r.scope, "scopeId": r.scope_id, "kind": r.kind, "startedBy": r.started_by, "status": r.status, "graphVersion": r.graph_version, "inputHash": r.input_hash, "resumeCount": r.resume_count, "errorKind": null, "errorDetail": null })).collect();
                add(json!(["listAutoResumable", 2]), json!(own));
            }
        }
    }
    let mut found = recorder(&theirs.join(openstyle_db::FILE), &calls);
    for (call, answer) in calls.iter().zip(&mut found) {
        if call[0] == "finishedCall" && !answer.is_null() {
            let a = answer.take();
            *answer = json!([
                a["callId"],
                a["attempt"],
                a["parsed"],
                a["rawFinishReason"],
                a["usage"]["input"],
                a["usage"]["cached"],
                a["modelRequested"],
                a["modelServed"]
            ]);
        }
    }
    for ((call, own), their) in calls.iter().zip(&answers).zip(&found) {
        assert!(
            own == their,
            "{:.300}\n  server: {their:.300}\n  rust:   {own:.300}",
            call.to_string()
        );
    }
    let (own, their) = (rows(&db), rows(&open_again(&theirs)));
    for (a, b) in own.iter().zip(&their) {
        assert!(
            a == b,
            "server: {:.600}\nrust:   {:.600}",
            b.to_string(),
            a.to_string()
        );
    }
    assert_eq!(own.len(), their.len());
    let count = |table: &str| own.iter().filter(|r| r[0] == table).count();
    println!(
        "{} runs, {} steps, {} calls, {} links",
        count("llm_runs"),
        count("llm_run_steps"),
        count("llm_calls"),
        count("llm_call_links")
    );
    assert!(
        count("llm_calls") > 100 && count("llm_call_links") > 20 && count("llm_run_steps") > 30
    );
    let done = calls
        .iter()
        .zip(&answers)
        .filter(|(c, a)| c[0] == "finishedCall" && !a.is_null());
    assert!(done.count() > 5);
}

fn open_again(folder: &Path) -> Db {
    let vec0 = Path::new(ROOT).join("../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
    Db::open_or_create(folder, &vec0).unwrap()
}

/// JavaScript cuts a letter of two halves in the middle. Here it goes away as a whole.
#[test]
fn a_text_that_is_too_long() {
    let folder = tempfile::tempdir().unwrap();
    let mut db = open(folder.path());
    let run = NewRun {
        id: "r".into(),
        scope: "meeting".into(),
        scope_id: "a".into(),
        kind: "enhance".into(),
        started_by: "auto".into(),
        graph_version: 1,
        started_at: 1,
    };
    db.start_run(&run).unwrap();
    for (text, wanted) in [
        (format!("{}👍xy", "é".repeat(499_999)), Some(499_999)),
        (format!("{}👍", "é".repeat(499_998)), None),
    ] {
        let call = Call {
            run: "r".into(),
            raw: Some(text.clone()),
            ..Call::default()
        };
        let (id, _) = db.add_call(&call).unwrap().unwrap();
        let sql = "SELECT raw_text FROM llm_calls WHERE id = ?1";
        let stored: String = db.conn.query_row(sql, [id], |r| r.get(0)).unwrap();
        let cut = wanted.map(|n| {
            format!(
                "{}
[cut: 3 characters]",
                "é".repeat(n)
            )
        });
        assert!(stored == cut.unwrap_or(text));
    }
}

/// Only a run with a checkpoint can go on after the app stopped.
#[test]
fn runs_after_a_crash() {
    let folder = tempfile::tempdir().unwrap();
    let mut db = open(folder.path());
    let new = |id: &str, kind: &str| NewRun {
        id: id.into(),
        scope: "meeting".into(),
        scope_id: "a".into(),
        kind: kind.into(),
        started_by: "auto".into(),
        graph_version: 1,
        started_at: 1,
    };
    for (id, kind) in [("with", "enhance"), ("without", "summarize")] {
        assert!(db.start_run(&new(id, kind)).unwrap());
        db.start_step(id, "prepare", "prepare").unwrap();
    }
    let sql = "INSERT INTO llm_checkpoints (thread_id, checkpoint_ns, checkpoint_id) VALUES ('with', '', '1')";
    db.conn.execute(sql, []).unwrap();
    assert_eq!(db.recover_runs().unwrap(), (1, 1));
    let state = |db: &Db, id: &str| db.run(id).unwrap().unwrap();
    assert_eq!(state(&db, "with").status, "interrupted");
    let failed = state(&db, "without");
    assert_eq!(
        (&*failed.status, &*failed.error.unwrap().kind),
        ("failed", "interrupted_before_checkpoint")
    );
    let steps =
        "SELECT group_concat(status) FROM (SELECT status FROM llm_run_steps ORDER BY run_id)";
    let steps: String = db.conn.query_row(steps, [], |r| r.get(0)).unwrap();
    assert_eq!(steps, "interrupted,failed");
    let ids: Vec<String> = db
        .resumable_runs(3)
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, ["with"]);
    // A new run of the same kind takes its place, and the checkpoint goes with it.
    assert!(db.has_checkpoint("with").unwrap());
    assert!(db.start_run(&new("next", "enhance")).unwrap());
    assert!(!db.has_checkpoint("with").unwrap());
    assert_eq!(state(&db, "with").status, "cancelled");
    assert_eq!(db.recover_runs().unwrap(), (0, 1));
}

/// A server can send the key back in its refusal, and a setting can hold one.
#[test]
fn no_secret_in_a_record() {
    let folder = tempfile::tempdir().unwrap();
    let mut db = open(folder.path());
    let run = NewRun {
        id: "r".into(),
        scope: "meeting".into(),
        scope_id: "a".into(),
        kind: "enhance".into(),
        started_by: "button".into(),
        graph_version: 1,
        started_at: 1,
    };
    db.start_run(&run).unwrap();
    db.start_step("r", "chunk:0", "correctChunk").unwrap();
    db.start_attempt("r", "chunk:0").unwrap();
    let secret = "Zq9-hidden_77";
    let fault = Fault {
        kind: "provider_auth".into(),
        detail: format!(
            r#"no: x-api-key: {secret} {{"token":"{secret}"}} https://a.io?authorization={secret}"#
        ),
    };
    let params = json!({ "x-api-key": secret, "headers": [{ "X-Goog-Api-Key": secret, "accessToken": secret, "Authorization": secret }],
        "url": format!("https://a.io?token={secret}"), "max_tokens": 5,
        "dropped": [{ "name": "password", "value": secret, "reason": "denylist" }, "topK", format!("sk-{secret}")], "unknown": { "deep": [format!("sk-{secret}")] }, format!("sk-{secret}"): 1 });
    let call = Call {
        run: "r".into(),
        step: "chunk:0".into(),
        node: "correctChunk".into(),
        retry_reason: None,
        provider: None,
        requested: None,
        served: None,
        messages: json!([{ "role": "user", "content": format!("Hi. Authorization: Bearer {secret}"), "x": [[[[[[[[[[[[[[{ "api_key": secret, "deep": "stays" }]]]]]]]]]]]]]] }]),
        schema: (
            "name".into(),
            1,
            json!({ "type": "object", "default": { "token": secret } }),
        ),
        params,
        raw: Some(format!(
            r#"{{"text": "use Bearer {secret}", "deep": {{"api_key": "{secret}"}}}}"#
        )),
        parsed: Some(
            json!({ "text": format!("use Bearer {secret}"), "deep": [{ "password": secret }] }),
        ),
        reasoning_chars: None,
        finish: None,
        finish_raw: Some("stop".into()),
        usage: Usage::default(),
        queued_ms: None,
        latency_ms: None,
        error: None,
        started_at: 1,
        finished_at: 2,
    };
    db.add_call(&call).unwrap().unwrap();
    // A run that goes on asks this question again. It does not write the mark into the transcript.
    assert!(db.finished_call("r", "chunk:0").unwrap().is_none());
    let text = Call {
        raw: Some(format!("no JSON, api_key={secret}")),
        requested: Some(format!("sk-{secret}")),
        served: Some(format!("sk-{secret}")),
        finish_raw: Some(format!("sk-{secret}")),
        error: Some(fault.clone()),
        ..call.clone()
    };
    db.add_call(&text).unwrap().unwrap();
    let plain = Call {
        raw: Some("{ \"text\":  \"all good\" }".into()),
        parsed: Some(json!({ "text": "all good" })),
        ..call
    };
    db.add_call(&plain).unwrap().unwrap();
    let done = db.finished_call("r", "chunk:0").unwrap().unwrap();
    assert_eq!(done.parsed, json!({ "text": "all good" }));
    let sql = "SELECT raw_text, messages_json, schema_json, parsed_json, params_json FROM llm_calls ORDER BY id";
    let mut all = db.conn.prepare(sql).unwrap();
    let texts = all.query_map([], |r| {
        (0..5).map(|i| r.get(i)).collect::<Result<Vec<String>, _>>()
    });
    let texts: Vec<Vec<String>> = texts.unwrap().map(Result::unwrap).collect();
    assert_eq!(
        texts[2][0], "{ \"text\":  \"all good\" }",
        "letter by letter"
    );
    for json in texts[0].iter().chain(&texts[1][1..]).chain(&texts[2]) {
        serde_json::from_str::<Value>(json).expect("it is still JSON");
    }
    drop(all);
    db.finish_step("r", "chunk:0", "failed", Some(&fault))
        .unwrap();
    db.start_step("r", "summary", "summarize").unwrap();
    db.close_steps("r", "failed", Some(&fault)).unwrap();
    let end = End {
        status: "failed".into(),
        error: Some(fault),
        result: Some(
            json!({ "note": format!("token={secret}"), "x": { "Authorization": secret } }),
        ),
        lost: 0,
        at: 3,
    };
    db.finish_run("r", &end).unwrap();
    let all = json!(rows(&db)).to_string();
    assert!(!all.contains("hidden"), "{all}");
    assert!(all.contains("stays"), "nothing is cut");
    assert!(
        all.matches("[key]").count() >= 12 && all.contains("max_tokens"),
        "{all}"
    );
}
