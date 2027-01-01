//! Models, servers, keys and tones through the API that Swift uses, with a false Hugging Face.

mod common;

use common::{Fake, PROGRAM};
use openstyle_core::*;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

#[derive(Default)]
struct Secrets(Mutex<HashMap<String, String>>, AtomicBool, AtomicBool);

impl Secrets {
    /// As a Keychain that is locked.
    fn fails(&self, on: bool) {
        self.1.store(on, Relaxed);
    }
    /// It takes a secret, and does not remove one.
    fn keeps(&self, on: bool) {
        self.2.store(on, Relaxed);
    }
    fn answer(&self) -> Result<(), CoreError> {
        let text = "The Keychain does not answer.".into();
        match self.1.load(Relaxed) {
            true => Err(CoreError::Setup { text }),
            false => Ok(()),
        }
    }
    fn at(&self, name: &str) -> Option<String> {
        self.0.lock().unwrap().get(name).cloned()
    }
}
impl SecretStore for Secrets {
    fn get(&self, name: String) -> Result<Option<String>, CoreError> {
        self.answer()?;
        let secret = { self.0.lock().unwrap().get(&name).cloned() };
        Ok(secret)
    }
    fn set(&self, name: String, value: Option<String>) -> Result<(), CoreError> {
        self.answer()?;
        if value.is_none() && self.2.load(Relaxed) {
            let text = "The Keychain is locked.".into();
            return Err(CoreError::Setup { text });
        }
        let mut all = self.0.lock().unwrap();
        match value {
            Some(value) => all.insert(name, value),
            None => all.remove(&name),
        };
        Ok(())
    }
}

struct Case {
    dir: tempfile::TempDir,
    fake: Fake,
    core: Arc<OpenstyleCore>,
    secrets: Arc<Secrets>,
}

impl Case {
    fn new() -> Self {
        Self::with(false)
    }

    fn with(real: bool) -> Self {
        let (dir, fake) = (tempfile::tempdir().unwrap(), Fake::start());
        let vec0 = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
        );
        let at = |name: &str| Some(dir.path().join(name).to_string_lossy().into_owned());
        let programs = Programs {
            false_cloud: (!real).then(|| format!("{}/v1", fake.url)),
            mlx_worker: Some(PROGRAM.into()),
            coreml_worker: Some(PROGRAM.into()),
            whisper_models: at("whisper"),
            coreml_models: at("coreml"),
            hf_home: at("hf"),
            ..Programs::default()
        };
        let secrets = Arc::new(Secrets::default());
        let data = at("data").unwrap();
        let core = OpenstyleCore::new(data, vec0.into(), programs, secrets.clone()).unwrap();
        Self {
            dir,
            fake,
            core,
            secrets,
        }
    }

    fn entry(&self, id: &str) -> Option<ModelEntry> {
        let all = self.core.models().unwrap();
        all.into_iter().find(|m| m.choice.id == id)
    }
    fn state(&self, id: &str) -> ModelState {
        self.entry(id).unwrap().state
    }
    fn start(&self, id: &str) {
        let provider = id.split_once('/').unwrap().0;
        self.core
            .download_model(provider.into(), id.into())
            .unwrap();
    }
    fn cancel(&self, id: &str) -> bool {
        let provider = id.split_once('/').unwrap().0;
        self.core.cancel_download(provider.into(), id.into())
    }
    /// The state after the download.
    async fn end(&self, id: &str) -> ModelState {
        for _ in 0..4_000 {
            let state = self.state(id);
            if !matches!(state, ModelState::Downloading { .. }) {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("{id} does not end")
    }
    async fn half(&self, id: &str) {
        for _ in 0..1_000 {
            if matches!(self.state(id), ModelState::Downloading { done, .. } if done > 100_000) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("{id} does not start")
    }
    fn files(&self) -> Vec<String> {
        fn walk(folder: &Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                match entry.file_type().unwrap().is_dir() {
                    true => walk(&entry.path(), out),
                    false => out.push(entry.path()),
                }
            }
        }
        let mut out = vec![];
        for part in ["hf", "whisper", "coreml"] {
            walk(&self.dir.path().join(part), &mut out);
        }
        let name = |p: PathBuf| {
            p.strip_prefix(self.dir.path())
                .unwrap()
                .display()
                .to_string()
        };
        let mut out: Vec<_> = out.into_iter().map(name).collect();
        out.sort();
        out
    }
}

const VOICE: &str = "local-mlx/qwen3-0.6b-8bit";
const LLM: &str = "local-mlx-llm/gemma-4-e4b-qat-4bit";
const WHISPER: &str = "local-whisper/tiny-q5_1";
const PARAKEET: &str = "local-coreml/parakeet-tdt-0.6b-v3-coreml";

#[tokio::test]
async fn a_model_of_hugging_face() {
    let case = Case::new();
    assert_eq!(case.state(VOICE), ModelState::NotDownloaded);
    case.start(VOICE);
    case.start(VOICE); // a second click
    assert_eq!(case.end(VOICE).await, ModelState::Ready);
    let version = "hf/hub/models--mlx-community--Qwen3-ASR-0.6B-8bit/snapshots/0123456789abcdef0123456789abcdef01234567";
    let version = case.dir.path().join(version);
    // The layout of the Hugging Face tools: links to the content, also from a folder in it.
    for (file, size) in [
        ("model.safetensors", 300_000),
        ("optiq/mtp.safetensors", 5_000),
    ] {
        let file = version.join(file);
        assert!(file.is_symlink());
        assert_eq!(std::fs::read(file).unwrap().len(), size);
    }
    assert!(!case.files().iter().any(|f| f.contains("openstyle-part")));

    // The other folder of a language model, and only the files that mlx-lm loads.
    case.start(LLM);
    assert_eq!(case.end(LLM).await, ModelState::Ready);
    let files = case.files();
    let of = |name: &str| {
        files
            .iter()
            .filter(|f| f.contains(name))
            .collect::<Vec<_>>()
    };
    assert!(!of("gemma-4-E4B-it-assistant").is_empty(), "{files:?}");
    let own = of("gemma-4-E4B-it-qat");
    assert!(
        own.iter().any(|f| f.ends_with("/model.safetensors")),
        "{own:?}"
    );
    assert!(
        !own.iter()
            .any(|f| f.ends_with(".md") || f.contains("optiq")),
        "{own:?}"
    );
}

#[tokio::test]
async fn a_whisper_file_and_a_core_ml_folder() {
    let case = Case::new();
    // An old model is only in the list of those who have it.
    assert_eq!(case.entry(WHISPER), None);
    case.start(WHISPER);
    for _ in 0..4_000 {
        if case.entry(WHISPER).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(case.state(WHISPER), ModelState::Ready);
    assert!(
        !case.entry(WHISPER).unwrap().runs_here,
        "no Whisper program"
    );
    case.start(PARAKEET);
    assert_eq!(case.end(PARAKEET).await, ModelState::Ready);
    let folder = "coreml/parakeet-tdt-0.6b-v3-coreml";
    let expected = [
        format!("{folder}/.ready.json"),
        format!("{folder}/Encoder.mlmodelc/100%41 of it.json"),
        format!("{folder}/Encoder.mlmodelc/weights/weight.bin"),
        format!("{folder}/config.json"),
        "whisper/ggml-tiny-q5_1.bin".into(),
    ];
    assert_eq!(case.files(), expected);
    // Its archive is not the one that this app knows.
    let nano = "local-coreml/cohere-2-nano-coreml";
    case.start(nano);
    let ModelState::Failed { text } = case.end(nano).await else {
        panic!("not refused")
    };
    assert!(text.contains("Update Openstyle"), "{text}");
}

/// The folder belongs to more programs than this one: nothing that was there goes away.
#[tokio::test]
async fn a_cancel_removes_only_its_own_file() {
    let case = Case::new();
    let repo = "hf/hub/models--mlx-community--Qwen3-ASR-0.6B-8bit";
    let other = case.dir.path().join(repo).join("blobs/of-another-program");
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    std::fs::write(&other, "x").unwrap();
    case.fake.hub("slow");
    case.start(VOICE);
    case.half(VOICE).await;
    let ModelState::Downloading { total, .. } = case.state(VOICE) else {
        panic!("not on its way")
    };
    assert_eq!(total, 305_030);
    assert!(case.cancel(VOICE));
    assert!(!case.cancel(VOICE), "there is none any more");
    assert_eq!(case.state(VOICE), ModelState::NotDownloaded);
    for _ in 0..400 {
        if !case.files().iter().any(|f| f.contains("openstyle-part")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(!case.files().iter().any(|f| f.contains("openstyle-part")));
    assert!(other.exists());
    case.fake.hub("ok");
    case.start(VOICE);
    assert_eq!(case.end(VOICE).await, ModelState::Ready);
    assert!(other.exists());
}

#[tokio::test]
async fn downloads_that_go_wrong() {
    let case = Case::new();
    for (mode, reason) in [
        ("html", "web page"),
        (
            "gone",
            "This model is not there any more. Update Openstyle.",
        ),
        ("wrong", "arrived with an error"),
        ("evil", "not valid"),
        ("question", "not valid"),
        ("hash", "not valid"),
        ("control", "not valid"),
        ("endless-list", "too long"),
        ("endless", "arrived with an error"),
        ("to-http", "does not trust"),
        ("to-private", "does not trust"),
        ("to-this-mac", "does not trust"),
        ("around", "does not trust"),
    ] {
        case.fake.hub(mode);
        case.start(VOICE);
        let state = case.end(VOICE).await;
        let ModelState::Failed { text } = &state else {
            panic!("{mode}: {state:?}")
        };
        assert!(text.contains(reason), "{mode}: {text}");
    }
    assert!(!case.dir.path().join("evil").exists());
    // The person closes the message.
    assert!(case.cancel(VOICE));
    assert_eq!(case.state(VOICE), ModelState::NotDownloaded);
    // A lost connection is tried again without a word.
    case.fake.hub("drops");
    case.start(VOICE);
    assert_eq!(case.end(VOICE).await, ModelState::Ready);
    let unknown = case
        .core
        .download_model("local-mlx".into(), "local-mlx/x".into());
    assert!(matches!(unknown, Err(CoreError::Invalid { .. })));
}

#[tokio::test]
async fn servers_and_their_keys() {
    let case = Case::new();
    let url = &case.fake.url;
    let ask = async |address: String, key: Option<&str>| {
        case.core.check_server(address, key.map(Into::into)).await
    };
    let plain = ask(url.clone(), None).await;
    assert_eq!(plain.answer, ServerAnswer::OpenAiCompatible);
    let kinds = |c: &ServerCheck| c.models.iter().map(|m| m.kind).collect::<Vec<_>>();
    use ServerModelKind::{Embedding, Llm, Speech, Unknown};
    assert_eq!(kinds(&plain), [Speech, Unknown, Embedding]);
    let omlx = ask(format!("{url}/omlx/v1/"), Some(" ")).await;
    assert_eq!(omlx.answer, ServerAnswer::Omlx);
    assert_eq!(kinds(&omlx), [Speech, Llm, Embedding]);
    for (address, key, answer) in [
        (url.clone(), Some("bad"), ServerAnswer::Unauthorized),
        (format!("{url}/web"), None, ServerAnswer::NotAServer),
        (format!("{url}/nothing"), None, ServerAnswer::NotAServer),
        ("http://127.0.0.1:9".into(), None, ServerAnswer::Unreachable),
        ("no address".into(), None, ServerAnswer::Unreachable),
    ] {
        assert_eq!(ask(address.clone(), key).await.answer, answer, "{address}");
    }

    let id = case
        .core
        .add_server(url.clone(), Some(" k1 ".into()))
        .unwrap();
    let again = case.core.add_server(format!("{url}/v1"), Some("k2".into()));
    assert_eq!(again.unwrap(), id);
    let own = case.core.servers().unwrap();
    assert_eq!((own.len(), own[0].has_key), (1, true));
    let models = case.core.server_models(id.clone()).await.unwrap();
    assert_eq!(models.models.len(), 3);
    let last = case
        .fake
        .seen()
        .into_iter()
        .rfind(|s| s["path"] == "/v1/models");
    assert_eq!(last.unwrap()["key"], "Bearer k2", "the new key");
    // The key is not in the database.
    let data =
        std::fs::read(case.dir.path().join("data/openstyle-native.sqlite")).unwrap_or_default();
    let wal =
        std::fs::read(case.dir.path().join("data/openstyle-native.sqlite-wal")).unwrap_or_default();
    assert!(!data.is_empty(), "the name of the file");
    assert!(![data, wal].concat().windows(2).any(|w| w == b"k2"));

    let model = ModelChoice {
        provider: "server".into(),
        id: format!("server/{id}/chat"),
        name: "chat".into(),
    };
    case.core.set_default_model(ModelKind::Llm, model).unwrap();
    assert!(case.core.remove_server(id.clone()).unwrap());
    assert!(!case.core.remove_server(id.clone()).unwrap());
    assert_eq!(case.core.default_model(ModelKind::Llm).unwrap(), None);
    assert!(case.secrets.0.lock().unwrap().is_empty());
    assert!(case.core.server_models(id).await.is_err());
}

#[tokio::test]
async fn keys_of_the_clouds() {
    let case = Case::new();
    let nova = "deepgram/nova-3";
    assert_eq!(case.state(nova), ModelState::NeedsKey);
    let check = async |provider: &str, key: &str| {
        case.core.check_api_key(provider.into(), key.into()).await
    };
    assert!(
        check("openai", "abc").await.unwrap().contains("sk-"),
        "asks nobody"
    );
    assert!(case.fake.seen().is_empty());
    for (provider, key, sent, path) in [
        ("openai", "sk-1", "Bearer sk-1", "/v1/models"),
        ("deepgram", "k", "Token k", "/v1/projects"),
        ("elevenlabs", "k", "k", "/v1/models"),
        ("anthropic", "k", "k", "/v1/models"),
        ("google", "k", "k", "/v1/models"),
        ("openrouter", "sk-or-1", "Bearer sk-or-1", "/v1/key"),
    ] {
        assert_eq!(check(provider, key).await, None, "{provider}");
        let seen = case.fake.seen().pop().unwrap();
        assert_eq!((&seen["key"], &seen["path"]), (&sent.into(), &path.into()));
    }
    assert!(
        check("deepgram", "bad")
            .await
            .unwrap()
            .contains("Invalid API key")
    );

    let set = |key: Option<&str>| {
        case.core
            .set_api_key("deepgram".into(), key.map(Into::into))
    };
    set(Some(" secret-a1b2 \n")).unwrap();
    assert_eq!(case.state(nova), ModelState::Ready);
    let keys = case.core.api_keys().unwrap();
    assert_eq!((keys.len(), keys[0].hint.as_str()), (1, "…a1b2"));
    assert_eq!(case.secrets.at("api_key.deepgram").unwrap(), "secret-a1b2");
    set(None).unwrap();
    assert_eq!(case.state(nova), ModelState::NeedsKey);
    assert!(case.core.set_api_key("nobody".into(), None).is_err());
}

/// A database of the Electron app brings its keys. Nothing copies them to another place.
#[tokio::test]
async fn a_key_of_the_electron_app() {
    let case = Case::new();
    let file = case.dir.path().join("data/openstyle-native.sqlite");
    let sql = "INSERT INTO api_keys (provider, key) VALUES ('soniox', 'stored-1234')";
    let run = |sql: &str| {
        let out = std::process::Command::new("/usr/bin/sqlite3")
            .arg(&file)
            .arg(sql)
            .output();
        String::from_utf8(out.unwrap().stdout).unwrap()
    };
    run(sql);
    let keys = || case.core.api_keys().unwrap();
    assert_eq!(keys()[0].hint, "…1234");
    assert!(case.secrets.0.lock().unwrap().is_empty(), "it only reads");
    // Whatever the person does, this table stays as it is, and the old key does not come back.
    let row = "SELECT provider, key, created_at, status FROM api_keys";
    let before = run(row);
    assert!(before.contains("stored-1234"));
    case.core
        .set_api_key("soniox".into(), Some("new-key-5678".into()))
        .unwrap();
    assert_eq!(keys()[0].hint, "…5678");
    assert_eq!(run(row), before);
    case.core.set_api_key("soniox".into(), None).unwrap();
    assert!(keys().is_empty());
    assert_eq!(case.state("soniox/stt-rt-v5"), ModelState::NeedsKey);
    assert_eq!(run(row), before);
    // The same for a key of a server.
    let url = &case.fake.url;
    let id = case.core.add_server(url.clone(), None).unwrap();
    run("UPDATE own_servers SET api_key = 'old-server-key'");
    assert!(case.core.servers().unwrap()[0].has_key);
    let again = case.core.add_server(url.clone(), Some("new".into()));
    assert_eq!(again.unwrap(), id);
    let row = "SELECT id, base_url, api_key, flavor, server_key, created_at FROM own_servers";
    let before = run(row);
    assert!(before.contains("old-server-key"));
    // No key any more: the stored one is hidden, for the list and for a request.
    let secret = || case.secrets.at(&format!("server_key.{id}"));
    let sent = async || {
        case.core.server_models(id.clone()).await.unwrap();
        let mut seen = case.fake.seen().into_iter();
        seen.rfind(|s| s["path"] == "/v1/models").unwrap()["key"].clone()
    };
    assert_eq!(sent().await, "Bearer new");
    for empty in [None, Some(" ".to_owned())] {
        case.core.set_server_key(id.clone(), empty).unwrap();
        assert_eq!(secret().as_deref(), Some(""));
        assert!(!case.core.servers().unwrap()[0].has_key);
        assert!(sent().await.is_null());
    }
    // The same address again, without a key, does not bring it back.
    case.core.add_server(url.clone(), None).unwrap();
    assert!(!case.core.servers().unwrap()[0].has_key);
    assert_eq!(run(row), before, "the row is as it was");
    // Only the removal of the server removes the row and the secret.
    assert!(case.core.remove_server(id.clone()).unwrap());
    assert_eq!((run(row).as_str(), secret()), ("", None));
    let gone = case.core.set_server_key(id.clone(), Some("k".into()));
    assert!(gone.is_err());
}

#[test]
fn languages_and_the_history() {
    let case = Case::new();
    let all = case.core.languages();
    assert!(all.len() == 30 && all[0].name == "Arabic");
    let set = |codes: &[&str]| {
        let codes = codes.iter().map(|c| c.to_string()).collect();
        case.core.set_own_languages(codes)
    };
    let setting = |key: &str| case.core.setting(key.into()).unwrap().unwrap_or_default();
    assert!(case.core.own_languages().unwrap().is_empty());
    set(&["pt"]).unwrap();
    case.core
        .set_setting("translate_mode".into(), Some("true".into()))
        .unwrap();
    case.core
        .set_language_hotkey("pt".into(), Some("Control+Alt+P".into()))
        .unwrap();
    set(&["pt", "en"]).unwrap();
    assert_eq!(
        setting("translate_mode"),
        "false",
        "a translation has one target"
    );
    assert_eq!(case.core.dictation_hotkeys().unwrap().len(), 2);
    set(&["en"]).unwrap();
    assert_eq!(
        case.core.dictation_hotkeys().unwrap().len(),
        1,
        "no hotkey without its language"
    );
    assert!(set(&["pt", "en", "es", "fr", "de", "it"]).is_err());
    assert_eq!(case.core.own_languages().unwrap(), ["en"]);
    assert!(case.core.preset_prompt("high".into()).unwrap().len() > 100);
    assert_eq!(case.core.clear_history().unwrap(), 0);
}

#[test]
fn tones_and_hotkeys() {
    let case = Case::new();
    let rule = |pattern: &str| ToneRule {
        pattern: pattern.into(),
        label: "Slack".into(),
        is_site: false,
        target: ToneTarget::Work,
    };
    case.core.set_tone_rules(vec![rule(" Slack ")]).unwrap();
    assert_eq!(case.core.tone_rules().unwrap(), [rule("slack")]);
    assert!(case.core.set_tone_rules(vec![rule(" ")]).is_err());
    assert_eq!(
        case.core.tone_rules().unwrap().len(),
        1,
        "the old list stays"
    );
    let tone = case
        .core
        .set_setting("cleanup_work_tone".into(), Some("loud".into()));
    assert!(matches!(tone, Err(CoreError::Invalid { .. })));

    let set = |l: &str, k: Option<&str>| case.core.set_language_hotkey(l.into(), k.map(Into::into));
    set("pt", Some("ctrl+option+P")).unwrap();
    set("es", Some("Control+Alt+S")).unwrap();
    assert!(
        set("en", Some("Alt+Control+P")).is_err(),
        "Portuguese has it"
    );
    assert!(set("en", Some("P")).is_err(), "it would block typing");
    set("pt", Some("Control+Alt+P")).unwrap();
    set("es", None).unwrap();
    let all = case.core.dictation_hotkeys().unwrap();
    let pins: Vec<_> = all.iter().filter_map(|h| h.language.as_deref()).collect();
    assert_eq!(pins, ["pt"]);
}

/// The real addresses, with keys that do not exist, and one small public file into a temporary
/// folder. By hand: `cargo nextest run -p fake-providers --test setup --run-ignored only`.
#[tokio::test]
#[ignore = "it needs the internet"]
async fn the_real_clouds_and_a_real_download() {
    let case = Case::with(true);
    for (provider, key) in [
        ("openai", "sk-not-a-key"),
        ("groq", "gsk_not-a-key"),
        ("openrouter", "sk-or-not-a-key"),
        ("anthropic", "not-a-key"),
        ("google", "not-a-key"),
        ("mistral", "not-a-key"),
        ("deepgram", "not-a-key"),
        ("elevenlabs", "not-a-key"),
    ] {
        let fault = case.core.check_api_key(provider.into(), key.into()).await;
        println!("{provider}: {fault:?}");
        assert!(fault.unwrap().contains("Invalid API key"), "{provider}");
    }
    case.start(WHISPER);
    for _ in 0..12_000 {
        if case.entry(WHISPER).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(case.state(WHISPER), ModelState::Ready);
    println!("{:?}", case.files());
}

/// The folder of a Core ML model has something of before. Nothing in it goes away.
#[tokio::test]
async fn a_download_into_a_folder_that_is_there() {
    let case = Case::new();
    let folder = case.dir.path().join("coreml/parakeet-tdt-0.6b-v3-coreml");
    std::fs::create_dir_all(folder.join("extra")).unwrap();
    std::fs::write(folder.join("extra/mine.txt"), "mine").unwrap();
    case.start(PARAKEET);
    assert_eq!(case.end(PARAKEET).await, ModelState::Ready);
    let mine = || std::fs::read_to_string(folder.join("extra/mine.txt")).unwrap();
    assert_eq!(mine(), "mine");
    assert!(folder.join("Encoder.mlmodelc/weights/weight.bin").exists());
    // Another version of one file: no mix, no loss.
    std::fs::remove_file(folder.join(".ready.json")).unwrap();
    std::fs::write(folder.join("config.json"), "another").unwrap();
    case.start(PARAKEET);
    let ModelState::Failed { text } = case.end(PARAKEET).await else {
        panic!("a mix")
    };
    assert!(text.contains("config.json"), "{text}");
    let config = std::fs::read_to_string(folder.join("config.json"));
    assert_eq!(
        (config.unwrap().as_str(), mine().as_str()),
        ("another", "mine")
    );
    assert!(!case.files().iter().any(|f| f.contains("openstyle-part")));
}

/// A Keychain that does not answer is not a Keychain without a key. An old key that the person
/// replaced or removed must not come back.
#[tokio::test]
async fn a_secret_store_that_fails() {
    let case = Case::new();
    let file = case.dir.path().join("data/openstyle-native.sqlite");
    let run = |sql: &str| {
        let mut sqlite = std::process::Command::new("/usr/bin/sqlite3");
        let out = sqlite.arg(&file).arg(sql).output();
        String::from_utf8(out.unwrap().stdout).unwrap()
    };
    let url = &case.fake.url;
    let id = case.core.add_server(url.clone(), None).unwrap();
    run("INSERT INTO api_keys (provider, key) VALUES ('deepgram', 'old-key-1234')");
    run("UPDATE own_servers SET api_key = 'old-server-key'");
    let nova = "deepgram/nova-3";
    assert_eq!(case.state(nova), ModelState::Ready, "the old key works");
    case.core.set_api_key("deepgram".into(), None).unwrap();
    case.core.set_server_key(id.clone(), None).unwrap();

    case.secrets.fails(true);
    assert_eq!(case.state(nova), ModelState::NeedsKey);
    assert!(
        case.entry(VOICE).is_some(),
        "the local models stay in the list"
    );
    assert!(matches!(case.core.api_keys(), Err(CoreError::Setup { .. })));
    let server = case.core.servers().unwrap().remove(0);
    assert!(!server.has_key);
    let fault = server.key_fault.expect("the page can say it");
    assert!(fault.contains("Keychain"), "{fault}");
    let asked = case.fake.seen().len();
    assert!(case.core.server_models(id.clone()).await.is_err());
    // A dictation tells it, and sends no old key.
    for (provider, model) in [
        ("deepgram", nova.to_owned()),
        ("server", format!("server/{id}/speech")),
    ] {
        let model = ModelChoice {
            provider: provider.into(),
            id: model,
            name: "x".into(),
        };
        case.core
            .set_default_model(ModelKind::Voice, model)
            .unwrap();
        let wav = [b"RIFF....WAVE".as_slice(), &[0; 32 + 3_200]].concat();
        assert!(case.core.listen_live(DictationOptions::default()).is_none());
        let done = case
            .core
            .dictate(wav, DictationOptions::default(), Cancel::new(), None);
        let Err(CoreError::Setup { text }) = done.await else {
            panic!("{provider}")
        };
        assert!(text.contains("Keychain"), "{text}");
    }
    assert_eq!(case.fake.seen().len(), asked, "nobody got a request");

    // The voice works and the cleanup model has no key: the person gets the words.
    let choose = |kind, provider: &str, id: &str| {
        let model = ModelChoice {
            provider: provider.into(),
            id: id.into(),
            name: "x".into(),
        };
        case.core.set_default_model(kind, model).unwrap();
    };
    choose(ModelKind::Llm, "anthropic", "claude-haiku-5-5");
    let set = |key: &str, value: &str| {
        case.core
            .set_setting(key.into(), Some(value.into()))
            .unwrap()
    };
    set("llm_cleanup", "true");
    case.fake.hub("ok");
    case.start(VOICE);
    assert_eq!(case.end(VOICE).await, ModelState::Ready);
    choose(ModelKind::Voice, "local-mlx", VOICE);
    let wav = [b"RIFF....WAVE".as_slice(), &[0; 32 + 3_200]].concat();
    let done = case
        .core
        .dictate(wav, DictationOptions::default(), Cancel::new(), None)
        .await
        .unwrap();
    assert!(
        !done.text.is_empty() && done.cleanup_fault.is_some(),
        "{done:?}"
    );

    // The key goes first, so nothing changes in the database.
    let rows = run("SELECT * FROM own_servers");
    let other = format!("{url}/omlx");
    assert!(case.core.add_server(other, Some("k".into())).is_err());
    assert!(case.core.add_server(url.clone(), Some("k".into())).is_err());
    let key = Some("k".to_owned());
    assert!(case.core.set_api_key("deepgram".into(), key).is_err());
    assert_eq!(run("SELECT * FROM own_servers"), rows);

    case.secrets.fails(false);
    assert_eq!(case.state(nova), ModelState::NeedsKey, "still removed");
    let server = case.core.servers().unwrap().remove(0);
    assert!(!server.has_key && server.key_fault.is_none());
}

/// The database and the secret store are two places. What stays when one of them fails, or both.
#[tokio::test]
async fn a_server_and_its_key_in_two_places() {
    let case = Case::new();
    let file = case.dir.path().join("data/openstyle-native.sqlite");
    let run = |sql: &str| {
        let mut sqlite = std::process::Command::new("/usr/bin/sqlite3");
        let out = sqlite.arg(&file).arg(sql).output().unwrap();
        assert!(out.status.success(), "{sql}");
        String::from_utf8(out.stdout).unwrap()
    };
    let names = || case.secrets.0.lock().unwrap().len();
    let words = |e: CoreError| e.to_string();
    let url = &case.fake.url;
    let add = |key: &str| case.core.add_server(url.clone(), Some(key.into()));

    // The database refuses the new server: its key goes away again.
    run("CREATE TRIGGER no BEFORE INSERT ON own_servers BEGIN SELECT RAISE(ABORT, 'refused'); END");
    let e = words(add("k").unwrap_err());
    assert!(e.contains("refused") && !e.contains("Keychain"), "{e}");
    assert_eq!(names(), 0);
    // The key cannot go away either: the person hears both.
    case.secrets.keeps(true);
    let e = words(add("k").unwrap_err());
    assert!(
        e.contains("refused") && e.contains("still in the Keychain: The Keychain is locked."),
        "{e}"
    );
    assert!(case.core.servers().unwrap().is_empty());
    assert_eq!(names(), 1);
    case.secrets.keeps(false);
    run("DROP TRIGGER no");
    let id = add("k").unwrap();
    assert_eq!(names(), 2, "the lost secret belongs to no server");

    // The database refuses to remove it: the server keeps its key, also the one that hides an old key.
    run("UPDATE own_servers SET api_key = 'old-server-key'");
    case.core.set_server_key(id.clone(), None).unwrap();
    run("CREATE TRIGGER no BEFORE DELETE ON own_servers BEGIN SELECT RAISE(ABORT, 'refused'); END");
    let e = words(case.core.remove_server(id.clone()).unwrap_err());
    assert!(e.contains("refused"), "{e}");
    assert!(
        !case.core.servers().unwrap()[0].has_key,
        "the old key does not come back"
    );
    run("DROP TRIGGER no");

    // The server goes and its key stays: the person hears it, and a new server does not get the key.
    case.core
        .set_server_key(id.clone(), Some("k".into()))
        .unwrap();
    case.secrets.keeps(true);
    let e = words(case.core.remove_server(id.clone()).unwrap_err());
    assert_eq!(
        e,
        "The server is removed. Its key is still in the Keychain: The Keychain is locked."
    );
    assert!(case.core.servers().unwrap().is_empty());
    let new = case.core.add_server(url.clone(), None).unwrap();
    assert_ne!(new, id);
    assert!(!case.core.servers().unwrap()[0].has_key);
}

/// The same address again without a key changes no key: a removed one stays removed. After the server
/// is gone, its old key is gone too.
#[tokio::test]
async fn a_server_again_without_a_key() {
    let case = Case::new();
    let file = case.dir.path().join("data/openstyle-native.sqlite");
    let url = &case.fake.url;
    let has_key = || case.core.servers().unwrap()[0].has_key;
    let id = case.core.add_server(url.clone(), None).unwrap();
    let mut sqlite = std::process::Command::new("/usr/bin/sqlite3");
    let sql = "UPDATE own_servers SET api_key = 'old-server-key'";
    assert!(sqlite.arg(&file).arg(sql).status().unwrap().success());
    assert!(
        has_key(),
        "the key of the Electron app works until the person removes it"
    );
    assert_eq!(case.core.add_server(url.clone(), None).unwrap(), id);
    assert!(has_key(), "nobody removed it");

    case.core.set_server_key(id.clone(), None).unwrap();
    for key in [None, Some(String::new())] {
        assert_eq!(case.core.add_server(url.clone(), key).unwrap(), id);
        assert!(!has_key(), "the old key does not come back");
    }
    assert!(case.core.remove_server(id.clone()).unwrap());
    assert_eq!(case.secrets.at(&format!("server_key.{id}")), None);
    assert_ne!(case.core.add_server(url.clone(), None).unwrap(), id);
    assert!(!has_key(), "a new server has no key");
}

/// The program says it, and not only the environment.
#[tokio::test]
async fn a_core_without_network() {
    let fake = Fake::start();
    let dir = tempfile::tempdir().unwrap();
    let text = |path: std::path::PathBuf| path.to_string_lossy().into_owned();
    let vec0 = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
    );
    let programs = Programs {
        false_cloud: Some(format!("{}/v1", fake.url)),
        hf_home: Some(text(dir.path().join("hf"))),
        offline: true,
        ..Programs::default()
    };
    let secrets = Arc::new(Secrets::default());
    let core = OpenstyleCore::new(
        text(dir.path().join("data")),
        vec0.into(),
        programs,
        secrets,
    );
    let refused = core
        .unwrap()
        .download_model("local-mlx".into(), "local-mlx/qwen3-1.7b-8bit".into());
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("Downloads are off")
    );
    assert!(fake.seen().is_empty());
}
