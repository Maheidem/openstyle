//! The calls to the language models, as the Electron app makes them: the profile of the model, the
//! request, and what the answer is worth (tools/electron-db/calls.mjs). All texts are made.

mod common;

use common::{Random, compare};
use openstyle_meetings::enhance::{formats, summary::Stage};
use openstyle_providers::{
    format::Format,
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
        budgets.push((
            vec![json!(ram), json!(speech)],
            json!(pool::budget(ram, speech)),
        ));
    }
    compare("pool_plan", plans);
    compare("pool_budget", budgets);
}
