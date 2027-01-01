//! The false models of the search. A vector counts the words of its text, so texts with the same words are near.
//! The file `finder.mode` beside the program says what goes wrong.

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::path::Path;

const DIMS: usize = 768;

fn beside(name: &str) -> std::path::PathBuf {
    Path::new(&std::env::args().next().unwrap_or_default()).with_file_name(name)
}

fn mode() -> String {
    std::fs::read_to_string(beside("finder.mode")).unwrap_or_default()
}

fn words(text: &str) -> Vec<String> {
    let all = text.split(|c: char| !c.is_alphanumeric());
    all.filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// One line for each request: how many texts, and the first one.
fn tell(kind: &str, texts: &[Value]) {
    use std::io::Write;
    let file = std::fs::File::options()
        .create(true)
        .append(true)
        .open(beside("finder.calls"));
    let first = texts.first().and_then(Value::as_str).unwrap_or_default();
    let _ = writeln!(file.expect("calls"), "{kind} {} {first}", texts.len());
}

pub async fn embed(Json(body): Json<Value>) -> Response {
    let texts = body["input"].as_array().cloned().unwrap_or_default();
    tell("embed", &texts);
    let mode = mode();
    if mode == "slow" {
        tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
    }
    if mode == "crash" {
        std::process::exit(9);
    }
    if mode == "refuse" || texts.len() > 32 {
        return (StatusCode::BAD_REQUEST, "no").into_response();
    }
    let dims = if mode == "short" { DIMS - 1 } else { DIMS };
    let row = |(i, text): (usize, &Value)| {
        let text = text.as_str().unwrap();
        let start = ["title: none | text: ", "task: search result | query: "];
        let text = start
            .iter()
            .find_map(|s| text.strip_prefix(s))
            .expect("a prompt");
        let mut vector = vec![0.001_f64; dims];
        for word in words(text) {
            let place = word
                .bytes()
                .fold(7_usize, |h, b| (h * 31 + b as usize) % 765);
            vector[place] += 1.0;
        }
        let length = vector.iter().map(|x| x * x).sum::<f64>().sqrt();
        let vector: Vec<f64> = vector.iter().map(|x| x / length).collect();
        json!({ "index": i, "embedding": vector })
    };
    let mut data: Vec<Value> = texts.iter().enumerate().map(row).collect();
    match &*mode {
        "missing" => _ = data.pop(),
        "null" => data[0]["embedding"][3] = Value::Null,
        // The order of the answer does not matter.
        _ => data.reverse(),
    }
    Json(json!({ "data": data })).into_response()
}

/// How many words of the question are in each text.
pub async fn rerank(Json(body): Json<Value>) -> Response {
    let texts = body["documents"].as_array().cloned().unwrap_or_default();
    tell("rerank", &texts);
    let mode = mode();
    if mode == "refuse" || texts.len() > 64 {
        return (StatusCode::BAD_REQUEST, "no").into_response();
    }
    let asked = words(body["query"].as_str().unwrap());
    let score = |text: &Value| {
        let own = words(text.as_str().unwrap());
        asked.iter().filter(|w| own.contains(w)).count() as f64 / asked.len().max(1) as f64
    };
    let mut scores: Vec<f64> = texts.iter().map(score).collect();
    if mode == "missing" {
        scores.pop();
    }
    Json(json!({ "scores": scores })).into_response()
}
