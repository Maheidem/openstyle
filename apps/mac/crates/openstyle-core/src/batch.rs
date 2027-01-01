//! The same work on many meetings, one after the other (`batch-queue.ts`). It is only in memory.

use crate::{Core, OpenstyleCore, RT, database};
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

#[derive(Default)]
pub struct Batch {
    number: u32,
    total: u32,
    done: u32,
    cancelled: u32,
    skipped: Vec<BatchSkipped>,
    failed: Vec<BatchFailed>,
    waiting: VecDeque<Item>,
    current: Option<(String, MeetingWork)>,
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
            let there = now.is_some_and(|c| c.0 == id && c.1 == work)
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
        let (current, work) = self.current.clone().unzip();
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
            return Ok(End::Skipped(BatchSkip::NotNeeded));
        }
        if let Some(reason) = self.blocks(id, work)? {
            return Ok(End::Skipped(reason));
        }
        let started = match work {
            MeetingWork::Transcribe => self.start_transcription(id),
            MeetingWork::Enhance => self.start_run(id, true, "button", None),
            MeetingWork::Summarize => self.start_run(id, false, "button", None),
            MeetingWork::Title => {
                let title = self.clone().new_title(id.into(), false).await;
                title.map(|_| ()).or_else(|e| match e {
                    CoreError::Invalid { .. } | CoreError::Setup { .. } => Err(e),
                    _ => Ok(()), // the run says why
                })
            }
        };
        if started.is_err() {
            return Ok(End::Skipped(BatchSkip::Refused));
        }
        self.free(id).await;
        self.how_it_ended(id, work)
    }

    /// The end of a job is not the end of the work: a run can fail and still leave its place.
    fn how_it_ended(&self, id: &str, work: MeetingWork) -> Result<End, CoreError> {
        if self.batch().stop {
            return Ok(End::Cancelled);
        }
        let db = self.db();
        let failed = |kind: Option<String>, text: &str| End::Failed(kind.unwrap_or(text.into()));
        let kind = match work {
            MeetingWork::Transcribe => {
                if !db.needs(id, Stage::Transcribe).map_err(database)? {
                    return Ok(End::Done);
                }
                let row = db.meeting(id).map_err(database)?;
                let states = [State::Transcribed, State::Summarized];
                let partly = row.is_some_and(|r| states.contains(&r.state));
                return Ok(failed(
                    None,
                    if partly { "partly_done" } else { "run_failed" },
                ));
            }
            MeetingWork::Enhance => "enhance",
            MeetingWork::Summarize => "summarize",
            MeetingWork::Title => "title",
        };
        let run = db.newest_run(id, kind).map_err(database)?;
        let (status, fault) = run.unwrap_or_default();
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
            BatchOf::Meetings { ids } => (ids, false),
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
                        batch.current = Some((item.id.clone(), item.work));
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
        let current = {
            let mut batch = self.0.batch();
            batch.leave();
            batch.current.clone()
        };
        if let Some((id, _)) = current {
            self.0.jobs.cancel(&id);
        }
        self.0.batch().shown()
    }

    pub fn meeting_batch(&self) -> MeetingBatch {
        self.0.batch().shown()
    }
}
