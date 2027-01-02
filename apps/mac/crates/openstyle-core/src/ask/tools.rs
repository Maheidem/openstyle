//! Runs the tools that a model calls (`chat-tools.ts`). Each answer is a text for the model, and each place in it has
//! its mark.

use super::{
    actions,
    context::Step,
    reader::{self, In, Names, Which, clock, day},
};
use crate::{Core, OpenstyleCore, database, search::Within};
use openstyle_ask::{
    actions::{Proposal, Targets},
    cites::{Source, Sources, simple},
    dates,
    tools::tools,
};
use openstyle_db::{Error, index::Piece};
use openstyle_model::CoreError;
use openstyle_providers::{js, re};
use serde_json::Value;
use std::time::Instant;

/// UTF-16 units of one answer, and of one place that the search found.
const ANSWER: usize = 18_000;
/// Of each answer, also of a list and of a summary.
const LONGEST: usize = 40_000;
const PLACE: usize = 1_200;
const WINDOW: i64 = 15 * 60_000;

/// What the tools of one question share.
pub(crate) struct Tools<'a> {
    pub core: &'a Core,
    pub scope: &'a In,
    pub targets: Option<&'a Targets>,
    pub sources: Sources,
    pub steps: Vec<Step>,
    pub proposals: Vec<Proposal>,
}

/// What a tool did: its text, the lines in it, and a note for the record.
struct Did(String, usize, Option<String>);

impl Did {
    /// Nothing was looked at, so the record has nothing.
    fn refused(text: impl Into<String>) -> Result<Result<Self, String>, CoreError> {
        Ok(Err(text.into()))
    }
}

type Done = Result<Result<Did, String>, CoreError>;

fn title(title: &Option<String>) -> &str {
    title.as_deref().unwrap_or("Untitled")
}

/// The dates of a question. `Err`: they make no sense.
fn time(input: &Value) -> Result<Option<(i64, i64)>, ()> {
    let day = |name: &str| input[name].as_str().filter(|t| !t.is_empty());
    let (from, to) = (day("date_from"), day("date_to"));
    if from.is_none() && to.is_none() {
        return Ok(None);
    }
    dates::range(from, to).map(Some).ok_or(())
}

/// At most `most` UTF-16 units.
fn cut(text: String, most: usize) -> String {
    match js::len(&text) <= most {
        true => text,
        false => format!("{}…", js::first(&text, most - 1)),
    }
}

/// Adds entries until the answer is long enough. Of the first one there is always a part.
#[derive(Default)]
struct Entries(Vec<String>, usize);

impl Entries {
    fn push(&mut self, entry: String) -> bool {
        let entry = cut(entry, ANSWER);
        let long = js::len(&entry);
        if !self.0.is_empty() && self.1 + long > ANSWER {
            return false;
        }
        self.1 += long;
        self.0.push(entry);
        true
    }
}

impl Tools<'_> {
    /// An error ends the whole answer. All that the model did wrong is a text for the model.
    pub async fn run(&mut self, name: &str, raw: &Value) -> Result<String, CoreError> {
        let all = tools(self.targets.is_some());
        let Some(tool) = all.iter().find(|t| t.name == name) else {
            let names: Vec<&str> = all.iter().map(|t| &*t.name).collect();
            return Ok(format!(
                "There is no tool '{name}'. Available tools: {}.",
                names.join(", ")
            ));
        };
        let input = match tool.input(raw) {
            Ok(input) => input,
            Err(why) => return Ok(why),
        };
        let began = Instant::now();
        let done = match name {
            "search" => self.search(&input).await,
            "read_meeting" => self.read_meeting(&input),
            "list_meetings" => self.list_meetings(&input),
            "list_items" => self.list_items(&input),
            _ => self.propose(&input),
        };
        Ok(match done? {
            Err(text) => text,
            Ok(Did(text, rows, note)) => {
                self.steps.push(Step {
                    stage: "tool",
                    name: name.into(),
                    rows,
                    ms: began.elapsed().as_millis() as u64,
                    note,
                });
                cut(text, LONGEST)
            }
        })
    }

    fn in_scope(&self) -> Result<Vec<String>, CoreError> {
        reader::meetings(&self.core.db(), self.scope).map_err(database)
    }

    async fn search(&mut self, input: &Value) -> Done {
        let query = input["query"].as_str().unwrap_or_default();
        let wanted = match input["meeting_ids"].as_array() {
            None => None,
            Some(ids) => {
                let all = self.in_scope()?;
                let ids = ids.iter().filter_map(Value::as_str);
                let ids: Vec<String> = ids
                    .filter(|id| all.iter().any(|a| a == id))
                    .map(Into::into)
                    .collect();
                if ids.is_empty() {
                    return Did::refused("None of the requested meeting IDs are in this scope.");
                }
                Some(ids)
            }
        };
        let Ok(time) = time(input) else {
            return Did::refused("Invalid date range. Use YYYY-MM-DD with date_from <= date_to.");
        };
        let most = input["k"].as_u64().unwrap_or(10) as usize;
        let within = match (wanted.as_deref(), self.scope) {
            (Some([one]), _) => Within::Meeting(one.clone()),
            (_, In::Meeting(id)) => Within::Meeting(id.clone()),
            (_, In::Folder(id)) => Within::Folder(id.clone()),
            _ => Within::All,
        };
        let kind = input["kind"].as_str();
        let read = |pieces: Vec<Piece>| {
            let fits = |p: &Piece| {
                ["transcript", "summary"].contains(&&*p.kind)
                    && kind.is_none_or(|k| k == p.kind)
                    && wanted.as_ref().is_none_or(|w| w.contains(&p.meeting))
            };
            let mut all = vec![];
            for piece in pieces.into_iter().filter(fits) {
                let text = self.core.text_of(&piece, PLACE)?;
                if !js::trim(&text).is_empty() {
                    all.push((piece, text));
                }
            }
            Ok::<_, CoreError>(all)
        };
        let near = self.core.near(query, &within, time, most).await?;
        let mut found = read(near.map(|(pieces, _)| pieces).unwrap_or_default())?;
        if found.is_empty() {
            let only = wanted.as_deref();
            found = read(self.core.worded(query, &within, only, time, most)?)?;
        }
        let mut out = Entries::default();
        let db = self.core.db();
        for (piece, text) in found {
            let Some(about) = db.ask_about(&piece.meeting).map_err(database)? else {
                continue;
            };
            let mut who = vec![];
            if let Some(start) = piece.start_ms.filter(|_| piece.kind == "transcript") {
                let names = Names::new(&db, &piece.meeting).map_err(database)?;
                let end = piece.end_ms.unwrap_or(start);
                let said = db.ask_voices(&piece.meeting, start, end);
                who = names.speakers(&said.map_err(database)?);
            }
            let at = piece.start_ms.map(|ms| format!(" @{}", clock(ms)));
            let who = match who.is_empty() {
                true => String::new(),
                false => format!(", speakers: {}", who.join(", ")),
            };
            let label = self.sources.add(Source {
                label: String::new(),
                kind: if piece.kind == "summary" {
                    "summary"
                } else {
                    "transcript"
                },
                meeting: piece.meeting,
                title: about.title.clone(),
                started_at: about.at,
                start_ms: piece.start_ms,
                end_ms: piece.end_ms,
                item: None,
                text: text.clone(),
                shown: None,
            });
            let entry = format!(
                "[{label}] \"{}\" ({}{}{who})\n{text}",
                title(&about.title),
                day(about.at),
                at.unwrap_or_default(),
            );
            if !out.push(entry) {
                break;
            }
        }
        let text = match out.0.is_empty() {
            true => "No passages matched this query. Try broader terms or list_meetings.".into(),
            false => out.0.join("\n\n"),
        };
        let note = js::first(query, 80).to_owned();
        Ok(Ok(Did(text, out.0.len(), Some(note))))
    }

    fn read_meeting(&mut self, input: &Value) -> Done {
        let id = input["meeting_id"].as_str().unwrap_or_default();
        if !self.in_scope()?.iter().any(|m| m == id) {
            return Did::refused("That meeting is outside the current scope.");
        }
        let db = self.core.db();
        let Some(about) = db.ask_about(id).map_err(database)? else {
            return Did::refused("Meeting not found.");
        };
        let source = |kind, start_ms, end_ms, text: &str, shown| Source {
            label: String::new(),
            kind,
            meeting: id.into(),
            title: about.title.clone(),
            started_at: about.at,
            start_ms,
            end_ms,
            item: None,
            text: text.into(),
            shown,
        };
        if input["part"].as_str() != Some("transcript") {
            let Some(told) = reader::told(&db, &about).map_err(database)? else {
                return Did::refused("This meeting has no summary. Try part=transcript.");
            };
            let source = source("summary", None, None, &told.text, Some(told.shown()));
            let label = self.sources.add(source);
            let text = format!(
                "[{label}] \"{}\" ({}):\n{}",
                title(&about.title),
                day(about.at),
                told.text
            );
            return Ok(Ok(Did(text, 1, Some("summary".into()))));
        }
        let minute = input["from_minute"].as_f64().unwrap_or(0.0);
        let from = js::round(minute * 60_000.0) as i64;
        let to = from.saturating_add(WINDOW);
        let blocks = reader::blocks(&db, id, Some((from, to))).map_err(database)?;
        if blocks.is_empty() {
            return Did::refused(format!(
                "No transcript segments found from minute {minute}."
            ));
        }
        let mut out = Entries::default();
        for b in blocks {
            let source = source(
                "transcript",
                Some(b.start_ms),
                Some(b.end_ms),
                &b.text,
                None,
            );
            let label = self.sources.add(source);
            self.sources.turns.insert(label.clone(), b.turns);
            if !out.push(format!("[{label}] ({})\n{}", clock(b.start_ms), b.text)) {
                break;
            }
        }
        let mut text = out.0.join("\n\n");
        if db.ask_end(id).map_err(database)? > to {
            let next = to.div_euclid(60_000) + i64::from(to.rem_euclid(60_000) > 0);
            text += &format!(
                "\n\n(More transcript available: call read_meeting with from_minute={next})"
            );
        }
        let note = format!("transcript@{minute}m");
        Ok(Ok(Did(text, out.0.len(), Some(note))))
    }

    fn list_meetings(&mut self, input: &Value) -> Done {
        let Ok(time) = time(input) else {
            return Did::refused("Invalid date range. Use YYYY-MM-DD.");
        };
        let who = input["participant"].as_str().filter(|w| !w.is_empty());
        let who = who.map(simple);
        let most = input["limit"].as_u64().unwrap_or(30) as usize;
        let all = self.in_scope()?;
        let db = self.core.db();
        let line = |id: &String| -> Result<Option<String>, Error> {
            let Some(about) = db.ask_about(id)? else {
                return Ok(None);
            };
            let at = about.at.unwrap_or(0);
            if time.is_some_and(|(from, to)| at < from || at >= to) {
                return Ok(None);
            }
            let names = reader::names(&db, id)?;
            let is_there = |w: &String| names.iter().any(|n| simple(n).contains(w));
            if !who.as_ref().is_none_or(is_there) {
                return Ok(None);
            }
            let overview = reader::told(&db, &about)?.map(|t| t.overview);
            let overview = overview.filter(|o| !o.is_empty()).map(|o| {
                let line = re!(r"\s+", "").replace_all(&o, |_| " ".into());
                format!(" — {}", js::first(&line, 140))
            });
            let names = match names.is_empty() {
                true => String::new(),
                false => format!(" | speakers: {}", names.join(", ")),
            };
            Ok(Some(format!(
                "- id={id} | {} | \"{}\"{names}{}",
                day(about.at),
                title(&about.title),
                overview.unwrap_or_default()
            )))
        };
        let lines = all.iter().rev().filter_map(|id| line(id).transpose());
        let lines: Vec<String> = lines
            .take(most)
            .collect::<Result<_, _>>()
            .map_err(database)?;
        let text = match lines.len() {
            0 => "No meetings matched those filters.".into(),
            n => format!("{n} meeting(s):\n{}", lines.join("\n")),
        };
        Ok(Ok(Did(text, lines.len(), None)))
    }

    fn list_items(&mut self, input: &Value) -> Done {
        let mut all = self.in_scope()?;
        if let Some(ids) = input["meeting_ids"].as_array() {
            let ids = ids.iter().filter_map(Value::as_str);
            let ids = ids.filter(|id| all.iter().any(|a| a == id));
            all = ids.map(Into::into).collect();
        }
        let which = match input["status"].as_str() {
            Some("done") => Which::Done,
            Some("all") => Which::All,
            _ => Which::Open,
        };
        let most = input["limit"].as_u64().unwrap_or(25) as usize;
        let (kind, owner) = (input["kind"].as_str(), input["owner"].as_str());
        let items = reader::items(&self.core.db(), &all, kind, which, owner, most);
        let mut lines = vec![];
        for item in items.map_err(database)? {
            let owner = item.owner.filter(|o| !o.is_empty());
            let by = owner.as_ref().map_or(String::new(), |o| format!(" ({o})"));
            let label = self.sources.add(Source {
                label: String::new(),
                kind: "item",
                meeting: item.meeting,
                title: item.title.clone(),
                started_at: item.at,
                start_ms: None,
                end_ms: None,
                item: None,
                text: format!("{}: {}{by}", item.kind, item.text),
                shown: None,
            });
            let more = [
                ("owner", owner),
                ("due", item.due),
                ("reason", item.reason),
                ("blocked by", item.blocked_by),
            ];
            let more = more
                .into_iter()
                .filter_map(|(name, text)| Some((name, text.filter(|t| !t.is_empty())?)));
            let state = if item.is_done { "done" } else { "open" };
            let all = std::iter::once(state.to_owned())
                .chain(more.map(|(name, text)| format!("{name}: {text}")));
            lines.push(format!(
                "[{label}] [{}] {} ({}) — \"{}\" {}",
                item.kind,
                item.text,
                all.collect::<Vec<_>>().join("; "),
                title(&item.title),
                day(item.at)
            ));
        }
        let text = match lines.is_empty() {
            true => "No items matched those filters.".into(),
            false => lines.join("\n"),
        };
        Ok(Ok(Did(text, lines.len(), None)))
    }

    /// Nothing changes here: the person says yes first.
    fn propose(&mut self, input: &Value) -> Done {
        let Some(targets) = self.targets else {
            return Did::refused("This question asks for no change.");
        };
        let found = actions::proposal(&self.core.db(), self.scope, targets, input);
        Ok(Ok(match found {
            Err(why) => Did(format!("Error: {why}"), 0, Some(why)),
            Ok(proposal) => {
                let text = format!("Proposed: {}", proposal.summary);
                self.proposals.push(proposal);
                let kind = input["type"].as_str().unwrap_or_default();
                Did(text, 1, Some(kind.into()))
            }
        }))
    }
}

impl OpenstyleCore {
    /// What the tools give a model for these calls, for the comparison with the Electron app.
    pub async fn ask_tools(
        &self,
        scope: &Value,
        question: &str,
        calls: &[(&str, Value)],
    ) -> Result<Value, CoreError> {
        let scope = In::of(scope)?;
        let targets = actions::targets(&self.0.db(), &scope, question).map_err(database)?;
        let mut tools = Tools {
            core: &self.0,
            scope: &scope,
            targets: Some(&targets),
            sources: Sources::default(),
            steps: vec![],
            proposals: vec![],
        };
        let mut texts = vec![];
        for (name, input) in calls {
            texts.push(tools.run(name, input).await?);
        }
        let steps = tools.steps.iter().map(|s| (&s.name, s.rows, &s.note));
        Ok(serde_json::json!({
            "texts": texts, "steps": steps.collect::<Vec<_>>(), "cites": tools.sources.cites(),
            "proposed": tools.proposals.iter().map(|p| &p.summary).collect::<Vec<_>>(),
        }))
    }
}
