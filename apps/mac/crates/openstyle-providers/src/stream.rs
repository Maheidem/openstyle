//! Speech to text over a WebSocket while the person speaks. Each provider is a small machine
//! without a network, for one recording: what comes in gives what goes out. The rules are those of
//! the Electron app (`streaming/providers/*.ts`), and a test gives both the same random events.

use crate::{
    bias::Hint,
    js::{self, trim},
    prompts,
};
use serde_json::{Value, json};
use std::time::Duration;

/// What the machine wants after an event.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Text(String),
    Bytes(Vec<u8>),
    /// The provider takes audio from now on.
    Ready,
    /// The text so far.
    Partial(String),
    /// The whole text. Nothing comes after it.
    Final(String),
    Fault(String),
}

pub struct Setup<'a> {
    pub provider: &'a str,
    /// The name of the model on the wire.
    pub model: &'a str,
    pub key: &'a str,
    pub languages: &'a [String],
    /// The text in the one language of the person. Only Soniox can.
    pub translate: bool,
    pub hint: Option<&'a Hint>,
    /// The app in front, as JSON.
    pub context: Option<&'a str>,
}

enum Kind {
    Deepgram,
    ElevenLabs,
    Soniox { config: String, translate: bool },
    OpenAi { config: String, rate: Upsampler },
}

pub struct Protocol {
    kind: Kind,
    /// Finished parts, and the part that can still change.
    done: String,
    open: String,
    /// With a translation: the words that the person said, only for `Partial`.
    said: (String, String),
    committed: bool,
    configured: bool,
    /// Soniox marks the end of a translation.
    end_seen: bool,
}

/// True when this model has a live connection.
pub fn supports(provider: &str, model: &str) -> bool {
    match provider {
        "deepgram" | "soniox" => true,
        "elevenlabs" => model != "scribe_v1" && !model.starts_with("scribe_v1_"),
        "openai" => model.contains("transcribe"),
        _ => false,
    }
}

/// The name of the realtime model of ElevenLabs.
pub fn realtime(model: &str) -> &str {
    match model {
        "scribe_v2" => "scribe_v2_realtime",
        other => other,
    }
}

/// The address with its parameters, up to the key or the token.
pub fn address(base: &str, setup: &Setup) -> reqwest::Url {
    let mut url = reqwest::Url::parse(base).expect("an address of this app");
    let language = setup.languages.first();
    let mut query = url.query_pairs_mut();
    match setup.provider {
        "deepgram" => {
            for (key, value) in [
                ("model", setup.model),
                ("encoding", "linear16"),
                ("sample_rate", "16000"),
                ("channels", "1"),
                ("interim_results", "true"),
                ("punctuate", "true"),
                ("endpointing", "false"),
                ("vad_events", "false"),
                ("language", language.map_or("multi", String::as_str)),
            ] {
                query.append_pair(key, value);
            }
            deepgram_terms(&mut query, setup.hint);
        }
        "elevenlabs" => {
            query.append_pair("model_id", realtime(setup.model));
            query.append_pair("audio_format", "pcm_16000");
            query.append_pair("commit_strategy", "manual");
            if let Some(language) = language {
                query.append_pair("language_code", language);
            }
            if let Some(Hint::Scribe(terms)) = setup.hint {
                for term in terms {
                    query.append_pair("keyterms", term);
                }
            }
        }
        "openai" => {
            query.append_pair("intent", "transcription");
        }
        _ => {}
    }
    drop(query);
    if url.query() == Some("") {
        url.set_query(None);
    }
    url
}

pub(crate) fn deepgram_terms<T: form_urlencoded::Target>(
    query: &mut form_urlencoded::Serializer<'_, T>,
    hint: Option<&Hint>,
) {
    match hint {
        Some(Hint::Keyterms(terms)) => {
            for term in terms {
                query.append_pair("keyterm", term);
            }
        }
        Some(Hint::Keywords(words)) => {
            for word in words {
                query.append_pair("keywords", &format!("{word}:1.5"));
            }
        }
        _ => {}
    }
}

/// The first message to Soniox. It holds the key.
fn soniox(setup: &Setup) -> Value {
    let mut config = json!({
        "api_key": setup.key,
        "model": setup.model,
        "audio_format": "pcm_s16le",
        "sample_rate": 16000,
        "num_channels": 1,
        "enable_endpoint_detection": false,
    });
    if let Some(target) = translation(setup) {
        config["translation"] = json!({ "type": "one_way", "target_language": target });
    } else if !setup.languages.is_empty() {
        config["language_hints"] = json!(setup.languages);
        config["language_hints_strict"] = json!(true);
    }
    let mut context = serde_json::Map::new();
    if let Some(Hint::Soniox { terms, notes }) = setup.hint {
        if !terms.is_empty() {
            context.insert("terms".into(), json!(terms));
        }
        if let Some(notes) = notes.as_deref().map(trim).filter(|n| !n.is_empty()) {
            context.insert("text".into(), json!(notes));
        }
    }
    let app = prompts::app(setup.context);
    let general: Vec<_> = [
        ("application", app.name),
        ("window title", app.title),
        ("url", app.url),
    ]
    .into_iter()
    .filter_map(|(key, value)| {
        let value = value?;
        let value = js::first(trim(&value), 256).to_owned();
        (!value.is_empty()).then(|| json!({ "key": key, "value": value }))
    })
    .collect();
    if !general.is_empty() {
        context.insert("general".into(), general.into());
    }
    if !context.is_empty() {
        config["context"] = context.into();
    }
    config
}

fn translation<'a>(setup: &Setup<'a>) -> Option<&'a String> {
    let one = setup.translate && setup.languages.len() == 1;
    one.then(|| &setup.languages[0])
}

fn openai(setup: &Setup) -> Value {
    let mut transcription = json!({ "model": setup.model });
    if let Some(language) = setup.languages.first() {
        // These two take a list.
        if matches!(setup.model, "gpt-transcribe" | "gpt-live-transcribe") {
            transcription["languages"] = json!([language]);
        } else {
            transcription["language"] = json!(language);
        }
    }
    if let Some(Hint::Prompt(text)) = setup.hint {
        transcription["prompt"] = json!(text);
    }
    json!({
        "type": "session.update",
        "session": {
            "type": "transcription",
            "audio": { "input": {
                "format": { "type": "audio/pcm", "rate": 24000 },
                "transcription": transcription,
                "turn_detection": null,
            } },
        },
    })
}

impl Protocol {
    /// `None`: this provider has no live connection.
    pub fn new(setup: &Setup) -> Option<Self> {
        let kind = match setup.provider {
            _ if !supports(setup.provider, setup.model) => return None,
            "deepgram" => Kind::Deepgram,
            "elevenlabs" => Kind::ElevenLabs,
            "soniox" => Kind::Soniox {
                config: soniox(setup).to_string(),
                translate: translation(setup).is_some(),
            },
            _ => Kind::OpenAi {
                config: openai(setup).to_string(),
                rate: Upsampler::default(),
            },
        };
        Some(Self {
            kind,
            done: String::new(),
            open: String::new(),
            said: Default::default(),
            committed: false,
            configured: false,
            end_seen: false,
        })
    }

    /// How long to wait for the text after the end of the recording.
    pub fn patience(&self) -> Duration {
        Duration::from_secs(match self.kind {
            Kind::Soniox { .. } => 8,
            _ => 12,
        })
    }

    /// Call `tick` this often while the connection is open.
    pub fn period(&self) -> Option<Duration> {
        let seconds = match self.kind {
            Kind::Deepgram | Kind::ElevenLabs => 5,
            Kind::Soniox { .. } => 10,
            Kind::OpenAi { .. } => return None,
        };
        Some(Duration::from_secs(seconds))
    }

    pub fn tick(&self) -> Vec<Step> {
        match self.kind {
            Kind::Deepgram => vec![Step::Text(json!({ "type": "KeepAlive" }).to_string())],
            // Without it, ElevenLabs forgets the older audio.
            Kind::ElevenLabs if !self.committed => vec![chunk(&[], true)],
            Kind::Soniox { .. } => vec![Step::Text(json!({ "type": "keepalive" }).to_string())],
            _ => vec![],
        }
    }

    pub fn opened(&mut self) -> Vec<Step> {
        match &self.kind {
            Kind::Deepgram | Kind::ElevenLabs => vec![Step::Ready],
            Kind::Soniox { config, .. } => vec![Step::Text(config.clone()), Step::Ready],
            Kind::OpenAi { config, .. } => vec![Step::Text(config.clone())],
        }
    }

    /// PCM16, 16 kHz mono.
    pub fn audio(&mut self, pcm: &[u8]) -> Vec<Step> {
        vec![match &mut self.kind {
            Kind::Deepgram | Kind::Soniox { .. } => Step::Bytes(pcm.into()),
            Kind::ElevenLabs => chunk(pcm, false),
            Kind::OpenAi { rate, .. } => {
                let audio = base64(&rate.push(pcm));
                let message = json!({ "type": "input_audio_buffer.append", "audio": audio });
                Step::Text(message.to_string())
            }
        }]
    }

    /// The recording is over.
    pub fn commit(&mut self) -> Vec<Step> {
        self.committed = true;
        let text = |value: Value| Step::Text(value.to_string());
        match self.kind {
            Kind::Deepgram => vec![text(json!({ "type": "Finalize" }))],
            Kind::ElevenLabs => vec![chunk(&[], true)],
            Kind::Soniox { .. } => {
                vec![
                    text(json!({ "type": "finalize" })),
                    Step::Text(String::new()),
                ]
            }
            Kind::OpenAi { .. } => vec![text(json!({ "type": "input_audio_buffer.commit" }))],
        }
    }

    pub fn message(&mut self, text: &str) -> Vec<Step> {
        let Ok(message) = serde_json::from_str::<Value>(text) else {
            return vec![];
        };
        match self.kind {
            Kind::Deepgram => self.deepgram(&message),
            Kind::ElevenLabs => self.elevenlabs(&message),
            Kind::Soniox { translate, .. } => self.soniox(&message, translate),
            Kind::OpenAi { .. } => self.openai(&message),
        }
    }

    /// The best text when the provider says nothing more. `None`: there is none.
    pub fn rest(&self) -> Option<String> {
        let text = match self.kind {
            Kind::Soniox { .. } => format!("{}{}", self.done, self.open),
            _ if self.done.is_empty() => self.open.clone(),
            _ => self.done.clone(),
        };
        let text = trim(&text);
        (!text.is_empty()).then(|| text.to_owned())
    }

    fn end(&self) -> Vec<Step> {
        vec![Step::Final(self.rest().unwrap_or_default())]
    }

    fn deepgram(&mut self, message: &Value) -> Vec<Step> {
        if message["type"] != "Results" {
            return vec![];
        }
        let text = &message["channel"]["alternatives"][0]["transcript"];
        let text = text.as_str().unwrap_or_default();
        if text.is_empty() {
            // Nothing was left to finish. The Electron app waits here until its time is over.
            let last = self.committed && message["from_finalize"] == true;
            return if last { self.end() } else { vec![] };
        }
        if message["is_final"] == true {
            self.done = merge(&self.done, text, 0);
            self.open.clear();
            return match self.committed {
                true => self.end(),
                false => vec![Step::Partial(self.done.clone())],
            };
        }
        self.open = text.into();
        vec![Step::Partial(preview(&self.done, &self.open))]
    }

    fn elevenlabs(&mut self, message: &Value) -> Vec<Step> {
        let text = message["text"].as_str();
        let kind = message["message_type"].as_str().unwrap_or_default();
        match kind {
            "partial_transcript" => {
                self.open = text.unwrap_or_default().into();
                let text = match self.done.is_empty() {
                    true => self.open.clone(),
                    false => trim(&format!("{} {}", self.done, self.open)).into(),
                };
                let some = !text.is_empty();
                some.then_some(Step::Partial(text)).into_iter().collect()
            }
            "committed_transcript" | "committed_transcript_with_timestamps" => {
                // It can say the end of the last part again.
                self.done = merge(&self.done, text.unwrap_or(&self.open), 5);
                self.open.clear();
                if self.committed { self.end() } else { vec![] }
            }
            "auth_error" | "quota_exceeded" => {
                vec![Step::Fault(
                    message["error"].as_str().unwrap_or(kind).into(),
                )]
            }
            "error"
            | "rate_limited"
            | "commit_throttled"
            | "transcriber_error"
            | "input_error"
            | "chunk_size_exceeded"
            | "insufficient_audio_activity" => match self.committed {
                true => self.end(),
                false => {
                    let text = message["error"].as_str().unwrap_or("ElevenLabs error");
                    vec![Step::Fault(text.into())]
                }
            },
            _ => vec![],
        }
    }

    fn soniox(&mut self, message: &Value, translate: bool) -> Vec<Step> {
        let code = &message["error_code"];
        if code.as_f64().is_some_and(|c| c != 0.0) {
            let text = message["error_message"].as_str().map(Into::into);
            return vec![Step::Fault(text.unwrap_or(format!("Soniox error {code}")))];
        }
        let mut out = vec![];
        if let Some(tokens) = message["tokens"].as_array() {
            self.open.clear();
            self.said.1.clear();
            for token in tokens {
                let text = token["text"].as_str().unwrap_or_default();
                self.end_seen |= text.contains("<fin>");
                let last = token["is_final"] == true;
                let original = translate && token["translation_status"] == "original";
                let place = match (original, last) {
                    (true, true) => &mut self.said.0,
                    (true, false) => &mut self.said.1,
                    (false, true) => &mut self.done,
                    (false, false) => &mut self.open,
                };
                place.push_str(text);
            }
            if !self.committed {
                let said = format!("{}{}", self.said.0, self.said.1);
                let text = match said.is_empty() {
                    true => format!("{}{}", self.done, self.open),
                    false => said,
                };
                let text = trim(&text);
                if !text.is_empty() {
                    out.push(Step::Partial(text.into()));
                }
            } else if (!translate || self.end_seen) && self.open.is_empty() && !self.done.is_empty()
            {
                return self.end();
            }
        }
        if message["finished"] == true && self.committed {
            return self.end();
        }
        out
    }

    fn openai(&mut self, message: &Value) -> Vec<Step> {
        match message["type"].as_str().unwrap_or_default() {
            "transcription_session.created"
            | "transcription_session.updated"
            | "session.created"
            | "session.updated" => {
                let first = !std::mem::replace(&mut self.configured, true);
                first.then_some(Step::Ready).into_iter().collect()
            }
            "conversation.item.input_audio_transcription.delta" => {
                self.open += message["delta"].as_str().unwrap_or_default();
                vec![Step::Partial(self.open.clone())]
            }
            "conversation.item.input_audio_transcription.completed" => {
                let text = message["transcript"].as_str().unwrap_or(&self.open);
                vec![Step::Final(trim(text).into())]
            }
            "error" => {
                let text = message["error"]["message"].as_str();
                let text = text.or(message["message"].as_str());
                vec![Step::Fault(text.unwrap_or("OpenAI error").into())]
            }
            _ => vec![],
        }
    }
}

fn chunk(pcm: &[u8], commit: bool) -> Step {
    let message = json!({
        "message_type": "input_audio_chunk",
        "audio_base_64": base64(pcm),
        "commit": commit,
        "sample_rate": 16000,
    });
    Step::Text(message.to_string())
}

fn base64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Adds a finished part. Some providers send the whole text again. `overlap`: so many words at the
/// joint can be there two times.
fn merge(before: &str, next: &str, overlap: usize) -> String {
    let (before, next) = (trim(before), trim(next));
    if next.is_empty() || before.starts_with(next) {
        return before.into();
    }
    if next.starts_with(before) {
        return next.into();
    }
    let split = |text| js::words(text);
    let (old, new) = (split(before), split(next));
    let most = overlap.min(old.len()).min(new.len());
    let same = (1..=most).rev().find(|n| {
        let (tail, head) = (&old[old.len() - n..], &new[..*n]);
        tail.join(" ").to_lowercase() == head.join(" ").to_lowercase()
    });
    match same {
        Some(n) => trim(&format!("{before} {}", new[n..].join(" "))).into(),
        None => format!("{before} {next}"),
    }
}

fn preview(done: &str, open: &str) -> String {
    let (done, open) = (trim(done), trim(open));
    if open.is_empty() || done.starts_with(open) {
        done.into()
    } else if open.starts_with(done) {
        open.into()
    } else {
        trim(&format!("{done} {open}")).into()
    }
}

/// 16 to 24 kHz, as OpenAI wants it. The last sample of a chunk stays for the next one, so there is
/// no click between them.
#[derive(Default)]
struct Upsampler {
    last: Option<i16>,
    at: f64,
}

impl Upsampler {
    fn push(&mut self, pcm: &[u8]) -> Vec<u8> {
        let input = pcm.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b));
        let samples: Vec<f64> = self.last.into_iter().chain(input).map(f64::from).collect();
        if pcm.len() < 2 {
            return vec![];
        }
        let step = 16_000.0 / 24_000.0;
        let last = samples.len() - 1;
        let count = (((last as f64 - self.at) / step).floor() + 1.0).max(0.0) as usize;
        let mut out = Vec::with_capacity(count * 2);
        for _ in 0..count {
            let i = self.at.floor() as usize;
            let (a, b) = (samples[i], samples[(i + 1).min(last)]);
            // As Math.round: a half goes up.
            let value = (a + (b - a) * (self.at - i as f64) + 0.5).floor();
            out.extend((value as i16).to_le_bytes());
            self.at += step;
        }
        self.at -= last as f64;
        self.last = Some(samples[last] as i16);
        out
    }
}
