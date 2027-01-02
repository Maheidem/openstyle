//! One dictation, as `transcription-pipeline.ts` does it: speech, the echo of the vocabulary, the
//! cleanup, the history. No row is written when the speech engine fails.

use crate::{Cancel, Core, OpenstyleCore, RT, database};
use openstyle_db::{Error as DbError, NewHistory};
use openstyle_meetings::{import, tracks};
use openstyle_model::{CoreError, Dictation, DictationOptions, DictationPhase, DictationStatus};
use openstyle_providers::{
    bias, cleanup,
    http::{self, Endpoint, Error},
    language,
    live::{self, Live, Sound},
    local,
    pool::Reserved,
    prompts::Tones,
    sampling::{self, Stored},
    speech, stream, text,
};
use std::{
    collections::HashMap,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::Instant,
};
use tokio::{
    sync::mpsc::{Sender, channel, error::TrySendError},
    task::JoinHandle,
};

/// The running dictations, the newest last: its number, its phase, and the start of the phase.
#[derive(Default)]
pub struct Phases {
    next: u64,
    running: Vec<(u64, DictationPhase, Instant)>,
}

/// One running dictation. It leaves the list also after an error or a cancel.
struct Active<'a> {
    core: &'a Core,
    id: u64,
}

impl<'a> Active<'a> {
    fn new(core: &'a Core, phase: DictationPhase) -> Self {
        let mut phases = core.phases();
        let id = phases.next;
        phases.next += 1;
        phases.running.push((id, phase, Instant::now()));
        Self { core, id }
    }

    fn set(&self, phase: DictationPhase) {
        for r in self
            .core
            .phases()
            .running
            .iter_mut()
            .filter(|r| r.0 == self.id)
        {
            (r.1, r.2) = (phase, Instant::now());
        }
    }
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.core.phases().running.retain(|r| r.0 != self.id);
    }
}

/// All that a dictation reads from the database, so that a change during it has no effect.
struct Plan {
    settings: HashMap<String, String>,
    vocabulary: Vec<(String, Option<String>)>,
    voice: openstyle_db::Model,
    voice_endpoint: Option<Endpoint>,
    llm: Option<cleanup::Model>,
    /// No meeting takes the place of its model.
    stays: Option<Reserved>,
}

impl Plan {
    fn setting(&self, key: &str) -> Option<&str> {
        self.settings.get(key).map(String::as_str)
    }

    fn ask(&self, options: &DictationOptions, live: bool) -> Ask {
        let stored =
            language::stored_languages(self.setting("languages"), self.setting("language"));
        let own = options.language.as_deref();
        let terms = self.vocabulary.iter().map(|(term, _)| term.clone());
        let terms: Vec<_> = terms.collect();
        let notes = bias::notes(&self.vocabulary);
        let Self { voice, .. } = self;
        Ask {
            pin: language::pinned(own, &stored),
            languages: language::effective(own, &stored),
            // Into one language only.
            translate: stored.len() == 1 && self.setting("translate_mode") == Some("true"),
            primary: stored.first().cloned(),
            hint: bias::hint(&voice.provider, &voice.id, &terms, live, notes.as_deref()),
        }
    }

    fn tones(&self) -> Tones {
        let tone = |key: &str| self.setting(key).unwrap_or("off").to_owned();
        Tones {
            personal: tone("cleanup_personal_tone"),
            work: tone("cleanup_work_tone"),
            email: tone("cleanup_email_tone"),
            overall: tone("cleanup_overall_tone"),
        }
    }

    /// Nobody gets the app in front when no tone needs it.
    fn context<'a>(&self, options: &'a DictationOptions) -> Option<&'a str> {
        let needed = self.llm.is_some() && !self.tones().all_off();
        options.app_context.as_deref().filter(|_| needed)
    }
}

/// What the speech engine needs to know.
struct Ask {
    /// The language of a language hotkey.
    pin: Option<String>,
    languages: Vec<String>,
    translate: bool,
    primary: Option<String>,
    hint: Option<bias::Hint>,
}

/// The sound of one recording on its way to a provider while the person speaks. When this value
/// goes away before the end, the connection closes.
#[derive(uniffi::Object)]
pub struct LiveSound {
    sound: Sender<Sound>,
    work: Mutex<Option<JoinHandle<Result<String, Error>>>>,
    /// The model can be another one at the end of the recording.
    voice: (String, String),
    _stays: Option<Reserved>,
}

#[uniffi::export]
impl LiveSound {
    /// PCM16, 16 kHz mono, in the chunks of the recorder: 100 ms.
    pub fn send(&self, chunk: Vec<u8>) {
        self.give(Sound::Chunk(chunk));
    }
}

impl LiveSound {
    fn work(&self) -> MutexGuard<'_, Option<JoinHandle<Result<String, Error>>>> {
        self.work.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Never waits: the recorder calls it. When the provider is too slow, the connection ends, and
    /// with it the sound that waits. The recording has all of it.
    fn give(&self, sound: Sound) {
        if let Err(TrySendError::Full(_)) = self.sound.try_send(sound)
            && let Some(work) = self.work().take()
        {
            work.abort();
        }
    }

    /// The text. `None`: take the file.
    async fn end(&self) -> Option<String> {
        self.give(Sound::End);
        let work = self.work().take()?;
        // A cancel of the dictation drops this future, and then the connection must also end.
        let _end = Ends(work.abort_handle());
        match work.await {
            // Nothing can be silence, or a provider that lost the sound.
            Ok(Ok(text)) => Some(text).filter(|t| !text::sanitize_transcript(t).is_empty()),
            Ok(Err(e)) => {
                eprintln!("The live connection gave no text, so the file goes out: {e}");
                None
            }
            Err(_) => None,
        }
    }
}

impl Drop for LiveSound {
    fn drop(&mut self) {
        let work = self.work.get_mut().unwrap_or_else(|e| e.into_inner());
        if let Some(work) = work.take() {
            work.abort();
        }
    }
}

struct Ends(tokio::task::AbortHandle);

impl Drop for Ends {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn fault(error: Error) -> CoreError {
    match error {
        Error::Setup(_) | Error::Missing(_) => CoreError::Setup {
            text: error.to_string(),
        },
        other => CoreError::Transcription {
            text: other.words(),
            detail: other.to_string(),
        },
    }
}

/// The settings that count for the questions to language models.
pub(crate) fn stored(settings: &std::collections::HashMap<String, String>) -> Stored {
    let own = |key: &str| settings.get(key).cloned();
    Stored {
        presets: own("llm_parameter_presets"),
        links: own("llm_profile_links"),
        migrated: own("llm_profile_links_migrated").as_deref() == Some("1"),
        assignments: own("llm_task_assignments"),
        legacy: own("cleanup_sampling"),
    }
}

impl Core {
    fn phases(&self) -> MutexGuard<'_, Phases> {
        self.phases.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Of the newest dictation.
    pub fn status(&self) -> DictationStatus {
        let phases = self.phases();
        phases
            .running
            .last()
            .map_or_else(DictationStatus::default, |(_, phase, since)| {
                DictationStatus {
                    phase: *phase,
                    elapsed_ms: since.elapsed().as_millis() as u64,
                    loading: self.speech.loading() || self.pool.loading(),
                }
            })
    }

    /// `None` for a local program, and for a cloud without a key.
    pub fn endpoint(&self, model: &openstyle_db::Model) -> Result<Option<Endpoint>, CoreError> {
        if model.provider == "server" {
            let Some((id, _)) = http::server_model(&model.id) else {
                return Ok(None);
            };
            let server = self.db().server(id).map_err(database)?;
            let Some(server) = server else {
                return Ok(None);
            };
            return Ok(Some(Endpoint {
                base: http::server_base(&server.base_url),
                key: self.server_key(id, server.key)?,
            }));
        }
        let Some(base) = self.cloud(&model.provider) else {
            return Ok(None);
        };
        let key = self.api_key(&model.provider)?;
        Ok(key.map(|key| Endpoint {
            base,
            key: Some(key),
        }))
    }

    /// The model that the person chose for this task alone, when it can still answer.
    pub(crate) fn model_for(
        &self,
        stored: &Stored,
        task: sampling::Task,
    ) -> Option<openstyle_db::Model> {
        let (provider, id) = stored.model(task)?;
        let model = openstyle_db::Model {
            name: id.clone(),
            provider,
            id,
        };
        let known = match model.provider.as_str() {
            "local-mlx-llm" => cleanup::knows(&model.id),
            // When its key cannot be read, no other model gets the text in its place.
            _ => self.endpoint(&model).map_or(true, |e| e.is_some()),
        };
        known.then_some(model)
    }

    /// The error for the person when this speech model cannot answer.
    pub fn voice_endpoint(
        &self,
        voice: &openstyle_db::Model,
    ) -> Result<Option<Endpoint>, CoreError> {
        let setup = |text: &str| Err(CoreError::Setup { text: text.into() });
        let endpoint = self.endpoint(voice)?;
        match &*voice.provider {
            "server" if endpoint.is_none() => setup("This server is not in your list any more."),
            provider if endpoint.is_none() && http::cloud(provider).is_some() => {
                setup(&format!("There is no API key for {provider}."))
            }
            _ => Ok(endpoint),
        }
    }

    /// A dictation waits for its text now.
    pub fn dictates(&self) -> bool {
        !self.phases().running.is_empty()
    }

    fn plan(&self) -> Result<Plan, CoreError> {
        let setup = |text: &str| CoreError::Setup { text: text.into() };
        let read = || -> Result<_, DbError> {
            let db = self.db();
            Ok((
                db.settings()?,
                db.vocabulary_terms()?,
                db.default_model("voice")?,
                db.default_model("llm")?,
            ))
        };
        let (settings, vocabulary, voice, llm) = read().map_err(database)?;
        let voice = voice.ok_or_else(|| setup("No voice model is set up yet."))?;
        let voice_endpoint = self.voice_endpoint(&voice)?;
        let on = settings.get("llm_cleanup").is_some_and(|v| v == "true");
        let stored = stored(&settings);
        // Without a default model there is no cleanup. A model for the cleanup alone replaces it.
        let own = |default| {
            self.model_for(&stored, sampling::Task::Cleanup)
                .unwrap_or(default)
        };
        let llm = llm.filter(|_| on).map(own);
        let llm = match llm {
            Some(m) => Some(cleanup::Model {
                // Without its key the cleanup says so, and the person still gets the words.
                endpoint: self.endpoint(&m).unwrap_or_default(),
                sampling: stored.sampling(&m.provider, &m.id),
                provider: m.provider,
                id: m.id,
                keep: local::keep(
                    settings
                        .get("mlx_llm_keep_alive_minutes")
                        .map(String::as_str),
                    5,
                ),
            }),
            None => None,
        };
        // Its model stays when a meeting needs another one.
        let local = llm.as_ref().filter(|m| m.provider == "local-mlx-llm");
        self.pool.pin(local.map(|m| &*m.id));
        let stays = local.and_then(|m| self.pool.reserve(&m.id));
        Ok(Plan {
            settings,
            vocabulary,
            voice,
            voice_endpoint,
            llm,
            stays,
        })
    }

    /// `None` when the speech model takes only files.
    pub fn live(&self, options: &DictationOptions) -> Option<LiveSound> {
        let plan = self.plan().ok()?;
        let Plan { voice, .. } = &plan;
        let model = voice
            .id
            .split_once('/')
            .map_or(&*voice.id, |(_, m)| m)
            .to_owned();
        let endpoint = plan.voice_endpoint.clone()?;
        if !stream::supports(&voice.provider, &model) {
            return None;
        }
        let ask = plan.ask(options, true);
        let context = plan.context(options).map(str::to_owned);
        let (provider, http) = (voice.provider.clone(), self.http.clone());
        let (sound, wait) = channel(live::WAITING);
        let work = RT.spawn(async move {
            let live = Live {
                provider: &provider,
                model: &model,
                endpoint: Some(&endpoint),
                languages: &ask.languages,
                translate: ask.translate,
                hint: ask.hint.as_ref(),
                context: context.as_deref(),
            };
            live.run(&http, wait).await
        });
        Some(LiveSound {
            sound,
            work: Mutex::new(Some(work)),
            voice: (voice.provider.clone(), voice.id.clone()),
            _stays: plan.stays,
        })
    }

    pub async fn dictate(
        &self,
        wav: Vec<u8>,
        options: DictationOptions,
        cancel: &Cancel,
        live: Option<Arc<LiveSound>>,
    ) -> Result<Dictation, CoreError> {
        let start = Instant::now();
        let header = wav.len() > 44 && wav.starts_with(b"RIFF") && &wav[8..12] == b"WAVE";
        if !header {
            return Err(CoreError::Invalid {
                text: "The recording has no sound.".into(),
            });
        }
        let audio_ms = (wav.len() as i64 - 44) / 32;
        let plan = self.plan()?;
        let live = live.filter(|l| l.voice == (plan.voice.provider.clone(), plan.voice.id.clone()));
        let mut ask = plan.ask(&options, live.is_some());
        let keep = keep(&plan.voice.provider, |key| plan.setting(key));

        let active = Active::new(self, DictationPhase::Transcribing);
        let heard = match live {
            Some(live) => live.end().await,
            None => None,
        };
        let heard = match heard {
            Some(text) => speech::Transcript {
                text,
                words: vec![],
                language: None,
            },
            None => {
                // The whole recording as a file. Also when the live connection did not work.
                ask = plan.ask(&options, false);
                let request = speech::Request {
                    provider: &plan.voice.provider,
                    model: &plan.voice.id,
                    endpoint: plan.voice_endpoint.clone(),
                    audio: &wav,
                    language: ask.languages.first().map(String::as_str),
                    primary: ask.primary.as_deref(),
                    hint: ask.hint.as_ref(),
                    context: plan.context(&options),
                    mode: match plan.setting("asr_transcript_mode") {
                        Some("verbatim") => "verbatim",
                        _ => "clean",
                    },
                    keep,
                    words: false,
                };
                self.speech.transcribe(&request).await.map_err(fault)?
            }
        };
        let Ask {
            pin,
            languages,
            hint,
            ..
        } = ask;
        let raw = text::sanitize_transcript(&heard.text);
        let raw = text::strip_vocab_leak(
            &raw,
            &hint.as_ref().map(bias::Hint::sent).unwrap_or_default(),
        );
        let mut result = Dictation {
            raw: String::new(),
            text: String::new(),
            voice_model: plan.voice.id.clone(),
            llm_model: None,
            audio_ms,
            duration_ms: start.elapsed().as_millis() as i64,
            cleanup_model_missing: false,
            cleanup_fault: None,
            history_id: None,
        };
        if raw.trim().is_empty() {
            return Ok(result);
        }

        let cleaned = if options.skip_cleanup {
            cleanup::Cleaned {
                text: raw.clone(),
                ..Default::default()
            }
        } else {
            active.set(DictationPhase::Cleaning);
            let own = |key: &str| plan.setting(key).map(Into::into);
            let settings = cleanup::Settings {
                intensity: own("cleanup_intensity"),
                custom_prompt: own("cleanup_custom_prompt"),
                tones: plan.tones(),
                assignments: own("cleanup_app_assignments"),
            };
            let context = options.app_context.as_deref();
            self.cleanup
                .clean(&raw, &languages, context, &settings, plan.llm.as_ref())
                .await
        };
        let llm = plan.llm.filter(|_| cleaned.used_model);
        result.duration_ms = start.elapsed().as_millis() as i64;
        let row = NewHistory {
            raw_text: raw.clone(),
            cleaned_text: Some(cleaned.text.clone()).filter(|t| *t != raw),
            voice_provider: plan.voice.provider,
            voice_model: plan.voice.id,
            llm_provider: llm.as_ref().map(|m| m.provider.clone()),
            llm_model: llm.as_ref().map(|m| m.id.clone()),
            duration_ms: result.duration_ms,
            audio_duration_ms: audio_ms,
            input_tokens: cleaned.input_tokens,
            output_tokens: cleaned.output_tokens,
            fixes_count: text::count_fixes(&raw, Some(&cleaned.text)),
            cleanup_skipped: cleaned.model_missing.then(|| "model_missing".into()),
            // With a language sent, the engine only says it back.
            language: pin.or(heard.language.filter(|_| languages.is_empty())),
        };
        // The person needs the text more than the row.
        let saved = || {
            let db = self.db();
            let id = db.save_history(&row)?;
            db.purge_history()?;
            Ok::<_, DbError>(id)
        };
        let saved = cancel.unless_cancelled(saved).ok_or(CoreError::Cancelled)?;
        result.history_id = saved.unwrap_or_else(|e| {
            eprintln!("The history row was not saved: {e}");
            None
        });
        result.raw = raw;
        result.text = cleaned.text;
        result.llm_model = llm.map(|m| m.id);
        result.cleanup_model_missing = cleaned.model_missing;
        result.cleanup_fault = cleaned.fault;
        Ok(result)
    }
}

/// How long a local speech model stays ready.
pub fn keep<'s>(provider: &str, setting: impl Fn(&str) -> Option<&'s str>) -> local::Keep {
    match provider {
        // Whisper has no "always".
        "local-whisper" => local::keep(setting("whisper_keep_alive_minutes"), 10)
            .or(Some(std::time::Duration::ZERO)),
        _ => local::keep(setting("mlx_asr_keep_alive_minutes"), 10),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OpenstyleCore;
    use openstyle_model::{ModelChoice, ModelKind, Programs};

    struct NoSecrets;
    impl crate::SecretStore for NoSecrets {
        fn get(&self, _: String) -> Result<Option<String>, CoreError> {
            Ok(None)
        }
        fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
            Ok(())
        }
    }

    /// The model stays from the start of a dictation to its end, whatever the person chooses meanwhile.
    #[test]
    fn a_dictation_keeps_its_model() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().to_string_lossy().into_owned();
        let vec0 = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
        );
        let core = OpenstyleCore::new(data, vec0.into(), Programs::default(), Arc::new(NoSecrets))
            .unwrap();
        let choose = |kind, provider: &str, id: &str| {
            let model = ModelChoice {
                provider: provider.into(),
                id: format!("{provider}/{id}"),
                name: id.into(),
            };
            core.set_default_model(kind, model).unwrap();
        };
        let (old, new) = ("gemma-4-e2b-qat-4bit", "gemma-4-e4b-qat-4bit");
        choose(ModelKind::Voice, "local-mlx", "qwen3-1.7b-8bit");
        choose(ModelKind::Llm, "local-mlx-llm", old);
        core.set_setting("llm_cleanup".into(), Some("true".into()))
            .unwrap();
        let pool = &core.0.pool;
        let first = core.0.plan().unwrap();
        choose(ModelKind::Llm, "local-mlx-llm", new);
        let second = core.0.plan().unwrap();
        assert!(pool.stays(old) && pool.stays(new));
        drop(first);
        assert!(!pool.stays(old) && pool.stays(new));
        core.set_setting("llm_cleanup".into(), Some("false".into()))
            .unwrap();
        drop(core.0.plan().unwrap());
        assert!(pool.stays(new), "the second one still runs");
        drop(second);
        assert!(!pool.stays(new));
    }
}

impl Core {
    /// The sound of a file as a recording. The file stays as it is, and nothing else stays.
    async fn sound_of_file(
        self: Arc<Self>,
        file: PathBuf,
        cancel: Arc<Cancel>,
    ) -> Result<Vec<u8>, CoreError> {
        /// The sound of the person does not stay in this folder.
        struct Folder(PathBuf);
        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _hold = self.meetings.hold()?;
        let told = cancel.told().ok_or(CoreError::Cancelled)?;
        self.plan()?; // without a voice model, before a long work
        let id = self.db().new_meeting_id().map_err(database)?;
        let folder = Folder(std::env::temp_dir().join(format!("openstyle-import-{id}")));
        let made = std::fs::DirBuilder::new().mode(0o700).create(&folder.0);
        let fault = |e: std::io::Error| CoreError::Invalid {
            text: format!("The file cannot be read or saved: {e}"),
        };
        made.map_err(fault)?;
        let works = self.meetings.works().apart();
        let ms = tokio::select! {
            biased;
            () = works.stops() => Err(CoreError::Cancelled),
            _ = told => Err(CoreError::Cancelled),
            ms = import::import(&works, self.meetings.ffmpeg.as_deref(), &file, &folder.0) => ms.map_err(|e| CoreError::Invalid {
                text: e.to_string(),
            }),
        };
        // Nothing writes into the folder any more when it goes away.
        works.ended().await;
        if ms? == 0 {
            return Err(CoreError::Invalid {
                text: "This file has no sound.".into(),
            });
        }
        let sound = folder.0.join(tracks::SYSTEM);
        // As the import of a meeting: a track can be a gigabyte.
        let read = tokio::task::spawn_blocking(move || std::fs::read(sound));
        read.await
            .map_err(std::io::Error::other)
            .and_then(|r| r)
            .map_err(fault)
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// The text of a sound or video file, as if the person had dictated it. A cancel leaves nothing.
    pub async fn dictate_file(
        &self,
        file: String,
        cancel: Arc<Cancel>,
    ) -> Result<Dictation, CoreError> {
        let sound = self.0.clone().sound_of_file(file.into(), cancel.clone());
        let sound = crate::meetings::run(sound).await?;
        self.dictate(sound, DictationOptions::default(), cancel, None)
            .await
    }
}
