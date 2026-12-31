//! Speech to text for one finished recording.

use crate::{
    data::DATA,
    http::{self, Endpoint, Error, Http},
    js, language,
    local::{Keep, Local, Programs},
    text,
};
use openstyle_workers::{Ready, Spec};
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};
use std::time::Duration;

const CLOUD: Duration = Duration::from_secs(120);
const WORKER: Duration = Duration::from_secs(300);

pub struct Request<'a> {
    pub provider: &'a str,
    /// As in the settings, for example `groq/whisper-large-v3-turbo`.
    pub model: &'a str,
    /// Only for `openai`, `groq` and `server`.
    pub endpoint: Option<Endpoint>,
    /// A 16 kHz mono PCM16 WAV file.
    pub audio: &'a [u8],
    /// `None`: the model finds the language.
    pub language: Option<&'a str>,
    pub prompt: Option<&'a str>,
    /// `clean` or `verbatim`, for a model that has both.
    pub mode: &'a str,
    pub keep: Keep,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transcript {
    pub text: String,
    /// The ISO code that the model found.
    pub language: Option<String>,
}

pub struct Speech {
    http: Http,
    programs: Programs,
    mlx: Local,
    whisper: Local,
}

impl Speech {
    pub fn new(http: Http, programs: Programs) -> Self {
        Self {
            http,
            programs,
            mlx: Local::default(),
            whisper: Local::default(),
        }
    }

    pub async fn transcribe(&self, r: &Request<'_>) -> Result<Transcript, Error> {
        match r.provider {
            "local-mlx" => self.mlx(r).await,
            "local-whisper" => self.whisper(r).await,
            "openai" | "groq" | "server" => self.server(r).await,
            other => Err(Error::Setup(format!(
                "The native app has no speech provider \"{other}\" yet."
            ))),
        }
    }

    /// A local model starts now.
    pub fn loading(&self) -> bool {
        self.mlx.loading() || self.whisper.loading()
    }

    pub async fn stop(&self) {
        self.mlx.stop().await;
        self.whisper.stop().await;
    }

    async fn server(&self, r: &Request<'_>) -> Result<Transcript, Error> {
        let endpoint = r.endpoint.as_ref();
        let endpoint =
            endpoint.ok_or_else(|| Error::Setup("The provider has no address.".into()))?;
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
                for (name, value) in http::speech_fields(r.provider, &model, r.language, r.prompt) {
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
                language: None,
            },
            _ => Transcript {
                text: js::trim(words).into(),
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
        let file = tempfile::Builder::new()
            .prefix("openstyle-")
            .suffix(".wav")
            .tempfile()
            .and_then(|f| std::fs::write(f.path(), r.audio).map(|()| f))
            .map_err(|e| Error::Worker(e.to_string()))?;
        let mut body = json!({
            "type": "transcribe", "audio_path": file.path(), "audio_format": "wav",
            "transcript_mode": r.mode,
        });
        if let Some(language) = language::for_mlx(Some(&model.family), r.language) {
            body["language"] = language.into();
        }
        if let Some(prompt) = r.prompt {
            body["context"] = prompt.into();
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
                if let Some(prompt) = r.prompt {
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
            language: None,
        })
    }
}

fn lines(answer: &Value) -> String {
    let words = answer["text"].as_str().unwrap_or_default();
    js::trim(&text::collapse_asr_line_breaks(words)).into()
}
