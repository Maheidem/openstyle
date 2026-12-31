//! False providers for the tests, on this Mac only. The arguments are those of the real programs:
//!
//!   (none)                       a cloud or a server of the person. It prints its address
//!   --model M                    the MLX speech worker: JSON lines on the standard input
//!   --llm --model M --port P …   the MLX language worker
//!   --model F --port P --host H  the Whisper server
//!   a name of `macos-…`          that helper: see `helper`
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
    fs::OpenOptions,
    io::{BufRead, Read, Write},
    path::Path,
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
        "slow" => {
            tokio::time::sleep(Duration::from_millis(1_500)).await;
            None
        }
        "slow-broken" => {
            tokio::time::sleep(Duration::from_millis(1_500)).await;
            refuse(StatusCode::INTERNAL_SERVER_ERROR, "it broke")
        }
        "no-json" => Some("<html>".into_response()),
        _ => None,
    }
}

fn see(seen: &Seen, path: &str, headers: &HeaderMap, body: &Value) {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let key = ["authorization", "x-api-key", "x-goog-api-key"];
    let key = key.iter().find_map(|name| header(name));
    seen.lock().unwrap().push(json!({
        "path": path, "key": key, "version": header("anthropic-version"),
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
    // Mistral takes a list of parts.
    let user = &body["messages"][1]["content"];
    let user = user
        .as_str()
        .or(user[0]["text"].as_str())
        .unwrap_or_default();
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

/// Anthropic and Google: their own form of a request, and an answer that also has thoughts.
async fn own_form(
    State(seen): State<Seen>,
    uri: axum::http::Uri,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let google = uri.path().split("/models/").nth(1);
    let model = google.map(|m| m.trim_end_matches(":generateContent"));
    let model = model
        .or(body["model"].as_str())
        .unwrap_or_default()
        .to_owned();
    see(&seen, uri.path(), &headers, &body);
    if let Some(answer) = fault(&model, &seen).await {
        return answer;
    }
    let cut = model == "cut";
    let answer = if google.is_some() {
        let parts = body["contents"][0]["parts"].as_array().unwrap();
        let text = clean(parts.last().unwrap()["text"].as_str().unwrap());
        json!({
            "candidates": [{
                "content": { "parts": [{ "text": "hm", "thought": true }, { "text": text }] },
                "finishReason": if cut { "MAX_TOKENS" } else { "STOP" },
            }],
            "usageMetadata": { "promptTokenCount": 10, "candidatesTokenCount": 3, "thoughtsTokenCount": 2 },
        })
    } else {
        let text = clean(body["messages"][0]["content"][0]["text"].as_str().unwrap());
        json!({
            "content": [{ "type": "thinking", "thinking": "hm" }, { "type": "text", "text": text }],
            "stop_reason": if cut { "max_tokens" } else { "end_turn" },
            "usage": { "input_tokens": 6, "cache_read_input_tokens": 4, "output_tokens": 5 },
        })
    };
    Json(answer).into_response()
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
    // Large ones.
    let start = match model {
        m if m.contains("parakeet") => 400,
        m if m.contains("5bit") => 4_000,
        _ => 0,
    };
    std::thread::sleep(Duration::from_millis(start));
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

/// A helper for macOS that only uses its own folder, so it needs no permission. `calls` gets the
/// arguments of each start. The key listener says the lines that a test writes to `keys`. With a
/// file `broken`, each helper fails with its text.
fn helper(name: &str, folder: &Path) {
    let file = |name: &str| folder.join(name);
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut calls = OpenOptions::new();
    let mut calls = calls.create(true).append(true).open(file("calls")).unwrap();
    // One write: two helpers can start at the same time.
    let call = format!("{} {}", &name[6..], args.join(" "));
    let line = format!("{}\n", call.trim());
    calls.write_all(line.as_bytes()).unwrap();
    if let Ok(text) = std::fs::read_to_string(file("broken")) {
        eprintln!("{text}");
        std::process::exit(if text == "permission" { 2 } else { 1 });
    }
    match (name, args.first().map(String::as_str)) {
        ("macos-output-volume", Some("get")) => {
            let volume = std::fs::read_to_string(file("volume")).unwrap_or("0.8".into());
            println!(
                "{}",
                json!({ "deviceId": 7, "volume": volume.parse::<f64>().unwrap() })
            );
        }
        ("macos-output-volume", _) => std::fs::write(file("volume"), &args[1]).unwrap(),
        ("macos-key-listener", _) => {
            std::thread::spawn(|| {
                let _ = std::io::stdin().read_to_end(&mut vec![]);
                std::process::exit(0);
            });
            println!("READY");
            let mut said = 0;
            loop {
                let lines = std::fs::read_to_string(file("keys")).unwrap_or_default();
                for line in lines.lines().skip(said) {
                    said += 1;
                    if line == "crash" {
                        std::process::exit(9);
                    }
                    println!("{line}");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        _ => {}
    }
    std::process::exit(0);
}

#[tokio::main]
async fn main() {
    let program = std::env::args().next().unwrap_or_default();
    let program = Path::new(&program);
    let name = program.file_name().and_then(|n| n.to_str());
    if let Some(name) = name.filter(|n| n.starts_with("macos-")) {
        helper(name, program.parent().expect("a folder"));
    }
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
        .route("/v1/messages", post(own_form))
        .route("/v1/models/{call}", post(own_form))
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
