//! The vocabulary of the person as a hint for the speech engine (`vocabulary-bias.ts`).

use crate::{
    js::{self, trim},
    re,
};

/// All of the hint: about the 224 tokens that Whisper takes.
const PROMPT: usize = 900;
const CONTEXT: usize = 200;

fn distinct(terms: &[String], max: usize) -> Vec<String> {
    let (mut seen, mut out) = (std::collections::HashSet::new(), vec![]);
    for term in terms.iter().map(|t| trim(t)).filter(|t| !t.is_empty()) {
        if out.len() < max && seen.insert(term.to_lowercase()) {
            out.push(term.to_owned());
        }
    }
    out
}

/// The hint for this engine, or `None` when it takes none. The terms come longest first.
/// Deepgram, ElevenLabs, Soniox and Core ML have no engine here yet, so they give `None`.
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
