//! Enhance and Summarize (`meetings/workflow`): better words, names for the voices, a summary, tags and a
//! title. After each step there is a save point, so that a run goes on after the app stopped.

pub(crate) mod folder;
mod person;

use crate::{
    Core, OpenstyleCore, RT, database,
    dictation::stored,
    search::{Ask as About, Scope, Way, Within},
    transcripts::{Job, Slot, invalid},
};
use openstyle_db::{
    enhance::{Checkpoint, Folder, Suggestion, Summary as Row},
    runs::{Call, End as RunEnd, Fault as Error, Link, NewRun, Usage},
};
use openstyle_meetings::{
    enhance::{
        correct::{self, Reason},
        formats,
        pieces::{self, Line, Text, tokens},
        prompts,
        route::{self, Breaker, End, Failure, Leaf, SAFETY},
        speakers::{self, Known, Proposal, Shown},
        spelling,
        state::{
            self, Checked, End as Ending, Models, Piece, Prepared, Read, Saved, State, Status,
            Told, Unit, Voices,
        },
        summary::{self, Stage, Summary},
        topics,
    },
    memory::{self, Memory},
    merge, repeats,
};
use openstyle_model::*;
use openstyle_providers::{
    format::Format,
    gateway::{Answer, Halt, Place, Record, Run, Target, Unit as Question},
    js, local,
    profile::{Profile, Registry},
    sampling::{self, Task},
    structured::{self, Fault, Turn},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::watch;

/// A run that the app interrupted goes on by itself this often.
const RESUMES: i64 = 1;
/// The most tokens of one question for corrections.
const PIECE: usize = 1_200;
/// The model of the search can start first. Nobody waits longer for it.
const MEMORY: Duration = Duration::from_secs(60);

fn now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |t| t.as_millis() as i64)
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

/// Why a run cannot begin or go on. The record shows it.
struct Stop {
    kind: &'static str,
    text: String,
}

fn stop(kind: &'static str, text: impl Into<String>) -> Stop {
    Stop {
        kind,
        text: text.into(),
    }
}

/// How one step ended, for its row.
struct Row0 {
    status: Status,
    error: Option<Error>,
}

fn row(status: Status, failure: Option<&Failure>, skipped: Option<&str>) -> Row0 {
    let failed = failure.map(|f| (f.kind.clone(), f.message.clone()));
    let skipped = skipped.filter(|_| status == Status::Skipped);
    let skipped = skipped.map(|reason| ("skipped".into(), reason.into()));
    let error = failed.or(skipped);
    Row0 {
        status,
        error: error.map(|(kind, detail)| Error { kind, detail }),
    }
}

/// One run.
struct Flow {
    core: Arc<Core>,
    job: Arc<Job>,
    id: String,
    meeting: String,
    halt: watch::Sender<Halt>,
    /// The kind of the fault that stopped the questions.
    stopped: Mutex<Option<String>>,
    lost: Mutex<i64>,
}

impl Run for Flow {
    async fn calm(&self) {
        self.core.wait_for_dictation(&self.job).await;
    }
    fn stopped(&self) -> bool {
        lock(&self.stopped).is_some()
    }
    fn stop(&self, kind: &'static str) {
        self.give_up(kind);
    }
    fn starts(&self, key: &str) {
        let _ = self.core.db().start_attempt(&self.id, key);
    }
    fn place(&self, place: Place, on: bool) {
        self.job.place(place, on);
    }
    fn ends(&self, r: Record) -> Option<(i64, i64)> {
        let heard = r.heard.unwrap_or_default();
        let answered = !heard.finish.is_empty();
        let u = heard.usage;
        let call = Call {
            run: self.id.clone(),
            step: r.key,
            node: r.node,
            retry_reason: r.again.map(Into::into),
            provider: Some(r.provider),
            requested: Some(r.requested),
            served: heard.served,
            messages: r.messages,
            schema: (r.schema.0.into(), r.schema.1, r.schema.2),
            params: r.params,
            raw: answered.then_some(heard.text),
            parsed: r.parsed,
            reasoning_chars: answered.then_some(heard.thoughts as i64),
            finish: answered.then(|| heard.finish.into()),
            finish_raw: heard.finish_raw,
            usage: Usage {
                input: u.input,
                output: u.output,
                reasoning: u.reasoning,
                cached: u.cached,
                cache_write: u.cache_write,
            },
            queued_ms: Some(r.queued_ms),
            latency_ms: Some(r.latency_ms),
            error: r.fault.map(|(kind, detail)| Error {
                kind: kind.into(),
                detail,
            }),
            started_at: r.started_at,
            finished_at: r.finished_at,
        };
        self.core.db().add_call(&call).ok().flatten()
    }
    fn finished(&self, key: &str) -> Option<Answer> {
        let done = self.core.db().finished_call(&self.id, key).ok()??;
        let u = done.usage;
        Some(Answer {
            value: done.parsed,
            finish_raw: done.finish_raw,
            row: Some((done.id, done.attempt)),
            usage: structured::Usage {
                input: u.input,
                output: u.output,
                reasoning: u.reasoning,
                cached: u.cached,
                cache_write: None,
            },
            model: done.served.unwrap_or(done.requested),
        })
    }
}

/// One step with its questions.
struct Ask<'a> {
    flow: &'a Flow,
    node: &'static str,
    target: &'a Target,
    /// The smallest halves: for an answer and for a question that does not fit.
    least: (usize, usize),
    size: &'a (dyn Fn(&Range<usize>) -> usize + Sync),
    /// The room for an answer, without the thoughts.
    room: &'a (dyn Fn(&Range<usize>) -> usize + Sync),
    system: &'a (dyn Fn(&Range<usize>) -> String + Sync),
    user: &'a (dyn Fn(&Range<usize>) -> String + Sync),
    format: &'a (dyn Fn(&Range<usize>, &Profile) -> Format + Sync),
    /// How many questions are left. `None`: as many as there are.
    left: Option<&'a AtomicUsize>,
}

impl route::Step for Ask<'_> {
    fn node(&self) -> &str {
        self.node
    }
    fn profile(&self) -> &Profile {
        &self.target.profile
    }
    fn tokens(&self, members: &Range<usize>) -> usize {
        (self.size)(members)
    }
    fn least(&self, input: bool) -> usize {
        if input { self.least.1 } else { self.least.0 }
    }
    fn most(&self, members: &Range<usize>, profile: &Profile) -> u32 {
        room(profile, (self.room)(members))
    }
    fn fits(&self, members: &Range<usize>, most: u32, profile: &Profile) -> bool {
        let question = tokens(&(self.system)(members)) + tokens(&(self.user)(members));
        route::fits(profile, question, most)
    }
    async fn ask(
        &self,
        key: &str,
        members: &Range<usize>,
        profile: &Profile,
        most: u32,
    ) -> Result<Answer, Box<Fault>> {
        if let Some(left) = self.left {
            let one_less = |n: usize| n.checked_sub(1);
            if left.try_update(Relaxed, Relaxed, one_less).is_err() {
                return Err(Fault::new("budget_exceeded", too_many()).into());
            }
        }
        let target = Target {
            profile: profile.clone(),
            ..self.target.clone()
        };
        let (system, format) = ((self.system)(members), (self.format)(members, profile));
        let turns = [Turn::user((self.user)(members))];
        let question = Question {
            key,
            node: self.node,
            system: &system,
            turns: &turns,
            format: &format,
            most,
        };
        let halt = self.flow.halt.subscribe();
        let gateway = &self.flow.core.gateway;
        gateway.ask(&target, &question, self.flow, &halt).await
    }
    fn halt(&self) -> Halt {
        *self.flow.halt.borrow()
    }
    fn stopped(&self) -> bool {
        Run::stopped(self.flow)
    }
    fn stop(&self, kind: &'static str) {
        self.flow.give_up(kind);
    }
    fn lost(&self) {
        *lock(&self.flow.lost) += 1;
    }
    fn ended(&self, leaf: &Leaf) {
        if matches!(leaf.end, End::Failed(..)) {
            self.flow.job.now().failed += 1;
        }
    }
}

/// The room for the answer and for the thoughts that count with it.
fn room(profile: &Profile, answer: usize) -> u32 {
    let thoughts = if profile.thinking.counts {
        profile.thinking.budget
    } else {
        0
    };
    let all = answer as u32 + thoughts;
    all.min(profile.most.unwrap_or(u32::MAX))
}

fn too_many() -> String {
    format!("The summary needs more than {} calls.", summary::MOST_CALLS)
}

fn size_of(lines: &[String]) -> usize {
    lines.iter().map(|l| tokens(l) + 1).sum()
}

fn link(target: &str, id: &str, seq: i64) -> Link {
    Link {
        target: target.into(),
        target_id: id.into(),
        seq,
        applied: true,
        reason: None,
        text: None,
        verdict: None,
    }
}

/// The word of a rule as the record stores it.
fn word(value: impl serde::Serialize) -> Option<String> {
    json!(value).as_str().map(Into::into)
}

impl Flow {
    fn give_up(&self, kind: &str) {
        lock(&self.stopped).get_or_insert_with(|| kind.into());
    }

    fn cancelled(&self) -> bool {
        *self.halt.borrow() == Halt::Cancelled
    }

    /// No more questions.
    fn over(&self) -> bool {
        self.cancelled() || Run::stopped(self)
    }

    fn show(&self, step: MeetingStep) {
        self.job.now().step = Some(step);
    }

    fn save_point(&self, state: &State) {
        let _ = self
            .core
            .db()
            .save_checkpoint(&self.id, state::VERSION, &json!(state));
    }

    /// Runs one step with its row in the record.
    async fn step<T>(
        &self,
        key: &str,
        node: &str,
        work: impl Future<Output = T>,
        end: impl FnOnce(&T) -> Row0,
    ) -> T {
        let _ = self.core.db().start_step(&self.id, key, node);
        let done = work.await;
        let Row0 { status, error } = end(&done);
        let db = self.core.db();
        let _ = db.finish_step(&self.id, key, status.stored(), error.as_ref());
        done
    }

    /// The model of a step, with what the settings say now.
    fn target(&self, profile: &Profile) -> Result<Target, Stop> {
        let core = &self.core;
        let broken = |_| stop("internal", "The database does not answer.");
        let settings = core.db().settings().map_err(broken)?;
        let setting = |key: &str| settings.get(key).map(String::as_str);
        let model = openstyle_db::Model {
            name: profile.model.clone(),
            provider: profile.provider.clone(),
            id: profile.model.clone(),
        };
        let limit = match profile.task {
            Task::Summarize => "meeting_summary_timeout_seconds",
            _ => "meeting_enhance_timeout_seconds",
        };
        Ok(Target {
            values: stored(&settings).resolve(profile.task, &profile.provider, &profile.model),
            endpoint: core.endpoint(&model).unwrap_or_default(),
            keep: local::keep(setting("mlx_llm_keep_alive_minutes"), 5),
            limit: sampling::limit(setting(limit)),
            profile: profile.clone(),
        })
    }

    /// From the start or from a save point to the end.
    async fn run(&self, state: &mut State) -> Result<(), Stop> {
        let (prepared, models) = match (state.prepared.clone(), state.models.clone()) {
            (Some(prepared), Some(models)) => (prepared, models),
            _ => {
                self.show(MeetingStep::Preparing);
                let work = self.prepare(state.enhance);
                let end = |done: &Result<_, Stop>| match done {
                    Ok(_) => row(Status::Ok, None, None),
                    Err(stop) => Row0 {
                        status: Status::Failed,
                        error: Some(Error {
                            kind: stop.kind.into(),
                            detail: route::one_line(&stop.text),
                        }),
                    },
                };
                let (prepared, models) = self.step("prepare", "prepare", work, end).await?;
                state.prepared = Some(prepared.clone());
                state.models = Some(models.clone());
                self.save_point(state);
                (prepared, models)
            }
        };
        {
            let mut job = self.job.now();
            // The steps after the corrections: names, summary, save and tags.
            let more = if state.enhance {
                prepared.pieces.len() + 4
            } else {
                2
            };
            job.total = more as u32;
            job.done = state.pieces.len() as u32;
        }
        let enhance = self.target(&models.enhance)?;
        let summarize = self.target(&models.summarize)?;
        if state.enhance {
            if !self.over() {
                self.correct(state, &prepared, &enhance).await;
            }
            if !self.over() && state.voices.is_none() {
                self.show(MeetingStep::Speakers);
                state.voices = Some(self.find_names(&prepared, &enhance).await);
                self.save_point(state);
            }
            if !self.over() && state.checked.is_none() {
                state.checked = Some(self.check_names(state, &prepared).await);
                self.save_point(state);
            }
            self.job.now().done = prepared.pieces.len() as u32 + 1;
        }
        if !self.over() && state.told.is_none() {
            self.show(MeetingStep::Summarizing);
            state.told = Some(self.summarize(state, &prepared, &summarize).await);
            self.save_point(state);
            self.job.now().done += 1;
        }
        if state.saved.is_none() {
            self.show(MeetingStep::Saving);
            let end = |saved: &Saved| {
                let status = match (saved.failures.is_empty(), saved.wrote) {
                    (true, _) => Status::Ok,
                    (false, true) => Status::Partial,
                    (false, false) => Status::Failed,
                };
                row(status, saved.failures.first(), None)
            };
            let saved = self.step("save", "save", self.save(state), end).await;
            state.saved = Some(saved);
            self.save_point(state);
            self.job.now().done += 1;
        }
        let gone = state.saved.as_ref().is_some_and(|s| s.gone);
        if state.enhance && !gone && !self.over() && !state.tagged {
            self.show(MeetingStep::Tags);
            self.suggest_tags(state, &prepared, &enhance).await;
            state.tagged = true;
            self.save_point(state);
        }
        let told = state.told.as_ref().is_some_and(|t| t.status == Status::Ok);
        if told && !gone && !self.over() {
            self.suggest_title(state, &summarize).await;
        }
        Ok(())
    }

    /// What earlier meetings of the folder say about the same things. `None`: nothing, or the search cannot work now.
    async fn memory(&self, folder: &str) -> Option<Memory> {
        let core = &self.core;
        let all = core.db().others_in(folder, &self.meeting).ok()?;
        if all.iter().all(|m| m.is_later) {
            return None;
        }
        let later = all.iter().filter(|m| m.is_later).map(|m| m.id.clone());
        let scope = Scope {
            within: Within::OnlyFolder(folder.into()),
            not: std::iter::once(self.meeting.clone()).chain(later).collect(),
            ..Scope::default()
        };
        let model = core.search_model()?.id.clone();
        let mut halt = self.halt.subscribe();
        let hits = tokio::select! {
            hits = core.find(About::Like(&self.meeting), &scope, Way::Near, memory::PLACES) => hits.ok()?,
            () = tokio::time::sleep(MEMORY) => return None,
            _ = halt.wait_for(|h| *h != Halt::No) => return None,
        };
        let mut places = vec![];
        for hit in hits.into_iter().filter(|h| h.piece.kind != "meta") {
            let text = core.text_of(&hit.piece, memory::PLACE).ok()?;
            let text = js::words(&text).join(" ");
            let of = all.iter().find(|m| m.id == hit.piece.meeting);
            if let Some(of) = of.filter(|_| !text.is_empty() && places.len() < memory::SHOWN) {
                places.push(memory::Place {
                    id: hit.piece.id,
                    meeting: hit.piece.meeting,
                    kind: hit.piece.kind,
                    at: of.at,
                    day: of.day.clone(),
                    text,
                });
            }
        }
        memory::memory(&model, places)
    }

    async fn prepare(&self, enhance: bool) -> Result<(Prepared, Models), Stop> {
        let (core, id) = (&self.core, &*self.meeting);
        let broken = |e: openstyle_db::Error| stop("internal", e.to_string());
        let (facts, input, settings, vocabulary) = {
            let db = core.db();
            let facts = db.enhance_facts(id).map_err(broken)?;
            let facts = facts.ok_or_else(|| stop("internal", "The meeting row is gone."))?;
            (
                facts,
                db.enhance_input(id).map_err(broken)?,
                db.settings().map_err(broken)?,
                db.vocabulary_terms().map_err(broken)?,
            )
        };
        let _ = core
            .db()
            .set_input_hash(&self.id, &fingerprint(&input, enhance));
        let folder = facts
            .audio_dir
            .as_ref()
            .and_then(|f| core.meetings.own(id, f));
        let merged = core.merged(id, folder.as_deref());
        let merged = merged.map_err(|e| stop("internal", e.to_string()))?;
        let texts: Vec<Text> = merged
            .into_iter()
            .filter(|m| m.segment.id.is_some() && !js::trim(&m.segment.text).is_empty())
            .map(|m| Text {
                line: Line {
                    id: m.segment.id.clone().unwrap_or_default(),
                    display_label: merge::display_label(&m, "Them"),
                    text: m.segment.text.clone(),
                },
                speaker: m.speaker,
                start_ms: m.segment.start_ms,
                speaker_label: m
                    .segment
                    .speaker_label
                    .filter(|_| m.speaker == merge::Speaker::Them),
                enhanced_text: m.segment.enhanced_text,
                speaker_name: m.speaker_name,
            })
            .collect();
        if texts.is_empty() {
            let text = "The transcript has no segments to process.";
            return Err(stop("empty_input", text));
        }
        let models = self.models(&settings).await?;
        let setting = |key: &str| settings.get(key).map(String::as_str);
        let memory = match &facts.folder_id {
            Some(f) if setting("meeting_project_memory") != Some("false") => self.memory(f).await,
            _ => None,
        };
        let terms: Vec<String> = vocabulary.into_iter().map(|(term, _)| term).collect();
        // Only names go to the corrections, and no text of another meeting.
        let terms = memory::with_terms(terms, memory.as_ref().map_or(&[], |m| &m.terms));
        let system = prompts::correct(facts.language.as_deref(), &terms);
        let size = match models.enhance.window {
            None => PIECE,
            Some(window) => {
                let free = f64::from(window) - (tokens(&system) + SAFETY as usize + 200) as f64;
                (free / 3.0).floor().clamp(1.0, PIECE as f64) as usize
            }
        };
        let lines: Vec<Line> = texts.iter().map(|t| t.line.clone()).collect();
        let (mut voices, mut named) = (vec![], vec![]);
        for text in &texts {
            let Some(label) = &text.speaker_label else {
                continue;
            };
            if !voices.contains(label) {
                voices.push(label.clone());
            }
            if text.speaker_name.is_some() {
                named.push(label);
            }
        }
        let place = |f: &'_ Option<Folder>| f.as_ref().map(|(n, t)| (n.clone(), t.clone()));
        let (own, parent) = (place(&facts.folder), place(&facts.parent));
        let with_folder = prompts::context(
            facts.context.as_deref(),
            own.as_ref().map(|(n, t)| (&**n, t.as_deref())),
            parent.as_ref().map(|(n, t)| (&**n, t.as_deref())),
        );
        let guests: Value = facts
            .attendees
            .as_deref()
            .and_then(|a| serde_json::from_str(a).ok())
            .unwrap_or_default();
        let guests = guests.as_array().into_iter().flatten();
        let guests = guests.filter_map(|g| g["name"].as_str());
        let guests = guests.filter(|n| !js::trim(n).is_empty());
        let instructions = js::trim(setting("meeting_summary_instructions").unwrap_or_default());
        let budget = setting("meeting_summary_context_budget").map(js::trim);
        let budget = budget.filter(|b| !b.is_empty() && b.bytes().all(|b| b.is_ascii_digit()));
        let budget = budget.and_then(|b| b.parse().ok());
        let owner = js::trim(setting("owner_name").unwrap_or_default());
        let prepared = Prepared {
            language: facts.language,
            title: facts.title,
            folder: facts.folder_id,
            with_folder,
            context: facts.context,
            terms,
            memory,
            guests: guests.map(Into::into).collect(),
            owner: (!owner.is_empty()).then(|| owner.into()),
            regulars: facts.regulars,
            pieces: pieces::pieces(&lines, size),
            open: voices
                .iter()
                .filter(|v| !named.contains(v))
                .cloned()
                .collect(),
            voices,
            texts,
            instructions: match js::len(instructions) {
                0..=4000 => instructions.into(),
                _ => String::new(),
            },
            budget: budget
                .filter(|b| (100..=200_000).contains(b))
                .unwrap_or(8_000),
        };
        Ok((prepared, models))
    }

    async fn models(&self, settings: &HashMap<String, String>) -> Result<Models, Stop> {
        let core = &self.core;
        let none = || {
            let text = "No usable AI model (no_model). Check Settings > Models.";
            stop("model_unavailable", text)
        };
        let default = core.db().default_model("llm").ok().flatten();
        let default = default.ok_or_else(none)?;
        let stored = stored(settings);
        let model = |task| core.model_for(&stored, task).unwrap_or(default.clone());
        let (enhance, summarize) = (model(Task::Enhance), model(Task::Summarize));
        let local = |m: &openstyle_db::Model| matches!(&*m.provider, "server" | "local-mlx-llm");
        let asked = !(local(&enhance) && local(&summarize));
        let all = match asked {
            true => core.gateway.registry().await,
            false => None,
        };
        let registry = match &all {
            _ if !asked => Registry::NotAsked,
            None => Registry::Failed,
            Some(all) => Registry::Is(all),
        };
        let profile =
            |task, m: &openstyle_db::Model| Profile::new(task, &m.provider, &m.id, None, &registry);
        Ok(Models {
            enhance: profile(Task::Enhance, &enhance),
            summarize: profile(Task::Summarize, &summarize),
        })
    }

    async fn correct(&self, state: &mut State, p: &Prepared, target: &Target) {
        self.show(MeetingStep::Correcting);
        let mut breaker = Breaker::default();
        // A cloud answers two at once, and a third one waits.
        let together = if target.profile.is_own() { 1 } else { 3 };
        let open: Vec<usize> = (0..p.pieces.len())
            .filter(|i| !state.pieces.contains_key(i))
            .collect();
        let work = open
            .into_iter()
            .map(|i| async move { (i, self.piece(i, p, target).await) });
        let mut work = std::pin::pin!(futures_util::StreamExt::buffer_unordered(
            futures_util::stream::iter(work),
            together
        ));
        while let Some((i, (piece, leaves))) = futures_util::StreamExt::next(&mut work).await {
            if let Some(kind) = breaker.count(&leaves) {
                self.give_up(&kind);
            }
            state.pieces.insert(i, piece);
            self.job.now().done += 1;
            self.save_point(state);
        }
    }

    async fn piece(&self, index: usize, p: &Prepared, target: &Target) -> (Piece, Vec<Leaf>) {
        let raw = &p.texts[p.pieces[index].clone()];
        // First what code can do. The model sees the better text.
        let seen = |t: &Text| Line {
            text: repeats::remove_repeated_words(&spelling::vocabulary(&t.line.text, &p.terms)),
            ..t.line.clone()
        };
        let lines: Vec<Line> = raw.iter().map(seen).collect();
        let own: Vec<String> = lines.iter().map(Line::shown).collect();
        let size = |m: &Range<usize>| size_of(&own[m.clone()]);
        let system = prompts::correct(p.language.as_deref(), &p.terms);
        let ids = |m: &Range<usize>| -> Vec<String> {
            lines[m.clone()].iter().map(|l| l.id.clone()).collect()
        };
        let key = format!("chunk:{index}");
        let step = Ask {
            flow: self,
            node: "correctChunk",
            target,
            least: (300, 0),
            size: &size,
            room: &|m| size(m) * 2 + 200,
            system: &|_| system.clone(),
            user: &|m| prompts::correct_lines(&own[m.clone()]),
            format: &|m, _| formats::corrections(&ids(m)),
            left: None,
        };
        let work = async {
            let leaves = route::ask(&step, &key, 0..lines.len()).await;
            let texts = |of: &dyn Fn(usize) -> String| -> HashMap<String, String> {
                let all = lines.iter().enumerate();
                all.map(|(i, l)| (l.id.clone(), of(i))).collect()
            };
            let before = texts(&|i| raw[i].line.text.clone());
            let after = texts(&|i| lines[i].text.clone());
            let units: Vec<Unit> = leaves
                .iter()
                .map(|leaf| {
                    let ids = ids(&leaf.members);
                    let mut unit = Unit {
                        key: leaf.key.clone(),
                        ids: ids.clone(),
                        status: Status::Ok,
                        fixes: vec![],
                        dropped: vec![],
                        failure: None,
                    };
                    match &leaf.end {
                        End::Good(answer) => {
                            let all = answer.value["corrections"].clone();
                            let all: Vec<correct::Answer> =
                                serde_json::from_value(all).unwrap_or_default();
                            let row = answer.row.map(|r| r.0);
                            let lines = &lines[leaf.members.clone()];
                            (unit.fixes, unit.dropped) = correct::check(&all, lines, row);
                            unit.fixes = correct::last_texts(&ids, &unit.fixes, &before, &after);
                        }
                        End::Failed(failure, _) => {
                            unit.status = Status::Failed;
                            unit.failure = Some(failure.clone());
                        }
                        End::Cancelled(_) => unit.status = Status::Cancelled,
                        End::Skipped => unit.status = Status::Skipped,
                    }
                    unit
                })
                .collect();
            let all: Vec<Status> = units.iter().map(|u| u.status).collect();
            let status = Status::of(&all);
            (Piece { status, units }, leaves)
        };
        let end = |(piece, _): &(Piece, Vec<Leaf>)| {
            let failure = piece.units.iter().find_map(|u| u.failure.as_ref());
            row(piece.status, failure, Some("stopped"))
        };
        self.step(&key, "correctChunk", work, end).await
    }

    async fn find_names(&self, p: &Prepared, target: &Target) -> Voices {
        let key = "candidates";
        let none = |reason| (Voices::default(), Some(reason));
        let work = async {
            if p.voices.is_empty() {
                return none("no_labels");
            }
            if p.open.is_empty() {
                return none("all_confirmed");
            }
            let profile = &target.profile;
            let system = prompts::voices(&prompts::Voices {
                labels: &p.open,
                title: p.title.as_deref(),
                context: p.with_folder.as_deref(),
                guests: &p.guests,
                owner: p.owner.as_deref(),
                regulars: &p.regulars,
            });
            let answer = 140 * p.open.len() + 64;
            let used = tokens(&system) + room(profile, answer) as usize + SAFETY as usize;
            let free = profile
                .window
                .map_or(6_000, |w| (w as usize).saturating_sub(used).min(6_000));
            let (lines, _) = speakers::candidates(&p.texts, &p.open, free);
            if lines.is_empty() {
                return none("no_labels");
            }
            let own: Vec<String> = lines.iter().map(|t| t.line.shown()).collect();
            let ids = |m: &Range<usize>| -> Vec<String> {
                lines[m.clone()].iter().map(|t| t.line.id.clone()).collect()
            };
            let limits = formats::has_limits(profile);
            let step = Ask {
                flow: self,
                node: "identifySpeakers",
                target,
                // With limits, the answer cannot get too long.
                least: (if limits { usize::MAX } else { 1_500 }, 0),
                size: &|m| size_of(&own[m.clone()]),
                room: &|_| answer,
                system: &|_| system.clone(),
                user: &|m| prompts::voices_lines(&own[m.clone()]),
                format: &|m, _| formats::speakers(&ids(m), &p.open, limits),
                left: None,
            };
            let mut voices = Voices::default();
            let mut all = vec![];
            for leaf in route::ask(&step, key, 0..lines.len()).await {
                all.push(match leaf.end {
                    End::Good(answer) => {
                        let call = answer.row.map(|r| r.0);
                        voices.shown.push(Shown {
                            unit_key: leaf.key.clone(),
                            call_id: call,
                            segment_ids: ids(&leaf.members),
                        });
                        let found = answer.value["speakers"].as_array().cloned();
                        let found = found.unwrap_or_default().into_iter().enumerate();
                        voices.proposals.extend(found.filter_map(|(seq, mut one)| {
                            one["unitKey"] = json!(leaf.key);
                            one["llmCallId"] = json!(call);
                            one["seq"] = json!(seq);
                            serde_json::from_value::<Proposal>(one).ok()
                        }));
                        Status::Ok
                    }
                    End::Failed(failure, _) => {
                        voices.failure.get_or_insert(failure);
                        Status::Failed
                    }
                    End::Cancelled(_) => Status::Cancelled,
                    End::Skipped => Status::Skipped,
                });
            }
            voices.status = Status::of(&all);
            (voices, Some("stopped"))
        };
        let end = |(v, reason): &(Voices, Option<&str>)| row(v.status, v.failure.as_ref(), *reason);
        self.step(key, "identifySpeakers", work, end).await.0
    }

    /// No model: code compares each answer with the transcript.
    async fn check_names(&self, state: &State, p: &Prepared) -> Checked {
        let voices = state.voices.clone().unwrap_or_default();
        let reason = match voices.status {
            Status::Failed => "speakers_failed",
            Status::Cancelled => "cancelled",
            _ => "speakers_skipped",
        };
        let work = async {
            if !matches!(voices.status, Status::Ok | Status::Partial) {
                return Checked::default();
            }
            let known = Known {
                segments: p.texts.clone(),
                open: p.open.clone(),
                title: p.title.clone(),
                context: p.with_folder.clone(),
                attendee_names: p.guests.clone(),
                owner_name: p.owner.clone(),
            };
            let (verdicts, suggestions) =
                speakers::verify(&known, &voices.proposals, &voices.shown);
            Checked {
                status: Status::Ok,
                verdicts,
                suggestions,
            }
        };
        let end = |c: &Checked| row(c.status, None, Some(reason));
        self.step("verify", "verifyEvidence", work, end).await
    }

    /// The price of a token in and out. `None`: nobody knows it, or it costs nothing.
    async fn price(&self, profile: &Profile) -> Option<(f64, f64)> {
        if profile.is_own() {
            return None;
        }
        let all = self.core.gateway.registry().await?;
        let models = &all[&*profile.provider]["models"];
        let short = profile
            .model
            .strip_prefix(&format!("{}/", profile.provider));
        let own = models.get(&*profile.model);
        let cost = &own.or_else(|| models.get(short?))?["cost"];
        let of = |name: &str| cost[name].as_f64().unwrap_or(0.0) / 1_000_000.0;
        cost.is_object().then(|| (of("input"), of("output")))
    }

    async fn summarize(&self, state: &State, p: &Prepared, target: &Target) -> Told {
        let price = self.price(&target.profile).await;
        let fault = |kind: &str, key: Option<&str>, text: String| Told {
            status: Status::Failed,
            failure: Some(Failure {
                kind: kind.into(),
                ..Failure::internal("summarize", key, &text)
            }),
            ..Told::default()
        };
        let texts = for_summary(state, p);
        if texts.is_empty() {
            let text = "The transcript has no text to summarize.".into();
            return fault("empty_input", None, text);
        }
        let lines: Vec<String> = texts
            .iter()
            .map(|(label, text)| format!("{label}: {text}"))
            .collect();
        let mut labels: Vec<String> = vec![];
        for (label, _) in &texts {
            if !labels.contains(label) {
                labels.push(label.clone());
            }
        }
        let profile = &target.profile;
        let own = prompts::Summary {
            language: p.language.as_deref(),
            instructions: &p.instructions,
            context: p.context.as_deref(),
            earlier: p.memory.as_ref().map(|m| &*m.text),
        };
        const STAGES: [Stage; 4] = [
            Stage::Decisions,
            Stage::ActionItems,
            Stage::KeyPoints,
            Stage::OpenQuestions,
        ];
        let jobs = STAGES.map(|s| tokens(&prompts::summary_job(s, 0, 1)));
        let system =
            tokens(&prompts::summary(&own, &[], 0, 1)) + jobs.into_iter().max().unwrap_or(0);
        let most = room(profile, 4_096);
        let budget = match profile.window {
            None => p.budget as i64,
            Some(w) => {
                let free = i64::from(w) - (system as i64 + i64::from(most) + i64::from(SAFETY));
                free.min(p.budget as i64)
            }
        };
        let size = tokens(&lines.join("\n"));
        let plan = usize::try_from(budget).ok().filter(|b| *b > 0);
        let long = plan.is_none_or(|b| summary::calls(summary::parts(size, b)).is_none());
        let parts: Vec<Vec<String>> = match plan {
            _ if long => vec![],
            Some(b) if size > b => {
                let all = pieces::with_overlap(&lines, b).into_iter();
                all.map(|t| t.split('\n').map(Into::into).collect())
                    .collect()
            }
            _ => vec![lines.clone()],
        };
        let count = parts.len();
        let Some(planned) = summary::calls(count).filter(|_| !long) else {
            let end = fault("budget_exceeded", Some("decisions"), too_many());
            let show = |t: &Told| row(Status::Failed, t.failure.as_ref(), None);
            return self
                .step("decisions", "summarize", async { end }, show)
                .await;
        };
        // All calls together have a limit too. A hanging server would hold the meeting for hours.
        let all = (target.limit * 2 * planned.max(1) as u32).min(Duration::from_secs(4 * 60 * 60));
        let teller = Teller {
            flow: self,
            target,
            left: AtomicUsize::new(summary::MOST_CALLS),
            most,
            told: Mutex::default(),
        };
        let work = teller.tell(&own, &parts, &lines, &labels);
        let late = async {
            tokio::time::sleep(all).await;
            self.halt.send_if_modified(|h| {
                let free = *h == Halt::No;
                if free {
                    *h = Halt::Deadline;
                }
                free
            });
            std::future::pending::<()>().await;
        };
        let end = tokio::select! {
            end = work => end,
            () = late => unreachable!("it waits for ever"),
        };
        // Only the summary was late. What is there gets saved.
        self.halt.send_if_modified(|h| {
            let late = *h == Halt::Deadline;
            if late {
                *h = Halt::No;
            }
            late
        });
        if let Err((status, failure)) = end {
            return Told {
                status,
                failure: failure.map(|f| *f),
                ..Told::default()
            };
        }
        let mut told = teller.told.into_inner().unwrap_or_else(|e| e.into_inner());
        told.status = Status::Ok;
        told.provider = Some(profile.provider.clone());
        told.cost = price.map(|(input, output)| {
            told.input_tokens as f64 * input + told.output_tokens as f64 * output
        });
        told
    }
    /// Writes one result, and tries it once again. `Err(true)`: the meeting is gone.
    async fn write(
        &self,
        write: impl Fn(&mut openstyle_db::Db) -> Result<(), openstyle_db::Error>,
    ) -> Result<(), bool> {
        for last in [false, true] {
            {
                let mut db = self.core.db();
                let there = |db: &openstyle_db::Db| db.has_meeting(&self.meeting).unwrap_or(true);
                if !there(&db) {
                    return Err(true);
                }
                if write(&mut db).is_ok() {
                    return Ok(());
                }
                if !there(&db) {
                    return Err(true);
                }
            }
            if !last {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        Err(false)
    }

    /// Each result on its own: when one cannot be written, the others stay.
    async fn save(&self, state: &State) -> Saved {
        let mut saved = Saved::default();
        let failure = |key: Option<&str>, text: String| Failure {
            kind: "save_failed".into(),
            ..Failure::internal("save", key, &text)
        };
        let units = state.pieces.values().flat_map(|p| &p.units);
        for unit in units.filter(|u| u.status == Status::Ok) {
            let fixed: HashMap<&str, &str> =
                unit.fixes.iter().map(|f| (&*f.id, &*f.text)).collect();
            // A text without a correction loses the one of an older run.
            let text = |id: &String| (id.clone(), fixed.get(&**id).map(|t| (*t).to_owned()));
            let texts: Vec<_> = unit.ids.iter().map(text).collect();
            let fixes = unit.fixes.iter().filter_map(|f| {
                let text = Some(f.text.clone());
                let own = link("segment", &f.id, f.seq);
                Some((f.call_id?, Link { text, ..own }))
            });
            let dropped = unit.dropped.iter().filter_map(|d| {
                let own = Link {
                    applied: false,
                    reason: word(d.reason),
                    ..link("segment", &d.id, d.seq)
                };
                Some((d.call_id?, own))
            });
            let links: Vec<_> = fixes.chain(dropped).collect();
            match self.write(|db| db.save_corrections(&texts, &links)).await {
                Ok(()) => {
                    saved.wrote = true;
                    saved.corrected += texts.iter().filter(|(_, t)| t.is_some()).count();
                    let counts = |r: Reason| r != Reason::Unchanged;
                    saved.dropped += unit.dropped.iter().filter(|d| counts(d.reason)).count();
                }
                Err(true) => {
                    return Saved {
                        gone: true,
                        ..saved
                    };
                }
                Err(false) => {
                    let text = format!("SW1 failed twice ({})", unit.key);
                    saved.failures.push(failure(Some(&unit.key), text));
                }
            }
        }
        if let Some(checked) = state.checked.as_ref().filter(|c| !c.verdicts.is_empty()) {
            let all = checked.suggestions.iter().map(|s| Suggestion {
                label: s.label.clone(),
                name: s.name.clone(),
                evidence: s.evidence.clone(),
                kind: word(s.kind).unwrap_or_default(),
            });
            let all: Vec<Suggestion> = all.collect();
            let links = checked.verdicts.iter().filter_map(|v| {
                let own = Link {
                    applied: v.status == speakers::Status::Kept,
                    reason: v.reason.and_then(word),
                    text: v
                        .final_name
                        .clone()
                        .filter(|_| v.status == speakers::Status::Kept),
                    verdict: Some(json!(v)),
                    ..link("speaker", &v.label, v.seq)
                };
                Some((v.llm_call_id?, own))
            });
            let links: Vec<_> = links.collect();
            let at = now();
            let write =
                |db: &mut openstyle_db::Db| db.save_suggestions(&self.meeting, &all, &links, at);
            match self.write(write).await {
                Ok(()) => {
                    saved.wrote = true;
                    saved.suggested = all.len();
                }
                Err(true) => {
                    return Saved {
                        gone: true,
                        ..saved
                    };
                }
                Err(false) => saved
                    .failures
                    .push(failure(None, "SW2 failed twice".into())),
            }
        }
        let told = state.told.as_ref().filter(|t| t.status == Status::Ok);
        if let Some((told, summary)) = told.and_then(|t| Some((t, t.summary.as_ref()?))) {
            let at = now();
            let own = Row {
                markdown: summary::markdown(summary),
                json: json!(summary).to_string(),
                provider: told.provider.clone(),
                model: told.model.clone(),
                input_tokens: Some(told.input_tokens),
                output_tokens: Some(told.output_tokens),
                cost: told.cost,
                partial: told.partial,
                created_at: at,
            };
            let links = told.calls.iter().flatten().map(|call| {
                let text = Some(at.to_string());
                (
                    *call,
                    Link {
                        text,
                        ..link("summary", &self.meeting, 0)
                    },
                )
            });
            let links: Vec<_> = links.collect();
            match self
                .write(|db| db.save_summary(&self.meeting, Some(&self.id), &own, &links))
                .await
            {
                Ok(()) => {
                    saved.wrote = true;
                    let facts = self.core.db().enhance_facts(&self.meeting);
                    if let Some(folder) = facts.ok().flatten().and_then(|f| f.folder_id) {
                        self.core.folder_changed(&folder);
                    }
                    self.core.persons_changed(&self.meeting);
                }
                Err(true) => {
                    return Saved {
                        gone: true,
                        ..saved
                    };
                }
                Err(false) => saved
                    .failures
                    .push(failure(None, "SW3 failed twice".into())),
            }
        }
        let facts = self.core.db().meeting(&self.meeting);
        match facts {
            Ok(None) => saved.gone = true,
            Ok(Some(row)) => {
                let own = |f: String| self.core.meetings.own(&self.meeting, &f);
                if let Some(folder) = row.audio_dir.and_then(own) {
                    self.core.write_markdown(&self.meeting, &folder);
                }
            }
            Err(_) => {}
        }
        saved
    }

    async fn suggest_tags(&self, state: &State, p: &Prepared, target: &Target) {
        let key = "tags";
        let skipped = |reason| (Status::Skipped, None, Some(reason));
        let work = async {
            let profile = &target.profile;
            let existing = self.core.db().tags_by_use(200).unwrap_or_default();
            let mut existing = existing;
            existing.sort();
            let context = p.with_folder.as_deref();
            let system = prompts::tags(p.title.as_deref(), context, &existing, topics::MOST_TAGS);
            let used = tokens(&system) + room(profile, 200) as usize + SAFETY as usize;
            let free = profile
                .window
                .map_or(6_000, |w| (w as usize).saturating_sub(used).min(6_000));
            let fixed = corrections(state);
            let lines = p.texts.iter().filter_map(|t| {
                let text = fixed.get(&*t.line.id).copied().unwrap_or(&t.line.text);
                let text = js::trim(text);
                (!text.is_empty()).then(|| format!("{}: {text}", t.line.display_label))
            });
            let mut lines = topics::sample(&lines.collect::<Vec<_>>(), free);
            if lines.is_empty() {
                return skipped("empty_transcript");
            }
            for key in [key, "tags/1"] {
                let step = Ask {
                    flow: self,
                    node: "suggestTags",
                    target,
                    // One question. Half of a meeting would give other tags.
                    least: (usize::MAX, usize::MAX),
                    size: &|m| size_of(&lines[m.clone()]),
                    room: &|_| 200,
                    system: &|_| system.clone(),
                    user: &|m| prompts::tags_lines(&lines[m.clone()]),
                    format: &|_, _| formats::tags(),
                    left: None,
                };
                let leaf = route::ask(&step, key, 0..lines.len()).await.pop();
                match leaf.map(|l| l.end) {
                    Some(End::Good(answer)) => {
                        let all = answer.value["tags"].as_array().into_iter().flatten();
                        let all: Vec<String> =
                            all.filter_map(|t| t.as_str().map(Into::into)).collect();
                        let all = topics::tags(&all);
                        let done = self.core.db().suggest_tags(&self.meeting, &all, now());
                        return match done {
                            Ok(_) => (Status::Ok, None, None),
                            Err(e) => {
                                let text = e.to_string();
                                let failure = Failure::internal("suggestTags", Some(key), &text);
                                (Status::Failed, Some(failure), None)
                            }
                        };
                    }
                    // The question was too long. Once again with half of the lines.
                    Some(End::Failed(failure, None))
                        if failure.kind == "length" && key == "tags" =>
                    {
                        let fewer = topics::sample(&lines, size_of(&lines) / 2);
                        if fewer.is_empty() {
                            return (Status::Failed, Some(failure), None);
                        }
                        lines = fewer;
                    }
                    Some(End::Failed(failure, _)) => return (Status::Failed, Some(failure), None),
                    Some(End::Cancelled(failure)) => {
                        return (Status::Cancelled, Some(failure), None);
                    }
                    Some(End::Skipped) | None => return skipped("stopped"),
                }
            }
            skipped("stopped")
        };
        let end = |(status, failure, reason): &(Status, Option<Failure>, Option<&str>)| {
            row(*status, failure.as_ref(), *reason)
        };
        self.step(key, "suggestTags", work, end).await;
    }

    async fn suggest_title(&self, state: &State, target: &Target) {
        let core = &self.core;
        let (facts, on) = {
            let db = core.db();
            let on = db.setting("meeting_auto_title").ok().flatten();
            (
                db.enhance_facts(&self.meeting).ok().flatten(),
                on.as_deref() != Some("false"),
            )
        };
        let summary = state.told.as_ref().and_then(|t| t.summary.as_ref());
        let overview = summary
            .map(|s| topics::overview(&s.overview))
            .unwrap_or_default();
        let Some(facts) = facts.filter(|f| on && topics::may_title(f.title_source.as_deref()))
        else {
            return;
        };
        if overview.is_empty() {
            return;
        }
        let own = summary.map_or("", |s| js::trim(&s.overview));
        self.title(target, &facts, own, false).await;
    }

    /// `force`: the person asked for it, so it goes over each title.
    async fn title(
        &self,
        target: &Target,
        facts: &openstyle_db::enhance::Facts,
        overview: &str,
        force: bool,
    ) -> (Status, Option<Failure>) {
        let core = &self.core;
        self.show(MeetingStep::Title);
        let work = async {
            let (profile, format) = (
                &target.profile,
                formats::title(formats::has_limits(&target.profile)),
            );
            let system = prompts::title(facts.language.as_deref(), topics::WORDS_OF_A_TITLE);
            let turns = [Turn::user(prompts::title_of(
                overview,
                facts.title.as_deref(),
            ))];
            let question = Question {
                key: "title",
                node: "suggestTitle",
                system: &system,
                turns: &turns,
                format: &format,
                most: room(profile, 80),
            };
            let halt = self.halt.subscribe();
            let answer = match core.gateway.ask(target, &question, self, &halt).await {
                Ok(answer) => answer,
                Err(f) if f.kind == "cancelled" => return (Status::Cancelled, None),
                Err(f) => {
                    let failure = Failure {
                        kind: f.kind.into(),
                        ..Failure::internal("suggestTitle", Some("title"), &f.message)
                    };
                    return (Status::Failed, Some(failure));
                }
            };
            let title = topics::title(answer.value["title"].as_str().unwrap_or_default());
            let fault = |kind: &str, text: &str| {
                let own = Failure::internal("suggestTitle", Some("title"), text);
                (
                    Status::Failed,
                    Some(Failure {
                        kind: kind.into(),
                        ..own
                    }),
                )
            };
            if title.is_empty() {
                return fault("empty_input", "Error: The model wrote an empty title.");
            }
            let db = core.db();
            let done = match force {
                true => db.set_ai_title(&self.meeting, &title),
                false => db.suggest_title(&self.meeting, &title).map(|_| ()),
            };
            match done {
                Ok(()) => (Status::Ok, None),
                Err(e) => fault("internal", &e.to_string()),
            }
        };
        let end =
            |(status, failure): &(Status, Option<Failure>)| row(*status, failure.as_ref(), None);
        self.step("title", "suggestTitle", work, end).await
    }

    /// Writes how the run ended, and removes its save point.
    fn finish(&self, state: &State, stop: Option<Stop>) {
        let cancelled = self.cancelled();
        let end = match &stop {
            Some(_) if cancelled => Ending::Cancelled,
            Some(_) => Ending::Failed,
            None => state.end(cancelled),
        };
        let db = self.core.db();
        if end == Ending::Gone || !db.has_meeting(&self.meeting).unwrap_or(true) {
            return; // its record is gone too
        }
        let error = stop.map(|s| Error {
            kind: s.kind.into(),
            detail: route::one_line(&s.text),
        });
        let at = now();
        let open = error.clone().unwrap_or(Error {
            kind: "internal".into(),
            detail: "The run ended before this step ended.".into(),
        });
        let enhanced = end == Ending::Succeeded && state.enhance;
        let end = RunEnd {
            status: end.stored().into(),
            error,
            result: state.counts(),
            lost: *lock(&self.lost),
            at,
        };
        let meeting = enhanced.then_some(&*self.meeting);
        if let Err(e) = db.close_run(&self.id, &end, &open, meeting) {
            // All of it is as before, so the next start of the app goes on from the save point.
            eprintln!("The end of a run was not saved: {e}");
        }
    }
}

/// The corrected texts of this run.
fn corrections(state: &State) -> HashMap<&str, &str> {
    let units = state.pieces.values().flat_map(|p| &p.units);
    let fixes = units.flat_map(|u| &u.fixes);
    fixes.map(|f| (&*f.id, &*f.text)).collect()
}

impl Flow {
    fn new(core: &Arc<Core>, slot: &Slot, run: String) -> Self {
        Self {
            core: core.clone(),
            job: slot.job.clone(),
            id: run,
            meeting: slot.meeting().into(),
            halt: watch::Sender::new(Halt::No),
            stopped: Mutex::default(),
            lost: Mutex::default(),
        }
    }
}

/// Who and what, for the summary: the texts of this run, else those of an older one.
fn for_summary(state: &State, p: &Prepared) -> Vec<(String, String)> {
    let units = state.pieces.values().flat_map(|p| &p.units);
    let good = units.filter(|u| u.status == Status::Ok);
    let good: Vec<&str> = good.flat_map(|u| &u.ids).map(|id| &**id).collect();
    let fixed = corrections(state);
    let texts = p.texts.iter().map(|t| {
        let id = &*t.line.id;
        let text = match good.contains(&id) {
            true => fixed.get(id).copied().unwrap_or(&t.line.text),
            false => t.enhanced_text.as_deref().unwrap_or(&t.line.text),
        };
        let label = match (t.speaker, &t.speaker_name, &t.speaker_label) {
            (merge::Speaker::Me, ..) => "Me".into(),
            (_, Some(name), _) => name.clone(),
            (_, _, Some(label)) => format!("Them {label}"),
            _ => "Unidentified".into(),
        };
        (label, text.to_owned())
    });
    texts
        .filter(|(_, text)| !js::trim(text).is_empty())
        .collect()
}

/// Those of a run that looked for names.
pub fn fingerprints(input: &[openstyle_db::enhance::Input]) -> Vec<String> {
    let all = [state::Reads::Chain, state::Reads::Enhance];
    all.map(|reads| fingerprint_of(input, reads)).into()
}

fn fingerprint(input: &[openstyle_db::enhance::Input], enhance: bool) -> String {
    let reads = match enhance {
        true => state::Reads::Chain,
        false => state::Reads::Summarize,
    };
    fingerprint_of(input, reads)
}

fn fingerprint_of(input: &[openstyle_db::enhance::Input], reads: state::Reads) -> String {
    let read = |i: &'_ openstyle_db::enhance::Input| (i.clone(),);
    let own: Vec<_> = input.iter().map(read).collect();
    let texts: Vec<Read> = own
        .iter()
        .map(|(i,)| Read {
            id: &i.id,
            text: &i.text,
            label: i.label.as_deref(),
            enhanced: i.enhanced.as_deref(),
            name: i.name.as_deref(),
        })
        .collect();
    state::fingerprint(&texts, reads)
}

/// A question that got no answer: how it ended, and why.
type Silent = (Status, Option<Box<Failure>>);

/// The questions of one summary.
struct Teller<'a> {
    flow: &'a Flow,
    target: &'a Target,
    left: AtomicUsize,
    /// The room for an answer.
    most: u32,
    told: Mutex<Told>,
}

/// One question with its texts.
struct Part<'a> {
    stage: Stage,
    key: String,
    lines: &'a [String],
    system: &'a (dyn Fn(&[String]) -> String + Sync),
    user: &'a (dyn Fn(&[String]) -> String + Sync),
    /// The smallest halves: for an answer and for a question that does not fit.
    least: (usize, usize),
    room: usize,
    /// How many tasks the question about their time holds.
    tasks: usize,
}

impl Teller<'_> {
    /// One question, with its step. An answer that the limit cut gives what is complete in it.
    async fn ask(&self, part: Part<'_>) -> Result<Vec<summary::Answer>, Silent> {
        let limits = formats::has_limits(&self.target.profile);
        let stage = part.stage;
        let step = Ask {
            flow: self.flow,
            node: "summarize",
            target: self.target,
            least: part.least,
            size: &|m| size_of(&part.lines[m.clone()]),
            room: &|_| part.room,
            system: &|m| (part.system)(&part.lines[m.clone()]),
            user: &|m| (part.user)(&part.lines[m.clone()]),
            format: &|_, _| formats::summary(stage, limits, part.tasks),
            left: Some(&self.left),
        };
        let mut cut = None;
        let work = async {
            let mut answers = vec![];
            let mut bad: Vec<Silent> = vec![];
            for leaf in route::ask(&step, &part.key, 0..part.lines.len()).await {
                let (answer, usage, model, call) = match leaf.end {
                    End::Good(a) => {
                        let answer = stage.read(&a.value).unwrap_or_default();
                        (answer, a.usage, Some(a.model), a.row.map(|r| r.0))
                    }
                    End::Failed(failure, Some(c)) if !c.text.is_empty() => {
                        let answer = match stage {
                            Stage::Overview => summary::Answer {
                                overview: Some(summary::cut_overview(&c.text)),
                                ..Default::default()
                            },
                            _ => stage.read_cut(&c.text).unwrap_or_default(),
                        };
                        cut.get_or_insert(failure);
                        (answer, c.usage, c.model, c.call)
                    }
                    End::Failed(failure, _) => {
                        bad.push((Status::Failed, Some(failure.into())));
                        continue;
                    }
                    End::Cancelled(failure) => {
                        bad.push((Status::Cancelled, Some(failure.into())));
                        continue;
                    }
                    End::Skipped => {
                        bad.push((Status::Skipped, None));
                        continue;
                    }
                };
                let mut told = lock(&self.told);
                told.input_tokens += usage.input.unwrap_or(0);
                told.output_tokens += usage.output.unwrap_or(0);
                told.calls.push(call);
                told.model = model.or(told.model.take());
                answers.push(answer);
            }
            let order = [Status::Failed, Status::Cancelled, Status::Skipped];
            let place = |s: &Silent| order.iter().position(|o| *o == s.0);
            bad.sort_by_key(place);
            let bad = bad.into_iter().next();
            (bad.map_or(Ok(answers), Err), cut)
        };
        let end = |(done, cut): &(Result<_, Silent>, Option<Failure>)| match done {
            Ok(_) if cut.is_some() => row(Status::Partial, cut.as_ref(), None),
            Ok(_) => row(Status::Ok, None, None),
            Err((status, failure)) => row(*status, failure.as_deref(), Some("stopped")),
        };
        let (done, cut) = self.flow.step(&part.key, "summarize", work, end).await;
        lock(&self.told).partial |= cut.is_some() && done.is_ok();
        done
    }

    async fn tell(
        &self,
        own: &prompts::Summary<'_>,
        parts: &[Vec<String>],
        lines: &[String],
        labels: &[String],
    ) -> Result<(), Silent> {
        let count = parts.len();
        let key = |stage: Stage, i| match count {
            1 => stage.field().to_owned(),
            _ => format!("{}:{i}", stage.field()),
        };
        let most = self.most as usize;
        let mut answers = vec![];
        for (i, part) in parts.iter().enumerate() {
            let all = [
                Stage::Decisions,
                Stage::ActionItems,
                Stage::KeyPoints,
                Stage::OpenQuestions,
            ];
            for stage in all {
                let found = self
                    .ask(Part {
                        stage,
                        key: key(stage, i),
                        lines: part,
                        system: &|m| prompts::summary(own, m, i, count),
                        user: &|_| prompts::summary_job(stage, i, count),
                        least: (2_000, 0),
                        room: most,
                        tasks: 0,
                    })
                    .await?;
                if stage != Stage::ActionItems {
                    answers.extend(found);
                    continue;
                }
                let items = found.iter().filter_map(|a| a.action_items.clone());
                let items: Vec<_> = items.flatten().collect();
                if items.is_empty() {
                    answers.extend(found);
                    continue;
                }
                // Was a task done in the meeting already?
                let names: Vec<String> = items.iter().map(|t| t.task.clone()).collect();
                let times = self
                    .ask(Part {
                        stage: Stage::ActionTiming,
                        key: match count {
                            1 => "actionTiming".into(),
                            _ => format!("actionTiming:{i}"),
                        },
                        lines: part,
                        system: &|_| prompts::action_timing(),
                        user: &|m| prompts::action_timing_lines(m, &names),
                        least: (usize::MAX, usize::MAX),
                        room: 16 + 12 * names.len(),
                        tasks: names.len(),
                    })
                    .await;
                match times {
                    Ok(times) => {
                        let times = times.into_iter().next().and_then(|a| a.timings);
                        answers.push(summary::Answer {
                            action_items: Some(summary::for_later(items, times.as_deref())),
                            ..Default::default()
                        });
                    }
                    // Without this answer, all tasks stay.
                    Err((Status::Failed, _)) => answers.extend(found),
                    Err(silent) => return Err(silent),
                }
            }
        }
        let (mut all, ..) = summary::join(answers, lines);
        summary::support_owners(&mut all.action_items, labels, &lines.join("\n"));
        let notes: Vec<String> = match count {
            1 => lines.to_vec(),
            _ => {
                let Summary {
                    key_points,
                    decisions,
                    action_items,
                    open_questions,
                    ..
                } = &all;
                let notes = prompts::notes(key_points, decisions, action_items, open_questions);
                notes.split('\n').map(Into::into).collect()
            }
        };
        let limits = formats::has_limits(&self.target.profile);
        let overview = self
            .ask(Part {
                stage: Stage::Overview,
                key: "overview".into(),
                lines: &notes,
                system: &|m| match count {
                    1 => prompts::summary(own, m, 0, 1),
                    _ => prompts::overview_of_notes(own),
                },
                user: &|m| match count {
                    1 => prompts::overview(own.earlier),
                    _ => prompts::overview_notes(&m.join("\n")),
                },
                least: (usize::MAX, 0),
                room: if limits { most.min(1_564) } else { most },
                tasks: 0,
            })
            .await?;
        let overview = overview.into_iter().filter_map(|a| a.overview);
        let overview = overview.collect::<Vec<_>>().join(" ");
        all.overview = js::trim(&overview).into();
        lock(&self.told).summary = Some(all);
        Ok(())
    }
}

fn run_state(state: &str) -> MeetingRunState {
    match state {
        "running" => MeetingRunState::Running,
        "succeeded" => MeetingRunState::Succeeded,
        "partial" => MeetingRunState::Partial,
        "cancelled" => MeetingRunState::Cancelled,
        "interrupted" => MeetingRunState::Interrupted,
        _ => MeetingRunState::Failed,
    }
}

/// A run with its job: a later run of the same meeting is another one.
pub(crate) struct Started {
    pub run: String,
    pub job: Arc<Job>,
}

/// The title, or why there is none. When nobody waits for it, the run is cancelled.
pub(crate) type Title = tokio::sync::oneshot::Receiver<Result<String, CoreError>>;

impl Core {
    /// `slot`: the place that the work before this one had.
    pub(crate) fn start_run(
        self: &Arc<Self>,
        id: &str,
        enhance: bool,
        by: &str,
        slot: Option<Slot>,
    ) -> Result<Started, CoreError> {
        let row = self.db().meeting(id).map_err(database)?;
        let row = row.ok_or_else(|| invalid("This meeting is not there any more."))?;
        use openstyle_db::State::{Summarized, Transcribed};
        if ![Transcribed, Summarized].contains(&row.state) {
            return Err(invalid("This meeting has no transcript yet."));
        }
        if self.merged(id, None)?.is_empty() {
            return Err(invalid("The transcript is empty."));
        }
        if self.db().default_model("llm").map_err(database)?.is_none() {
            let text = "No AI model is set up yet. Choose one under Models.".into();
            return Err(CoreError::Setup { text });
        }
        let kind = if enhance {
            MeetingJobKind::Enhance
        } else {
            MeetingJobKind::Summarize
        };
        let slot = match slot {
            Some(slot) => {
                slot.becomes(kind);
                slot
            }
            None => self.slot(id, kind)?,
        };
        let run = NewRun {
            id: self.db().new_meeting_id().map_err(database)?,
            scope: "meeting".into(),
            scope_id: id.into(),
            kind: if enhance { "enhance" } else { "summarize" }.into(),
            started_by: by.into(),
            graph_version: state::VERSION.into(),
            started_at: now(),
        };
        if !self.db().start_run(&run).map_err(database)? {
            return Err(invalid("This meeting is not there any more."));
        }
        let state = State {
            enhance,
            ..State::default()
        };
        let started = Started {
            run: run.id.clone(),
            job: slot.job.clone(),
        };
        self.carry_out(slot, run.id, state);
        Ok(started)
    }

    /// The run itself, in the background.
    fn carry_out(self: &Arc<Self>, slot: Slot, run: String, mut state: State) {
        let job = slot.job.clone();
        job.now().step = Some(MeetingStep::Preparing);
        let flow = Flow::new(self, &slot, run);
        let work = move || async move {
            let _slot = slot;
            let cancel = async {
                flow.job.cancel_comes().await;
                flow.halt.send_replace(Halt::Cancelled);
                std::future::pending::<()>().await;
            };
            let run = std::panic::AssertUnwindSafe(flow.run(&mut state));
            let run = futures_util::FutureExt::catch_unwind(run);
            let end = tokio::select! {
                end = run => end,
                () = cancel => unreachable!("it waits for ever"),
                // Nothing more is written. The save point stays, and the next start of the app goes on.
                () = flow.core.meetings.stops() => return,
            };
            let stop = match end {
                Ok(end) => end.err(),
                Err(_) => Some(stop("internal", "A fault in the app stopped this run.")),
            };
            flow.finish(&state, stop);
        };
        // On its own thread: the steps lend closures to each other, and those cannot move between threads.
        RT.spawn_blocking(move || RT.block_on(work()));
    }

    /// After a transcription, when the person wants it. It keeps the place of the transcription.
    pub(crate) fn enhance_alone(self: &Arc<Self>, slot: Slot) {
        let on = self.db().setting("meeting_enhance_auto_run").ok().flatten();
        let id = slot.meeting().to_owned();
        if on.as_deref() == Some("true")
            && !slot.job.cancelled()
            && let Err(e) = self.start_run(&id, true, "auto", Some(slot))
        {
            eprintln!("Enhance did not start: {e}");
        }
    }

    /// Writes a new title from the summary, over the title that is there. Gives it back. When nobody waits for
    /// it any more, it ends.
    pub(crate) async fn new_title(self: Arc<Self>, id: String) -> Result<String, CoreError> {
        let (_, title) = self.start_title(id, true)?;
        title.await.unwrap_or(Err(CoreError::Cancelled))
    }

    /// `force`: also over a title that somebody gave.
    pub(crate) fn start_title(
        self: Arc<Self>,
        id: String,
        force: bool,
    ) -> Result<(Started, Title), CoreError> {
        let (facts, overview, model) = {
            let db = self.db();
            let facts = db.enhance_facts(&id).map_err(database)?;
            let (json, markdown) = db.summary_texts(&id).map_err(database)?;
            let overview = topics::overview_of(json.as_deref(), markdown.as_deref());
            (facts, overview, db.default_model("llm").map_err(database)?)
        };
        let facts = facts.ok_or_else(|| invalid("This meeting is not there any more."))?;
        if overview.is_empty() {
            return Err(invalid("The meeting has no summary yet."));
        }
        if model.is_none() {
            let text = "No AI model is set up yet. Choose one under Models.".into();
            return Err(CoreError::Setup { text });
        }
        let slot = self.slot(&id, MeetingJobKind::Title)?;
        let run = NewRun {
            id: self.db().new_meeting_id().map_err(database)?,
            scope: "meeting".into(),
            scope_id: id.clone(),
            kind: "title".into(),
            started_by: "button".into(),
            graph_version: state::VERSION.into(),
            started_at: now(),
        };
        if !self.db().start_run(&run).map_err(database)? {
            return Err(invalid("This meeting is not there any more."));
        }
        let started = Started {
            run: run.id.clone(),
            job: slot.job.clone(),
        };
        let (tell, done) = tokio::sync::oneshot::channel();
        let flow = Flow::new(&self, &slot, run.id);
        let work = move || async move {
            let _slot = slot;
            let mut tell = tell;
            let write = async {
                let settings = flow.core.db().settings().unwrap_or_default();
                let models = flow.models(&settings).await?;
                let target = flow.target(&models.summarize)?;
                Ok::<_, Stop>(flow.title(&target, &facts, &overview, force).await)
            };
            let cancel = async {
                tokio::select! {
                    () = flow.job.cancel_comes() => {}
                    () = tell.closed() => {}
                    () = flow.core.meetings.stops() => {}
                }
                flow.halt.send_replace(Halt::Cancelled);
                std::future::pending::<()>().await;
            };
            let end = tokio::select! {
                end = write => end,
                () = cancel => unreachable!("it waits for ever"),
            };
            let fault = match end {
                Err(stop) => Some((Status::Failed, stop.kind.to_owned(), stop.text)),
                Ok((Status::Ok, _)) => None,
                Ok((status, failure)) => {
                    let text = |f: Failure| (f.kind, f.message);
                    let (kind, text) = failure.map_or(("cancelled".into(), String::new()), text);
                    Some((status, kind, text))
                }
            };
            let error = fault.as_ref().filter(|f| f.0 != Status::Cancelled);
            let error = error.map(|(_, kind, text)| Error {
                kind: kind.clone(),
                detail: text.clone(),
            });
            let end = RunEnd {
                status: fault.as_ref().map_or(Status::Ok, |f| f.0).stored().into(),
                result: fault.is_none().then(|| json!({ "written": true })),
                lost: *lock(&flow.lost),
                at: now(),
                error,
            };
            let open = end.error.clone().unwrap_or_default();
            if let Err(e) = flow.core.db().close_run(&flow.id, &end, &open, None) {
                eprintln!("The end of a run was not saved: {e}");
            }
            let title = || {
                flow.core
                    .row(&flow.meeting)
                    .map(|m| m.title.unwrap_or_default())
            };
            let _ = tell.send(match fault {
                None => title(),
                Some((Status::Cancelled, ..)) => Err(CoreError::Cancelled),
                Some((_, _, text)) => Err(invalid(&format!(
                    "The AI model could not write a title. {text}"
                ))),
            });
        };
        RT.spawn_blocking(move || RT.block_on(work()));
        Ok((started, done))
    }

    /// A run that cannot go on. The person starts a new one.
    fn end_run(&self, run: &str, kind: &str, text: &str) {
        let error = Error {
            kind: kind.into(),
            detail: text.into(),
        };
        let db = self.db();
        let end = RunEnd {
            status: "failed".into(),
            error: Some(error.clone()),
            at: now(),
            ..RunEnd::default()
        };
        if let Err(e) = db.close_run(run, &end, &error, None) {
            eprintln!("The end of a run was not saved: {e}");
        }
    }

    /// The meeting, and the earlier ones that the run read, are in the same folder as at its start. Else the run
    /// would bring texts of one folder into another one.
    fn still_in_folder(&self, id: &str, p: &Prepared) -> Result<bool, openstyle_db::Error> {
        let db = self.db();
        if db.enhance_facts(id)?.and_then(|f| f.folder_id) != p.folder {
            return Ok(false);
        }
        let (Some(folder), Some(memory)) = (&p.folder, &p.memory) else {
            return Ok(true);
        };
        let there = db.others_in(folder, id)?;
        Ok(memory
            .meeting_ids
            .iter()
            .all(|m| there.iter().any(|t| t.id == *m)))
    }

    /// Goes on from the save point. One of the Electron app, or of another version, is not read: that run
    /// ends, and the person can start again. All results that it wrote stay.
    fn resume(self: &Arc<Self>, run: &openstyle_db::runs::Run) -> Result<(), CoreError> {
        let id = &*run.scope_id;
        let slot = self.slot(
            id,
            match &*run.kind {
                "enhance" => MeetingJobKind::Enhance,
                _ => MeetingJobKind::Summarize,
            },
        )?;
        let changed = "The app changed since this run started. Start again.";
        let point = self
            .db()
            .checkpoint(&run.id, state::VERSION)
            .map_err(database)?;
        let state = match point {
            Checkpoint::Own(state) => serde_json::from_value::<State>(state)
                .ok()
                .filter(State::is_sound),
            _ => None,
        };
        let Some(state) = state else {
            self.end_run(&run.id, "graph_changed", changed);
            return Err(invalid(changed));
        };
        let input = self.db().enhance_input(id).map_err(database)?;
        let same = fingerprint(&input, state.enhance);
        if run.input_hash.as_ref().is_some_and(|h| *h != same) {
            let text = "The transcript changed since this run started.";
            self.end_run(&run.id, "transcript_changed", text);
            return Err(invalid(text));
        }
        if let Some(p) = &state.prepared
            && !self.still_in_folder(id, p).map_err(database)?
        {
            let text = "The folder of the meeting changed since this run started. Start again.";
            self.end_run(&run.id, "folder_changed", text);
            return Err(invalid(text));
        }
        self.db().resume_run(&run.id).map_err(database)?;
        self.carry_out(slot, run.id.clone(), state);
        Ok(())
    }

    /// At the start of the app: the runs that its last end interrupted go on.
    pub(crate) fn go_on(self: &Arc<Self>) {
        let runs = self.db().resumable_runs(RESUMES).unwrap_or_default();
        let runs: Vec<_> = runs.into_iter().filter(|r| r.scope == "meeting").collect();
        if runs.is_empty() {
            return;
        }
        let Ok(hold) = self.meetings.hold() else {
            return;
        };
        let core = self.clone();
        RT.spawn(async move {
            let _hold = hold;
            for run in runs {
                // A server of the person can need a while after the start of the Mac.
                if core.meetings.unless_stopped(core.server_of(&run)).await != Some(true) {
                    continue; // it stays interrupted, and the person can go on with it
                }
                if let Err(e) = core.resume(&run) {
                    eprintln!("A run of a meeting did not go on: {e}");
                }
            }
        });
    }

    /// Waits until the servers of this run answer. False: they do not.
    async fn server_of(&self, run: &openstyle_db::runs::Run) -> bool {
        let point = self.db().checkpoint(&run.id, state::VERSION);
        let Ok(Checkpoint::Own(state)) = point else {
            return true; // `resume` says what is wrong
        };
        let models: Option<Models> = serde_json::from_value(state["models"].clone()).ok();
        let models = models.into_iter().flat_map(|m| [m.enhance, m.summarize]);
        for profile in models.filter(|p| p.is_server()) {
            let model = openstyle_db::Model {
                name: String::new(),
                provider: profile.provider,
                id: profile.model,
            };
            let Ok(Some(endpoint)) = self.endpoint(&model) else {
                continue;
            };
            let mut there = false;
            for n in 0..10 {
                if n > 0 {
                    tokio::time::sleep(self.jobs.idle()).await;
                }
                there = self.gateway.is_there(&endpoint).await;
                if there {
                    break;
                }
            }
            if !there {
                return false;
            }
        }
        true
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// Corrects words, looks for the names of the voices, and writes a summary, tags and a title. It returns
    /// at once: ask `meeting_job` for its progress.
    pub fn enhance_meeting(&self, id: String) -> Result<(), CoreError> {
        self.0.start_run(&id, true, "button", None).map(|_| ())
    }

    /// Only a new summary, and a title when nobody gave one.
    pub fn summarize_meeting(&self, id: String) -> Result<(), CoreError> {
        self.0.start_run(&id, false, "button", None).map(|_| ())
    }

    /// Goes on with the newest run that the end of the app interrupted, also when a newer one is complete.
    pub fn resume_meeting(&self, id: String) -> Result<(), CoreError> {
        let run = self.0.db().interrupted_run(&id).map_err(database)?;
        let run = run.ok_or_else(|| invalid("There is nothing to go on with."))?;
        self.0.resume(&run)
    }

    /// Writes a new title from the summary, over the one that is there. `cancel_meeting_job` ends it too.
    pub async fn new_meeting_title(&self, id: String) -> Result<String, CoreError> {
        self.0.clone().new_title(id).await
    }

    pub fn meeting_notes(&self, id: String) -> Result<MeetingNotes, CoreError> {
        let db = self.0.db();
        let (json, markdown) = db.summary_texts(&id).map_err(database)?;
        let summary: Option<Summary> = json.and_then(|j| serde_json::from_str(&j).ok());
        // A summary of an older version is only a text.
        let old = markdown.as_deref().is_some_and(|m| !m.trim().is_empty());
        let summary = summary.or(old.then(Summary::default));
        let run = db.last_run(&id).map_err(database)?;
        let run = match run {
            None => None,
            Some(run) => {
                let step = db.first_fault(&run.id).map_err(database)?;
                let error = run.error.or(step);
                Some(MeetingRun {
                    state: run_state(&run.status),
                    enhance: run.kind == "enhance",
                    error_kind: error.as_ref().map(|e| e.kind.clone()),
                    error: error.map(|e| e.detail),
                })
            }
        };
        Ok(MeetingNotes {
            summary: summary.map(|s| MeetingSummary {
                overview: s.overview,
                key_points: s.key_points,
                decisions: s.decisions,
                tasks: s
                    .action_items
                    .into_iter()
                    .map(|t| MeetingTask {
                        text: t.task,
                        owner: t.owner,
                        due: t.due,
                    })
                    .collect(),
                open_questions: s.open_questions,
                markdown: markdown.unwrap_or_default(),
            }),
            tags: db.meeting_tags(&id).map_err(database)?,
            run,
            can_go_on: db.interrupted_run(&id).map_err(database)?.is_some(),
            old_names: db.summary_has_old_names(&id).map_err(database)?,
        })
    }
}
