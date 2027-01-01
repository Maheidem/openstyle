//! Speech to text against the false server and the false workers.

mod common;

use common::{Fake, PROGRAM};
use openstyle_providers::{
    bias::Hint,
    http::{Endpoint, Error, Http, server_base},
    local::Programs,
    speech::{Request, Speech, Transcript},
};
use std::time::{Duration, Instant};

const TEXT: &str = "um send the report tomorrow at nine am";

/// `folder`: the models of Whisper. The models of the worker stay as long as the test runs.
fn speech(folder: Option<&std::path::Path>) -> Speech {
    with(folder, PROGRAM.into())
}

fn with(folder: Option<&std::path::Path>, worker: std::path::PathBuf) -> Speech {
    let home = common::hf_home(&common::ASR).keep();
    let programs = Programs {
        mlx: Some(worker),
        whisper: Some(PROGRAM.into()),
        whisper_models: folder.map(Into::into),
        models: Some(home),
        ..Programs::default()
    };
    Speech::new(Http::new(Duration::from_millis(10)), programs)
}

fn request<'a>(provider: &'a str, model: &'a str, fake: Option<&Fake>) -> Request<'a> {
    Request {
        provider,
        model,
        endpoint: fake.map(|f| Endpoint {
            base: server_base(&f.url),
            key: Some("k".into()),
        }),
        audio: b"RIFF....WAVE",
        language: None,
        primary: None,
        hint: None,
        context: None,
        mode: "clean",
        keep: Some(Duration::from_secs(60)),
        words: false,
    }
}

/// A free text as the hint. It stays as long as the test runs.
fn say(text: &str) -> Option<&'static Hint> {
    Some(Box::leak(Box::new(Hint::Prompt(text.into()))))
}

#[tokio::test]
async fn clouds_and_own_servers() {
    let fake = Fake::start();
    let speech = speech(None);
    for (provider, model, language, text) in [
        (
            "openai",
            "openai/whisper-1",
            Some("en"),
            "um send the report\ntomorrow at nine am",
        ),
        (
            "groq",
            "whisper-large-v3-turbo",
            Some("en"),
            "um send the report\ntomorrow at nine am",
        ),
        // One line for each segment, and no language that we trust.
        ("server", "server/srv_1/org/model", None, TEXT),
    ] {
        let mut r = request(provider, model, Some(&fake));
        r.hint = say("Terms: Ana.");
        let found = speech.transcribe(&r).await.unwrap();
        let expected = Transcript {
            text: text.into(),
            words: vec![],
            language: language.map(Into::into),
        };
        assert_eq!(found, expected, "{provider}");
    }
    let seen = fake.seen();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[2]["body"]["model"], "org/model");
    assert_eq!(seen[2]["body"]["prompt"], "Terms: Ana.");
    assert_eq!(seen[2]["key"], "Bearer k");
}

#[tokio::test]
async fn faults_of_a_server_are_clear_and_tried_again_only_when_it_helps() {
    let fake = Fake::start();
    let speech = speech(None);
    let run = async |provider, model| {
        speech
            .transcribe(&request(provider, model, Some(&fake)))
            .await
    };
    assert_eq!(
        run("groq", "busy-twice").await.unwrap().text.len(),
        TEXT.len()
    );
    assert!(matches!(
        run("groq", "broken").await,
        Err(Error::Refused(_, 500, _))
    ));
    assert!(matches!(
        run("groq", "refused").await,
        Err(Error::Refused(_, 401, _))
    ));
    assert!(matches!(
        run("groq", "no-json").await,
        Err(Error::Answer(_))
    ));
    assert!(matches!(
        run("server", "server/s/no-text").await,
        Err(Error::Answer(_))
    ));
    let count = |model: &str| {
        fake.seen()
            .iter()
            .filter(|r| r["body"]["model"] == model)
            .count()
    };
    assert_eq!(
        (count("busy-twice"), count("broken"), count("refused")),
        (3, 3, 1)
    );

    let mut gone = request("server", "server/s/m", None);
    gone.endpoint = Some(Endpoint {
        base: "http://127.0.0.1:9/v1".into(),
        key: Some("secret".into()),
    });
    let error = speech.transcribe(&gone).await.unwrap_err();
    assert!(matches!(error, Error::Unreachable(..)));
    assert!(!error.to_string().contains("secret"));
    let setup = speech
        .transcribe(&request("openai", "whisper-1", None))
        .await;
    assert!(matches!(setup, Err(Error::Setup(_))));
    let unknown = speech.transcribe(&request("soniox", "x", None)).await;
    assert!(matches!(unknown, Err(Error::Setup(_))));
}

/// An error text holds no key and no flood.
#[tokio::test]
async fn a_short_clean_error() {
    let fake = Fake::start();
    let speech = speech(None);
    let run = async |model| {
        let error = speech
            .transcribe(&request("groq", model, Some(&fake)))
            .await;
        error.unwrap_err()
    };
    assert!(matches!(run("redirect").await, Error::Refused(_, 307, _)));
    let Error::Refused(_, 401, text) = run("tells-key").await else {
        panic!("not refused")
    };
    assert_eq!(text, "wrong key: [key] [key]");
    let Error::Refused(_, 403, text) = run("refuses-long").await else {
        panic!("not refused")
    };
    assert!(text.len() <= 300, "{}", text.len());
}

/// The worker still works on a dictation that the person cancelled.
#[tokio::test]
async fn the_next_dictation_does_not_wait_for_a_cancelled_one() {
    let worker = common::worker();
    let speech = with(None, worker.clone());
    let mut r = request("local-mlx", "sensevoice-small", None);
    speech.transcribe(&r).await.unwrap();
    r.hint = say("wait");
    let work = tokio::time::timeout(Duration::from_millis(100), speech.transcribe(&r));
    assert!(work.await.is_err());
    r.hint = None;
    let start = Instant::now();
    assert_eq!(speech.transcribe(&r).await.unwrap().text, TEXT);
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(common::models(&worker), 1, "the busy one is gone");
    speech.stop().await;
}

#[tokio::test]
async fn the_mlx_worker_stays_for_the_next_dictation() {
    let speech = speech(None);
    let mut r = request("local-mlx", "local-mlx/qwen3-1.7b-8bit", None);
    let found = speech.transcribe(&r).await.unwrap();
    assert_eq!(
        found,
        Transcript {
            text: TEXT.into(),
            words: vec![],
            language: Some("en".into())
        }
    );
    // The worker tells what it got: the bytes of the file and the request.
    (r.language, r.hint) = (Some("pt"), say("tell"));
    let told = speech.transcribe(&r).await.unwrap().text;
    for part in [
        "12 {",
        r#""id":2"#,
        r#""language":"Portuguese""#,
        r#""transcript_mode":"clean""#,
    ] {
        assert!(told.contains(part), "{part} in {told}");
    }
    let path = told
        .split("audio_path\":\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    assert!(
        !std::path::Path::new(path).exists(),
        "the recording is gone"
    );

    r.hint = say("refuse");
    assert!(matches!(speech.transcribe(&r).await, Err(Error::Answer(e)) if e == "no sound"));
    r.hint = say("crash");
    assert!(matches!(speech.transcribe(&r).await, Err(Error::Worker(_))));
    r.hint = None;
    assert_eq!(
        speech.transcribe(&r).await.unwrap().text,
        TEXT,
        "a new worker"
    );
    // Another model takes the place. Parakeet always says the same language.
    r.model = "parakeet-tdt-0.6b-v3";
    r.language = None;
    assert_eq!(speech.transcribe(&r).await.unwrap().language, None);
    speech.stop().await;
}

#[tokio::test]
async fn a_model_that_is_not_there_is_an_error_and_no_download() {
    let speech = speech(None);
    let r = request("local-mlx", "cohere-transcribe-2.0-nano-8bit", None);
    let error = speech.transcribe(&r).await.unwrap_err().to_string();
    assert!(error.contains("offline"), "{error}");
    let absent = request("local-mlx", "qwen3-0.6b-5bit", None);
    let start = Instant::now();
    assert!(
        matches!(speech.transcribe(&absent).await, Err(Error::Missing(m)) if m == "qwen3-0.6b-5bit")
    );
    assert!(
        start.elapsed() < Duration::from_millis(100),
        "no worker starts for it"
    );
    let unknown = speech.transcribe(&request("local-mlx", "x", None)).await;
    assert!(matches!(unknown, Err(Error::Setup(_))));
    let none = Speech::new(Http::new(Duration::ZERO), Programs::default())
        .transcribe(&request("local-mlx", "sensevoice-small", None))
        .await;
    assert!(matches!(none, Err(Error::Setup(_))));
}

#[tokio::test]
async fn the_whisper_server_and_its_model_file() {
    let folder = tempfile::tempdir().unwrap();
    let speech = speech(Some(folder.path()));
    let r = request("local-whisper", "local-whisper/base-q5_1", None);
    assert!(
        matches!(speech.transcribe(&r).await, Err(Error::Missing(_))),
        "no file"
    );
    std::fs::write(folder.path().join("ggml-base-q5_1.bin"), "x").unwrap();
    let found = speech.transcribe(&r).await.unwrap();
    assert_eq!(
        found,
        Transcript {
            text: TEXT.into(),
            words: vec![],
            language: None
        }
    );
    speech.stop().await;
}

/// A person can cancel in the middle. The model must not stay in the memory for ever.
#[tokio::test]
async fn an_idle_model_stops_also_after_a_cancel() {
    let worker = common::worker();
    let speech = with(None, worker.clone());
    let mut r = request("local-mlx", "sensevoice-small", None);
    r.keep = Some(Duration::from_millis(100));
    r.hint = say("wait");
    let work = tokio::time::timeout(Duration::from_millis(400), speech.transcribe(&r));
    assert!(work.await.is_err(), "cancelled during the work");
    assert_eq!(common::models(&worker), 1);
    for _ in 0..100 {
        if common::models(&worker) == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the model is still there");
}

#[tokio::test]
async fn an_idle_model_stops() {
    let speech = speech(None);
    let mut r = request("local-mlx", "sensevoice-small", None);
    r.hint = say("tell");
    let first = async |r: &Request<'_>| {
        speech
            .transcribe(r)
            .await
            .unwrap()
            .text
            .contains(r#""id":1"#)
    };
    r.keep = Some(Duration::from_millis(100));
    assert!(first(&r).await);
    assert!(!first(&r).await, "the same worker");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(first(&r).await, "a new worker after the wait");
    r.keep = Some(Duration::ZERO);
    let start = Instant::now();
    assert!(!first(&r).await);
    assert!(first(&r).await, "stopped at once");
    assert!(start.elapsed() < Duration::from_secs(5));
    speech.stop().await;
}

#[tokio::test]
async fn the_core_ml_worker() {
    let folder = tempfile::tempdir().unwrap();
    let at = |name: &str| folder.path().join(name);
    std::os::unix::fs::symlink(PROGRAM, at("coreml-asr")).unwrap();
    let speech = Speech::new(
        Http::new(Duration::ZERO),
        Programs {
            coreml: Some(at("coreml-asr")),
            coreml_models: Some(at("models")),
            ..Programs::default()
        },
    );
    let mut r = request("local-coreml", "local-coreml/cohere-2-nano-coreml", None);
    assert!(matches!(
        speech.transcribe(&r).await,
        Err(Error::Missing(_))
    ));
    for file in [
        "cohere-2-nano-coreml/profile.txt",
        "cohere-2-nano-coreml/data/model/CohereEncoder.mlmodelc",
        "cohere-2-nano-coreml/compare/twin/search/inputs/Frontier.mlmodelc",
        "parakeet-tdt-0.6b-v3-coreml/Encoder.mlmodelc",
        "parakeet-tdt-0.6b-v3-coreml/.ready.json",
    ] {
        let file = at("models").join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "{}").unwrap();
    }
    // Half a download does not count.
    assert!(matches!(
        speech.transcribe(&r).await,
        Err(Error::Missing(_))
    ));
    std::fs::write(at("models/cohere-2-nano-coreml/.ready.json"), "{}").unwrap();
    r.primary = Some("pt");
    let heard = speech.transcribe(&r).await.unwrap().text;
    // This model cannot find the language, so it gets the first one of the person.
    for part in [
        r#""mode":"single""#,
        r#""language":"pt""#,
        r#""backend":"whispernotes""#,
        "| true",
    ] {
        assert!(heard.contains(part), "{part} in {heard}");
    }
    let terms = Hint::CoreMl(vec!["Nguyen".into()]);
    let mut other = request(
        "local-coreml",
        "local-coreml/parakeet-tdt-0.6b-v3-coreml",
        None,
    );
    other.hint = Some(&terms);
    let heard = speech.transcribe(&other).await.unwrap().text;
    assert!(
        heard.contains(r#""vocab":["Nguyen"]"#) && !heard.contains("\"language\""),
        "{heard}"
    );
    assert!(!heard.contains("\"mode\""), "{heard}");
    speech.stop().await;
}

/// All models can find the language of a sound, without one.
#[test]
fn models_that_find_the_language() {
    let finds = openstyle_providers::speech::finds_language;
    assert!(!finds("local-coreml", "local-coreml/cohere-2-nano-coreml"));
    for (provider, model) in [
        ("local-coreml", "local-coreml/parakeet-tdt-0.6b-v3-coreml"),
        ("local-mlx", "local-mlx/cohere-transcribe-2.0-nano-8bit"),
        ("server", "server/a/cohere-2-nano-coreml"),
        ("openai", "whisper-1"),
    ] {
        assert!(finds(provider, model), "{model}");
    }
}

/// One piece never holds a meeting for long. The next one gets a new worker.
#[tokio::test]
async fn an_aligner_that_does_not_answer() {
    let worker = common::worker();
    let speech = with(None, worker.clone());
    let wait = worker.with_file_name("align.wait");
    let sound = [0; 3_202];
    let align = || speech.align(&sound, "one two", "Portuguese", None);
    assert_eq!(align().await.unwrap().len(), 2);
    std::fs::write(&wait, "").unwrap();
    let start = Instant::now();
    assert!(matches!(align().await, Err(Error::Timeout(..))));
    let time = start.elapsed().as_secs_f64();
    assert!((9.5..14.0).contains(&time), "{time}");
    assert_eq!(common::models(&worker), 0, "it does not work on");
    std::fs::remove_file(wait).unwrap();
    assert_eq!(align().await.unwrap().len(), 2);
    assert_eq!(common::models(&worker), 1);
    speech.stop().await;
}

/// Words without a good time are left out, as in the Electron app.
#[tokio::test]
async fn bad_word_times() {
    let speech = speech(None);
    let found = speech
        .align(&[0; 3_202], "odd words", "Portuguese", None)
        .await
        .unwrap();
    let words: Vec<_> = found.iter().map(|w| (&*w.text, w.start, w.end)).collect();
    assert_eq!(words, [("good", 0.5, 1.0), ("back", 2.0, 1.0)]);
    speech.stop().await;
}
