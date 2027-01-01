//! The spelling that code can correct for sure: the words of the vocabulary (`vocab-spelling.ts`) and the
//! names of the guests (`speaker-spelling.ts`).

use crate::repeats::{Word, split};
use openstyle_providers::{js, re};
use std::collections::HashSet;

/// For a shorter word, one wrong letter proves nothing.
const LETTERS_OF_A_TERM: usize = 6;
pub const LETTERS_OF_A_NAME: usize = 4;
const SHORTEST_JOIN: usize = 5;
const LONGEST_NAME: usize = 80;

/// 0 for equal, 1 for one letter more, less or different, and 2 for all else.
pub fn distance(a: &str, b: &str) -> u8 {
    let units = |t: &str| t.encode_utf16().collect::<Vec<_>>();
    let (a, b) = (units(a), units(b));
    if a == b {
        return 0;
    }
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (long, short) = if a.len() >= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    let one = match long.len() - short.len() {
        0 => long[same + 1..] == short[same + 1..],
        1 => long[same + 1..] == short[same..],
        _ => false,
    };
    if one { 1 } else { 2 }
}

fn key(text: &str) -> String {
    re!(r"[^\p{L}\p{N}]", "u").remove_all(&text.to_lowercase())
}

/// True at the start of a text, and after the end of a sentence.
pub(crate) fn starts_sentence(before: Option<&&str>) -> bool {
    before.is_none_or(|w| re!(r#"[.!?…]["')\]]*$"#, "u").test(w))
}

/// The only one that fits.
fn only<'t>(terms: &[&'t str], fits: impl Fn(&str) -> bool) -> Option<&'t str> {
    let mut all = terms.iter().filter(|t| fits(t));
    let first = all.next()?;
    all.next().is_none().then_some(first)
}

/// Two or three words that are one term: "open style".
fn joined(words: &[Word], terms: &[&str]) -> Option<(String, usize)> {
    (2..=3).rev().find_map(|count| {
        let group = words.get(..count)?;
        let (first, last) = (&group[0], &group[count - 1]);
        let inside = group[..count - 1].iter().any(|w| !w.trail.is_empty())
            || group[1..].iter().any(|w| !w.lead.is_empty());
        if inside || group.iter().any(|w| w.core.is_empty()) {
            return None;
        }
        let own = key(&group.iter().map(|w| w.core).collect::<String>());
        if js::len(&own) < SHORTEST_JOIN {
            return None;
        }
        let term = only(terms, |t| key(t) == own)?;
        Some((format!("{}{term}{}", first.lead, last.trail), count))
    })
}

fn fixed<'t>(word: &str, terms: &[&'t str], starts: bool) -> Option<&'t str> {
    if word.is_empty() {
        return None;
    }
    let own = key(word);
    if let Some(term) = only(terms, |t| key(t) == own) {
        // "Go" is also a common word, and "OpenAI" is not.
        let inner: String = term.chars().skip(1).collect();
        let marked = re!(r"\p{Lu}", "u").test(&inner);
        return Some(term).filter(|t| *t != word && marked);
    }
    let name = |t: &str| re!(r"^\p{Lu}\p{L}+$", "u").test(t) && js::len(t) >= LETTERS_OF_A_TERM;
    if starts || !name(word) {
        return None;
    }
    let word = word.to_lowercase();
    only(terms, |t| {
        name(t) && distance(&word, &t.to_lowercase()) == 1
    })
}

/// Writes the words of the vocabulary as the person writes them, when only one of them fits.
pub fn vocabulary(text: &str, terms: &[String]) -> String {
    let mut seen = HashSet::new();
    let terms = terms.iter().flat_map(|t| js::words(t));
    let mut terms: Vec<&str> = terms.map(|w| split(w).core).collect();
    terms.retain(|t| {
        let key = key(t);
        !key.is_empty() && seen.insert(key)
    });
    let raw = js::words(text);
    let words: Vec<Word> = raw.iter().map(|w| split(w)).collect();
    let (mut out, mut changed, mut i) = (vec![], false, 0);
    while i < words.len() {
        if let Some((text, count)) = joined(&words[i..], &terms) {
            out.push(text);
            (i, changed) = (i + count, true);
            continue;
        }
        let word = &words[i];
        let starts = starts_sentence(i.checked_sub(1).map(|i| &raw[i]));
        match fixed(word.core, &terms, starts) {
            Some(term) => {
                out.push(format!("{}{term}{}", word.lead, word.trail));
                changed = true;
            }
            None => out.push(raw[i].into()),
        }
        i += 1;
    }
    if changed { out.join(" ") } else { text.into() }
}

/// A guest writes the own name, so it can hold anything.
fn clean(name: &str) -> String {
    let name = re!(r#"[\p{Cc}\p{Cf}"'`<>{}[\]\\]"#, "u").replace_all(name, |_| " ".into());
    js::first(&js::words(&name).join(" "), LONGEST_NAME).into()
}

/// The name of the one guest that the suggested name means. Else the suggested name as it is. It never
/// makes a new name.
pub fn person(suggested: &str, guests: &[String]) -> String {
    let parts = |name: &str| {
        let name = name.to_lowercase();
        let (first, rest) = name.split_once(' ').unwrap_or((&name, ""));
        (first.to_owned(), rest.to_owned())
    };
    let wanted = clean(suggested);
    if wanted.is_empty() {
        return suggested.into();
    }
    let (first, rest) = parts(&wanted);
    let mut seen = HashSet::new();
    let (mut exact, mut near) = (vec![], vec![]);
    for guest in guests.iter().map(|g| clean(g)) {
        if guest.is_empty() || !seen.insert(guest.to_lowercase()) {
            continue;
        }
        let (own, own_rest) = parts(&guest);
        let long = |name: &str| js::len(name) >= LETTERS_OF_A_NAME;
        match distance(&first, &own) {
            _ if !rest.is_empty() && rest != own_rest => {}
            0 => exact.push(guest),
            1 if long(&first) && long(&own) => near.push(guest),
            _ => {}
        }
    }
    let mut all = if exact.is_empty() { near } else { exact };
    match all.len() {
        1 => all.remove(0),
        _ => suggested.into(),
    }
}
