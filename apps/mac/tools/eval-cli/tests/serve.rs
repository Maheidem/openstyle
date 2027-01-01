//! The program answers as the eval tools in `scripts/meeting-v2` need it. Made data, no model.

use openstyle_core::{CoreError, OpenstyleCore, Programs, SecretStore};
use serde_json::{Value, json};
use std::{
    fs,
    process::{Command, Stdio},
    sync::Arc,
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

#[test]
fn the_requests_of_the_eval_tools() {
    let electron = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../electron");
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_string_lossy().into_owned();
    let vec0 = format!("{electron}/node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
    let core = OpenstyleCore::new(data, vec0, Programs::default(), Arc::new(NoSecrets)).unwrap();
    core.stop();
    drop(core);
    let file = dir.path().join("test.db");
    fs::rename(dir.path().join("openstyle-native.sqlite"), &file).unwrap();
    let db = rusqlite::Connection::open(&file).unwrap();
    db.execute_batch(
        "INSERT INTO meetings (id, status) VALUES ('m', 'recorded');
         INSERT INTO llm_runs (id, scope, scope_id, meeting_id, kind, started_by, status, graph_version, resume_count, lost_records, started_at, updated_at)
           VALUES ('r', 'meeting', 'm', 'm', 'enhance', 'button', 'partial', 1, 0, 0, 1, 1);
         INSERT INTO llm_run_steps (run_id, step_key, node, seq, status, attempts, started_at, error_kind)
           VALUES ('r', 'chunk:0', 'correctChunk', 1, 'failed', 1, 1, 'length');",
    )
    .unwrap();
    drop(db);

    let port = {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        free.local_addr().unwrap().port()
    };
    let mut program = Command::new(env!("CARGO_BIN_EXE_eval-cli"))
        .current_dir(electron)
        .env("OPENSTYLE_DB_PATH", &file)
        .env("PORT", port.to_string())
        .env("OPENSTYLE_AUTH_TOKEN", "t")
        .env("HF_HOME", dir.path())
        .env_remove("HF_HUB_OFFLINE")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let ask = |method: &str, path: &str, token: &str| -> (String, Value) {
        let out = Command::new("/usr/bin/curl")
            .args(["-s", "-m", "20", "-X", method, "-w", "\n%{http_code}", "-H"])
            .arg(format!("Authorization: Bearer {token}"))
            .arg(format!("http://127.0.0.1:{port}/api/{path}"))
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let (body, code) = text.rsplit_once('\n').unwrap();
        (code.into(), serde_json::from_str(body).unwrap_or_default())
    };
    let began = Instant::now();
    while ask("GET", "health", "").0 != "200" {
        assert!(began.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(ask("GET", "meetings/m", "").0, "401");
    let (code, meeting) = ask("GET", "meetings/m", "t");
    assert_eq!(
        (&*code, &meeting["status"], &meeting["job"]),
        ("200", &json!("recorded"), &Value::Null)
    );
    assert_eq!(
        meeting["segment_counts"],
        json!({ "total": 0, "failed": 0 })
    );
    let run = ask("GET", "meetings/m/llm-runs?run_id=r", "t").1;
    let step = json!([{ "key": "chunk:0", "status": "failed", "errorKind": "length" }]);
    assert_eq!(
        (&run["runs"][0]["status"], &run["runs"][0]["steps"]),
        (&json!("partial"), &step)
    );
    for (path, text) in [
        ("meetings/m/enhance", "This meeting has no transcript yet."),
        ("settings/x", "the eval tools do not need this request"),
    ] {
        let (code, body) = ask("POST", path, "t");
        assert_eq!((&*code, &body["error"]), ("400", &json!(text)));
    }
    let pid = program.id().to_string();
    assert!(
        Command::new("/bin/kill")
            .arg(pid)
            .status()
            .unwrap()
            .success()
    );
    assert!(program.wait().unwrap().success(), "it ends by itself");
}
