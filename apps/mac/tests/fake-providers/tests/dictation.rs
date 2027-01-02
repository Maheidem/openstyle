//! From a recording to the text and the history, through the API that Swift uses.

mod common;

use common::Fake;
use openstyle_core::{
    Cancel, CoreError, Dictation, DictationOptions, DictationPhase, ModelChoice, ModelKind,
    OpenstyleCore, Programs, SecretStore,
};
use std::{sync::Arc, time::Duration};

/// One key for the clouds of the live tests, and none for the others.
struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, name: String) -> Result<Option<String>, CoreError> {
        let secret = {
            ["api_key.deepgram", "api_key.soniox", "api_key.openai"]
                .contains(&&*name)
                .then(|| "k".into())
        };
        Ok(secret)
    }
    fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
        Ok(())
    }
}

/// Two seconds without sound.
fn wav() -> Vec<u8> {
    [b"RIFF....WAVE".as_slice(), &[0; 32 + 64_000]].concat()
}

struct Case {
    _dir: tempfile::TempDir,
    fake: Fake,
    core: Arc<OpenstyleCore>,
    server: String,
    worker: std::path::PathBuf,
}

impl Case {
    fn new() -> Self {
        let worker = common::worker();
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::start();
        let vec0 = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
        );
        let ffmpeg = dir.path().join("ffmpeg");
        std::os::unix::fs::symlink(common::PROGRAM, &ffmpeg).unwrap();
        let programs = Programs {
            ffmpeg: Some(ffmpeg.to_string_lossy().into()),
            false_cloud: Some(format!("{}/v1", fake.url)),
            mlx_worker: Some(worker.to_string_lossy().into()),
            hf_home: Some(
                common::hf_home(&[common::ASR[1], common::ASR[3], common::LLM])
                    .keep()
                    .to_string_lossy()
                    .into(),
            ),
            ..Programs::default()
        };
        let folder = dir.path().to_string_lossy().into_owned();
        let core = OpenstyleCore::new(folder, vec0.into(), programs, Arc::new(NoSecrets)).unwrap();
        let server = core.add_server(fake.url.clone(), None).unwrap();
        let case = Self {
            _dir: dir,
            fake,
            core,
            server,
            worker,
        };
        case.model(ModelKind::Voice, "speech");
        case.model(ModelKind::Llm, "chat");
        case.set("llm_cleanup", "true");
        case
    }
    fn model(&self, kind: ModelKind, name: &str) {
        let id = format!("server/{}/{name}", self.server);
        let model = ModelChoice {
            provider: "server".into(),
            id,
            name: name.into(),
        };
        self.core.set_default_model(kind, model).unwrap();
    }
    fn set(&self, key: &str, value: &str) {
        self.core
            .set_setting(key.into(), Some(value.into()))
            .unwrap();
    }
    async fn run(&self, options: DictationOptions) -> Result<Dictation, CoreError> {
        self.core.dictate(wav(), options, Cancel::new(), None).await
    }
    fn rows(&self) -> i64 {
        self.core.history(String::new(), None, 50, 0).unwrap().total
    }
}

#[tokio::test]
async fn from_the_recording_to_the_history() {
    let case = Case::new();
    case.set("languages", r#"["en","pt"]"#);
    case.core.add_vocabulary("Fluxograma".into(), None).unwrap();
    let done = case.run(DictationOptions::default()).await.unwrap();
    assert_eq!(done.raw, "um send the report tomorrow at nine am");
    assert_eq!(done.text, "Send the report tomorrow at 9 AM.");
    assert_eq!((done.audio_ms, done.cleanup_fault), (2000, None));
    assert!(done.llm_model.unwrap().ends_with("/chat"));
    let page = case.core.history("report".into(), None, 50, 0).unwrap();
    let row = &page.items[0];
    assert_eq!((page.total, Some(row.id)), (1, done.history_id));
    assert_eq!(
        (row.raw.as_str(), row.cleaned.as_deref()),
        (done.raw.as_str(), Some(done.text.as_str()))
    );
    assert_eq!(
        (row.fixes, row.audio_ms, row.language.as_deref()),
        (4, 2000, None)
    );
    let sent = &case.fake.seen()[0]["body"];
    assert_eq!(
        (&sent["language"], &sent["prompt"]),
        (&"en".into(), &"Technical terms: Fluxograma".into())
    );

    // The hotkey for Portuguese, and one for a language that the person does not have.
    let pin = |l: &str| DictationOptions {
        language: Some(l.into()),
        ..DictationOptions::default()
    };
    case.run(pin("PT")).await.unwrap();
    case.run(pin("de")).await.unwrap();
    let languages: Vec<_> = case
        .fake
        .seen()
        .iter()
        .filter(|r| r["path"] == "speech")
        .map(|r| r["body"]["language"].clone())
        .collect();
    assert_eq!(languages, ["en", "pt", "en"]);
    let rows = case.core.history(String::new(), None, 50, 0).unwrap().items;
    assert_eq!(
        (rows[1].language.as_deref(), rows[0].language.as_deref()),
        (Some("pt"), None)
    );
    let prompts: Vec<String> = case
        .fake
        .seen()
        .iter()
        .filter(|r| r["path"] == "chat")
        .map(|r| r["body"]["messages"][0]["content"].to_string())
        .collect();
    assert!(prompts[1].contains("the transcript language is Portuguese"));
}

#[tokio::test]
async fn no_row_when_the_speech_fails_or_there_is_no_speech() {
    let case = Case::new();
    case.model(ModelKind::Voice, "broken");
    let error = case.run(DictationOptions::default()).await.unwrap_err();
    let CoreError::Transcription { text, detail } = error else {
        panic!("{error}")
    };
    assert!(!text.contains("it broke"), "{text}");
    assert!(text.ends_with("(HTTP 500). Try again."), "{text}");
    assert!(detail.contains("it broke"), "{detail}");
    case.model(ModelKind::Voice, "nothing");
    assert_eq!(
        case.run(DictationOptions::default()).await.unwrap().text,
        ""
    );
    // The engine heard nothing and wrote the vocabulary back.
    for term in ["Fluxograma", "Ana Lima", "Openstyle", "Kubernetes"] {
        case.core.add_vocabulary(term.into(), None).unwrap();
    }
    case.model(ModelKind::Voice, "echo");
    let echo = case.run(DictationOptions::default()).await.unwrap();
    assert_eq!((echo.raw.as_str(), echo.history_id), ("", None));
    assert_eq!(case.rows(), 0);
    assert!(
        case.fake.seen().iter().all(|r| r["path"] == "speech"),
        "no cleanup of nothing"
    );
}

#[tokio::test]
async fn the_text_comes_also_without_the_cleanup() {
    let case = Case::new();
    let raw = "um send the report tomorrow at nine am";
    let skip = DictationOptions {
        skip_cleanup: true,
        ..DictationOptions::default()
    };
    assert_eq!(case.run(skip).await.unwrap().text, raw);
    case.set("llm_cleanup", "false");
    let off = case.run(DictationOptions::default()).await.unwrap();
    assert_eq!((off.text.as_str(), off.llm_model), (raw, None));
    assert!(case.fake.seen().iter().all(|r| r["path"] == "speech"));
    let row = &case.core.history(String::new(), None, 1, 0).unwrap().items[0];
    assert_eq!((row.cleaned.as_deref(), row.fixes), (None, 0));
    case.set("llm_cleanup", "true");
    case.model(ModelKind::Llm, "refused");
    let fault = case.run(DictationOptions::default()).await.unwrap();
    assert_eq!(
        fault.text, "Send the report tomorrow at 9 AM.",
        "the light format"
    );
    assert!(fault.cleanup_fault.unwrap().contains("401"));
    assert_eq!(fault.llm_model, None);
    case.set("history_paused", "true");
    assert_eq!(
        case.run(DictationOptions::default())
            .await
            .unwrap()
            .history_id,
        None
    );
    assert_eq!(case.rows(), 3);
}

#[tokio::test]
async fn progress_and_cancel() {
    let case = Case::new();
    assert_eq!(case.core.dictation_status().phase, DictationPhase::Idle);
    let until = async |phase| {
        for _ in 0..500 {
            if case.core.dictation_status().phase == phase {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("never {phase:?}");
    };
    for (kind, phase) in [
        (ModelKind::Llm, DictationPhase::Cleaning),
        (ModelKind::Voice, DictationPhase::Transcribing),
    ] {
        case.model(kind, "silent");
        let core = case.core.clone();
        let work = tokio::spawn(async move {
            core.dictate(wav(), DictationOptions::default(), Cancel::new(), None)
                .await
        });
        until(phase).await;
        case.core.cancel_dictations();
        assert_eq!(work.await.unwrap().unwrap_err(), CoreError::Cancelled);
        until(DictationPhase::Idle).await;
    }
    assert_eq!(case.rows(), 0);
}

/// A cancel at each possible moment: after it returns, no row comes. A finished dictation has one.
#[tokio::test(flavor = "multi_thread")]
async fn no_row_after_a_cancel() {
    let case = Case::new();
    let mut ends = (0, 0);
    for i in 0..300 {
        let before = case.rows();
        let (core, cancel) = (case.core.clone(), Cancel::new());
        let token = cancel.clone();
        let work = tokio::spawn(async move {
            core.dictate(wav(), DictationOptions::default(), token, None)
                .await
        });
        // From "before the start" to "after the end" of a dictation of some milliseconds.
        let wait = Duration::from_micros(i * 40);
        tokio::task::spawn_blocking(move || std::thread::sleep(wait))
            .await
            .unwrap();
        cancel.cancel();
        let rows = case.rows();
        let result = work.await.unwrap();
        assert_eq!(case.rows(), rows, "a row after the cancel");
        match result {
            Ok(done) => {
                assert_eq!(done.history_id.is_some(), rows == before + 1);
                ends.0 += 1;
            }
            Err(e) => {
                assert_eq!((e, rows), (CoreError::Cancelled, before));
                ends.1 += 1;
            }
        }
    }
    println!("{} finished, {} cancelled", ends.0, ends.1);
    assert!(
        ends.0 > 10 && ends.1 > 10,
        "both sides of the race: {ends:?}"
    );
}

#[tokio::test]
async fn a_cancel_before_the_start_and_a_stop_count() {
    let case = Case::new();
    let run = async |cancel| {
        case.core
            .dictate(wav(), DictationOptions::default(), cancel, None)
            .await
    };
    let cancel = Cancel::new();
    cancel.cancel();
    assert_eq!(run(cancel).await.unwrap_err(), CoreError::Cancelled);
    assert!(case.fake.seen().is_empty(), "nothing was sent");
    let core = case.core.clone();
    tokio::task::spawn_blocking(move || core.stop())
        .await
        .unwrap();
    assert_eq!(run(Cancel::new()).await.unwrap_err(), CoreError::Cancelled);
    assert_eq!(case.rows(), 0);
}

#[tokio::test]
async fn the_history_tells_that_the_cleanup_model_is_missing() {
    let case = Case::new();
    let id = "local-mlx-llm/gemma-4-e4b-qat-4bit";
    let model = ModelChoice {
        provider: "local-mlx-llm".into(),
        id: id.into(),
        name: "x".into(),
    };
    case.core.set_default_model(ModelKind::Llm, model).unwrap();
    let done = case.run(DictationOptions::default()).await.unwrap();
    assert_eq!(
        (done.raw == done.text, done.cleanup_model_missing),
        (true, true)
    );
    let row = &case.core.history(String::new(), None, 1, 0).unwrap().items[0];
    assert_eq!(row.cleanup_skipped.as_deref(), Some("model_missing"));
}

/// Swift cancels its task: the future goes away, and the work with it.
#[tokio::test]
async fn a_caller_that_goes_away_ends_its_dictation_only() {
    let case = Case::new();
    case.model(ModelKind::Voice, "silent");
    let first = case.core.clone();
    let first = tokio::spawn(async move {
        first
            .dictate(wav(), DictationOptions::default(), Cancel::new(), None)
            .await
    });
    while case.core.dictation_status().phase == DictationPhase::Idle {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // A second one beside it, with another model, comes to its end. The first still runs.
    case.model(ModelKind::Voice, "speech");
    assert!(
        case.run(DictationOptions::default())
            .await
            .unwrap()
            .history_id
            .is_some()
    );
    assert_eq!(
        case.core.dictation_status().phase,
        DictationPhase::Transcribing
    );
    first.abort();
    for _ in 0..200 {
        if case.core.dictation_status().phase == DictationPhase::Idle {
            assert_eq!(case.rows(), 1);
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the work goes on without a caller");
}

#[tokio::test]
async fn two_local_models_and_a_clean_end() {
    let case = Case::new();
    for (kind, provider, id) in [
        (ModelKind::Voice, "local-mlx", "local-mlx/qwen3-0.6b-8bit"),
        (
            ModelKind::Llm,
            "local-mlx-llm",
            "local-mlx-llm/gemma-4-e2b-qat-4bit",
        ),
    ] {
        let model = ModelChoice {
            provider: provider.into(),
            id: id.into(),
            name: "x".into(),
        };
        case.core.set_default_model(kind, model).unwrap();
    }
    let done = case.run(DictationOptions::default()).await.unwrap();
    assert_eq!(done.text, "Send the report tomorrow at 9 AM.");
    let row = &case.core.history(String::new(), None, 1, 0).unwrap().items[0];
    assert_eq!(row.language.as_deref(), Some("en"), "the engine found it");
    assert_eq!(common::models(&case.worker), 2);
    let core = case.core.clone();
    tokio::task::spawn_blocking(move || core.stop())
        .await
        .unwrap();
    assert_eq!(
        common::models(&case.worker),
        0,
        "no model stays in the memory"
    );
}

/// The app says it only while a model really starts, and not for each slow answer.
#[tokio::test]
async fn the_status_tells_that_a_local_model_starts() {
    let case = Case::new();
    let model = ModelChoice {
        provider: "local-mlx".into(),
        id: "local-mlx/parakeet-tdt-0.6b-v3".into(),
        name: "x".into(),
    };
    case.core
        .set_default_model(ModelKind::Voice, model)
        .unwrap();
    let loads = async || {
        let core = case.core.clone();
        let work = tokio::spawn(async move {
            core.dictate(wav(), DictationOptions::default(), Cancel::new(), None)
                .await
        });
        let mut loads = false;
        while !work.is_finished() {
            loads |= case.core.dictation_status().loading;
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        work.await.unwrap().unwrap();
        loads
    };
    assert!(loads().await, "the first one starts it");
    assert!(!loads().await, "the second one finds it");
    assert!(!case.core.dictation_status().loading);
}

impl Case {
    fn cloud(&self, provider: &str, model: &str) {
        let model = ModelChoice {
            provider: provider.into(),
            id: format!("{provider}/{model}"),
            name: "x".into(),
        };
        self.core
            .set_default_model(ModelKind::Voice, model)
            .unwrap();
    }

    /// One second of sound as the recorder gives it, then the end.
    async fn speak(&self, options: DictationOptions) -> Result<Dictation, CoreError> {
        let live = self
            .core
            .listen_live(options.clone())
            .expect("a live model");
        for _ in 0..10 {
            live.send(vec![0; 3_200]);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        self.core
            .dictate(wav(), options, Cancel::new(), Some(live))
            .await
    }

    fn paths(&self) -> Vec<String> {
        let path = |s: &serde_json::Value| {
            s["path"]
                .as_str()
                .unwrap()
                .split('?')
                .next()
                .unwrap()
                .to_owned()
        };
        self.fake.seen().iter().map(path).collect()
    }
}

#[tokio::test]
async fn a_live_dictation_sends_no_file() {
    let case = Case::new();
    case.core.add_vocabulary("Nguyen".into(), None).unwrap();
    case.cloud("deepgram", "nova-3");
    let done = case.speak(DictationOptions::default()).await.unwrap();
    assert_eq!(done.raw, "um send the report tomorrow at nine am");
    assert_eq!(done.text, "Send the report tomorrow at 9 AM.");
    assert_eq!(case.rows(), 1);
    let seen = case.fake.seen();
    assert!(seen[0]["path"].as_str().unwrap().contains("keyterm=Nguyen"));
    let files = seen
        .iter()
        .filter(|s| s["body"]["type"] == "audio/wav")
        .count();
    assert_eq!(files, 0, "{:?}", case.paths());
}

/// The person loses no word: the recording is there.
#[tokio::test]
async fn a_live_connection_that_ends_early_becomes_a_file() {
    let case = Case::new();
    for model in ["nova-3-drops", "nova-3-refused"] {
        case.cloud("deepgram", model);
        let before = case.rows();
        let result = case.speak(DictationOptions::default()).await;
        assert_eq!(
            result.unwrap().text.replace('\n', " "),
            "Send the report tomorrow at 9 AM.",
            "{model}"
        );
        assert_eq!(case.rows(), before + 1);
        let file = case
            .fake
            .seen()
            .into_iter()
            .rev()
            .find(|s| s["body"]["type"] == "audio/wav");
        assert_eq!(
            file.unwrap()["body"]["bytes"],
            wav().len(),
            "{model}: all of it"
        );
    }
}

#[tokio::test]
async fn a_cancel_closes_the_live_connection() {
    let case = Case::new();
    case.cloud("soniox", "mute");
    // During the recording, and during the wait for the text.
    for waits in [false, true] {
        let live = case.core.listen_live(DictationOptions::default()).unwrap();
        live.send(vec![0; 3_200]);
        tokio::time::sleep(Duration::from_millis(100)).await;
        if waits {
            let work = case.core.dictate(
                wav(),
                DictationOptions::default(),
                Cancel::new(),
                Some(live),
            );
            assert!(
                tokio::time::timeout(Duration::from_millis(200), work)
                    .await
                    .is_err()
            );
        } else {
            drop(live);
        }
        let ended = |c: &Case| c.paths().iter().filter(|p| *p == "live").count();
        let count = 1 + usize::from(waits);
        for _ in 0..200 {
            if ended(&case) == count {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(ended(&case), count, "the provider sees the end");
    }
    assert_eq!(case.rows(), 0);
}

/// The name of the app in front leaves this Mac only when a tone needs it.
#[tokio::test]
async fn the_app_in_front_stays_private() {
    let case = Case::new();
    case.cloud("soniox", "stt-rt-v4");
    let options = DictationOptions {
        app_context: Some(r#"{"app":"Private Mail"}"#.into()),
        ..DictationOptions::default()
    };
    let told = || {
        let seen = case.fake.seen();
        let last = seen.iter().rev().find(|s| s["path"] == "live").unwrap();
        last.to_string().contains("Private Mail")
    };
    for (tone, tells) in [(None, false), (Some("formal"), true)] {
        case.core
            .set_setting("cleanup_email_tone".into(), tone.map(Into::into))
            .unwrap();
        case.speak(options.clone()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(told(), tells);
    }
}

#[test]
fn a_model_for_files_has_no_live_connection() {
    let case = Case::new();
    assert!(
        case.core.listen_live(DictationOptions::default()).is_none(),
        "a server"
    );
    case.cloud("elevenlabs", "scribe_v2");
    assert!(
        case.core.listen_live(DictationOptions::default()).is_none(),
        "no key"
    );
}

/// The sound that waits has a limit. After it, the connection ends and the file goes out.
#[tokio::test]
async fn too_much_waiting_sound_becomes_a_file() {
    let case = Case::new();
    case.cloud("openai", "never-transcribe");
    let live = case.core.listen_live(DictationOptions::default()).unwrap();
    let ended = || case.paths().iter().any(|p| p == "live");
    for _ in 0..500 {
        live.send(vec![0; 3_200]);
    }
    // On a busy Mac the connection can take longer.
    for _ in 0..1_000 {
        if case.paths().iter().any(|p| p.starts_with('/')) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!ended(), "500 chunks can wait");
    live.send(vec![0; 3_200]);
    for _ in 0..400 {
        if ended() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(ended(), "one more ends the connection");
    let start = std::time::Instant::now();
    let options = DictationOptions::default();
    let done = case
        .core
        .dictate(wav(), options, Cancel::new(), Some(live))
        .await;
    assert_eq!(
        done.unwrap().text.replace('\n', " "),
        "Send the report tomorrow at 9 AM."
    );
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "no wait for the limit"
    );
}

/// The connection worked and gave nothing. The recording has sound, so the file goes out.
#[tokio::test]
async fn an_empty_live_text_becomes_a_file() {
    let case = Case::new();
    case.cloud("deepgram", "nova-3-empty");
    let done = case.speak(DictationOptions::default()).await.unwrap();
    assert_eq!(
        done.text.replace('\n', " "),
        "Send the report tomorrow at 9 AM."
    );
    let files = case
        .fake
        .seen()
        .into_iter()
        .filter(|s| s["body"]["type"] == "audio/wav");
    let sizes: Vec<_> = files.map(|f| f["body"]["bytes"].clone()).collect();
    assert_eq!(sizes, [wav().len()], "all of it, one time");
}

/// The provider never takes sound: the person waits at most ten seconds from the start.
#[tokio::test]
async fn a_live_connection_that_is_never_ready_becomes_a_file() {
    let case = Case::new();
    case.cloud("openai", "never-transcribe");
    let done = case.speak(DictationOptions::default()).await.unwrap();
    assert_eq!(
        done.text.replace('\n', " "),
        "Send the report tomorrow at 9 AM."
    );
}

/// The folders with the sound of a file, while it works.
fn temporary() -> Vec<std::path::PathBuf> {
    let all = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
    let ours = all.filter(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with("openstyle-import-")
    });
    ours.map(|e| e.path()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_text_of_a_file() {
    let case = Case::new();
    let folder = case._dir.path().join("files");
    std::fs::create_dir(&folder).unwrap();
    let file = |name: &str, bytes: &[u8]| {
        std::fs::write(folder.join(name), bytes).unwrap();
        folder.join(name).to_string_lossy().into_owned()
    };
    // 16 kHz with one channel, so it needs no other program. And one that does.
    let size = 64_000u32;
    let mut plain =
        b"RIFF\x24\xfa\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data"
            .to_vec();
    plain.extend(size.to_le_bytes());
    plain.resize(44 + size as usize, 0);
    let wav = file("A talk.wav", &plain);
    std::fs::write(case._dir.path().join("sound"), &plain).unwrap();
    for (rows, path) in [(1, &wav), (2, &file("A talk.M4A", b"some other sound"))] {
        let done = case
            .core
            .dictate_file(path.clone(), Cancel::new())
            .await
            .unwrap();
        assert_eq!(done.text, "Send the report tomorrow at 9 AM.");
        assert!(done.audio_ms > 0);
        assert_eq!((case.rows(), done.history_id.is_some()), (rows, true));
        assert_eq!(temporary(), Vec::<std::path::PathBuf>::new());
    }
    assert_eq!(std::fs::read(&wav).unwrap(), plain, "the file stays");
    // It is not saved when the person wants no history.
    case.set("history_paused", "true");
    let done = case
        .core
        .dictate_file(wav.clone(), Cancel::new())
        .await
        .unwrap();
    assert_eq!((case.rows(), done.history_id), (2, None));

    let fault = |path: String| {
        let core = case.core.clone();
        async move {
            core.dictate_file(path, Cancel::new())
                .await
                .unwrap_err()
                .to_string()
        }
    };
    for (path, words) in [
        (file("a.pdf", b"x"), "kind"),
        (file("empty.mp3", b""), "sound"),
        (
            folder.join("gone.mp3").to_string_lossy().into_owned(),
            "file",
        ),
    ] {
        let why = fault(path).await;
        assert!(why.to_lowercase().contains(words), "{why}");
    }
    std::fs::write(case._dir.path().join("ffmpeg.mode"), "fail").unwrap();
    let why = fault(file("b.mp3", b"x")).await;
    assert_eq!(why, "This file has no sound that Openstyle can read.");

    // A cancel: before the call, while the other program works, and while the model hears it.
    let early = Cancel::new();
    early.cancel();
    let end = case.core.dictate_file(wav.clone(), early).await;
    assert!(matches!(end, Err(CoreError::Cancelled)));
    std::fs::write(case._dir.path().join("ffmpeg.mode"), "wait").unwrap();
    case.set("history_paused", "false");
    for (path, model) in [(file("c.mp3", b"x"), "speech"), (wav, "slow")] {
        case.model(ModelKind::Voice, model);
        let (core, cancel) = (case.core.clone(), Cancel::new());
        let (own, began) = (cancel.clone(), std::time::Instant::now());
        let work = tokio::spawn(async move { core.dictate_file(path, own).await });
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(!work.is_finished(), "{model}");
        cancel.cancel();
        assert!(matches!(work.await.unwrap(), Err(CoreError::Cancelled)));
        assert!(began.elapsed() < Duration::from_secs(5));
        assert_eq!((case.rows(), temporary().len()), (2, 0));
    }
}
