use super::{Args, No, folders::within, page, page_of};
use crate::{Core, OpenstyleCore};
use openstyle_db::enhance::Summary;
use openstyle_meetings::{
    repair,
    tracks::{self, now_ms},
};
use openstyle_model::{MeetingEvent, MeetingGuest, MeetingJob, MeetingJobKind, MeetingStep};
use openstyle_providers::js;
use serde_json::{Map, Value, json};
use std::{path::Path, sync::Arc};

/// The columns of a meeting that an agent sees, in the order of the old tool.
const COLUMNS: [&str; 17] = [
    "id",
    "folder_id",
    "title",
    "title_source",
    "started_at",
    "ended_at",
    "duration_ms",
    "status",
    "display_status",
    "transcript_source",
    "language",
    "error",
    "created_at",
    "stt_provider",
    "stt_model",
    "audio_dir",
    "context",
];

fn no_meeting() -> No {
    No::found("Not found")
}

pub(super) fn kind(kind: MeetingJobKind) -> &'static str {
    match kind {
        MeetingJobKind::Transcribe => "transcribe",
        MeetingJobKind::Retry => "retry-failed",
        MeetingJobKind::Speakers => "diarize",
        MeetingJobKind::Enhance => "enhance",
        MeetingJobKind::Summarize => "summarize",
        MeetingJobKind::Title => "title",
        MeetingJobKind::Delete => "delete",
    }
}

/// What it does now, with the words of the Electron app. `None`: it hears the sound.
pub(super) fn phase(job: &MeetingJob) -> Option<&'static str> {
    if job.finds_speakers {
        return Some("diarizing");
    }
    Some(match job.step? {
        MeetingStep::Preparing => "preparing",
        MeetingStep::Correcting => "reading",
        MeetingStep::Speakers => "speakers",
        MeetingStep::Summarizing => "summarizing",
        MeetingStep::Saving => "saving",
        MeetingStep::Tags => "tags",
        MeetingStep::Title => "title",
    })
}

/// What the clocks of a recording say about its two tracks.
fn track(folder: Option<&Path>) -> (Option<f64>, Value) {
    let journal = folder.and_then(tracks::journal);
    let Some(journal) = journal else {
        return (None, Value::Null);
    };
    let (warning, found) = repair::state(&journal);
    let found = found.map(|(m, repaired)| {
        json!({ "fromRate": m.from_rate, "toRate": m.to_rate, "repaired": repaired })
    });
    (warning, found.unwrap_or_default())
}

impl Core {
    fn app(self: &Arc<Self>) -> OpenstyleCore {
        OpenstyleCore(self.clone())
    }

    /// A job writes the same rows. `None`: no such meeting.
    fn without_job(&self, id: &str) -> Result<(), No> {
        if self.jobs.is_free(id) {
            return Ok(());
        }
        let text = "A job runs on this meeting. Wait until it ends (list_jobs), or stop it with cancel_meeting_job.";
        Err(No::conflict(text))
    }

    /// The meeting is there, and nothing works on it.
    fn to_change(&self, args: &Args, gone: &str) -> Result<String, No> {
        let id = args.needed("meeting_id");
        self.without_job(id)?;
        match self.db().has_meeting(id)? {
            true => Ok(id.into()),
            false => Err(No::found(gone)),
        }
    }

    pub(super) fn list_meetings(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let all = self.all_folders()?;
        let (given, cut) = (all.given(args)?, args.cut());
        let (rows, total) = self.db().agent_meetings(within(&given), cut)?;
        let one = |mut row: Value| -> Result<Value, No> {
            let id = row["id"].as_str().unwrap_or_default().to_owned();
            row["folder_path"] = json!(all.path(row["folder_id"].as_str()));
            row["tags"] = json!(self.db().meeting_tags(&id)?);
            row["job"] = json!(self.app().meeting_job(id).map(|j| kind(j.kind)));
            Ok(row)
        };
        let rows = rows.into_iter().map(one).collect::<Result<_, _>>()?;
        Ok(page(cut, (rows, total)))
    }

    pub(super) fn get_meeting(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = args.needed("meeting_id");
        let db = self.db();
        let mut row = db.agent_meeting(id)?.ok_or_else(no_meeting)?;
        let meeting = db.meeting(id)?.ok_or_else(no_meeting)?;
        let status = row["status"].as_str().unwrap_or_default().to_owned();
        let half = status == "summarized" && meeting.partial;
        row["display_status"] = match meeting.enhanced && (status == "transcribed" || half) {
            true => "enhanced".into(),
            false => status.as_str().into(),
        };
        let mut out = Map::new();
        for key in COLUMNS {
            out.insert(key.into(), row[key].take());
        }
        let keeps = row["retention_exempt"] == 1;
        out.insert("retention_exempt".into(), keeps.into());
        out.insert("speaker_names_lost".into(), json!(db.lost_names(id)?));
        out.insert("tags".into(), json!(db.meeting_tags(id)?));
        let event = meeting.event.map(|e| {
            let guests: Value = serde_json::from_str(&e.attendees).unwrap_or(json!([]));
            json!({
                "id": e.id, "title": e.title, "start": e.start, "end": e.end, "url": e.url,
                "attendees": guests,
            })
        });
        out.insert("calendar".into(), json!(event));
        let summary = db.agent_summary(id)?;
        let counts = db.agent_segments(id)?;
        drop(db);
        let job = self.app().meeting_job(id.into());
        let job = job.map(|j| {
            json!({ "kind": kind(j.kind), "phase": phase(&j), "done": j.done, "total": j.total, "failed": j.failed, "waits": j.waits })
        });
        out.insert("job".into(), json!(job));
        let folder = out["audio_dir"].as_str();
        let folder = folder.and_then(|f| self.meetings.own(id, f));
        let (warning, repair) = track(folder.as_deref().filter(|_| status != "recording"));
        out.insert("track_ratio_warning".into(), json!(warning));
        out.insert("track_repair".into(), repair);
        out.insert("summary".into(), json!(summary));
        let path = self.all_folders()?.path(out["folder_id"].as_str());
        out.insert("folder_path".into(), json!(path));
        let (total, failed) = counts;
        let counts = json!({ "total": total, "failed": failed });
        out.insert("stored_asr_segments".into(), counts);
        Ok(out.into())
    }

    pub(super) fn update_meeting(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = self.to_change(args, "Not found")?;
        let title = args.line("title")?;
        let line = |key: &str| args.nullable(key).map(|t| t.map(js::trim));
        let (language, context) = (line("language"), line("context"));
        if title.is_none() && language.is_none() && context.is_none() {
            return Err(No::bad("Give a title, language or context"));
        }
        if language.flatten().is_some_and(|l| js::len(l) < 2) {
            return Err(No::bad("This is not a language"));
        }
        let mut out = json!({ "ok": true });
        let app = self.app();
        if let Some(title) = title {
            app.rename_meeting(id.clone(), title.into())?;
            out["title"] = title.into();
        }
        if let Some(language) = language {
            app.set_meeting_language(id.clone(), language.map(Into::into))?;
            out["language"] = json!(language);
        }
        if let Some(context) = context {
            app.set_meeting_context(id, context.unwrap_or_default().into())?;
            out["context"] = json!(context);
        }
        Ok(out)
    }

    pub(super) fn set_calendar_link(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = self.to_change(args, "Not found")?;
        let event = args.0["event"].as_object().map(|e| {
            let text = |key: &str| e[key].as_str().unwrap_or_default().to_owned();
            let guests = e["attendees"].as_array().into_iter().flatten();
            let guest = |g: &Value| MeetingGuest {
                name: g["name"].as_str().unwrap_or_default().into(),
                email: g["email"].as_str().unwrap_or_default().into(),
                is_organizer: g["isOrganizer"] == true,
            };
            MeetingEvent {
                id: text("id"),
                title: text("title"),
                start: e["start"].as_i64().unwrap_or_default(),
                end: e["end"].as_i64().unwrap_or_default(),
                url: e["url"].as_str().map(Into::into),
                guests: guests.map(guest).collect(),
            }
        });
        self.app().set_meeting_event(id.clone(), event)?;
        let title = self.db().meeting(&id)?.and_then(|m| m.title);
        Ok(json!({ "ok": true, "title": title }))
    }

    pub(super) fn set_attendees(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = self.to_change(args, "Not found")?;
        let mut all = vec![];
        for one in args.0["attendees"].as_array().into_iter().flatten() {
            let text = |key: &str| js::trim(one[key].as_str().unwrap_or_default()).to_owned();
            if text("name").is_empty() {
                return Err(No::bad("An attendee needs a name"));
            }
            all.push(json!({ "name": text("name"), "email": text("email"), "isOrganizer": false }));
        }
        let all = Value::from(all);
        let some = (all != json!([])).then(|| all.to_string());
        self.db().set_guests(&id, some.as_deref())?;
        self.search.changed(&id);
        Ok(json!({ "ok": true, "attendees": all }))
    }

    pub(super) fn list_tags(&self, args: &Args) -> Result<Value, No> {
        let all = self.db().tags()?.into_iter();
        let all = all.map(|t| json!({ "name": t.name, "meeting_count": t.meetings }));
        Ok(page_of(args.cut(), all.collect()))
    }

    pub(super) fn set_meeting_tags(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = self.to_change(args, "Meeting not found")?;
        let tags = args.0["tags"].as_array().into_iter().flatten();
        let tags = tags.filter_map(|t| t.as_str().map(Into::into)).collect();
        Ok(json!({ "tags": self.app().set_meeting_tags(id, tags)? }))
    }

    pub(super) fn move_meetings(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let all = self.all_folders()?;
        let folder = match (args.nullable("folder_id"), args.text("path")) {
            (Some(_), Some(_)) => return Err(No("Give folder_id or path, not both.".into())),
            (None, None) => {
                return Err(No("Give folder_id or path. folder_id: null moves the meetings out of all folders.".into()));
            }
            (Some(id), None) => id.map(Into::into),
            (None, Some(path)) => Some(all.id_at(path)?),
        };
        let mut ids: Vec<String> = vec![];
        for id in args.0["meeting_ids"].as_array().into_iter().flatten() {
            let id = id.as_str().unwrap_or_default();
            self.without_job(id)?;
            if !ids.iter().any(|i| i == id) {
                ids.push(id.into());
            }
        }
        let path = all.path(folder.as_deref());
        if folder.is_some() && path.is_none() {
            return Err(super::folders::no_folder());
        }
        for id in &ids {
            if !self.db().has_meeting(id)? {
                return Err(No::found("Meeting not found"));
            }
        }
        self.app().move_meetings(ids.clone(), folder.clone())?;
        Ok(json!({ "meeting_ids": ids, "folder_id": folder, "ok": true, "folder_path": path }))
    }

    /// It also stops a job on the meeting.
    pub(super) async fn remove_meeting(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = args.needed("meeting_id");
        if !self.db().has_meeting(id)? {
            return Err(no_meeting());
        }
        self.app().delete_meeting(id.into()).await?;
        Ok(json!({ "ok": true }))
    }

    /// This app has no text while it records.
    pub(super) fn get_live_transcript(&self) -> Result<Value, No> {
        let text = "This version of Openstyle has no live transcript. Read the meeting with get_transcript after the recording.";
        Err(No(text.into()))
    }

    pub(super) fn get_transcript(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = args.needed("meeting_id");
        let row = self.db().meeting(id)?.ok_or_else(no_meeting)?;
        let folder = row.audio_dir.and_then(|f| self.meetings.own(id, &f));
        let all = self.merged(id, folder.as_deref())?;
        let offset = args.number("offset").unwrap_or(0).max(0) as usize;
        let limit = args.number("limit").unwrap_or(200) as usize;
        let end = (offset + limit).min(all.len());
        let some: Vec<_> = all.iter().skip(offset).take(limit).collect();
        let db = self.db();
        let (speakers, unknown, changed) = db.agent_speakers(id)?;
        Ok(json!({
            "total": all.len(),
            "offset": offset,
            "limit": limit,
            "next_offset": (end < all.len()).then_some(end),
            "segments": some,
            "speakers": { "speakers": speakers, "unlabeledCount": unknown, "latestSpeakerUpdate": changed },
        }))
    }

    pub(super) fn set_enhanced_segments(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = self.to_change(args, "Not found")?;
        let all = args.0["segments"].as_array().into_iter().flatten();
        let all: Vec<(&str, Option<&str>)> = all
            .map(|s| {
                let text = s["enhanced_text"].as_str().map(js::trim);
                let id = s["id"].as_str().unwrap_or_default();
                (id, text.filter(|t| !t.is_empty()))
            })
            .collect();
        if let Some(other) = self.db().set_enhanced_texts(&id, &all)? {
            return Err(No::bad(format!("Segment {other} is not in this meeting")));
        }
        let row = self.db().meeting(&id)?.ok_or_else(no_meeting)?;
        self.search.changed(&id);
        let folder = row.audio_dir.and_then(|f| self.meetings.own(&id, &f));
        if let Some(folder) = &folder {
            self.write_markdown(&id, folder);
        }
        let file = folder.map(|f| f.join("transcript-enhanced.md"));
        Ok(json!({ "ok": true, "updated": all.len(), "markdown_path": file }))
    }

    pub(super) fn update_speaker(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = self.to_change(args, "Not found")?;
        let (name, into) = (args.nullable("display_name"), args.nullable("merged_into"));
        if name.is_none() && into.is_none() {
            return Err(No::bad("Give display_name or merged_into"));
        }
        let (app, label) = (self.app(), args.needed("label"));
        let known = |label: &str, no: &str| -> Result<(), No> {
            let (all, ..) = self.db().agent_speakers(&id)?;
            match all.iter().any(|s| s["label"] == label) {
                true => Ok(()),
                false => Err(No::found(no)),
            }
        };
        known(label, "Unknown speaker label")?;
        if let Some(Some(into)) = into {
            known(into, "Unknown merge target")?;
        }
        if let Some(into) = into {
            app.merge_speaker(id.clone(), label.into(), into.map(Into::into))?;
        }
        if let Some(name) = name {
            app.name_speaker(id.clone(), label.into(), name.map(Into::into))?;
        }
        Ok(json!({ "ok": true }))
    }

    pub(super) fn get_summary_versions(&self, args: &Args) -> Result<Value, No> {
        let id = args.needed("meeting_id");
        if !self.db().has_meeting(id)? {
            return Err(no_meeting());
        }
        Ok(json!({ "items": self.db().agent_versions(id)? }))
    }

    pub(super) fn set_summary(self: &Arc<Self>, args: &Args, agent: &str) -> Result<Value, No> {
        let id = self.to_change(args, "Not found")?;
        let row = self.db().meeting(&id)?.ok_or_else(no_meeting)?;
        if row.state == openstyle_db::State::Recording {
            return Err(No::conflict("The meeting is still recording"));
        }
        let markdown = args.line("markdown")?.unwrap_or_default();
        let at = now_ms();
        let agent = js::first(js::trim(agent), 200);
        let new = Summary {
            markdown: markdown.into(),
            json: args.0["summary_json"].to_string(),
            provider: Some("agent".into()),
            model: Some(agent.into()),
            created_at: at,
            ..Summary::default()
        };
        self.db().save_summary(&id, None, &new, &[])?;
        self.search.changed(&id);
        if let Some(folder) = row.folder {
            self.folder_changed(&folder);
        }
        Ok(json!({ "ok": true, "created_at": at }))
    }

    pub(super) async fn start_meeting_job(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = args.needed("meeting_id").to_owned();
        if !self.db().has_meeting(&id)? {
            return Err(no_meeting());
        }
        self.without_job(&id)?;
        let app = self.app();
        // Why a job cannot start is no fault of the input.
        let no = |e| match e {
            openstyle_model::CoreError::Invalid { text }
            | openstyle_model::CoreError::Setup { text } => No::conflict(text),
            e => e.into(),
        };
        match args.needed("kind") {
            "enhance" => app.enhance_meeting(id.clone()).map_err(no)?,
            "summarize" => app.summarize_meeting(id.clone()).map_err(no)?,
            "transcribe" => app.transcribe_meeting(id.clone()).map_err(no)?,
            "retry_failed" => {
                let count = app.retry_failed(id).map_err(no)?;
                return Ok(json!({ "ok": true, "retried": count }));
            }
            _ => {
                let saved = app.identify_speakers(id.clone()).await.map_err(no)?;
                return Ok(json!({ "ok": saved, "id": id }));
            }
        }
        Ok(json!({ "ok": true, "id": id }))
    }

    pub(super) fn cancel_job(self: &Arc<Self>, args: &Args) -> Result<Value, No> {
        let id = args.needed("meeting_id");
        if !self.db().has_meeting(id)? {
            return Err(no_meeting());
        }
        match self.app().cancel_meeting_job(id.into()) {
            true => Ok(json!({ "ok": true, "id": id })),
            false => Err(No::conflict("No transcription job is running")),
        }
    }
}
