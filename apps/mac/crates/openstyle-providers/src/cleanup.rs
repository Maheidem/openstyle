//! The cleanup of a transcript with a language model (`post-process.ts`). It never fails: the
//! person gets the raw text when the model cannot help.

use crate::{
    budget,
    data::DATA,
    http::{self, Endpoint, Error, Http},
    local::{Keep, Local, Programs},
    pipeline::{self, Build, Input, Intensity, Llm, Stage},
    prompts::{self, Prompt, Tones},
    sampling::Sampling,
    text,
};
use std::{sync::Mutex, time::Duration};

/// A person waits for the text.
const LIMIT: Duration = Duration::from_secs(20);
/// The longest answer of one part of a long text, so that it ends inside the limit.
const PART: u32 = 2048;

#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// `low`, `medium`, `high` or `custom`. All else is the default, `medium`.
    pub intensity: Option<String>,
    pub custom_prompt: Option<String>,
    pub tones: Tones,
    /// The rules of the person for apps and sites, as JSON.
    pub assignments: Option<String>,
}

/// The model of the cleanup.
#[derive(Clone, Debug)]
pub struct Model {
    pub provider: String,
    pub id: String,
    /// `None` for `local-mlx-llm`.
    pub endpoint: Option<Endpoint>,
    pub keep: Keep,
    pub sampling: Sampling,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cleaned {
    pub text: String,
    /// The model answered at least once.
    pub used_model: bool,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// The cleanup did not run: its model is not on this Mac.
    pub model_missing: bool,
    /// The last fault, for the log and the screen.
    pub fault: Option<String>,
}

pub struct Cleanup {
    http: Http,
    programs: Programs,
    local: Local,
}

/// The address of the model for one dictation.
struct Session<'a> {
    owner: &'a Cleanup,
    model: &'a Model,
    window: Option<u32>,
    result: Mutex<Cleaned>,
}

impl Cleanup {
    pub fn new(http: Http, programs: Programs) -> Self {
        Self {
            http,
            programs,
            local: Local::default(),
        }
    }

    /// A local model starts now.
    pub fn loading(&self) -> bool {
        self.local.loading()
    }

    pub async fn stop(&self) {
        self.local.stop().await;
    }

    /// `raw`: the text of the speech engine. `context`: the app in front, as JSON.
    pub async fn clean(
        &self,
        raw: &str,
        languages: &[String],
        context: Option<&str>,
        settings: &Settings,
        model: Option<&Model>,
    ) -> Cleaned {
        let raw = text::sanitize_transcript(raw);
        if text::is_only_filler(&raw) {
            return Cleaned::default();
        }
        let intensity = match settings.intensity.as_deref() {
            Some("low") => Intensity::Low,
            Some("high") => Intensity::High,
            _ => Intensity::Medium,
        };
        let custom = settings.intensity.as_deref() == Some("custom");
        let as_is = |fault| Cleaned {
            text: raw.clone(),
            fault,
            ..Default::default()
        };
        // Also for `low`, which needs no model: the Electron app does the same.
        let Some(model) = model else {
            return as_is(None);
        };
        let context = context.filter(|_| !settings.tones.all_off());
        let (target, discord) = prompts::target(context, settings.assignments.as_deref());
        let tone = settings.tones.block(target, discord);
        // Low is code only: no model, and so no tone.
        if intensity == Intensity::Low {
            let input = Input {
                raw: &raw,
                intensity,
                tone: None,
                languages,
            };
            let text = pipeline::run(input, None::<&Session>).await;
            return Cleaned {
                text,
                ..Default::default()
            };
        }
        if let Err(fault) = self.ready(model).await {
            return Cleaned {
                model_missing: matches!(fault, Error::Missing(_)),
                ..as_is(Some(fault.to_string()))
            };
        }
        let local = DATA.llm_models.iter().find(|m| m.id == short(model));
        let session = Session {
            owner: self,
            model,
            window: local
                .filter(|_| model.provider == "local-mlx-llm")
                .map(|m| m.context_tokens),
            result: Mutex::default(),
        };
        let text = if custom {
            let own = settings.custom_prompt.as_deref();
            let build = |t: &str| prompts::custom(t, own, tone.as_ref(), languages);
            session
                .call(Stage::Cleanup, &raw, &build)
                .await
                .unwrap_or(raw)
        } else {
            let input = Input {
                raw: &raw,
                intensity,
                tone: tone.as_ref(),
                languages,
            };
            pipeline::run(input, Some(&session)).await
        };
        Cleaned {
            text,
            ..session.result.into_inner().expect("no panic")
        }
    }

    /// Starts a local model. When it does not start, the raw text stays as it is.
    async fn ready(&self, model: &Model) -> Result<(), Error> {
        match (model.provider.as_str(), &model.endpoint) {
            ("local-mlx-llm", _) => self.with_local(model, async |_| Ok(())).await,
            ("server", Some(_)) => Ok(()),
            (provider, Some(_)) if http::cloud(provider).is_some() => Ok(()),
            (other, _) => Err(Error::Setup(format!(
                "The native app has no language model provider \"{other}\" yet, or it has no key."
            ))),
        }
    }

    async fn with_local<T>(
        &self,
        model: &Model,
        work: impl AsyncFnOnce(u16) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let id = short(model);
        let known = DATA.llm_models.iter().find(|m| m.id == id);
        let def = known.ok_or_else(|| Error::Setup(format!("Unknown language model {id}.")))?;
        self.programs.mlx_spec(&[])?; // first the program, then its model
        if !self.programs.has_model(&def.hf_id) {
            return Err(Error::Missing(id.into()));
        }
        let spec = |port: u16| {
            let (port, window) = (port.to_string(), def.context_tokens.to_string());
            self.programs.mlx_spec(&[
                "--llm",
                "--model",
                &def.hf_id,
                "--port",
                &port,
                "--context-tokens",
                &window,
            ])
        };
        // A model that stops at once would start again for each call of this dictation.
        let keep = model.keep.map(|k| k.max(Duration::from_secs(5)));
        self.local
            .with(id, keep, spec, async |w| work(w.port).await)
            .await
    }
}

/// A local model of the catalog, with or without its provider in front.
pub fn knows(id: &str) -> bool {
    let short = id.strip_prefix("local-mlx-llm/").unwrap_or(id);
    DATA.llm_models.iter().any(|m| m.id == short)
}

fn short(model: &Model) -> &str {
    let id = model.id.strip_prefix(&model.provider);
    id.and_then(|id| id.strip_prefix('/')).unwrap_or(&model.id)
}

impl Session<'_> {
    /// One request. The answer is clean text, or the reason why there is none.
    async fn ask(&self, stage: Stage, prompt: &Prompt, answer: u32) -> Result<String, Error> {
        let Model {
            provider, sampling, ..
        } = self.model;
        let http = &self.owner.http;
        let id = short(self.model);
        let send = async |base: String, name: &str, key: Option<&str>| {
            let body = http::chat_body(provider, name, prompt, answer, sampling);
            let url = format!("{base}{}", http::chat_path(provider, name));
            http.retry(provider, LIMIT, || {
                http.once(provider, LIMIT, |client| {
                    let mut request =
                        http::with_chat_key(provider, client.post(&url), key).json(&body);
                    // The worker keeps the long cleanup prompt, and only that one.
                    if provider == "local-mlx-llm" && stage == Stage::Cleanup {
                        request = request.header("X-Openstyle-Prefix-Cache", "on");
                    }
                    request
                })
            })
            .await
        };
        let answer = match &self.model.endpoint {
            Some(e) => {
                let name = http::wire_model(provider, &self.model.id);
                // The Electron app sends the word "local" to a server without a key.
                let none = (provider == "server").then_some("local");
                let key = e.key.as_deref().filter(|k| !k.is_empty()).or(none);
                send(e.base.clone(), &name, key).await?
            }
            None => {
                let def = DATA.llm_models.iter().find(|m| m.id == id);
                let name = def.map_or("", |m| m.hf_id.as_str());
                let work =
                    async |port| send(format!("http://127.0.0.1:{port}/v1"), name, None).await;
                self.owner.with_local(self.model, work).await?
            }
        };
        let reply = http::reply(provider, &answer);
        {
            let mut result = self.result.lock().expect("no panic");
            result.input_tokens += reply.input_tokens;
            result.output_tokens += reply.output_tokens;
        }
        let text = text::sanitize_transcript(&reply.text);
        // A cut answer is half a sentence, or the thoughts of the model.
        if reply.cut || text.is_empty() {
            return Err(Error::Answer("the model gave no complete answer".into()));
        }
        self.result.lock().expect("no panic").used_model = true;
        Ok(text)
    }

    async fn one(&self, stage: Stage, text: &str, build: Build<'_>) -> Result<String, Error> {
        let result = self.ask(stage, &build(text), budget::answer(text)).await;
        if let Err(fault) = &result {
            self.result.lock().expect("no panic").fault = Some(fault.to_string());
        }
        result
    }

    /// Part by part. A part whose call fails keeps its raw text. `None`: all of them failed.
    async fn parts(&self, stage: Stage, parts: Vec<String>, build: Build<'_>) -> Option<String> {
        let mut cleaned = vec![];
        for part in &parts {
            cleaned.push(self.one(stage, part, build).await.ok());
        }
        cleaned
            .iter()
            .any(Option::is_some)
            .then(|| budget::join(&parts, &cleaned))
    }
}

impl Llm for Session<'_> {
    async fn call(&self, stage: Stage, text: &str, build: Build<'_>) -> Option<String> {
        let fits = |t: &str, answer| {
            let answer = self.model.sampling.tokens(answer);
            budget::fits(&build(t), answer, self.window)
        };
        if fits(text, budget::answer(text)) {
            return match self.one(stage, text, build).await {
                Err(e) if stage == Stage::Cleanup && e.overflow() => {
                    // The model counts more than the estimate: about two halves.
                    let limit = (budget::estimate(text) as f64 * 0.55).ceil() as u32;
                    let parts = budget::split(text, &|p| budget::estimate(p) <= limit);
                    self.parts(stage, parts, build).await
                }
                result => result.ok(),
            };
        }
        if stage != Stage::Cleanup {
            return None; // the text stays as the cleanup gave it
        }
        let part_fits = |p: &str| budget::answer(p) <= PART && fits(p, budget::answer(p));
        if part_fits("") {
            return self
                .parts(stage, budget::split(text, &part_fits), build)
                .await;
        }
        // The prompt alone fills the window. Only the model can say no.
        self.one(stage, text, build).await.ok()
    }
}
