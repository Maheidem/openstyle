//! What the Models, Tone and Settings screens read and change.

use crate::{Core, CoreError, OpenstyleCore, RT, database, keys};
use openstyle_model::*;
use openstyle_providers::{
    data::{Card, DATA},
    http, js, language,
    models::{Models, State},
    prompts::{self, Assignment, Kind, Target},
    servers::{self, Fault, json_map},
};

/// The clouds that a key can be for.
const CLOUDS: [&str; 10] = [
    "openai",
    "anthropic",
    "google",
    "groq",
    "mistral",
    "deepgram",
    "elevenlabs",
    "soniox",
    "openrouter",
    "vercel",
];

const MOST_LANGUAGES: usize = 5;

pub(crate) fn model_state(models: &Models, provider: &str, id: &str) -> ModelState {
    match models.state(provider, id).unwrap_or(State::Missing) {
        State::Ready => ModelState::Ready,
        State::Missing => ModelState::NotDownloaded,
        State::Failed(text) => ModelState::Failed { text },
        State::Downloading { done, total, speed } => ModelState::Downloading {
            done,
            total,
            bytes_per_second: speed,
        },
    }
}

fn invalid(text: &str) -> CoreError {
    CoreError::Invalid { text: text.into() }
}

fn still_there(e: &CoreError) -> String {
    format!("Its key is still in the Keychain: {e}")
}

fn some(key: Option<String>) -> Option<String> {
    let key = key.map(|k| js::trim(&k).to_owned());
    key.filter(|k| !k.is_empty())
}

impl Core {
    /// The address of a cloud, up to its version.
    pub fn cloud(&self, provider: &str) -> Option<String> {
        let base = http::cloud(provider)?;
        Some(self.cloud.clone().unwrap_or_else(|| base.into()))
    }

    /// A key that the person gave to this app comes before one that the Electron app stored. The
    /// stored one counts only when there is no other, and not when the secret store fails.
    pub fn api_key(&self, provider: &str) -> Result<Option<String>, CoreError> {
        match self.secrets.get(format!("api_key.{provider}"))? {
            Some(key) => Ok(some(Some(key))), // an empty one: the person removed it
            None => self.db().api_key(provider).map_err(database),
        }
    }

    /// The same for a server of the person.
    pub fn server_key(
        &self,
        id: &str,
        stored: Option<String>,
    ) -> Result<Option<String>, CoreError> {
        Ok(some(
            self.secrets.get(format!("server_key.{id}"))?.or(stored),
        ))
    }

    async fn look(&self, address: &str, key: Option<&str>) -> ServerCheck {
        match servers::look(&self.http, address, key).await {
            Ok(found) => ServerCheck {
                answer: match found.omlx {
                    true => ServerAnswer::Omlx,
                    false => ServerAnswer::OpenAiCompatible,
                },
                models: found.models.into_iter().map(server_model).collect(),
            },
            Err(fault) => ServerCheck {
                answer: match fault {
                    Fault::Unreachable => ServerAnswer::Unreachable,
                    Fault::Unauthorized => ServerAnswer::Unauthorized,
                    Fault::NotOpenAi => ServerAnswer::NotAServer,
                },
                models: vec![],
            },
        }
    }
}

fn server_model((id, kind): (String, servers::Kind)) -> ServerModel {
    use servers::Kind;
    let kind = match kind {
        Kind::Speech => ServerModelKind::Speech,
        Kind::Llm => ServerModelKind::Llm,
        Kind::Embedding => ServerModelKind::Embedding,
        Kind::Rerank => ServerModelKind::Rerank,
        Kind::Tts => ServerModelKind::Tts,
        Kind::Other => ServerModelKind::Other,
        Kind::Unknown => ServerModelKind::Unknown,
    };
    ServerModel { id, kind }
}

/// Runs on the runtime of the core, whatever thread Swift waits on. The work ends with the wait.
async fn run<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> T {
    struct Ends(tokio::task::AbortHandle);
    impl Drop for Ends {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let work = RT.spawn(work);
    let _ends = Ends(work.abort_handle());
    match work.await {
        Ok(value) => value,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

impl Core {
    /// After an update of the app, its models can need another worker. The person chose these models, and their files
    /// are there, so the app renews the worker by itself. A fault shows on the page of the models.
    pub(crate) fn renew_worker(&self) {
        let programs = self.models.programs();
        if !programs.runs_mlx() || programs.has_mlx() || programs.offline {
            return;
        }
        let chosen = |kind| self.db().default_model(kind).ok().flatten();
        for (kind, provider) in [("voice", "local-mlx"), ("llm", "local-mlx-llm")] {
            let Some(model) = chosen(kind).filter(|m| m.provider == provider) else {
                continue;
            };
            let short = model
                .id
                .strip_prefix(&format!("{provider}/"))
                .unwrap_or(&model.id);
            if self.models.has_files(provider, short) {
                let _runtime = RT.enter();
                let _ = self.models.download(provider, short);
                return; // one is enough: the worker is the same for all
            }
        }
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// The models that the app knows: those of this Mac first, then the clouds. Those of a server
    /// come from `server_models`.
    pub fn models(&self) -> Result<Vec<ModelEntry>, CoreError> {
        let core = &self.0;
        let mut all = vec![];
        let programs = core.models.programs();
        let mut local = |kind, provider: &str, name: &str, id: &str, card: &Card, runs_here| {
            let state = model_state(&core.models, provider, id);
            // An old model is only for those who have it.
            if card.legacy && state != ModelState::Ready {
                return;
            }
            all.push(ModelEntry {
                kind,
                choice: ModelChoice {
                    provider: provider.into(),
                    id: format!("{provider}/{id}"),
                    name: card.name.clone(),
                },
                provider_name: name.into(),
                local: true,
                size_bytes: Some(card.size),
                ram: card.ram.clone(),
                speed: card.speed.clone(),
                quality: card.quality.clone(),
                recommended: match provider {
                    "local-mlx-llm" => id == programs.recommended_llm(),
                    _ => card.recommended,
                },
                notice: None,
                runs_here,
                state,
            });
        };
        let (voice, llm) = (ModelKind::Voice, ModelKind::Llm);
        let mlx = programs.runs_mlx();
        for m in &DATA.asr_models {
            local(voice, "local-mlx", "Local MLX", &m.id, &m.card, mlx);
        }
        for m in &DATA.coreml_models {
            let runs = programs.coreml.is_some();
            local(voice, "local-coreml", "Local Core ML", &m.id, &m.card, runs);
        }
        for m in &DATA.whisper_models {
            let runs = programs.whisper.is_some();
            local(
                voice,
                "local-whisper",
                "Local Whisper",
                &m.id,
                &m.card,
                runs,
            );
        }
        for m in &DATA.llm_models {
            local(llm, "local-mlx-llm", "Local MLX", &m.id, &m.card, mlx);
        }
        // The local models stay in the list when the secret store fails. `api_keys` tells the error.
        let keys = self.api_keys().unwrap_or_default();
        for m in &DATA.cloud_models {
            let has_key = keys.iter().any(|k| k.provider == m.provider);
            all.push(ModelEntry {
                kind: if m.kind == "voice" { voice } else { llm },
                choice: ModelChoice {
                    provider: m.provider.clone(),
                    id: m.id.clone(),
                    name: m.name.clone(),
                },
                provider_name: m.provider_name.clone(),
                local: false,
                size_bytes: None,
                ram: None,
                speed: None,
                quality: None,
                recommended: false,
                notice: m.notice.clone(),
                runs_here: true,
                state: if has_key {
                    ModelState::Ready
                } else {
                    ModelState::NeedsKey
                },
            });
        }
        Ok(all)
    }

    /// Starts the download of a local model, or does nothing when it is there or on its way. Ask
    /// `models` for its progress and its error. `id`: as in `ModelChoice`.
    pub fn download_model(&self, provider: String, id: String) -> Result<(), CoreError> {
        let _runtime = RT.enter();
        let short = id.strip_prefix(&format!("{provider}/")).unwrap_or(&id);
        let started = self.0.models.download(&provider, short);
        started.map_err(|e| invalid(&e.words()))
    }

    /// Ends a download, or forgets its error. It removes only the unfinished file of this app. False
    /// when there was none.
    pub fn cancel_download(&self, provider: String, id: String) -> bool {
        let short = id.strip_prefix(&format!("{provider}/")).unwrap_or(&id);
        self.0.models.cancel(&provider, short)
    }

    /// The servers of the person, the oldest first. It asks no server.
    pub fn servers(&self) -> Result<Vec<OwnServer>, CoreError> {
        let all = self.0.db().servers().map_err(database)?;
        let own = all.into_iter().map(|(id, server)| {
            let key = self.0.server_key(&id, server.key);
            OwnServer {
                address: server.base_url,
                has_key: matches!(key, Ok(Some(_))),
                key_fault: key.err().map(|e| e.to_string()),
                id,
            }
        });
        Ok(own.collect())
    }

    /// Asks an address for its models before the person adds it.
    pub async fn check_server(&self, address: String, key: Option<String>) -> ServerCheck {
        let core = self.0.clone();
        run(async move { core.look(&address, some(key).as_deref()).await }).await
    }

    /// Adds a server of the person and gives its id. A model of it is `server/<id>/<model>`. An
    /// address that is already there keeps its id, and takes the new key when there is one. Without
    /// a key it keeps the state that it has: `set_server_key` removes a key.
    pub fn add_server(&self, address: String, key: Option<String>) -> Result<String, CoreError> {
        let own = http::server_key(&address);
        let own =
            own.ok_or_else(|| invalid("Write an address that starts with http:// or https://."))?;
        let base = http::server_base(&address);
        let base = base.strip_suffix("/v1").unwrap_or(&base);
        let known = self.0.db().server_with(&own).map_err(database)?;
        if let Some(id) = known {
            if let Some(key) = some(key) {
                self.set_server_key(id.clone(), Some(key))?;
            }
            return Ok(id);
        }
        // The key goes first. A crash after it leaves a secret for an id that nothing has.
        let id = self.0.db().new_server_id().map_err(database)?;
        let name = format!("server_key.{id}");
        let key = some(key);
        let has_key = key.is_some();
        if has_key {
            self.0.secrets.set(name.clone(), key)?;
        }
        let added = self.0.db().add_server(&id, base, &own).map_err(database);
        if let Err(e) = added {
            if has_key && let Err(left) = self.0.secrets.set(name, None) {
                let text = format!("{e} {}", still_there(&left));
                return Err(CoreError::Setup { text });
            }
            return Err(e);
        }
        Ok(id)
    }

    /// The key goes to the secret store of Swift. `None` leaves an empty secret: it hides a key that
    /// the Electron app stored next to the server, and that is only read.
    pub fn set_server_key(&self, id: String, key: Option<String>) -> Result<(), CoreError> {
        let server = self.0.db().server(&id).map_err(database)?;
        server.ok_or_else(|| invalid("This server is not in the list any more."))?;
        let key = some(key).unwrap_or_default();
        self.0.secrets.set(format!("server_key.{id}"), Some(key))
    }

    /// Asks a server of the list for its models.
    pub async fn server_models(&self, id: String) -> Result<ServerCheck, CoreError> {
        let server = self.0.db().server(&id).map_err(database)?;
        let server = server.ok_or_else(|| invalid("This server is not in the list any more."))?;
        let core = self.0.clone();
        let key = self.0.server_key(&id, server.key)?;
        Ok(run(async move { core.look(&server.base_url, key.as_deref()).await }).await)
    }

    /// Also removes its models from the choices, and then its key. False when it was not there. In this
    /// order, a crash or an error in the middle leaves only a secret for an id that nothing has. The
    /// other order could leave the server without the secret that hides an old key.
    pub fn remove_server(&self, id: String) -> Result<bool, CoreError> {
        let gone = self.0.db().remove_server(&id).map_err(database)?;
        let secret = self.0.secrets.set(format!("server_key.{id}"), None);
        secret.map_err(|left| CoreError::Setup {
            text: format!("The server is removed. {}", still_there(&left)),
        })?;
        Ok(gone)
    }

    pub fn api_keys(&self) -> Result<Vec<ApiKey>, CoreError> {
        let mut all = vec![];
        for provider in CLOUDS {
            if let Some(key) = self.0.api_key(provider)? {
                all.push(ApiKey {
                    provider: provider.into(),
                    hint: servers::key_hint(&key),
                });
            }
        }
        Ok(all)
    }

    /// Asks the provider whether it takes the key, with a request that costs nothing. `None`: it
    /// does. Else the text for the person.
    pub async fn check_api_key(&self, provider: String, key: String) -> Option<String> {
        let (core, base) = (self.0.clone(), self.0.cloud(&provider)?);
        let key = js::trim(&key).to_owned();
        let work = async move { servers::check_key(&core.http, &provider, &base, &key).await };
        run(work).await.err()
    }

    /// The key goes to the secret store of Swift. The table with the keys of the Electron app is only
    /// read, so `None` leaves an empty secret when that table has a key: it hides it.
    pub fn set_api_key(&self, provider: String, key: Option<String>) -> Result<(), CoreError> {
        if !CLOUDS.contains(&&*provider) {
            return Err(invalid("This provider takes no API key."));
        }
        let stored = self.0.db().api_key(&provider).map_err(database)?;
        let key = some(key).or(stored.map(|_| String::new()));
        self.0.secrets.set(format!("api_key.{provider}"), key)
    }

    /// How many dictations go away now when the person chooses these days.
    pub fn dictations_older_than(&self, days: u32) -> Result<u32, CoreError> {
        self.0.db().older_than(days).map_err(database)
    }

    /// Removes all dictations and gives their number. Nobody can get them back.
    pub fn clear_history(&self) -> Result<u32, CoreError> {
        self.0.db().clear_history().map_err(database)
    }

    /// The languages that a person can choose, by their English names.
    pub fn languages(&self) -> Vec<Language> {
        let all = DATA.language_names.iter().map(|(code, name)| Language {
            code: code.clone(),
            name: name.clone(),
        });
        let mut all: Vec<_> = all.collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    }

    /// The languages of the settings, in their order. Empty: the model finds the language.
    pub fn own_languages(&self) -> Result<Vec<String>, CoreError> {
        let (all, one) = (
            self.setting("languages".into())?,
            self.setting("language".into())?,
        );
        Ok(language::stored_languages(all.as_deref(), one.as_deref()))
    }

    /// At most five. A translation needs exactly one, so it ends with another number. A language that
    /// goes away takes its hotkey with it.
    pub fn set_own_languages(&self, codes: Vec<String>) -> Result<(), CoreError> {
        if codes.len() > MOST_LANGUAGES {
            return Err(invalid("Choose at most five languages."));
        }
        let text = serde_json::to_string(&codes).expect("plain values");
        self.set_setting("languages".into(), Some(text))?;
        if codes.len() != 1 {
            self.set_setting("translate_mode".into(), Some("false".into()))?;
        }
        let hotkeys = self.setting("language_hotkeys".into())?;
        for (language, _) in json_map(hotkeys.as_deref()) {
            if !codes.contains(&language) {
                self.set_language_hotkey(language, None)?;
            }
        }
        Ok(())
    }

    /// The prompt behind `low`, `medium` or `high`: a start for an own one.
    pub fn preset_prompt(&self, intensity: String) -> Option<String> {
        DATA.prompts.presets.get(&intensity).cloned()
    }

    /// The apps and sites with their own tone. The last rule that fits counts.
    pub fn tone_rules(&self) -> Result<Vec<ToneRule>, CoreError> {
        let setting = self.setting("cleanup_app_assignments".into())?;
        let rules = setting.as_deref().and_then(prompts::rules);
        let rules = rules.unwrap_or_default().into_iter().map(|r| ToneRule {
            pattern: r.r#match,
            label: r.label,
            is_site: r.kind == Kind::Site,
            target: match r.destination {
                Target::Overall => ToneTarget::Overall,
                Target::Personal => ToneTarget::Personal,
                Target::Work => ToneTarget::Work,
                Target::Email => ToneTarget::Email,
            },
        });
        Ok(rules.collect())
    }

    pub fn set_tone_rules(&self, rules: Vec<ToneRule>) -> Result<(), CoreError> {
        let rules = rules.into_iter().map(|r| Assignment {
            r#match: js::trim(&r.pattern).to_lowercase(),
            label: js::trim(&r.label).into(),
            kind: if r.is_site { Kind::Site } else { Kind::App },
            destination: match r.target {
                ToneTarget::Overall => Target::Overall,
                ToneTarget::Personal => Target::Personal,
                ToneTarget::Work => Target::Work,
                ToneTarget::Email => Target::Email,
            },
        });
        let rules: Vec<_> = rules.collect();
        let text = serde_json::to_string(&rules).expect("plain values");
        self.set_setting("cleanup_app_assignments".into(), Some(text))
    }

    /// The hotkey of one language, or `None` for no hotkey. A hotkey starts one thing only.
    pub fn set_language_hotkey(
        &self,
        language: String,
        accelerator: Option<String>,
    ) -> Result<(), CoreError> {
        let own = self.setting("language_hotkeys".into())?;
        let mut all = json_map(own.as_deref());
        all.shift_remove(&language);
        if let Some(accelerator) = accelerator {
            if !keys::valid(&accelerator) {
                return Err(invalid("This is not a hotkey."));
            }
            let accelerator = keys::normalize(&accelerator);
            let used = self.dictation_hotkeys()?.into_iter();
            let mut used = used.filter(|h| h.language.as_ref() != Some(&language));
            // The order of the keys does not matter to a hand.
            let sorted = |hotkey: &str| {
                let mut parts: Vec<_> = hotkey.split('+').map(str::to_owned).collect();
                parts.sort();
                parts
            };
            if used.any(|h| sorted(&h.accelerator) == sorted(&accelerator)) {
                return Err(invalid("Another dictation hotkey uses these keys."));
            }
            all.insert(language, accelerator.into());
        }
        let text = serde_json::Value::Object(all).to_string();
        self.set_setting("language_hotkeys".into(), Some(text))
    }
}
