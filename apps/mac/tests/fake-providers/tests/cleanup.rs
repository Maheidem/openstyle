//! The cleanup against the false server and the false language worker.

mod common;

use common::{Fake, PROGRAM};
use openstyle_providers::{
    cleanup::{Cleaned, Cleanup, Model, Settings},
    http::{Endpoint, Http, server_base},
    local::Programs,
    prompts::Tones,
};
use std::time::Duration;

const RAW: &str = "um send the report tomorrow at nine am";

fn cleanup() -> Cleanup {
    let programs = Programs {
        mlx: Some(PROGRAM.into()),
        ..Programs::default()
    };
    Cleanup::new(Http::new(Duration::from_millis(10)), programs)
}

fn model(provider: &str, id: &str, fake: &Fake) -> Model {
    Model {
        provider: provider.into(),
        id: id.into(),
        endpoint: Some(Endpoint {
            base: server_base(&fake.url),
            key: None,
        }),
        keep: Some(Duration::from_secs(60)),
    }
}

fn settings(intensity: &str) -> Settings {
    Settings {
        intensity: Some(intensity.into()),
        ..Settings::default()
    }
}

async fn run(raw: &str, settings: &Settings, model: Option<&Model>) -> Cleaned {
    let languages = ["en".to_owned()];
    let context = Some(r#"{"app":"Slack"}"#);
    cleanup()
        .clean(raw, &languages, context, settings, model)
        .await
}

#[tokio::test]
async fn code_and_model_work_together() {
    let fake = Fake::start();
    let model = model("server", "server/s/any", &fake);
    let medium = run(RAW, &settings("medium"), Some(&model)).await;
    assert_eq!(medium.text, "Send the report tomorrow at 9 AM.");
    assert!(medium.used_model && medium.fault.is_none());
    assert_eq!((medium.input_tokens, medium.output_tokens), (10, 3));
    let sent = &fake.seen()[0]["body"];
    assert_eq!(sent["temperature"], 0);
    assert_eq!(sent["chat_template_kwargs"]["enable_thinking"], false);
    assert_eq!(sent["max_tokens"], 512);
    let user = sent["messages"][1]["content"].as_str().unwrap();
    assert!(
        user.contains("tomorrow at 9 AM\n</transcript>"),
        "digits before the model: {user}"
    );

    // High: the cleanup and the polish. A tone for Slack: one call more.
    let mut high = settings("high");
    high.tones = Tones {
        work: "direct".into(),
        ..Tones::default()
    };
    let before = fake.seen().len();
    assert_eq!(run(RAW, &high, Some(&model)).await.text, medium.text);
    let calls = fake.seen()[before..].to_vec();
    assert_eq!(calls.len(), 3);
    let system = calls[2]["body"]["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("work correspondence, direct"));
    // Low has no model, also with a tone.
    high.intensity = Some("low".into());
    let low = run(RAW, &high, Some(&model)).await;
    assert_eq!(
        (low.text.as_str(), low.used_model),
        ("Send the report tomorrow at 9 AM.", false)
    );
    assert_eq!(fake.seen().len(), before + 3);
}

#[tokio::test]
async fn the_prompt_of_the_person_is_one_call() {
    let fake = Fake::start();
    let mut custom = settings("custom");
    custom.custom_prompt = Some("Write like a pirate.".into());
    let cleaned = run(RAW, &custom, Some(&model("openai", "gpt-5-mini", &fake))).await;
    assert_eq!(cleaned.text, "Send the report\u{20}tomorrow at nine am.");
    let seen = fake.seen();
    assert_eq!(seen.len(), 1);
    let system = &seen[0]["body"]["messages"][0];
    assert_eq!(system["role"], "developer");
    assert!(
        system["content"]
            .as_str()
            .unwrap()
            .starts_with("Write like a pirate.")
    );
}

#[tokio::test]
async fn the_person_always_gets_text() {
    let fake = Fake::start();
    let light = "Send the report tomorrow at 9 AM.";
    for (name, text, fault) in [
        ("broken", light, true),
        ("refused", light, true),
        ("cut", light, true),
        ("no-json", light, true),
        ("thinks", light, false),
        ("busy-twice", light, false),
    ] {
        let model = model("server", &format!("server/s/{name}"), &fake);
        let cleaned = run(RAW, &settings("medium"), Some(&model)).await;
        assert_eq!(
            (cleaned.text.as_str(), cleaned.fault.is_some()),
            (text, fault),
            "{name}"
        );
        assert_eq!(cleaned.used_model, !fault, "{name}");
    }
    // The polish that loses "tomorrow" and the time does not count.
    let model = model("server", "server/s/loses-facts", &fake);
    assert_eq!(run(RAW, &settings("high"), Some(&model)).await.text, light);
    // No model, or one that this app does not have: the raw text.
    assert_eq!(run(RAW, &settings("medium"), None).await.text, RAW);
    let mut other = model.clone();
    other.provider = "anthropic".into();
    let cleaned = run(RAW, &settings("medium"), Some(&other)).await;
    assert_eq!(
        (cleaned.text.as_str(), cleaned.fault.is_some()),
        (RAW, true)
    );
    assert_eq!(
        run(" um, uh… ", &settings("medium"), Some(&model)).await,
        Cleaned::default()
    );
}

#[tokio::test]
async fn a_text_that_the_model_finds_too_long_is_cut_in_two() {
    let fake = Fake::start();
    let model = model("server", "server/s/small", &fake);
    let raw = "please send it. ".repeat(20) + "\n\n" + &"then call me. ".repeat(20);
    let cleaned = run(&raw, &settings("medium"), Some(&model)).await;
    assert!(cleaned.used_model, "{cleaned:?}");
    assert_eq!(cleaned.text.matches("send it").count(), 20);
    assert_eq!(cleaned.text.matches("call me").count(), 20);
    assert!(fake.seen().len() >= 3, "one refusal and two parts");
}

#[tokio::test]
async fn the_local_language_worker() {
    let cleanup = cleanup();
    let languages = ["en".to_owned()];
    let model = Model {
        provider: "local-mlx-llm".into(),
        id: "local-mlx-llm/gemma-4-e2b-qat-4bit".into(),
        endpoint: None,
        keep: Some(Duration::from_secs(60)),
    };
    let run = async |model: &Model| {
        cleanup
            .clean(RAW, &languages, None, &settings("high"), Some(model))
            .await
    };
    let cleaned = run(&model).await;
    assert_eq!(cleaned.text, "Send the report tomorrow at 9 AM.");
    assert!(cleaned.used_model, "{cleaned:?}");
    let unknown = Model {
        id: "local-mlx-llm/x".into(),
        ..model.clone()
    };
    assert_eq!(run(&unknown).await.text, RAW);
    // Longer than the window of 32768 tokens: cut before the model sees it.
    let long = "we ship the beta on friday. ".repeat(1500);
    let cleaned = cleanup
        .clean(&long, &languages, None, &settings("medium"), Some(&model))
        .await;
    assert!(
        cleaned.used_model && cleaned.fault.is_none(),
        "{:?}",
        cleaned.fault
    );
    assert_eq!(
        cleaned
            .text
            .to_lowercase()
            .matches("we ship the beta")
            .count(),
        1500
    );
    cleanup.stop().await;
}
