//! The machines of the live connections against the classes of the Electron app, on the same random
//! events.

use openstyle_providers::{
    bias,
    stream::{Protocol, Setup, Step, address},
};
use serde_json::{Value, json};
use std::{collections::HashMap, process::Command};

fn bytes(hex: &str) -> Vec<u8> {
    let byte = |i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
    (0..hex.len()).step_by(2).map(byte).collect()
}

/// The JSON of a message is compared as values, and not as text.
fn told(steps: Vec<Step>) -> Vec<Value> {
    let step = |step| match step {
        Step::Text(text) => {
            let value = serde_json::from_str(&text).unwrap_or(json!(text));
            Some(json!(["text", value]))
        }
        Step::Bytes(bytes) => {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            Some(json!(["bytes", hex]))
        }
        Step::Ready => None,
        Step::Partial(text) => Some(json!(["partial", text])),
        Step::Final(text) => Some(json!(["final", text])),
        Step::Fault(text) => Some(json!(["fault", text])),
    };
    steps.into_iter().filter_map(step).collect()
}

fn expected(trace: &Value) -> Vec<Value> {
    let item = |item: &Value| match item[0].as_str().unwrap() {
        "text" => {
            let text = item[1].as_str().unwrap();
            json!(["text", serde_json::from_str(text).unwrap_or(json!(text))])
        }
        _ => item.clone(),
    };
    trace.as_array().unwrap().iter().map(item).collect()
}

#[test]
fn the_same_messages_as_the_electron_app() {
    let tool = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/electron-db/stream.mjs"
    );
    let out = Command::new("node").arg(tool).output().unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    let text = String::from_utf8(out.stdout).unwrap();
    let runs: Vec<Value> = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for run in &runs {
        let provider = run["provider"].as_str().unwrap();
        let id = run["model"].as_str().unwrap();
        let list = |key: &str| -> Vec<String> { serde_json::from_value(run[key].clone()).unwrap() };
        let (languages, terms) = (list("languages"), list("terms"));
        let hint = bias::hint(provider, id, &terms, true, run["notes"].as_str());
        let setup = Setup {
            provider,
            model: id.split_once('/').map_or(id, |(_, m)| m),
            key: "k",
            languages: &languages,
            translate: run["translate"] == true,
            hint: hint.as_ref(),
            context: run["context"].as_str(),
        };
        let place = match provider {
            "deepgram" => "wss://api.deepgram.com/v1/listen",
            "elevenlabs" => "wss://api.elevenlabs.io/v1/speech-to-text/realtime",
            "soniox" => "wss://stt-rt.soniox.com/transcribe-websocket",
            _ => "wss://api.openai.com/v1/realtime",
        };
        let sorted = |url: &reqwest::Url| {
            let mut all: Vec<_> = url.query_pairs().into_owned().collect();
            all.retain(|(key, _)| key != "token");
            all.sort();
            (
                url.host_str().map(str::to_owned),
                url.path().to_owned(),
                all,
            )
        };
        let theirs = reqwest::Url::parse(run["url"].as_str().unwrap()).unwrap();
        assert_eq!(sorted(&address(place, &setup)), sorted(&theirs), "{run:#}");

        let mut own = Protocol::new(&setup).unwrap();
        for (i, step) in run["steps"].as_array().unwrap().iter().enumerate() {
            let value = &step[1];
            let steps = match step[0].as_str().unwrap() {
                "open" => {
                    let mut steps = own.opened();
                    if provider == "openai" {
                        steps.extend(own.message(r#"{"type":"session.created"}"#));
                    }
                    assert!(steps.contains(&Step::Ready));
                    for pcm in value["sound"].as_array().unwrap() {
                        steps.extend(own.audio(&bytes(pcm.as_str().unwrap())));
                    }
                    if value["committed"] == true {
                        steps.extend(own.commit());
                    }
                    steps
                }
                "sound" => own.audio(&bytes(value.as_str().unwrap())),
                "commit" => own.commit(),
                "tick" => own.tick(),
                "late" => vec![Step::Final(own.rest().unwrap_or_default())],
                _ => own.message(value.as_str().unwrap()),
            };
            let (found, expected) = (told(steps), expected(&step[2]));
            assert_eq!(found, expected, "step {i} of {run:#}");
            for item in expected {
                let kind = format!("{provider} {}", item[0].as_str().unwrap());
                *seen.entry(kind).or_default() += 1;
            }
        }
    }
    println!("{seen:?}");
    for provider in ["deepgram", "elevenlabs", "soniox", "openai"] {
        for kind in ["text", "partial", "final"] {
            let count = seen.get(&format!("{provider} {kind}")).copied();
            assert!(
                count.unwrap_or_default() > 100,
                "{provider} {kind}: {count:?}"
            );
        }
    }
}
