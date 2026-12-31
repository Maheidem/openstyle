//! What a server of the person has, and whether a key of a cloud works.

use crate::{
    http::{Error, Http, server_base},
    re,
};
use reqwest::RequestBuilder;
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Speech,
    Llm,
    Embedding,
    Rerank,
    Tts,
    Other,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// oMLX tells the kind of each model. For others the name tells it.
    pub omlx: bool,
    pub models: Vec<(String, Kind)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Unreachable,
    /// The server wants another key.
    Unauthorized,
    NotOpenAi,
}

pub fn kind_of_name(id: &str) -> Kind {
    let id = id.to_lowercase();
    let words = re!(r"[^a-z0-9]+", "").split(&id);
    let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
    if has(&["markitdown"]) {
        Kind::Other
    } else if id.contains("embed") || has(&["bge", "gte", "minilm", "mxbai", "e5"]) {
        Kind::Embedding
    } else if id.contains("rerank") {
        Kind::Rerank
    } else if has(&["tts", "kokoro", "orpheus", "chatterbox", "outetts", "bark"])
        || id.contains("text-to-speech")
    {
        Kind::Tts
    } else if has(&[
        "asr",
        "stt",
        "whisper",
        "parakeet",
        "canary",
        "sensevoice",
        "moonshine",
        "voxtral",
        "wav2vec",
        "wav2vec2",
    ]) || id.contains("transcri")
        || id.contains("speech-to-text")
    {
        Kind::Speech
    } else {
        Kind::Unknown
    }
}

fn kind_of_type(name: &str) -> Option<Kind> {
    Some(match name {
        "llm" | "vlm" => Kind::Llm,
        "audio_stt" => Kind::Speech,
        "audio_tts" => Kind::Tts,
        "audio_sts" | "markitdown" => Kind::Other,
        "embedding" => Kind::Embedding,
        "reranker" => Kind::Rerank,
        _ => return None,
    })
}

/// Reads the model list. It loads no model.
pub async fn look(http: &Http, address: &str, key: Option<&str>) -> Result<Found, Fault> {
    let base = server_base(address);
    let get = async |path: &str, limit| {
        let send = |client: &reqwest::Client| bearer(client.get(format!("{base}{path}")), key);
        http.once("server", Duration::from_millis(limit), send)
            .await
    };
    let list = get("/models", 3000).await.map_err(|e| match e {
        Error::Refused(_, 401 | 403, _) => Fault::Unauthorized,
        Error::Refused(_, 404, _) | Error::Answer(_) => Fault::NotOpenAi,
        _ => Fault::Unreachable,
    })?;
    let list = list["data"].as_array().ok_or(Fault::NotOpenAi)?;
    // Only oMLX has this one.
    let status = get("/models/status", 2000).await.unwrap_or_default();
    let status = status["models"].as_array();
    let named = |field: &str, id: &str| {
        // The last one of the same name counts, as in the Electron app.
        let mut all = status.into_iter().flatten().rev();
        all.find(|m| m[field] == id)
    };
    let kind = |id: &str| {
        let entry = named("model_alias", id).or_else(|| named("id", id));
        let kind = entry.and_then(|e| e["model_type"].as_str());
        kind.and_then(kind_of_type).unwrap_or(kind_of_name(id))
    };
    let ids = list.iter().filter_map(|m| m["id"].as_str());
    Ok(Found {
        omlx: status.is_some(),
        models: ids.map(|id| (id.to_owned(), kind(id))).collect(),
    })
}

fn bearer(request: RequestBuilder, key: Option<&str>) -> RequestBuilder {
    match key {
        Some(key) => request.bearer_auth(key),
        None => request,
    }
}

const WRONG: &str = "Invalid API key. Please check and try again.";

/// Asks the provider with a request that costs nothing. `Err`: the text for the person. `base`: the
/// address of the provider up to its version.
pub async fn check_key(http: &Http, provider: &str, base: &str, key: &str) -> Result<(), String> {
    let (start, hint) = match provider {
        "openai" => ("sk-", r#"OpenAI keys start with "sk-"."#),
        "groq" => ("gsk_", r#"Groq keys start with "gsk_"."#),
        "openrouter" => ("sk-or-", r#"OpenRouter keys start with "sk-or-"."#),
        _ => ("", ""),
    };
    if !key.starts_with(start) {
        return Err(hint.into());
    }
    let (label, path) = match provider {
        "openai" => ("OpenAI", "/models?limit=1"),
        "groq" => ("Groq", "/models"),
        "deepgram" => ("Deepgram", "/projects"),
        // A key only for speech can read this list, and not the page of the person.
        "elevenlabs" => ("ElevenLabs", "/models"),
        "anthropic" => ("Anthropic", "/models"),
        "google" => ("Google", "/models?pageSize=1"),
        "mistral" => ("Mistral", "/models"),
        "openrouter" => ("OpenRouter", "/key"),
        "vercel" => ("Vercel", "/models"),
        _ => return Ok(()),
    };
    let send = |client: &reqwest::Client| {
        let request = client.get(format!("{base}{path}"));
        match provider {
            "deepgram" => request.header("authorization", format!("Token {key}")),
            "elevenlabs" => request.header("xi-api-key", key),
            "anthropic" => request
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01"),
            // The Electron app writes this key into the address. Addresses go into logs.
            "google" => request.header("x-goog-api-key", key),
            _ => request.bearer_auth(key),
        }
    };
    match http.once(provider, Duration::from_secs(10), send).await {
        // Whatever it says, it took the key.
        Ok(_) | Err(Error::Answer(_)) => Ok(()),
        Err(Error::Refused(_, status, _)) => Err(match (provider, status) {
            (_, 401) if provider != "google" => WRONG.into(),
            ("google", 400 | 403) | ("vercel", 403) => WRONG.into(),
            ("openai", 403) => {
                "API key lacks permission. Check your OpenAI project settings.".into()
            }
            ("anthropic", 403) => "API key lacks permission.".into(),
            _ => format!("{label} returned HTTP {status}."),
        }),
        Err(Error::Timeout(..)) => {
            Err("Validation timed out. Check your network and try again.".into())
        }
        Err(_) => Err(format!(
            "Could not reach {provider} API. Check your network and try again."
        )),
    }
}

/// The end of a key, so that a person can tell two keys apart.
pub fn key_hint(key: &str) -> String {
    let short = crate::js::len(key) <= 8;
    let end = if short { "" } else { crate::js::last(key, 4) };
    format!("…{end}")
}

/// Why a value of a setting is not valid, with the rules of the Electron app. A key without a rule
/// takes each value.
pub fn setting_fault(key: &str, value: &str) -> Option<&'static str> {
    let one_of = |list: &[&str]| list.contains(&value);
    let longest = |most| crate::js::len(value) <= most;
    let trimmed = crate::js::trim(value);
    let (good, text) = match key {
        "asr_transcript_mode" => (
            one_of(&["clean", "verbatim"]),
            r#"Value must be "clean" or "verbatim""#,
        ),
        "cleanup_intensity" => (
            one_of(&["low", "medium", "high", "custom"]),
            "Invalid cleanup intensity",
        ),
        "cleanup_custom_prompt" => (longest(20_000), "Custom prompt is too long"),
        "cleanup_personal_tone" => (
            one_of(&["polished", "casual", "very_casual", "off"]),
            "Invalid personal tone",
        ),
        "cleanup_work_tone" => (
            one_of(&["direct", "friendly", "formal", "off"]),
            "Invalid work tone",
        ),
        "cleanup_email_tone" => (
            one_of(&["casual", "warm", "formal", "off"]),
            "Invalid email tone",
        ),
        "cleanup_overall_tone" => (
            one_of(&["casual", "neutral", "professional", "off"]),
            "Invalid overall tone",
        ),
        "cleanup_app_assignments" => (
            crate::prompts::rules(value).is_some(),
            "Invalid app assignments setting",
        ),
        "history_retention_days" => (
            trimmed.is_empty()
                || trimmed.bytes().all(|b| b.is_ascii_digit())
                    && trimmed.parse().is_ok_and(|n: u32| (1..=3650).contains(&n)),
            "Retention must be a whole number of days between 1 and 3650 (or empty to disable)",
        ),
        _ => return None,
    };
    (!good).then_some(text)
}

/// The settings of the Electron app hold JSON as text.
pub fn json_map(text: Option<&str>) -> serde_json::Map<String, Value> {
    text.and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default()
}
