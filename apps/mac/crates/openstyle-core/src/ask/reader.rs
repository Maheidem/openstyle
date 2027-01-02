//! How Ask reads a meeting (`tools.ts`, `items.ts`): its facts, its summary, its transcript in blocks with the names of
//! the speakers, and the items of many meetings.

use crate::transcripts::invalid;
use openstyle_ask::{
    cites::{simple, small_name},
    dates,
};
use openstyle_db::{
    Db, Error,
    ask::{About, Said},
    threads::Thread,
};
use openstyle_meetings::overview::{self, Summary};
use openstyle_model::CoreError;
use openstyle_providers::{js, re};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// UTF-16 units of a block, and the longest silence in it.
const BLOCK: usize = 500;
const GAP: i64 = 45_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum In {
    Meeting(String),
    /// With the folders in it.
    Folder(String),
    All,
}

impl In {
    /// As the Electron app writes it. Another text is no scope, and never all meetings.
    pub fn of(scope: &Value) -> Result<Self, CoreError> {
        let id = scope["id"].as_str().filter(|id| !id.is_empty());
        match (scope["kind"].as_str(), id) {
            (Some("meeting"), Some(id)) => Ok(Self::Meeting(id.into())),
            (Some("folder"), Some(id)) => Ok(Self::Folder(id.into())),
            (Some("all"), _) => Ok(Self::All),
            _ => Err(invalid("This is no scope of Ask.")),
        }
    }

    pub fn of_thread(thread: &Thread) -> Self {
        match (&thread.meeting, &thread.folder) {
            (Some(id), _) => Self::Meeting(id.clone()),
            (_, Some(id)) => Self::Folder(id.clone()),
            _ => Self::All,
        }
    }

    pub fn json(&self) -> Value {
        match self {
            Self::Meeting(id) => json!({ "kind": "meeting", "id": id }),
            Self::Folder(id) => json!({ "kind": "folder", "id": id }),
            Self::All => json!({ "kind": "all" }),
        }
    }
}

pub fn one_line(text: &str) -> String {
    js::words(text).join(" ")
}

/// As 2026-12-31. Empty: nobody knows when.
pub fn day(ms: Option<i64>) -> String {
    ms.map(|ms| dates::iso(ms.div_euclid(86_400_000)))
        .unwrap_or_default()
}

/// 02:05, or 1:02:05.
pub fn clock(ms: i64) -> String {
    let total = ms.div_euclid(1_000).max(0);
    let (h, m, s) = (total / 3_600, total % 3_600 / 60, total % 60);
    match h {
        0 => format!("{m:02}:{s:02}"),
        _ => format!("{h}:{m:02}:{s:02}"),
    }
}

/// The names of the speakers of a meeting.
pub struct Names(HashMap<String, (Option<String>, Option<String>)>);

impl Names {
    pub fn new(db: &Db, meeting: &str) -> Result<Self, Error> {
        let rows = db.speaker_rows(meeting)?.into_iter();
        Ok(Self(
            rows.map(|r| (r.label, (r.name, r.merged_into))).collect(),
        ))
    }

    /// Also over some voices that are the same person.
    pub fn of(&self, label: &str) -> String {
        let (mut label, mut row) = (label, self.0.get(label));
        for _ in 0..5 {
            let Some(into) = row
                .and_then(|(_, into)| into.as_deref())
                .filter(|i| !i.is_empty())
            else {
                break;
            };
            (label, row) = (into, self.0.get(into));
        }
        let name = row.and_then(|(name, _)| name.as_deref()).map(js::trim);
        match name.filter(|n| !n.is_empty()) {
            Some(name) => name.into(),
            None if !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit()) => {
                format!("Them {label}")
            }
            None => label.into(),
        }
    }

    fn who(&self, s: &Said) -> String {
        match s.label.as_deref().filter(|l| !l.is_empty()) {
            Some(label) => self.of(label),
            None if s.is_mic => "Me".into(),
            None => "Them".into(),
        }
    }

    /// "Ana: We ship it." `None`: nobody said anything.
    pub fn line(&self, s: &Said) -> Option<String> {
        let text = one_line(&s.text);
        (!text.is_empty()).then(|| format!("{}: {text}", self.who(s)))
    }

    /// Who speaks in this time, each one once.
    pub fn speakers(&self, said: &[Said]) -> Vec<String> {
        once(said.iter().map(|s| self.who(s)))
    }
}

fn once(all: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    all.for_each(|one| {
        if !out.contains(&one) {
            out.push(one);
        }
    });
    out
}

/// The folders of a scope. `None`: all meetings count.
pub fn folders(db: &Db, scope: &In) -> Result<Option<Vec<String>>, Error> {
    match scope {
        In::Folder(id) => Ok(Some(
            db.folder_with_inner(id)?
                .unwrap_or_else(|| vec![id.clone()]),
        )),
        _ => Ok(None),
    }
}

/// The oldest first.
pub fn meetings(db: &Db, scope: &In) -> Result<Vec<String>, Error> {
    match scope {
        In::Meeting(id) => Ok(db.ask_about(id)?.map(|m| m.id).into_iter().collect()),
        _ => db.ask_meetings(folders(db, scope)?.as_deref()),
    }
}

/// The guests of the calendar: the name, else the address.
pub fn guests(about: &About) -> Vec<String> {
    let all: Value = about
        .guests
        .as_deref()
        .and_then(|g| serde_json::from_str(g).ok())
        .unwrap_or_default();
    let some = |v: &Value| {
        v.as_str()
            .map(js::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let all = all.as_array().into_iter().flatten();
    once(all.filter_map(|g| some(&g["name"]).or_else(|| some(&g["email"]))))
}

/// The names that the meeting has, by the alphabet.
pub fn names(db: &Db, meeting: &str) -> Result<Vec<String>, Error> {
    let all = db.ask_names(meeting)?;
    Ok(all.iter().map(|n| js::trim(n).to_owned()).collect())
}

/// Who speaks in the meeting, in the order of the transcript.
pub fn speakers(db: &Db, meeting: &str) -> Result<Vec<String>, Error> {
    let labels = db.ask_labels(meeting)?;
    if labels.is_empty() {
        return names(db, meeting);
    }
    let names = Names::new(db, meeting)?;
    Ok(once(labels.iter().map(|l| names.of(l))))
}

/// Speakers and owners of tasks, those with the most meetings first.
pub fn people(db: &Db, scope: &In) -> Result<Vec<String>, Error> {
    let meetings = meetings(db, scope)?;
    let mut all: Vec<(String, String, HashSet<String>)> = vec![];
    let mut add = |name: &str, meeting: &str| {
        let name = one_line(name);
        let key = small_name(&name);
        match all.iter_mut().find(|(k, ..)| *k == key) {
            Some((.., of)) => _ = of.insert(meeting.into()),
            None => all.push((key, name, HashSet::from([meeting.into()]))),
        }
    };
    for (meeting, name) in db.ask_speakers(folders(db, scope)?.as_deref())? {
        if !matches!(scope, In::Meeting(id) if *id != meeting) {
            add(&name, &meeting);
        }
    }
    for id in &meetings {
        let about = db.ask_about(id)?;
        let summary = about.and_then(|a| overview::read(a.summary.as_deref()));
        for owner in summary
            .into_iter()
            .flat_map(|s| s.tasks)
            .filter_map(|t| t.1)
        {
            add(&owner, id);
        }
    }
    // As `localeCompare`: É is next to E.
    let order = icu_collator::Collator::try_new(Default::default(), Default::default());
    all.sort_by(|a, b| {
        let names = || {
            order
                .as_ref()
                .map_or_else(|_| a.1.cmp(&b.1), |o| o.compare(&a.1, &b.1))
        };
        b.2.len().cmp(&a.2.len()).then_with(names)
    });
    Ok(all.into_iter().map(|(_, name, _)| name).collect())
}

/// A summary as the model reads it, and its first words.
pub struct Told {
    pub text: String,
    pub overview: String,
}

impl Told {
    /// What a mark shows.
    pub fn shown(&self) -> String {
        match self.overview.is_empty() {
            true => js::first(&self.text, 320).into(),
            false => self.overview.clone(),
        }
    }
}

pub fn told(db: &Db, about: &About) -> Result<Option<Told>, Error> {
    if let Some(s) = overview::read(about.summary.as_deref()) {
        let done: HashSet<String> = db.ask_done(about.folder.as_deref())?.into_iter().collect();
        let text = told_text(&s, |task| done.contains(&overview::key(&about.id, task)));
        if !text.is_empty() {
            return Ok(Some(Told {
                text,
                overview: s.overview,
            }));
        }
    }
    let text = js::trim(about.markdown.as_deref().unwrap_or_default());
    if text.is_empty() {
        return Ok(None);
    }
    let first = one_line(&re!(r"^#+\s*", "m").remove_all(text));
    Ok(Some(Told {
        text: text.into(),
        overview: js::first(&first, 180).into(),
    }))
}

fn told_text(s: &Summary, is_done: impl Fn(&str) -> bool) -> String {
    let list = |title: &str, lines: Vec<String>| {
        (!lines.is_empty()).then(|| format!("{title}:\n{}", lines.join("\n")))
    };
    let points = |all: &[String]| all.iter().map(|p| format!("- {p}")).collect::<Vec<_>>();
    let tasks = s.tasks.iter().map(|(task, owner, due)| {
        let state = if is_done(task) { "done" } else { "open" };
        let owner = owner
            .as_ref()
            .map_or(String::new(), |o| format!(" (owner: {o})"));
        let due = due
            .as_ref()
            .map_or(String::new(), |d| format!(" (due: {d})"));
        format!("- [{state}] {task}{owner}{due}")
    });
    let parts = [
        (!s.overview.is_empty()).then(|| format!("Overview: {}", s.overview)),
        list("Key points", points(&s.key_points)),
        list("Decisions", points(&s.decisions)),
        list("Action items", tasks.collect()),
        list("Open questions", points(&s.questions)),
    ];
    js::trim(&parts.into_iter().flatten().collect::<Vec<_>>().join("\n")).into()
}

/// Some turns that belong together.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    /// The start and the text of each turn.
    pub turns: Vec<(i64, String)>,
}

/// The transcript, or a part of it, in blocks of about 500 characters.
pub fn blocks(db: &Db, meeting: &str, time: Option<(i64, i64)>) -> Result<Vec<Block>, Error> {
    let names = Names::new(db, meeting)?;
    let mut all: Vec<Block> = vec![];
    let mut used = 0;
    for s in db.ask_said(meeting, time)? {
        let Some(line) = names.line(&s) else {
            continue;
        };
        let (start, end) = (s.start_ms, s.end_ms.unwrap_or(s.start_ms));
        let long = js::len(&line);
        let fits = |b: &&mut Block| used + long <= BLOCK && start - b.end_ms <= GAP;
        match all.last_mut().filter(fits) {
            Some(block) => {
                block.end_ms = block.end_ms.max(end);
                block.text += "\n";
                block.text += &line;
                block.turns.push((start, line));
            }
            None => {
                used = 0;
                all.push(Block {
                    start_ms: start,
                    end_ms: end,
                    text: line.clone(),
                    turns: vec![(start, line)],
                });
            }
        }
        used += long + 1;
    }
    Ok(all)
}

/// A task, a decision or a question of some meeting.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// `action`, `decision` or `question`.
    pub kind: String,
    pub text: String,
    pub is_done: bool,
    pub owner: Option<String>,
    pub due: Option<String>,
    pub meeting: String,
    pub title: Option<String>,
    pub at: Option<i64>,
    pub reason: Option<String>,
    pub blocked_by: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Open,
    Done,
    All,
}

/// `kind`: `None` is tasks and questions. The newest meeting first.
pub fn items(
    db: &Db,
    meetings: &[String],
    kind: Option<&str>,
    which: Which,
    owner: Option<&str>,
    most: usize,
) -> Result<Vec<Item>, Error> {
    if meetings.is_empty() {
        return Ok(vec![]);
    }
    let owner = owner.filter(|o| !o.is_empty());
    if let Some(all) = db.ask_ledger(meetings)? {
        let wanted = owner.map(simple).filter(|o| !o.is_empty());
        let mut all: Vec<_> = all
            .into_iter()
            .filter(|e| kind.is_none_or(|k| k == e.kind))
            .filter(|e| {
                let has = |w: &String| {
                    e.marks
                        .iter()
                        .filter_map(|m| m.owner.as_deref())
                        .any(|o| simple(o).contains(w))
                };
                wanted.as_ref().is_none_or(has)
            })
            .filter_map(|e| Some((e.marks.last()?.clone(), e)))
            .filter(|(last, _)| {
                let closed = ["done", "dropped"].contains(&&*last.status);
                which == Which::All || closed == (which == Which::Done)
            })
            .collect();
        all.sort_by(|(a, x), (b, y)| b.date.cmp(&a.date).then_with(|| x.id.cmp(&y.id)));
        let item = |(last, e): (openstyle_db::ask::Mark, openstyle_db::ask::Entry)| {
            Ok(Item {
                title: db.ask_about(&last.meeting)?.and_then(|a| a.title),
                owner: e
                    .marks
                    .iter()
                    .rev()
                    .find_map(|m| m.owner.clone().filter(|o| !o.is_empty())),
                is_done: last.status == "done",
                kind: e.kind,
                text: e.text,
                due: None,
                meeting: last.meeting,
                at: Some(last.date),
                reason: last.reason.filter(|_| last.quote_ok),
                blocked_by: last.blocked_by.filter(|_| last.quote_ok),
            })
        };
        return all.into_iter().take(most).map(item).collect();
    }
    let owner = owner.map(small_name);
    let mut out = vec![];
    for id in db.ask_summarized(meetings)? {
        let Some(about) = db.ask_about(&id)? else {
            continue;
        };
        let Some(s) = overview::read(about.summary.as_deref()) else {
            continue;
        };
        let item = |kind: &str,
                    text: String,
                    is_done: bool,
                    owner: Option<String>,
                    due: Option<String>| Item {
            kind: kind.into(),
            text,
            is_done,
            owner,
            due,
            meeting: id.clone(),
            title: about.title.clone(),
            at: about.at,
            reason: None,
            blocked_by: None,
        };
        if kind.is_none_or(|k| k == "action") {
            let done: HashSet<String> = db.ask_done(about.folder.as_deref())?.into_iter().collect();
            for (task, by, due) in s.tasks {
                let is_done = done.contains(&overview::key(&id, &task));
                let fits = which == Which::All || is_done == (which == Which::Done);
                let is_by = |o: &String| by.as_deref().is_some_and(|b| small_name(b).contains(o));
                if fits && owner.as_ref().is_none_or(is_by) {
                    out.push(item("action", task, is_done, by, due));
                }
            }
        }
        if owner.is_none() && kind == Some("decision") {
            out.extend(
                s.decisions
                    .into_iter()
                    .map(|d| item("decision", d, true, None, None)),
            );
        }
        if owner.is_none() && kind.is_none_or(|k| k == "question") {
            out.extend(
                s.questions
                    .into_iter()
                    .map(|q| item("question", q, false, None, None)),
            );
        }
        if out.len() >= most {
            out.truncate(most);
            break;
        }
    }
    Ok(out)
}
