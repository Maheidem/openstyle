//! The requests on the wire: the same address, key and body as the Electron app sends
//! (tools/electron-db/wire.mjs catches them before they leave its process).

use openstyle_providers::{
    http::{self, chat_body, chat_path, cloud, server_base, speech_fields, wire_model},
    prompts::Prompt,
    sampling::Stored,
};
use serde_json::{Value, json};
use std::process::Command;

fn caught() -> Value {
    let tool = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/electron-db/wire.mjs"
    );
    let out = Command::new("node").arg(tool).output().unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    let text = String::from_utf8(out.stdout).unwrap();
    serde_json::from_str(text.lines().last().unwrap()).unwrap()
}

/// The base address: as in the rows that wire.mjs puts in the database.
fn base(provider: &str, model: &str) -> String {
    match http::server_model(model) {
        Some(("srv_1", _)) if provider == "server" => server_base("http://127.0.0.1:9/"),
        Some(_) if provider == "server" => server_base("http://127.0.0.1:9/v1"),
        _ => cloud(provider).unwrap().into(),
    }
}

#[test]
fn requests_are_those_of_the_electron_app() {
    let caught = caught();
    let (speech, cleanup) = (&caught["speech"], &caught["cleanup"]);
    assert_eq!(
        (
            speech.as_array().unwrap().len(),
            cleanup.as_array().unwrap().len()
        ),
        (28, 101)
    );
    for call in speech.as_array().unwrap() {
        let text = |name: &str| call[name].as_str();
        let (provider, id) = (text("provider").unwrap(), text("model").unwrap());
        let model = match wire_model(provider, id) {
            m if m == "gpt-live-transcribe" => "gpt-transcribe".into(),
            m => m,
        };
        let url = format!("{}/audio/transcriptions", base(provider, id));
        assert_eq!(call["url"], url, "{call}");
        let mut own = speech_fields(provider, &model, text("language"), text("prompt"));
        own.push(("model", model));
        own.sort();
        // The name of the file is the one difference: "a.wav" for a server of the person.
        let fields: Vec<(&str, String)> = call["body"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f[0] != "file")
            .map(|f| (f[0].as_str().unwrap(), f[1].as_str().unwrap().into()))
            .collect();
        assert_eq!(own, fields, "{call}");
    }
    let prompt = Prompt {
        system: "SYSTEM".into(),
        user: "USER".into(),
    };
    for call in cleanup.as_array().unwrap() {
        let provider = call["provider"].as_str().unwrap();
        let id = call["model"].as_str().unwrap();
        let mut expected = call["body"].clone();
        if id == "groq/qwen/qwen3-32b" {
            // The Electron app chooses the option by the name of the retired model. Its
            // replacement has another one.
            assert_eq!(expected["reasoning_effort"], "none");
            expected["reasoning_effort"] = json!("low");
        }
        let stored = Stored {
            legacy: call["sampling"].as_str().map(Into::into),
            ..Stored::default()
        };
        let sampling = stored.sampling(provider, id);
        let model = wire_model(provider, id);
        let own = chat_body(provider, &model, &prompt, 512, &sampling);
        assert_eq!(own, expected, "{id}");
        // The Electron app writes "//v1" for an address that ends with "/". This app does not.
        let url = call["url"].as_str().unwrap().replace("9//v1", "9/v1");
        assert_eq!(
            url,
            format!("{}{}", base(provider, id), chat_path(provider, &model)),
            "{id}"
        );
    }
}
