//! Speech to text for one finished recording.

use crate::{
    bias::Hint,
    data::{CoreMlModel, DATA},
    http::{self, Endpoint, Error, Http},
    js, language, live,
    local::{Keep, Local, Programs},
    stream, text,
};
use openstyle_workers::{Ready, Spec};
use reqwest::multipart::{Form, Part};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

const CLOUD: Duration = Duration::from_secs(120);
/// Of one piece, without the start of the model.
const ALIGN: Duration = Duration::from_secs(10);
const WORKER: Duration = Duration::from_secs(300);

pub struct Request<'a> {
    pub provider: &'a str,
    /// As in the settings, for example `groq/whisper-large-v3-turbo`.
    pub model: &'a str,
    /// For a cloud and a server of the person.
    pub endpoint: Option<Endpoint>,
    /// A 16 kHz mono PCM16 WAV file.
    pub audio: &'a [u8],
    /// `None`: the model finds the language.
    pub language: Option<&'a str>,
    /// The first language of the person, for a model that must know one.
    pub primary: Option<&'a str>,
    pub hint: Option<&'a Hint>,
    /// The app in front, as JSON.
    pub context: Option<&'a str>,
    /// `clean` or `verbatim`, for a model that has both.
    pub mode: &'a str,
    pub keep: Keep,
    /// Also the time of each word. Only for a model with `has_word_times`.
    pub words: bool,
}

/// A word, and its time in the sound in seconds.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

/// The model itself tells the time of each word.
pub fn has_word_times(provider: &str, model: &str) -> bool {
    let id = model.split_once('/').map_or(model, |(_, id)| id);
    match provider {
        "local-mlx" => DATA
            .asr_models
            .iter()
            .any(|m| m.id == id && m.family == "cohere-asr-v2"),
        "local-coreml" => DATA
            .coreml_models
            .iter()
            .any(|m| m.id == id && m.word_times),
        _ => false,
    }
}

/// The name of a language for the aligner. It knows only these.
pub fn aligner_language(code: &str) -> Option<&'static str> {
    let code = code.trim().to_lowercase();
    Some(match code.split('-').next()? {
        "zh" => "Chinese",
        "yue" => "Cantonese",
        "en" => "English",
        "de" => "German",
        "es" => "Spanish",
        "fr" => "French",
        "it" => "Italian",
        "pt" => "Portuguese",
        "ru" => "Russian",
        "ko" => "Korean",
        "ja" => "Japanese",
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Transcript {
    pub text: String,
    /// Empty when nobody asked for them, or when the model gives none.
    pub words: Vec<Word>,
    /// The ISO code that the model found.
    pub language: Option<String>,
}

pub struct Speech {
    http: Http,
    programs: Programs,
    mlx: Local,
    whisper: Local,
    coreml: Local,
}

impl Speech {
    pub fn new(http: Http, programs: Programs) -> Self {
        Self {
            http,
            programs,
            mlx: Local::default(),
            whisper: Local::default(),
            coreml: Local::default(),
        }
    }

    pub async fn transcribe(&self, r: &Request<'_>) -> Result<Transcript, Error> {
        match r.provider {
            "local-mlx" => self.mlx(r).await,
            "local-whisper" => self.whisper(r).await,
            "local-coreml" => self.coreml(r).await,
            "openai" | "groq" | "server" => self.server(r).await,
            "deepgram" => self.deepgram(r).await,
            "elevenlabs" => self.elevenlabs(r).await,
            "soniox" => self.soniox(r).await,
            other => Err(Error::Setup(format!(
                "The native app has no speech provider \"{other}\" yet."
            ))),
        }
    }

    /// The speech model that shares the memory with the language models.
    pub fn mlx_model(&self) -> Local {
        self.mlx.clone()
    }

    /// A local model starts now.
    pub fn loading(&self) -> bool {
        self.mlx.loading() || self.whisper.loading() || self.coreml.loading()
    }

    /// The app ends: none of them starts again.
    pub async fn stop(&self) {
        self.mlx.end().await;
        self.whisper.end().await;
        self.coreml.end().await;
    }

    /// The aligner is on the disk, and this build can run it.
    pub fn can_align(&self) -> bool {
        self.programs.mlx.is_some() && self.programs.has_model(&DATA.aligner.hf_id)
    }

    /// After a cancelled `align`: the aligner does not work on for nobody.
    pub async fn stop_align(&self) {
        self.mlx.stop_abandoned(&DATA.aligner.id).await;
    }

    /// The time of each word of a text in its sound. `language`: from `aligner_language`. It takes the
    /// place of the MLX speech model.
    pub async fn align(
        &self,
        audio: &[u8],
        text: &str,
        language: &str,
        keep: Keep,
    ) -> Result<Vec<Word>, Error> {
        let model = &DATA.aligner;
        let mut spec = self.programs.mlx_spec(&["--model", &model.hf_id])?;
        spec.start_timeout = Duration::from_secs(120);
        let file = recording(audio)?;
        let body = json!({
            "type": "align", "audio_path": file.path(), "audio_format": "wav", "text": text,
            "language": language,
        });
        let work = async |w: &mut crate::local::Running| w.request(body, ALIGN).await;
        let answer = self.mlx.with(&model.id, keep, |_| Ok(spec), work).await?;
        Ok(words(&answer))
    }

    async fn deepgram(&self, r: &Request<'_>) -> Result<Transcript, Error> {
        let endpoint = endpoint(r)?;
        let mut url = reqwest::Url::parse(&format!("{}/listen", endpoint.base))
            .map_err(|e| Error::Setup(e.to_string()))?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("model", short(r));
            query.append_pair("punctuate", "true");
            query.append_pair("smart_format", "true");
            query.append_pair("language", r.language.unwrap_or("multi"));
            stream::deepgram_terms(&mut query, r.hint);
        }
        let send = |client: &reqwest::Client| {
            let key = endpoint.key.as_deref().unwrap_or_default();
            let request = client
                .post(url)
                .header("authorization", format!("Token {key}"));
            request
                .header("content-type", "audio/wav")
                .body(r.audio.to_vec())
        };
        let answer = self.http.once(r.provider, CLOUD, send).await?;
        let text = &answer["results"]["channels"][0]["alternatives"][0]["transcript"];
        Ok(plain(text.as_str().unwrap_or_default()))
    }

    async fn elevenlabs(&self, r: &Request<'_>) -> Result<Transcript, Error> {
        let endpoint = endpoint(r)?;
        // The realtime model has no files. Its sister has.
        let model = short(r)
            .strip_suffix("_realtime")
            .unwrap_or(short(r))
            .to_owned();
        let url = format!("{}/speech-to-text", endpoint.base);
        let send = || {
            self.http.once(r.provider, CLOUD, |client| {
                let kind = if r.hint.is_some() {
                    "application/octet-stream"
                } else {
                    "audio/wav"
                };
                let file = Part::bytes(r.audio.to_vec()).file_name("audio.wav");
                let file = file.mime_str(kind).expect("a valid type");
                let mut form = Form::new()
                    .part("file", file)
                    .text("model_id", model.clone());
                match r.hint {
                    Some(Hint::Scribe(terms)) => {
                        for term in terms {
                            form = form.text("keyterms", term.clone());
                        }
                    }
                    _ => {
                        form = form.text("diarize", "true");
                        // The defaults of the AI SDK. It sends them only next to a language.
                        if r.language.is_some() {
                            form = form
                                .text("tag_audio_events", "true")
                                .text("timestamps_granularity", "word")
                                .text("file_format", "other");
                        }
                    }
                }
                if let Some(language) = r.language {
                    form = form.text("language_code", language.to_owned());
                }
                let key = endpoint.key.as_deref().unwrap_or_default();
                client.post(&url).header("xi-api-key", key).multipart(form)
            })
        };
        // The Electron app tries again only without terms, because the AI SDK does it there.
        let answer = match r.hint {
            Some(_) => send().await?,
            None => self.http.retry(r.provider, CLOUD, send).await?,
        };
        let language = answer["language_code"]
            .as_str()
            .filter(|_| r.hint.is_none());
        Ok(Transcript {
            language: language.and_then(language::iso),
            ..plain(answer["text"].as_str().unwrap_or_default())
        })
    }

    /// Soniox has only a connection. It gets the whole recording at once.
    async fn soniox(&self, r: &Request<'_>) -> Result<Transcript, Error> {
        let languages: Vec<String> = r.language.into_iter().map(Into::into).collect();
        let live = live::Live {
            languages: &languages,
            translate: false,
            ..live::Live::of(r)
        };
        let (sound, wait) = tokio::sync::mpsc::channel(2);
        // Without the 44 bytes of the header, which are no sound.
        let _ = sound.try_send(live::Sound::Chunk(
            r.audio.get(44..).unwrap_or_default().into(),
        ));
        let _ = sound.try_send(live::Sound::End);
        Ok(plain(&live.run(&self.http, wait).await?))
    }

    async fn coreml(&self, r: &Request<'_>) -> Result<Transcript, Error> {
        let id = short(r);
        let known = DATA.coreml_models.iter().find(|m| m.id == id);
        let model = known.ok_or_else(|| Error::Setup(format!("Unknown speech model {id}.")))?;
        let program = self.programs.coreml.as_ref();
        let program =
            program.ok_or_else(|| Error::Setup("This build has no Core ML worker.".into()))?;
        let folder = self.programs.coreml_models.as_ref().map(|f| f.join(id));
        let folder = folder.filter(|f| coreml_there(model, f));
        let folder = folder.ok_or_else(|| Error::Missing(id.into()))?;
        let language = coreml_language(model, r.language, r.primary);
        let file = recording(r.audio)?;
        let mut body = json!({
            "type": "transcribe", "audioPath": file.path(), "transcriptMode": r.mode,
        });
        let mut load = json!({
            "type": "load", "backend": model.backend, "modelId": id, "modelDir": folder,
        });
        if model.backend == "whispernotes" {
            load["mode"] = "single".into();
        }
        if let Some(language) = &language {
            (body["language"], load["language"]) = (json!(language), json!(language));
        }
        if let Some(Hint::CoreMl(terms)) = r.hint {
            body["vocab"] = json!(terms);
        }
        if r.words {
            body["wordTimestamps"] = true.into();
        }
        let mut spec = Spec::new(program, Ready::Started);
        spec.start_timeout = Duration::from_secs(60);
        let work = async |w: &mut crate::local::Running| {
            if !w.loaded {
                let _starts = self.coreml.starting();
                w.request(load, WORKER).await?;
                w.loaded = true;
            }
            w.request(body, WORKER).await
        };
        let answer = self.coreml.with(id, r.keep, |_| Ok(spec), work).await?;
        Ok(Transcript {
            text: lines(&answer),
            words: words(&answer),
            language: None,
        })
    }

    async fn server(&self, r: &Request<'_>) -> Result<Transcript, Error> {
        let endpoint = endpoint(r)?;
        // `gpt-live-transcribe` has no file API. A dictation without streaming uses its sister, as in
        // the Electron app (`streaming/providers/openai.ts`). Streaming comes in Phase 1C.
        let model = match http::wire_model(r.provider, r.model) {
            m if r.provider == "openai" && m == "gpt-live-transcribe" => "gpt-transcribe".into(),
            m => m,
        };
        let url = format!("{}/audio/transcriptions", endpoint.base);
        let send = || {
            self.http.once(r.provider, CLOUD, |client| {
                let file = Part::bytes(r.audio.to_vec()).file_name(http::file_name(r.provider));
                let file = file.mime_str("audio/wav").expect("a valid type");
                let mut form = Form::new().part("file", file).text("model", model.clone());
                for (name, value) in http::speech_fields(r.provider, &model, r.language, prompt(r))
                {
                    form = form.text(name, value);
                }
                http::with_key(client.post(&url), endpoint.key.as_deref()).multipart(form)
            })
        };
        let answer = match r.provider {
            "server" => send().await?,
            _ => self.http.retry(r.provider, CLOUD, send).await?,
        };
        let Some(words) = answer["text"].as_str() else {
            let text = "The server gave no text. This model may not be a speech model.";
            return Err(Error::Answer(text.into()));
        };
        // A server of the person: one line for each segment, and no language that we trust.
        Ok(match r.provider {
            "server" => Transcript {
                text: js::trim(&text::collapse_asr_line_breaks(words)).into(),
                words: vec![],
                language: None,
            },
            _ => Transcript {
                text: js::trim(words).into(),
                words: vec![],
                language: answer["language"].as_str().and_then(language::iso),
            },
        })
    }

    async fn mlx(&self, r: &Request<'_>) -> Result<Transcript, Error> {
        let id = r.model.strip_prefix("local-mlx/").unwrap_or(r.model);
        let known = DATA.asr_models.iter().find(|m| m.id == id);
        let model = known.ok_or_else(|| Error::Setup(format!("Unknown speech model {id}.")))?;
        let mut spec = self.programs.mlx_spec(&["--model", &model.hf_id])?;
        spec.start_timeout = Duration::from_secs(120);
        if !self.programs.has_model(&model.hf_id) {
            return Err(Error::Missing(id.into()));
        }
        // The worker reads a file. It is gone when `file` goes.
        let file = recording(r.audio)?;
        let mut body = json!({
            "type": "transcribe", "audio_path": file.path(), "audio_format": "wav",
            "transcript_mode": r.mode,
        });
        if let Some(language) = language::for_mlx(Some(&model.family), r.language) {
            body["language"] = language.into();
        }
        if let Some(prompt) = prompt(r) {
            body["context"] = prompt.into();
        }
        if r.words {
            body["word_timestamps"] = true.into();
        }
        let answer = self
            .mlx
            .with(
                id,
                r.keep,
                |_| Ok(spec),
                async |w| w.request(body, WORKER).await,
            )
            .await?;
        // These two always say the same language, so it is no finding.
        let fixed = ["parakeet", "cohere-asr-v2"].contains(&model.family.as_str());
        let found = answer["language"].as_str().filter(|_| !fixed);
        Ok(Transcript {
            text: lines(&answer),
            words: words(&answer),
            language: found.and_then(language::iso),
        })
    }

    async fn whisper(&self, r: &Request<'_>) -> Result<Transcript, Error> {
        let id = r.model.strip_prefix("local-whisper/").unwrap_or(r.model);
        let known = DATA.whisper_models.iter().find(|m| m.id == id);
        let model = known.ok_or_else(|| Error::Setup(format!("Unknown speech model {id}.")))?;
        let (Some(program), Some(folder)) = (&self.programs.whisper, &self.programs.whisper_models)
        else {
            return Err(Error::Setup("This build has no Whisper server.".into()));
        };
        let path = folder.join(&model.file);
        if !path.exists() {
            return Err(Error::Missing(id.into()));
        }
        let ask = async || {
            let spec = |port: u16| {
                let mut spec = Spec::new(program, Ready::Port(port));
                spec.args = vec!["--model".into(), path.clone().into(), "--port".into()];
                spec.args.push(port.to_string().into());
                spec.args.extend(["--host".into(), "127.0.0.1".into()]);
                spec.start_timeout = Duration::from_secs(90);
                Ok(spec)
            };
            let work = async |w: &mut crate::local::Running| {
                let url = format!("http://127.0.0.1:{}/inference", w.port);
                let file = Part::bytes(r.audio.to_vec()).file_name("a.wav");
                let mut form = Form::new()
                    .part("file", file.mime_str("audio/wav").expect("a valid type"))
                    .text("response_format", "json")
                    .text("no_timestamps", "true")
                    .text("temperature_inc", "0.0") // one pass, no second one with more chance
                    .text("language", r.language.unwrap_or("auto").to_owned());
                if let Some(prompt) = prompt(r) {
                    form = form.text("prompt", prompt.to_owned());
                }
                let send = |c: &reqwest::Client| c.post(url).multipart(form);
                self.http.once("The Whisper server", CLOUD, send).await
            };
            self.whisper.with(id, r.keep, spec, work).await
        };
        // It can crash during the work: one more try with a new process.
        let answer = match ask().await {
            Err(e @ (Error::Setup(_) | Error::Missing(_))) => return Err(e),
            Err(_) => ask().await?,
            Ok(answer) => answer,
        };
        Ok(Transcript {
            text: lines(&answer),
            words: vec![],
            language: None,
        })
    }
}

fn endpoint<'a>(r: &'a Request) -> Result<&'a Endpoint, Error> {
    let endpoint = r.endpoint.as_ref();
    endpoint.ok_or_else(|| Error::Setup("The provider has no address.".into()))
}

fn short<'a>(r: &Request<'a>) -> &'a str {
    r.model.split_once('/').map_or(r.model, |(_, model)| model)
}

fn prompt<'a>(r: &Request<'a>) -> Option<&'a str> {
    r.hint.and_then(Hint::prompt)
}

fn plain(text: &str) -> Transcript {
    Transcript {
        text: js::trim(text).into(),
        words: vec![],
        language: None,
    }
}

/// A worker reads a file. It is gone when the value goes.
fn recording(audio: &[u8]) -> Result<tempfile::NamedTempFile, Error> {
    let file = tempfile::Builder::new()
        .prefix("openstyle-")
        .suffix(".wav")
        .tempfile();
    file.and_then(|f| std::fs::write(f.path(), audio).map(|()| f))
        .map_err(|e| Error::Worker(e.to_string()))
}

/// The download is complete. The files are those that the Electron app looks for.
pub fn coreml_there(model: &CoreMlModel, folder: &std::path::Path) -> bool {
    let all = |files: &[&str]| files.iter().all(|f| folder.join(f).exists());
    all(&[".ready.json"])
        && match (model.backend.as_str(), model.family.as_str()) {
            ("whispernotes", _) => all(&[
                "profile.txt",
                "data/model/CohereEncoder.mlmodelc",
                "compare/twin/search/inputs/Frontier.mlmodelc",
            ]),
            (_, "cohere-asr-v2") => all(&[
                "cohere_encoder_v3.mlmodelc",
                "cohere_decoder_cache_external_v4.mlmodelc",
                "vocab.json",
            ]),
            _ => all(&["Encoder.mlmodelc"]) || all(&["Preprocessor.mlmodelc"]),
        }
}

/// The model can tell the language of a sound. Else each request must name one, and the answer proves
/// nothing.
pub fn finds_language(provider: &str, model: &str) -> bool {
    let id = model.split_once('/').map_or(model, |(_, id)| id);
    let known = DATA.coreml_models.iter().find(|m| m.id == id);
    provider != "local-coreml" || known.is_none_or(|m| m.auto_language)
}

/// A model that cannot find the language gets the first one of the person, or English.
pub fn coreml_language(
    model: &CoreMlModel,
    asked: Option<&str>,
    primary: Option<&str>,
) -> Option<String> {
    let knows = |l: &String| model.languages.contains(l);
    let asked = asked.filter(|l| *l != "auto").and_then(language::iso);
    asked.filter(knows).or_else(|| {
        let primary = || primary.and_then(language::iso).filter(knows);
        (!model.auto_language).then(|| primary().unwrap_or("en".into()))
    })
}

fn lines(answer: &Value) -> String {
    let words = answer["text"].as_str().unwrap_or_default();
    js::trim(&text::collapse_asr_line_breaks(words)).into()
}

fn words(answer: &Value) -> Vec<Word> {
    let all = answer["words"].as_array().into_iter().flatten();
    all.filter_map(|w| Word::deserialize(w).ok()).collect()
}
