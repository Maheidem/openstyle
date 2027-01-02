//! The sources of an answer, and the marks `[S1]` in its text (`types.ts`, `citations.ts`).

use openstyle_providers::{js, re};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;

/// The most of a source that a mark shows.
const SHOWN: usize = 320;
/// The text before a mark that says which place it means.
const CLAUSE: usize = 220;

/// A place in the meetings that the model can read.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub label: String,
    /// `summary`, `transcript`, `item` or `meeting`.
    pub kind: &'static str,
    pub meeting: String,
    pub title: Option<String>,
    pub started_at: Option<i64>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub item: Option<String>,
    pub text: String,
    /// What the mark shows in the place of `text`.
    pub shown: Option<String>,
}

/// A mark as the page and the database have it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cite {
    pub label: String,
    pub kind: String,
    pub meeting_id: String,
    pub title: Option<String>,
    pub started_at: Option<i64>,
    pub start_ms: Option<i64>,
    pub item_id: Option<String>,
    pub text: String,
}

/// The sources of one question: `S1`, `S2`…
#[derive(Clone, Debug, Default)]
pub struct Sources {
    all: Vec<Source>,
    /// The turns in a part of a transcript: the start and the text.
    pub turns: HashMap<String, Vec<(i64, String)>>,
}

impl Sources {
    /// The same source gets its old label. `new.label` does not count.
    pub fn add(&mut self, new: Source) -> String {
        let same = |s: &&Source| {
            s.kind == new.kind
                && s.meeting == new.meeting
                && s.start_ms == new.start_ms
                && s.item == new.item
                && s.text == new.text
        };
        if let Some(known) = self.all.iter().find(same) {
            return known.label.clone();
        }
        let label = format!("S{}", self.all.len() + 1);
        self.all.push(Source {
            label: label.clone(),
            ..new
        });
        label
    }

    pub fn get(&self, label: &str) -> Option<&Source> {
        self.all.iter().find(|s| s.label == label)
    }

    pub fn all(&self) -> &[Source] {
        &self.all
    }

    pub fn cite(&self, label: &str) -> Option<Cite> {
        self.get(label).map(|s| Cite {
            label: s.label.clone(),
            kind: s.kind.into(),
            meeting_id: s.meeting.clone(),
            title: s.title.clone(),
            started_at: s.started_at,
            start_ms: s.start_ms,
            item_id: s.item.clone(),
            text: js::first(s.shown.as_ref().unwrap_or(&s.text), SHOWN).into(),
        })
    }

    pub fn cites(&self) -> Vec<Cite> {
        self.all
            .iter()
            .filter_map(|s| self.cite(&s.label))
            .collect()
    }

    /// The sources that this text names, in the order of `clean`: a number that the person sees stays the same.
    pub fn named(&self, text: &str) -> Vec<Cite> {
        clean(text, &mut self.clone()).cites
    }

    /// The turn that says the most words of this clause is the place that the mark opens.
    fn refine(&mut self, label: &str, clause: &str) {
        let Some(turns) = self.turns.get(label).filter(|t| t.len() > 1) else {
            return;
        };
        let words: HashSet<String> = words(clause).into_iter().collect();
        let (mut start, mut most) = (None, 0);
        for (at, text) in turns {
            let hits = self::words(text)
                .iter()
                .filter(|w| words.contains(*w))
                .count();
            if hits > most {
                (start, most) = (Some(*at), hits);
            }
        }
        let source = self.all.iter_mut().find(|s| s.label == label);
        if let (Some(source), Some(start)) = (source.filter(|s| s.kind == "transcript"), start) {
            source.start_ms = Some(start);
        }
    }
}

fn no_accents(text: &str) -> String {
    let text: String = text.nfd().collect();
    re!(r"\p{M}+", "u").remove_all(&text).to_lowercase()
}

/// Small letters without accents, and no punctuation.
pub fn simple(text: &str) -> String {
    let text = no_accents(text);
    let text = re!(r"[^\p{L}\p{N}\s]", "u").replace_all(&text, |_| " ".into());
    js::words(&text).join(" ")
}

/// Small letters, no accents, single spaces. Other than `simple`, it keeps the punctuation.
pub fn small_name(name: &str) -> String {
    js::words(&no_accents(name)).join(" ")
}

fn words(text: &str) -> Vec<String> {
    let text = no_accents(text);
    let all = re!(r"[\p{L}\p{N}]{2,}", "u").matches(&text).into_iter();
    let counts = |w: &&str| js::len(w) > 2 || w.bytes().any(|b| b.is_ascii_digit());
    all.filter(counts).map(Into::into).collect()
}

fn clause(before: &str) -> &str {
    let slice = js::last(before, CLAUSE);
    let end = ["\n", ". ", "! ", "? "]
        .iter()
        .filter_map(|e| slice.rfind(e))
        .max();
    end.map_or(slice, |at| &slice[at + 1..])
}

/// An answer that is ready for the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Clean {
    pub text: String,
    /// The sources that the text names, in this order.
    pub cites: Vec<Cite>,
}

/// `[S1, S3]` becomes `[S1][S3]`. A mark that the model invented goes away, and the text around it stays.
pub fn clean(answer: &str, sources: &mut Sources) -> Clean {
    let marks = re!(
        r"[ \t]*\[(\s*S\d+(?:\s*(?:,|;|and|e|y|und)\s*S\d+)*\s*)\](?!\()",
        "iu"
    );
    let (mut out, mut last) = (String::new(), 0);
    let mut labels: Vec<String> = vec![];
    for m in marks.all(answer) {
        out += &answer[last..m.start()];
        last = m.end();
        let inner = m.group(1).map_or("", |g| &answer[g]);
        let found = re!(r"S\d+", "i")
            .matches(inner)
            .into_iter()
            .map(str::to_uppercase);
        let valid: Vec<String> = found.filter(|l| sources.get(l).is_some()).collect();
        for label in &valid {
            if !labels.contains(label) {
                labels.push(label.clone());
                sources.refine(label, clause(&answer[..m.start()]));
            }
        }
        if !valid.is_empty() {
            if answer[m.start()..].starts_with([' ', '\t']) {
                out.push(' ');
            }
            valid.iter().for_each(|l| out += &format!("[{l}]"));
        }
    }
    out += &answer[last..];
    let out = re!(r"[ \t]+([.,;:!?])", "").replace_all(&out, |g| g.get(1).into());
    let out = re!(r"[ \t]{2,}", "").replace_all(&out, |_| " ".into());
    Clean {
        text: js::trim(&out).into(),
        cites: labels.iter().filter_map(|l| sources.cite(l)).collect(),
    }
}
