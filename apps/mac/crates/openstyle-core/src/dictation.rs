//! One dictation, as `transcription-pipeline.ts` does it: speech, the echo of the vocabulary, the
//! cleanup, the history. No row is written when the speech engine fails.

use crate::{Cancel, Core, database};
use openstyle_db::{Error as DbError, NewHistory};
use openstyle_model::{CoreError, Dictation, DictationOptions, DictationPhase, DictationStatus};
use openstyle_providers::{
    bias, cleanup,
    http::{self, Endpoint, Error},
    language, local,
    prompts::Tones,
    sampling::Stored,
    speech, text,
};
use std::{collections::HashMap, sync::MutexGuard, time::Instant};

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
}

impl Plan {
    fn setting(&self, key: &str) -> Option<&str> {
        self.settings.get(key).map(String::as_str)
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
                    loading: self.speech.loading() || self.cleanup.loading(),
                }
            })
    }

    /// `None` for a local program, and for a cloud without a key.
    fn endpoint(&self, model: &openstyle_db::Model) -> Result<Option<Endpoint>, DbError> {
        if model.provider == "server" {
            let Some((server, _)) = http::server_model(&model.id) else {
                return Ok(None);
            };
            return Ok(self.db().server(server)?.map(|s| Endpoint {
                base: http::server_base(&s.base_url),
                key: s.key,
            }));
        }
        let Some(base) = http::cloud(&model.provider) else {
            return Ok(None);
        };
        let stored = self.db().api_key(&model.provider)?;
        let own = || self.secrets.get(format!("api_key.{}", model.provider));
        Ok(stored.or_else(own).map(|key| Endpoint {
            base: base.into(),
            key: Some(key),
        }))
    }

    /// The model that the person chose for the cleanup alone, when it can still answer.
    fn cleanup_model(&self, stored: &Stored) -> Result<Option<openstyle_db::Model>, DbError> {
        let Some((provider, id)) = stored.cleanup_model() else {
            return Ok(None);
        };
        let model = openstyle_db::Model {
            name: id.clone(),
            provider,
            id,
        };
        let known = match model.provider.as_str() {
            "local-mlx-llm" => cleanup::knows(&model.id),
            _ => self.endpoint(&model)?.is_some(),
        };
        Ok(known.then_some(model))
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
        let voice_endpoint = self.endpoint(&voice).map_err(database)?;
        if voice_endpoint.is_none() {
            if voice.provider == "server" {
                return Err(setup("This server is not in your list any more."));
            }
            if http::cloud(&voice.provider).is_some() {
                let provider = &voice.provider;
                return Err(setup(&format!("There is no API key for {provider}.")));
            }
        }
        let on = settings.get("llm_cleanup").is_some_and(|v| v == "true");
        let own = |key: &str| settings.get(key).cloned();
        let stored = Stored {
            presets: own("llm_parameter_presets"),
            links: own("llm_profile_links"),
            migrated: own("llm_profile_links_migrated").as_deref() == Some("1"),
            assignments: own("llm_task_assignments"),
            legacy: own("cleanup_sampling"),
        };
        // Without a default model there is no cleanup. A model for the cleanup alone replaces it.
        let llm = match llm.filter(|_| on) {
            Some(default) => Some(
                self.cleanup_model(&stored)
                    .map_err(database)?
                    .unwrap_or(default),
            ),
            None => None,
        };
        let llm = match llm {
            Some(m) => Some(cleanup::Model {
                endpoint: self.endpoint(&m).map_err(database)?,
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
        Ok(Plan {
            settings,
            vocabulary,
            voice,
            voice_endpoint,
            llm,
        })
    }

    pub async fn dictate(
        &self,
        wav: Vec<u8>,
        options: DictationOptions,
        cancel: &Cancel,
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
        let languages =
            language::stored_languages(plan.setting("languages"), plan.setting("language"));
        let pin = language::pinned(options.language.as_deref(), &languages);
        let primary = languages.first().cloned();
        let languages = language::effective(options.language.as_deref(), &languages);
        let terms: Vec<_> = plan
            .vocabulary
            .iter()
            .map(|(term, _)| term.clone())
            .collect();
        let notes = bias::notes(&plan.vocabulary);
        let hint = |live| {
            let Plan { voice, .. } = &plan;
            bias::hint(&voice.provider, &voice.id, &terms, live, notes.as_deref())
        };
        let hint = hint(false);
        let keep = match plan.voice.provider.as_str() {
            // Whisper has no "always".
            "local-whisper" => local::keep(plan.setting("whisper_keep_alive_minutes"), 10)
                .or(Some(std::time::Duration::ZERO)),
            _ => local::keep(plan.setting("mlx_asr_keep_alive_minutes"), 10),
        };

        let active = Active::new(self, DictationPhase::Transcribing);
        let heard = self
            .speech
            .transcribe(&speech::Request {
                provider: &plan.voice.provider,
                model: &plan.voice.id,
                endpoint: plan.voice_endpoint.clone(),
                audio: &wav,
                language: languages.first().map(String::as_str),
                primary: primary.as_deref(),
                hint: hint.as_ref(),
                context: plan.context(&options),
                mode: match plan.setting("asr_transcript_mode") {
                    Some("verbatim") => "verbatim",
                    _ => "clean",
                },
                keep,
            })
            .await
            .map_err(fault)?;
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
