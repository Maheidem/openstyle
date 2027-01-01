//! What the summaries of a folder say together (`folder-overview-pure.ts`, `folder-curation-input.ts`,
//! `folder-description.ts`): equal items become one, and a model gets short notes.

use crate::enhance::summary::Meaning;
use openstyle_providers::{js, re};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

/// UTF-16 units of the one line about a meeting.
pub const GIST: usize = 160;
const LINE: usize = 220;
const NOTE: usize = 600;
const TASKS: usize = 20;
const DECISIONS: usize = 25;
const QUESTIONS: usize = 20;
const CONTEXTS: usize = 25;

/// A meeting of the folder with its summary, as the database has it.
#[derive(Clone, Debug, Default)]
pub struct Meeting {
    pub id: String,
    pub title: Option<String>,
    pub started_at: Option<i64>,
    pub language: Option<String>,
    /// As JSON.
    pub summary: Option<String>,
    pub markdown: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub overview: String,
    pub key_points: Vec<String>,
    pub decisions: Vec<String>,
    /// The task, who does it, and when.
    pub tasks: Vec<(String, Option<String>, Option<String>)>,
    pub questions: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Decision,
    Question,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Question => "question",
        }
    }
}

/// An item of one summary. `meeting`: its place in the list.
#[derive(Clone, Debug)]
pub struct Raw {
    pub text: String,
    pub owner: Option<String>,
    pub due: Option<String>,
    pub meeting: usize,
}

/// What some meetings say in other words.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The oldest words.
    pub text: String,
    pub owner: Option<String>,
    pub due: Option<String>,
    /// The newest first.
    pub meetings: Vec<usize>,
    /// Of each item in it, the oldest first.
    pub keys: Vec<String>,
}

fn one_line(text: &str) -> String {
    js::words(text).join(" ")
}

pub fn normal(text: &str) -> String {
    one_line(text).to_lowercase()
}

fn short_hash(text: &str) -> String {
    let sum = Sha256::digest(text);
    sum[..8].iter().map(|b| format!("{b:02x}")).collect()
}

pub fn key(meeting: &str, text: &str) -> String {
    short_hash(&format!("{meeting}\n{}", normal(text)))
}

/// Of an item that the model wrote for the whole folder.
pub fn curated_key(kind: Kind, text: &str) -> String {
    short_hash(&format!("curated\n{}\n{}", kind.name(), normal(text)))
}

/// At the end of a word when one is near.
pub fn cut(text: &str, most: usize) -> String {
    if js::len(text) <= most {
        return text.into();
    }
    let head = js::first(text, most - 1);
    let space = head
        .rfind(' ')
        .filter(|at| js::len(&head[..*at]) as f64 > most as f64 * 0.6);
    let head = space.map_or(head, |at| &head[..at]);
    format!("{}…", head.trim_end_matches(js::is_space))
}

fn some(value: &Value) -> Option<String> {
    let text = js::trim(value.as_str()?);
    (!text.is_empty()).then(|| text.into())
}

/// `None`: it is no summary.
pub fn read(json: Option<&str>) -> Option<Summary> {
    let all: Value = serde_json::from_str(json.filter(|j| !j.is_empty())?).ok()?;
    if !all.is_object() && !all.is_array() {
        return None;
    }
    let texts = |name: &str| {
        let all = all[name]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        all.filter(|t| !js::trim(t).is_empty())
            .map(Into::into)
            .collect()
    };
    let tasks = all["actionItems"].as_array().into_iter().flatten();
    Some(Summary {
        overview: js::trim(all["overview"].as_str().unwrap_or_default()).into(),
        key_points: texts("keyPoints"),
        decisions: texts("decisions"),
        tasks: tasks
            .filter_map(|t| Some((some(&t["task"])?, some(&t["owner"]), some(&t["due"]))))
            .collect(),
        questions: texts("openQuestions"),
    })
}

/// The plain lines of a summary that has no lists.
fn plain(markdown: &str) -> Vec<String> {
    let lines = markdown.split('\n').map(|line| {
        let line = re!(r"^\s*(#+|[-*+]|\d+[.)])\s+", "").remove_first(line);
        js::trim(&re!(r"[*_`]", "").remove_all(&line)).to_owned()
    });
    lines.filter(|l| !l.is_empty()).collect()
}

/// One line about a meeting.
pub fn gist(summary: Option<&Summary>, markdown: Option<&str>) -> Option<String> {
    let first = |text: &str| {
        let sentence = re!(r"^.*?[.!?。](?=\s|$)", "su").find(text);
        js::trim(sentence.map_or(text, |m| &text[m.range()])).to_owned()
    };
    let text = match summary {
        Some(s) if !s.overview.is_empty() => first(&s.overview),
        Some(s) => s.key_points.first().cloned().unwrap_or_default(),
        None => plain(markdown.unwrap_or_default())
            .into_iter()
            .next()
            .unwrap_or_default(),
    };
    let text = match (text.is_empty(), summary) {
        (true, Some(s)) => s.key_points.first().cloned().unwrap_or_default(),
        _ => text,
    };
    let line = one_line(&text);
    (!line.is_empty()).then(|| cut(&line, GIST))
}

/// The items of all summaries, those of the oldest meeting first.
pub fn collect(meetings: &[Meeting]) -> (Vec<Raw>, Vec<Raw>, Vec<Raw>) {
    let (mut decisions, mut tasks, mut questions) = (vec![], vec![], vec![]);
    for (meeting, m) in meetings.iter().enumerate() {
        let Some(s) = read(m.summary.as_deref()) else {
            continue;
        };
        let raw = |text| Raw {
            text,
            owner: None,
            due: None,
            meeting,
        };
        decisions.extend(s.decisions.into_iter().map(raw));
        tasks.extend(s.tasks.into_iter().map(|(text, owner, due)| Raw {
            text,
            owner,
            due,
            meeting,
        }));
        questions.extend(s.questions.into_iter().map(raw));
    }
    (decisions, tasks, questions)
}

/// Two short items can differ only in a number.
fn numbers(text: &str) -> Vec<&str> {
    let mut all = re!(r"\d+(?:[.,]\d+)?", "").matches(text);
    all.sort_unstable();
    all
}

/// `by_owner`: for tasks. Two owners or two dates agree when one is missing.
pub fn group(items: &[Raw], meetings: &[Meeting], by_owner: bool) -> Vec<Item> {
    let agree = |a: &Option<String>, b: &Option<String>| match (a, b) {
        (Some(a), Some(b)) => normal(a) == normal(b),
        _ => true,
    };
    let start = |m: usize| meetings[m].started_at.unwrap_or(0);
    let mut groups: Vec<Item> = vec![];
    // Of the first text of each group.
    let mut read: Vec<(Meaning, Vec<&str>)> = vec![];
    for item in items {
        let key = key(&meetings[item.meeting].id, &item.text);
        let (meaning, count) = (Meaning::of(&item.text), numbers(&item.text));
        let same = groups.iter_mut().zip(&read).find(|(g, (m, n))| {
            *n == count
                && m.is_same(&meaning)
                && (!by_owner || agree(&g.owner, &item.owner) && agree(&g.due, &item.due))
        });
        let same = same.map(|(g, _)| g);
        let Some(group) = same else {
            groups.push(Item {
                text: item.text.clone(),
                owner: item.owner.clone(),
                due: item.due.clone(),
                meetings: vec![item.meeting],
                keys: vec![key],
            });
            read.push((meaning, count));
            continue;
        };
        // The newer meeting knows it better.
        group.owner = item.owner.clone().or(group.owner.take());
        group.due = item.due.clone().or(group.due.take());
        if !group.meetings.contains(&item.meeting) {
            group.meetings.push(item.meeting);
        }
        if !group.keys.contains(&key) {
            group.keys.push(key);
        }
    }
    for g in &mut groups {
        g.meetings.sort_by_key(|m| std::cmp::Reverse(start(*m)));
    }
    groups.reverse();
    groups.sort_by_key(|g| std::cmp::Reverse(start(g.meetings[0])));
    groups
}

/// What the person did with the items of a folder.
#[derive(Clone, Debug, Default)]
pub struct Marks {
    pub done: HashSet<String>,
    pub decisions: HashSet<String>,
    pub questions: HashSet<String>,
}

impl Marks {
    pub fn gone(&self, kind: Kind) -> &HashSet<String> {
        match kind {
            Kind::Decision => &self.decisions,
            Kind::Question => &self.questions,
        }
    }
    pub fn is_done(&self, item: &Item) -> bool {
        item.keys.iter().any(|k| self.done.contains(k))
    }
    /// The person took it away.
    pub fn is_gone(&self, kind: Kind, item: &Item) -> bool {
        let gone = self.gone(kind);
        item.keys.iter().any(|k| gone.contains(k)) || gone.contains(&curated_key(kind, &item.text))
    }
}

/// The note of one meeting for the description of a folder.
pub fn note(m: &Meeting) -> Option<String> {
    let json: Option<Value> = m
        .summary
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());
    let parts = match json.filter(|j| j.is_object() || j.is_array()) {
        Some(all) => {
            let lists = ["keyPoints", "decisions"].into_iter();
            let lists = lists.flat_map(|l| all[l].as_array().cloned().unwrap_or_default());
            let all = std::iter::once(all["overview"].clone()).chain(lists);
            all.filter_map(|v| v.as_str().map(Into::into)).collect()
        }
        None => plain(m.markdown.as_deref().unwrap_or_default()),
    };
    let parts: Vec<String> = parts
        .iter()
        .map(|p: &String| one_line(p))
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }
    let (title, body) = (
        one_line(m.title.as_deref().unwrap_or_default()),
        parts.join("; "),
    );
    let text = if title.is_empty() {
        body
    } else {
        format!("{title}: {body}")
    };
    Some(format!("- {}", cut(&text, NOTE)))
}

/// The language of most meetings with a note. The newest first in the list, and a tie goes to the newer one.
pub fn main_language<'m>(newest: impl Iterator<Item = &'m Meeting>) -> Option<String> {
    let mut counts: Vec<(&str, usize)> = vec![];
    for m in newest.filter(|m| note(m).is_some()) {
        let Some(language) = m.language.as_deref().filter(|l| !l.is_empty()) else {
            continue;
        };
        match counts.iter_mut().find(|(l, _)| *l == language) {
            Some((_, n)) => *n += 1,
            None => counts.push((language, 1)),
        }
    }
    let best = counts.iter().rev().max_by_key(|(_, n)| *n);
    best.map(|(l, _)| (*l).into())
}

/// What the model reads about a folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub lines: Vec<String>,
    pub description: Option<String>,
    pub language: Option<String>,
    pub hash: String,
    /// `M1` is the oldest meeting with a summary.
    pub names: HashMap<String, usize>,
}

/// `meetings`: the oldest first. `notes`: the newest ones, for the language. `None`: there is nothing to say.
pub fn input(
    meetings: &[Meeting],
    marks: &Marks,
    description: Option<&str>,
    language: Option<String>,
) -> Option<Input> {
    let (decisions, tasks, questions) = collect(meetings);
    let open = |kind, items: &[Raw]| {
        let mut all = group(items, meetings, false);
        all.retain(|i| !marks.is_gone(kind, i));
        all
    };
    let mut tasks = group(&tasks, meetings, true);
    tasks.retain(|i| !marks.is_done(i));
    let (decisions, questions) = (
        open(Kind::Decision, &decisions),
        open(Kind::Question, &questions),
    );
    if tasks.is_empty() && decisions.is_empty() && questions.is_empty() {
        return None;
    }
    let (mut names, mut of, mut contexts) = (HashMap::new(), HashMap::new(), vec![]);
    for (i, m) in meetings.iter().enumerate() {
        let filled = |t: &Option<String>| t.as_ref().is_some_and(|t| !t.is_empty());
        if !filled(&m.summary) && !filled(&m.markdown) {
            continue;
        }
        let name = format!("M{}", names.len() + 1);
        if let Some(gist) = gist(read(m.summary.as_deref()).as_ref(), m.markdown.as_deref()) {
            let day = m
                .started_at
                .filter(|t| *t != 0)
                .map(|t| crate::calendar::iso(t)[..10].to_owned());
            let head = day.map_or(name.clone(), |d| format!("{name} · {d}"));
            contexts.push(format!(
                "- [{head}] Context: {}",
                cut(&one_line(&gist), GIST)
            ));
        }
        of.insert(i, name.clone());
        names.insert(name, i);
    }
    let line = |label: &str, item: &Item| {
        let name = of
            .get(&item.meetings[0])
            .map_or(String::new(), |n| format!("[{n}] "));
        let more = [("owner", &item.owner), ("due", &item.due)];
        let more = more
            .iter()
            .filter_map(|(w, v)| v.as_ref().map(|v| format!(" ({w} {v})")));
        format!(
            "- {name}{label}: {}{}",
            cut(&one_line(&item.text), LINE),
            more.collect::<String>()
        )
    };
    let mut lines = contexts.split_off(contexts.len().saturating_sub(CONTEXTS));
    lines.extend(tasks.iter().take(TASKS).map(|i| line("Open task", i)));
    lines.extend(
        decisions
            .iter()
            .take(DECISIONS)
            .map(|i| line("Decision", i)),
    );
    lines.extend(
        questions
            .iter()
            .take(QUESTIONS)
            .map(|i| line("Open question", i)),
    );
    let description = description
        .map(js::trim)
        .filter(|d| !d.is_empty())
        .map(str::to_owned);
    let all = serde_json::json!([description, language, lines]).to_string();
    let hash = Sha256::digest(all)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Some(Input {
        lines,
        description,
        language,
        hash,
        names,
    })
}
