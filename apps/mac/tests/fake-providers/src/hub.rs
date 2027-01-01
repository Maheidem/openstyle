//! A false Hugging Face: the file list of a repository and its files. `POST /hub/<mode>` says what
//! goes wrong from then on.

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::Path,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{sync::Mutex, time::Duration};

static MODE: Mutex<String> = Mutex::new(String::new());
/// The commit that somebody asked for.
static PINNED: Mutex<String> = Mutex::new(String::new());
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

pub fn mode() -> String {
    MODE.lock().unwrap().clone()
}

fn files(repo: &str) -> Vec<(&'static str, usize)> {
    match repo {
        "ggerganov/whisper.cpp" => vec![("README.md", 10), ("ggml-tiny-q5_1.bin", 31_000_000)],
        "whispernotes/cohere-transcribe-2-nano-coreml" => vec![
            ("cohere-transcribe-2-nano-coreml.zip", 5_000),
            ("nano-runtime.zip", 5_000),
        ],
        r if r.starts_with("FluidInference/") => vec![
            ("README.md", 10),
            ("config.json", 20),
            ("extra/notes.json", 20),
            ("Encoder.mlmodelc/weights/weight.bin", 300_000),
            ("Encoder.mlmodelc/100%41 of it.json", 20),
        ],
        _ => vec![
            ("README.md", 10),
            ("config.json", 20),
            ("model.safetensors", 300_000),
            ("optiq/mtp.safetensors", 5_000),
        ],
    }
}

fn content(path: &str, size: usize) -> Vec<u8> {
    let mut all = vec![path.len() as u8; size];
    let start = path.len().min(size);
    all[..start].copy_from_slice(&path.as_bytes()[..start]);
    all
}

/// The list of one commit. Its files come from there too.
async fn list_of(
    Path((org, name, sha)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    *PINNED.lock().unwrap() = sha.clone();
    let sha = if mode() == "other-commit" { SHA } else { &sha };
    answer(&org, &name, sha, headers)
}

async fn list(Path((org, name)): Path<(String, String)>, headers: HeaderMap) -> Response {
    answer(&org, &name, SHA, headers)
}

fn answer(org: &str, name: &str, sha: &str, headers: HeaderMap) -> Response {
    // Nobody may send a key here.
    assert!(headers.get("authorization").is_none());
    let siblings = files(&format!("{org}/{name}")).into_iter().map(|(path, size)| {
        let bytes = content(path, size);
        let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        let path = match mode().as_str() {
            "evil" => "../../../evil".into(),
            "question" => format!("{path}?x=1"),
            "hash" => format!("{path}#x"),
            "control" => format!("{path}\n"),
            _ => path.to_owned(),
        };
        // Only a large file has its SHA-256 in the list.
        match size > 1_000 {
            true => json!({ "rfilename": path, "size": size, "blobId": "aa", "lfs": { "sha256": hash, "size": size } }),
            false => json!({ "rfilename": path, "size": size, "blobId": format!("b{size:03}") }),
        }
    });
    let siblings: Vec<Value> = siblings.collect();
    if mode() == "endless-list" {
        return " ".repeat(10 << 20).into_response();
    }
    Json(json!({ "sha": sha, "siblings": siblings })).into_response()
}

/// Hugging Face sends each large file from another address.
async fn resolve(Path((org, name, sha, path)): Path<(String, String, String, String)>) -> Response {
    if sha != SHA && sha != *PINNED.lock().unwrap() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = path.replace('%', "%25").replace(' ', "%20");
    let to = match mode().as_str() {
        "to-http" => "http://192.0.2.1/x".into(),
        "to-private" => "https://10.0.0.1/x".into(),
        "to-this-mac" => "https://localhost/x".into(),
        "around" => format!("/{org}/{name}/resolve/{sha}/{path}"),
        _ => format!("/cdn/{org}/{name}/{path}"),
    };
    (StatusCode::FOUND, [("location", to)]).into_response()
}

async fn cdn(Path((org, name, path)): Path<(String, String, String)>) -> Response {
    let known = files(&format!("{org}/{name}"));
    let Some((path, size)) = known.into_iter().find(|(p, _)| *p == path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut bytes = content(path, size);
    match mode().as_str() {
        "html" => return ([("content-type", "text/html")], "<html>").into_response(),
        "gone" => return StatusCode::NOT_FOUND.into_response(),
        "wrong" => bytes[size - 1] ^= 1,
        "endless" => {
            let more = Bytes::from(vec![0; 64 << 10]);
            let all =
                futures_util::stream::repeat_with(move || Ok::<_, std::io::Error>(more.clone()));
            return Body::from_stream(all).into_response();
        }
        // Half of the file, and then nothing or an end.
        "slow" | "drops" if size > 1_000 => {
            let drops = mode() == "drops";
            if drops {
                *MODE.lock().unwrap() = String::new();
            }
            let half = Bytes::from(bytes[..size / 2].to_vec());
            let rest = async move {
                if !drops {
                    tokio::time::sleep(Duration::from_secs(120)).await;
                }
                Err(std::io::Error::other("lost"))
            };
            use futures_util::StreamExt;
            let first = futures_util::stream::iter([Ok(half)]);
            let body = first.chain(futures_util::stream::once(rest));
            return Response::new(Body::from_stream(body));
        }
        _ => {}
    }
    bytes.into_response()
}

pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    let set = |Path(mode): Path<String>| async move { *MODE.lock().unwrap() = mode };
    Router::new()
        .route("/hub/{mode}", post(set))
        .route("/api/models/{org}/{name}", get(list))
        .route("/api/models/{org}/{name}/revision/{sha}", get(list_of))
        .route("/{org}/{name}/resolve/{sha}/{*path}", get(resolve))
        .route("/cdn/{org}/{name}/{*path}", get(cdn))
}
