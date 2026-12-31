//! The requests to OpenAI-style servers: the clouds, the servers of the person and the local
//! workers. The bodies are those of the Electron app (tests/wire.rs compares them).

use crate::{data::DATA, js, prompts::Prompt, re};
use reqwest::{Client, RequestBuilder, StatusCode};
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
            "server" => "The server".into(),
            other => other.into(),
        };
        match self {
            Self::Setup(text) => text.clone(),
            Self::Missing(_) => self.to_string(),
            Self::Unreachable(who, _) => format!(
                "{} does not answer. Check the connection and try again.",
                name(who)
            ),
            Self::Timeout(who, _) => {
                format!("{} did not answer in time. Try again.", name(who))
            }
            Self::Refused(who, status, _) => {
                let who = name(who);
                match status {
                    401 | 403 => format!("{who} did not accept the API key (HTTP {status})."),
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
    fn passes(&self) -> bool {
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
            Self::Refused(_, 400, body) => re!(
                r"prefill_memory_exceeded|context_length_exceeded|maximum context length",
                "i"
            )
            .test(body),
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

/// The address of a cloud provider with an OpenAI-style API.
pub fn cloud(provider: &str) -> Option<&'static str> {
    Some(match provider {
        "openai" => "https://api.openai.com/v1",
        "groq" => "https://api.groq.com/openai/v1",
        "openrouter" => "https://openrouter.ai/api/v1",
        "vercel" => "https://ai-gateway.vercel.sh/v1",
        _ => return None,
    })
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

/// OpenAI models that think take other fields, also behind a server of the person.
fn thinks(model: &str) -> bool {
    if re!(r"^o\d+(?:-|$)", "").test(model) {
        return true;
    }
    let Some(m) = re!(r"^gpt-(\d+)(\.\d+)?(?:-(.+))?$", "").find(model) else {
        return false;
    };
    let part = |i| m.group(i).map(|r| &model[r]);
    let chat = part(2).is_none() && part(3).is_some_and(|v| v.starts_with("chat"));
    part(1)
        .and_then(|v| v.parse().ok())
        .is_some_and(|v: u32| v >= 5)
        && !chat
}

/// The built-in sampling values for a model of the person, when its name clearly tells the family.
fn family(model: &str) -> Option<&'static Map<String, Value>> {
    let id = model.to_lowercase();
    let named = |yes: &crate::js::Re, no: &crate::js::Re| yes.test(&id) && !no.test(&id);
    let key = if let Some(m) = re!(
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
            "3.5" if any(&["0.8b", "2b", "4b", "9b", "27b", "35b-a3b", "122b-a10b"]) => "qwen3.5",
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
    };
    DATA.instruct_profiles.get(key)
}

/// The body of one cleanup call. `model` is the name on the wire, and `id` the name in the app.
pub fn chat_body(provider: &str, id: &str, model: &str, prompt: &Prompt, answer: u32) -> Value {
    let mut body = Map::new();
    body.insert("model".into(), json!(model));
    let think = matches!(provider, "openai" | "server") && thinks(model);
    if think {
        body.insert("max_completion_tokens".into(), json!(answer));
    } else {
        body.insert("max_tokens".into(), json!(answer));
        body.insert("temperature".into(), json!(0));
    }
    let role = if think { "developer" } else { "system" };
    body.insert(
        "messages".into(),
        json!([
            { "role": role, "content": prompt.system },
            { "role": "user", "content": prompt.user },
        ]),
    );
    match provider {
        "groq" => {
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
        "server" | "local-mlx-llm" => {
            let profile = match provider {
                "server" => family(id),
                _ => DATA.instruct_profiles.get(id).or_else(|| family(id)),
            };
            body.insert(
                "chat_template_kwargs".into(),
                json!({ "enable_thinking": false }),
            );
            for (key, value) in profile.into_iter().flatten() {
                body.insert(key.clone(), value.clone());
            }
        }
        _ => {}
    }
    Value::Object(body)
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

    /// Sends once and gives the body. `name` is for the error text and holds no key.
    pub async fn once(
        &self,
        name: &str,
        limit: Duration,
        request: impl FnOnce(&Client) -> RequestBuilder,
    ) -> Result<Value, Error> {
        let fault = |e: reqwest::Error| match e.is_timeout() {
            true => Error::Timeout(name.into(), limit),
            false => Error::Unreachable(name.into(), e.without_url().to_string()),
        };
        let response = request(&self.client).timeout(limit).send().await;
        let mut response = response.map_err(fault)?;
        let status = response.status();
        let most = if status == StatusCode::OK {
            ANSWER
        } else {
            REFUSAL
        };
        let mut bytes = vec![];
        while let Some(part) = response.chunk().await.map_err(fault)? {
            bytes.extend_from_slice(&part);
            if bytes.len() > most {
                if status == StatusCode::OK {
                    return Err(Error::Answer(format!("the answer of {name} is too long")));
                }
                break;
            }
        }
        let text = String::from_utf8_lossy(&bytes);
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

/// The most bytes of a good answer, and of a refusal.
const ANSWER: usize = 16 << 20;
const REFUSAL: usize = 64 << 10;

/// The start of the reason on one line, without the words that look like a key: some servers write
/// the key that they refuse.
fn refusal(body: &str) -> String {
    let line = re!(r"[\s\u0000-\u001f\u007f]+", "").replace_all(body, |_| " ".into());
    let line = re!(r"\b(?:sk|gsk|key|xai|pk)[-_][\w*.-]{6,}|Bearer\s+\S+", "i")
        .replace_all(&line, |_| "[key]".into());
    js::first(js::trim(&line), 300).into()
}

/// The name of the recording in a request, as the Electron app gives it.
pub fn file_name(provider: &str) -> &'static str {
    match provider {
        "openai" | "groq" => "audio.wav",
        _ => "a.wav",
    }
}

/// Adds the key, when there is one.
pub fn with_key(request: RequestBuilder, key: Option<&str>) -> RequestBuilder {
    match key.filter(|k| !k.is_empty()) {
        Some(key) => request.bearer_auth(key),
        None => request,
    }
}
