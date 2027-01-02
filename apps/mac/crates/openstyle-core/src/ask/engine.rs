//! One question of the person and its answer (`chat/engine.ts`, `routes/chat.ts`). The answer comes also when nobody
//! looks at it. It ends with the person, with the end of the app, or after a time limit, and then the text that is
//! there stays.

use super::{
    actions::{self as changes},
    context::Step,
    reader::In,
    tools::Tools,
};
use crate::{Core, RT, database, dictation::stored, transcripts::invalid};
use openstyle_ask::{
    actions::{Curtain, Past, Proposal, State, once, split, without_rest},
    blocks::{Block, is_trace},
    cites::{Cite, Sources, clean},
    dates, profile, prompt,
    tools::{self},
};
use openstyle_db::{
    runs::{Call, End, Fault, NewRun, Usage},
    threads::Message,
};
use openstyle_model::{AskLive, AskStage, CoreError};
use openstyle_providers::{
    budget::estimate,
    gateway::Target,
    http::Error,
    js, local, pool,
    profile::{Profile, Registry},
    sampling::Task,
    structured::{Role, Turn as Line},
    talk::{Setup, Talk},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::watch;

/// UTF-16 units of a question.
const QUESTION: usize = 1_000;
/// Messages before the question.
const BEFORE: usize = 20;
/// The tokens of an answer, when the model has room for them.
const ANSWER: u32 = 2_048;
/// The longest silence of a model, and the longest time for the whole answer.
const QUIET: Duration = Duration::from_secs(120);
const WHOLE: Duration = Duration::from_secs(300);
/// The bytes of an answer, and the calls of tools in one step. A model with its limits is far below.
const TEXT: usize = 256 << 10;
const CALLS: usize = 8;
/// Runs that stay in the record.
const KEPT: i64 = 200;

fn now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |t| t.as_millis() as i64)
}

/// An answer that still comes.
struct Turn {
    live: watch::Sender<AskLive>,
    stop: watch::Sender<bool>,
}

impl Turn {
    fn show(&self, change: impl FnOnce(&mut AskLive)) {
        self.live.send_modify(|live| {
            change(live);
            live.number += 1;
        });
    }
}

/// The answers that come now, by the id of their conversation.
#[derive(Default)]
pub(crate) struct Turns {
    running: Mutex<HashMap<String, Arc<Turn>>>,
    /// Why the last question of a conversation has no answer.
    failed: Mutex<HashMap<String, String>>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

impl Turns {
    pub fn runs(&self, thread: &str) -> bool {
        lock(&self.running).contains_key(thread)
    }

    pub fn failure(&self, thread: &str) -> Option<String> {
        lock(&self.failed).get(thread).cloned()
    }

    pub fn forget(&self, thread: &str) {
        lock(&self.failed).remove(thread);
    }

    pub fn stop(&self, thread: &str) {
        if let Some(turn) = lock(&self.running).get(thread) {
            turn.stop.send_replace(true);
        }
    }

    /// These conversations are gone. The model stops, and nobody gets the answers.
    pub fn drop_all(&self, threads: &[String]) {
        for thread in threads {
            self.stop(thread);
            self.forget(thread);
        }
    }

    /// Waits for a change after `number`. `None`: no answer comes any more.
    pub async fn next(&self, thread: &str, number: u64) -> Option<AskLive> {
        let mut live = lock(&self.running).get(thread)?.live.subscribe();
        let found = live.wait_for(|l| l.number > number).await;
        found.ok().map(|l| l.clone())
    }
}

/// The place of an answer. It is free again when this value goes, also after a panic.
struct Slot {
    core: Arc<Core>,
    thread: String,
    turn: Arc<Turn>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        lock(&self.core.turns.running).remove(&self.thread);
    }
}

/// Why there is no answer: its kind for the record, and its words for the person.
struct Failure(&'static str, String);

impl From<CoreError> for Failure {
    fn from(e: CoreError) -> Self {
        Self("error", e.to_string())
    }
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        let words = match &e {
            _ if e.overflow() => {
                "The question and its meetings are too long for this AI model.".into()
            }
            Error::Refused(_, 401 | 403 | 404 | 429, _) => e.words(),
            Error::Refused(who, status, _) => match &**who {
                "server" => format!("The server could not answer (HTTP {status}). Try again."),
                _ => format!("The AI model could not answer (HTTP {status}). Try again."),
            },
            Error::Timeout(..) => "The AI model did not answer in time. Try again.".into(),
            Error::Answer(_) => "The AI model gave no answer. Try again.".into(),
            _ => e.words(),
        };
        Self("provider_unavailable", words)
    }
}

/// The messages that the model reads again, and how many pairs are too old for it.
pub(crate) fn history(before: &[Past], profile: &profile::Profile) -> (Vec<Line>, usize) {
    let all: Vec<&Past> = before
        .iter()
        .filter(|m| !js::trim(&m.text).is_empty())
        .collect();
    let count = all.len();
    let mut kept = &all[count.saturating_sub(profile.history_turns * 2)..];
    let size = |all: &[&Past]| {
        let all = all.iter().map(|m| estimate(&m.text) as usize + 6);
        all.sum::<usize>()
    };
    while !kept.is_empty() && size(kept) > profile.history_budget {
        let pair = kept[0].is_user && kept.get(1).is_some_and(|m| !m.is_user);
        kept = &kept[if pair { 2 } else { 1 }..];
    }
    let lines = kept.iter().map(|m| Line {
        role: if m.is_user {
            Role::User
        } else {
            Role::Assistant
        },
        text: m.text.clone(),
    });
    (lines.collect(), (count - kept.len()).div_ceil(2))
}

/// The messages of a conversation that are good rows, as `store.ts` reads them.
pub(crate) fn read(rows: Vec<Message>) -> Vec<(Message, Vec<Block>, Vec<Cite>)> {
    let rows = rows.into_iter().filter_map(|row| {
        let blocks = row.blocks.as_deref().unwrap_or("[]");
        let cites = row.cites.as_deref().unwrap_or("[]");
        let blocks = serde_json::from_str(blocks).ok()?;
        let cites = serde_json::from_str(cites).ok()?;
        if let Some(trace) = &row.trace {
            let trace = serde_json::from_str(trace).ok();
            trace.filter(is_trace)?;
        }
        Some((row, blocks, cites))
    });
    rows.collect()
}

/// The first question on one line, at most 60 characters.
fn title(question: &str) -> String {
    let line = js::words(question).join(" ");
    match js::len(&line) {
        0..=60 => line,
        _ => format!("{}…", js::first(&line, 59).trim_end()),
    }
}

/// The model of the answers, with all that a request needs.
struct Model {
    target: Target,
    profile: profile::Profile,
    settings: Value,
    most: u32,
}

impl Core {
    /// The model for Ask, when it can answer now.
    fn ask_model(&self) -> Result<openstyle_db::Model, CoreError> {
        let setup = |text: String| CoreError::Setup { text };
        let default = self.db().default_model("llm").map_err(database)?;
        let none = "No AI model is set up yet. Choose one in Models.";
        let default = default.ok_or_else(|| setup(none.into()))?;
        let stored = stored(&self.db().settings().map_err(database)?);
        let model = self.model_for(&stored, Task::Ask).unwrap_or(default);
        if model.provider == "local-mlx-llm" {
            let found = pool::find(&model.id);
            let gone = || setup("This AI model is not in the list any more.".into());
            let found = found.ok_or_else(gone)?;
            if !self.pool.has(found) {
                let name = &found.card.name;
                return Err(setup(format!(
                    "{name} is not on this Mac. Get it in Models."
                )));
            }
        } else if self.endpoint(&model)?.is_none() {
            return Err(setup(match &*model.provider {
                "server" => "The server of this AI model is not in your list any more.".into(),
                provider => format!("There is no API key for {provider}."),
            }));
        }
        Ok(model)
    }

    /// Saves the question and starts its answer. Gives the id of the question.
    pub(crate) fn ask(self: &Arc<Self>, thread: &str, question: &str) -> Result<i64, CoreError> {
        let question = js::trim(question);
        if question.is_empty() || js::len(question) > QUESTION {
            return Err(invalid("A question needs between 1 and 1000 characters."));
        }
        let hold = self.meetings.hold()?;
        let row = self.db().thread(thread).map_err(database)?;
        let model = self.ask_model()?;
        let turn = Arc::new(Turn {
            live: watch::Sender::new(AskLive {
                number: 1,
                ..AskLive::default()
            }),
            stop: watch::Sender::new(false),
        });
        {
            let mut running = lock(&self.turns.running);
            if running.contains_key(thread) {
                return Err(invalid("The last question has no answer yet."));
            }
            running.insert(thread.into(), turn.clone());
        }
        let slot = Slot {
            core: self.clone(),
            thread: thread.into(),
            turn,
        };
        // The same question once more, because its answer did not come: it stands there already.
        let last = self.db().messages(thread).map_err(database)?.pop();
        let again = last.filter(|m| m.is_user && m.content == question);
        let asked = Message {
            thread: thread.into(),
            is_user: true,
            content: question.into(),
            blocks: Some("[]".into()),
            cites: Some("[]".into()),
            created_at: now(),
            ..Message::default()
        };
        let id = match again {
            Some(m) => m.id,
            None => {
                let added = self.db().add_message(&asked, Some(&title(question)));
                added.map_err(database)?
            }
        };
        self.turns.forget(thread);
        let scope = In::of_thread(&row);
        let question = question.to_owned();
        let work = move || async move {
            let _hold = hold;
            let core = slot.core.clone();
            let end = core.answer(&slot, &scope, &question, id, model).await;
            match end {
                // First the answer, and then its changes: without the answer, the same question can come again, and it
                // would make the changes a second time.
                Ok(answer) => {
                    let saved = core.db().add_message(&answer, None);
                    match saved {
                        Ok(_) => core.apply_by_itself(&slot.thread, &scope),
                        // The person can have deleted the conversation meanwhile: then nobody wants the answer.
                        Err(_) if core.db().thread(&slot.thread).is_err() => {}
                        Err(e) => {
                            eprintln!("An answer was not saved: {e}");
                            let text = "Openstyle could not save the answer.";
                            lock(&core.turns.failed).insert(slot.thread.clone(), text.into());
                        }
                    }
                }
                Err(Some(text)) => _ = lock(&core.turns.failed).insert(slot.thread.clone(), text),
                Err(None) => {}
            }
        };
        RT.spawn_blocking(move || RT.block_on(work()));
        Ok(id)
    }

    /// The model with the limits that models.dev or the catalog knows.
    async fn ask_setup(&self, model: &openstyle_db::Model) -> Result<Model, Failure> {
        let is_local = matches!(&*model.provider, "server" | "local-mlx-llm");
        let registry = match is_local {
            true => None,
            false => self.gateway.registry().await,
        };
        let registry = match &registry {
            _ if is_local => Registry::NotAsked,
            None => Registry::Failed,
            Some(all) => Registry::Is(all),
        };
        let limits = Profile::new(Task::Ask, &model.provider, &model.id, None, &registry);
        let settings = self.db().settings().map_err(database)?;
        let mut values = stored(&settings).resolve(Task::Ask, &model.provider, &model.id);
        let window = limits.window.map(|w| w as usize);
        let own = profile::profile(&model.id, is_local, window);
        let floor = values.sampling.floor.as_ref().and_then(Value::as_f64);
        let most = ANSWER
            .max(floor.unwrap_or(0.0) as u32)
            .min(own.max_output_tokens as u32);
        if !is_local {
            values.sampling.floor = None; // it is in `most`, and a cloud gets never more
        }
        let all = json!({
            "topLevel": { "temperature": values.sampling.temperature, "max_tokens": most },
            "extraBody": values.sampling.verbatim,
            "dropped": values.dropped,
            "source": values.source,
            "capturedFrom": "wire",
            "warnings": [],
            "structuredMode": "prompt_only",
        });
        let keep = settings.get("mlx_llm_keep_alive_minutes");
        Ok(Model {
            target: Target {
                profile: limits,
                values,
                endpoint: self.endpoint(model)?,
                keep: local::keep(keep.map(String::as_str), 5),
                limit: QUIET,
            },
            profile: own,
            settings: all,
            most,
        })
    }

    /// `Err(None)`: the person stopped it before the first word.
    async fn answer(
        self: &Arc<Self>,
        slot: &Slot,
        scope: &In,
        question: &str,
        asked: i64,
        model: openstyle_db::Model,
    ) -> Result<Message, Option<String>> {
        let (began, started_at) = (Instant::now(), now());
        let run = NewRun {
            id: self.db().new_meeting_id().unwrap_or_default(),
            scope: "chat".into(),
            scope_id: slot.thread.clone(),
            kind: "meetingChat".into(),
            started_by: "chat".into(),
            graph_version: 1,
            started_at,
        };
        let _ = self.db().start_run(&run);
        let _ = self.db().start_step(&run.id, "ask", "chatAnswer");
        let mut call = Call {
            run: run.id.clone(),
            step: "ask".into(),
            node: "chatAnswer".into(),
            retry_reason: None,
            provider: Some(model.provider.clone()),
            requested: Some(model.id.clone()),
            served: None,
            messages: json!([]),
            schema: ("markdown_chat".into(), 1, json!({})),
            params: json!({}),
            raw: None,
            parsed: None,
            reasoning_chars: None,
            finish: None,
            finish_raw: None,
            usage: Usage::default(),
            queued_ms: None,
            latency_ms: None,
            error: None,
            started_at,
            finished_at: started_at,
        };
        let written = self
            .write(slot, scope, question, asked, &model, &mut call)
            .await;
        call.finished_at = now();
        let (status, result) = match &written {
            Ok(w) if w.stopped => ("cancelled", Some(json!({ "cites": w.labels }))),
            Ok(w) => ("succeeded", Some(json!({ "cites": w.labels }))),
            Err(None) => ("cancelled", None),
            Err(Some(_)) => ("failed", None),
        };
        let fault = match &written {
            Ok(_) => None,
            Err(None) => Some(Fault {
                kind: "cancelled".into(),
                detail: "The person stopped it.".into(),
            }),
            Err(Some(Failure(kind, detail))) => Some(Fault {
                kind: (*kind).into(),
                detail: detail.clone(),
            }),
        };
        call.error = fault.clone();
        {
            let db = self.db();
            let end = End {
                status: status.into(),
                error: fault.clone(),
                result,
                lost: i64::from(db.add_call(&call).ok().flatten().is_none()),
                at: call.finished_at,
            };
            let _ = db.finish_step(&run.id, "ask", status, fault.as_ref());
            let closed = db.close_run(&run.id, &end, &fault.unwrap_or_default(), None);
            if let Err(e) = closed.and_then(|()| db.prune_runs("chat", KEPT)) {
                eprintln!("The end of a run was not saved: {e}");
            }
        }
        let w = written.map_err(|f| f.map(|Failure(_, text)| text))?;
        let json = |v: Value| Some(v.to_string());
        Ok(Message {
            thread: slot.thread.clone(),
            content: w.content,
            blocks: json(json!(w.blocks)),
            cites: json(json!(w.cites)),
            trace: json(w.trace),
            run: Some(run.id),
            model: Some(model.id),
            provider: Some(model.provider),
            ms: Some(began.elapsed().as_millis() as i64),
            created_at: now(),
            ..Message::default()
        })
    }

    async fn write(
        self: &Arc<Self>,
        slot: &Slot,
        scope: &In,
        question: &str,
        asked: i64,
        model: &openstyle_db::Model,
        call: &mut Call,
    ) -> Result<Written, Option<Failure>> {
        let turn = &slot.turn;
        let rows = self.db().messages(&slot.thread).map_err(database);
        let rows = rows.map_err(|e| Some(e.into()))?;
        let mut before = read(rows);
        before.retain(|(m, ..)| m.id < asked);
        let before = before.split_off(before.len().saturating_sub(BEFORE));
        let before: Vec<Past> = before
            .into_iter()
            .map(|(m, blocks, _)| Past {
                is_user: m.is_user,
                text: m.content,
                proposes: blocks.iter().any(|b| matches!(b, Block::ActionProposal(_))),
            })
            .collect();

        let mut raw = String::new();
        let mut state: Option<Ready> = None;
        let mut ended = Ended::default();
        let waits = Instant::now();
        // All that is there after a stop: the text, its sources and the record.
        let end = {
            let work = self.work(
                turn, scope, question, &before, model, &mut raw, &mut state, &mut ended, call,
            );
            let mut stop = turn.stop.subscribe();
            tokio::select! {
                biased;
                _ = stop.wait_for(|s| *s) => End0::Stopped,
                () = self.meetings.stops() => End0::Stopped,
                done = work => match done {
                    Ok(()) => End0::Done,
                    Err(f) => End0::Failed(f),
                },
                () = tokio::time::sleep(WHOLE) => {
                    End0::Failed(Failure("deadline_exceeded", "The AI model did not answer in time. Try again.".into()))
                }
            }
        };
        call.raw = Some(raw.clone()).filter(|r| !r.is_empty());
        call.latency_ms = Some(waits.elapsed().as_millis() as i64 - call.queued_ms.unwrap_or(0));
        call.usage = ended.usage;
        call.served = ended.served;
        call.finish = ended.finish.map(Into::into);
        call.finish_raw = ended.finish_raw;
        let stopped = matches!(end, End0::Stopped);
        let (text, asks) = split(&raw);
        let is_cut = ended.fault || ended.finish == Some("length");
        let is_short = is_cut || !matches!(end, End0::Done);
        let text = without_rest(&text, is_short);
        let note = match end {
            End0::Stopped if text.is_empty() => return Err(None),
            End0::Failed(failure) if text.is_empty() => return Err(Some(failure)),
            End0::Stopped => Some("stopped"),
            End0::Failed(_) => Some("cut"),
            End0::Done => is_cut.then_some("cut"),
        };
        // Without this, nothing was written.
        let Some(mut state) = state else {
            return Err(None);
        };
        let mut proposals = vec![];
        if note != Some("stopped") {
            if let Some(targets) = &state.targets {
                let db = self.db();
                let all = asks
                    .iter()
                    .take(CALLS)
                    .map(|raw| changes::proposal(&db, scope, targets, raw));
                proposals.extend(all.filter_map(Result::ok));
            }
            proposals.append(&mut state.proposals);
            proposals = once(proposals);
        }
        let clean = clean(&text, &mut state.sources);
        if clean.text.is_empty() && proposals.is_empty() {
            let text = "The AI model gave no answer. Try again.".into();
            return Err(Some(Failure("empty_answer", text)));
        }
        let labels: Vec<String> = clean.cites.iter().map(|c| c.label.clone()).collect();
        let content = match clean.text.is_empty() {
            true => {
                let all: Vec<&str> = proposals.iter().map(|p| &*p.summary).collect();
                all.join("\n")
            }
            false => clean.text.clone(),
        };
        let mut blocks = vec![];
        if !clean.text.is_empty() {
            blocks.push(Block::Markdown {
                text: clean.text,
                cites: labels.clone(),
            });
        }
        blocks.extend(
            proposals
                .into_iter()
                .map(|p| Block::ActionProposal(p.into())),
        );
        state.steps.push(Step {
            stage: "answer",
            name: state.mode.into(),
            rows: clean.cites.len(),
            ms: call.latency_ms.unwrap_or(0).max(0) as u64,
            note: note.map(Into::into),
        });
        call.parsed = Some(json!({ "content": content, "cites": labels }));
        Ok(Written {
            content,
            blocks,
            labels: labels.len(),
            cites: clean.cites,
            stopped,
            trace: json!({
                "scope": scope.json(),
                "intent": null,
                "router": "skipped",
                "steps": state.steps,
                "calls": 1,
                "sources_dropped": [],
                "history_turns_dropped": state.dropped,
                "source_tokens": state.tokens,
            }),
        })
    }

    #[expect(clippy::too_many_arguments)]
    async fn work(
        &self,
        turn: &Turn,
        scope: &In,
        question: &str,
        before: &[Past],
        model: &openstyle_db::Model,
        raw: &mut String,
        state: &mut Option<Ready>,
        ended: &mut Ended,
        call: &mut Call,
    ) -> Result<(), Failure> {
        let setup = self.ask_setup(model).await?;
        call.params = setup.settings.clone();
        let at = now();
        let context = self.ask_context(scope, question, before, &setup.profile, at);
        let context = context.await?;
        turn.show(|live| live.stage = AskStage::Thinking);
        let with_tools = setup.profile.uses_tools();
        let system = prompt::prompt(
            &dates::iso(at.div_euclid(86_400_000)),
            &context.heading,
            &context.fixed,
            with_tools,
            context.targets.is_some(),
        );
        let (mut lines, dropped) = history(before, &setup.profile);
        let found = js::trim(&context.found);
        let asks = js::trim(question);
        lines.push(Line::user(match found.is_empty() {
            true => asks.to_owned(),
            false => {
                format!("RELEVANT SOURCES FOR THIS QUESTION:\n{found}\n\nUSER QUESTION:\n{asks}")
            }
        }));
        let messages = std::iter::once(json!({ "role": "system", "content": system }));
        call.messages = messages.chain(lines.iter().map(Line::json)).collect();
        let all: Vec<_> = match with_tools {
            true => tools::tools(context.targets.is_some())
                .iter()
                .map(|t| t.spec())
                .collect(),
            false => vec![],
        };
        let profile = &setup.target.profile;
        let name = self.gateway.wire_name(profile)?;
        let mut talk = Talk::new(&Setup {
            provider: &profile.provider,
            model: &name,
            sampling: &setup.target.values.sampling,
            most: setup.most,
            system: &system,
            turns: &lines,
            tools: &all,
        });
        let ready = state.insert(Ready {
            targets: context.targets,
            sources: context.sources,
            steps: context.steps,
            proposals: vec![],
            mode: if with_tools { "agentic" } else { "direct" },
            dropped,
            tokens: estimate(&context.fixed) + estimate(&context.found),
        });

        let waits = Instant::now();
        let _place = self.gateway.place_for_person(&setup.target).await;
        call.queued_ms = Some(waits.elapsed().as_millis() as i64);
        // Between two requests, no other model takes the place of this one.
        let _stays = self.pool.reserve(&profile.model);
        let _ = self.db().start_attempt(&call.run, "ask");
        let mut curtain = Curtain::default();
        let mut written = String::new();
        let mut show = |text: &str, sources: &Sources| {
            if text.is_empty() {
                return;
            }
            written += text;
            // A mark can be complete now. The sources have the order that the saved answer gets.
            let named = text.contains(']').then(|| sources.named(&written));
            let named = named.map(|n| self.ask_sources(&n));
            turn.show(|live| {
                live.text += text;
                live.sources = named.unwrap_or(std::mem::take(&mut live.sources));
            });
        };
        for step in 1.. {
            let mut is_first = true;
            let mut is_long = false;
            let hear = |text: &str| {
                if text.is_empty() || raw.len() > TEXT {
                    is_long |= !text.is_empty();
                    return;
                }
                // What it says before and after a tool are two paragraphs.
                let gap = std::mem::take(&mut is_first) && !raw.is_empty() && !raw.ends_with('\n');
                let text = if gap { &*format!("\n\n{text}") } else { text };
                raw.push_str(text);
                show(&curtain.push(text), &ready.sources);
            };
            let end = self.gateway.talk(&setup.target, &mut talk, hear).await?;
            ended.add(&end);
            if is_long {
                ended.fault = true; // what is there stays, and the page says that it is cut
                break;
            }
            if let Some(fault) = end.fault {
                if raw.is_empty() {
                    return Err(Failure("provider_unavailable", fault));
                }
                break;
            }
            // One more request without the tools, when the model only used them.
            let most = setup.profile.max_steps;
            // A model that got no tools can still write a call. Nothing runs then.
            if end.calls.is_empty() || !with_tools || step > most || step == most && !raw.is_empty()
            {
                break;
            }
            let mut tools = Tools {
                core: self,
                scope,
                targets: ready.targets.as_ref(),
                sources: std::mem::take(&mut ready.sources),
                steps: std::mem::take(&mut ready.steps),
                proposals: std::mem::take(&mut ready.proposals),
            };
            let mut texts = vec![];
            let mut failed = None;
            for (at, one) in end.calls.iter().enumerate() {
                if at >= CALLS {
                    texts.push(format!("Not done: at most {CALLS} calls at once."));
                    continue;
                }
                let what = one.input.as_ref().ok();
                let what = what.and_then(|i| i["query"].as_str().map(|q| js::first(q, 60).into()));
                turn.show(|live| live.stage = AskStage::Searching { what });
                let done = match &one.input {
                    Ok(input) => tools.run(&one.name, input).await,
                    Err(why) => Ok(format!("The input of {} is no JSON: {why}", one.name)),
                };
                match done {
                    Ok(text) => texts.push(text),
                    Err(e) => {
                        failed = Some(e);
                        break;
                    }
                }
            }
            let Tools {
                sources,
                steps,
                proposals,
                ..
            } = tools;
            (ready.sources, ready.steps, ready.proposals) = (sources, steps, proposals);
            if let Some(e) = failed {
                return Err(e.into());
            }
            turn.show(|live| live.stage = AskStage::Thinking);
            talk.results(&texts);
            if step == most {
                talk.no_more_tools();
            }
        }
        show(&curtain.end(), &ready.sources);
        Ok(())
    }

    /// Makes the changes of the last answer at once, when the person always allows them. The answer is saved before.
    fn apply_by_itself(self: &Arc<Self>, thread: &str, scope: &In) {
        let Ok(rows) = self.db().messages(thread) else {
            return;
        };
        let Some((message, blocks, _)) = read(rows).pop() else {
            return;
        };
        let waits = blocks.into_iter().filter_map(|b| match b {
            Block::ActionProposal(p) if p.status == State::Pending => Some(*p),
            _ => None,
        });
        // All checks come before the first change: that one can move a meeting away.
        let all: Vec<_> = waits
            .filter(|p| changes::may_apply(&self.db(), p).unwrap_or(false))
            .map(|p| (self.still_in(scope, &p.action), p))
            .collect();
        for (good, p) in all {
            let done = good.and_then(|()| self.apply(&p.action));
            let end = match &done {
                Ok(()) => (State::Applied, None),
                Err(e) => (State::Failed, Some(e.to_string())),
            };
            // Without this row, the proposal waits for the person.
            if let Err(e) = self.set_proposal(&message, &p.id, end.0, end.1.as_deref(), true) {
                eprintln!("The state of a change was not saved: {e}");
            }
        }
    }
}

enum End0 {
    Done,
    Stopped,
    Failed(Failure),
}

/// What the model gets, kept outside of the work so that a stop leaves it.
struct Ready {
    targets: Option<openstyle_ask::actions::Targets>,
    sources: Sources,
    steps: Vec<Step>,
    proposals: Vec<Proposal>,
    mode: &'static str,
    dropped: usize,
    tokens: u32,
}

/// All requests of one answer together.
#[derive(Default)]
struct Ended {
    usage: Usage,
    served: Option<String>,
    finish: Option<&'static str>,
    finish_raw: Option<String>,
    fault: bool,
}

impl Ended {
    fn add(&mut self, end: &openstyle_providers::talk::Ended) {
        let add = |all: &mut Option<i64>, more: Option<i64>| {
            if let Some(more) = more {
                *all = Some(all.unwrap_or(0) + more);
            }
        };
        let (all, own) = (&mut self.usage, &end.heard.usage);
        add(&mut all.input, own.input);
        add(&mut all.output, own.output);
        add(&mut all.reasoning, own.reasoning);
        add(&mut all.cached, own.cached);
        add(&mut all.cache_write, own.cache_write);
        self.served = end.heard.served.clone().or(self.served.take());
        self.finish = Some(end.heard.finish);
        self.finish_raw = end.heard.finish_raw.clone();
        self.fault |= end.fault.is_some();
    }
}

struct Written {
    content: String,
    blocks: Vec<Block>,
    cites: Vec<Cite>,
    labels: usize,
    trace: Value,
    stopped: bool,
}
