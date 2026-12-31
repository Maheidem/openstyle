//! The vocabulary of the person as a hint for the speech engine (`vocabulary-bias.ts`).

use crate::{
    data::DATA,
    js::{self, trim},
    re,
};

/// All of the hint: about the 224 tokens that Whisper takes.
const PROMPT: usize = 900;
const CONTEXT: usize = 200;
/// All notes together, for Soniox.
const NOTES: usize = 2000;

fn distinct(terms: &[String], max: usize) -> Vec<String> {
    let (mut seen, mut out) = (std::collections::HashSet::new(), vec![]);
    for term in terms.iter().map(|t| trim(t)).filter(|t| !t.is_empty()) {
        if out.len() < max && seen.insert(term.to_lowercase()) {
            out.push(term.to_owned());
        }
    }
    out
}

/// The vocabulary in the form that an engine takes.
#[derive(Clone, Debug, PartialEq)]
pub enum Hint {
    Prompt(String),
    /// Deepgram Nova 3.
    Keyterms(Vec<String>),
    /// Deepgram Nova 2: single words.
    Keywords(Vec<String>),
    /// ElevenLabs Scribe 2.
    Scribe(Vec<String>),
    Soniox {
        terms: Vec<String>,
        notes: Option<String>,
    },
    CoreMl(Vec<String>),
}

impl Hint {
    pub fn prompt(&self) -> Option<&str> {
        match self {
            Self::Prompt(text) => Some(text),
            _ => None,
        }
    }

    /// What was sent, to find its echo in the answer. Core ML does not say it back.
    pub fn sent(&self) -> Vec<String> {
        match self {
            Self::Prompt(text) => sent_terms(Some(text)),
            Self::Keyterms(terms) | Self::Keywords(terms) | Self::Scribe(terms) => terms.clone(),
            Self::Soniox { terms, .. } => terms.clone(),
            Self::CoreMl(_) => vec![],
        }
    }
}

/// `None` when the engine takes no hint, or when there is nothing to say. `model`: with or without
/// its provider in front. `live`: a connection takes less than a file. `notes`: those of the person.
pub fn hint(
    provider: &str,
    model: &str,
    terms: &[String],
    live: bool,
    notes: Option<&str>,
) -> Option<Hint> {
    let model = model.split_once('/').map_or(model, |(_, model)| model);
    let terms = distinct(terms, 500);
    let some = |terms: Vec<String>, kind: fn(Vec<String>) -> Hint| {
        (!terms.is_empty()).then(|| kind(terms))
    };
    match provider {
        "deepgram" => {
            let terms = distinct(&terms, if live { 25 } else { 100 });
            if model.contains("nova-3") {
                return some(terms, Hint::Keyterms);
            }
            let words = terms.iter().flat_map(|t| js::words(t));
            let words: Vec<_> = words.map(Into::into).collect();
            let words = distinct(&words, 100);
            some(words, Hint::Keywords).filter(|_| model.contains("nova-2"))
        }
        "elevenlabs" if model.contains("scribe_v2") => {
            let (count, length) = if live { (50, 20) } else { (100, 50) };
            let cut = terms.iter().map(|t| js::first(t, length).to_owned());
            some(distinct(&cut.collect::<Vec<_>>(), count), Hint::Scribe)
        }
        "soniox" => {
            let mut used = 0;
            let fits = terms.into_iter().take_while(|t| {
                used += js::len(t);
                used <= 6000
            });
            let terms: Vec<_> = fits.collect();
            let notes = notes.filter(|n| !n.is_empty()).map(Into::into);
            (!terms.is_empty()).then_some(Hint::Soniox { terms, notes })
        }
        "local-coreml" => {
            let own = DATA.coreml_models.iter().find(|m| m.id == model)?;
            some(distinct(&terms, 100), Hint::CoreMl).filter(|_| own.vocabulary)
        }
        _ => prompt(provider, &terms).map(Hint::Prompt),
    }
}

/// The terms with a note, one on each line.
pub fn notes(vocabulary: &[(String, Option<String>)]) -> Option<String> {
    let (mut lines, mut used) = (vec![], 0);
    for (term, note) in vocabulary {
        let Some(note) = note.as_deref().filter(|n| !n.is_empty()) else {
            continue;
        };
        let line = format!("{term}: {note}");
        if used + js::len(&line) < NOTES {
            used += js::len(&line) + 1;
            lines.push(line);
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The free text for the engines that take one. The terms come longest first.
pub fn prompt(provider: &str, terms: &[String]) -> Option<String> {
    let terms = distinct(terms, 500);
    if terms.is_empty() {
        return None;
    }
    match provider {
        "openai" | "groq" | "local-whisper" => {
            // A term that does not fit gives its place to a shorter one after it.
            let mut list = String::new();
            for term in &terms {
                let next = match list.as_str() {
                    "" => term.clone(),
                    list => format!("{list}, {term}"),
                };
                if js::len("Terms: ") + js::len(&next) < PROMPT {
                    list = next;
                }
            }
            (!list.is_empty()).then(|| format!("Terms: {list}."))
        }
        "local-mlx" | "server" => {
            let text = format!("Technical terms: {}", terms.join(", "));
            Some(js::first(&text, PROMPT).into())
        }
        _ => None,
    }
}

/// The last 200 characters, from the first whole word on.
pub fn context_tail(text: &str) -> &str {
    let text = trim(text);
    let tail = js::last(text, CONTEXT);
    let before = text[..text.len() - tail.len()].chars().next_back();
    if before.is_none_or(js::is_space) {
        return tail;
    }
    match re!(r"\s", "").find(tail) {
        Some(space) => &tail[space.end()..],
        None => tail,
    }
}

/// The terms first and the text before this one last: a model gives most weight to the end.
pub fn combine(terms: &str, context: &str) -> String {
    let context = context_tail(context);
    if context.is_empty() {
        return terms.into();
    }
    if terms.is_empty() {
        return context.into();
    }
    let room = PROMPT - js::len(context) - 1;
    let mut fit = terms;
    if js::len(terms) > room {
        fit = js::first(terms, room);
        fit = fit.rfind(", ").map_or(fit, |at| &fit[..at]);
    }
    format!("{fit} {context}")
}

/// The words of the hint that was sent, to find its echo in the answer.
pub fn sent_terms(prompt: Option<&str>) -> Vec<String> {
    prompt
        .map(|p| re!(r"^(technical\s+)?terms:\s*", "i").remove_first(p))
        .into_iter()
        .collect()
}
