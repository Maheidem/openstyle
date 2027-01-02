//! What the model reads before it answers (`context-builder.ts`). A part stays the same for all questions of a scope, so
//! a local model keeps it in its memory. The other part is for this question: what the search found, the summaries of
//! the dates and the names in the question, and the open items.

use super::reader::{self, In, Item, Names, Told, Which, clock, day, one_line};
use crate::{
    Core, database,
    search::{Ask as Question, Scope, Way, Within},
};
use openstyle_ask::{
    actions::{self, Past, Targets},
    cites::{Source, Sources, simple},
    dates,
    profile::Profile,
};
use openstyle_db::{Db, Error, ask::About, index::Find, index::Piece};
use openstyle_model::CoreError;
use openstyle_providers::{budget::estimate, js, re};
use serde::Serialize;
use std::{collections::HashSet, time::Instant};

/// UTF-16 units of a place that the search found, and the places that the second model looks at.
const PLACE: usize = 1_200;
const ANSWERS: usize = 24;

/// What the app did before the answer, for the record.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Step {
    pub stage: &'static str,
    pub name: String,
    pub rows: usize,
    pub ms: u64,
    pub note: Option<String>,
}

pub struct Context {
    /// The scope in words.
    pub heading: String,
    pub fixed: String,
    /// For this question.
    pub found: String,
    pub sources: Sources,
    pub steps: Vec<Step>,
    /// Only when the question asks for a change.
    pub targets: Option<Targets>,
}

/// A place of a transcript or of a summary.
pub struct Place {
    pub kind: &'static str,
    pub meeting: String,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub text: String,
    pub turns: Vec<(i64, String)>,
}

const SMALL_WORDS: &str = "a an the of for in on at to is are was were be been do does did can could would should will what whats who whom when where which how why and or but so if about with from o a os as de da do dos das em no na nos nas um uma que e por para com qual quais quem como onde quando porque";

fn keywords(text: &str) -> Vec<String> {
    let words = re!(r"[^\p{L}\p{N}-]+", "u").split(text).into_iter();
    let words = words.filter(|w| js::len(w) > 2);
    let words = words.filter(|w| {
        let word = simple(w);
        !SMALL_WORDS.split(' ').any(|s| s == word)
    });
    words.map(Into::into).collect()
}

/// A short question, or one that points back, gets words of the questions before it. Only for the search.
pub fn search_words(question: &str, before: &[&str]) -> String {
    let question = js::trim(question);
    let first = re!(
        r"\b(first|earlier|initial|original|back to|primeira|anterior|inicial|voltando)\b",
        "iu"
    )
    .test(question);
    let back = re!(
        r"\b(that|this|it|they|them|those|these|isso|isto|esse|essa|disso|dele|dela|eso|esto|cela|ca|dies|das|questo|quello)\b|それ|これ",
        "iu"
    );
    if js::words(question).len() > 10 && !back.test(question) && !first {
        return question.into();
    }
    let before: Vec<&str> = before
        .iter()
        .copied()
        .filter(|b| js::trim(b) != question)
        .collect();
    let (mut all, mut seen): (Vec<String>, HashSet<String>) = (vec![], HashSet::new());
    let mut add = |text: &str| {
        let mut added = 0;
        for word in keywords(text) {
            let key = simple(&word);
            if added < 6 && !key.is_empty() && seen.insert(key) {
                all.push(word);
                added += 1;
            }
        }
    };
    let (Some(oldest), Some(newest)) = (before.first(), before.last()) else {
        return question.into();
    };
    if first || before.len() >= 2 {
        add(oldest);
    }
    add(newest);
    if all.is_empty() {
        return question.into();
    }
    all.truncate(12);
    js::first(&format!("{question} {}", all.join(" ")), 320).into()
}

fn cut(text: &str, most: usize) -> String {
    let text = one_line(text);
    match js::len(&text) <= most {
        true => text,
        false => format!("{}…", js::first(&text, most - 1)),
    }
}

fn some(text: &Option<String>) -> Option<&str> {
    text.as_deref().filter(|t| !t.is_empty())
}

fn title(about: &About) -> &str {
    about.title.as_deref().unwrap_or("Untitled")
}

/// As much of the text as these tokens have room for.
fn fit(text: String, tokens: usize) -> String {
    if estimate(&text) as usize <= tokens {
        return text;
    }
    let (mut good, mut bad) = (0, js::len(&text));
    while bad - good > 1 {
        let half = (good + bad) / 2;
        match estimate(js::first(&text, half)) as usize + 2 <= tokens {
            true => good = half,
            false => bad = half,
        }
    }
    format!("{}…", js::first(&text, good))
}

/// The blocks for this question, up to the budget. Of the first one there is always a part.
struct Found {
    parts: Vec<String>,
    used: usize,
    most: usize,
}

impl Found {
    fn push(&mut self, block: String) -> bool {
        let block = match self.parts.is_empty() {
            true => fit(block, self.most.saturating_sub(2)),
            false => block,
        };
        let cost = estimate(&block) as usize + 2;
        if !self.parts.is_empty() && self.used + cost > self.most {
            return false;
        }
        self.used += cost;
        self.parts.push(block);
        true
    }
}

/// The work on one question. It holds no lock: the database comes with each step.
struct Builder<'q> {
    question: &'q str,
    now: i64,
    profile: &'q Profile,
    sources: Sources,
    steps: Vec<Step>,
}

impl Builder<'_> {
    fn source(
        &mut self,
        kind: &'static str,
        about: &About,
        text: &str,
        time: Option<(i64, Option<i64>)>,
        shown: Option<String>,
    ) -> String {
        self.sources.add(Source {
            label: String::new(),
            kind,
            meeting: about.id.clone(),
            title: about.title.clone(),
            started_at: about.at,
            start_ms: time.map(|t| t.0),
            end_ms: time.and_then(|t| t.1),
            item: None,
            text: text.into(),
            shown,
        })
    }

    fn summary_label(&self, meeting: &str) -> Option<String> {
        let known = self
            .sources
            .all()
            .iter()
            .find(|s| s.kind == "summary" && s.meeting == meeting);
        known.map(|s| s.label.clone())
    }

    /// `None`: there is no summary.
    fn summary(&mut self, db: &Db, meeting: &str) -> Result<Option<String>, Error> {
        let Some(about) = db.ask_about(meeting)? else {
            return Ok(None);
        };
        let Some(told) = reader::told(db, &about)? else {
            return Ok(None);
        };
        let Told { text, .. } = &told;
        let label = match self.summary_label(meeting) {
            Some(label) => label,
            None => self.source("summary", &about, text, None, Some(told.shown())),
        };
        let day = day(about.at);
        let day = if day.is_empty() {
            day
        } else {
            format!(" ({day})")
        };
        Ok(Some(format!(
            "[{label}] Summary of \"{}\"{day}:\n{text}",
            title(&about)
        )))
    }

    fn block(&mut self, about: &About, block: reader::Block) -> String {
        let label = self.source(
            "transcript",
            about,
            &block.text,
            Some((block.start_ms, Some(block.end_ms))),
            None,
        );
        self.sources.turns.insert(label.clone(), block.turns);
        format!("[{label}] ({})\n{}", clock(block.start_ms), block.text)
    }

    fn place(&mut self, db: &Db, place: Place) -> Result<Option<String>, Error> {
        let Some(about) = db.ask_about(&place.meeting)? else {
            return Ok(None);
        };
        let time = place.start_ms.map(|s| (s, place.end_ms));
        let label = self.source(place.kind, &about, &place.text, time, None);
        if !place.turns.is_empty() {
            self.sources.turns.insert(label.clone(), place.turns);
        }
        let day = day(about.at);
        let when = place
            .start_ms
            .map_or(String::new(), |s| format!(" @{}", clock(s)));
        let day = if day.is_empty() {
            day
        } else {
            format!(" ({day}{when})")
        };
        Ok(Some(format!(
            "[{label}] \"{}\"{day}:\n{}",
            title(&about),
            place.text
        )))
    }

    /// The meetings of the dates in the question, and the first summaries that are not there yet.
    fn dates(
        &mut self,
        db: &Db,
        meetings: &[String],
        there: &HashSet<String>,
        found: &mut Found,
    ) -> Result<(), Error> {
        let Some((from, to)) =
            dates::of_text(self.question, self.now).filter(|_| !meetings.is_empty())
        else {
            return Ok(());
        };
        let Some(range) = dates::range(Some(&from), Some(&to)) else {
            return Ok(());
        };
        let all = db.ask_between(meetings, range.0, range.1)?;
        if all.is_empty() {
            found.push(format!(
                "MEETINGS IN DATE RANGE ({from} to {to}): none (total 0)."
            ));
            return Ok(());
        }
        let mut lines = vec![];
        for id in &all {
            let Some(about) = db.ask_about(id)? else {
                continue;
            };
            let line = format!("{} \"{}\"", day(about.at), title(&about));
            let label = match self.summary_label(id) {
                Some(label) => label,
                None => self.source("summary", &about, &line, None, None),
            };
            lines.push(format!("- [{label}] {line}"));
        }
        found.push(format!(
            "MEETINGS IN DATE RANGE ({from} to {to}, total {}):\n{}",
            all.len(),
            lines.join("\n")
        ));
        let mut added = 0;
        for id in all.iter().filter(|id| !there.contains(*id)) {
            if added == 4 {
                break;
            }
            if let Some(block) = self.summary(db, id)? {
                if !found.push(block) {
                    break;
                }
                added += 1;
            }
        }
        Ok(())
    }

    fn item(&mut self, item: Item) -> String {
        let part = |name: &str, text: &Option<String>| {
            some(text).map_or(String::new(), |t| format!(" ({name}: {t})"))
        };
        let of = some(&item.title).map_or(String::new(), |t| format!(" — {t}"));
        let body = format!(
            "[{}] {}{}{}{of}",
            item.kind,
            item.text,
            part("owner", &item.owner),
            part("due", &item.due)
        );
        let label = self.sources.add(Source {
            label: String::new(),
            kind: "item",
            meeting: item.meeting,
            title: item.title,
            started_at: item.at,
            start_ms: None,
            end_ms: None,
            item: None,
            text: body.clone(),
            shown: None,
        });
        format!("- [{label}] {body}")
    }

    /// The open items, and the decisions when the question is about them.
    fn items(
        &mut self,
        db: &Db,
        scope: &In,
        meetings: &[String],
        found: &mut Found,
    ) -> Result<(), Error> {
        if meetings.is_empty() {
            return Ok(());
        }
        let person = named(self.question, &reader::people(db, scope)?);
        let asks = re!(
            r"\b(actions?|tasks?|todos?|open|pending|decis[iío]|decid|taref|pend[eê]nc|abert|pergunt|questions?|status|stand|p[eé])",
            "iu"
        );
        if *scope == In::All && person.is_none() && !asks.test(self.question) {
            return Ok(());
        }
        if re!(r"\b(decis[iío]|decid)", "iu").test(self.question) {
            let all = reader::items(db, meetings, Some("decision"), Which::All, None, 30)?;
            if !all.is_empty() {
                let lines: Vec<String> = all.into_iter().map(|i| self.item(i)).collect();
                found.push(format!("DECISIONS IN SCOPE:\n{}", lines.join("\n")));
            }
        }
        let all = reader::items(db, meetings, None, Which::Open, person.as_deref(), 25)?;
        if !all.is_empty() {
            let title = match (&person, scope) {
                (Some(person), _) => format!("OPEN ITEMS FOR {}:", person.to_uppercase()),
                (None, In::Folder(_)) => "OPEN ITEMS IN FOLDER:".into(),
                _ => "OPEN ITEMS:".into(),
            };
            let lines: Vec<String> = all.into_iter().map(|i| self.item(i)).collect();
            found.push(format!("{title}\n{}", lines.join("\n")));
        }
        Ok(())
    }

    fn step(&mut self, name: &str, rows: usize, began: Instant, note: String) {
        self.steps.push(Step {
            stage: "tool",
            name: name.into(),
            rows,
            ms: began.elapsed().as_millis() as u64,
            note: Some(note),
        });
    }

    fn found(&self) -> Found {
        Found {
            parts: vec![],
            used: 0,
            most: self.profile.dynamic_budget,
        }
    }
}

/// The person whose name is in the question: all of it, or a longer word of it.
fn named(question: &str, people: &[String]) -> Option<String> {
    let question = simple(question);
    let words: HashSet<&str> = question.split(' ').collect();
    let is_there = |name: &&String| {
        let name = simple(name);
        !name.is_empty()
            && (question.contains(&name)
                || name
                    .split(' ')
                    .any(|w| js::len(w) >= 4 && words.contains(w)))
    };
    people
        .iter()
        .filter(|_| !question.is_empty())
        .find(is_there)
        .cloned()
}

impl Core {
    /// What the search finds for a question. Without the model of the search, only with the words.
    pub(crate) async fn places(
        &self,
        text: &str,
        within: Within,
        most: usize,
    ) -> Result<(Vec<Place>, String), CoreError> {
        if let Some((pieces, sorted)) = self.near(text, &within, None, most).await? {
            let places = self.read_places(pieces)?;
            if !places.is_empty() {
                let how = if sorted { "ok" } else { "unavailable" };
                return Ok((places, format!("hybrid:{how}")));
            }
        }
        let places = self.read_places(self.worded(text, &within, None, None, most)?)?;
        let how = if places.is_empty() {
            "none"
        } else {
            "fts_fallback"
        };
        Ok((places, how.into()))
    }

    /// The places that are near in their meaning, or have the words, and whether the second model sorted them.
    /// `None`: this search does not work now.
    pub(crate) async fn near(
        &self,
        text: &str,
        within: &Within,
        time: Option<(i64, i64)>,
        most: usize,
    ) -> Result<Option<(Vec<Piece>, bool)>, CoreError> {
        let scope = Scope {
            within: within.clone(),
            time,
            ..Scope::default()
        };
        let way = Way::NearAndWords { answers: ANSWERS };
        match self.find(Question::Text(text), &scope, way, most).await {
            Ok(hits) => {
                let sorted = hits.iter().any(|h| h.answers.is_some());
                Ok(Some((hits.into_iter().map(|h| h.piece).collect(), sorted)))
            }
            Err(CoreError::Cancelled) => Err(CoreError::Cancelled),
            Err(_) => Ok(None),
        }
    }

    /// The places with the words of the text. It needs no model.
    pub(crate) fn worded(
        &self,
        text: &str,
        within: &Within,
        only: Option<&[String]>,
        time: Option<(i64, i64)>,
        most: usize,
    ) -> Result<Vec<Piece>, CoreError> {
        let db = self.db();
        let (mut only, mut folders) = (only.map(<[String]>::to_vec), None);
        match within {
            Within::Meeting(id) => only = Some(vec![id.clone()]),
            Within::Folder(id) => {
                let all = db.folder_with_inner(id).map_err(database)?;
                folders = Some(all.unwrap_or_else(|| vec![id.clone()]));
            }
            Within::OnlyFolder(id) => folders = Some(vec![id.clone()]),
            Within::NoFolder => folders = Some(vec![String::new()]),
            Within::All => {}
        }
        if time.is_some() {
            let mut some = db.meetings_with(&[], time).map_err(database)?;
            some.retain(|id| only.as_ref().is_none_or(|o| o.contains(id)));
            only = Some(some);
        }
        let find = Find {
            model: "",
            count: most,
            only: only.as_deref(),
            not: &[],
        };
        let query = openstyle_search::query::fts(text);
        db.with_words(&query, folders.as_deref(), &find)
            .map_err(database)
    }

    fn read_places(&self, pieces: Vec<Piece>) -> Result<Vec<Place>, CoreError> {
        let mut all = vec![];
        for piece in pieces {
            let kind = match &*piece.kind {
                "transcript" => "transcript",
                "summary" => "summary",
                _ => continue,
            };
            let mut turns = vec![];
            if kind == "transcript" {
                let db = self.db();
                let names = Names::new(&db, &piece.meeting).map_err(database)?;
                let ids: Vec<String> = serde_json::from_str(&piece.segments).unwrap_or_default();
                for id in ids {
                    let said = db.ask_segment(&piece.meeting, &id).map_err(database)?;
                    turns.extend(said.and_then(|s| Some((s.start_ms, names.line(&s)?))));
                }
            }
            let text = match turns.is_empty() {
                true => self.text_of(&piece, PLACE)?,
                false => {
                    let lines: Vec<&str> = turns.iter().map(|(_, t)| &**t).collect();
                    js::first(&lines.join("\n"), PLACE).into()
                }
            };
            if !js::trim(&text).is_empty() {
                all.push(Place {
                    kind,
                    meeting: piece.meeting,
                    start_ms: piece.start_ms,
                    end_ms: piece.end_ms,
                    text,
                    turns,
                });
            }
        }
        Ok(all)
    }

    /// `before`: this conversation, the oldest message first.
    pub(crate) async fn ask_context(
        &self,
        scope: &In,
        question: &str,
        before: &[Past],
        profile: &Profile,
        now: i64,
    ) -> Result<Context, CoreError> {
        let work = Builder {
            question,
            now,
            profile,
            sources: Sources::default(),
            steps: vec![],
        };
        let asked: Vec<&str> = before
            .iter()
            .filter(|m| m.is_user)
            .map(|m| &*m.text)
            .collect();
        let words = search_words(question, &asked);
        let mut context = match scope {
            In::Meeting(id) => self.one_meeting(work, id, &words).await,
            In::Folder(id) => self.one_folder(work, id, &words).await,
            In::All => self.all_meetings(work, &words).await,
        }?;
        if actions::asks(question, before) {
            let targets = super::actions::targets(&self.db(), scope, question).map_err(database)?;
            let found = js::trim(&context.found);
            let found = (!found.is_empty()).then_some(found);
            let text = targets.text(profile.uses_tools());
            let all: Vec<&str> = found.into_iter().chain([&*text]).collect();
            context.found = all.join("\n\n");
            context.targets = Some(targets);
        }
        // Only with very long titles, descriptions or summaries.
        let most = profile
            .static_transcript_budget
            .max(profile.static_folder_budget);
        context.fixed = fit(context.fixed, most + most / 2);
        Ok(context)
    }

    async fn one_meeting(
        &self,
        mut work: Builder<'_>,
        id: &str,
        words: &str,
    ) -> Result<Context, CoreError> {
        let began = Instant::now();
        let read = |work: &mut Builder| -> Result<_, Error> {
            let db = self.db();
            let about = db.ask_about(id)?;
            let name = about
                .as_ref()
                .and_then(|a| a.title.as_deref())
                .map(js::trim);
            let name = name
                .filter(|t| !t.is_empty())
                .unwrap_or("Untitled meeting")
                .to_owned();
            let date = day(about.as_ref().and_then(|a| a.at));
            let date = if date.is_empty() {
                date
            } else {
                format!(" ({date})")
            };
            let mut lines = vec![format!("Meeting: \"{name}\"{date}")];
            if let Some(ms) = about
                .as_ref()
                .and_then(|a| a.duration_ms)
                .filter(|ms| *ms != 0)
            {
                lines.push(format!(
                    "Duration: {} min",
                    js::round(ms as f64 / 60_000.0).max(1.0)
                ));
            }
            let folder = about.as_ref().and_then(|a| a.folder.as_deref());
            let folder = folder.map(|f| {
                db.ask_folders()
                    .map(|all| all.into_iter().find(|(id, ..)| id == f))
            });
            if let Some((_, name, description, _)) = folder.transpose()?.flatten() {
                let about =
                    some(&description).map_or(String::new(), |d| format!(" — {}", cut(d, 240)));
                lines.push(format!("Folder: \"{name}\"{about}"));
            }
            let owner = db.setting("owner_name")?.unwrap_or_default();
            if !js::trim(&owner).is_empty() {
                lines.push(format!("Recording owner (\"Me\"): {}", js::trim(&owner)));
            }
            let guests = about.as_ref().map(reader::guests).unwrap_or_default();
            if !guests.is_empty() {
                lines.push(format!("Calendar attendees: {}", guests.join(", ")));
            }
            let speakers = reader::speakers(&db, id)?;
            if !speakers.is_empty() {
                lines.push(format!("Participants: {}", speakers.join(", ")));
            }
            let mut fixed = vec![lines.join("\n")];
            let summary = work.summary(&db, id)?;
            fixed.extend(summary.clone());
            Ok((
                about,
                name,
                date,
                fixed,
                summary,
                reader::blocks(&db, id, None)?,
            ))
        };
        let (about, name, date, mut fixed, summary, blocks) = read(&mut work).map_err(database)?;
        let heading = format!("Meeting \"{name}\"{date}");
        let mut found = String::new();
        let size = summary.as_deref().map_or(0, |s| estimate(s) as usize)
            + blocks
                .iter()
                .map(|b| estimate(&b.text) as usize + 14)
                .sum::<usize>();
        if let Some(about) = about.filter(|_| !blocks.is_empty()) {
            if size <= work.profile.static_transcript_budget {
                let count = blocks.len();
                let all: Vec<String> = blocks.into_iter().map(|b| work.block(&about, b)).collect();
                fixed.push(format!("FULL TRANSCRIPT:\n{}", all.join("\n\n")));
                work.step(
                    "load_full_meeting",
                    count,
                    began,
                    format!("{size} est. tokens"),
                );
            } else {
                let began = Instant::now();
                let (places, how) = self
                    .places(words, Within::Meeting(id.into()), work.profile.retrieve_k)
                    .await?;
                let (mut all, mut used) = (vec![], 0);
                let most = work.profile.dynamic_budget;
                let mut add = |block: String| {
                    let block = if all.is_empty() {
                        fit(block, most)
                    } else {
                        block
                    };
                    let cost = estimate(&block) as usize;
                    let fits = all.is_empty() || used + cost <= most;
                    if fits {
                        used += cost;
                        all.push(block);
                    }
                    fits
                };
                let mut any = false;
                for place in places {
                    if summary.is_some() && place.kind == "summary" {
                        continue;
                    }
                    let block = work.place(&self.db(), place).map_err(database)?;
                    if let Some(block) = block {
                        any = true;
                        if !add(block) {
                            break;
                        }
                    }
                }
                if !any {
                    // The index does not have it yet: the start and the end.
                    let last = blocks.len().saturating_sub(4);
                    let ends = blocks[..blocks.len().min(4)].iter().chain(&blocks[last..]);
                    for b in ends.cloned().collect::<Vec<_>>() {
                        if !add(work.block(&about, b)) {
                            break;
                        }
                    }
                }
                let count = all.len();
                if count > 0 {
                    found = format!(
                        "RELEVANT TRANSCRIPT PASSAGES FOR THIS QUESTION:\n{}",
                        all.join("\n\n")
                    );
                }
                work.step("search_meeting", count, began, how);
            }
        }
        Ok(Context {
            heading,
            fixed: fixed.join("\n\n"),
            found,
            sources: work.sources,
            steps: work.steps,
            targets: None,
        })
    }

    async fn one_folder(
        &self,
        mut work: Builder<'_>,
        id: &str,
        words: &str,
    ) -> Result<Context, CoreError> {
        let began = Instant::now();
        let scope = In::Folder(id.into());
        let read = |work: &mut Builder| -> Result<_, Error> {
            let db = self.db();
            let folder = db.ask_folders()?.into_iter().find(|(f, ..)| f == id);
            let (name, description) = folder.map_or(("Folder".into(), None), |(_, n, d, _)| (n, d));
            let meetings = reader::meetings(&db, &scope)?;
            let newest: Vec<String> = meetings.iter().rev().cloned().collect();
            let about = some(&description).map_or(String::new(), |d| format!("\nDescription: {d}"));
            let mut fixed = vec![format!(
                "Folder \"{name}\" ({} meetings){about}",
                meetings.len()
            )];
            let (mut lines, mut titles) = (vec![], vec![]);
            for id in newest.iter().take(40) {
                let Some(about) = db.ask_about(id)? else {
                    continue;
                };
                let told = reader::told(&db, &about)?;
                let who = reader::names(&db, id)?;
                let title = about
                    .title
                    .as_deref()
                    .map(js::trim)
                    .filter(|t| !t.is_empty())
                    .unwrap_or("Untitled");
                titles.push((id.clone(), simple(title)));
                let gist = told
                    .filter(|t| !t.overview.is_empty())
                    .map_or(String::new(), |t| format!(" — {}", cut(&t.overview, 140)));
                let who = if who.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", who[..who.len().min(5)].join(", "))
                };
                lines.push(format!("- {} \"{title}\"{who}{gist}", day(about.at)));
            }
            if !lines.is_empty() {
                fixed.push(format!(
                    "MEETINGS IN FOLDER (newest first):\n{}",
                    lines.join("\n")
                ));
            }
            let mut there = HashSet::new();
            if (1..=10).contains(&newest.len()) {
                let (mut used, mut all) = (0, vec![]);
                for id in &newest {
                    let Some(block) = work.summary(&db, id)? else {
                        continue;
                    };
                    let cost = estimate(&block) as usize;
                    if used + cost > work.profile.static_folder_budget {
                        break;
                    }
                    used += cost;
                    all.push(block);
                    there.insert(id.clone());
                }
                if !all.is_empty() {
                    fixed.push(format!("MEETING SUMMARIES:\n{}", all.join("\n\n")));
                }
            }
            Ok((name, meetings, newest, fixed, titles, there))
        };
        let (name, meetings, newest, fixed, titles, there) = read(&mut work).map_err(database)?;
        let (places, how) = self
            .places(words, Within::Folder(id.into()), work.profile.retrieve_k)
            .await?;
        let count = places.len();
        let rest = |work: &mut Builder| -> Result<Found, Error> {
            let db = self.db();
            let mut found = work.found();
            for place in places {
                if let Some(block) = work.place(&db, place)?
                    && !found.push(block)
                {
                    break;
                }
            }
            work.dates(&db, &meetings, &there, &mut found)?;
            let question = simple(work.question);
            let named = titles.iter().filter(|(id, title)| {
                !there.contains(id) && js::len(title) >= 4 && question.contains(title)
            });
            let mut more: Vec<&String> = named.map(|(id, _)| id).collect();
            if found.parts.is_empty() && more.is_empty() {
                more = newest
                    .iter()
                    .take(4)
                    .filter(|id| !there.contains(*id))
                    .collect();
            }
            for id in more.into_iter().take(4) {
                if let Some(block) = work.summary(&db, id)?
                    && !found.push(block)
                {
                    break;
                }
            }
            work.items(&db, &scope, &meetings, &mut found)?;
            Ok(found)
        };
        let found = rest(&mut work).map_err(database)?;
        work.step("search_folder", count, began, how);
        Ok(Context {
            heading: format!("Folder \"{name}\" ({} meetings)", meetings.len()),
            fixed: fixed.join("\n\n"),
            found: found.parts.join("\n\n"),
            sources: work.sources,
            steps: work.steps,
            targets: None,
        })
    }

    async fn all_meetings(&self, mut work: Builder<'_>, words: &str) -> Result<Context, CoreError> {
        let began = Instant::now();
        let read = || -> Result<_, Error> {
            let db = self.db();
            let meetings = reader::meetings(&db, &In::All)?;
            let newest: Vec<String> = meetings.iter().rev().cloned().collect();
            let mut fixed = vec![format!("Total meetings: {}", meetings.len())];
            let folders = db.ask_folders()?;
            if !folders.is_empty() {
                let lines = folders.iter().map(|(_, name, about, count)| {
                    let about = some(about).map_or(String::new(), |d| format!(": {}", cut(d, 120)));
                    format!("- \"{name}\" ({count} meetings){about}")
                });
                fixed.push(format!(
                    "FOLDERS:\n{}",
                    lines.collect::<Vec<_>>().join("\n")
                ));
            }
            let (mut recent, mut older) = (vec![], vec![]);
            for (at, id) in newest.iter().take(100).enumerate() {
                let Some(about) = db.ask_about(id)? else {
                    continue;
                };
                let line = format!("- {} \"{}\"", day(about.at), title(&about));
                if at >= 15 {
                    older.push(line);
                    continue;
                }
                let told = reader::told(&db, &about)?.filter(|t| !t.overview.is_empty());
                let gist = told.map_or(String::new(), |t| format!(" — {}", cut(&t.overview, 110)));
                recent.push(line + &gist);
            }
            for (title, lines) in [("RECENT MEETINGS", recent), ("OLDER MEETINGS INDEX", older)] {
                if !lines.is_empty() {
                    fixed.push(format!("{title}:\n{}", lines.join("\n")));
                }
            }
            Ok((meetings, newest, folders, fixed))
        };
        let (meetings, newest, folders, fixed) = read().map_err(database)?;
        let (places, how) = self
            .places(words, Within::All, work.profile.retrieve_k)
            .await?;
        let count = places.len();
        let rest = |work: &mut Builder| -> Result<Found, Error> {
            let db = self.db();
            let mut found = work.found();
            for place in places {
                if let Some(block) = work.place(&db, place)?
                    && !found.push(block)
                {
                    break;
                }
            }
            let question = simple(work.question);
            let named = folders.iter().find(|(_, name, ..)| {
                js::len(js::trim(name)) >= 3 && question.contains(&simple(name))
            });
            if let Some((id, ..)) = named {
                let all = reader::meetings(&db, &In::Folder(id.clone()))?;
                for id in all.iter().rev().take(3) {
                    if let Some(block) = work.summary(&db, id)?
                        && !found.push(block)
                    {
                        break;
                    }
                }
            }
            work.dates(&db, &meetings, &HashSet::new(), &mut found)?;
            work.items(&db, &In::All, &meetings, &mut found)?;
            if found.parts.is_empty() {
                for id in newest.iter().take(4) {
                    if let Some(block) = work.summary(&db, id)?
                        && !found.push(block)
                    {
                        break;
                    }
                }
            }
            let people = reader::people(&db, &In::All)?;
            if !people.is_empty() && !found.parts.is_empty() {
                found.push(format!(
                    "FREQUENT PARTICIPANTS: {}",
                    people[..people.len().min(12)].join(", ")
                ));
            }
            Ok(found)
        };
        let found = rest(&mut work).map_err(database)?;
        work.step("search_all", count, began, how);
        Ok(Context {
            heading: format!("All meetings ({} meetings)", meetings.len()),
            fixed: fixed.join("\n\n"),
            found: found.parts.join("\n\n"),
            sources: work.sources,
            steps: work.steps,
            targets: None,
        })
    }
}

impl crate::OpenstyleCore {
    /// What Ask reads before it answers, for the comparison with the Electron app. `scope`: as the Electron app stores
    /// it. `before`: who wrote, and the text. `model`: the id, if it is on this Mac, and its window.
    pub async fn ask_reads(
        &self,
        scope: &serde_json::Value,
        question: &str,
        before: &[(&str, &str)],
        model: (&str, bool, Option<usize>),
        now: i64,
    ) -> Result<serde_json::Value, CoreError> {
        let past = |(who, text): &(&str, &str)| Past {
            is_user: *who == "user",
            text: (*text).into(),
            proposes: false,
        };
        let before: Vec<Past> = before.iter().map(past).collect();
        let within = In::of(scope)?;
        let profile = openstyle_ask::profile::profile(model.0, model.1, model.2);
        let c = self
            .0
            .ask_context(&within, question, &before, &profile, now)
            .await?;
        let labels = c.sources.all().iter().map(|s| &s.label);
        let turns: Vec<_> = labels
            .filter_map(|l| Some((l, c.sources.turns.get(l)?)))
            .collect();
        let steps: Vec<_> = c.steps.iter().map(|s| (&s.name, s.rows, &s.note)).collect();
        Ok(serde_json::json!({
            "heading": c.heading, "fixed": c.fixed, "found": c.found, "cites": c.sources.cites(), "turns": turns, "steps": steps,
        }))
    }
}
