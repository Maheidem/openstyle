use super::{
    Args, No,
    meetings::{kind, phase},
};
use crate::{Core, OpenstyleCore, setup::model_state};
use openstyle_model::ModelState;
use openstyle_providers::{
    data::{Card, DATA},
    js,
};
use serde_json::{Value, json};
use std::sync::Arc;

const LLM: &str = "local-mlx-llm";

/// What is wrong with a value of this type.
fn fault(entry: &Value, value: &str) -> Option<String> {
    let trimmed = js::trim(value);
    let digits = trimmed.strip_prefix('-').unwrap_or(trimmed);
    match entry["type"].as_str()? {
        "boolean" if !["true", "false"].contains(&value) => {
            Some(r#"Value must be "true" or "false""#.into())
        }
        "integer"
            if !trimmed.is_empty()
                && (digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit())) =>
        {
            Some("Value must be a whole number, or empty for the default".into())
        }
        "enum" => {
            let all = entry["values"].as_array()?;
            let all: Vec<&str> = all.iter().filter_map(Value::as_str).collect();
            let other = !all.contains(&value);
            other.then(|| format!("Value must be one of: {}", all.join(", ")))
        }
        "json" if !value.is_empty() && serde_json::from_str::<Value>(value).is_err() => {
            Some("Value must be valid JSON text".into())
        }
        _ => None,
    }
}

fn status(state: &ModelState) -> &'static str {
    match state {
        ModelState::Ready => "ready",
        ModelState::Downloading { .. } => "downloading",
        ModelState::Failed { .. } => "error",
        _ => "not_downloaded",
    }
}

/// Of a download. `None`: none runs.
fn progress(state: &ModelState) -> Option<(u64, u64, f64, u64)> {
    let ModelState::Downloading {
        done,
        total,
        bytes_per_second,
    } = *state
    else {
        return None;
    };
    let percent = match total {
        0 => 0.0,
        _ => (done as f64 / total as f64 * 100.0).min(100.0),
    };
    Some((done, total, percent, bytes_per_second))
}

impl Core {
    pub(super) fn list_settings(&self) -> Result<Value, No> {
        let stored = self.db().settings()?;
        let one = |entry: &Value| {
            let mut entry = entry.clone();
            let value = stored.get(entry["key"].as_str().unwrap_or_default());
            entry["value"] = json!(value);
            entry
        };
        Ok(openstyle_agents::settings().iter().map(one).collect())
    }

    pub(super) fn change_setting(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let (key, value) = (args.needed("key"), args.needed("value"));
        let entry = openstyle_agents::settings()
            .iter()
            .find(|e| e["key"] == key);
        let Some(entry) = entry else {
            let text = format!(
                "Unknown or protected setting: {key}. Call list_settings for the keys you can change."
            );
            return Err(No(text));
        };
        if let Some(fault) = fault(entry, value) {
            return Err(No(format!("Invalid value for {key}: {fault}")));
        }
        OpenstyleCore(self.clone()).set_setting(key.into(), Some(value.into()))?;
        Ok(json!({ "key": key, "value": value }))
    }

    /// The Electron app keeps these four outside of the database. This app does not have them yet.
    pub(super) fn app_settings(&self, args: &Args, change: bool) -> Result<Value, No> {
        if change && args.0.as_object().is_none_or(|a| a.is_empty()) {
            let text =
                "Give at least one of pill_position, auto_update, update_channel, launch_at_login.";
            return Err(No(text.into()));
        }
        let text = "This version of Openstyle does not have these settings: pill_position, auto_update, update_channel and launch_at_login.";
        Err(No(text.into()))
    }

    fn own_llm(&self, id: &str) -> Option<Value> {
        let model = DATA.llm_models.iter().find(|m| m.id == id)?;
        let state = model_state(&self.models, LLM, id);
        let mut out = json!({
            "model": id,
            "hfId": model.hf_id,
            "displayName": model.card.name,
            "sizeBytes": model.card.size,
            "contextTokens": model.context_tokens,
            "maxOutputTokens": model.max_output_tokens,
            "recommended": id == self.models.programs().recommended_llm(),
            "status": status(&state),
        });
        if let Some((done, total, percent, speed)) = progress(&state) {
            out["downloadProgress"] = json!({ "bytesDownloaded": done, "bytesTotal": total, "percent": percent, "speedBps": speed });
        }
        if let ModelState::Failed { text } = state {
            out["error"] = text.into();
        }
        Some(out)
    }

    pub(super) fn list_models(&self) -> Result<Value, No> {
        let db = self.db();
        let configured = db.agent_models()?;
        let tasks = db.setting("llm_task_assignments")?;
        drop(db);
        let tasks = tasks.filter(|t| !t.is_empty());
        let tasks = tasks.map(|t| serde_json::from_str(&t).unwrap_or(Value::String(t)));
        let can = self.models.programs().runs_mlx();
        let models = DATA.llm_models.iter().filter_map(|m| self.own_llm(&m.id));
        Ok(json!({
            "configured": configured,
            "builtin": {
                "platformSupported": true,
                "blockedReason": (!can).then_some("This build of Openstyle has no program for the built-in models."),
                "models": models.collect::<Vec<_>>(),
            },
            "task_assignments": tasks,
        }))
    }

    pub(super) fn start_download(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = args.needed("model_id");
        let Some(model) = self.own_llm(id) else {
            return Err(No::bad(format!("Unknown MLX LLM model: {id}")));
        };
        let message = match model["status"].as_str() {
            Some("ready") => "Model already downloaded",
            Some("downloading") => "Download already in progress",
            _ => {
                OpenstyleCore(self.clone()).download_model(LLM.into(), id.into())?;
                "Download started"
            }
        };
        Ok(json!({ "ok": true, "message": message }))
    }

    pub(super) fn get_download_status(&self, args: &Args) -> Result<Value, No> {
        let id = args.needed("model_id");
        let unknown = || {
            No(format!(
                "Unknown built-in model: {id}. Call list_models for the ids."
            ))
        };
        self.own_llm(id).ok_or_else(unknown)
    }

    pub(super) fn list_jobs(&self) -> Result<Value, No> {
        let mut meetings = vec![];
        for (id, job) in self.jobs.shown() {
            let row = self.db().meeting(&id)?;
            let title = row.and_then(|m| m.title);
            let title = title.as_deref().map(js::trim).filter(|t| !t.is_empty());
            meetings.push(json!({
                "meeting_id": id, "title": title, "kind": kind(job.kind),
                "phase": phase(&job), "done": job.done, "total": job.total, "waits": job.waits,
            }));
        }
        let one = |(kind, provider, id, card): (&str, &str, &String, &Card)| {
            let state = model_state(&self.models, provider, id);
            // An old model is only for those who have it.
            if card.legacy && state != ModelState::Ready {
                return None;
            }
            let download = progress(&state).map(|(done, total, percent, _)| {
                json!({ "bytes_done": done, "bytes_total": total, "percent": percent })
            });
            Some(json!({
                "type": kind, "model": id, "display_name": card.name, "status": status(&state),
                "size_bytes": card.size, "download": download,
            }))
        };
        let voices = DATA
            .asr_models
            .iter()
            .map(|m| ("voice", "local-mlx", &m.id, &m.card));
        let llms = DATA.llm_models.iter().map(|m| ("llm", LLM, &m.id, &m.card));
        let finds = DATA.embed_models.iter();
        let finds = finds.map(|m| ("embedding", "local-mlx-embed", &m.id, &m.card));
        let models: Vec<Value> = voices.chain(llms).chain(finds).filter_map(one).collect();
        Ok(json!({ "meetings": meetings, "models": models }))
    }
}
