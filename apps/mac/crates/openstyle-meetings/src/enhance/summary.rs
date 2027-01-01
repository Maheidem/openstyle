//! The summary of a meeting (`summary-pure.ts`, `schemas.ts`). The model answers one narrow question for
//! each call. Code joins the answers, checks their proof, and writes the Markdown.

use openstyle_providers::{js, re};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
};
use unicode_normalization::UnicodeNormalization;

/// A longer meeting gets no summary, because it would cost more calls.
pub const MOST_CALLS: usize = 61;
/// Decisions, actions, their time, points and questions.
const CALLS_OF_A_PART: usize = 5;
/// A shorter quote proves nothing.
const WORDS_OF_A_QUOTE: usize = 3;

/// One question to the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    Decisions,
    ActionItems,
    /// Is the task for later, or was it done in the meeting?
    ActionTiming,
    KeyPoints,
    OpenQuestions,
    Overview,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    pub task: String,
    /// `None`: nobody was named.
    pub owner: Option<String>,
    /// As somebody said it: "next Friday".
    pub due: Option<String>,
}

impl Action {
    /// `task (owner: Ana; due: Friday)`
    pub(super) fn shown(&self, owner: &str, due: &str, text: impl Fn(&str) -> String) -> String {
        let part = |name: &str, value: &Option<String>| {
            let value = value.as_deref().filter(|v| !v.is_empty());
            value.map(|v| format!("{name}: {}", text(v)))
        };
        let more = [part(owner, &self.owner), part(due, &self.due)];
        let more: Vec<String> = more.into_iter().flatten().collect();
        let task = text(&self.task);
        match more.is_empty() {
            true => task,
            false => format!("{task} ({})", more.join("; ")),
        }
    }
}

/// An item with the words of the transcript that prove it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proven {
    pub quote: String,
    pub text: String,
}

/// The answer to one question. Only its own field is there.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Answer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_points: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decisions: Option<Vec<Proven>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_items: Option<Vec<Action>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timings: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_questions: Option<Vec<Proven>>,
}

/// The stored summary. The field order is that of the Electron app.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub overview: String,
    pub key_points: Vec<String>,
    pub decisions: Vec<String>,
    pub action_items: Vec<Action>,
    pub open_questions: Vec<String>,
}

/// A small model writes "null" or "N/A" when there is nothing.
pub(super) fn is_nothing(text: &str) -> bool {
    let text = js::trim(text).to_lowercase();
    ["", "null", "none", "n/a", "unknown"].contains(&&*text)
}

fn value(text: Option<&str>) -> Option<&str> {
    text.filter(|t| !is_nothing(t))
}

fn owned(text: Option<&str>) -> Option<String> {
    value(text).map(Into::into)
}

impl Stage {
    /// The field of its answer.
    pub fn field(self) -> &'static str {
        match self {
            Self::Decisions => "decisions",
            Self::ActionItems => "actionItems",
            Self::ActionTiming => "timings",
            Self::KeyPoints => "keyPoints",
            Self::OpenQuestions => "openQuestions",
            Self::Overview => "overview",
        }
    }

    /// The answer, when it has the right form. Other fields do not matter.
    pub fn read(self, all: &Value) -> Option<Answer> {
        let own = all.as_object()?.get(self.field())?;
        fn list<T>(own: &Value, one: impl Fn(&Value) -> Option<T>) -> Option<Vec<T>> {
            own.as_array()?.iter().map(one).collect()
        }
        let text = |v: &Value| v.as_str().map(str::to_owned);
        let proven = |v: &Value| {
            Some(Proven {
                quote: text(v.get("quote")?)?,
                text: text(v.get("text")?)?,
            })
        };
        // The field must be there, also when it is null.
        let maybe = |v: &Value| match v {
            Value::Null => Some(None),
            v => Some(owned(Some(v.as_str()?))),
        };
        let action = |v: &Value| {
            Some(Action {
                task: text(v.get("task")?)?,
                owner: maybe(v.get("owner")?)?,
                due: maybe(v.get("due")?)?,
            })
        };
        let timing = |v: &Value| text(v).filter(|t| t == LATER || t == NOW);
        let mut answer = Answer::default();
        match self {
            Self::Decisions => answer.decisions = Some(list(own, proven)?),
            Self::ActionItems => answer.action_items = Some(list(own, action)?),
            Self::ActionTiming => answer.timings = Some(list(own, timing)?),
            Self::KeyPoints => answer.key_points = Some(list(own, text)?),
            Self::OpenQuestions => answer.open_questions = Some(list(own, proven)?),
            Self::Overview => answer.overview = Some(text(own)?),
        }
        Some(answer)
    }

    /// The answer of a text that the limit cut: the items that are complete. `None`: there is nothing to
    /// use.
    pub fn read_cut(self, text: &str) -> Option<Answer> {
        let mut all: Value = serde_json::from_str(&closed(text)?).ok()?;
        let object = all.as_object_mut()?;
        if self != Self::Overview {
            let empty = || Value::Array(vec![]);
            object.entry(self.field()).or_insert_with(empty);
        }
        self.read(&all)
    }
}

pub const LATER: &str = "after the meeting";
pub const NOW: &str = "during this call";

/// Without the tasks that somebody did in the meeting. When the answer does not fit, all stay.
pub fn for_later(actions: Vec<Action>, timings: Option<&[String]>) -> Vec<Action> {
    match timings.filter(|t| t.len() == actions.len()) {
        None => actions,
        Some(timings) => {
            let all = actions.into_iter().zip(timings);
            all.filter(|(_, t)| *t != NOW).map(|(a, _)| a).collect()
        }
    }
}

fn plain_words(text: &str) -> String {
    let text: String = text.nfkc().collect();
    let text = text.replace(['\u{2018}', '\u{2019}', '\u{2bc}'], "'");
    let text = text.to_lowercase();
    re!(r"[\p{L}\p{N}']+", "u").matches(&text).join(" ")
}

/// One line of the transcript holds these words.
pub fn is_quoted(quote: &str, lines: &[String]) -> bool {
    let quote = plain_words(quote);
    let long = js::words(&quote).len() >= WORDS_OF_A_QUOTE;
    let quote = format!(" {quote} ");
    long && lines
        .iter()
        .any(|l| format!(" {} ", plain_words(l)).contains(&quote))
}

fn same_text(text: &str) -> String {
    js::words(text).join(" ").to_lowercase()
}

/// The words that say something, in small letters.
fn content(text: &str) -> HashSet<String> {
    const SMALL: &str = "the and for with that this will was were are has have had not but from into onto about after before their them they then than its our your who whom what when which also all any can may must should would could shall agreed agree decided decide";
    let text = re!(r"'s\b", "u").remove_all(&text.to_lowercase());
    let words = re!(r"[\p{L}\p{N}]+", "u").matches(&text).into_iter();
    words
        .filter(|w| js::len(w) >= 3 && !SMALL.split(' ').any(|s| s == *w))
        .map(Into::into)
        .collect()
}

/// Two items say the same in other words. The parts of a long meeting overlap, and a small model repeats
/// itself.
pub fn is_same(a: &str, b: &str) -> bool {
    Meaning::of(a).is_same(&Meaning::of(b))
}

/// What `is_same` reads of a text. For many comparisons, read each text only once.
pub struct Meaning {
    text: String,
    /// A number for each word of `content`, sorted.
    words: Vec<u64>,
}

impl Meaning {
    pub fn of(text: &str) -> Self {
        let number = |word: String| {
            let mut hasher = DefaultHasher::new();
            word.hash(&mut hasher);
            hasher.finish()
        };
        let mut words: Vec<u64> = content(text).into_iter().map(number).collect();
        words.sort_unstable();
        Self {
            text: same_text(text),
            words,
        }
    }

    pub fn is_same(&self, other: &Self) -> bool {
        if self.text == other.text {
            return true;
        }
        let small = self.words.len().min(other.words.len());
        let need = if small >= 5 { 0.7 } else { 0.8 };
        if small < 3 {
            return false;
        }
        let (mut a, mut b, mut shared) = (0, 0, 0);
        while let (Some(x), Some(y)) = (self.words.get(a), other.words.get(b)) {
            shared += usize::from(x == y);
            a += usize::from(x <= y);
            b += usize::from(y <= x);
        }
        shared as f64 / small as f64 >= need
    }
}

/// The decision is only a task of the other list.
pub fn repeats_task(decision: &str, tasks: &[String]) -> bool {
    let decision = content(decision);
    tasks.iter().map(|t| content(t)).any(|task| {
        let shared = task.intersection(&decision).count() as f64;
        !task.is_empty() && shared / task.len() as f64 >= 0.6
    })
}

fn unique(items: Vec<String>) -> Vec<String> {
    let mut kept: Vec<String> = vec![];
    for item in items {
        if !kept.iter().any(|k| is_same(k, &item)) {
            kept.push(item);
        }
    }
    kept
}

fn unique_actions(items: Vec<Action>) -> Vec<Action> {
    let agree = |a: &Option<String>, b: &Option<String>| match (a, b) {
        (Some(a), Some(b)) => same_text(a) == same_text(b),
        _ => true,
    };
    let mut kept: Vec<Action> = vec![];
    for item in items {
        let same = kept.iter_mut().find(|k| {
            is_same(&k.task, &item.task) && agree(&k.owner, &item.owner) && agree(&k.due, &item.due)
        });
        match same {
            None => kept.push(item),
            Some(k) => {
                k.owner = k.owner.take().or(item.owner);
                k.due = k.due.take().or(item.due);
            }
        }
    }
    kept
}

/// The answers of all parts as one summary, still without the overview. A decision or a question stays
/// only with its proof. Also how many of each had none.
pub fn join(answers: Vec<Answer>, lines: &[String]) -> (Summary, usize, usize) {
    let (mut points, mut actions) = (vec![], vec![]);
    let (mut decisions, mut questions) = (vec![], vec![]);
    for a in answers {
        points.extend(a.key_points.into_iter().flatten());
        actions.extend(a.action_items.into_iter().flatten());
        decisions.extend(a.decisions.into_iter().flatten());
        questions.extend(a.open_questions.into_iter().flatten());
    }
    let proven = |all: Vec<Proven>| {
        let count = all.len();
        let all = all.into_iter().filter(|p| is_quoted(&p.quote, lines));
        let all: Vec<String> = all.map(|p| p.text).collect();
        let dropped = count - all.len();
        (all, dropped)
    };
    let (decisions, no_decisions) = proven(decisions);
    let (questions, no_questions) = proven(questions);
    let action_items = unique_actions(actions);
    let tasks: Vec<String> = action_items.iter().map(|a| a.task.clone()).collect();
    let mut decisions = unique(decisions);
    decisions.retain(|d| !repeats_task(d, &tasks));
    let summary = Summary {
        overview: String::new(),
        key_points: unique(points),
        decisions,
        action_items,
        open_questions: unique(questions),
    };
    (summary, no_decisions, no_questions)
}

/// The owner of a task, when the transcript names this person. A name that only the context has does not
/// say who is who.
pub fn supported_owner(owner: Option<&str>, labels: &[String], transcript: &str) -> Option<String> {
    let owner = value(owner)?;
    let words = |text: &str| -> Vec<String> {
        let text = text.to_lowercase();
        let words = re!(r"[\p{L}\p{N}]+", "u").matches(&text).into_iter();
        words.map(Into::into).collect()
    };
    let same = |l: &String| js::trim(l).to_lowercase() == same_text(owner);
    if labels.iter().any(same) {
        return Some(owner.into());
    }
    let known = words(transcript)
        .into_iter()
        .chain(labels.iter().flat_map(|l| words(l)));
    let known: HashSet<String> = known.collect();
    let own = words(owner);
    (!own.is_empty() && own.iter().all(|w| known.contains(w))).then(|| owner.into())
}

/// How many owners went away.
pub fn support_owners(actions: &mut [Action], labels: &[String], transcript: &str) -> usize {
    let mut dropped = 0;
    for action in actions {
        let owner = supported_owner(action.owner.as_deref(), labels, transcript);
        dropped += usize::from(owner.is_none() && value(action.owner.as_deref()).is_some());
        action.owner = owner;
    }
    dropped
}

pub fn parts(tokens: usize, budget: usize) -> usize {
    match tokens <= budget {
        true => 1,
        false => tokens.div_ceil(budget.saturating_sub(super::pieces::overlap(budget)).max(1)),
    }
}

/// At most so many calls. `None`: the meeting is too long.
pub fn calls(parts: usize) -> Option<usize> {
    Some(CALLS_OF_A_PART * parts + 1).filter(|calls| *calls <= MOST_CALLS)
}

fn one_line(text: &str) -> String {
    let text = re!(r"\s*[\r\n]+\s*", "").replace_all(text, |_| " ".into());
    js::trim(&text).into()
}

/// The text of the page and of the export.
pub fn markdown(s: &Summary) -> String {
    let list = |all: Vec<String>| match all.is_empty() {
        true => "None.".to_owned(),
        false => all
            .iter()
            .map(|t| format!("- {t}"))
            .collect::<Vec<_>>()
            .join("\n"),
    };
    let lines = |all: &[String]| list(all.iter().map(|t| one_line(t)).collect());
    // A heading of the model would break the page.
    let overview = re!(r"\r?\n", "").split(&s.overview).into_iter();
    let overview = overview.filter(|l| !l.trim_start_matches(js::is_space).starts_with('#'));
    let overview = overview.collect::<Vec<_>>().join("\n");
    let actions = s.action_items.iter().map(|a| {
        let real = Action {
            task: a.task.clone(),
            owner: owned(a.owner.as_deref()),
            due: owned(a.due.as_deref()),
        };
        real.shown("Owner", "Due", one_line)
    });
    [
        format!("## Overview\n{}", js::trim(&overview)),
        format!("## Key Points\n{}", lines(&s.key_points)),
        format!("## Decisions\n{}", lines(&s.decisions)),
        format!("## Action Items\n{}", list(actions.collect())),
        format!("## Open Questions\n{}", lines(&s.open_questions)),
    ]
    .join("\n\n")
}

/// Closes a JSON text that the limit cut, after its last complete part. `None`: no part is complete.
pub fn closed(text: &str) -> Option<String> {
    #[derive(PartialEq)]
    enum Next {
        Key,
        Value,
        Other,
    }
    let start = text.find('{')?;
    if !js::trim(&text[..start]).is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    // The open brackets, each with what it waits for.
    let mut open: Vec<(u8, Next)> = vec![];
    let mut cut: Option<(usize, String)> = None;
    fn ended(open: &mut [(u8, Next)], end: usize, cut: &mut Option<(usize, String)>) {
        let closers = open
            .iter()
            .rev()
            .map(|(b, _)| if *b == b'{' { '}' } else { ']' });
        let closers = closers.collect();
        let depth = open.len();
        if let Some(top) = open.last_mut() {
            top.1 = Next::Other;
            // Half an item is no item.
            if top.0 == b'[' || depth == 1 {
                *cut = Some((end, closers));
            }
        }
    }
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\n' | b'\r' | b'\t' => i += 1,
            b'"' => {
                let mut j = i + 1;
                while bytes.get(j).is_some_and(|b| *b != b'"') {
                    j += if bytes[j] == b'\\' { 2 } else { 1 };
                }
                if j >= bytes.len() {
                    break;
                }
                i = j + 1;
                match open.last_mut() {
                    Some(top) if top.0 == b'{' && top.1 == Next::Key => top.1 = Next::Other,
                    _ => ended(&mut open, i, &mut cut),
                }
            }
            b @ (b'{' | b'[') => {
                open.push((b, if b == b'{' { Next::Key } else { Next::Value }));
                i += 1;
            }
            b'}' | b']' => {
                open.pop();
                i += 1;
                if open.is_empty() {
                    cut = Some((i, String::new()));
                    break;
                }
                ended(&mut open, i, &mut cut);
            }
            b @ (b':' | b',') => {
                if let Some(top) = open.last_mut() {
                    let key = b == b',' && top.0 == b'{';
                    top.1 = if key { Next::Key } else { Next::Value };
                }
                i += 1;
            }
            _ => {
                let literal = re!(r"^(?:-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null)", "");
                // At the end of the text it can be half a number.
                match literal.find(&text[i..]).map(|m| i + m.end()) {
                    Some(end) if end < bytes.len() => i = end,
                    _ => break,
                }
                ended(&mut open, i, &mut cut);
            }
        }
    }
    let (end, closers) = cut?;
    Some(format!("{}{closers}", &text[start..end]))
}

/// The text of a cut overview: only whole sentences, and only until the model repeats itself. Empty when
/// there is none.
pub fn cut_overview(text: &str) -> String {
    let Some(head) = re!(r#"^\s*\{\s*"overview"\s*:\s*""#, "").find(text) else {
        return String::new();
    };
    let raw = &text[head.end()..];
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] != b'"' {
        if bytes[i] != b'\\' {
            i += 1;
            continue;
        }
        let long = bytes.get(i + 1) == Some(&b'u');
        let size = if long { 6 } else { 2 };
        // Also the first half of a letter without its second one.
        let half = long
            && re!(
                r"^\\u[dD][89abAB][0-9a-fA-F]{2}(?!\\u[dD][c-fC-F][0-9a-fA-F]{2})",
                ""
            )
            .test(&raw[i..]);
        if i + size > bytes.len() || half {
            break;
        }
        i += size;
    }
    let text = raw.get(..i.min(raw.len())).unwrap_or_default();
    let Ok(text) = serde_json::from_str::<String>(&format!("\"{text}\"")) else {
        return String::new();
    };
    let ends = re!(
        r#"(?:[.!?]+["')\]”’]*(?=\s|$))|(?:[。！？]+[」』）”’]*)"#,
        "u"
    );
    let (mut kept, mut seen, mut from) = (vec![], HashSet::new(), 0);
    for end in ends.all(&text) {
        let sentence = js::trim(&text[from..end.end()]);
        from = end.end();
        if sentence.is_empty() || !seen.insert(same_text(sentence)) {
            break;
        }
        kept.push(sentence);
    }
    kept.join(" ")
}
