//! One dictation, as `transcription-pipeline.ts` does it: speech, the echo of the vocabulary, the
//! cleanup, the history. No row is written when the speech engine fails.

use crate::{Core, database};
use openstyle_db::{Error as DbError, NewHistory};
use openstyle_model::{CoreError, Dictation, DictationOptions, DictationPhase, DictationStatus};
use openstyle_providers::{
    bias, cleanup,
    http::{self, Endpoint, Error},
    language, local,
    prompts::Tones,
    speech, text,
};
use std::{collections::HashMap, time::Instant};

#[derive(Default)]
pub struct Phase(DictationPhase, Option<Instant>);

/// Sets the phase back, also after an error.
struct Active<'a>(&'a Core);

impl Active<'_> {
    fn set(&self, phase: DictationPhase) {
        *self.0.phase.lock().unwrap_or_else(|e| e.into_inner()) =
            Phase(phase, Some(Instant::now()));
    }
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.set(DictationPhase::Idle);
    }
}

/// All that a dictation reads from the database, so that a change during it has no effect.
struct Plan {
    settings: HashMap<String, String>,
    terms: Vec<String>,
    voice: openstyle_db::Model,
    voice_endpoint: Option<Endpoint>,
    llm: Option<cleanup::Model>,
}

impl Plan {
    fn setting(&self, key: &str) -> Option<&str> {
        self.settings.get(key).map(String::as_str)
    }
}

fn fault(error: Error) -> CoreError {
    match error {
        Error::Setup(text) => CoreError::Setup { text },
        other => CoreError::Transcription {
            text: other.to_string(),
        },
    }
}

impl Core {
    pub fn status(&self) -> DictationStatus {
        let phase = self.phase.lock().unwrap_or_else(|e| e.into_inner());
        DictationStatus {
            phase: phase.0,
            elapsed_ms: match (phase.0, phase.1) {
                (DictationPhase::Idle, _) | (_, None) => 0,
                (_, Some(since)) => since.elapsed().as_millis() as u64,
            },
        }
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
        let (settings, terms, voice, llm) = read().map_err(database)?;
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
        let llm = match llm.filter(|_| on) {
            Some(m) => Some(cleanup::Model {
                endpoint: self.endpoint(&m).map_err(database)?,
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
            terms,
            voice,
            voice_endpoint,
            llm,
        })
    }

    pub async fn dictate(
        &self,
        wav: Vec<u8>,
        options: DictationOptions,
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
        let languages = language::effective(options.language.as_deref(), &languages);
        let hint = bias::prompt(&plan.voice.provider, &plan.terms);
        let keep = match plan.voice.provider.as_str() {
            // Whisper has no "always".
            "local-whisper" => local::keep(plan.setting("whisper_keep_alive_minutes"), 10)
                .or(Some(std::time::Duration::ZERO)),
            _ => local::keep(plan.setting("mlx_asr_keep_alive_minutes"), 10),
        };

        let active = Active(self);
        active.set(DictationPhase::Transcribing);
        let heard = self
            .speech
            .transcribe(&speech::Request {
                provider: &plan.voice.provider,
                model: &plan.voice.id,
                endpoint: plan.voice_endpoint.clone(),
                audio: &wav,
                language: languages.first().map(String::as_str),
                prompt: hint.as_deref(),
                mode: match plan.setting("asr_transcript_mode") {
                    Some("verbatim") => "verbatim",
                    _ => "clean",
                },
                keep,
            })
            .await
            .map_err(fault)?;
        let raw = text::sanitize_transcript(&heard.text);
        let raw = text::strip_vocab_leak(&raw, &bias::sent_terms(hint.as_deref()));
        let mut result = Dictation {
            raw: String::new(),
            text: String::new(),
            voice_model: plan.voice.id.clone(),
            llm_model: None,
            audio_ms,
            duration_ms: start.elapsed().as_millis() as i64,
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
            let tone = |key: &str| plan.setting(key).unwrap_or("off").to_owned();
            let settings = cleanup::Settings {
                intensity: own("cleanup_intensity"),
                custom_prompt: own("cleanup_custom_prompt"),
                tones: Tones {
                    personal: tone("cleanup_personal_tone"),
                    work: tone("cleanup_work_tone"),
                    email: tone("cleanup_email_tone"),
                    overall: tone("cleanup_overall_tone"),
                },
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
        result.history_id = saved().unwrap_or_else(|e| {
            eprintln!("The history row was not saved: {e}");
            None
        });
        result.raw = raw;
        result.text = cleaned.text;
        result.llm_model = llm.map(|m| m.id);
        result.cleanup_fault = cleaned.fault;
        Ok(result)
    }
}
