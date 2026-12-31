//! The text rules of `packages/stt/src/text.ts`: what a speech or language model writes besides
//! the words, and the echo of the vocabulary prompt.

use crate::{
    js::{self, trim},
    re,
};
use std::collections::HashSet;

/// Removes a last paragraph that already stands earlier in the text.
pub fn strip_trailing_duplicate(text: &str) -> String {
    let text = trim(text);
    let parts: Vec<&str> = re!(r"\n\n+", "")
        .split(text)
        .into_iter()
        .map(trim)
        .filter(|p| !p.is_empty())
        .collect();
    if let [earlier @ .., last] = &parts[..]
        && !earlier.is_empty()
    {
        let earlier = earlier.join("\n\n");
        if js::len(last) >= 12 && earlier.contains(last) {
            return earlier;
        }
    }
    text.into()
}

pub fn strip_wrapping_quotes(text: &str) -> &str {
    let text = trim(text);
    for quote in ['"', '\''] {
        if let Some(inner) = text.strip_prefix(quote).and_then(|t| t.strip_suffix(quote)) {
            return trim(inner);
        }
    }
    text
}

/// A local speech engine puts each segment on its own line. One line break becomes a space, and an
/// empty line stays.
pub fn collapse_asr_line_breaks(text: &str) -> String {
    re!(r"[^\S\n]*(?:\r?\n[^\S\n]*)+", "").replace_all(text, |g| {
        let paragraph = g.get(0).matches('\n').count() >= 2;
        if paragraph { "\n\n" } else { " " }.into()
    })
}

/// Removes the thoughts of a model: complete `<think>` blocks, then an open one to the end of the
/// text, then all before a lonely closing tag.
pub fn strip_thinking_blocks(text: &str) -> String {
    if !re!(r"<\s*\/?\s*think\s*>", "i").test(text) {
        return text.into();
    }
    let out = re!(r"<\s*think\s*>[\s\S]*?<\s*\/\s*think\s*>", "i").remove_all(text);
    let out = re!(r"<\s*think\s*>[\s\S]*$", "i").remove_first(&out);
    match re!(r"<\s*\/\s*think\s*>", "i").all(&out).last() {
        Some(close) => out[close.end()..].into(),
        None => out,
    }
}

pub fn sanitize_transcript(text: &str) -> String {
    let text = strip_thinking_blocks(text);
    let text = strip_wrapping_quotes(&text);
    let text = re!(r"(?:\s*<\/?fin>\s*)+$", "i").remove_first(text);
    strip_trailing_duplicate(&text)
}

/// Lower case, no punctuation, one space between words.
pub fn normalize(text: &str) -> String {
    let text = re!(r"[^\p{L}\p{N}\s]", "u").remove_all(&text.to_lowercase());
    trim(&re!(r"\s+", "").replace_all(&text, |_| " ".into())).into()
}

fn words(normal: &str) -> HashSet<&str> {
    normal.split(' ').filter(|w| !w.is_empty()).collect()
}

/// How many of the different words of two texts are in both, from 0 to 1.
pub fn similarity(a: &str, b: &str) -> f64 {
    let (a, b) = (normalize(a), normalize(b));
    let (a, b) = (words(&a), words(&b));
    if a.is_empty() || b.is_empty() {
        return if a.is_empty() && b.is_empty() {
            1.0
        } else {
            0.0
        };
    }
    let both = a.intersection(&b).count();
    both as f64 / (a.len() + b.len() - both) as f64
}

/// The label in front of the vocabulary. In an answer of a model it is never speech.
pub fn has_prompt_label(text: &str) -> bool {
    re!(r"\b(?:technical\s+)?terms:\s*", "i").test(text)
}

/// The model wrote the text before this one back, and not what the person said.
pub fn is_context_echo(text: &str, context: &str) -> bool {
    let (own, before) = (normalize(text), normalize(context));
    let own_words: Vec<&str> = js::words(&own);
    let before_words: Vec<&str> = js::words(&before);
    if own_words.len() < 3 || before_words.is_empty() {
        return false;
    }
    let inside = before_words
        .windows(own_words.len())
        .any(|w| w == own_words);
    // It begins with the last four words or more.
    let longest = own_words.len().min(before_words.len());
    let goes_on = (4..=longest).any(|n| before_words.ends_with(&own_words[..n]));
    inside || goes_on || similarity(text, context) >= 0.8
}

/// True when at least 0.6 of the different words are vocabulary: the model wrote the prompt back
/// and not what the person said.
pub fn is_vocab_leak(text: &str, terms: &[String]) -> bool {
    let text = normalize(text);
    let text = re!(r"^(technical )?terms\s*", "").remove_first(&text);
    let text = words(&text);
    let terms: Vec<String> = terms.iter().map(|t| normalize(t)).collect();
    let terms: HashSet<&str> = terms.iter().flat_map(|t| words(t)).collect();
    if text.is_empty() || terms.is_empty() {
        return false;
    }
    let same = text.iter().filter(|w| terms.contains(*w)).count();
    same as f64 / text.len() as f64 >= 0.6
}

/// Cuts the echo of the vocabulary prompt out of a dictation. Empty when all of it is an echo.
pub fn strip_vocab_leak(text: &str, terms: &[String]) -> String {
    if terms.is_empty() || trim(text).is_empty() {
        return text.into();
    }
    // With the label "Terms:", the speech is before it.
    if let Some(label) = re!(r"\b(?:technical\s+)?terms:\s*", "i").find(text)
        && is_vocab_leak(&text[label.start()..], terms)
    {
        return trim(&text[..label.start()]).into();
    }
    // Without the label, sentence by sentence. A short sentence of vocabulary words is real speech.
    let parts: Vec<&str> = re!(r"(?<=[.!?])\s+(?=\S)", "")
        .split(text)
        .into_iter()
        .map(trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() <= 1 {
        return if is_vocab_leak(text, terms) { "" } else { text }.into();
    }
    let count = |part: &str| normalize(part).split(' ').filter(|w| !w.is_empty()).count();
    let kept: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|p| count(p) < 4 || !is_vocab_leak(p, terms))
        .collect();
    if kept.len() == parts.len() {
        return text.into();
    }
    trim(&kept.join(" ")).into()
}

/// True when only filler sounds and punctuation are left: nothing for a model to clean.
pub fn is_only_filler(text: &str) -> bool {
    let text = re!(
        r"\b(um+|uh+|ah+|er+|hm+|hmm+|mm+|mhm+|you know|i mean)\b",
        "i"
    )
    .remove_all(text);
    re!(r"[.…,!?\-–—\s]+", "").remove_all(&text).is_empty()
}

/// The number of words that the cleanup changed (`fixes.ts`): a removal with an insertion after it
/// is one replacement and counts as the longer side.
pub fn count_fixes(raw: &str, cleaned: Option<&str>) -> i64 {
    let Some(cleaned) = cleaned.filter(|c| !c.is_empty() && *c != raw) else {
        return 0;
    };
    crate::diff::changed_words(raw, cleaned)
}
