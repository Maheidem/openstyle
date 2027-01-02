use openstyle_core::{
    AskHotkey, Cancel, CoreError, DictationOptions, ModelChoice, ModelKind, OpenstyleCore,
    Programs, SecretStore,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Memory(Mutex<HashMap<String, String>>);
impl SecretStore for Memory {
    fn get(&self, name: String) -> Result<Option<String>, CoreError> {
        let secret = { self.0.lock().unwrap().get(&name).cloned() };
        Ok(secret)
    }
    fn set(&self, name: String, value: Option<String>) -> Result<(), CoreError> {
        let mut all = self.0.lock().unwrap();
        match value {
            Some(v) => all.insert(name, v),
            None => all.remove(&name),
        };
        Ok(())
    }
}

fn vec0() -> String {
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
    )
    .into()
}

fn refused(dir: &str) -> bool {
    matches!(
        OpenstyleCore::new(
            dir.into(),
            vec0(),
            Programs::default(),
            Arc::new(Memory::default())
        ),
        Err(CoreError::DataDir { .. })
    )
}

fn core(dir: &tempfile::TempDir) -> Arc<OpenstyleCore> {
    let dir = dir.path().to_string_lossy().into_owned();
    // No model of this Mac: the tests must not depend on it.
    let programs = Programs {
        hf_home: Some(dir.clone()),
        ..Programs::default()
    };
    OpenstyleCore::new(dir, vec0(), programs, Arc::new(Memory::default())).unwrap()
}

#[test]
fn reports_the_status_of_a_new_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("new").to_string_lossy().into_owned();
    let secrets = Arc::new(Memory::default());
    let core = OpenstyleCore::new(dir.clone(), vec0(), Programs::default(), secrets).unwrap();
    let s = core.foundation_status().unwrap();
    assert_eq!(
        (
            s.data_dir,
            s.journal_mode.as_str(),
            s.schema_version,
            s.vec_version.as_str()
        ),
        (dir, "wal", 68, "v0.1.9")
    );
}

#[test]
fn refuses_a_relative_path_and_the_data_of_the_released_app() {
    assert!(refused(""));
    assert!(refused("data"));
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("freestyle.db"), "").unwrap();
    assert!(refused(&tmp.path().to_string_lossy()));
}

#[test]
fn reports_a_missing_vector_library() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_string_lossy().into_owned();
    let secrets = Arc::new(Memory::default());
    let core = OpenstyleCore::new(dir, "/no/vec0.dylib".into(), Programs::default(), secrets);
    assert!(matches!(core, Err(CoreError::Database { .. })));
}

#[test]
fn settings_vocabulary_and_models() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core(&tmp);
    core.set_setting("theme".into(), Some("dark".into()))
        .unwrap();
    assert_eq!(
        core.setting("theme".into()).unwrap().as_deref(),
        Some("dark")
    );
    core.set_setting("theme".into(), None).unwrap();
    assert_eq!(core.setting("theme".into()).unwrap(), None);

    let id = core.add_vocabulary("Ana".into(), None).unwrap();
    let twice = core.add_vocabulary("Ana".into(), None);
    assert!(matches!(twice, Err(CoreError::Invalid { text }) if text.contains("already")));
    assert!(
        core.change_vocabulary(id, Some("Ana Lima".into()), Some("a person".into()))
            .unwrap()
    );
    let page = core.vocabulary("person".into(), 50, 0).unwrap();
    assert_eq!((page.total, page.items[0].term.as_str()), (1, "Ana Lima"));
    assert_eq!(core.remove_vocabulary(vec![id]).unwrap(), 1);

    assert_eq!(core.default_model(ModelKind::Voice).unwrap(), None);
    let model = ModelChoice {
        provider: "groq".into(),
        id: "groq/x".into(),
        name: "X".into(),
    };
    core.set_default_model(ModelKind::Voice, model.clone())
        .unwrap();
    assert_eq!(core.default_model(ModelKind::Voice).unwrap(), Some(model));
    assert_eq!(core.default_model(ModelKind::Llm).unwrap(), None);

    let id = core
        .add_server("http://localhost:8123/v1".into(), None)
        .unwrap();
    assert_eq!(
        core.add_server("http://127.0.0.1:8123".into(), None)
            .unwrap(),
        id,
        "one server"
    );
    assert!(matches!(
        core.add_server("ftp://x".into(), None),
        Err(CoreError::Invalid { .. })
    ));
}

#[tokio::test]
async fn a_dictation_without_a_model_a_key_or_a_sound_says_what_is_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core(&tmp);
    let wav = || [b"RIFF....WAVE".as_slice(), &[0; 100]].concat();
    let run = async |wav| {
        core.dictate(wav, DictationOptions::default(), Cancel::new(), None)
            .await
            .unwrap_err()
    };
    assert!(matches!(run(wav()).await, CoreError::Setup { text } if text.contains("voice model")));
    for (provider, id, missing) in [
        ("groq", "groq/whisper-large-v3-turbo", "API key"),
        ("server", "server/srv_x/m", "server"),
        ("local-mlx", "local-mlx/qwen3-1.7b-8bit", "MLX worker"),
        ("local-whisper", "base-q5_1", "Whisper"),
        ("deepgram", "nova-3", "deepgram"),
    ] {
        let model = ModelChoice {
            provider: provider.into(),
            id: id.into(),
            name: "x".into(),
        };
        core.set_default_model(ModelKind::Voice, model).unwrap();
        let error = run(wav()).await;
        assert!(
            matches!(&error, CoreError::Setup { text } if text.contains(missing)),
            "{error}"
        );
    }
    assert!(matches!(run(vec![]).await, CoreError::Invalid { .. }));
    assert!(matches!(
        run(b"RIFF".to_vec()).await,
        CoreError::Invalid { .. }
    ));
    assert_eq!(core.history(String::new(), None, 50, 0).unwrap().total, 0);
}

#[test]
fn hotkeys_of_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(&dir);
    let set = |key: &str, value: &str| core.set_setting(key.into(), Some(value.into())).unwrap();
    let all = || {
        let all = core.dictation_hotkeys().unwrap().into_iter();
        all.map(|h| (h.accelerator, h.language.unwrap_or_default()))
            .collect::<Vec<_>>()
    };
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    assert_eq!(all(), [pair("Control+Alt", "")]);
    set("hotkey", "K"); // it would block the letter
    assert_eq!(all(), [pair("Control+Alt", "")]);
    set("hotkey", "ctrl+option+space");
    let languages = r#"{"pt":"RightOption","de":"Control+Alt+Space","fr":"x","es":"rightalt","it":3,"en":"mouse4"}"#;
    set("language_hotkeys", languages);
    assert_eq!(
        all(),
        [pair("Control+Alt+Space", ""), pair("RightAlt", "pt")]
    );
    set("language_hotkeys", "broken");
    assert_eq!(all().len(), 1);
}

#[test]
fn the_hotkey_of_ask() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(&dir);
    let set = |key: &str, value: &str| core.set_setting(key.into(), Some(value.into())).unwrap();
    let ask = || core.ask_hotkey().unwrap();
    let first = ask();
    assert_eq!(first.accelerator, "Control+Alt+K");
    assert!(!first.is_on && !first.is_taken);
    assert_eq!(first.after, ["Control+Alt"]);
    set("meeting_chat_enabled", "true");
    assert!(ask().is_on);

    core.set_ask_hotkey(Some("cmd+shift+j".into())).unwrap();
    assert_eq!(
        (&*ask().accelerator, ask().after),
        ("Command+Shift+J", vec![])
    );
    for bad in ["Control+Alt", "K", "", "Fn", "alt+control"] {
        assert!(core.set_ask_hotkey(Some(bad.into())).is_err(), "{bad}");
    }
    assert_eq!(ask().accelerator, "Command+Shift+J");

    // A dictation can get the same keys later. It goes first.
    set(
        "language_hotkeys",
        r#"{"pt":"Shift+Command+J","de":"Shift+Command"}"#,
    );
    assert!(ask().is_taken);
    assert_eq!(ask().after, ["Shift+Command"]);
    assert!(core.set_ask_hotkey(Some("Command+Shift+J".into())).is_err());
    core.set_ask_hotkey(None).unwrap();
    assert!(
        ask()
            == AskHotkey {
                is_on: true,
                ..first
            }
    );
    // What the Electron app saved and cannot use.
    set("chat_hotkey", "Control+Alt");
    assert_eq!(ask().accelerator, "Control+Alt+K");
}
