//! Folders, tags, and what the person does with one meeting, for Swift.

use crate::{
    Core, OpenstyleCore, database,
    meetings::{row_event, run},
    transcripts::invalid,
};
use openstyle_meetings::tracks;
use openstyle_model::*;
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

/// A job ends in a moment after a cancel. After this time something is wrong.
const JOB: Duration = Duration::from_secs(30);

impl Core {
    /// First the sound and then the row: when something goes wrong in between, the meeting is still in the
    /// list, and no sound stays that nobody sees.
    async fn delete_meeting(self: Arc<Self>, id: String) -> Result<(), CoreError> {
        let recorded = || invalid("This meeting is recorded now. Stop the recording first.");
        let row = |core: &Self| core.db().meeting(&id).map_err(database);
        if row(&self)?.is_some_and(|r| r.state == openstyle_db::State::Recording) {
            return Err(recorded());
        }
        let began = Instant::now();
        // Its own place, so that nothing else starts in the meantime.
        let _slot = loop {
            self.jobs.cancel(&id);
            match self.slot(&id, MeetingJobKind::Delete) {
                Ok(slot) => break slot,
                Err(e) if self.jobs.is_free(&id) => return Err(e), // the app ends
                Err(e) if began.elapsed() > JOB => return Err(e),
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        };
        let Some(row) = row(&self)? else {
            return Ok(());
        };
        if let Some(own) = row.audio_dir.and_then(|f| self.meetings.own(&id, &f)) {
            let gone = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(own));
            let gone = gone.await.unwrap_or_else(|e| Err(std::io::Error::other(e)));
            gone.map_err(|e| {
                let text =
                    format!("The sound of this meeting could not be deleted ({e}). Try again.");
                invalid(&text)
            })?;
        }
        self.db().delete_meeting(&id).map_err(database)?;
        Ok(())
    }

    /// The fingerprints of the transcript as it is now, for the runs of each kind.
    fn fingerprints(&self, id: &str) -> Result<Vec<String>, CoreError> {
        let input = self.db().enhance_input(id).map_err(database)?;
        Ok(crate::enhance::fingerprints(&input))
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// By name.
    pub fn meeting_folders(&self) -> Result<Vec<MeetingFolder>, CoreError> {
        let all = self.0.db().folders().map_err(database)?;
        let one = |f: openstyle_db::library::Folder| MeetingFolder {
            id: f.id,
            name: f.name,
            description: f.description,
            color: f.color,
            parent: f.parent,
            folders: f.folders,
            meetings: f.meetings,
            first_at: f.first_at,
            last_at: f.last_at,
            duration_ms: f.duration_ms,
        };
        Ok(all.into_iter().map(one).collect())
    }

    /// Gives its id. `color`: a name that the database knows.
    pub fn add_meeting_folder(
        &self,
        name: String,
        description: Option<String>,
        color: Option<String>,
        parent: Option<String>,
    ) -> Result<String, CoreError> {
        let db = self.0.db();
        let id = db.add_folder(
            &name,
            description.as_deref(),
            color.as_deref(),
            parent.as_deref(),
        );
        id.map_err(database)
    }

    /// Its color stays as it is.
    pub fn rename_meeting_folder(&self, id: String, name: String) -> Result<(), CoreError> {
        self.0.db().rename_folder(&id, &name).map_err(database)
    }

    pub fn describe_meeting_folder(
        &self,
        id: String,
        text: Option<String>,
    ) -> Result<(), CoreError> {
        let db = self.0.db();
        db.describe_folder(&id, text.as_deref()).map_err(database)
    }

    /// Only after the person chose a color.
    pub fn color_meeting_folder(&self, id: String, color: Option<String>) -> Result<(), CoreError> {
        let db = self.0.db();
        db.color_folder(&id, color.as_deref()).map_err(database)
    }

    /// `None`: to the top.
    pub fn move_meeting_folder(&self, id: String, parent: Option<String>) -> Result<(), CoreError> {
        let db = self.0.db();
        db.move_folder(&id, parent.as_deref()).map_err(database)
    }

    /// Only an empty one.
    pub fn delete_meeting_folder(&self, id: String) -> Result<(), CoreError> {
        self.0.db().delete_folder(&id).map_err(database)
    }

    /// All of them or none. `None`: out of their folders.
    pub fn move_meetings(&self, ids: Vec<String>, folder: Option<String>) -> Result<(), CoreError> {
        let db = self.0.db();
        db.move_meetings(&ids, folder.as_deref()).map_err(database)
    }

    /// All tags, by name.
    pub fn meeting_tags(&self) -> Result<Vec<MeetingTag>, CoreError> {
        let all = self.0.db().tags().map_err(database)?;
        let one = |t: openstyle_db::library::Tag| MeetingTag {
            name: t.name,
            meetings: t.meetings,
        };
        Ok(all.into_iter().map(one).collect())
    }

    /// The whole list of one meeting. Gives it as it is stored: small letters, and no tag twice.
    pub fn set_meeting_tags(
        &self,
        id: String,
        tags: Vec<String>,
    ) -> Result<Vec<String>, CoreError> {
        self.0.db().set_tags(&id, &tags).map_err(database)
    }

    /// From now on no model writes over the title.
    pub fn rename_meeting(&self, id: String, title: String) -> Result<(), CoreError> {
        self.0.db().rename_meeting(&id, &title).map_err(database)
    }

    /// What the models should know about the meeting. Empty: nothing.
    pub fn set_meeting_context(&self, id: String, text: String) -> Result<(), CoreError> {
        self.0.db().set_context(&id, &text).map_err(database)
    }

    /// Links the meeting to an event, or to none. The title comes and goes with it, but one that the person
    /// typed stays.
    pub fn set_meeting_event(
        &self,
        id: String,
        event: Option<MeetingEvent>,
    ) -> Result<(), CoreError> {
        let event = event.map(row_event);
        self.0.db().set_event(&id, event.as_ref()).map_err(database)
    }

    /// With its sound, its text and all else. It cancels the work on it. Ask the person first.
    pub async fn delete_meeting(&self, id: String) -> Result<(), CoreError> {
        run(self.0.clone().delete_meeting(id)).await
    }

    /// The older summaries, the newest first.
    pub fn summary_versions(&self, id: String) -> Result<Vec<SummaryVersion>, CoreError> {
        let all = self.0.db().summary_versions(&id).map_err(database)?;
        let one = |v: openstyle_db::library::Version| SummaryVersion {
            id: v.id,
            markdown: v.markdown.unwrap_or_default(),
            model: v.model,
            created_at: v.created_at,
            replaced_at: v.replaced_at,
            partial: v.partial,
        };
        Ok(all.into_iter().map(one).collect())
    }

    /// `None`: the sound is deleted, or it belongs to another app.
    pub fn meeting_sound(&self, id: String) -> Result<Option<MeetingSound>, CoreError> {
        let row = self.0.db().meeting(&id).map_err(database)?;
        let folder = row.and_then(|r| r.audio_dir);
        let folder = folder.and_then(|f| self.0.meetings.own(&id, &f));
        let Some(folder) = folder else {
            return Ok(None);
        };
        // A track without sound is of no use for a player.
        let track = |name: &str| {
            let file = folder.join(name);
            let good = tracks::open(Path::new(&file)).is_ok_and(|s| s.ms() > 0);
            good.then(|| file.to_string_lossy().into_owned())
        };
        let sound = MeetingSound {
            microphone: track(tracks::MIC),
            others: track(tracks::SYSTEM),
        };
        let some = sound.microphone.is_some() || sound.others.is_some();
        Ok(some.then_some(sound))
    }

    /// The runs of the language models, the newest first.
    pub fn llm_runs(&self, meeting: String, most: u32) -> Result<Vec<LlmRun>, CoreError> {
        self.0.db().llm_runs(&meeting, most).map_err(database)
    }

    /// One run with all its steps.
    pub fn llm_run(&self, meeting: String, run: String) -> Result<Option<LlmRun>, CoreError> {
        self.0.db().llm_run(&meeting, &run).map_err(database)
    }

    /// `whole`: also the questions and the answers, which can be long.
    pub fn llm_calls(
        &self,
        meeting: String,
        which: LlmCalls,
        whole: bool,
        most: u32,
    ) -> Result<Vec<LlmCall>, CoreError> {
        let now = self.0.fingerprints(&meeting)?;
        let db = self.0.db();
        db.llm_calls(&meeting, &which, whole, most, &now)
            .map_err(database)
    }
}
