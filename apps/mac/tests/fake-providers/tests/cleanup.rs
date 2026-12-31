//! The cleanup against the false server and the false language worker.

mod common;

use common::{Fake, PROGRAM};
use openstyle_providers::{
    cleanup::{Cleaned, Cleanup, Model, Settings},
    http::{Endpoint, Http, server_base},
    local::Programs,
    prompts::Tones,
    sampling::Stored,
};
use std::time::Duration;

const RAW: &str = "um send the report tomorrow at nine am";

fn cleanup() -> Cleanup {
    let programs = Programs {
        mlx: Some(PROGRAM.into()),
        models: Some(common::hf_home(&[common::LLM]).keep()),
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
        sampling: Stored::default().sampling(provider, id),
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
    other.provider = "cohere".into();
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

/// A redirect could take the key and the text to another server.
#[tokio::test]
async fn no_request_follows_a_redirect() {
    let fake = Fake::start();
    let mut model = model("server", "server/s/redirect", &fake);
    model.endpoint.as_mut().unwrap().key = Some("secret".into());
    let cleaned = run(RAW, &settings("medium"), Some(&model)).await;
    assert!(cleaned.fault.unwrap().contains("307"));
    let paths: Vec<_> = fake.seen().iter().map(|r| r["path"].clone()).collect();
    assert_eq!(paths, ["chat"]);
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
        sampling: Stored::default().sampling("local-mlx-llm", "gemma-4-e2b-qat-4bit"),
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
    // In the catalog, but not on this Mac: nothing starts, and nothing is downloaded.
    let absent = Model {
        id: "local-mlx-llm/gemma-4-e4b-qat-4bit".into(),
        ..model.clone()
    };
    let cleaned = run(&absent).await;
    assert_eq!((cleaned.text.as_str(), cleaned.model_missing), (RAW, true));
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

/// `postProcess` of the Electron app itself, also for the case that a review doubted: Low needs no
/// model for its work, but without one the text stays as it is.
#[tokio::test]
async fn low_is_that_of_the_electron_app_with_and_without_a_model() {
    let tool = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/electron-db/low.mjs"
    );
    let out = std::process::Command::new("node")
        .args([tool, RAW])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    let text = String::from_utf8(out.stdout).unwrap();
    let electron: [String; 2] = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    let fake = Fake::start();
    let model = model("server", "server/s/m", &fake);
    let own = [
        run(RAW, &settings("low"), None).await.text,
        run(RAW, &settings("low"), Some(&model)).await.text,
    ];
    assert_eq!(own, electron);
    assert_eq!(own, [RAW, "Send the report tomorrow at 9 AM."]);
    assert!(fake.seen().is_empty(), "low asks no model");
}

/// Anthropic, Google and Mistral: the thoughts of the model are not in the text, a half answer does
/// not count, and an error text has no key.
#[tokio::test]
async fn the_clouds_with_their_own_form() {
    let fake = Fake::start();
    for (provider, tokens) in [
        ("anthropic", (10, 5)),
        ("google", (10, 5)),
        ("mistral", (10, 3)),
    ] {
        let run =
            async |id: &str| run(RAW, &settings("medium"), Some(&model(provider, id, &fake))).await;
        let good = run("some-model").await;
        assert_eq!(good.text, "Send the report tomorrow at 9 AM.", "{provider}");
        assert_eq!(
            (good.input_tokens, good.output_tokens),
            tokens,
            "{provider}"
        );
        for (bad, reason) in [
            ("cut", "no complete answer"),
            ("refused", "401"),
            ("no-json", "JSON"),
        ] {
            let bad = run(bad).await;
            let fault = bad.fault.unwrap();
            assert!(
                !bad.used_model && fault.contains(reason),
                "{provider}: {fault}"
            );
        }
        let told = run("tells-key").await.fault.unwrap();
        assert!(told.contains("[key]") && !told.contains("abcdef"), "{told}");
    }
}

/// The budget of a preset also counts in the window of a local model.
#[tokio::test]
async fn a_preset_reaches_a_server_of_the_person() {
    let fake = Fake::start();
    let mut model = model("server", "server/s/any", &fake);
    let legacy = r#"{"temperature":0.6,"top_k":7,"max_tokens":3000}"#;
    let stored = Stored {
        legacy: Some(legacy.into()),
        ..Stored::default()
    };
    model.sampling = stored.sampling("server", "server/s/any");
    run(RAW, &settings("medium"), Some(&model)).await;
    let body = &fake.seen()[0]["body"];
    assert_eq!(
        (&body["temperature"], &body["top_k"], &body["max_tokens"]),
        (&0.6.into(), &7.into(), &3000.into())
    );
}
