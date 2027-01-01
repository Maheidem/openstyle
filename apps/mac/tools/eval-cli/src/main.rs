//! The Rust core in the place of the Electron server, for the private eval tools in `scripts/meeting-v2`.
//!
//! It reads the same variables as that server (`OPENSTYLE_DB_PATH`, `PORT`, `OPENSTYLE_AUTH_TOKEN`, `HF_HOME`,
//! `OPENSTYLE_MLX_ASR_WORKER`), starts in `apps/electron` too, and answers only the requests of those tools.
//! It writes no text of a meeting to its output. It refuses the data of the app, and each model that is not
//! on this Mac.

use axum::{
    Json, Router,
    extract::{Request, State},
    http::{StatusCode, header::AUTHORIZATION},
    response::{IntoResponse, Response},
};
use openstyle_core::{CoreError, OpenstyleCore, Programs, SecretStore};
use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::Arc,
};

type Fault = Box<dyn std::error::Error + Send + Sync>;

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: String) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
        Ok(())
    }
}

struct Eval {
    core: Arc<OpenstyleCore>,
    file: PathBuf,
    token: String,
}

fn read(file: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(db)
}

const NEAR: [&str; 2] = ["local-mlx", "local-mlx-llm"];

/// A setting can send one task to another model, for example `llm_task_assignments`.
fn goes_away(setting: &Value) -> bool {
    match setting {
        Value::Array(all) => all.iter().any(goes_away),
        Value::Object(all) => all.iter().any(|(key, value)| match value.as_str() {
            Some(provider) if key.to_lowercase().starts_with("provider") => {
                !NEAR.contains(&provider)
            }
            _ => goes_away(value),
        }),
        _ => false,
    }
}

fn is_of_app(path: &Path) -> bool {
    let apps = ["Openstyle", "OpenStyle", "Freestyle"];
    let mut parts = path.components().map(|c| c.as_os_str());
    while let Some(part) = parts.next() {
        let app = parts.clone().next().and_then(|p| p.to_str());
        if part == "Application Support" && app.is_some_and(|a| apps.contains(&a)) {
            return true;
        }
    }
    false
}

/// Only a copy, and only models on this Mac.
fn check(file: &Path) -> Result<(), Fault> {
    let real = file.canonicalize()?;
    // A link can lead into the folder of the app, and out of it. The core writes next to the link.
    let typed = std::path::absolute(file)?;
    let beside = typed.parent().ok_or("no folder")?.canonicalize()?;
    let folders = [Some(&*beside), real.parent()].into_iter().flatten();
    let old = folders.map(|f| f.join("freestyle.db")).any(|f| f.exists());
    if old || [&*real, &typed, &beside].into_iter().any(is_of_app) {
        return Err("this is the data of the app: give a copy".into());
    }
    let far = "SELECT (SELECT count(*) FROM model_configs WHERE provider NOT IN ('local-mlx', 'local-mlx-llm'))
        + (SELECT count(*) FROM own_servers) + (SELECT count(*) FROM api_keys)";
    let db = read(&real)?;
    let count: i64 = db.query_row(far, [], |r| r.get(0))?;
    if count > 0 {
        let text = "rows with a server, a key or a model that is not on this Mac";
        return Err(format!("{count} {text}").into());
    }
    let mut settings = db.prepare("SELECT key, value FROM settings WHERE value IS NOT NULL")?;
    let rows = settings.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    for row in rows {
        let (key, value): (String, String) = row?;
        if serde_json::from_str(&value).is_ok_and(|v| goes_away(&v)) {
            return Err(format!("the setting {key} uses a model that is not on this Mac").into());
        }
    }
    Ok(())
}

/// The core has its own name for the file, and the eval tools read the file by theirs. So the name of the core
/// becomes a link to the file. Nothing that is there already is changed or deleted.
fn link(file: &Path) -> Result<PathBuf, Fault> {
    let own = file.file_name().ok_or("no file")?;
    let data = file.parent().ok_or("no folder")?;
    let name = data.join("openstyle-native.sqlite");
    if own == "openstyle-native.sqlite" {
        return Ok(data.into());
    }
    match fs::symlink_metadata(&name) {
        // An earlier start with the same file made it.
        Ok(there) if there.is_symlink() && fs::read_link(&name)? == Path::new(own) => {}
        Ok(_) => return Err(format!("{} is there already", name.display()).into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::os::unix::fs::symlink(own, name)?;
        }
        Err(e) => return Err(e.into()),
    }
    Ok(data.into())
}

fn text(path: PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

/// Always without network, whatever the environment says.
fn programs(here: &Path, hf_home: String) -> Programs {
    Programs {
        mlx_worker: env::var("OPENSTYLE_MLX_ASR_WORKER").ok(),
        hf_home: Some(hf_home),
        helpers: Some(text(here.join("resources/bin/darwin-arm64"))),
        voice_models: Some(text(here.join("resources/models"))),
        offline: true,
        ..Programs::default()
    }
}

fn open(file: &Path) -> Result<Arc<OpenstyleCore>, Fault> {
    check(file)?;
    let data = link(file)?;
    let here = env::current_dir()?;
    let hf_home = env::var("HF_HOME").map_err(|_| "set HF_HOME")?;
    let programs = programs(&here, hf_home);
    let vec0 = here.join("node_modules/sqlite-vec-darwin-arm64/vec0.dylib");
    Ok(OpenstyleCore::new(
        text(data),
        text(vec0),
        programs,
        Arc::new(NoSecrets),
    )?)
}

/// The open run of a meeting.
fn open_run(file: &Path, meeting: &str) -> rusqlite::Result<String> {
    let sql = "SELECT id FROM llm_runs WHERE meeting_id = ?1 ORDER BY started_at DESC, rowid DESC LIMIT 1";
    read(file)?.query_row(sql, [meeting], |r| r.get(0))
}

fn run(file: &Path, meeting: &str, id: &str) -> rusqlite::Result<Value> {
    let db = read(file)?;
    let sql =
        "SELECT step_key, status, error_kind FROM llm_run_steps WHERE run_id = ?1 ORDER BY seq";
    let steps: Vec<Value> = db
        .prepare(sql)?
        .query_map([id], |r| {
            let (key, status): (String, String) = (r.get(0)?, r.get(1)?);
            Ok(json!({ "key": key, "status": status, "errorKind": r.get::<_, Option<String>>(2)? }))
        })?
        .collect::<Result<_, _>>()?;
    let sql = "SELECT kind, status FROM llm_runs WHERE id = ?1 AND meeting_id = ?2";
    db.query_row(sql, params![id, meeting], |r| {
        let (kind, status): (String, String) = (r.get(0)?, r.get(1)?);
        Ok(json!({ "runs": [{ "id": id, "kind": kind, "status": status, "steps": steps }] }))
    })
}

fn meeting(eval: &Eval, id: &str) -> Result<Value, Fault> {
    let job = eval.core.meeting_job(id.into());
    let job = job.map(|j| json!({ "progress": { "total": j.total, "done": j.done } }));
    let sql = "SELECT m.status, m.error, count(s.id), coalesce(sum(s.status = 'failed'), 0)
        FROM meetings m LEFT JOIN meeting_segments s ON s.meeting_id = m.id WHERE m.id = ?1 GROUP BY m.id";
    let row = read(&eval.file)?.query_row(sql, [id], |r| {
        let (status, error): (String, Option<String>) = (r.get(0)?, r.get(1)?);
        let (total, failed): (i64, i64) = (r.get(2)?, r.get(3)?);
        Ok(json!({ "status": status, "error": error, "segment_counts": { "total": total, "failed": failed } }))
    })?;
    let mut all = row;
    all["job"] = job.unwrap_or_default();
    all["job_error"] = all["error"].clone();
    Ok(all)
}

fn answer(eval: &Eval, method: &str, path: &str, query: &str) -> Result<Value, Fault> {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let started = |done: Result<(), CoreError>, id: &str| {
        done?;
        Ok(json!({ "ok": true, "id": id, "runId": open_run(&eval.file, id).ok() }))
    };
    match (method, &parts[..]) {
        ("GET", ["api", "health"]) => Ok(json!({ "ok": true })),
        ("GET", ["api", "meetings", id]) => meeting(eval, id),
        ("GET", ["api", "meetings", id, "llm-runs"]) => {
            let run_id = query.strip_prefix("run_id=").ok_or("give run_id")?;
            Ok(run(&eval.file, id, run_id)?)
        }
        ("POST", ["api", "meetings", id, "transcribe"]) => {
            started(eval.core.transcribe_meeting((*id).into()), id)
        }
        ("POST", ["api", "meetings", id, "enhance"]) => {
            started(eval.core.enhance_meeting((*id).into()), id)
        }
        ("POST", ["api", "meetings", id, "summarize"]) => {
            started(eval.core.summarize_meeting((*id).into()), id)
        }
        _ => Err("the eval tools do not need this request".into()),
    }
}

async fn serve(State(eval): State<Arc<Eval>>, request: Request) -> Response {
    let sent = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|h| h.to_str().ok());
    // As the Electron server: the health needs no token.
    let open = request.uri().path() == "/api/health";
    if !open && sent.and_then(|s| s.strip_prefix("Bearer ")) != Some(&eval.token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let (method, uri) = (request.method().clone(), request.uri().clone());
    let work = move || {
        answer(
            &eval,
            method.as_str(),
            uri.path(),
            uri.query().unwrap_or_default(),
        )
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(body)) if request.method() == "POST" => {
            (StatusCode::ACCEPTED, Json(body)).into_response()
        }
        Ok(Ok(body)) => Json(body).into_response(),
        Ok(Err(fault)) => {
            let body = json!({ "error": fault.to_string() });
            (StatusCode::BAD_REQUEST, Json(body)).into_response()
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Until the server or the wish to end. `stop` always runs, also after a fault of the server: else a model or a
/// helper would stay.
async fn until_end(
    serve: impl Future<Output = std::io::Result<()>>,
    end: impl Future<Output = ()>,
    stop: impl FnOnce() + Send + 'static,
) -> Result<(), Fault> {
    let done = tokio::select! {
        done = serve => done,
        () = end => Ok(()),
    };
    tokio::task::spawn_blocking(stop).await?;
    Ok(done?)
}

#[tokio::main]
async fn main() -> Result<(), Fault> {
    let var = |name: &str| env::var(name).map_err(|_| format!("set {name}"));
    let file = PathBuf::from(var("OPENSTYLE_DB_PATH")?);
    let port: u16 = var("PORT")?.parse()?;
    if port == 4649 {
        return Err("port 4649 belongs to the app".into());
    }
    let token = var("OPENSTYLE_AUTH_TOKEN")?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    use tokio::signal::unix::{SignalKind, signal};
    let (mut end, mut stop) = (
        signal(SignalKind::terminate())?,
        signal(SignalKind::interrupt())?,
    );
    // After this line, nothing leaves without `until_end`.
    let core = open(&file)?;
    let eval = Arc::new(Eval {
        core: core.clone(),
        file,
        token,
    });
    let app = Router::new().fallback(serve).with_state(eval);
    println!("the Rust core listens on port {port}");
    let end = async {
        tokio::select! {
            _ = end.recv() => {}
            _ = stop.recv() => {}
        }
    };
    let serve = async { axum::serve(listener, app).await };
    until_end(serve, end, move || core.stop()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(folder: &str, rows: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(folder);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("test.db");
        let db = Connection::open(&file).unwrap();
        let schema = include_str!("../../../crates/openstyle-db/src/schema68.sql");
        // The tables of the search need a library, and no check reads them.
        for part in ["model_configs", "own_servers", "api_keys", "settings"] {
            let from = schema.find(&format!("CREATE TABLE {part}")).unwrap();
            let end = from + schema[from..].find(");").unwrap() + 2;
            db.execute_batch(&schema[from..end]).unwrap();
        }
        db.execute_batch(rows).unwrap();
        (dir, file)
    }

    #[test]
    fn only_copies_and_only_models_on_this_mac() {
        let model = |p: &str| {
            format!(
                "INSERT INTO model_configs (provider, model_id, model_name, type) VALUES ('{p}', 'x', 'x', 'llm')"
            )
        };
        let near = model("local-mlx-llm");
        let refused = |folder: &str, rows: &str| {
            let (_dir, file) = data(folder, rows);
            check(&file).is_err()
        };
        assert!(!refused("copy", &near));
        assert!(!refused("Application Support/Openstyle-eval/out", &near));
        assert!(refused("Application Support/Openstyle", &near));
        assert!(refused("Application Support/Openstyle/x", &near));
        for provider in ["openai", "server", "local-llamacpp", "anthropic"] {
            assert!(refused("copy", &model(provider)), "{provider}");
        }
    }

    /// A link into the folder of the app, one in it that leads out, and a folder that is a link. Each refusal
    /// leaves all as it is.
    #[test]
    fn no_link_leads_into_the_app() {
        use std::os::unix::fs::symlink;
        let all = |folder: &Path| {
            let mut names: Vec<_> = fs::read_dir(folder)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        let (app, inside) = data("Application Support/Openstyle", "");
        let (copy, outside) = data("copy", "");
        let own = inside.parent().unwrap();
        symlink(&inside, copy.path().join("in.db")).unwrap();
        symlink(&outside, own.join("out.db")).unwrap();
        symlink(own, copy.path().join("folder")).unwrap();
        let (_old, beside) = data("other", "");
        fs::write(beside.with_file_name("freestyle.db"), "").unwrap();
        for file in [
            copy.path().join("in.db"),
            own.join("out.db"),
            copy.path().join("folder/out.db"),
            copy.path().join("folder/test.db"),
            beside.clone(),
        ] {
            let before = (
                all(own),
                all(copy.path()),
                all(beside.parent().unwrap()),
                fs::read(&file).unwrap(),
            );
            assert!(open(&file).is_err(), "{}", file.display());
            let after = (
                all(own),
                all(copy.path()),
                all(beside.parent().unwrap()),
                fs::read(&file).unwrap(),
            );
            assert!(before == after, "{}", file.display());
        }
        assert!(check(&outside).is_ok());
        drop(app);
    }

    #[test]
    fn a_setting_that_sends_a_task_away() {
        let refused = |key: &str, value: &str| {
            let rows = format!("INSERT INTO settings (key, value) VALUES ('{key}', '{value}')");
            let (_dir, file) = data("copy", &rows);
            check(&file).is_err()
        };
        let task = |provider: &str| {
            format!(
                r#"{{"meetingEnhance":{{"mode":"auto","modelOverride":{{"provider":"{provider}","model_id":"x"}}}}}}"#
            )
        };
        for provider in ["openai", "server", "anthropic", ""] {
            assert!(
                refused("llm_task_assignments", &task(provider)),
                "{provider}"
            );
        }
        assert!(refused("anything", r#"[{"a": {"providerId": "groq"}}]"#));
        assert!(!refused("llm_task_assignments", &task("local-mlx-llm")));
        let params = r#"{"meetingEnhance":{"mode":"custom","params":{"temperature":0}}}"#;
        assert!(!refused("llm_task_assignments", params));
        assert!(!refused("owner_name", "Ana, provider of trees"));
    }

    #[test]
    fn nothing_goes_to_the_network() {
        assert!(programs(Path::new("/x"), "/y".into()).offline);
    }

    /// The input is never deleted, whatever its name is, and neither is a file that is there already.
    #[test]
    fn the_input_stays() {
        let near = "INSERT INTO settings (key, value) VALUES ('a', 'b')";
        let (_dir, file) = data("copy", near);
        let own = file.with_file_name("openstyle-native.sqlite");
        let bytes = fs::read(&file).unwrap();

        // A link, and the same one at the next start.
        for _ in 0..2 {
            assert_eq!(link(&file).unwrap(), file.parent().unwrap());
            assert!(fs::symlink_metadata(&own).unwrap().is_symlink());
            assert_eq!(fs::read(&own).unwrap(), bytes);
        }
        // A link to something else, and a real file.
        fs::remove_file(&own).unwrap();
        std::os::unix::fs::symlink("other.db", &own).unwrap();
        assert!(link(&file).is_err());
        fs::remove_file(&own).unwrap();
        fs::write(&own, "precious").unwrap();
        assert!(link(&file).is_err());
        assert_eq!(fs::read(&own).unwrap(), b"precious");
        // The input itself has the name of the core.
        fs::rename(&file, &own).unwrap();
        assert_eq!(link(&own).unwrap(), own.parent().unwrap());
        assert!(!fs::symlink_metadata(&own).unwrap().is_symlink());
        assert_eq!(fs::read(&own).unwrap(), bytes);
    }

    #[tokio::test]
    async fn all_stops_also_after_a_fault_of_the_server() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        for broken in [true, false] {
            let stopped = Arc::new(AtomicBool::new(false));
            let sign = stopped.clone();
            let serve = async move {
                match broken {
                    true => Err(std::io::Error::other("no")),
                    false => std::future::pending().await,
                }
            };
            let end = async move {
                if broken {
                    std::future::pending().await
                }
            };
            let done = until_end(serve, end, move || sign.store(true, SeqCst)).await;
            assert_eq!((done.is_err(), stopped.load(SeqCst)), (broken, true));
        }
    }
}
