//! Splits the text of one piece between its speakers, with the time of each word (`splitAlignedChunk`
//! in `segmenter.ts`).

use crate::segmenter::{Turn, round};
use openstyle_providers::{js, re};
use serde::{Deserialize, Serialize};

/// A shorter part is a false change of the diarizer.
const SHORTEST: i64 = 1000;
/// An overlap of two turns up to this is noise.
const OVERLAP: f64 = 300.0;

/// A word and its time from the start of the piece.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Word {
    pub text: String,
    pub start_ms: f64,
    pub end_ms: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub speaker_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Split {
    /// Empty: the piece stays as it is.
    pub parts: Vec<Part>,
    /// Changes of the speaker that were not at the end of a sentence.
    pub cuts_dropped: usize,
    pub same_speaker_merges: usize,
}

const QUOTES: [char; 6] = ['"', '\u{201d}', '\'', '\u{2019}', '\u{bb}', '\u{203a}'];
/// "sabe?" ends no turn: the same person goes on.
const TAGS: [&str; 9] = [
    "sabe", "tá", "ta", "né", "ne", "certo", "entendeu", "viu", "ok",
];

fn ends_sentence(word: &str) -> bool {
    js::trim(word)
        .trim_end_matches(QUOTES)
        .ends_with(['.', '?', '!'])
}

fn ends_turn(word: &str) -> bool {
    let word = js::trim(word).trim_end_matches(QUOTES);
    match word.strip_suffix('?') {
        Some(question) => !TAGS.contains(&&*question.to_lowercase()),
        None => word.ends_with(['.', '!']),
    }
}

/// What one speaker said in a part.
#[derive(Clone)]
struct Share {
    speaker: String,
    words: usize,
    time: i64,
}

#[derive(Clone)]
struct Group {
    start: i64,
    end: i64,
    text: String,
    /// In the order in which they came.
    shares: Vec<Share>,
}

impl Group {
    fn length(&self) -> i64 {
        self.end - self.start
    }

    /// The one with the most words, then with the most time, then the first.
    fn speaker(&self) -> &str {
        let mut best = &self.shares[0];
        for share in &self.shares[1..] {
            if (share.words, share.time) > (best.words, best.time) {
                best = share;
            }
        }
        &best.speaker
    }

    fn add(&mut self, next: Self) {
        self.start = self.start.min(next.start);
        self.end = self.end.max(next.end);
        self.text = format!("{} {}", self.text, next.text);
        for share in next.shares {
            match self.shares.iter_mut().find(|s| s.speaker == share.speaker) {
                Some(own) => {
                    (own.words, own.time) = (own.words + share.words, own.time + share.time)
                }
                None => self.shares.push(share),
            }
        }
    }
}

/// Joins the groups from `at` on.
fn join(groups: &mut Vec<Group>, at: usize, count: usize) {
    let rest: Vec<Group> = groups.drain(at + 1..at + count).collect();
    rest.into_iter().for_each(|g| groups[at].add(g));
}

/// A short group goes to its longer neighbour, or to the one before it.
fn join_short(groups: &mut Vec<Group>) {
    let mut i = 0;
    while i < groups.len() {
        let length = |i: Option<usize>| i.and_then(|i| groups.get(i)).map_or(-1, Group::length);
        let (before, after) = (length(i.checked_sub(1)), length(Some(i + 1)));
        if groups[i].length() >= SHORTEST || groups.len() == 1 {
            i += 1;
            continue;
        }
        let at = if after > before { i } else { i - 1 };
        join(groups, at, 2);
        i = 0;
    }
}

/// A, B, A becomes A when B does not start after the end of a sentence.
fn join_interruptions(groups: &mut Vec<Group>) {
    let mut i = 1;
    while i + 1 < groups.len() {
        let [a, b, c] = &groups[i - 1..=i + 1] else {
            unreachable!("three groups")
        };
        let reply = js::words(&a.text).last().is_some_and(|w| ends_sentence(w));
        if a.speaker() == c.speaker() && a.speaker() != b.speaker() && !reply {
            join(groups, i - 1, 3);
            i = 1;
        } else {
            i += 1;
        }
    }
}

fn join_same(groups: &mut Vec<Group>) -> usize {
    let before = groups.len();
    let mut i = 1;
    while i < groups.len() {
        match groups[i - 1].speaker() == groups[i].speaker() {
            true => join(groups, i - 1, 2),
            false => i += 1,
        }
    }
    before - groups.len()
}

/// Two or more persons speak in this time.
pub fn is_mixed(start_ms: i64, end_ms: i64, turns: &[Turn]) -> bool {
    let inside = turns.iter().filter(|t| {
        let end = (end_ms as f64).min(t.end_time_seconds * 1000.0);
        end - (start_ms as f64).max(t.start_time_seconds * 1000.0) > OVERLAP
    });
    let mut speakers = inside.map(|t| &t.speaker_id);
    let first = speakers.next();
    speakers.any(|s| Some(s) != first)
}

/// `source`: the text of the speech model. When it has the same number of words, the parts get its
/// punctuation.
pub fn split(start_ms: i64, words: &[Word], turns: &[Turn], source: Option<&str>) -> Split {
    let ms = |seconds: f64| round(seconds * 1000.0);
    let turns = turns.iter();
    let mut turns: Vec<(f64, f64, &String)> = turns
        .map(|t| {
            (
                ms(t.start_time_seconds),
                ms(t.end_time_seconds),
                &t.speaker_id,
            )
        })
        .collect();
    turns.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The turn at this time, else the nearest one.
    let speaker = |at: f64| {
        let far = |t: &(f64, f64, &String)| (t.0 - at).max(at - t.1).max(0.0);
        let mut best = turns.first()?;
        for turn in &turns[1..] {
            if far(turn) < far(best) {
                best = turn;
            }
        }
        Some(best.2.clone())
    };
    let tokens = source.map(js::words).filter(|t| t.len() == words.len());
    let mut kept: Vec<Group> = vec![];
    for (i, word) in words.iter().enumerate() {
        if !word.start_ms.is_finite() || !word.end_ms.is_finite() {
            continue;
        }
        let at = |ms: f64| round(start_ms as f64 + ms) as i64;
        let (start, end) = (at(word.start_ms), at(word.end_ms));
        let Some(speaker) = speaker((start + end) as f64 / 2.0) else {
            return Split::default();
        };
        let text = tokens.as_ref().map_or(js::trim(&word.text), |t| t[i]);
        if re!(r"\p{L}|\p{N}", "u").test(text) {
            let share = Share {
                speaker,
                words: 1,
                time: end - start,
            };
            kept.push(Group {
                start,
                end,
                text: text.into(),
                shares: vec![share],
            });
        }
    }
    // A change counts only at the end of a sentence, or one word next to it.
    let mut out = Split::default();
    let mut cuts = std::collections::HashSet::new();
    for b in 1..kept.len() {
        if kept[b - 1].speaker() == kept[b].speaker() {
            continue;
        }
        let near = [b, b - 1, b + 1]
            .into_iter()
            .filter(|c| (1..kept.len()).contains(c));
        match near.into_iter().find(|c| ends_turn(&kept[c - 1].text)) {
            Some(cut) => _ = cuts.insert(cut),
            None => out.cuts_dropped += 1,
        }
    }
    let mut groups: Vec<Group> = vec![];
    for (i, word) in kept.into_iter().enumerate() {
        match groups.last_mut() {
            Some(last) if !cuts.contains(&i) => last.add(word),
            _ => groups.push(word),
        }
    }
    // A joined group can have another speaker, so all of it runs again until nothing changes.
    loop {
        let before = groups.len();
        join_short(&mut groups);
        join_interruptions(&mut groups);
        out.same_speaker_merges += join_same(&mut groups);
        if groups.len() == before {
            break;
        }
    }
    let part = |g: Group| Part {
        start_ms: g.start,
        end_ms: g.end.max(g.start + 1),
        speaker_id: g.speaker().into(),
        text: g.text,
    };
    out.parts = groups.into_iter().map(part).collect();
    out
}
