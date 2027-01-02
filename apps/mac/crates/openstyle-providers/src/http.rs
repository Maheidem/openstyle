//! The requests to the clouds, to the servers of the person and to the local workers. The bodies are those of the Electron app (tests/wire.rs compares them).

use crate::{data::DATA, js, prompts::Prompt, re, sampling::Sampling};
use openstyle_model::secrets::hide;
use reqwest::{Client, RequestBuilder, StatusCode, header::HeaderMap};
use serde_json::{Map, Value, json};
use std::{future::Future, time::Duration};

#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// A setting is missing. The person can correct it.
    #[error("{0}")]
    Setup(String),
    #[error("{0} does not answer: {1}")]
    Unreachable(String, String),
    #[error("{0} gave no answer after {1:?}")]
    Timeout(String, Duration),
    #[error("{0} refused the request: HTTP {1} {2}")]
    Refused(String, u16, String),
    #[error("{0}")]
    Answer(String),
    #[error("the local model does not run: {0}")]
    Worker(String),
    /// Other models are in use and take the memory.
    #[error("{0}")]
    NoRoom(String),
    /// The model is not on the disk. Nothing downloads it here.
    #[error("The model {0} is not on this Mac.")]
    Missing(String),
}

impl Error {
    /// For the person: what happened and what to do. The text of `Display` is for the log.
    pub fn words(&self) -> String {
        let name = |provider: &str| match provider {
            "openai" => "OpenAI".to_owned(),
            "groq" => "Groq".into(),
            "anthropic" => "Anthropic".into(),
            "google" => "Google".into(),
            "mistral" => "Mistral".into(),
            "server" => "The server".into(),
            other => other.into(),
        };
        match self {
            Self::Setup(text) | Self::NoRoom(text) => text.clone(),
            Self::Missing(_) => self.to_string(),
            Self::Unreachable(who, _) => format!(
                "{} does not answer. Check the connection and try again.",
                name(who)
            ),
            Self::Timeout(who, _) => {
                format!("{} did not answer in time. Try again.", name(who))
            }
            Self::Refused(who, status, _) => {
                let hub = who == "Hugging Face";
                let who = name(who);
                match status {
                    // Each of our models is at one commit, so there is no other one to choose.
                    404 if hub => "This model is not there any more. Update Openstyle.".into(),
                    401 | 403 => format!("{who} did not accept the API key (HTTP {status})."),
                    404 => {
                        format!("{who} does not have this model (HTTP 404). Choose another one.")
                    }
                    413 => format!("The recording is too long for {who} (HTTP 413)."),
                    429 => format!("{who} is busy (HTTP 429). Wait a moment and try again."),
                    _ => format!("{who} could not transcribe it (HTTP {status}). Try again."),
                }
            }
            Self::Answer(_) => {
                "The speech model gave no text. Try again, or choose another model.".into()
            }
            Self::Worker(_) => "The local model did not start or it stopped. Try again.".into(),
        }
    }

    /// Another try can help: the server is busy or was not there.
    pub(crate) fn passes(&self) -> bool {
        match self {
            Self::Unreachable(..) => true,
            Self::Refused(_, status, _) => matches!(status, 408 | 409 | 429 | 500..),
            _ => false,
        }
    }

    /// The model says that the text is too long.
    pub fn overflow(&self) -> bool {
        match self {
            Self::Refused(_, 413, _) => true,
            Self::Refused(_, 400, body) => says_too_long(body),
            _ => false,
        }
    }
}

/// Where a provider answers, up to `/v1`, and its key.
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub base: String,
    pub key: Option<String>,
}

/// The address of a cloud provider.
pub fn cloud(provider: &str) -> Option<&'static str> {
    Some(match provider {
        "openai" => "https://api.openai.com/v1",
        "groq" => "https://api.groq.com/openai/v1",
        "openrouter" => "https://openrouter.ai/api/v1",
        "vercel" => "https://ai-gateway.vercel.sh/v1",
        "anthropic" => "https://api.anthropic.com/v1",
        "google" => "https://generativelanguage.googleapis.com/v1beta",
        "mistral" => "https://api.mistral.ai/v1",
        "deepgram" => "https://api.deepgram.com/v1",
        "elevenlabs" => "https://api.elevenlabs.io/v1",
        "soniox" => "https://stt-rt.soniox.com",
        _ => return None,
    })
}

/// The place where a call waits for the one before, and how many calls it takes at once. Two addresses
/// of one server are one place.
pub(crate) fn lane(provider: &str, id: &str, endpoint: Option<&Endpoint>) -> (String, usize) {
    match (provider, endpoint) {
        ("local-mlx-llm", _) => (
            format!("{provider}/{}", id.rsplit('/').next().unwrap_or(id)),
            1,
        ),
        ("server", Some(e)) => {
            let key = server_key(&e.base).unwrap_or_else(|| e.base.clone());
            let host = key.split('/').take(3).collect::<Vec<_>>().join("/");
            (host, 1)
        }
        _ => (provider.into(), 2),
    }
}

/// What a person types as the address of a server, up to `/v1`.
pub fn server_base(address: &str) -> String {
    let root = re!(r"\/+$", "").remove_first(js::trim(address));
    re!(r"\/v1(?:\/[^?#]*)?$", "").remove_first(&root) + "/v1"
}

/// One form for each address of a server: `localhost` and `127.0.0.1` are one host, and the port is
/// always there. `None`: not an address of a web server.
pub fn server_key(address: &str) -> Option<String> {
    let base = server_base(address);
    let url = reqwest::Url::parse(base.strip_suffix("/v1")?).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = match url.host_str()? {
        "localhost" | "[::1]" => "127.0.0.1",
        host => host,
    };
    let port = url.port_or_known_default()?;
    let path = url.path().trim_end_matches('/').to_lowercase();
    Some(format!("{}://{host}:{port}{path}", url.scheme()))
}

/// `server/<server>/<model>` as the server and the model. The model can hold more `/`.
pub fn server_model(id: &str) -> Option<(&str, &str)> {
    let (server, model) = id.strip_prefix("server/").unwrap_or(id).split_once('/')?;
    (!server.is_empty() && !model.is_empty()).then_some((server, model))
}

/// The model name that goes on the wire. A model that the provider retired gives its replacement.
pub fn wire_model(provider: &str, id: &str) -> String {
    let short = id.strip_prefix(&format!("{provider}/")).unwrap_or(id);
    if provider == "server" {
        return server_model(id).map_or(short, |(_, model)| model).into();
    }
    DATA.retired_models
        .get(&format!("{provider}/{short}"))
        .cloned()
        .unwrap_or_else(|| short.into())
}

/// The text fields of a speech request, after the file and the model.
pub fn speech_fields(
    provider: &str,
    model: &str,
    language: Option<&str>,
    prompt: Option<&str>,
) -> Vec<(&'static str, String)> {
    let mut out = vec![];
    // These find the language themselves.
    let own_language = provider == "openai" && matches!(model, "gpt-transcribe");
    if let Some(language) = language.filter(|_| !own_language) {
        out.push(("language", language.into()));
    }
    if let Some(prompt) = prompt {
        out.push(("prompt", prompt.into()));
    }
    match provider {
        "openai" => {
            let format = if model.starts_with("gpt-4o-") {
                "json"
            } else {
                "verbose_json"
            };
            // Only `whisper-1` gets a format without a language or a hint, as in the AI SDK.
            let options = !out.is_empty();
            if options || model == "whisper-1" {
                out.push(("response_format", format.into()));
            }
            if options {
                out.push(("temperature", "0".into()));
                out.push(("timestamp_granularities[]", "segment".into()));
            }
        }
        "server" => out.push(("response_format", "json".into())),
        _ => {}
    }
    out
}

pub(crate) fn says_too_long(body: &str) -> bool {
    re!(
        r"prefill_memory_exceeded|context_length_exceeded|maximum context length",
        "i"
    )
    .test(body)
}

/// An OpenAI model that thinks. It takes other fields, also behind a server of the person.
pub(crate) struct Gpt {
    /// Without its thoughts it takes the sampling values.
    pub plain: bool,
    /// It knows only some words for its effort.
    few: bool,
}

impl Gpt {
    pub fn takes(&self, effort: &str) -> bool {
        const KNOWN: [&str; 6] = ["none", "low", "medium", "high", "xhigh", "max"];
        !self.few || KNOWN.contains(&effort)
    }
}

/// `None`: an older model, or one that does not think.
pub(crate) fn gpt(model: &str) -> Option<Gpt> {
    if re!(r"^o\d+(?:-|$)", "").test(model) {
        let (plain, few) = (false, false);
        return Some(Gpt { plain, few });
    }
    let m = re!(r"^gpt-(\d+)(?:\.(\d+))?(?:-(.+))?$", "").find(model)?;
    let part = |i| m.group(i).map(|r| &model[r]);
    let number = |i| part(i).and_then(|v| v.parse::<u32>().ok());
    let chat = part(2).is_none() && part(3).is_some_and(|v| v.starts_with("chat"));
    let few = matches!(model, "gpt-6-sol" | "gpt-6-luna");
    let major = number(1).filter(|v| *v >= 5 && !chat)?;
    Some(Gpt {
        plain: few || major == 5 && number(2).unwrap_or(0) >= 1,
        few,
    })
}

/// The family with built-in sampling values, when the name of a model of the person clearly tells it.
pub(crate) fn family(model: &str) -> Option<&'static str> {
    let id = model.to_lowercase();
    let named = |yes: &crate::js::Re, no: &crate::js::Re| yes.test(&id) && !no.test(&id);
    Some(
        if let Some(m) = re!(
            r"(?:^|[^a-z0-9])qwen[-_ ]?(4|3[._][568])[-_ ]?([a-z0-9.]+(?:[-_ ]a\d+(?:\.\d+)?b)?)",
            ""
        )
        .find(&id)
            && !re!(
                r"coder|embed|rerank|(?:^|[-_ .])vl(?:$|[-_ .])|audio|asr|omni|math|base|dflash",
                ""
            )
            .test(&id)
        {
            let part = |i| id[m.group(i).expect("in each match")].to_owned();
            let size = part(2).replace(['_', ' '], "-");
            let is = |z: &str| size == z || size.starts_with(&format!("{z}-"));
            let any = |sizes: &[&str]| sizes.iter().any(|z| is(z));
            match part(1).replace('_', ".").as_str() {
                "4" if is("35b-a3b") => "qwen4",
                "3.8" if any(&["27b", "flash"]) => "qwen3.8",
                "3.6" if is("27b") => "qwen3.6-27b",
                "3.6" if is("35b-a3b") => "qwen3.6-35b-a3b",
                "3.5" if any(&["0.8b", "2b", "4b", "9b", "27b", "35b-a3b", "122b-a10b"]) => {
                    "qwen3.5"
                }
                _ => return None,
            }
        } else if named(
            re!(
                r"(?:^|[^a-z0-9])inkling[-_ ]?2[-_ ]?(mini|small)(?:$|[^a-z0-9])",
                ""
            ),
            re!(r"embed|rerank|base|audio|asr|dflash", ""),
        ) {
            "inkling2"
        } else if named(
            re!(
                r"(?:^|[^a-z0-9])sensenova[-_ ]?loop[-_ ]?9b(?:$|[^a-z0-9])",
                ""
            ),
            re!(r"embed|rerank|base|audio|asr", ""),
        ) {
            "sensenova-loop"
        } else if named(
            re!(r"(?:^|[^a-z0-9])lfm[-_ ]?3[-_ ]?1[._]7b(?:$|[^a-z0-9])", ""),
            re!(
                r"(?:^|[-_ .])(vl|audio|omni|d1)(?:$|[-_ .])|embed|rerank|base|asr",
                ""
            ),
        ) {
            "lfm3"
        } else {
            return None;
        },
    )
}

/// The path after the address of the provider for one cleanup call.
pub fn chat_path(provider: &str, model: &str) -> String {
    match provider {
        "anthropic" => "/messages".into(),
        "google" => format!("/models/{model}:generateContent"),
        _ => "/chat/completions".into(),
    }
}

/// What a model at Anthropic takes.
#[derive(Default)]
pub(crate) struct Claude {
    /// Its largest answer, when it is known.
    pub most: Option<u32>,
    /// It takes a temperature. The newer ones refuse it.
    pub samples: bool,
    /// Nobody can switch its thoughts off.
    pub always_thinks: bool,
    /// It can think only between the calls of tools.
    pub between_tools: bool,
    /// It decides itself how long it thinks, and takes no number.
    pub no_budget: bool,
    /// Nobody can force it to call a tool.
    pub no_forced_tool: bool,
}

pub(crate) fn claude(model: &str) -> Claude {
    let has = |names: &[&str]| names.iter().any(|n| model.contains(n));
    let old = |most| Claude {
        most: Some(most),
        samples: true,
        ..Claude::default()
    };
    let new = [
        "haiku-5-5",
        "opus-5",
        "fable-5",
        "sonnet-5",
        "opus-4-8",
        "opus-4-7",
    ];
    if new.iter().any(|n| model.contains(&format!("claude-{n}"))) {
        let (sonnet, opus) = (has(&["claude-sonnet-5-5"]), has(&["claude-opus-5-5"]));
        let fable = has(&["claude-fable-5"]);
        Claude {
            most: Some(128_000),
            samples: false,
            always_thinks: sonnet || opus || fable,
            between_tools: sonnet,
            no_budget: sonnet || opus || fable || has(&["claude-haiku-5-5"]),
            no_forced_tool: sonnet || opus || has(&["claude-fable-5-1"]),
        }
    } else if has(&["claude-sonnet-4-6", "claude-opus-4-6"]) {
        old(128_000)
    } else if has(&["claude-sonnet-4-5", "claude-opus-4-5", "claude-haiku-4-5"]) {
        old(64_000)
    } else if has(&["claude-opus-4-1"]) || re!(r"claude-opus-4(?:-|@)", "").test(model) {
        old(32_000)
    } else if re!(r"claude-sonnet-4(?:-|@)", "").test(model) {
        old(64_000)
    } else if has(&["claude-3-haiku"]) {
        old(4_096)
    } else {
        let before = re!(r"claude-(?:instant(?:-|$)|v?2(?=$|[-.:])|3(?=$|[-.]))", "");
        Claude {
            samples: before.test(model) || !has(&["claude-"]),
            ..Claude::default()
        }
    }
}

/// The newer ones refuse the sampling values.
pub(crate) fn google_samples(model: &str) -> bool {
    !re!(r"^gemini-(?:3\.(?:[5-9]|\d{2,})\b|[4-9])", "").test(model)
}

/// Gemini from version 3 on: a call of a tool has a signature.
pub(crate) fn gemini_signs(model: &str) -> bool {
    re!(r"^gemini-", "").test(model) && !re!(r"^gemini-(?:[12](?:\.|-|$)|pro)", "").test(model)
}

/// The body of one cleanup call. `model` is the name on the wire, and `id` the name in the app.
pub fn chat_body(
    provider: &str,
    model: &str,
    prompt: &Prompt,
    answer: u32,
    sampling: &Sampling,
) -> Value {
    let (temperature, budget) = (&sampling.temperature, sampling.budget(answer));
    match provider {
        "anthropic" => return anthropic_body(model, prompt, budget, sampling),
        "google" => return google_body(model, prompt, budget, sampling),
        _ => {}
    }
    let mut body = Map::new();
    body.insert("model".into(), json!(model));
    let think = matches!(provider, "openai" | "server") && gpt(model).is_some();
    if think {
        body.insert("max_completion_tokens".into(), budget);
    } else {
        body.insert("max_tokens".into(), budget);
        body.insert("temperature".into(), temperature.clone());
        if let Some(top_p) = &sampling.top_p {
            body.insert("top_p".into(), top_p.clone());
        }
    }
    let role = if think { "developer" } else { "system" };
    let user = match provider {
        "mistral" => json!([{ "type": "text", "text": prompt.user }]),
        _ => json!(prompt.user),
    };
    body.insert(
        "messages".into(),
        json!([
            { "role": role, "content": prompt.system },
            { "role": "user", "content": user },
        ]),
    );
    if provider == "groq" {
        let effort = match model {
            "qwen/qwen3.8-27b" => Some("none"),
            "openai/gpt-oss-20b" | "openai/gpt-oss-120b" => Some("low"),
            _ => None,
        };
        if let Some(effort) = effort {
            body.insert("reasoning_format".into(), json!("hidden"));
            body.insert("reasoning_effort".into(), json!(effort));
        }
    }
    // The values of the person win, but their budget is never below that of the text.
    for (key, value) in &sampling.verbatim {
        if key != "max_tokens" || !value.is_number() || think {
            body.insert(key.clone(), value.clone());
        }
    }
    Value::Object(body)
}

fn anthropic_body(model: &str, prompt: &Prompt, budget: Value, sampling: &Sampling) -> Value {
    let Claude { most, samples, .. } = claude(model);
    let most = most.filter(|m| budget.as_f64() > Some((*m).into()));
    let mut body = json!({
        "model": model,
        "max_tokens": most.map_or(budget, |m| json!(m)),
        "system": [{ "type": "text", "text": prompt.system }],
        "messages": [{ "role": "user", "content": [{ "type": "text", "text": prompt.user }] }],
    });
    if samples {
        let given = &sampling.temperature;
        body["temperature"] = match given.as_f64().unwrap_or_default() {
            n if n > 1.0 => json!(1),
            n if n < 0.0 => json!(0),
            _ => given.clone(),
        };
        // Claude takes only one of the two values.
        if let Some(top_p) = &sampling.top_p
            && !model.contains("claude-")
        {
            body["top_p"] = top_p.clone();
        }
    }
    body
}

fn google_body(model: &str, prompt: &Prompt, budget: Value, sampling: &Sampling) -> Value {
    let mut config = json!({ "maxOutputTokens": budget });
    if google_samples(model) {
        config["temperature"] = sampling.temperature.clone();
        if let Some(top_p) = &sampling.top_p {
            config["topP"] = top_p.clone();
        }
    }
    let part = |text: &str| json!({ "text": text });
    if model.to_lowercase().starts_with("gemma-") {
        // It has no system text of its own.
        let system = format!("{}\n\n", prompt.system);
        let parts = [part(&system), part(&prompt.user)];
        return json!({ "generationConfig": config, "contents": [{ "role": "user", "parts": parts }] });
    }
    json!({
        "generationConfig": config,
        "contents": [{ "role": "user", "parts": [part(&prompt.user)] }],
        "systemInstruction": { "parts": [part(&prompt.system)] },
    })
}

/// What a language model answered.
pub struct Reply {
    pub text: String,
    /// The answer is not complete.
    pub cut: bool,
    pub input_tokens: i64,
    pub output_tokens: i64,
}

/// The thoughts of a model are not part of the text.
pub fn reply(provider: &str, answer: &Value) -> Reply {
    let texts = |list: &Value| -> String {
        let list = list.as_array().into_iter().flatten();
        let text = |part: &Value| {
            let kind = part["type"].as_str();
            let own = kind.is_none_or(|k| k == "text") && part["thought"] != true;
            own.then(|| part["text"].as_str().unwrap_or_default().to_owned())
        };
        list.filter_map(text).collect()
    };
    let count =
        |of: &Value, names: &[&str]| -> i64 { names.iter().filter_map(|n| of[*n].as_i64()).sum() };
    match provider {
        "anthropic" => {
            let usage = &answer["usage"];
            let stop = answer["stop_reason"].as_str();
            Reply {
                text: texts(&answer["content"]),
                cut: matches!(stop, Some("max_tokens" | "model_context_window_exceeded")),
                input_tokens: count(
                    usage,
                    &[
                        "input_tokens",
                        "cache_creation_input_tokens",
                        "cache_read_input_tokens",
                    ],
                ),
                output_tokens: count(usage, &["output_tokens"]),
            }
        }
        "google" => {
            let (first, usage) = (&answer["candidates"][0], &answer["usageMetadata"]);
            let stop = first["finishReason"].as_str();
            Reply {
                text: texts(&first["content"]["parts"]),
                cut: matches!(stop, Some("MAX_TOKENS" | "CONTINUATION")),
                input_tokens: count(usage, &["promptTokenCount"]),
                output_tokens: count(usage, &["candidatesTokenCount", "thoughtsTokenCount"]),
            }
        }
        _ => {
            let (choice, usage) = (&answer["choices"][0], &answer["usage"]);
            let content = &choice["message"]["content"];
            let text = content.as_str().map(Into::into);
            let stop = choice["finish_reason"].as_str();
            Reply {
                text: text.unwrap_or_else(|| texts(content)),
                cut: matches!(stop, Some("length"))
                    || provider == "mistral" && stop == Some("model_length"),
                input_tokens: count(usage, &["prompt_tokens"]),
                output_tokens: count(usage, &["completion_tokens"]),
            }
        }
    }
}

#[derive(Clone)]
pub struct Http {
    client: Client,
    retry_wait: Duration,
}

impl Http {
    /// `retry_wait`: the wait before a second try. The third waits twice as long.
    pub fn new(retry_wait: Duration) -> Self {
        Self {
            // A redirect could take the key to another server.
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("a client without files"),
            retry_wait,
        }
    }

    /// Sends once and gives all that came back, also a refusal. `name` is for the error text and holds no
    /// key.
    pub async fn send(
        &self,
        name: &str,
        limit: Duration,
        request: impl FnOnce(&Client) -> RequestBuilder,
    ) -> Result<(StatusCode, HeaderMap, String), Error> {
        let fault = |e: reqwest::Error| match e.is_timeout() {
            true => Error::Timeout(name.into(), limit),
            false => Error::Unreachable(name.into(), hide(&e.without_url().to_string())),
        };
        let response = request(&self.client).timeout(limit).send().await;
        let mut response = response.map_err(fault)?;
        let (status, headers) = (response.status(), response.headers().clone());
        let good = status == StatusCode::OK;
        let most = if good { ANSWER } else { REFUSAL };
        let mut bytes = vec![];
        while let Some(part) = response.chunk().await.map_err(fault)? {
            bytes.extend_from_slice(&part);
            if bytes.len() > most {
                if good {
                    return Err(Error::Answer(format!("the answer of {name} is too long")));
                }
                break;
            }
        }
        Ok((status, headers, String::from_utf8_lossy(&bytes).into()))
    }

    /// Sends once and gives a good answer as soon as it begins. `quiet`: the longest time without a byte.
    pub async fn open(
        &self,
        name: &str,
        quiet: Duration,
        request: impl FnOnce(&Client) -> RequestBuilder,
    ) -> Result<Open, Error> {
        let mut open = Open {
            name: name.into(),
            quiet,
            response: None,
            bytes: 0,
        };
        let sent = request(&self.client).send();
        let sent = tokio::time::timeout(quiet, sent).await;
        let response = sent.map_err(|_| open.late())?.map_err(|e| open.fault(e))?;
        let status = response.status();
        open.response = Some(response);
        if status == StatusCode::OK {
            return Ok(open);
        }
        let mut bytes = vec![];
        while let Some(part) = open.next().await? {
            bytes.extend_from_slice(&part);
            if bytes.len() > REFUSAL {
                break;
            }
        }
        let text = refusal(&String::from_utf8_lossy(&bytes));
        Err(Error::Refused(name.into(), status.as_u16(), text))
    }

    /// Before try number `n + 1`.
    pub(crate) async fn wait(&self, n: u32) {
        tokio::time::sleep(self.retry_wait * n).await;
    }

    /// Sends once and gives the body of a good answer.
    pub async fn once(
        &self,
        name: &str,
        limit: Duration,
        request: impl FnOnce(&Client) -> RequestBuilder,
    ) -> Result<Value, Error> {
        let (status, _, text) = self.send(name, limit, request).await?;
        if status != StatusCode::OK {
            return Err(Error::Refused(name.into(), status.as_u16(), refusal(&text)));
        }
        serde_json::from_str(&text)
            .map_err(|_| Error::Answer(format!("{name} did not answer with JSON")))
    }

    /// At most three tries, all inside `limit`.
    pub async fn retry<F: Future<Output = Result<Value, Error>>>(
        &self,
        name: &str,
        limit: Duration,
        send: impl Fn() -> F,
    ) -> Result<Value, Error> {
        let tries = async {
            for n in 1..3 {
                match send().await {
                    Err(e) if e.passes() => tokio::time::sleep(self.retry_wait * n).await,
                    result => return result,
                }
            }
            send().await
        };
        tokio::time::timeout(limit, tries)
            .await
            .unwrap_or_else(|_| Err(Error::Timeout(name.into(), limit)))
    }
}

/// An answer that comes piece by piece.
pub struct Open {
    name: String,
    quiet: Duration,
    response: Option<reqwest::Response>,
    bytes: usize,
}

impl Open {
    fn late(&self) -> Error {
        Error::Timeout(self.name.clone(), self.quiet)
    }

    fn fault(&self, e: reqwest::Error) -> Error {
        Error::Unreachable(self.name.clone(), hide(&e.without_url().to_string()))
    }

    /// `None`: that was all.
    pub async fn next(&mut self) -> Result<Option<Vec<u8>>, Error> {
        let Some(response) = &mut self.response else {
            return Ok(None);
        };
        let part = tokio::time::timeout(self.quiet, response.chunk()).await;
        let part = part.map_err(|_| self.late())?.map_err(|e| self.fault(e))?;
        self.bytes += part.as_ref().map_or(0, |p| p.len());
        if self.bytes > ANSWER {
            return Err(Error::Answer(format!(
                "the answer of {} is too long",
                self.name
            )));
        }
        Ok(part.map(|p| p.to_vec()))
    }
}

/// The most bytes of a good answer, and of a refusal.
const ANSWER: usize = 16 << 20;
const REFUSAL: usize = 64 << 10;

/// The start of the reason on one line, without its secrets: some servers write the key that they refuse.
pub(crate) fn refusal(body: &str) -> String {
    let line = re!(r"[\s\u0000-\u001f\u007f]+", "").replace_all(body, |_| " ".into());
    js::first(js::trim(&hide(&line)), 300).into()
}

/// The name of the recording in a request, as the Electron app gives it.
pub fn file_name(provider: &str) -> &'static str {
    match provider {
        "openai" | "groq" => "audio.wav",
        _ => "a.wav",
    }
}

/// Adds the key for a cleanup call, in the header of the provider.
pub fn with_chat_key(provider: &str, request: RequestBuilder, key: Option<&str>) -> RequestBuilder {
    match (provider, key) {
        ("anthropic", Some(key)) => request
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01"),
        ("google", Some(key)) => request.header("x-goog-api-key", key),
        _ => with_key(request, key),
    }
}

/// Adds the key, when there is one.
pub fn with_key(request: RequestBuilder, key: Option<&str>) -> RequestBuilder {
    match key.filter(|k| !k.is_empty()) {
        Some(key) => request.bearer_auth(key),
        None => request,
    }
}

#[cfg(test)]
mod tests {
    use super::refusal;

    #[test]
    fn no_secret_of_an_address_is_in_an_error() {
        for name in
            "token api_key apikey api-key key access_token X-Amz-Signature sig single_use_token"
                .split(' ')
        {
            let text = refusal(&format!(
                "GET wss://a.io/x?model=nova&{name}=secret_123&b=2 failed"
            ));
            assert!(!text.contains("secret_123"), "{text}");
            assert!(
                text.contains("model=nova") && text.contains("&b=2 failed"),
                "{text}"
            );
        }
        assert_eq!(
            refusal("the monkey=ape and key: none"),
            "the monkey=ape and key: none"
        );
    }
}
