use openstyle_core::{CoreError, OpenstyleCore, SecretStore};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Memory(Mutex<HashMap<String, String>>);
impl SecretStore for Memory {
    fn get(&self, name: String) -> Option<String> {
        self.0.lock().unwrap().get(&name).cloned()
    }
    fn set(&self, name: String, value: Option<String>) {
        let mut all = self.0.lock().unwrap();
        match value {
            Some(v) => all.insert(name, v),
            None => all.remove(&name),
        };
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
        OpenstyleCore::new(dir.into(), vec0(), Arc::new(Memory::default())),
        Err(CoreError::DataDir { .. })
    )
}

#[tokio::test]
async fn reports_the_status_of_a_new_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("new").to_string_lossy().into_owned();
    let core = OpenstyleCore::new(dir.clone(), vec0(), Arc::new(Memory::default())).unwrap();
    assert_eq!(core.ping(), "pong");
    let s = core.foundation_status().await.unwrap();
    assert_eq!(
        (s.data_dir, s.journal_mode.as_str(), s.fts5, s.user_version),
        (dir, "wal", true, 0)
    );
    assert_eq!(s.vec_version, "v0.1.9");
}

#[test]
fn asks_the_secret_store() {
    let (tmp, secrets) = (tempfile::tempdir().unwrap(), Arc::new(Memory::default()));
    let core = OpenstyleCore::new(
        tmp.path().to_string_lossy().into_owned(),
        vec0(),
        secrets.clone(),
    )
    .unwrap();
    assert!(!core.has_secret("a".into()));
    secrets.set("a".into(), Some("test".into()));
    assert!(core.has_secret("a".into()));
}

#[test]
fn refuses_a_relative_path_and_the_data_of_the_released_app() {
    assert!(refused(""));
    assert!(refused("data"));
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("freestyle.db"), "").unwrap();
    assert!(refused(&tmp.path().to_string_lossy()));
}

#[tokio::test]
async fn reports_a_missing_vector_library() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_string_lossy().into_owned();
    let core = OpenstyleCore::new(dir, "/no/vec0.dylib".into(), Arc::new(Memory::default()));
    let result = core.unwrap().foundation_status().await;
    assert!(matches!(result, Err(CoreError::Database { .. })));
}
