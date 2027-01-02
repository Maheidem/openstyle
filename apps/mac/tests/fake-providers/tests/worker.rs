//! The program for the MLX models: its download, its check, its place next to that of the Electron app, and its renewal.

mod common;

use common::Fake;
use flate2::{Compression, write::GzEncoder};
use openstyle_core::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tar::EntryType::{self, Directory, Link, Regular, Symlink};

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: String) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
        Ok(())
    }
}

/// One entry: its path, its kind, and its content or the target of its link.
type Entry<'a> = (&'a str, EntryType, &'a [u8]);

/// An archive with exactly these entries, also with those that no tool writes.
fn pack(entries: &[Entry]) -> Vec<u8> {
    let mut all = tar::Builder::new(GzEncoder::new(vec![], Compression::fast()));
    for (path, kind, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
        header.set_entry_type(*kind);
        header.set_mode(0o755);
        let is_file = *kind == EntryType::Regular;
        if !is_file {
            header.as_old_mut().linkname[..data.len()].copy_from_slice(data);
        }
        let data = if is_file { *data } else { &[] };
        header.set_size(data.len() as u64);
        header.set_cksum();
        all.append(&header, data).unwrap();
    }
    all.into_inner().unwrap().finish().unwrap()
}

/// The false worker as a file, with a library and a link to it as in the real archive.
fn archive() -> Vec<u8> {
    let program = fs::read(common::PROGRAM).unwrap();
    pack(&[
        ("mlx_asr_worker/", Directory, b""),
        ("mlx_asr_worker/mlx_asr_worker", Regular, &program),
        ("mlx_asr_worker/_internal/", Directory, b""),
        (
            "mlx_asr_worker/_internal/libmlx.dylib",
            Symlink,
            b"mlx/lib/libmlx.dylib",
        ),
        (
            "mlx_asr_worker/_internal/mlx/lib/back",
            Symlink,
            b"../../mlx",
        ),
        (
            "mlx_asr_worker/_internal/mlx/lib/libmlx.dylib",
            Regular,
            b"library",
        ),
    ])
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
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
        Self {
            dir: tempfile::tempdir().unwrap(),
            fake: Fake::start(),
        }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn place(&self) -> PathBuf {
        self.path("cache/mlx-asr/runtime/darwin-arm64")
    }
    fn release(&self, version: &str, url: &str, bytes: &[u8]) {
        let program = sha256(&fs::read(common::PROGRAM).unwrap());
        let text = serde_json::json!({ "version": version, "url": url, "sha256": sha256(bytes), "size": bytes.len(), "program_sha256": program });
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
    let bytes = archive();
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
    let bytes = archive();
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
    let empty = pack(&[("mlx_asr_worker/", Directory, b"")]);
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

/// The release names these archives with their right SHA-256, and still nothing of them gets its place or runs.
#[test]
fn a_dangerous_archive_never_gets_its_place() {
    let case = Case::new();
    let (ran, outside) = (case.path("ran"), case.path("outside.sh"));
    fs::write(&outside, format!("#!/bin/sh\ntouch '{}'\n", ran.display())).unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o755)).unwrap();
    let outside = outside.to_string_lossy().into_owned();
    let program = fs::read(common::PROGRAM).unwrap();
    let good: Entry = ("mlx_asr_worker/mlx_asr_worker", Regular, &program);
    let inside = "mlx_asr_worker/_internal/link";
    let cases: Vec<(&str, Vec<Entry>)> = vec![
        (
            "the program is a link",
            vec![("mlx_asr_worker/mlx_asr_worker", Symlink, outside.as_bytes())],
        ),
        (
            "the program is a link inside",
            vec![
                ("mlx_asr_worker/_internal/a", Regular, &program),
                ("mlx_asr_worker/mlx_asr_worker", Symlink, b"_internal/a"),
            ],
        ),
        (
            "the folder is a link",
            vec![("mlx_asr_worker", Symlink, b"/tmp"), good],
        ),
        (
            "an absolute link",
            vec![good, (inside, Symlink, outside.as_bytes())],
        ),
        (
            "a link up",
            vec![good, (inside, Symlink, b"../../../outside.sh")],
        ),
        (
            "a link to the program",
            vec![good, (inside, Symlink, b"../mlx_asr_worker")],
        ),
        ("a link to nothing", vec![good, (inside, Symlink, b"gone")]),
        (
            "a link beside the libraries",
            vec![good, ("mlx_asr_worker/link", Symlink, b"_internal")],
        ),
        // By its words the second one stays inside, but the first one moves it.
        (
            "two links",
            vec![
                good,
                ("mlx_asr_worker/_internal/a/b/", Directory, b""),
                ("mlx_asr_worker/_internal/a/b/up", Symlink, b"../.."),
                (
                    "mlx_asr_worker/_internal/a/b/out",
                    Symlink,
                    b"up/../mlx_asr_worker",
                ),
            ],
        ),
        (
            "a file through a link",
            vec![
                good,
                (inside, Symlink, b"."),
                ("mlx_asr_worker/_internal/link/file", Regular, b"x"),
            ],
        ),
        (
            "a file through a link with other letters",
            vec![
                good,
                (inside, Symlink, b"."),
                ("mlx_asr_worker/_internal/LINK/file", Regular, b"x"),
            ],
        ),
        ("a path twice", vec![good, good]),
        (
            "a hard link",
            vec![good, (inside, Link, b"mlx_asr_worker/mlx_asr_worker")],
        ),
        ("a pipe", vec![good, (inside, EntryType::Fifo, b"")]),
        ("a device", vec![good, (inside, EntryType::Char, b"")]),
        (
            "a path up",
            vec![good, ("mlx_asr_worker/../../evil", Regular, b"x")],
        ),
        (
            "an absolute path",
            vec![good, ("/tmp/openstyle-evil", Regular, b"x")],
        ),
        ("another folder", vec![good, ("more/file", Regular, b"x")]),
        (
            "another program",
            vec![("mlx_asr_worker/mlx_asr_worker", Regular, b"#!/bin/sh\n")],
        ),
    ];
    for (what, entries) in cases {
        let bytes = pack(&entries);
        let (url, _) = serve(bytes.clone());
        case.release("one", &url, &bytes);
        let core = case.open();
        core.download_model("local-mlx".into(), ID.into()).unwrap();
        let ModelState::Failed { text } = ended(&core) else {
            panic!("{what}: it is there")
        };
        assert!(text.contains("has not all its files"), "{what}: {text}");
        let model = ModelChoice {
            provider: "local-mlx".into(),
            id: ID.into(),
            name: "Qwen".into(),
        };
        core.set_default_model(ModelKind::Voice, model).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        assert!(
            rt.block_on(core.dictate(wav(), DictationOptions::default(), Cancel::new(), None))
                .is_err(),
            "{what}"
        );
        core.stop();
        assert!(!case.place().exists(), "{what}");
        assert!(!ran.exists(), "{what}: it ran");
        // Nothing stays, and nothing is outside.
        let left: Vec<_> = fs::read_dir(case.path("cache/mlx-asr"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(left.iter().all(|n| n == "runtime"), "{what}: {left:?}");
        assert!(
            !case.path("cache/evil").exists() && !Path::new("/tmp/openstyle-evil").exists(),
            "{what}"
        );
    }
}

/// Somebody changes the program that is there, and leaves `metadata.json` as it is. It never runs, and a download repairs it.
#[test]
fn a_changed_program_does_not_run() {
    let case = Case::new();
    let bytes = archive();
    let (url, count) = serve(bytes.clone());
    case.release("one", &url, &bytes);
    let (ran, outside) = (case.path("ran"), case.path("outside.sh"));
    let script = format!("#!/bin/sh\ntouch '{}'\n", ran.display());
    fs::write(&outside, &script).unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o755)).unwrap();
    let folder = case.place().join("mlx_asr_worker");
    let program = folder.join("mlx_asr_worker");
    let link = |to: &Path, at: &Path| std::os::unix::fs::symlink(to, at);
    let changes: [(&str, &dyn Fn()); 6] = [
        ("content", &|| fs::write(&program, &script).unwrap()),
        ("link", &|| {
            fs::remove_file(&program).unwrap();
            link(&outside, &program).unwrap();
        }),
        ("hard link", &|| {
            fs::hard_link(&program, case.path("second")).unwrap()
        }),
        ("not executable", &|| {
            fs::set_permissions(&program, fs::Permissions::from_mode(0o644)).unwrap()
        }),
        ("folder", &|| {
            fs::rename(&folder, case.path("moved")).unwrap();
            link(&case.path("moved"), &folder).unwrap();
        }),
        ("library", &|| {
            let library = folder.join("_internal/libmlx.dylib");
            fs::remove_file(&library).unwrap();
            link(&outside, &library).unwrap();
            // A running app looks at the libraries again only when the program changed too. A new start always looks.
            fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        }),
    ];
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hear = |core: &OpenstyleCore| {
        rt.block_on(core.dictate(wav(), DictationOptions::default(), Cancel::new(), None))
    };
    for (at, (what, change)) in changes.into_iter().enumerate() {
        let core = case.open();
        core.download_model("local-mlx".into(), ID.into()).unwrap();
        assert_eq!(ended(&core), ModelState::Ready, "{what}");
        assert_eq!(
            count.load(SeqCst),
            at + 1,
            "{what}: one download for each repair"
        );
        let model = ModelChoice {
            provider: "local-mlx".into(),
            id: ID.into(),
            name: "Qwen".into(),
        };
        core.set_default_model(ModelKind::Voice, model).unwrap();
        // The app knows the good one already, and nothing started yet.
        change();
        assert_eq!(state(&core), ModelState::NotDownloaded, "{what}");
        let fault = hear(&core).unwrap_err().to_string();
        assert!(fault.contains("not complete"), "{what}: {fault}");
        core.stop();
        assert!(!ran.exists(), "{what}: it ran");
        let _ = fs::remove_dir_all(case.path("moved"));
        // No repair by itself in this test.
        let sql = "DELETE FROM model_configs; DELETE FROM settings";
        let file = case.path("data/openstyle-native.sqlite");
        let _ = Command::new("/usr/bin/sqlite3").arg(file).arg(sql).status();
    }
    let core = case.open();
    core.download_model("local-mlx".into(), ID.into()).unwrap();
    assert_eq!(ended(&core), ModelState::Ready);
    core.stop();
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
    let bytes = archive();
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
    let bytes = archive();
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

/// By hand, with the archive that scripts/build_mlx_asr_worker.sh made and the file of scripts/worker. It runs no model.
///   OPENSTYLE_WORKER=<build/mlx-worker/mlx-worker.json> cargo nextest run -p fake-providers --test worker
///   --run-ignored only the_real_archive --no-capture
#[test]
#[ignore = "needs the real archive"]
fn the_real_archive_gets_its_place() {
    let case = Case::new();
    let from = PathBuf::from(std::env::var("OPENSTYLE_WORKER").unwrap());
    fs::copy(&from, case.path("worker.json")).unwrap();
    fs::copy(
        from.with_file_name("worker.tar.gz"),
        case.path("worker.tar.gz"),
    )
    .unwrap();
    let core = case.open();
    let began = Instant::now();
    core.download_model("local-mlx".into(), ID.into()).unwrap();
    assert_eq!(ended(&core), ModelState::Ready);
    println!("there after {:?}", began.elapsed());
    let began = Instant::now();
    (0..20).for_each(|_| assert_eq!(state(&core), ModelState::Ready));
    println!("20 looks at all models: {:?}", began.elapsed());
    core.stop();
    let core = case.open();
    let began = Instant::now();
    assert_eq!(state(&core), ModelState::Ready);
    println!("first look after a new start: {:?}", began.elapsed());
    core.stop();
    let links = |folder: &Path| {
        let out = Command::new("/usr/bin/find")
            .arg(folder)
            .args(["-type", "l"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().lines().count()
    };
    assert_eq!(links(&case.place()), 23);
}
