//! The program for the MLX models: its download, its check, its place next to that of the Electron app, and its renewal.

mod common;

use common::Fake;
use openstyle_core::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: String) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
        Ok(())
    }
}

/// An archive as the release has it. The program in it is the false worker.
fn archive(folder: &Path, program: Option<&str>) -> Vec<u8> {
    let inside = folder.join("mlx_asr_worker");
    fs::create_dir_all(&inside).unwrap();
    if let Some(program) = program {
        let _ = fs::remove_file(inside.join("mlx_asr_worker"));
        std::os::unix::fs::symlink(program, inside.join("mlx_asr_worker")).unwrap();
    }
    let file = folder.join("worker.tar.gz");
    let done = Command::new("/usr/bin/tar")
        .args([
            "-czf".as_ref(),
            file.as_os_str(),
            "-C".as_ref(),
            folder.as_os_str(),
            "mlx_asr_worker".as_ref(),
        ])
        .status();
    assert!(done.unwrap().success());
    fs::read(file).unwrap()
}

/// Gives these bytes to each question, and counts them.
fn serve(bytes: Vec<u8>) -> (String, Arc<AtomicUsize>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://{}/mlx_asr_worker.tar.gz",
        server.local_addr().unwrap()
    );
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let mut stream = stream.unwrap();
            let _ = stream.read(&mut [0; 4096]);
            seen.fetch_add(1, SeqCst);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            let _ = stream
                .write_all(head.as_bytes())
                .and_then(|()| stream.write_all(&bytes));
        }
    });
    (url, count)
}

struct Case {
    dir: tempfile::TempDir,
    fake: Fake,
}

impl Case {
    fn new() -> Self {
        let case = Self {
            dir: tempfile::tempdir().unwrap(),
            fake: Fake::start(),
        };
        fs::create_dir(case.path("make")).unwrap();
        case
    }
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn place(&self) -> PathBuf {
        self.path("cache/mlx-asr/runtime/darwin-arm64")
    }
    fn release(&self, version: &str, url: &str, bytes: &[u8]) {
        let sha256: String = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let text = serde_json::json!({ "version": version, "url": url, "sha256": sha256, "size": bytes.len() });
        fs::write(self.path("worker.json"), text.to_string()).unwrap();
    }
    fn open(&self) -> Arc<OpenstyleCore> {
        let text = |name: &str| Some(self.path(name).to_string_lossy().into_owned());
        let programs = Programs {
            false_cloud: Some(format!("{}/v1", self.fake.url)),
            hf_home: text("models"),
            mlx_release: text("worker.json"),
            mlx_cache: text("cache/mlx-asr"),
            ..Programs::default()
        };
        let vec0 = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
        );
        OpenstyleCore::new(
            text("data").unwrap(),
            vec0.into(),
            programs,
            Arc::new(NoSecrets),
        )
        .unwrap()
    }
}

const ID: &str = "local-mlx/qwen3-0.6b-8bit";

fn state(core: &OpenstyleCore) -> ModelState {
    let all = core.models().unwrap();
    all.into_iter().find(|m| m.choice.id == ID).unwrap().state
}

fn ended(core: &OpenstyleCore) -> ModelState {
    let began = Instant::now();
    loop {
        match state(core) {
            ModelState::Downloading { .. } if began.elapsed() < Duration::from_secs(30) => {
                std::thread::sleep(Duration::from_millis(5));
            }
            state => return state,
        }
    }
}

fn wav() -> Vec<u8> {
    [b"RIFF....WAVE".as_slice(), &[0; 32 + 64_000]].concat()
}

#[test]
fn a_model_brings_its_program_and_works() {
    let case = Case::new();
    let bytes = archive(&case.path("make"), Some(common::PROGRAM));
    let (url, count) = serve(bytes.clone());
    case.release("one", &url, &bytes);
    let core = case.open();
    assert_eq!(state(&core), ModelState::NotDownloaded);
    core.download_model("local-mlx".into(), ID.into()).unwrap();
    assert_eq!(ended(&core), ModelState::Ready);
    let about: serde_json::Value =
        serde_json::from_slice(&fs::read(case.place().join("metadata.json")).unwrap()).unwrap();
    assert_eq!(
        [&about["workerVersion"], &about["sourceUrl"]],
        ["one", &url]
    );
    assert!(about["downloadedAt"].is_string());
    // Nothing else stays in the folder.
    let left: Vec<_> = fs::read_dir(case.path("cache/mlx-asr"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["runtime"]);

    let model = ModelChoice {
        provider: "local-mlx".into(),
        id: ID.into(),
        name: "Qwen".into(),
    };
    core.set_default_model(ModelKind::Voice, model).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let heard = rt
        .block_on(core.dictate(wav(), DictationOptions::default(), Cancel::new(), None))
        .unwrap();
    assert!(!heard.raw.is_empty());
    core.stop();

    // The same version again, and another model: no second download.
    let core = case.open();
    assert_eq!(state(&core), ModelState::Ready);
    core.download_model(
        "local-mlx-llm".into(),
        "local-mlx-llm/gemma-4-e2b-qat-4bit".into(),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    core.stop();
    assert_eq!(count.load(SeqCst), 1);
}

#[test]
fn another_content_never_gets_its_place() {
    let case = Case::new();
    let bytes = archive(&case.path("make"), Some(common::PROGRAM));
    let mut wrong = bytes.clone();
    *wrong.last_mut().unwrap() ^= 1;
    let (url, _) = serve(wrong);
    case.release("one", &url, &bytes);
    let core = case.open();
    core.download_model("local-mlx".into(), ID.into()).unwrap();
    let ModelState::Failed { text } = ended(&core) else {
        panic!("it is there")
    };
    assert!(text.contains("arrived with an error"), "{text}");
    assert!(!case.place().exists());
    core.stop();

    // The right content, but without the program in it.
    fs::remove_dir_all(case.path("make")).unwrap();
    let empty = archive(&case.path("make"), None);
    let (url, _) = serve(empty.clone());
    case.release("one", &url, &empty);
    let core = case.open();
    core.download_model("local-mlx".into(), ID.into()).unwrap();
    assert!(matches!(ended(&core), ModelState::Failed { .. }));
    assert!(!case.place().exists());
    core.stop();

    // A file of the app that is not good: the build has no such models, and nothing crashes.
    for text in [
        "",
        "{}",
        r#"{"version":"1","url":"http://x","sha256":"short","size":5}"#,
    ] {
        fs::write(case.path("worker.json"), text).unwrap();
        let core = case.open();
        let all = core.models().unwrap();
        assert!(
            !all.iter().find(|m| m.choice.id == ID).unwrap().runs_here,
            "{text}"
        );
        core.stop();
    }
}

/// The Electron app left an older program. The app takes the new one by itself, because the person uses such a model.
#[test]
fn the_program_renews_itself_after_an_update() {
    let case = Case::new();
    let old = case.place().join("mlx_asr_worker");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("mlx_asr_worker"), "old").unwrap();
    fs::write(
        case.place().join("metadata.json"),
        r#"{"downloadedAt":"","sourceUrl":"","workerVersion":"old","syncedAppVersion":"3.3.0"}"#,
    )
    .unwrap();
    common::add_model(&case.path("models"), common::ASR[1]);
    let bytes = archive(&case.path("make"), Some(common::PROGRAM));
    let (url, count) = serve(bytes.clone());
    case.release("new", &url, &bytes);

    // Nobody chose such a model, so nothing downloads.
    let core = case.open();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        (count.load(SeqCst), state(&core)),
        (0, ModelState::NotDownloaded)
    );
    let model = ModelChoice {
        provider: "local-mlx".into(),
        id: ID.into(),
        name: "Qwen".into(),
    };
    core.set_default_model(ModelKind::Voice, model).unwrap();
    // The old program never runs.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let fault = rt
        .block_on(core.dictate(wav(), DictationOptions::default(), Cancel::new(), None))
        .unwrap_err();
    assert!(fault.to_string().contains("not complete"), "{fault}");
    core.stop();

    let core = case.open();
    assert_eq!(ended(&core), ModelState::Ready);
    assert_eq!(count.load(SeqCst), 1);
    assert!(
        rt.block_on(core.dictate(wav(), DictationOptions::default(), Cancel::new(), None))
            .is_ok()
    );
    core.stop();
}

/// The app carries the archive itself. Then it needs no network for the program.
#[test]
fn the_archive_in_the_app() {
    let case = Case::new();
    let bytes = archive(&case.path("make"), Some(common::PROGRAM));
    common::add_model(&case.path("models"), common::ASR[1]);
    let model = ModelChoice {
        provider: "local-mlx".into(),
        id: ID.into(),
        name: "Qwen".into(),
    };
    for damaged in [true, false] {
        let mut own = bytes.clone();
        own[40] ^= u8::from(damaged);
        fs::write(case.path("inside.tar.gz"), own).unwrap();
        case.release("one", "inside.tar.gz", &bytes);
        let core = case.open();
        core.set_default_model(ModelKind::Voice, model.clone())
            .unwrap();
        core.download_model("local-mlx".into(), ID.into()).unwrap();
        match ended(&core) {
            ModelState::Failed { text } if damaged => assert!(text.contains("damaged"), "{text}"),
            ModelState::Ready if !damaged => {}
            state => panic!("{damaged} {state:?}"),
        }
        assert_eq!(case.place().exists(), !damaged);
        assert!(case.path("inside.tar.gz").is_file(), "it stays in the app");
        core.stop();
    }
    // The name cannot lead out of the app, and a missing one is no program.
    for name in ["../inside.tar.gz", "gone.tar.gz"] {
        let folder = case.path("app");
        let _ = fs::create_dir(&folder);
        case.release("one", name, &bytes);
        fs::rename(case.path("worker.json"), folder.join("worker.json")).unwrap();
        let file = folder.join("worker.json");
        assert!(openstyle_providers::worker::Release::read(&file).is_none());
    }
}

/// The core of the real app in the folder of the Electron app. Each other build still refuses it.
#[test]
fn only_the_real_app_takes_the_data() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    fs::create_dir(&data).unwrap();
    let made = Command::new("node")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/electron-db/electron-db.mjs"
        ))
        .arg("make")
        .arg(data.join("freestyle.db"))
        .env("TMPDIR", std::env::temp_dir())
        .status();
    assert!(made.unwrap().success());
    let open = |takes_over| {
        let vec0 = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
        );
        let programs = Programs {
            takes_over,
            ..Programs::default()
        };
        OpenstyleCore::new(
            data.to_string_lossy().into_owned(),
            vec0.into(),
            programs,
            Arc::new(NoSecrets),
        )
    };
    assert!(
        open(false)
            .err()
            .unwrap()
            .to_string()
            .contains("released app")
    );
    for _ in 0..2 {
        let core = open(true).unwrap();
        assert!(core.meetings(MeetingsIn::All, 5, 0).unwrap().total > 0);
        assert_eq!(
            core.setting("native_setup_done".into()).unwrap().as_deref(),
            Some("true")
        );
        core.stop();
    }
    let sql = "UPDATE schema_version SET version = 50; DELETE FROM settings";
    fs::remove_file(data.join("openstyle-native.sqlite")).unwrap();
    let done = Command::new("/usr/bin/sqlite3")
        .arg(data.join("freestyle.db"))
        .arg(sql)
        .status();
    assert!(done.unwrap().success());
    let fault = open(true).err().unwrap().to_string();
    assert!(
        fault.contains("Install Openstyle 3.3.0, open it once"),
        "{fault}"
    );
}

/// By hand, with the GPU lock: the programs of a built app and real models, on a sentence of the voice of macOS.
///   OPENSTYLE_APP=<Openstyle.app> OPENSTYLE_COREML=<folder with the Core ML models> cargo nextest run -p fake-providers
///   --test worker --run-ignored only the_programs_of_the_app --no-capture
#[test]
#[ignore = "needs a built app, real models and the GPU"]
fn the_programs_of_the_app_hear_a_sentence() {
    let app = PathBuf::from(std::env::var("OPENSTYLE_APP").unwrap()).join("Contents");
    let dir = tempfile::tempdir().unwrap();
    let text = |path: PathBuf| path.to_string_lossy().into_owned();
    let (speech, sound) = (dir.path().join("say.aiff"), dir.path().join("say.wav"));
    let said = Command::new("/usr/bin/say")
        .args(["-v", "Samantha", "-o"])
        .arg(&speech)
        .arg("The quick brown fox jumps over the lazy dog.")
        .status();
    assert!(said.unwrap().success());
    let made = Command::new("/usr/bin/afconvert")
        .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
        .args([&speech, &sound])
        .status();
    assert!(made.unwrap().success());
    let cache = |name: &str| Some(text(dir.path().join("cache").join(name)));
    let programs = Programs {
        mlx_release: Some(text(app.join("Resources/mlx-worker/mlx-worker.json"))),
        mlx_cache: cache("mlx-asr"),
        whisper_server: Some(text(app.join("Helpers/whisper-server"))),
        whisper_models: cache("whisper-models"),
        coreml_worker: Some(text(app.join("Helpers/coreml-asr"))),
        coreml_models: std::env::var("OPENSTYLE_COREML").ok(),
        ffmpeg: Some(text(app.join("Helpers/ffmpeg"))),
        hf_home: cache("huggingface"),
        ..Programs::default()
    };
    let vec0 = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
    );
    let data = text(dir.path().join("data"));
    let core = OpenstyleCore::new(data, vec0.into(), programs, Arc::new(NoSecrets)).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    for id in std::env::var("OPENSTYLE_MODELS").unwrap().split(',') {
        let provider = id.split('/').next().unwrap();
        let began = Instant::now();
        let state = || {
            let all = core.models().unwrap();
            all.into_iter()
                .find(|m| m.choice.id == id)
                .unwrap_or_else(|| panic!("no model {id}"))
                .state
        };
        if state() != ModelState::Ready {
            core.download_model(provider.into(), id.into()).unwrap();
        }
        while let ModelState::Downloading { .. } = state() {
            assert!(
                began.elapsed() < Duration::from_secs(400),
                "{id}: {:?}",
                state()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(state(), ModelState::Ready, "{id}");
        let there = began.elapsed();
        let model = ModelChoice {
            provider: provider.into(),
            id: id.into(),
            name: id.into(),
        };
        core.set_default_model(ModelKind::Voice, model).unwrap();
        let heard = rt
            .block_on(core.dictate(
                fs::read(&sound).unwrap(),
                DictationOptions::default(),
                Cancel::new(),
                None,
            ))
            .unwrap();
        println!(
            "{id}: {:?} (ready {there:?}, all {:?})",
            heard.raw,
            began.elapsed()
        );
        assert!(
            heard.raw.to_lowercase().contains("brown fox"),
            "{id}: {}",
            heard.raw
        );
        // The same from a file that needs the converter of the app.
        let small = speech.with_extension("m4a");
        let made = Command::new("/usr/bin/afconvert")
            .args(["-f", "m4af", "-d", "aac"])
            .args([&speech, &small])
            .status();
        assert!(made.unwrap().success());
        let file = rt
            .block_on(core.dictate_file(text(small), Cancel::new()))
            .unwrap();
        assert!(file.raw.to_lowercase().contains("fox"), "{}", file.raw);
    }
    core.stop();
}
