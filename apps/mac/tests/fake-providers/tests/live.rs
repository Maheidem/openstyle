//! The live connections over a real socket, with a false provider.

mod common;

use common::Fake;
use openstyle_providers::{
    bias::Hint,
    http::{Endpoint, Error, Http, server_base},
    live::{Live, Sound, WAITING},
    local::Programs,
    speech::{Request, Speech},
};
use serde_json::Value;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::channel;

const TEXT: &str = "um send the report tomorrow at nine am";
const MODELS: [(&str, &str); 4] = [
    ("deepgram", "nova-3"),
    ("elevenlabs", "scribe_v2"),
    ("soniox", "stt-rt-v4"),
    ("openai", "gpt-live-transcribe"),
];

fn endpoint(fake: &Fake) -> Endpoint {
    Endpoint {
        base: server_base(&fake.url),
        key: Some("k".into()),
    }
}

/// One second of sound in chunks of 100 ms, a part of it before the connection is there.
async fn speak(fake: &Fake, provider: &str, model: &str, pause: u64) -> Result<String, Error> {
    let endpoint = endpoint(fake);
    let languages = ["pt".to_owned()];
    let live = Live {
        provider,
        model,
        endpoint: Some(&endpoint),
        languages: &languages,
        translate: false,
        hint: None,
        context: None,
    };
    let (sound, wait) = channel(WAITING);
    let speaker = async move {
        for _ in 0..10 {
            let _ = sound.try_send(Sound::Chunk(vec![1; 3_200]));
            tokio::time::sleep(Duration::from_millis(pause)).await;
        }
        let _ = sound.try_send(Sound::End);
        std::future::pending::<()>().await;
    };
    let http = Http::new(Duration::ZERO);
    tokio::select! {
        text = live.run(&http, wait) => text,
        () = speaker => unreachable!(),
    }
}

/// What the false provider got in its last connection. It tells it at its end.
async fn last(fake: &Fake) -> Value {
    for _ in 0..200 {
        if let Some(seen) = fake.seen().into_iter().rev().find(|s| s["path"] == "live") {
            return seen;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("no connection ended");
}

#[tokio::test]
async fn each_provider_gets_all_the_sound() {
    for (provider, model) in MODELS {
        let fake = Fake::start();
        assert_eq!(
            speak(&fake, provider, model, 5).await.unwrap(),
            TEXT,
            "{provider}"
        );
        // OpenAI wants 24 kHz.
        let bytes = if provider == "openai" { 48_000 } else { 32_000 };
        let got = last(&fake).await["bytes"].as_u64().unwrap();
        assert!(got.abs_diff(bytes) <= 40, "{provider}: {got}");
        let keys: Vec<_> = fake.seen().iter().map(|s| s["key"].clone()).collect();
        match provider {
            "deepgram" => assert_eq!(keys[0], "Token k"),
            "openai" => assert_eq!(keys[0], "Bearer k"),
            // The long-lived key goes only to the token request.
            "elevenlabs" => {
                assert_eq!(keys[0], "k");
                assert!(keys[1].is_null());
                assert!(
                    fake.seen()[1]["path"]
                        .as_str()
                        .unwrap()
                        .contains("token=one-time")
                );
            }
            _ => assert_eq!(last(&fake).await["messages"][0]["api_key"], "k"),
        }
    }
}

/// Each fault is an error, so that the app sends the file. The key is not in its text.
#[tokio::test]
async fn faults_end_the_connection() {
    let fake = Fake::start();
    for (provider, model) in MODELS {
        for name in ["drops", "fails"] {
            let error = speak(&fake, provider, &format!("{model}-{name}-transcribe"), 5).await;
            let error = error.unwrap_err().to_string();
            assert!(!error.contains("abcdefgh"), "{provider} {name}: {error}");
        }
    }
    let refused = speak(&fake, "deepgram", "nova-3-refused", 0).await;
    let Error::Refused(_, 401, text) = refused.unwrap_err() else {
        panic!("not refused")
    };
    assert_eq!(text, "bad key [key]");
    let gone = Endpoint {
        base: "http://127.0.0.1:9/v1".into(),
        key: Some("k".into()),
    };
    let secure = Endpoint {
        base: fake.url.replacen("http", "https", 1),
        key: Some("k".into()),
    };
    // Nobody there, and somebody who does not speak TLS.
    for endpoint in [gone, secure] {
        let live = Live {
            provider: "deepgram",
            model: "nova-3",
            endpoint: Some(&endpoint),
            languages: &[],
            translate: false,
            hint: None,
            context: None,
        };
        let (_sound, wait) = channel(WAITING);
        let error = live
            .run(&Http::new(Duration::ZERO), wait)
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Unreachable(..)), "{error}");
    }
}

/// A provider that says nothing after the end, or only a part, does not hold the person for ever.
/// A part is not the text: the file goes out.
#[tokio::test]
async fn a_mute_provider_has_a_limit() {
    let fake = Fake::start();
    let start = Instant::now();
    let (mute, half) = tokio::join!(
        speak(&fake, "soniox", "mute", 0),
        speak(&fake, "soniox", "half", 0)
    );
    for error in [mute, half] {
        assert!(matches!(error, Err(Error::Timeout(..))), "{error:?}");
    }
    assert!((7..10).contains(&start.elapsed().as_secs()));
}

#[tokio::test]
async fn soniox_takes_a_whole_file() {
    let fake = Fake::start();
    let hint = Hint::Soniox {
        terms: vec!["Nguyen".into()],
        notes: None,
    };
    let audio = vec![0; 44 + 64_000];
    let request = Request {
        provider: "soniox",
        model: "soniox/stt-rt-v4",
        endpoint: Some(endpoint(&fake)),
        audio: &audio,
        language: Some("en"),
        primary: None,
        hint: Some(&hint),
        context: None,
        mode: "clean",
        keep: None,
        words: false,
    };
    let speech = Speech::new(Http::new(Duration::ZERO), Programs::default());
    assert_eq!(speech.transcribe(&request).await.unwrap().text, TEXT);
    let seen = last(&fake).await;
    assert_eq!(seen["bytes"], 64_000, "without the header of the file");
    let config = &seen["messages"][0];
    assert_eq!(config["language_hints"][0], "en");
    assert_eq!(config["context"]["terms"][0], "Nguyen");
}

/// The real providers, with a key that does not exist: only the TLS connection and the refusal. By
/// hand: `cargo nextest run -p fake-providers --test live --run-ignored only`.
#[tokio::test]
#[ignore = "it needs the internet"]
async fn real_providers_refuse_a_false_key() {
    for (provider, model) in [
        ("deepgram", "nova-3"),
        ("elevenlabs", "scribe_v2"),
        ("openai", "gpt-4o-transcribe"),
        ("soniox", "stt-rt-v5"),
    ] {
        let endpoint = Endpoint {
            base: openstyle_providers::http::cloud(provider).unwrap().into(),
            key: Some("not-a-key".into()),
        };
        let live = Live {
            provider,
            model,
            endpoint: Some(&endpoint),
            languages: &[],
            translate: false,
            hint: None,
            context: None,
        };
        let (_sound, wait) = channel(WAITING);
        let http = Http::new(Duration::ZERO);
        let end = tokio::time::timeout(Duration::from_secs(20), live.run(&http, wait)).await;
        println!("{provider}: {end:?}");
        assert!(matches!(
            end,
            Ok(Err(Error::Refused(_, 401, _) | Error::Answer(_)))
        ));
    }
}

/// The connection is there, but the provider never takes sound.
#[tokio::test]
async fn a_provider_that_is_never_ready_has_a_limit() {
    let fake = Fake::start();
    let start = Instant::now();
    let error = speak(&fake, "openai", "never-transcribe", 0)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Timeout(..)), "{error}");
    assert!((9..13).contains(&start.elapsed().as_secs()));
}

/// The address of ElevenLabs holds a token, and a server can write the address into its refusal.
#[tokio::test]
async fn no_error_shows_a_token() {
    let fake = Fake::start();
    let error = speak(&fake, "elevenlabs", "scribe_v2-leaks", 0)
        .await
        .unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("token=[key]") && text.contains("403"),
        "{text}"
    );
    assert!(
        !text.contains("secret_123") && !text.contains("one-time"),
        "{text}"
    );
}
