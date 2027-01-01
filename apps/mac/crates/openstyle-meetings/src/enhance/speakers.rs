//! The names of the voices: which lines the model sees (`nodes/identify-speakers.ts`), and which of its
//! names the transcript proves (`nodes/verify-evidence.ts`).

use super::{
    pieces::Text,
    spelling::{LETTERS_OF_A_NAME, distance, person},
};
use crate::merge::Speaker;
use openstyle_providers::{
    js::{self, Re},
    re,
};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};
use unicode_normalization::UnicodeNormalization;

/// The first lines of each voice always go to the model.
const FIRST_LINES: usize = 8;
pub(super) const LONGEST_QUOTE: usize = 160;
pub(super) const LONGEST_NAME: usize = 80;
const LONGEST_DETAIL: usize = 200;

/// Which lines the model saw, and why.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub pool_lines: usize,
    pub selected_lines: usize,
    pub anchor_lines: usize,
    pub cue_lines: usize,
    pub name_token_lines: usize,
    pub dropped_by_budget: usize,
}

fn is_upper(c: char) -> bool {
    let c = c.to_string();
    c != c.to_lowercase() && c == c.to_uppercase()
}

/// "I'm Ana", "aqui é o João".
fn introduces(text: &str) -> bool {
    const CUES: &str = r"(?<![\p{L}\p{N}])(?:this is|i'?m|i am|it'?s|it is|my name'?s|my name is|aqui\s+[eé]\s+(?:o|a)?|sou\s+(?:o|a)?|meu nome\s+[eé]|me chamo|soy|me llamo|je suis|je m'appelle|ich bin|mein name ist)\s+(\p{L})";
    // The pattern takes letters of both sizes, so the real letter decides.
    let all = re!(CUES, "iu").all(text).into_iter();
    all.filter_map(|m| text[m.range()].chars().next_back())
        .any(is_upper)
}

/// "Thanks, Ana": a capital letter that does not start a sentence.
fn has_name(text: &str) -> bool {
    let sentences = re!(r"(?<=[.!?])\s+", "u").split(text).into_iter();
    let mut words = sentences.flat_map(|s| js::words(s).into_iter().skip(1));
    words.any(|word| {
        let word = re!(r"^[^\p{L}]+", "u").remove_first(word);
        // One letter of JavaScript: a rare letter has two halves, and none of them is a capital.
        let first = word.chars().next().filter(|c| c.len_utf16() == 1);
        first.is_some_and(is_upper) && !re!(r"^I(?:'|’|$)", "").test(&word)
    })
}

/// The lines that can tell who speaks, as many as fit: the first ones of each voice, then
/// introductions, then other names, each with its neighbours. `open`: the voices without a name.
pub fn candidates<'t>(texts: &'t [Text], open: &[String], budget: usize) -> (Vec<&'t Text>, Stats) {
    let pool: Vec<&Text> = texts
        .iter()
        .filter(|t| t.speaker == Speaker::Me || t.speaker_label.is_some())
        .collect();
    let mut stats = Stats {
        pool_lines: pool.len(),
        ..Stats::default()
    };
    if pool.iter().map(|t| t.line.tokens()).sum::<usize>() <= budget {
        stats.selected_lines = pool.len();
        return (pool, stats);
    }
    let mut chosen = HashSet::new();
    let (mut used, mut dropped) = (0, 0);
    // True when the line is new and fits.
    let mut add = |i: usize| {
        if chosen.contains(&i) {
            return false;
        }
        let cost = pool[i].line.tokens();
        if used + cost > budget {
            dropped += 1;
            return false;
        }
        used += cost;
        chosen.insert(i)
    };
    let mut lines: HashMap<&str, usize> = HashMap::new();
    for (i, text) in pool.iter().enumerate() {
        let Some(label) = text.speaker_label.as_ref().filter(|l| open.contains(l)) else {
            continue;
        };
        let count = lines.entry(label).or_default();
        if *count < FIRST_LINES {
            *count += 1;
            stats.anchor_lines += usize::from(add(i));
        }
    }
    for (tells, count) in [
        (introduces as fn(&str) -> bool, &mut stats.cue_lines),
        (has_name, &mut stats.name_token_lines),
    ] {
        for i in (0..pool.len()).filter(|i| tells(&pool[*i].line.text)) {
            let near = [
                Some(i),
                Some(i + 1).filter(|n| *n < pool.len()),
                i.checked_sub(1),
            ];
            *count += near.into_iter().flatten().filter(|n| add(*n)).count();
        }
    }
    stats.dropped_by_budget = dropped;
    let all = (0..pool.len()).filter(|i| chosen.contains(i));
    let all: Vec<&Text> = all.map(|i| pool[i]).collect();
    stats.selected_lines = all.len();
    (all, stats)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Name,
    Role,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    /// The voice says its own name.
    SelfIntroduction,
    /// Somebody else says it.
    AddressedAs,
    RoleDetail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    UnknownLabel,
    UnknownSegment,
    NoQuote,
    QuoteTooLong,
    QuoteNotInSegment,
    EmptyName,
    LabelEcho,
    NameNotInQuote,
    NotSelfIntroduction,
    OtherSpeakerIntro,
    DuplicateSameName,
    ConflictLost,
}

/// One answer of the model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub unit_key: String,
    pub llm_call_id: Option<i64>,
    /// Its place in the answer.
    pub seq: i64,
    pub segment_id: String,
    pub quote: String,
    pub label: String,
    pub kind: Kind,
    pub name: String,
}

/// The lines that one call showed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    pub unit_key: String,
    pub call_id: Option<i64>,
    pub segment_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Kept,
    Dropped,
}

/// What became of one answer, for the page that shows the calls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub unit_key: String,
    pub llm_call_id: Option<i64>,
    pub seq: i64,
    pub label: String,
    pub proposed_kind: Kind,
    pub proposed_name: String,
    pub segment_id: String,
    pub quote: String,
    pub evidence_type: Option<Evidence>,
    pub status: Status,
    pub reason: Option<Reason>,
    pub detail: Option<String>,
    pub final_name: Option<String>,
    pub respelled_from: Option<String>,
    pub winner_call_id: Option<i64>,
}

/// The one name for a voice that the person can confirm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub label: String,
    pub kind: Kind,
    pub name: String,
    pub evidence: String,
    pub evidence_type: Evidence,
    pub segment_id: String,
}

/// What the check knows about the meeting.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Known {
    pub segments: Vec<Text>,
    /// The voices without a name.
    pub open: Vec<String>,
    pub title: Option<String>,
    /// What the person wrote about the meeting and its folder.
    pub context: Option<String>,
    pub attendee_names: Vec<String>,
    /// The person at this Mac. No other voice gets this name.
    pub owner_name: Option<String>,
}

fn plain(text: &str) -> String {
    let text: String = text.nfkc().collect();
    let text = text.replace(['‘', '’', 'ʼ'], "'").replace(['“', '”'], "\"");
    js::words(&text.to_lowercase()).join(" ")
}

/// A word of the text, and not a part of one.
const START: &str = r"(?<![\p{L}\p{N}])";
const END: &str = r"(?![\p{L}\p{N}])";

fn escaped(text: &str) -> String {
    re!(r"[.*+?^${}()|[\]\\]", "").replace_all(text, |g| format!("\\{}", g.get(0)))
}

fn has_word(text: &str, word: &str) -> bool {
    Re::new(&format!("{START}{}{END}", escaped(word)), "u").test(text)
}

fn reads_as_introduction(quote: &str, name: &str) -> bool {
    const CUES: &str = "this is|i'?m|i am|it'?s|it is|my name'?s|my name is|aqui [eé](?: o| a)?|sou(?: o| a)?|meu nome [eé]|me chamo|soy|me llamo|mi nombre es|je suis|je m'appelle|ich bin|mein name ist";
    // "So Tom, SVP of kiosks here", and not "Hello, Mike".
    const CLAUSE: &str =
        r"(?:^|[.!?]\s+)(?:(?:so|ok|okay|alright|well|yeah|and|então|bom|oi|olá)[,\s]+)?";
    const TITLES: &str = "(?:svp|evp|vp|ceo|cto|cfo|coo|cio|cpo|vice president|president|director|diretor|diretora|manager|gerente|founder|co-founder|chief|engineer|engenheiro|engenheira|architect|head of|lead of|principal|partner|consultant|analyst|recruiter)";
    let n = escaped(name);
    let pattern = format!(
        r"{START}({CUES})\s+{n}{END}|{START}{n}\s+(here|speaking|falando|aqui){END}|{CLAUSE}{n},\s*{TITLES}{END}"
    );
    !name.is_empty() && Re::new(&pattern, "u").test(quote)
}

/// "I'm Ana", and not "this is Ana": that can also be another person.
fn introduces_itself(quote: &str, name: &str) -> bool {
    const CUES: &str = "i'?m|i am|my name'?s|my name is|sou(?: o| a)?|meu nome [eé]|me chamo|soy|me llamo|je suis|je m'appelle|ich bin|mein name ist";
    let pattern = format!(r"{START}(?:{CUES})\s+{}{END}", escaped(name));
    !name.is_empty() && Re::new(&pattern, "u").test(quote)
}

fn first_word(text: &str) -> &str {
    text.split(' ').next().unwrap_or_default()
}

/// The part of the name that the quote holds. People say first names, and the calendar has full ones.
fn said(quote: &str, name: &str, guests: &[String]) -> Option<String> {
    let guest = plain(&person(name, guests));
    let names = [name, &guest];
    let whole = names.iter().find(|n| has_word(quote, n));
    if let Some(name) = whole {
        return Some((*name).into());
    }
    let mut firsts = names.iter().map(|n| first_word(n));
    if let Some(first) = firsts.find(|f| !f.is_empty() && has_word(quote, f)) {
        return Some(first.into());
    }
    let first = first_word(name);
    let long = |w: &str| js::len(w) >= LETTERS_OF_A_NAME;
    let words = re!(r"[\p{L}\p{N}']+", "u").matches(quote);
    let near = words
        .into_iter()
        .find(|w| long(w) && distance(first, w) == 1);
    near.filter(|_| long(first)).map(Into::into)
}

/// "Them 2" or "2" is no name.
pub fn is_label(text: &str) -> bool {
    re!(
        r"^(?:me|them(?:\s*\d+)?|speaker\s*\d+|label\s*\d+|\d+)$",
        "iu"
    )
    .test(js::trim(text))
}

/// An answer after the checks.
struct Judged<'p> {
    proposal: &'p Proposal,
    name: String,
    evidence: Option<Evidence>,
    start_ms: i64,
    fault: Option<(Reason, String)>,
    /// The part of the name in the quote.
    said: Option<String>,
}

/// The first check that fails decides.
fn judge<'p>(
    p: &'p Proposal,
    known: &Known,
    shown: &HashMap<&str, HashSet<&str>>,
    texts: &HashMap<&str, &Text>,
) -> Judged<'p> {
    let mut own = Judged {
        proposal: p,
        name: js::first(js::trim(&p.name), LONGEST_NAME).into(),
        evidence: None,
        start_ms: 0,
        fault: None,
        said: None,
    };
    own.fault = check(p, known, shown, texts, &mut own)
        .err()
        .map(|(reason, text)| (reason, text.into()));
    own
}

fn check(
    p: &Proposal,
    known: &Known,
    shown: &HashMap<&str, HashSet<&str>>,
    texts: &HashMap<&str, &Text>,
    own: &mut Judged,
) -> Result<(), (Reason, &'static str)> {
    if !known.open.contains(&p.label) {
        return Err((
            Reason::UnknownLabel,
            "The label is not open for a suggestion.",
        ));
    }
    let seen = shown
        .get(&*p.unit_key)
        .is_some_and(|s| s.contains(&*p.segment_id));
    let Some(text) = texts.get(&*p.segment_id).filter(|_| seen) else {
        return Err((
            Reason::UnknownSegment,
            "The line was not shown to the model.",
        ));
    };
    own.start_ms = text.start_ms;
    let quote = plain(&p.quote);
    if quote.is_empty() {
        return Err((Reason::NoQuote, "The quote is empty."));
    }
    if js::len(js::trim(&p.quote)) > LONGEST_QUOTE {
        return Err((
            Reason::QuoteTooLong,
            "The quote is longer than 160 characters.",
        ));
    }
    if !plain(&text.line.text).contains(&quote) {
        return Err((
            Reason::QuoteNotInSegment,
            "The quote is not in the cited line.",
        ));
    }
    // The line tells it, and not the model.
    let evidence = match p.kind {
        Kind::Role => Evidence::RoleDetail,
        Kind::Name if text.speaker_label.as_ref() == Some(&p.label) => Evidence::SelfIntroduction,
        Kind::Name => Evidence::AddressedAs,
    };
    own.evidence = Some(evidence);
    if own.name.is_empty() {
        return Err((Reason::EmptyName, "The name is empty."));
    }
    if is_label(&own.name) {
        return Err((
            Reason::LabelEcho,
            "The suggestion only repeats a speaker label.",
        ));
    }
    if p.kind == Kind::Role {
        return Ok(());
    }
    let name = plain(&own.name);
    let owner = plain(known.owner_name.as_deref().unwrap_or_default());
    let first_of_owner = js::len(&name) >= 3 && !name.contains(' ') && first_word(&owner) == name;
    if !owner.is_empty() && (name == owner || first_of_owner) {
        return Err((
            Reason::LabelEcho,
            "The proposed name matches the recording owner (Me).",
        ));
    }
    own.said = said(&quote, &name, &known.attendee_names);
    let Some(said) = &own.said else {
        let guest = known.attendee_names.iter().any(|a| plain(a) == name);
        return match guest {
            true => Ok(()),
            false => Err((Reason::NameNotInQuote, "The name is not in the quote.")),
        };
    };
    match evidence {
        Evidence::SelfIntroduction if !reads_as_introduction(&quote, said) => Err((
            Reason::NotSelfIntroduction,
            "The quote does not read as a self-introduction.",
        )),
        Evidence::AddressedAs if introduces_itself(&quote, said) => Err((
            Reason::OtherSpeakerIntro,
            "The quote is another speaker's self-introduction.",
        )),
        _ => Ok(()),
    }
}

/// Only the first name, when nothing in the meeting holds the rest: the model made it up.
fn supported(name: &str, support: &[String]) -> String {
    let words = js::words(name);
    let Some((first, rest)) = words.split_first().filter(|(_, rest)| !rest.is_empty()) else {
        return name.into();
    };
    let rest = plain(&rest.join(" "));
    match support.iter().any(|t| has_word(t, &rest)) {
        true => name.into(),
        false => (*first).into(),
    }
}

/// An answer that passed the checks.
struct Passed<'p> {
    at: usize,
    proposal: &'p Proposal,
    evidence: Evidence,
    start_ms: i64,
    name: String,
    respelled_from: Option<String>,
    detail: Option<String>,
}

/// The better proof first: a name before a role, the own words before those of others, then the time.
fn better(a: &Passed, b: &Passed) -> Ordering {
    let rank = |p: &Passed| (p.proposal.kind == Kind::Role, p.evidence, p.start_ms);
    let text = |p: &Passed| {
        (
            p.proposal.segment_id.clone(),
            p.proposal.unit_key.clone(),
            p.proposal.seq,
        )
    };
    rank(a).cmp(&rank(b)).then_with(|| text(a).cmp(&text(b)))
}

/// Checks each answer against the transcript, and chooses one name for each voice.
pub fn verify(
    known: &Known,
    proposals: &[Proposal],
    shown: &[Shown],
) -> (Vec<Verdict>, Vec<Suggestion>) {
    let shown = shown.iter().map(|s| {
        let ids: HashSet<&str> = s.segment_ids.iter().map(|id| &**id).collect();
        (&*s.unit_key, ids)
    });
    let shown = shown.collect();
    let texts = known.segments.iter().map(|t| (&*t.line.id, t)).collect();
    let judged: Vec<Judged> = proposals
        .iter()
        .map(|p| judge(p, known, &shown, &texts))
        .collect();
    let cut = |text: String| Some(js::first(&text, LONGEST_DETAIL).to_owned());

    let mut verdicts: Vec<Verdict> = judged
        .iter()
        .map(|j| Verdict {
            unit_key: j.proposal.unit_key.clone(),
            llm_call_id: j.proposal.llm_call_id,
            seq: j.proposal.seq,
            label: j.proposal.label.clone(),
            proposed_kind: j.proposal.kind,
            proposed_name: j.proposal.name.clone(),
            segment_id: j.proposal.segment_id.clone(),
            quote: j.proposal.quote.clone(),
            evidence_type: j.evidence,
            status: Status::Dropped,
            reason: j.fault.as_ref().map(|(reason, _)| *reason),
            detail: j.fault.as_ref().map(|(_, text)| text.clone()),
            final_name: None,
            respelled_from: None,
            winner_call_id: None,
        })
        .collect();

    let mut support = None;
    let mut voices: Vec<(&str, Vec<Passed>)> = vec![];
    for (at, j) in judged.iter().enumerate() {
        let Some(evidence) = j.evidence.filter(|_| j.fault.is_none()) else {
            continue;
        };
        let mut own = Passed {
            at,
            proposal: j.proposal,
            evidence,
            start_ms: j.start_ms,
            name: j.name.clone(),
            respelled_from: None,
            detail: None,
        };
        if j.proposal.kind == Kind::Name {
            let guest = person(&j.name, &known.attendee_names);
            if guest != j.name {
                own.respelled_from = Some(std::mem::replace(&mut own.name, guest));
            }
            if j.said.as_ref().is_some_and(|s| !s.contains(' ')) {
                let all = support.get_or_insert_with(|| {
                    let texts = known.segments.iter().map(|t| &t.line.text);
                    let more = [&known.title, &known.context].into_iter().flatten();
                    let all = known.attendee_names.iter().chain(more).chain(texts);
                    all.map(|t| plain(t))
                        .filter(|t| !t.is_empty())
                        .collect::<Vec<_>>()
                });
                let kept = supported(&own.name, all);
                if kept != own.name {
                    own.detail = cut(format!(
                        "Kept the first name only. The meeting does not hold: {}",
                        own.name
                    ));
                    own.name = kept;
                }
            }
        }
        match voices
            .iter_mut()
            .find(|(label, _)| *label == j.proposal.label)
        {
            Some((_, all)) => all.push(own),
            None => voices.push((&j.proposal.label, vec![own])),
        }
    }

    let mut suggestions = vec![];
    for (label, mut all) in voices {
        all.sort_by(better);
        let mut all = all.into_iter();
        let winner = all.next().expect("one at least");
        for loser in all {
            let same = loser.name.to_lowercase() == winner.name.to_lowercase();
            let verdict = &mut verdicts[loser.at];
            (verdict.reason, verdict.detail) = match same {
                true => (
                    Some(Reason::DuplicateSameName),
                    cut(format!("Same name as the winner: {}", winner.name)),
                ),
                false => (
                    Some(Reason::ConflictLost),
                    cut(format!("Lost to: {}", winner.name)),
                ),
            };
            verdict.winner_call_id = winner.proposal.llm_call_id;
        }
        let verdict = &mut verdicts[winner.at];
        verdict.status = Status::Kept;
        verdict.final_name = Some(winner.name.clone());
        verdict.respelled_from = winner.respelled_from;
        verdict.detail = winner.detail;
        suggestions.push(Suggestion {
            label: label.into(),
            kind: winner.proposal.kind,
            name: winner.name,
            evidence: winner.proposal.quote.clone(),
            evidence_type: winner.evidence,
            segment_id: winner.proposal.segment_id.clone(),
        });
    }
    // The labels are numbers.
    suggestions.sort_by_key(|s| (s.label.parse::<u64>().unwrap_or(u64::MAX), s.label.clone()));
    (verdicts, suggestions)
}
