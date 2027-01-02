//! What a model writes about a folder (`folder-standing.ts`, `folder-description.ts`): where it stands, with its
//! decisions and its questions, and a description for the person to change. The first one also comes by itself
//! after a new summary.

use super::*;
use crate::overview::Folder;
use openstyle_db::overview::Standing;
use openstyle_meetings::standing::{self, Part};

/// Runs of folders that stay in the record.
const KEPT: i64 = 50;

/// What a run writes about, for the record.
pub(super) struct About {
    /// `folder` or `person`.
    pub scope: &'static str,
    pub id: String,
    pub kind: &'static str,
    pub version: i64,
    /// The kind of its fault.
    pub failed: &'static str,
    /// `button` or `auto`.
    pub by: &'static str,
}

/// Nothing keeps it, so a new one takes the place of one that still comes.
const DESCRIPTION: &str = "folderDescription";

fn shown(points: &[String]) -> Vec<String> {
    points.iter().map(|p| standing::shown(p)).collect()
}

pub struct Folders {
    /// The number of the last change of each folder that waits.
    waits: Mutex<HashMap<String, u64>>,
    /// One text at a time for each folder.
    turns: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// All that a model writes now: the folder or the person, the kind of the text, and its job. Two different texts
    /// of one folder can come at the same time.
    writes: Mutex<Vec<(String, &'static str, Arc<Job>)>>,
    /// Some summaries often come one after the other.
    pub(super) wait: Duration,
}

impl Folders {
    /// `quick`: in a test nobody waits so long.
    pub fn new(quick: bool) -> Self {
        Self {
            waits: Mutex::default(),
            turns: Mutex::default(),
            writes: Mutex::default(),
            wait: Duration::from_millis(if quick { 150 } else { 4_000 }),
        }
    }

    pub fn writes(&self, folder: &str) -> bool {
        lock(&self.writes).iter().any(|(f, ..)| f == folder)
    }

    /// The number of a change. Only the last one leads to a text.
    pub(super) fn next(&self, id: &str) -> u64 {
        let mut waits = lock(&self.waits);
        let number = waits.entry(id.into()).or_default();
        *number += 1;
        *number
    }

    pub(super) fn is_last(&self, id: &str, number: u64) -> bool {
        lock(&self.waits).get(id) == Some(&number)
    }

    /// `kind`: only these texts. `None`: all about the folder or the person.
    pub(super) fn cancel(&self, id: &str, kind: Option<&str>) {
        let all = lock(&self.writes);
        let own = all
            .iter()
            .filter(|(i, k, _)| i == id && kind.is_none_or(|o| o == *k));
        own.for_each(|(.., job)| job.cancel());
    }

    pub(super) fn turn(&self, folder: &str) -> Arc<tokio::sync::Mutex<()>> {
        lock(&self.turns).entry(folder.into()).or_default().clone()
    }
}

/// A model writes about this folder, until this value goes.
struct Writes(Arc<Core>, Arc<Job>);

impl Writes {
    /// A new description takes the place of one that still comes.
    fn new(core: &Arc<Core>, id: &str, kind: &'static str, job: &Arc<Job>) -> Self {
        if kind == DESCRIPTION {
            core.folders.cancel(id, Some(kind));
        }
        let own = (id.to_owned(), kind, job.clone());
        lock(&core.folders.writes).push(own);
        Self(core.clone(), job.clone())
    }
}

impl Drop for Writes {
    fn drop(&mut self) {
        lock(&self.0.folders.writes).retain(|(.., job)| !Arc::ptr_eq(job, &self.1));
    }
}

impl Flow {
    /// One question about the folder.
    pub(super) async fn about(
        &self,
        target: &Target,
        (node, key): (&'static str, &str),
        (system, user): (&str, String),
        format: &Format,
        most: u32,
    ) -> Result<Value, Stop> {
        let turns = [Turn::user(user)];
        let question = Question {
            key,
            node,
            system,
            turns: &turns,
            format,
            most,
        };
        let halt = self.halt.subscribe();
        let work = async {
            let answer = self.core.gateway.ask(target, &question, self, &halt).await;
            answer
                .map(|a| a.value)
                .map_err(|f| stop(f.kind, f.message.clone()))
        };
        let end = |r: &Result<Value, Stop>| {
            let failure = r.as_ref().err().map(|s| Failure {
                kind: s.kind.into(),
                ..Failure::internal(node, Some(key), &s.text)
            });
            let status = match &failure {
                None => Status::Ok,
                Some(f) if f.kind == "cancelled" => Status::Cancelled,
                Some(_) => Status::Failed,
            };
            row(status, failure.as_ref(), None)
        };
        self.step(key, node, work, end).await
    }

    /// Short parts first when the folder is long, then one question about all of them.
    async fn about_all<T>(
        &self,
        mut lines: Vec<String>,
        room: u32,
        ask: impl AsyncFn(String, Vec<String>) -> Result<T, Stop>,
        next: impl Fn(T) -> Vec<String>,
    ) -> Result<Option<T>, Stop> {
        for pass in 1.. {
            let mut groups = standing::groups(&lines, room);
            if groups.is_empty() {
                break;
            }
            if groups.len() == 1 || pass > standing::PASSES {
                return ask("reduce".into(), groups.swap_remove(0)).await.map(Some);
            }
            lines = vec![];
            for (i, group) in groups.into_iter().enumerate() {
                lines.extend(next(ask(format!("map/{pass}/{}", i + 1), group).await?));
            }
        }
        Ok(None)
    }

    async fn write_standing(
        &self,
        folder: &Folder,
        target: &Target,
    ) -> Result<(FolderStanding, Value), Stop> {
        let input = folder
            .input()
            .ok_or_else(|| stop("empty_input", "There is nothing to write about."))?;
        let system = standing::standing_prompt(
            &folder.name,
            input.description.as_deref(),
            input.language.as_deref(),
        );
        let most = room(&target.profile, standing::STANDING_ROOM as usize);
        let notes =
            standing::room_for_notes(&target.profile, &system, most, standing::STANDING_INPUT);
        let format = standing::standing_format();
        let calls = AtomicUsize::new(0);
        let ask = async |key: String, lines: Vec<String>| {
            calls.fetch_add(1, Relaxed);
            let words = (&*system, standing::standing_of(&lines));
            let answer = self
                .about(target, ("folderStanding", &key), words, &format, most)
                .await?;
            Ok(standing::part(&answer, &input))
        };
        let part = self
            .about_all(input.lines.clone(), notes, ask, |p: Part| p.lines())
            .await?;
        let part = part.filter(|p| !p.points.is_empty());
        let part = part.ok_or_else(|| stop("empty_input", "The model wrote no points."))?;
        let id = |at: usize| folder.meeting_id(at);
        let saved = Standing {
            input_hash: input.hash.clone(),
            points: json!(part.points).to_string(),
            decisions: Some(Part::stored(&part.decisions, &input, id)),
            questions: Some(Part::stored(&part.questions, &input, id)),
            at: now(),
        };
        let not_saved = |e| match e {
            openstyle_db::Error::Invalid(why) => stop("save_failed", why),
            _ => stop("internal", "The database does not answer."),
        };
        self.core
            .db()
            .save_standing(&folder.id, &saved)
            .map_err(not_saved)?;
        let counts = json!({
            "bullets": part.points.len(), "decisions": part.decisions.len(),
            "questions": part.questions.len(), "calls": calls.load(Relaxed),
        });
        let standing = FolderStanding {
            points: shown(&part.points),
            written_at: saved.at,
            is_old: false,
        };
        Ok((standing, counts))
    }

    async fn write_description(
        &self,
        folder: &Folder,
        target: &Target,
    ) -> Result<(String, Value), Stop> {
        let (notes, language) = folder.notes();
        let count = notes.len();
        let system = standing::description_prompt(&folder.name, language.as_deref());
        let most = room(&target.profile, standing::DESCRIPTION_ROOM as usize);
        let size =
            standing::room_for_notes(&target.profile, &system, most, standing::DESCRIPTION_INPUT);
        let format = standing::description_format();
        let calls = AtomicUsize::new(0);
        let ask = async |key: String, lines: Vec<String>| {
            calls.fetch_add(1, Relaxed);
            let words = (&*system, standing::description_of(&lines));
            let answer = self
                .about(target, ("folderDescription", &key), words, &format, most)
                .await?;
            Ok(standing::clean_description(
                answer["description"].as_str().unwrap_or_default(),
            ))
        };
        // A part without an answer goes away.
        let next = |text: String| {
            (!text.is_empty())
                .then(|| format!("- {text}"))
                .into_iter()
                .collect()
        };
        let text = self.about_all(notes, size, ask, next).await?;
        let text = text.filter(|t| !t.is_empty());
        let text =
            text.ok_or_else(|| stop("empty_input", "The model wrote an empty description."))?;
        Ok((
            text,
            json!({"meetingCount": count, "calls": calls.load(Relaxed)}),
        ))
    }
}

impl Core {
    /// Starts a run of one text. When nobody waits for it any more, it ends.
    pub(super) async fn write_about<T: Send + 'static>(
        self: Arc<Self>,
        about: About,
        write: impl AsyncFnOnce(&Flow, &Target) -> Result<(T, Value), Stop> + Send + 'static,
    ) -> Result<T, CoreError> {
        if self.db().default_model("llm").map_err(database)?.is_none() {
            let text = "No AI model is set up yet. Choose one under Models.".into();
            return Err(CoreError::Setup { text });
        }
        let hold = self.meetings.hold()?;
        let run = NewRun {
            id: self.db().new_meeting_id().map_err(database)?,
            scope: about.scope.into(),
            scope_id: about.id.clone(),
            kind: about.kind.into(),
            started_by: about.by.into(),
            graph_version: about.version,
            started_at: now(),
        };
        self.db().start_run(&run).map_err(database)?;
        let flow = Flow {
            core: self.clone(),
            job: Job::new(MeetingJobKind::Summarize),
            id: run.id,
            meeting: String::new(),
            halt: watch::Sender::new(Halt::No),
            stopped: Mutex::default(),
            lost: Mutex::default(),
        };
        // From here a cancel finds it.
        let writes = Writes::new(&self, &about.id, about.kind, &flow.job);
        let (mut tell, done) = tokio::sync::oneshot::channel();
        let work = move || async move {
            let _hold = hold;
            let write = async {
                let settings = flow.core.db().settings().unwrap_or_default();
                let models = flow.models(&settings).await?;
                let target = flow.target(&models.summarize)?;
                write(&flow, &target).await
            };
            let cancel = async {
                tokio::select! {
                    () = flow.job.cancel_comes() => {}
                    () = tell.closed() => {}
                    () = flow.core.meetings.stops() => {}
                }
                flow.job.cancel();
                flow.halt.send_replace(Halt::Cancelled);
                std::future::pending::<()>().await;
            };
            let end: Result<(T, Value), Stop> = tokio::select! {
                end = write => end,
                () = cancel => unreachable!("it waits for ever"),
            };
            let cancelled = end.is_err() && flow.cancelled();
            let error = end.as_ref().err().filter(|_| !cancelled).map(|s| Error {
                kind: about.failed.into(),
                detail: route::one_line(&s.text),
            });
            let status = match &end {
                Ok(_) => Status::Ok,
                Err(_) if cancelled => Status::Cancelled,
                Err(_) => Status::Failed,
            };
            let row = RunEnd {
                status: status.stored().into(),
                result: end.as_ref().ok().map(|(_, counts)| counts.clone()),
                lost: *lock(&flow.lost),
                at: now(),
                error,
            };
            let open = row.error.clone().unwrap_or_default();
            {
                let db = flow.core.db();
                let closed = db.close_run(&flow.id, &row, &open, None);
                if let Err(e) = closed.and_then(|()| db.prune_runs(about.scope, KEPT)) {
                    eprintln!("The end of a run was not saved: {e}");
                }
            }
            drop(writes);
            let _ = tell.send(match end {
                Ok((wrote, _)) => Ok(wrote),
                Err(_) if cancelled => Err(CoreError::Cancelled),
                Err(s) => Err(invalid(&format!(
                    "The AI model could not write the text. {}",
                    s.text
                ))),
            });
        };
        RT.spawn_blocking(move || RT.block_on(work()));
        done.await.unwrap_or(Err(CoreError::Cancelled))
    }

    async fn write_standing(
        self: Arc<Self>,
        id: String,
        by: &'static str,
    ) -> Result<Option<FolderStanding>, CoreError> {
        let turn = self.folders.turn(&id);
        let (waited, _turn) = match turn.try_lock() {
            Ok(turn) => (false, turn),
            Err(_) => (true, turn.lock().await),
        };
        let folder = self.folder(&id)?;
        let Some(input) = folder.input() else {
            return Ok(None);
        };
        // The one before us wrote about the same things, or the app looks by itself and all is written.
        let current = folder.standing.as_ref();
        let current = current.filter(|s| {
            s.input_hash == input.hash && s.decisions.is_some() && s.questions.is_some()
        });
        if let Some(s) = current.filter(|_| waited || by == "auto") {
            let all: Vec<String> = serde_json::from_str(&s.points).unwrap_or_default();
            return Ok(Some(FolderStanding {
                points: shown(&standing::points(all.iter().map(String::as_str))),
                written_at: s.at,
                is_old: false,
            }));
        }
        let about = About {
            scope: "folder",
            id,
            kind: "folderStanding",
            version: 2,
            failed: "folder_standing_failed",
            by,
        };
        let write =
            async move |flow: &Flow, target: &Target| flow.write_standing(&folder, target).await;
        self.write_about(about, write).await.map(Some)
    }

    /// A summary of this folder is new. After a short time a model writes about it, and about the folder around it.
    pub(crate) fn folder_changed(self: &Arc<Self>, folder: &str) {
        let parent = self.db().folders().ok().and_then(|all| {
            let own = all.into_iter().find(|f| f.id == folder)?;
            own.parent
        });
        for id in std::iter::once(folder.to_owned()).chain(parent) {
            let number = self.folders.next(&id);
            let core = Arc::downgrade(self);
            let wait = self.folders.wait;
            RT.spawn(async move {
                tokio::time::sleep(wait).await;
                let Some(core) = core.upgrade() else {
                    return;
                };
                if !core.folders.is_last(&id, number) {
                    return; // another change came, or the person asked
                }
                match core.write_standing(id, "auto").await {
                    Ok(_) | Err(CoreError::Cancelled | CoreError::Setup { .. }) => {}
                    Err(e) => eprintln!("The text about a folder was not written: {e}"),
                }
            });
        }
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// A model writes where the folder stands, and puts its decisions and questions together.
    pub async fn write_folder_standing(&self, id: String) -> Result<FolderStanding, CoreError> {
        lock(&self.0.folders.waits).remove(&id);
        let written = self.0.clone().write_standing(id, "button").await?;
        written.ok_or_else(|| invalid("This folder has no open task, decision or question yet."))
    }

    /// Also when it started by itself. What was written before stays.
    pub fn cancel_folder_text(&self, id: String) {
        self.0.folders.cancel(&id, None);
    }

    /// Nobody waits for the description any more.
    pub fn cancel_folder_description(&self, id: String) {
        self.0.folders.cancel(&id, Some(DESCRIPTION));
    }

    /// A description of the folder from its summaries. Nothing is saved: the person can change it first.
    pub async fn suggest_folder_description(&self, id: String) -> Result<String, CoreError> {
        let folder = self.0.folder(&id)?;
        if folder.notes().0.is_empty() {
            return Err(invalid("No meeting in this folder has a summary yet."));
        }
        let about = About {
            scope: "folder",
            id,
            kind: DESCRIPTION,
            version: 1,
            failed: "folder_description_failed",
            by: "button",
        };
        let write =
            async move |flow: &Flow, target: &Target| flow.write_description(&folder, target).await;
        self.0.clone().write_about(about, write).await
    }
}
