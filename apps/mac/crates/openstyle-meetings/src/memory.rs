//! What a model reads of earlier meetings in the same folder (`workflow/folder-memory.ts`): short places for the
//! summary, and only names for the corrections.

use openstyle_providers::{js, re};
use serde::{Deserialize, Serialize};

const LABEL: &str = "Earlier meetings in this folder (for context only; do not copy; facts of THIS meeting come only from its transcript):";
/// How many places the search gives, and how many the summary reads.
pub const PLACES: usize = 12;
pub const SHOWN: usize = 6;
/// UTF-16 units of a place, and of all with the label.
pub const PLACE: usize = 320;
const ALL: usize = 2_000;
const TERMS: usize = 20;
const WORDS: usize = 3;
/// They have a large letter and are no names.
const NOT_TERMS: &str = "i i'm i've i'll i'd ok okay yeah yes no mr mrs ms dr monday tuesday wednesday thursday friday saturday sunday january february march april may june july august september october november december segunda terça quarta quinta sexta sábado domingo janeiro fevereiro março abril maio junho julho agosto setembro outubro novembro dezembro";
/// The large letter of the first word says nothing. Another first word can start a name.
const STARTERS: &str = "a an the this that these those then and but so or if when also we you he she they it our my your their in on at for with from to after before o os as um uma e mas então nós eu ele ela eles no na em para com";

/// A place of an earlier meeting.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    /// In the index.
    pub id: i64,
    pub meeting: String,
    /// `summary` or `transcript`.
    pub kind: String,
    pub at: Option<i64>,
    /// The date of `at` on this Mac.
    pub day: Option<String>,
    pub text: String,
}

/// In the save point of a run, and its ids in the record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    pub model_id: String,
    pub meeting_ids: Vec<String>,
    pub chunk_ids: Vec<i64>,
    /// For the summary.
    pub text: String,
    /// For the corrections.
    pub terms: Vec<String>,
}

fn is_in(list: &str, word: &str) -> bool {
    let word = word.to_lowercase();
    list.split(' ').any(|w| w == word)
}

fn is_term(word: &str, first: bool) -> bool {
    if is_in(NOT_TERMS, word) {
        return false;
    }
    let small = |t: &str| re!(r"\p{Ll}", "u").count(t) > 0;
    let large = |t: &str| re!(r"\p{Lu}", "u").count(t) > 0;
    let (head, rest) = word.split_at(word.chars().next().map_or(0, char::len_utf8));
    // "iPhone" and "CRM" are names at each place.
    if small(head) && large(rest) || js::len(word) >= 2 && !small(word) {
        return true;
    }
    !first && large(head)
}

/// The names and the special words in the texts, the most frequent first.
pub fn terms<'t>(texts: impl IntoIterator<Item = &'t str>) -> Vec<String> {
    // The key, the term and how often it comes.
    let mut all: Vec<(String, String, usize)> = vec![];
    let mut add = |run: &mut Vec<&str>| {
        for words in run.chunks(WORDS) {
            let term = words.join(" ");
            let key = term.to_lowercase();
            match all.iter_mut().find(|(k, ..)| *k == key) {
                _ if js::len(&term) < 2 => {}
                Some((_, _, n)) => *n += 1,
                None => all.push((key, term, 1)),
            }
        }
        run.clear();
    };
    for text in texts {
        let mut start = 0;
        let ends = re!(r"[.!?…:;]+\s+|\n+|\s[-*•]\s", "").all(text);
        let ends = ends.into_iter().map(|m| m.range());
        for end in ends.chain(std::iter::once(text.len()..text.len())) {
            let sentence = &text[start..end.start];
            start = end.end;
            let words = re!(r"\p{L}[\p{L}\p{N}'’-]*", "gu").matches(sentence);
            let mut run = vec![];
            for (i, word) in words.iter().enumerate() {
                let starts_name = i == 0
                    && re!(r"^\p{Lu}", "u").count(word) > 0
                    && !is_in(STARTERS, word)
                    && !is_in(NOT_TERMS, word)
                    && words.get(1).is_some_and(|w| is_term(w, false));
                if starts_name || is_term(word, i == 0) {
                    run.push(*word);
                } else {
                    add(&mut run);
                }
            }
            add(&mut run);
        }
    }
    all.sort_by_key(|(_, _, n)| std::cmp::Reverse(*n));
    all.into_iter()
        .take(TERMS)
        .map(|(_, term, _)| term)
        .collect()
}

/// The own words first, then those of the folder that are new.
pub fn with_terms(mut own: Vec<String>, folder: &[String]) -> Vec<String> {
    for term in folder {
        let key = term.to_lowercase();
        if own.iter().all(|t| t.to_lowercase() != key) {
            own.push(term.clone());
        }
    }
    own
}

/// The places that fit, in the order of time. `None`: there is none.
pub fn memory(model: &str, places: Vec<Place>) -> Option<Memory> {
    let line = |p: &Place| {
        let day = p.day.as_deref().unwrap_or("unknown date");
        format!("- {day} (earlier {}): {}", p.kind, p.text)
    };
    let (mut used, mut size) = (vec![], js::len(LABEL));
    for place in places {
        let more = 1 + js::len(&line(&place));
        if size + more <= ALL {
            size += more;
            used.push(place);
        }
    }
    if used.is_empty() {
        return None;
    }
    let mut meeting_ids: Vec<String> = vec![];
    for place in &used {
        if !meeting_ids.contains(&place.meeting) {
            meeting_ids.push(place.meeting.clone());
        }
    }
    let chunk_ids = used.iter().map(|p| p.id).collect();
    let terms = terms(used.iter().map(|p| &*p.text));
    used.sort_by_key(|p| (p.at.unwrap_or(0), p.id));
    let lines = std::iter::once(LABEL.to_owned()).chain(used.iter().map(line));
    Some(Memory {
        model_id: model.into(),
        meeting_ids,
        chunk_ids,
        text: lines.collect::<Vec<_>>().join("\n"),
        terms,
    })
}
