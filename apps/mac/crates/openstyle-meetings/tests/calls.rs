//! The calls to the language models, as the Electron app makes them: the profile of the model, the
//! request, and what the answer is worth (tools/electron-db/calls.mjs). All texts are made.

mod common;

use common::{Random, compare};
use openstyle_meetings::enhance::{
    formats,
    route::{self, Breaker, End, Failure, Leaf, Step},
    state::{self, Checked, Piece, Read, Saved, State, Status, Told, Voices},
    summary::Stage,
};
use openstyle_providers::{
    format::Format,
    gateway::{Answer, Halt},
    pool::{self, Member},
    profile::{Profile, Registry},
    sampling::{Stored, Task},
    structured::{self, Ask, Change, Fault, Turn},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, process::Command};

fn cases() -> Vec<Value> {
    let tool = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/electron-db/calls.mjs"
    );
    let count = std::env::var("CALLS").unwrap_or("6000".into());
    let seed = std::env::var("SEED").unwrap_or("5".into());
    let out = Command::new("node")
        .args([tool, &seed, &count])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    let text = String::from_utf8(out.stdout).unwrap();
    serde_json::from_str(text.split_once('\u{1e}').unwrap().1).unwrap()
}

fn format(case: &Value) -> Format {
    let all = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    let limits = case["limits"] == true;
    match case["step"].as_str().unwrap() {
        "correctChunk" => formats::corrections(&all(&["s1", "s2", "s1"])),
        "identifySpeakers" => {
            formats::speakers(&all(&["s1", "s2"]), &all(&["1", "2", "1"]), limits)
        }
        "suggestTags" => formats::tags(),
        "suggestTitle" => formats::title(limits),
        _ => {
            let stage = match case["stage"].as_str().unwrap() {
                "decisions" => Stage::Decisions,
                "actionItems" => Stage::ActionItems,
                "actionTiming" => Stage::ActionTiming,
                "keyPoints" => Stage::KeyPoints,
                "openQuestions" => Stage::OpenQuestions,
                _ => Stage::Overview,
            };
            formats::summary(stage, limits, 3)
        }
    }
}

/// A profile as the Electron app writes it. The two fields that nothing reads are left out.
fn shown(p: &Profile) -> Value {
    let (t, task) = (
        &p.thinking,
        match p.task {
            Task::Enhance => "meetingEnhance",
            _ => "meetingSummarize",
        },
    );
    json!({
        "taskId": task, "provider": p.provider, "modelId": p.model, "contextWindow": p.window,
        "maxOutputTokens": p.most, "structured": p.mode, "warnings": p.warnings,
        "reasoning": {
            "mode": if t.on { "bounded" } else { "off" }, "budgetTokens": t.budget,
            "countsInMaxOutput": t.counts, "boundedLevel": t.level, "force": t.force, "offValue": t.off,
        },
    })
}

fn plain(profile: &Value) -> Value {
    let mut own = profile.clone();
    let thinking = own["reasoning"].as_object_mut().unwrap();
    assert!(thinking.shift_remove("maxBudgetTokens").unwrap().is_null());
    thinking.shift_remove("control");
    own
}

fn outcome(result: &Result<Value, Box<Fault>>) -> Value {
    let fault = match result {
        Ok(object) => return json!({ "object": object }),
        Err(fault) => fault,
    };
    let change = |c| match c {
        Change::Nothing => "none",
        Change::SayWhatWasWrong => "add_validator_message",
        Change::LowerMode => "downgrade_mode",
        Change::RawCompletion => "llamacpp_completion",
    };
    let retry = fault.retry.as_ref();
    let retry = retry
        .map(|r| json!({ "change": change(r.change), "wait": wait(r.wait.as_millis() as u64) }));
    let mut all = json!({ "kind": fault.kind, "message": fault.message, "retry": retry, "runWide": fault.for_all });
    if fault.kind == "length" {
        all["where"] = json!(if fault.input { "input" } else { "output" });
        all["cut"] = json!(fault.cut);
    }
    if fault.input {
        all["prompt_tokens"] = json!(fault.tokens);
        all["context_tokens"] = json!(fault.window);
    }
    if let Some(wrong) = &fault.wrong {
        all["validator"] = json!(wrong);
    }
    all
}

/// The wait of about a second has a part of chance.
fn wait(ms: u64) -> Value {
    if (1000..1250).contains(&ms) {
        json!("a second")
    } else {
        json!(ms)
    }
}

/// The number at the start, as JavaScript reads it.
fn seconds(headers: &Value) -> Option<f64> {
    let all = headers.as_object().into_iter().flatten();
    let all: BTreeMap<String, String> = all
        .map(|(k, v)| (k.to_lowercase(), v.as_str().unwrap().into()))
        .collect();
    openstyle_providers::structured::retry_after(|name| all.get(name).cloned())
}

/// Counts what differs by its kind, so that one run shows all.
#[derive(Default)]
struct Differences(BTreeMap<String, (usize, String)>);

impl Differences {
    fn check(&mut self, what: &str, own: &Value, wanted: &Value, case: &Value) {
        if own != wanted {
            let who = format!(
                "{what} {} {}",
                case["provider"].as_str().unwrap(),
                case["mode"].as_str().unwrap()
            );
            let text = format!(
                "{} {}\n  server: {wanted:.900}\n  rust:   {own:.900}",
                case["model"],
                case["answer"]["status"],
                wanted = wanted.to_string(),
                own = own.to_string()
            );
            self.0.entry(who).or_insert((0, text)).0 += 1;
        }
    }
}

#[test]
fn the_same_calls_as_the_electron_app() {
    let cases = cases();
    let mut differences = Differences::default();
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for case in &cases {
        let text = |name: &str| case[name].as_str().unwrap();
        let (provider, id) = (text("provider"), text("model"));
        let task = match text("step") {
            "summarize" | "suggestTitle" => Task::Summarize,
            _ => Task::Enhance,
        };
        let name = id.strip_prefix(&format!("{provider}/")).unwrap_or(id);
        let registry = json!({ provider: { "models": { name: case["entry"] } } });
        let registry = match provider {
            "server" | "local-mlx-llm" => Registry::NotAsked,
            _ => Registry::Is(&registry),
        };
        let think = (case["bounded"] == true).then(|| case["budget"].as_u64().unwrap() as u32);
        let mut profile = Profile::new(task, provider, id, think, &registry);
        differences.check("profile", &shown(&profile), &plain(&case["resolved"]), case);
        if case["off"] == true {
            profile = profile.without_thinking();
        }
        let mode = serde_json::from_value(case["mode"].clone()).unwrap();
        let own = |key: &str| case["settings"][key].as_str().map(Into::into);
        let stored = Stored {
            links: own("llm_profile_links"),
            ..Stored::default()
        };
        let values = stored.resolve(task, provider, id);
        let format = format(case);
        let change = case["change"].as_str();
        let mut turns = vec![Turn::user(case["messages"][0]["content"].as_str().unwrap())];
        if change == Some("add_validator_message") {
            turns.push(structured::correction("x: bad"));
        }
        let most = (case["maxOutputTokens"].as_u64().unwrap() as u32)
            .min(profile.most.unwrap_or(u32::MAX));
        let ask = Ask {
            system: "Be brief.",
            turns: &turns,
            format: &format,
            most,
        };
        let raw = provider == "server" && change == Some("llamacpp_completion");
        let wire = text("wire");
        let wire = match provider {
            "server" | "local-mlx-llm" => wire.to_owned(),
            _ => openstyle_providers::http::wire_model(provider, id),
        };
        let request = structured::request(&profile, mode, &wire, &values, &ask, raw);
        let caught = case["caught"].as_array().unwrap();
        let tokens = structured::tokens(&request.system, &turns);
        let result = if let Some(fault) = structured::too_long(&profile, tokens, most) {
            assert!(caught.is_empty(), "{case}");
            Err(fault.into())
        } else {
            if caught.is_empty() {
                // The Electron app cannot ask this model without its thoughts: its SDK refuses the
                // word "low", and nothing is sent.
                assert_eq!(
                    (id, profile.thinking.on),
                    ("mistral/mistral-large-4", false),
                    "{case}"
                );
                assert_eq!(request.body["reasoning_effort"], "low");
                *kinds.entry("only here".into()).or_default() += 1;
                continue;
            }
            let last = &caught.last().unwrap()["body"];
            if raw {
                let template = structured::template_body(&request.body);
                differences.check("template", &template, &caught[0]["body"], case);
                let body = structured::completion_body(&request.body, "<user>Hi");
                differences.check("completion", &body, last, case);
            } else {
                differences.check("body", &request.body, last, case);
            }
            let answer = &case["answer"];
            let again = change.is_some();
            let status = answer["status"].as_u64();
            let mut record = json!(null);
            let good = answer["body"].is_object() && status == Some(200);
            let mut body = answer["body"].clone();
            if raw && good {
                let first = body.pointer("/choices/0").cloned().unwrap_or_default();
                let choice = json!({ "text": first["message"]["content"], "finish_reason": first["finish_reason"] });
                body["choices"] = json!([choice]);
                body = structured::completion_answer(body);
            }
            let heard = good
                .then(|| structured::hear(provider, mode, &wire, &body))
                .flatten();
            let result = if answer == "down" {
                Err(structured::unreachable(again).into())
            } else if let Some(heard) = &heard {
                let u = heard.usage;
                record = json!({
                    "rawText": heard.text, "thoughts": heard.thoughts, "finish": heard.finish, "finishRaw": heard.finish_raw,
                    "served": heard.served,
                    "usage": { "cacheWrite": u.cache_write, "input": u.input, "output": u.output, "reasoning": u.reasoning, "cached": u.cached },
                });
                structured::judge(&profile, mode, &wire, &ask, heard, again, raw)
            } else if status == Some(200) {
                Err(structured::unreadable(&profile, good.then_some(&body), again, raw).into())
            } else {
                let body = match &answer["body"] {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                let status = status.unwrap() as u16;
                let lower = mode.lower(provider);
                let fault = structured::refusal(
                    &profile,
                    status,
                    &body,
                    seconds(&answer["headers"]),
                    lower.is_some(),
                    again,
                );
                Err(fault.into())
            };
            let mut theirs = case["record"].clone();
            if provider == "groq" {
                // The Electron app counts some thoughts twice here, and its record of the request
                // has only three values.
                if let Some(heard) = heard.as_ref().filter(|h| h.thoughts > 0) {
                    assert!(theirs["thoughts"].as_u64() > Some(0));
                    theirs["thoughts"] = json!(heard.thoughts);
                }
                if heard.is_some() {
                    let top = theirs["params"]["topLevel"].as_object().unwrap().clone();
                    for (key, value) in top {
                        assert_eq!(request.params["topLevel"][&key], value, "{key}");
                    }
                    theirs["params"]["topLevel"] = request.params["topLevel"].clone();
                }
            }
            if heard.is_some() {
                for key in [
                    "rawText",
                    "thoughts",
                    "finish",
                    "finishRaw",
                    "served",
                    "usage",
                ] {
                    differences.check(key, &record[key], &theirs[key], case);
                }
            }
            let parsed = match &result {
                Ok(object) => object.clone(),
                Err(fault) => json!(fault.rest),
            };
            differences.check("parsed", &parsed, &theirs["parsed"], case);
            differences.check(
                "system",
                &json!(request.system),
                &theirs["instructions"],
                case,
            );
            let schema = json!([format.name, format.version, format.schema().to_string()]);
            differences.check("schema", &schema, &theirs["schema"], case);
            differences.check("requested", &json!(wire), &theirs["requested"], case);
            if heard.is_some() {
                let mut params = theirs["params"].clone();
                params["capturedFrom"] = json!("wire");
                // This app asks only when it reads the answer.
                let warnings = params["warnings"].as_array_mut().unwrap();
                warnings.retain(|w| w != "served model not reported");
                differences.check("params", &request.params, &params, case);
            }
            result
        };
        let mut wanted = case["outcome"].clone();
        if let Some(ms) = wanted["retry"]["wait"].as_f64() {
            wanted["retry"]["wait"] = wait(ms.ceil() as u64);
        }
        let own = outcome(&result);
        if text("mode") == "json_tool" && ["claude-opus-5-5", "claude-sonnet-5-5"].contains(&name) {
            // No tool can be forced here, so the format goes out in the other way. The Electron app still
            // waits for the end of a tool, and so no answer counts.
            let end = "The raw finish reason \"end_turn\" is not a known stop.";
            if wanted["message"] == end {
                *kinds.entry("only here".into()).or_default() += 1;
                continue;
            }
        }
        *kinds
            .entry(own["kind"].as_str().unwrap_or("ok").into())
            .or_default() += 1;
        differences.check("outcome", &own, &wanted, case);
    }
    println!("{} cases: {kinds:?}", cases.len());
    let all = differences
        .0
        .iter()
        .map(|(who, (n, text))| format!("{n} x {who}: {text}"));
    let all: Vec<String> = all.collect();
    assert!(all.is_empty(), "DIFFER {}\n{}", all.len(), all.join("\n"));
    assert!(kinds.len() > 12 && kinds["ok"] > cases.len() / 10);
}

/// Which local models have to go for another one.
#[test]
fn the_memory_for_local_models() {
    let mut random = Random(17);
    let (mut plans, mut budgets) = (vec![], vec![]);
    for _ in 0..8_000 {
        let all: Vec<Member> = (0..random.below(5))
            .map(|i| Member {
                id: format!("m{i}"),
                peak: 1 + random.below(20) as u64,
                used: random.below(4) as u64,
                busy: random.below(5) == 0,
                pinned: random.below(5) == 0,
            })
            .collect();
        let id = format!("m{}", 3 + random.below(4));
        let (peak, limit) = (1 + random.below(30) as u64, random.below(60) as i64 - 5);
        let own = match pool::plan(&all, &id, peak, limit) {
            Ok(gone) => json!(gone),
            Err(way) => json!(way),
        };
        let shown = all.iter().map(|m| json!({ "modelId": m.id, "peakBytes": m.peak, "lastUsedAt": m.used, "busy": m.busy, "pinned": m.pinned, "keepReady": false }));
        plans.push((
            vec![shown.collect(), json!(id), json!(peak), json!(limit)],
            own,
        ));
        let (ram, speech) = ((8 + random.below(120) as u64) << 30, random.below(2) == 0);
        let whole = openstyle_providers::js::round(pool::budget(ram, speech));
        budgets.push((vec![json!(ram), json!(speech)], json!(whole)));
    }
    compare("pool_plan", plans);
    compare("pool_budget", budgets);
}

/// One question with its answers from a list.
struct Scripted {
    case: Value,
    profile: Profile,
    calls: std::cell::RefCell<Vec<Value>>,
    leaves: std::cell::RefCell<Vec<Value>>,
    halt: std::cell::Cell<Halt>,
    stopped: std::cell::Cell<Option<&'static str>>,
    lost: std::cell::Cell<usize>,
    splits: std::cell::Cell<usize>,
}

impl Step for Scripted {
    fn node(&self) -> &str {
        "correctChunk"
    }
    fn profile(&self) -> &Profile {
        &self.profile
    }
    fn tokens(&self, members: &std::ops::Range<usize>) -> usize {
        members
            .clone()
            .map(|m| self.case["tokens"][m].as_u64().unwrap() as usize)
            .sum()
    }
    fn least(&self, input: bool) -> usize {
        let own = self.case["least_input"].as_u64().filter(|_| input);
        own.or(self.case["least"].as_u64()).unwrap() as usize
    }
    fn most(&self, members: &std::ops::Range<usize>, profile: &Profile) -> u32 {
        self.tokens(members) as u32 + if profile.thinking.on { 1000 } else { 0 }
    }
    fn fits(&self, members: &std::ops::Range<usize>, most: u32, _: &Profile) -> bool {
        (self.tokens(members) as u64 + u64::from(most)) <= self.case["window"].as_u64().unwrap()
    }
    async fn ask(
        &self,
        key: &str,
        members: &std::ops::Range<usize>,
        profile: &Profile,
        most: u32,
    ) -> Result<Answer, Box<Fault>> {
        let mut calls = self.calls.borrow_mut();
        let script = self.case["script"].as_array().unwrap();
        let f = &script[calls.len() % script.len()];
        let thinks = if profile.thinking.on {
            "bounded"
        } else {
            "off"
        };
        calls.push(json!([
            key,
            members.clone().collect::<Vec<_>>(),
            thinks,
            most
        ]));
        if f["cancels"] == true {
            self.halt.set(Halt::Cancelled);
        }
        if f["stops"] == true {
            self.stopped.set(Some("other"));
        }
        let row = (f["row"] == true).then_some((calls.len() as i64, calls.len() as i64));
        let kind = match f["kind"].as_str() {
            None => {
                return Ok(Answer {
                    value: json!(null),
                    finish_raw: "stop".into(),
                    row,
                    usage: Default::default(),
                    model: String::new(),
                });
            }
            Some("length") => "length",
            Some("reasoning_leak") => "reasoning_leak",
            Some("cancelled") => "cancelled",
            Some("schema") => "schema",
            Some("provider_auth") => "provider_auth",
            _ => "model_unavailable",
        };
        let input = f["input"] == true;
        Err(Fault {
            for_all: f["for_all"] == true,
            input,
            sent: f["sent"] == true,
            finish: f["finish"].as_str().map(|_| "length"),
            finish_raw: f["finish"].as_str().map(Into::into),
            cut: (kind == "length" && !input).then(|| "cut".into()),
            row,
            ..Fault::new(kind, f["message"].as_str().unwrap_or("a  fault"))
        }
        .into())
    }
    fn halt(&self) -> Halt {
        self.halt.get()
    }
    fn stopped(&self) -> bool {
        self.stopped.get().is_some()
    }
    fn stop(&self, kind: &'static str) {
        self.stopped.set(Some(kind));
    }
    fn lost(&self) {
        self.lost.set(self.lost.get() + 1);
    }
    fn split(&self) {
        self.splits.set(self.splits.get() + 1);
    }
    fn ended(&self, leaf: &Leaf) {
        let (state, row, failure) = match &leaf.end {
            End::Good(answer) => ("ok", answer.row.map(|r| r.0), None),
            End::Failed(failure, cut) => {
                assert_eq!(
                    cut.is_some(),
                    failure.kind == "length" && failure.message != "too long"
                );
                ("failed", None, Some(failure))
            }
            End::Cancelled(failure) => ("cancelled", None, Some(failure)),
            End::Skipped => ("skipped", None, None),
        };
        let members: Vec<usize> = leaf.members.clone().collect();
        self.leaves
            .borrow_mut()
            .push(json!([leaf.key, members, state, row, failure]));
    }
}

#[tokio::test]
async fn what_does_not_fit() {
    let mut random = Random(29);
    let mut cases = vec![];
    for _ in 0..12_000 {
        let some = |random: &mut Random, n| random.below(n) == 0;
        let tokens: Vec<usize> = (0..1 + random.below(9))
            .map(|_| 1 + random.below(300))
            .collect();
        let script: Vec<Value> = (0..1 + random.below(6))
            .map(|_| {
                let kind = *random.pick(&[None, None, Some("length"), Some("length"), Some("length"), Some("reasoning_leak"), Some("cancelled"), Some("schema"), Some("provider_auth"), Some("model_unavailable")]);
                let input = kind == Some("length") && some(&mut random, 2);
                // As in the real gateway: a fault before the request has no row.
                let sent = kind.is_none() || !matches!(kind, Some("model_unavailable")) && !some(&mut random, 4) || kind.is_some_and(|k| k == "schema" || k == "provider_auth" || k == "reasoning_leak" || k == "length" && !input);
                json!({
                    "kind": kind, "input": input, "sent": sent, "row": sent && !some(&mut random, 8),
                    "for_all": matches!(kind, Some("provider_auth" | "model_unavailable")),
                    "finish": (sent && some(&mut random, 2)).then_some("length"),
                    "message": input.then_some("too long"),
                    "cancels": some(&mut random, 12), "stops": some(&mut random, 12),
                })
            })
            .collect();
        let case = json!({
            "tokens": tokens, "script": script, "least": random.pick(&[1, 50, 200, 5000]),
            "least_input": random.pick(&[None, Some(1), Some(100)]), "window": random.pick(&[300, 1500, 100_000]),
            "cap": random.pick(&[None, Some(150), Some(4000)]), "thinks": some(&mut random, 3),
        });
        let mut profile = Profile::new(
            Task::Enhance,
            "server",
            "server/s/m",
            case["thinks"].as_bool().unwrap().then_some(1000),
            &Registry::NotAsked,
        );
        profile.most = case["cap"].as_u64().map(|c| c as u32);
        let step = Scripted {
            case: case.clone(),
            profile,
            calls: Default::default(),
            leaves: Default::default(),
            halt: Halt::No.into(),
            stopped: None.into(),
            lost: 0.into(),
            splits: 0.into(),
        };
        let leaves = route::ask(&step, "chunk:1", 0..tokens.len()).await;
        assert_eq!(leaves.len(), step.leaves.borrow().len());
        let own = json!({ "calls": step.calls.take(), "leaves": step.leaves.take(), "stopped": step.stopped.get(), "lost": step.lost.get(), "splits": step.splits.get() });
        cases.push((vec![case], own));
    }
    compare("route", cases);

    let mut cases = vec![];
    for _ in 0..4_000 {
        let units: Vec<Vec<&str>> = (0..random.below(9))
            .map(|_| {
                (0..1 + random.below(3))
                    .map(|_| {
                        *random.pick(&[
                            "ok", "schema", "schema", "schema", "schema", "length", "skipped",
                        ])
                    })
                    .collect()
            })
            .collect();
        let (mut breaker, mut stopped) = (Breaker::default(), None);
        let own: Vec<Option<String>> = units
            .iter()
            .map(|unit| {
                let leaf = |kind: &&str| Leaf {
                    key: "k".into(),
                    members: 0..1,
                    end: match *kind {
                        "ok" => End::Good(Answer {
                            value: json!(null),
                            finish_raw: String::new(),
                            row: None,
                            usage: Default::default(),
                            model: String::new(),
                        }),
                        "skipped" => End::Skipped,
                        kind => End::Failed(
                            Failure {
                                kind: kind.into(),
                                ..Failure::internal("n", None, "")
                            },
                            None,
                        ),
                    },
                };
                let leaves: Vec<Leaf> = unit.iter().map(leaf).collect();
                let now = breaker.count(&leaves);
                stopped = stopped.take().or(now);
                stopped.clone()
            })
            .collect();
        cases.push((vec![json!(units)], json!(own)));
    }
    compare("breaker", cases);

    let mut profile = Profile::new(
        Task::Enhance,
        "server",
        "server/s/m",
        None,
        &Registry::NotAsked,
    );
    let mut fits = vec![];
    for _ in 0..4_000 {
        profile.window = (random.below(9) > 0).then(|| 300 + random.below(4) as u32);
        let (input, most) = (random.below(50), random.below(50) as u32);
        let own = route::fits(&profile, input, most);
        fits.push((
            vec![json!(profile.window), json!(input), json!(most)],
            json!(own),
        ));
    }
    compare("fits", fits);
}

/// How a run ends, and the fingerprint of what it read.
#[test]
fn the_end_of_a_run() {
    const ALL: [Status; 5] = [
        Status::Ok,
        Status::Partial,
        Status::Failed,
        Status::Skipped,
        Status::Cancelled,
    ];
    let mut random = Random(41);
    let (mut folds, mut ends, mut prints) = (vec![], vec![], vec![]);
    for _ in 0..8_000 {
        let mut some = |good: usize| match random.below(good) {
            0 => *random.pick(&ALL),
            1 => Status::Skipped,
            _ => Status::Ok,
        };
        let pieces: Vec<Status> = (0..3).map(|_| some(6)).collect();
        folds.push((vec![json!(pieces)], json!(Status::of(&pieces))));
        let (voices, checked, told) = (some(6), some(6), some(6));
        let mut maybe = || random.below(12) > 0;
        let (has_voices, has_told, has_saved, clean, wrote, enhance) = (
            maybe(),
            maybe(),
            maybe(),
            maybe(),
            maybe(),
            random.below(3) > 0,
        );
        let (gone, cancelled) = (random.below(20) == 0, random.below(12) == 0);
        let own = State {
            enhance,
            pieces: pieces
                .iter()
                .map(|s| Piece {
                    status: *s,
                    units: vec![],
                })
                .enumerate()
                .collect(),
            voices: has_voices.then(|| Voices {
                status: voices,
                ..Voices::default()
            }),
            checked: has_voices.then(|| Checked {
                status: checked,
                ..Checked::default()
            }),
            told: has_told.then(|| Told {
                status: told,
                ..Told::default()
            }),
            saved: has_saved.then(|| Saved {
                gone,
                wrote,
                failures: (!clean)
                    .then(|| Failure::internal("save", None, "x"))
                    .into_iter()
                    .collect(),
                ..Saved::default()
            }),
            ..State::default()
        };
        let back: State = serde_json::from_value(json!(own)).unwrap();
        assert_eq!(back, own);
        let status = |s: Status| json!({ "status": s });
        let their = json!({
            "stages": if enhance { json!(["enhance", "summarize"]) } else { json!(["summarize"]) },
            "corrections": pieces.iter().map(|s| status(*s)).collect::<Vec<_>>(),
            "identify": has_voices.then(|| status(voices)), "verify": has_voices.then(|| status(checked)),
            "summary": has_told.then(|| status(told)),
            "saved": has_saved.then(|| json!({ "meetingGone": gone, "wroteAny": wrote, "failures": if clean { json!([]) } else { json!([1]) } })),
        });
        let end = json!({ "cancelled": cancelled, "fault": "none", "hasCheckpoint": true });
        ends.push((vec![their, end], json!(own.end(cancelled).stored())));

        let words = [
            "hi",
            "ol\u{e1} \"x\"",
            "a\\b\n\t",
            "\u{1}\u{7f}\u{8}\u{c}",
            "\u{1f44d}",
            "",
        ];
        let texts: Vec<[Option<&str>; 5]> = (0..random.below(4))
            .map(|_| {
                let mut word =
                    |maybe: bool| (!maybe || random.below(3) > 0).then(|| *random.pick(&words));
                [word(false), word(false), word(true), word(true), word(true)]
            })
            .collect();
        let read: Vec<Read> = texts
            .iter()
            .map(|t| Read {
                id: t[0].unwrap(),
                text: t[1].unwrap(),
                label: t[2],
                enhanced: t[3],
                name: t[4],
            })
            .collect();
        let shown: Vec<Value> = texts.iter().map(|t| json!({ "id": t[0], "text": t[1], "speakerLabel": t[2], "enhancedText": t[3], "speakerName": t[4] })).collect();
        for (variant, reads) in [
            ("chain", state::Reads::Chain),
            ("summarize", state::Reads::Summarize),
            ("enhance", state::Reads::Enhance),
        ] {
            let own = state::fingerprint(&read, reads);
            prints.push((vec![json!(shown), json!(variant)], json!(own)));
        }
    }
    compare("fold", folds);
    compare("run_end", ends);
    compare("input_hash", prints);
}
