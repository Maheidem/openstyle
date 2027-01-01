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

/// Only a copy, and only models on this Mac.
fn check(file: &Path) -> Result<(), Fault> {
    let real = file.canonicalize()?;
    let apps = ["Openstyle", "OpenStyle", "Freestyle"];
    let mut parts = real.components().map(|c| c.as_os_str());
    while let Some(part) = parts.next() {
        let app = parts.clone().next().and_then(|p| p.to_str());
        if part == "Application Support" && app.is_some_and(|a| apps.contains(&a)) {
            return Err("this is the data of the app: give a copy".into());
        }
    }
    let far = "SELECT (SELECT count(*) FROM model_configs WHERE provider NOT IN ('local-mlx', 'local-mlx-llm'))
        + (SELECT count(*) FROM own_servers) + (SELECT count(*) FROM api_keys)";
    match read(&real)?.query_row(far, [], |r| r.get(0))? {
        0 => Ok(()),
        n => {
            Err(format!("{n} rows with a server, a key or a model that is not on this Mac").into())
        }
    }
}

fn open(file: &Path) -> Result<Arc<OpenstyleCore>, Fault> {
    check(file)?;
    let data = file.parent().ok_or("no folder")?;
    // The core has its own name for the file. The eval tools read the file by theirs.
    let name = data.join("openstyle-native.sqlite");
    let _ = fs::remove_file(&name);
    std::os::unix::fs::symlink(file.file_name().ok_or("no file")?, name)?;
    let here = env::current_dir()?;
    let text = |path: PathBuf| path.to_string_lossy().into_owned();
    let programs = Programs {
        mlx_worker: env::var("OPENSTYLE_MLX_ASR_WORKER").ok(),
        hf_home: Some(env::var("HF_HOME").map_err(|_| "set HF_HOME")?),
        helpers: Some(text(here.join("resources/bin/darwin-arm64"))),
        voice_models: Some(text(here.join("resources/models"))),
        ..Programs::default()
    };
    let vec0 = text(here.join("node_modules/sqlite-vec-darwin-arm64/vec0.dylib"));
    Ok(OpenstyleCore::new(
        text(data.into()),
        vec0,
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
    let core = open(&file)?;
    let eval = Arc::new(Eval {
        core: core.clone(),
        file,
        token,
    });
    let app = Router::new().fallback(serve).with_state(eval);
    use tokio::signal::unix::{SignalKind, signal};
    let (mut end, mut stop) = (
        signal(SignalKind::terminate())?,
        signal(SignalKind::interrupt())?,
    );
    println!("the Rust core listens on port {port}");
    tokio::select! {
        done = async { axum::serve(listener, app).await } => done?,
        _ = end.recv() => {}
        _ = stop.recv() => {}
    }
    tokio::task::spawn_blocking(move || core.stop()).await?;
    Ok(())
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
        for part in ["model_configs", "own_servers", "api_keys"] {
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
        // Another way to the same folder.
        let (dir, file) = data("Application Support/Openstyle", &near);
        let link = dir.path().join("link.db");
        std::os::unix::fs::symlink(file, &link).unwrap();
        assert!(check(&link).is_err());
    }
}
