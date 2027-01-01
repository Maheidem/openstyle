//! The same work on many meetings, one after the other (`batch-queue.ts`). It is only in memory.

use crate::{Core, OpenstyleCore, RT, database, enhance::Title, transcripts::Job};
use openstyle_db::{State, library::Stage};
use openstyle_model::*;
use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, MutexGuard},
    time::Duration,
};

/// How often the batch looks for the end of a job.
const LOOK: Duration = Duration::from_millis(50);

struct Item {
    id: String,
    work: MeetingWork,
    /// A folder leaves out what is done. What the person chose runs again.
    if_needed: bool,
}

struct Current {
    id: String,
    work: MeetingWork,
    /// What the batch started. `None`: nothing yet. Another job of the same meeting is not ours.
    job: Option<Arc<Job>>,
}

/// The work on one meeting that the batch started.
struct Started {
    job: Arc<Job>,
    /// `None`: a transcription has no run.
    run: Option<String>,
    /// The title is cancelled when nobody holds this.
    _title: Option<Title>,
}

#[derive(Default)]
pub struct Batch {
    number: u32,
    total: u32,
    done: u32,
    cancelled: u32,
    skipped: Vec<BatchSkipped>,
    failed: Vec<BatchFailed>,
    waiting: VecDeque<Item>,
    current: Option<Current>,
    /// The person cancelled while the current one waited or ran.
    stop: bool,
    runs: bool,
}

enum End {
    Done,
    Cancelled,
    Skipped(BatchSkip),
    Failed(String),
}

impl Batch {
    fn add(&mut self, ids: Vec<String>, work: MeetingWork, if_needed: bool) {
        if self.current.is_none() && self.waiting.is_empty() {
            *self = Self {
                number: self.number + 1,
                runs: self.runs,
                ..Self::default()
            };
        }
        let mut seen = HashSet::new();
        for id in ids {
            let now = self.current.as_ref();
            let there = now.is_some_and(|c| c.id == id && c.work == work)
                || self.waiting.iter().any(|i| i.id == id && i.work == work);
            if seen.insert(id.clone()) && !there {
                self.total += 1;
                self.waiting.push_back(Item {
                    id,
                    work,
                    if_needed,
                });
            }
        }
    }

    /// The person cancels. Only the work that the batch started ends.
    fn cancel(&mut self) {
        self.leave();
        let current = self.current.as_ref();
        if let Some((job, work)) = current.and_then(|c| Some((c.job.as_ref()?, c.work))) {
            match work {
                // Enhance after it is not work of the batch.
                MeetingWork::Transcribe => job.cancel_transcription(),
                _ => job.cancel(),
            }
        }
    }

    /// The work on the current meeting began. A cancel can have come just before.
    fn began(&mut self, job: &Arc<Job>) {
        if let Some(current) = &mut self.current {
            current.job = Some(job.clone());
        }
        if self.stop {
            self.cancel();
        }
    }

    /// Nothing new starts.
    pub fn leave(&mut self) {
        self.cancelled += self.waiting.len() as u32;
        self.waiting.clear();
        self.stop = self.current.is_some();
    }

    fn ended(&mut self, end: End) {
        match end {
            End::Done => self.done += 1,
            End::Cancelled => self.cancelled += 1,
            End::Skipped(reason) => match self.skipped.iter_mut().find(|s| s.reason == reason) {
                Some(s) => s.meetings += 1,
                None => self.skipped.push(BatchSkipped {
                    reason,
                    meetings: 1,
                }),
            },
            End::Failed(kind) => match self.failed.iter_mut().find(|f| f.kind == kind) {
                Some(f) => f.meetings += 1,
                None => self.failed.push(BatchFailed { kind, meetings: 1 }),
            },
        }
    }

    fn shown(&self) -> MeetingBatch {
        let current = self.current.as_ref().map(|c| (c.id.clone(), c.work));
        let (current, work) = current.unzip();
        MeetingBatch {
            number: self.number,
            active: self.current.is_some() || !self.waiting.is_empty(),
            total: self.total,
            done: self.done,
            cancelled: self.cancelled,
            skipped: self.skipped.clone(),
            failed: self.failed.clone(),
            current,
            work: work.or(self.waiting.front().map(|i| i.work)),
            waiting: self.waiting.iter().map(|i| i.id.clone()).collect(),
        }
    }
}

fn stage(work: MeetingWork) -> Stage {
    match work {
        MeetingWork::Transcribe => Stage::Transcribe,
        MeetingWork::Enhance => Stage::Enhance,
        MeetingWork::Summarize => Stage::Summarize,
        MeetingWork::Title => Stage::Title,
    }
}

impl Core {
    pub(crate) fn batch(&self) -> MutexGuard<'_, Batch> {
        self.batch.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn has_model(&self) -> Result<bool, CoreError> {
        Ok(self.db().default_model("llm").map_err(database)?.is_some())
    }

    /// Why this work cannot start now.
    fn blocks(&self, id: &str, work: MeetingWork) -> Result<Option<BatchSkip>, CoreError> {
        use MeetingWork::{Title, Transcribe};
        let ready = self.db().ready(id).map_err(database)?;
        let Some(ready) = ready else {
            return Ok(Some(BatchSkip::Gone));
        };
        let busy = [State::Recording, State::Transcribing].contains(&ready.state);
        if busy || !self.jobs.is_free(id) {
            return Ok(Some(BatchSkip::Busy));
        }
        let written = [State::Transcribed, State::Summarized].contains(&ready.state);
        Ok(match work {
            Transcribe => (!ready.sound).then_some(BatchSkip::NoSound),
            Title if !ready.summary => Some(BatchSkip::NoSummary),
            Title => (!self.has_model()?).then_some(BatchSkip::NoModel),
            _ if !written || !ready.text => Some(BatchSkip::NoTranscript),
            _ => (!self.has_model()?).then_some(BatchSkip::NoModel),
        })
    }

    async fn free(&self, id: &str) {
        while !self.jobs.is_free(id) {
            tokio::time::sleep(LOOK).await;
        }
    }

    async fn one(self: &Arc<Self>, item: &Item) -> Result<End, CoreError> {
        let (id, work) = (&*item.id, item.work);
        if work == MeetingWork::Transcribe {
            // One that the person started on its page.
            while let Some(other) = self.jobs.transcribes().filter(|_| !self.batch().stop) {
                tokio::select! {
                    () = self.free(&other) => {}
                    () = tokio::time::sleep(LOOK) => {}
                }
            }
        }
        if self.batch().stop {
            return Ok(End::Cancelled);
        }
        if item.if_needed && !self.db().needs(id, stage(work)).map_err(database)? {
            // "Not needed" would say that it has a title.
            let none =
                work == MeetingWork::Title && self.blocks(id, work)? == Some(BatchSkip::NoSummary);
            return Ok(End::Skipped(match none {
                true => BatchSkip::NoSummary,
                false => BatchSkip::NotNeeded,
            }));
        }
        if let Some(reason) = self.blocks(id, work)? {
            return Ok(End::Skipped(reason));
        }
        let started = match work {
            MeetingWork::Transcribe => self.start_transcription(id).map(|job| (job, None, None)),
            MeetingWork::Title => self
                .clone()
                .start_title(id.into(), false)
                .map(|(s, title)| (s.job, Some(s.run), Some(title))),
            _ => self
                .start_run(id, work == MeetingWork::Enhance, "button", None)
                .map(|s| (s.job, Some(s.run), None)),
        };
        let Ok((job, run, _title)) = started else {
            return Ok(End::Skipped(BatchSkip::Refused));
        };
        let started = Started { job, run, _title };
        self.batch().began(&started.job);
        // A transcription ends before its job when Enhance goes on in it.
        while started.job.heard().is_none() && self.jobs.runs(id, &started.job) {
            tokio::time::sleep(LOOK).await;
        }
        self.how_it_ended(id, work, &started)
    }

    /// The end of a job is not the end of the work: a run can fail and still leave its place.
    fn how_it_ended(
        &self,
        id: &str,
        work: MeetingWork,
        started: &Started,
    ) -> Result<End, CoreError> {
        let job = &started.job;
        let db = self.db();
        let failed = |kind: Option<String>, text: &str| End::Failed(kind.unwrap_or(text.into()));
        let Some(run) = &started.run else {
            // The app ends, or a fault took the job away before its end.
            if job.heard().unwrap_or(job.cancelled()) {
                return Ok(End::Cancelled);
            }
            if !db.needs(id, stage(work)).map_err(database)? {
                return Ok(End::Done);
            }
            let row = db.meeting(id).map_err(database)?;
            let states = [State::Transcribed, State::Summarized];
            let partly = row.is_some_and(|r| states.contains(&r.state));
            return Ok(failed(
                None,
                if partly { "partly_done" } else { "run_failed" },
            ));
        };
        let Some((status, fault)) = db.run_end(run).map_err(database)? else {
            return Ok(End::Cancelled); // the meeting is deleted, and its runs with it
        };
        Ok(match &*status {
            "succeeded" => End::Done,
            "cancelled" => End::Cancelled,
            "partial" => failed(fault, "partly_done"),
            _ => failed(fault, "run_failed"),
        })
    }

    fn start_batch(
        self: &Arc<Self>,
        work: MeetingWork,
        of: BatchOf,
    ) -> Result<MeetingBatch, CoreError> {
        let (ids, if_needed) = match of {
            BatchOf::Folder { id } => {
                let db = self.db();
                (db.needing(&id, stage(work)).map_err(database)?, true)
            }
            // A title is only for a meeting without one, also when the person chose it.
            BatchOf::Meetings { ids } => (ids, work == MeetingWork::Title),
        };
        // The end of the app waits for it. Without a place, the app ends.
        let hold = self.meetings.hold()?;
        let mut batch = self.batch();
        batch.add(ids, work, if_needed);
        if !batch.runs && !batch.waiting.is_empty() {
            batch.runs = true;
            let core = self.clone();
            RT.spawn(async move {
                let _hold = hold;
                loop {
                    let item = {
                        let mut batch = core.batch();
                        batch.stop = false;
                        let Some(item) = batch.waiting.pop_front() else {
                            // Under the same lock as `add`, so that nothing waits for ever.
                            batch.runs = false;
                            return;
                        };
                        batch.current = Some(Current {
                            id: item.id.clone(),
                            work: item.work,
                            job: None,
                        });
                        item
                    };
                    let end = core.one(&item).await.unwrap_or_else(|e| {
                        eprintln!("A batch left out one meeting: {e}");
                        End::Skipped(BatchSkip::Refused)
                    });
                    let mut batch = core.batch();
                    batch.ended(end);
                    batch.current = None;
                }
            });
        }
        Ok(batch.shown())
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// What is left to do in a folder, and in the folders in it.
    pub fn folder_work(&self, folder: String) -> Result<Vec<FolderWork>, CoreError> {
        let model = self.0.has_model()?;
        let works = [
            MeetingWork::Transcribe,
            MeetingWork::Enhance,
            MeetingWork::Summarize,
            MeetingWork::Title,
        ];
        let one = |work| {
            let count = self.0.db().count_needing(&folder, stage(work));
            let (all, silent) = count.map_err(database)?;
            let blocked = match work {
                MeetingWork::Transcribe => silent,
                _ if model => 0,
                _ => all,
            };
            Ok(FolderWork {
                work,
                ready: all - blocked,
                blocked,
            })
        };
        works.into_iter().map(one).collect()
    }

    /// Starts the work on many meetings, or adds them to the work that runs. Nobody gets the same work twice.
    pub fn start_meeting_batch(
        &self,
        work: MeetingWork,
        of: BatchOf,
    ) -> Result<MeetingBatch, CoreError> {
        self.0.start_batch(work, of)
    }

    /// Those that wait stay as they are, and the work on the current one is cancelled.
    pub fn cancel_meeting_batch(&self) -> MeetingBatch {
        let mut batch = self.0.batch();
        batch.cancel();
        batch.shown()
    }

    pub fn meeting_batch(&self) -> MeetingBatch {
        self.0.batch().shown()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_work(work: MeetingWork, job: Option<&Arc<Job>>) -> Batch {
        Batch {
            current: Some(Current {
                id: "a".into(),
                work,
                job: job.cloned(),
            }),
            ..Batch::default()
        }
    }

    /// The job of the batch is over, and the person started a new one on the same meeting.
    #[test]
    fn a_cancel_ends_only_the_job_of_the_batch() {
        let (own, later) = (
            Job::new(MeetingJobKind::Summarize),
            Job::new(MeetingJobKind::Summarize),
        );
        at_work(MeetingWork::Summarize, Some(&own)).cancel();
        assert_eq!((own.cancelled(), later.cancelled()), (true, false));
        // Before the batch started its own, there is nothing to cancel, also when another job runs.
        let mut batch = at_work(MeetingWork::Summarize, None);
        batch.cancel();
        assert!(!later.cancelled());
        // The start comes just after the cancel.
        batch.began(&later);
        assert!(later.cancelled());
    }

    /// Enhance goes on in the job of the transcription.
    #[test]
    fn a_cancel_after_a_transcription_leaves_enhance() {
        let job = Job::new(MeetingJobKind::Transcribe);
        assert!(!job.ends_transcription());
        at_work(MeetingWork::Transcribe, Some(&job)).cancel();
        assert!(!job.cancelled());
        let job = Job::new(MeetingJobKind::Transcribe);
        at_work(MeetingWork::Transcribe, Some(&job)).cancel();
        assert!(job.cancelled() && job.ends_transcription());
    }
}
