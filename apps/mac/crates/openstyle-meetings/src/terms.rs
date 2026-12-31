//! The words that the speech model should know for one meeting: the name of the owner, the names in the
//! calendar, and the names in the text that the person wrote about the meeting (`bias-terms.ts`,
//! `context-terms.ts`).

use openstyle_providers::{js, re};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

/// The hint has room for about 900 characters.
const MOST_TERMS: usize = 30;
const MOST_ATTENDEES: usize = 20;
/// A line with so many words is a sentence. One capital word in it is no name.
const SENTENCE: usize = 4;

/// Words of a calendar that are no names.
const NOISE: &str = "organizer optional required home office bedtime edit weekly monthly daily quarterly sync meeting call update review planning session product catchup catch-up standup stand-up checkin check-in huddle team project general all-hands allhands";
/// Parts of a domain that are not the company.
const NO_COMPANY: &str = "com net org io co dev ai app info me us uk br ca de fr es it nl au jp in";

fn is_noise(word: &str) -> bool {
    let word = word.to_lowercase();
    NOISE.split(' ').any(|n| n == word)
}

/// Only for ASCII: the words here have no other letters.
fn title(word: &str) -> String {
    let (first, rest) = word.split_at(1.min(word.len()));
    first.to_uppercase() + &rest.to_lowercase()
}

/// A capital that is not the first letter, as in "ecoATM".
fn is_mixed(word: &str) -> bool {
    word.bytes().skip(1).any(|b| b.is_ascii_uppercase())
}

/// "doe" of "mail.doe.com.br".
fn company(domain: &str) -> Option<String> {
    let domain = domain.to_lowercase();
    let parts: Vec<&str> = domain.split('.').filter(|p| !p.is_empty()).collect();
    let (_, before) = parts.split_last()?;
    let known = |p: &&&str| !NO_COMPANY.split(' ').any(|n| n == **p);
    let word = before.iter().rev().find(known).or(before.first())?;
    let good = re!(r"^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$", "");
    (word.len() >= 2 && good.test(word)).then(|| (*word).to_owned())
}

/// "Grace Gao" of "grace.gao".
fn person(mailbox: &str) -> Option<String> {
    let parts = mailbox.split(['.', '_', '-']).filter(|p| !p.is_empty());
    let parts: Vec<&str> = parts.collect();
    match parts[..] {
        [] => None,
        [one] => (one.len() >= 2 && !is_noise(one)).then(|| title(one)),
        _ => Some(parts.into_iter().map(title).collect::<Vec<_>>().join(" ")),
    }
}

/// Keeps the first of each term. Capitals do not count.
#[derive(Default)]
struct Terms {
    seen: HashSet<String>,
    all: Vec<String>,
}

impl Terms {
    fn add(&mut self, term: &str) {
        let term = js::trim(term);
        if self.seen.insert(term.to_lowercase()) {
            self.all.push(term.into());
        }
    }
}

/// Names and companies in a text, for example a list of guests from a calendar.
pub fn of_context(context: &str) -> Vec<String> {
    let text = re!(r"\boutside working hours\b", "i").replace_all(context, |_| " ".into());
    let mut terms = Terms::default();
    let mut add = |term: &str| {
        if js::trim(term).len() >= 2 {
            terms.add(term);
        }
    };
    for line in text.split('\n') {
        let line = line.trim_start_matches(|c| c == '(' || js::is_space(c));
        let line = line.trim_end_matches(|c| c == ')' || js::is_space(c));
        let words = re!(
            r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]*[A-Za-z0-9]|[A-Za-z][A-Za-z0-9'-]*",
            ""
        )
        .matches(line);
        let sentence = words.len() >= SENTENCE;
        // Two capital words are a name. More are a title, and only its mixed words count.
        let mut run: Vec<&str> = vec![];
        let end = |run: &mut Vec<&str>, add: &mut dyn FnMut(&str)| {
            match run[..] {
                [a, b] => add(&format!("{a} {b}")),
                [one] if !sentence => add(one),
                _ => run.iter().filter(|w| is_mixed(w)).for_each(|w| add(w)),
            }
            run.clear();
        };
        for word in words {
            if let Some((mailbox, domain)) = word.split_once('@').filter(|(m, _)| !m.is_empty()) {
                [person(mailbox), company(domain)]
                    .iter()
                    .flatten()
                    .for_each(|t| add(t));
                end(&mut run, &mut add);
            } else if is_noise(word) {
                // It does not split a name.
            } else if word.len() >= 2 && word.bytes().any(|b| b.is_ascii_uppercase()) {
                run.push(word);
            } else {
                end(&mut run, &mut add);
            }
        }
        end(&mut run, &mut add);
    }
    terms.all.truncate(MOST_TERMS);
    terms.all
}

#[derive(Deserialize)]
struct Attendee {
    #[serde(default)]
    name: serde_json::Value,
    #[serde(default)]
    email: serde_json::Value,
}

fn letters(text: &str) -> usize {
    re!(r"\p{L}", "u").count(text)
}

/// "First Last" of first.last@example.com.
fn name_of_address(address: &str) -> Option<String> {
    let (mailbox, _) = address.split_once('@')?;
    let (first, last) = mailbox.split_once('.')?;
    let good = |p: &str| re!(r"^\p{L}{2,}$", "u").test(p);
    let title = |p: &str| {
        let mut letters = p.chars();
        let first = letters.next().into_iter().flat_map(char::to_uppercase);
        first.collect::<String>() + &letters.as_str().to_lowercase()
    };
    (good(first) && good(last)).then(|| format!("{} {}", title(first), title(last)))
}

/// The first names of the first 20 guests. In a test with 14 meetings, first names were better than
/// full names.
fn attendees(json: Option<&str>) -> Vec<String> {
    let list: Vec<serde_json::Value> = json
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default();
    let list = list
        .into_iter()
        .filter_map(|a| serde_json::from_value::<Attendee>(a).ok());
    let names = list.filter_map(|a| {
        let name = js::trim(a.name.as_str().unwrap_or(""));
        if !name.is_empty() && !name.contains('@') {
            return Some(name.to_owned());
        }
        let address = js::trim(a.email.as_str().unwrap_or(""));
        name_of_address(if address.is_empty() { name } else { address })
    });
    let first = |name: String| js::words(&name).first().map(|w| (*w).to_owned());
    let people = names.filter(|n| letters(n) >= 2).take(MOST_ATTENDEES);
    people
        .filter_map(first)
        .filter(|n| letters(n) >= 2)
        .collect()
}

/// `guests`: `meetings.calendar_attendees`. `context`: what the person wrote about the meeting.
pub fn of_meeting(owner: Option<&str>, guests: Option<&str>, context: Option<&str>) -> Vec<String> {
    let mut terms = Terms::default();
    let owner = js::trim(owner.unwrap_or(""));
    if letters(owner) >= 2 {
        terms.add(owner);
    }
    let rest = attendees(guests)
        .into_iter()
        .chain(of_context(context.unwrap_or("")));
    rest.for_each(|t| terms.add(&t));
    terms.all
}

/// The terms of the meeting and then the vocabulary. A word that is in both is written as in the
/// vocabulary.
pub fn with_vocabulary(meeting: &[String], vocabulary: &[String]) -> Vec<String> {
    let mut written: HashMap<String, &str> = HashMap::new();
    for term in vocabulary {
        let term = js::trim(term);
        written.entry(term.to_lowercase()).or_insert(term);
    }
    let mut terms = Terms::default();
    for term in meeting.iter().chain(vocabulary).map(|t| js::trim(t)) {
        if !term.is_empty() {
            terms.add(written.get(&term.to_lowercase()).unwrap_or(&term));
        }
    }
    terms.all
}
