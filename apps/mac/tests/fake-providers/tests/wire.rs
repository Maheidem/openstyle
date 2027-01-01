//! The requests that really leave this app, against those of the Electron app: all fields, the key,
//! and the name and type of the file (tools/electron-db/wire.mjs).

mod common;

use common::Fake;
use openstyle_providers::{
    bias::{self, Hint},
    cleanup::{Cleanup, Model, Settings},
    http::{Endpoint, Http, server_base},
    local::Programs,
    sampling::Stored,
    speech::{Request, Speech},
};
use serde_json::{Value, json};
use std::{process::Command, time::Duration};

fn electron() -> Value {
    let tool = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/electron-db/wire.mjs"
    );
    let out = Command::new("node").arg(tool).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    serde_json::from_str(text.lines().last().unwrap()).unwrap()
}

/// The keys of the rows in wire.mjs.
fn endpoint(provider: &str, model: &str, fake: &Fake) -> Option<Endpoint> {
    let key = match provider {
        "openrouter" => Some("k-router".into()),
        "server" => model.contains("srv_1").then(|| "k-own".into()),
        other => Some(format!("k-{other}")),
    };
    let base = server_base(&fake.url);
    Some(Endpoint { base, key })
}

#[tokio::test]
async fn speech_requests_on_the_wire() {
    let fake = Fake::start();
    let speech = Speech::new(Http::new(Duration::ZERO), Programs::default());
    let mut audio = b"RIFF....WAVEfmt ".to_vec();
    audio.resize(100, 0);
    let electron = electron();
    for (i, call) in electron["speech"].as_array().unwrap().iter().enumerate() {
        let text = |name: &str| call[name].as_str();
        let (provider, model) = (text("provider").unwrap(), text("model").unwrap());
        let hint = text("prompt").map(|p| Hint::Prompt(p.into()));
        let request = Request {
            provider,
            model,
            endpoint: endpoint(provider, model, &fake),
            audio: &audio,
            language: text("language"),
            primary: None,
            hint: hint.as_ref(),
            context: None,
            mode: "clean",
            keep: None,
            words: false,
        };
        speech.transcribe(&request).await.unwrap();
        let seen = &fake.seen()[i];
        let fields = call["body"].as_array().unwrap().iter();
        let fields: serde_json::Map<_, _> = fields
            .map(|f| (f[0].as_str().unwrap().to_owned(), f[1].clone()))
            .collect();
        assert_eq!(seen["body"], Value::Object(fields), "{provider} {model}");
        assert_eq!(seen["key"], call["key"], "{provider} {model}");
    }
}

/// Where each provider wants the system text and the text of the person.
fn places(provider: &str, id: &str) -> [&'static str; 2] {
    match provider {
        "anthropic" => ["/system/0/text", "/messages/0/content/0/text"],
        "google" if id.starts_with("gemma-") => {
            ["/contents/0/parts/0/text", "/contents/0/parts/1/text"]
        }
        "google" => [
            "/systemInstruction/parts/0/text",
            "/contents/0/parts/0/text",
        ],
        "mistral" => ["/messages/0/content", "/messages/1/content/0/text"],
        _ => ["/messages/0/content", "/messages/1/content"],
    }
}

#[tokio::test]
async fn cleanup_requests_on_the_wire() {
    let fake = Fake::start();
    let cleanup = Cleanup::new(Http::new(Duration::ZERO), Programs::default());
    let electron = electron();
    for (i, call) in electron["cleanup"].as_array().unwrap().iter().enumerate() {
        let text = |name: &str| call[name].as_str().unwrap();
        let (provider, id) = (text("provider"), text("model"));
        let model = Model {
            provider: provider.into(),
            id: id.into(),
            endpoint: endpoint(provider, id, &fake),
            keep: None,
            sampling: Stored {
                legacy: call["sampling"].as_str().map(Into::into),
                ..Stored::default()
            }
            .sampling(provider, id),
        };
        let settings = Settings::default();
        let cleaned = cleanup
            .clean("hi", &[], None, &settings, Some(&model))
            .await;
        assert!(cleaned.used_model, "{cleaned:?}");
        let mut seen = fake.seen()[i].clone();
        assert_eq!(
            seen["key"], call["key"],
            "{id}: the word \"local\" when there is no key"
        );
        assert_eq!(seen["version"], call["version"], "{id}");
        // The prompts have their own comparison.
        for (place, word) in places(provider, id).into_iter().zip(["SYSTEM", "USER"]) {
            let own = seen["body"].pointer_mut(place).unwrap();
            // Gemma has no place for a system text, so it stands before the other.
            let gemma = id.starts_with("gemma-") && word == "SYSTEM";
            assert_eq!(own.as_str().unwrap().ends_with("\n\n"), gemma, "{id}");
            *own = json!(if gemma { "SYSTEM\n\n" } else { word });
        }
        let mut expected = call["body"].clone();
        if id == "groq/qwen/qwen3-32b" {
            expected["reasoning_effort"] = json!("low"); // see openstyle-providers/tests/wire.rs
        }
        assert_eq!(seen["body"], expected, "{id}");
    }
}

/// Deepgram and ElevenLabs, with a file.
#[tokio::test]
async fn file_requests_on_the_wire() {
    let fake = Fake::start();
    let speech = Speech::new(Http::new(Duration::ZERO), Programs::default());
    let mut audio = b"RIFF....WAVEfmt ".to_vec();
    audio.resize(100, 0);
    let electron = electron();
    let calls = electron["files"].as_array().unwrap();
    assert_eq!(calls.len(), 20);
    for (i, call) in calls.iter().enumerate() {
        let (provider, model) = (
            call["provider"].as_str().unwrap(),
            call["model"].as_str().unwrap(),
        );
        let terms: Vec<String> = serde_json::from_value(call["terms"].clone()).unwrap();
        let hint = bias::hint(provider, model, &terms, false, None);
        let request = Request {
            provider,
            model,
            endpoint: endpoint(provider, model, &fake),
            audio: &audio,
            language: call["language"].as_str(),
            primary: None,
            hint: hint.as_ref(),
            context: None,
            mode: "clean",
            keep: None,
            words: false,
        };
        let heard = speech.transcribe(&request).await.unwrap();
        assert!(heard.text.contains("tomorrow at nine am"), "{heard:?}");
        let seen = &fake.seen()[i];
        let mut key = call["key"].clone();
        if provider == "deepgram" {
            assert_eq!(key, "Token k-deepgram");
            let url = call["url"].as_str().unwrap();
            let sorted = |url: &str| {
                let mut all: Vec<_> = url
                    .split_once('?')
                    .unwrap()
                    .1
                    .split('&')
                    .map(str::to_owned)
                    .collect();
                all.sort();
                all
            };
            assert_eq!(
                sorted(seen["path"].as_str().unwrap()),
                sorted(url),
                "{call}"
            );
            assert_eq!(seen["body"], call["body"], "{call}");
        } else {
            key = json!("k-elevenlabs");
            let mut fields = serde_json::Map::new();
            for field in call["body"].as_array().unwrap() {
                let old = fields.remove(field[0].as_str().unwrap());
                let value = match old {
                    None => field[1].clone(),
                    Some(Value::Array(mut all)) => {
                        all.push(field[1].clone());
                        all.into()
                    }
                    Some(one) => json!([one, field[1]]),
                };
                fields.insert(field[0].as_str().unwrap().into(), value);
            }
            assert_eq!(seen["body"], Value::Object(fields), "{call}");
        }
        assert_eq!(seen["key"], key, "{call}");
    }
}
