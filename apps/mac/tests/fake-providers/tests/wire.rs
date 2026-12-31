//! The requests that really leave this app, against those of the Electron app: all fields, the key,
//! and the name and type of the file (tools/electron-db/wire.mjs).

mod common;

use common::Fake;
use openstyle_providers::{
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
        let request = Request {
            provider,
            model,
            endpoint: endpoint(provider, model, &fake),
            audio: &audio,
            language: text("language"),
            prompt: text("prompt"),
            mode: "clean",
            keep: None,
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
