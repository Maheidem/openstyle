//! False providers for the tests, on this Mac only. The arguments are those of the real programs:
//!
//!   (none)                       a cloud or a server of the person. It prints its address
//!   --model M                    the MLX speech worker: JSON lines on the standard input
//!   --llm --model M --port P …   the MLX language worker
//!   --model F --port P --host H  the Whisper server
//!
//! It stops when its standard input closes, so it never outlives the test that started it.
//! The name of the model says what goes wrong: see `fault`.

use axum::{
    Json, Router,
    extract::{Multipart, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, Write},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::io::AsyncReadExt;

const SPEECH: &str = "um send the report\ntomorrow at nine am";

/// All requests, oldest first. `GET /seen` gives them to the test.
type Seen = Arc<Mutex<Vec<Value>>>;

/// `Some`: this is the answer. The names of the models are only for the tests.
async fn fault(model: &str, seen: &Seen) -> Option<Response> {
    let count = |s: &Seen| {
        let seen = s.lock().unwrap();
        seen.iter().filter(|r| r["body"]["model"] == model).count()
    };
    let refuse = |status: StatusCode, text: &'static str| Some((status, text).into_response());
    match model {
        "broken" => refuse(StatusCode::INTERNAL_SERVER_ERROR, "it broke"),
        "busy-twice" if count(seen) < 3 => refuse(StatusCode::TOO_MANY_REQUESTS, "slow down"),
        "refused" => refuse(StatusCode::UNAUTHORIZED, "bad key"),
        "tells-key" => refuse(
            StatusCode::UNAUTHORIZED,
            "wrong\n\tkey: sk-proj-abcdef123456 Bearer k",
        ),
        "refuses-long" => Some((StatusCode::FORBIDDEN, "x ".repeat(4 << 20)).into_response()),
        "redirect" => {
            let to = [("location", "/v1/elsewhere")];
            Some((StatusCode::TEMPORARY_REDIRECT, to).into_response())
        }
        "silent" => {
            tokio::time::sleep(Duration::from_secs(120)).await;
            None
        }
        "no-json" => Some("<html>".into_response()),
        _ => None,
    }
}

fn see(seen: &Seen, path: &str, headers: &HeaderMap, body: &Value) {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    seen.lock().unwrap().push(json!({
        "path": path, "key": header("authorization"),
        "prefix_cache": header("x-openstyle-prefix-cache"), "body": body,
    }));
}

async fn speech(State(seen): State<Seen>, headers: HeaderMap, mut form: Multipart) -> Response {
    let mut body = json!({});
    while let Some(field) = form.next_field().await.unwrap() {
        let name = field.name().unwrap().to_owned();
        body[name] = match field.file_name().map(str::to_owned) {
            Some(file) => {
                let kind = field.content_type().unwrap_or_default().to_owned();
                json!({ "file": file, "type": kind, "bytes": field.bytes().await.unwrap().len() })
            }
            None => json!(field.text().await.unwrap()),
        };
    }
    see(&seen, "speech", &headers, &body);
    let model = body["model"].as_str().unwrap_or_default().to_owned();
    if let Some(answer) = fault(&model, &seen).await {
        return answer;
    }
    let text = match model.as_str() {
        // Writes the vocabulary hint back and hears nothing.
        "echo" => body["prompt"].as_str().unwrap_or_default(),
        "nothing" => "",
        "no-text" => return Json(json!({ "error": "not a speech model" })).into_response(),
        _ => SPEECH,
    };
    Json(json!({ "text": text, "language": "english" })).into_response()
}

/// The target of the redirect. Nobody may come here with a key.
async fn elsewhere(State(seen): State<Seen>, headers: HeaderMap) -> &'static str {
    see(&seen, "elsewhere", &headers, &Value::Null);
    "{}"
}

/// Cleans the marked text with a fixed rule: no "um", a capital, a period.
fn clean(user: &str) -> String {
    let inside = |tag: &str| {
        let text = user.split_once(&format!("<{tag}>\n"))?.1;
        Some(text.split_once(&format!("\n</{tag}>"))?.0.to_owned())
    };
    let text = inside("transcript")
        .or_else(|| inside("text"))
        .unwrap_or_default()
        .replace("um ", "");
    let mut letters = text.chars();
    let first: String = letters
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .collect();
    format!("{first}{}.", letters.as_str().trim_end_matches('.'))
}

async fn chat(State(seen): State<Seen>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    see(&seen, "chat", &headers, &body);
    let model = body["model"].as_str().unwrap_or_default().to_owned();
    if let Some(answer) = fault(&model, &seen).await {
        return answer;
    }
    let user = body["messages"][1]["content"].as_str().unwrap_or_default();
    let words = user.split_whitespace().count();
    let (text, finish) = match model.as_str() {
        "cut" => ("Half of".into(), "length"),
        "thinks" => (format!("<think>hm</think>{}", clean(user)), "stop"),
        "loses-facts" if user.contains("<text>") => ("Send it.".into(), "stop"),
        "small" if words > 120 => {
            let text = r#"{"error":{"code":"context_length_exceeded"}}"#;
            return (StatusCode::BAD_REQUEST, text).into_response();
        }
        _ => (clean(user), "stop"),
    };
    Json(json!({
        "choices": [{ "message": { "role": "assistant", "content": text }, "finish_reason": finish }],
        "usage": { "prompt_tokens": 10, "completion_tokens": 3 },
    }))
    .into_response()
}

fn argument(name: &str) -> Option<String> {
    let mut all = std::env::args().skip_while(|a| a != name);
    all.nth(1)
}

/// The MLX speech worker. A language that is not sent is found: English.
fn worker(model: &str) -> ! {
    let say = |line: Value| {
        println!("{line}");
        std::io::stdout().flush().unwrap();
    };
    eprintln!("loading {model}");
    if model.contains("Nano") || model.contains("nano") {
        eprintln!("not in the cache and offline");
        std::process::exit(1);
    }
    say(json!({ "type": "ready", "model": model }));
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let request: Value = serde_json::from_str(&line).unwrap();
        let bytes = std::fs::read(request["audio_path"].as_str().unwrap()).unwrap();
        if request["context"] == "crash" {
            std::process::exit(9);
        }
        if request["context"] == "wait" {
            std::thread::sleep(Duration::from_secs(60));
        }
        println!("a log line");
        say(json!({ "id": 999, "type": "final", "text": "of another request" }));
        let mut answer = json!({ "id": request["id"], "type": "final", "text": SPEECH });
        if request["language"].is_null() {
            answer["language"] = "English".into();
        }
        if request["context"] == "refuse" {
            answer = json!({ "id": request["id"], "error": "no sound" });
        }
        if request["context"] == "tell" {
            answer["text"] = json!(format!("{} {request}", bytes.len()));
        }
        say(answer);
    }
    std::process::exit(0)
}

#[tokio::main]
async fn main() {
    let port = argument("--port");
    if let (None, Some(model)) = (&port, argument("--model")) {
        worker(&model);
    }
    let address = format!("127.0.0.1:{}", port.as_deref().unwrap_or("0"));
    let listener = tokio::net::TcpListener::bind(address).await.expect("port");
    let address = listener.local_addr().expect("address");
    if port.is_none() {
        println!("http://{address}");
    } else if std::env::args().any(|a| a == "--llm") {
        println!("{}", json!({ "type": "ready", "port": address.port() }));
    }
    let seen = Seen::default();
    let app = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route(
            "/seen",
            get(|State(s): State<Seen>| async move { Json(s.lock().unwrap().clone()) }),
        )
        .route("/v1/audio/transcriptions", post(speech))
        .route("/v1/elsewhere", post(elsewhere))
        .route("/inference", post(speech))
        .route("/v1/chat/completions", post(chat))
        .with_state(seen);
    let parent_gone = async {
        let mut rest = Vec::new();
        let _ = tokio::io::stdin().read_to_end(&mut rest).await;
    };
    tokio::select! {
        r = axum::serve(listener, app) => r.expect("server"),
        () = parent_gone => {}
    }
    // The blocking read of the standard input would hold the runtime.
    std::process::exit(0);
}
