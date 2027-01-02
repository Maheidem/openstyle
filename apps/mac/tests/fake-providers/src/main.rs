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

mod capture;
mod finder;
mod hub;
mod notes;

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
        "missing" => refuse(StatusCode::NOT_FOUND, "no such model"),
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
    let key = ["authorization", "x-api-key", "x-goog-api-key", "xi-api-key"];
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
        let value = match field.file_name().map(str::to_owned) {
            Some(file) => {
                let kind = field.content_type().unwrap_or_default().to_owned();
                json!({ "file": file, "type": kind, "bytes": field.bytes().await.unwrap().len() })
            }
            None => json!(field.text().await.unwrap()),
        };
        // A name that comes again makes a list.
        body[&name] = match body[&name].take() {
            Value::Null => value,
            Value::Array(mut all) => {
                all.push(value);
                all.into()
            }
            one => json!([one, value]),
        };
    }
    see(&seen, "speech", &headers, &body);
    let model = body["model"].as_str().or(body["model_id"].as_str());
    let model = model.unwrap_or_default().to_owned();
    if let Some(answer) = fault(&model, &seen).await {
        return answer;
    }
    if let Some(wait) = model.strip_prefix("sizes") {
        return sizes(body["file"]["bytes"].as_u64().unwrap_or(0), wait).await;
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

/// The model `sizes`: its text tells how long the sound is, so each other cut gives another text. Some
/// lengths fail, are silence, or give only the vocabulary. The tool `meeting-rows.mjs` has the same rule.
/// `sizes-<ms>` waits first.
async fn sizes(bytes: u64, wait: &str) -> Response {
    if let Some(ms) = wait.strip_prefix('-').and_then(|w| w.parse().ok()) {
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }
    match text_of(bytes / 2) {
        Some(text) => Json(json!({ "text": text })).into_response(),
        None => (StatusCode::BAD_GATEWAY, "no").into_response(),
    }
}

/// The text of a sound with `n` samples. `None`: it fails.
fn text_of(n: u64) -> Option<String> {
    const SENTENCES: [&str; 5] = [
        "Yes.",
        "We look at the garden.",
        "The trees can wait.",
        "Tom brings the new plan for the next week.",
        "I agree with the second part.",
    ];
    Some(match n {
        n if n % 7 == 0 => return None,
        n if n % 5 == 0 => String::new(),
        n if n % 11 == 0 => "Openstyle Friday".into(),
        n => {
            let more = (0..n / 32_000).map(|i| SENTENCES[((n + i) % 5) as usize]);
            let first = format!("Part {n} of the talk about the garden.");
            std::iter::once(&*first)
                .chain(more)
                .collect::<Vec<_>>()
                .join(" ")
        }
    })
}

/// The words of a text at equal distances in its sound, without the points, as the aligner gives them.
fn words_of(text: &str, n: u64) -> Value {
    let words: Vec<_> = text.split(' ').collect();
    let (ms, count) = (n / 16, words.len() as u64);
    let at = |i: u64| (i * ms / count) as f64 / 1000.0;
    let word = |(i, w): (usize, &&str)| {
        let i = i as u64;
        json!({ "text": w.trim_end_matches('.'), "start": at(i), "end": at(i + 1) })
    };
    words.iter().enumerate().map(word).collect()
}

/// The aligner knows the names of languages and not their codes. For some lengths it fails or finds
/// nothing.
fn align(request: &Value, n: u64) -> Value {
    let id = &request["id"];
    match n {
        _ if request["text"] == "odd words" => json!({ "id": id, "type": "aligned", "words": [
            { "text": "good", "start": 0.5, "end": 1 }, { "text": "x", "start": null, "end": 1 },
            { "text": "x", "start": "1", "end": 2 }, { "text": 5, "start": 1, "end": 2 }, { "text": "x", "end": 2 },
            null, "x", { "text": "back", "start": 2, "end": 1 },
        ] }),
        _ if request["language"] != "Portuguese" => json!({ "id": id, "error": "language" }),
        n if n % 3 == 0 => json!({ "id": id, "error": "no" }),
        n if n % 13 == 0 => json!({ "id": id, "type": "aligned", "words": [] }),
        n => {
            json!({ "id": id, "type": "aligned", "words": words_of(request["text"].as_str().unwrap(), n) })
        }
    }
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

/// A question with `<say>[…]</say>` names its own answers, one for each time that it comes:
/// `content`, `finish`, `thoughts`, `status` and `wait` in milliseconds.
async fn say(seen: &Seen, question: &str) -> Option<(Value, Response)> {
    let script = question.split_once("<say>")?.1.split_once("</say>")?.0;
    let script: Value = serde_json::from_str(script).expect("a script");
    let count = {
        let seen = seen.lock().unwrap();
        let same = |r: &&Value| {
            r["path"] != "template"
                && r["body"]
                    .to_string()
                    .contains(&*json!(question).to_string())
        };
        seen.iter().filter(same).count()
    };
    let all = script.as_array().expect("a list");
    let now = &all[(count - 1).min(all.len() - 1)];
    tokio::time::sleep(Duration::from_millis(now["wait"].as_u64().unwrap_or(0))).await;
    let status = StatusCode::from_u16(now["status"].as_u64().unwrap_or(200) as u16).unwrap();
    let content = match &now["content"] {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let finish = now["finish"].as_str().unwrap_or("stop");
    let usage = json!({ "prompt_tokens": 10, "completion_tokens": 3 });
    let message =
        json!({ "role": "assistant", "content": content, "reasoning_content": now["thoughts"] });
    let chat = json!({
        "choices": [{ "message": message, "text": content, "finish_reason": finish }],
        "usage": usage, "timings": { "predicted_n": 3 },
    });
    let answer = match status {
        StatusCode::OK => Json(chat).into_response(),
        _ => (status, content).into_response(),
    };
    Some((now.clone(), answer))
}

/// The same script for an answer that comes piece by piece. Also in it: `content` as a list of pieces, or
/// `repeat` for one piece many times, `gap` in
/// milliseconds between them, `calls` as `[name, input]`, and `fault` in the middle. Without a script it says "Fine."
async fn stream(seen: &Seen, body: &Value) -> Response {
    let messages = body["messages"].as_array().into_iter().flatten();
    let asked = messages.filter(|m| m["role"] == "user").next_back();
    let asked = asked
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default();
    let now = match say(seen, asked).await {
        Some((_, refused)) if refused.status() != StatusCode::OK => return refused,
        Some((now, _)) => now,
        None => json!({ "content": "Fine." }),
    };
    let chunk = |delta: Value, finish: Value| json!({ "model": "m", "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }] });
    let pieces = match &now["content"] {
        Value::Array(all) => all.clone(),
        Value::Null => vec![],
        one => vec![one.clone(); now["repeat"].as_u64().unwrap_or(1) as usize],
    };
    let mut all: Vec<Value> = pieces
        .into_iter()
        .map(|text| chunk(json!({ "content": text }), Value::Null))
        .collect();
    let calls = now["calls"].as_array().cloned().unwrap_or_default();
    for (i, call) in calls.iter().enumerate() {
        let own = json!({ "name": call[0], "arguments": call[1].to_string() });
        let own = json!({ "index": i, "id": format!("c{i}"), "type": "function", "function": own });
        all.push(chunk(json!({ "tool_calls": [own] }), Value::Null));
    }
    if now["fault"].is_string() {
        all.push(json!({ "error": { "message": now["fault"] } }));
    } else {
        let usual = if calls.is_empty() {
            "stop"
        } else {
            "tool_calls"
        };
        let finish = now["finish"].as_str().unwrap_or(usual);
        all.push(chunk(json!({}), json!(finish)));
        all.push(
            json!({ "choices": [], "usage": { "prompt_tokens": 10, "completion_tokens": 3 } }),
        );
    }
    let mut lines: Vec<String> = all.iter().map(|c| format!("data: {c}\n\n")).collect();
    lines.push("data: [DONE]\n\n".into());
    let gap = Duration::from_millis(now["gap"].as_u64().unwrap_or(0));
    let parts = futures_util::stream::unfold(lines.into_iter(), move |mut rest| async move {
        let line = rest.next()?;
        tokio::time::sleep(gap).await;
        Some((Ok::<_, std::io::Error>(line), rest))
    });
    let kind = [("content-type", "text/event-stream")];
    (kind, axum::body::Body::from_stream(parts)).into_response()
}

/// llama.cpp: the chat as text. The model `swap` has it at another place.
async fn template(
    State(seen): State<Seen>,
    uri: axum::http::Uri,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    see(&seen, "template", &headers, &body);
    if body["model"] == "a/swap" && uri.path() != "/upstream/a%2Fswap/apply-template" {
        return StatusCode::NOT_FOUND.into_response();
    }
    let text = body["messages"].as_array().unwrap().last().unwrap()["content"].clone();
    Json(json!({ "prompt": text })).into_response()
}

async fn completion(
    State(seen): State<Seen>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    see(&seen, "completion", &headers, &body);
    let prompt = body["prompt"].as_str().unwrap_or_default().to_owned();
    say(&seen, &prompt).await.expect("a script").1
}

/// models.dev
async fn registry(State(seen): State<Seen>, headers: HeaderMap) -> Response {
    see(&seen, "registry", &headers, &Value::Null);
    match &*hub::mode() {
        "registry-gone" => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        "registry-moved" => {
            let to = [("location", "/elsewhere/api.json")];
            return (StatusCode::FOUND, to).into_response();
        }
        "registry-endless" => return " ".repeat(20 << 20).into_response(),
        _ => {}
    }
    let model = json!({ "limit": { "context": 1000, "output": 50 } });
    Json(json!({ "groq": { "models": { "any": model } } })).into_response()
}

async fn chat(State(seen): State<Seen>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    see(&seen, "chat", &headers, &body);
    let model = body["model"].as_str().unwrap_or_default().to_owned();
    if let Some(answer) = fault(&model, &seen).await {
        return answer;
    }
    if body["stream"] == true {
        return stream(&seen, &body).await;
    }
    // Mistral takes a list of parts.
    let user = &body["messages"][1]["content"];
    let user = user
        .as_str()
        .or(user[0]["text"].as_str())
        .unwrap_or_default();
    if let Some((_, answer)) = say(&seen, user).await {
        return answer;
    }
    if let Some(wait) = model.strip_prefix("notes") {
        let ms = wait.trim_start_matches('-').parse().unwrap_or(0);
        tokio::time::sleep(Duration::from_millis(ms)).await;
        return notes::answer(&body);
    }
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

/// Deepgram takes the file as it is.
async fn listen(
    State(seen): State<Seen>,
    uri: axum::http::Uri,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let kind = headers.get("content-type").and_then(|v| v.to_str().ok());
    see(
        &seen,
        &uri.to_string(),
        &headers,
        &json!({ "type": kind, "bytes": body.len() }),
    );
    if let Some(answer) = fault(query(&uri, "model").as_deref().unwrap_or_default(), &seen).await {
        return answer;
    }
    Json(json!({ "results": { "channels": [{ "alternatives": [{ "transcript": SPEECH }] }] } }))
        .into_response()
}

fn query(uri: &axum::http::Uri, name: &str) -> Option<String> {
    let mut all = uri.query()?.split('&').filter_map(|p| p.split_once('='));
    all.find(|(key, _)| *key == name)
        .map(|(_, value)| value.replace('+', " "))
}

async fn token(State(seen): State<Seen>, headers: HeaderMap) -> Response {
    see(&seen, "token", &headers, &Value::Null);
    if headers.get("content-length").is_none() {
        return StatusCode::LENGTH_REQUIRED.into_response(); // as the real one
    }
    Json(json!({ "token": "one-time" })).into_response()
}

/// The live connections of the four providers. It counts the sound and says the text at the end.
/// The name of the model says what goes wrong.
async fn live(
    State(seen): State<Seen>,
    uri: axum::http::Uri,
    headers: HeaderMap,
    upgrade: axum::extract::WebSocketUpgrade,
) -> Response {
    if query(&uri, "model").as_deref() == Some("nova-3-refused") {
        return (StatusCode::UNAUTHORIZED, "bad key sk-abcdefgh").into_response();
    }
    if uri.query().is_some_and(|q| q.contains("leaks")) {
        let text =
            format!("no way to {uri}&access_token=secret_123&api_key=secret_123&key=secret_123");
        return (StatusCode::FORBIDDEN, text).into_response();
    }
    see(&seen, &uri.to_string(), &headers, &Value::Null);
    upgrade
        .on_upgrade(move |socket| talk(socket, seen, uri))
        .into_response()
}

async fn talk(mut socket: axum::extract::ws::WebSocket, seen: Seen, uri: axum::http::Uri) {
    use axum::extract::ws::Message;
    let path = uri.path().to_owned();
    let mut model = query(&uri, "model")
        .or(query(&uri, "model_id"))
        .unwrap_or_default();
    let (mut bytes, mut messages) = (0, vec![]);
    while let Some(Ok(message)) = socket.recv().await {
        let message = match message {
            Message::Binary(sound) => {
                bytes += sound.len();
                continue;
            }
            Message::Text(text) => text.to_string(),
            _ => break,
        };
        let value: Value = serde_json::from_str(&message).unwrap_or(json!(message));
        if let Some(name) = value["model"].as_str().or(value
            .pointer("/session/audio/input/transcription/model")
            .and_then(Value::as_str))
        {
            model = name.to_owned();
        }
        let sound = value["audio"]
            .as_str()
            .or(value["audio_base_64"].as_str())
            .unwrap_or_default();
        bytes += sound.trim_end_matches('=').len() * 3 / 4;
        if sound.is_empty() {
            messages.push(value.clone());
        }
        let text = match model.contains("empty") {
            true => "  ".into(),
            false => SPEECH.replace('\n', " "),
        };
        let answer = match model.as_str() {
            m if m.contains("never") => None,
            _ if value["type"] == "session.update" => Some(json!({ "type": "session.created" })),
            m if m.contains("drops") && bytes > 6_000 => break,
            m if m.contains("fails") && bytes > 6_000 => Some(match path.as_str() {
                "/v1/transcribe-websocket" => {
                    json!({ "error_code": 401, "error_message": "bad key sk-abcdefgh" })
                }
                _ => {
                    json!({ "type": "error", "message_type": "auth_error", "error": "bad key sk-abcdefgh" })
                }
            }),
            m if m.contains("mute") => None,
            m if m.contains("half") => (value["type"] == "finalize")
                .then(|| json!({ "tokens": [{ "text": "um send", "is_final": true }, { "text": " the", "is_final": false }] })),
            _ if value["type"] == "Finalize" => Some(
                json!({ "type": "Results", "is_final": true, "from_finalize": true, "channel": { "alternatives": [{ "transcript": text }] } }),
            ),
            _ if value["commit"] == true => {
                Some(json!({ "message_type": "committed_transcript", "text": text }))
            }
            _ if value["type"] == "finalize" => {
                Some(json!({ "tokens": [{ "text": text, "is_final": true }], "finished": true }))
            }
            _ if value["type"] == "input_audio_buffer.commit" => Some(
                json!({ "type": "conversation.item.input_audio_transcription.completed", "transcript": text }),
            ),
            _ => None,
        };
        if let Some(answer) = answer
            && socket
                .send(Message::text(answer.to_string()))
                .await
                .is_err()
        {
            break;
        }
    }
    seen.lock()
        .unwrap()
        .push(json!({ "path": "live", "model": model, "bytes": bytes, "messages": messages }));
}

/// The lists that cost nothing. `bad` is a key that no provider takes. A server under `/omlx` also
/// tells the kind of each model, and one under `/web` is something else.
async fn catalog(State(seen): State<Seen>, uri: axum::http::Uri, headers: HeaderMap) -> Response {
    see(&seen, uri.path(), &headers, &Value::Null);
    let key = seen.lock().unwrap().last().unwrap()["key"].clone();
    if key.as_str().is_some_and(|k| k.ends_with("bad")) {
        return (StatusCode::UNAUTHORIZED, "no").into_response();
    }
    let models = ["qwen3-asr", "team/chat", "bge-m3"];
    match uri.path() {
        "/web/v1/models" => "<html>".into_response(),
        "/omlx/v1/models/status" => Json(json!({ "models": [
            { "id": "folder", "model_alias": "team/chat", "model_type": "vlm" },
            { "id": "bge-m3", "model_type": "new-type" },
        ] }))
        .into_response(),
        _ => Json(json!({ "data": models.map(|id| json!({ "id": id })) })).into_response(),
    }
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
        let samples = bytes.len() as u64 / 2;
        if request["type"] == "align" {
            // A file next to the program says that it does not answer.
            let program = std::env::args().next().unwrap();
            if Path::new(&program).with_file_name("align.wait").exists() {
                std::thread::sleep(Duration::from_secs(60));
            }
            say(align(&request, samples));
            continue;
        }
        if request["word_timestamps"] == true {
            say(match text_of(samples) {
                None => json!({ "id": request["id"], "error": "no" }),
                Some(text) => json!({
                    "id": request["id"], "type": "final", "text": text,
                    "words": if samples.is_multiple_of(3) { Value::Null } else { words_of(&text, samples) },
                }),
            });
            continue;
        }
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

/// The Core ML worker. It loads a model after its start, and says what it got.
fn coreml() -> ! {
    println!("{}", json!({ "type": "started" }));
    let mut loaded = Value::Null;
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let request: Value = serde_json::from_str(&line).unwrap();
        let id = &request["id"];
        let answer = match request["type"].as_str().unwrap() {
            "load" => {
                loaded = request.clone();
                json!({ "id": id, "type": "ready" })
            }
            _ if loaded.is_null() => json!({ "id": id, "type": "error", "error": "no model" }),
            _ => {
                let there = Path::new(request["audioPath"].as_str().unwrap()).exists();
                let text = format!("{loaded} | {request} | {there}");
                json!({ "id": id, "type": "result", "text": text })
            }
        };
        println!("{answer}");
    }
    std::process::exit(0);
}

#[tokio::main]
async fn main() {
    let program = std::env::args().next().unwrap_or_default();
    let program = Path::new(&program);
    let name = program.file_name().and_then(|n| n.to_str());
    if name == Some("coreml-asr") {
        coreml();
    }
    if name == Some("macos-calendar") {
        capture::calendar(program.parent().expect("a folder")).await;
        return;
    }
    if name == Some("fluidaudio-diarize") {
        capture::diarize(program.parent().expect("a folder")).await;
        return;
    }
    if name == Some("ffmpeg") {
        capture::ffmpeg(program.parent().expect("a folder")).await;
        return;
    }
    if name == Some("macos-meeting-capture") {
        capture::run(program.parent().expect("a folder")).await;
        return;
    }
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
    } else if std::env::args().any(|a| a == "--embed" || a == "--rerank") {
        println!(
            "{}",
            json!({ "type": "ready", "port": address.port(), "dims": 768 })
        );
    } else if std::env::args().any(|a| a == "--llm") {
        // A test can say how much memory the models may take: in a file beside the program.
        let program = std::env::args().next().unwrap_or_default();
        let room = std::fs::read_to_string(Path::new(&program).with_file_name("memory"));
        let room = room.ok().and_then(|r| r.parse::<u64>().ok());
        let metal = json!({ "max_recommended_working_set_size": room });
        println!(
            "{}",
            json!({ "type": "ready", "port": address.port(), "metal": metal })
        );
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
        .route("/v1/listen", post(listen).get(live))
        .route("/v1/speech-to-text", post(speech))
        .route("/v1/speech-to-text/realtime", get(live))
        .route("/v1/single-use-token/realtime_scribe", post(token))
        .route("/v1/transcribe-websocket", get(live))
        .route("/v1/realtime", get(live))
        .route("/inference", post(speech))
        .route("/v1/embeddings", post(finder::embed))
        .route("/v1/rerank", post(finder::rerank))
        .route("/v1/chat/completions", post(chat))
        .route("/apply-template", post(template))
        .route("/upstream/{model}/apply-template", post(template))
        .route("/v1/completions", post(completion))
        .route("/api.json", get(registry))
        .route("/elsewhere/api.json", get(registry))
        .route("/v1/messages", post(own_form))
        .route("/v1/models/{call}", post(own_form))
        .route("/v1/models", get(catalog))
        .route("/v1/projects", get(catalog))
        .route("/v1/key", get(catalog))
        .route("/web/v1/models", get(catalog))
        .route("/omlx/v1/models", get(catalog))
        .route("/omlx/v1/models/status", get(catalog))
        .merge(hub::routes())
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
