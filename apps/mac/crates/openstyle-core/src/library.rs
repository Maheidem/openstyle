//! Folders, tags, and what the person does with one meeting, for Swift.

use crate::{
    Core, OpenstyleCore, RT,
    ask::reader::In,
    database,
    meetings::{row_event, run},
    transcripts::{Slot, invalid},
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
        let slot = loop {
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
        // From here on it goes to its end, also when nobody waits any more: no half of a meeting stays. The end of
        // the app waits for its place.
        let whole = RT.spawn(async move { self.take_away(id, row, slot).await });
        match whole.await {
            Ok(done) => done,
            Err(e) => std::panic::resume_unwind(e.into_panic()),
        }
    }

    async fn take_away(
        &self,
        id: String,
        row: openstyle_db::Meeting,
        _slot: Slot,
    ) -> Result<(), CoreError> {
        if let Some(own) = self.meetings.to_delete(&id, row.audio_dir.as_deref())? {
            let gone = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(own));
            let gone = gone.await.unwrap_or_else(|e| Err(std::io::Error::other(e)));
            gone.map_err(|e| {
                let text =
                    format!("The sound of this meeting could not be deleted ({e}). Try again.");
                invalid(&text)
            })?;
        }
        let asked = self.threads_about(&In::Meeting(id.clone()))?;
        self.db().delete_meeting(&id).map_err(database)?;
        self.turns.drop_all(&asked);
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
        let asked = self.0.threads_about(&In::Folder(id.clone()))?;
        self.0.db().delete_folder(&id).map_err(database)?;
        self.0.turns.drop_all(&asked);
        Ok(())
    }

    /// All of them or none. `None`: out of their folders.
    pub fn move_meetings(&self, ids: Vec<String>, folder: Option<String>) -> Result<(), CoreError> {
        let told = {
            let db = self.0.db();
            db.move_meetings(&ids, folder.as_deref())
                .map_err(database)?;
            let has = |id: &String| matches!(db.summary_texts(id), Ok((json, text)) if json.is_some() || text.is_some());
            ids.iter().any(has)
        };
        if let Some(folder) = folder.filter(|_| told) {
            self.0.folder_changed(&folder);
        }
        Ok(())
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
        let tags = self.0.db().set_tags(&id, &tags).map_err(database)?;
        self.0.search.changed(&id);
        Ok(tags)
    }

    /// From now on no model writes over the title.
    pub fn rename_meeting(&self, id: String, title: String) -> Result<(), CoreError> {
        self.0.db().rename_meeting(&id, &title).map_err(database)?;
        self.0.search.changed(&id);
        Ok(())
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
        self.0
            .db()
            .set_event(&id, event.as_ref())
            .map_err(database)?;
        self.0.search.changed(&id); // the title can come from the event
        Ok(())
    }

    /// With its sound, its text and all else. It cancels the work on it. Ask the person first.
    pub async fn delete_meeting(&self, id: String) -> Result<(), CoreError> {
        run(self.0.clone().delete_meeting(id)).await
    }

    /// The older summaries, the newest first.
    pub fn summary_versions(&self, id: String) -> Result<Vec<SummaryVersion>, CoreError> {
        self.0.row(&id)?; // a meeting that is gone is no meeting without versions
        let all = self.0.db().summary_versions(&id).map_err(database)?;
        let one = |v: openstyle_db::library::Version| SummaryVersion {
            id: v.id,
            markdown: v.markdown.unwrap_or_default(),
            provider: v.provider,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RT, SecretStore};
    use std::thread;

    struct NoSecrets;
    impl SecretStore for NoSecrets {
        fn get(&self, _: String) -> Result<Option<String>, CoreError> {
            Ok(None)
        }
        fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
            Ok(())
        }
    }

    type Start = fn(&Arc<Core>) -> Result<(), CoreError>;
    const STARTS: [(&str, Start); 3] = [
        ("transcription", |c| c.start_transcription("a").map(|_| ())),
        ("retry", |c| c.start_retry("a").map(|_| ())),
        ("speakers", |c| {
            RT.block_on(c.clone().find_speakers("a".into())).map(|_| ())
        }),
    ];

    /// One meeting "a" that each of the three can work on.
    fn open(dir: &Path) -> Arc<Core> {
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let vec0 = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
        );
        let app = OpenstyleCore::new(
            text(dir),
            vec0.into(),
            Programs::default(),
            Arc::new(NoSecrets),
        );
        let core = app.unwrap().0.clone();
        let folder = dir.join("meetings/a");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("mic.wav"), "sound").unwrap();
        let sql = format!(
            "INSERT INTO meetings (id, status, audio_dir) VALUES ('a', 'transcribed', '{}');
             INSERT INTO meeting_segments (meeting_id, source, start_ms, end_ms, text, status)
               VALUES ('a', 'mic', 0, 1000, '', 'failed');",
            folder.display()
        );
        core.db().conn.execute_batch(&sql).unwrap();
        core
    }

    fn nothing_left(core: &Core, dir: &Path, what: &str) {
        assert!(!dir.join("meetings/a").exists(), "{what}");
        for (table, id) in [("meetings", "id"), ("meeting_segments", "meeting_id")] {
            let sql = format!("SELECT count(*) FROM {table} WHERE {id} = 'a'");
            let count: i64 = core.db().conn.query_row(&sql, [], |r| r.get(0)).unwrap();
            assert_eq!(count, 0, "{what}: {table}");
        }
    }

    /// A start stands between its first look at the meeting and its work, and a delete comes.
    #[test]
    fn a_delete_while_something_starts() {
        for (what, start) in STARTS {
            let dir = tempfile::tempdir().unwrap();
            let core = open(dir.path());
            // Nobody gets to the database, so the start stands still at its first question.
            let still = core.db();
            let (one, two) = (core.clone(), core.clone());
            let starts = thread::spawn(move || start(&one));
            let began = Instant::now();
            while core.jobs.is_free("a") {
                // Without its place, a delete could come between the question and the work.
                assert!(began.elapsed() < Duration::from_secs(5), "{what}: no place");
                thread::sleep(Duration::from_millis(2));
            }
            let deletes = thread::spawn(move || RT.block_on(two.delete_meeting("a".into())));
            drop(still);
            let _ = starts.join().unwrap(); // before the delete it works, after it it cannot
            deletes.join().unwrap().unwrap();
            assert!(core.jobs.is_free("a"), "{what}");
            nothing_left(&core, dir.path(), what);
        }
    }

    /// The delete has the place first. Nothing starts, then and later.
    #[test]
    fn a_start_while_a_meeting_is_deleted() {
        for (what, start) in STARTS {
            let dir = tempfile::tempdir().unwrap();
            let core = open(dir.path());
            let slot = core.slot("a", MeetingJobKind::Delete).ok().unwrap();
            let error = start(&core).unwrap_err().to_string();
            assert!(error.contains("is deleted now"), "{what}: {error}");
            drop(slot);
            RT.block_on(core.clone().delete_meeting("a".into()))
                .unwrap();
            let error = start(&core).unwrap_err().to_string();
            assert!(error.contains("not there any more"), "{what}: {error}");
            assert!(core.jobs.is_free("a"), "{what}");
            nothing_left(&core, dir.path(), what);
        }
    }
}
