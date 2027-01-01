//! Removes a word that comes two times in a row (`repeat-words.ts`). Code does it, and not the model.

use openstyle_providers::{js, re};

const NUMBERS: &str = "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty thirty forty fifty sixty seventy eighty ninety hundred thousand million billion";
const NEGATIONS: [&str; 6] = ["no", "not", "never", "nothing", "none", "nobody"];

/// A word with the punctuation around it.
pub(crate) struct Word<'t> {
    pub lead: &'t str,
    pub core: &'t str,
    pub trail: &'t str,
}

pub(crate) fn split(word: &str) -> Word<'_> {
    let letters = re!(r"[\p{L}\p{N}]", "u").all(word);
    let (start, end) = match (letters.first(), letters.last()) {
        (Some(first), Some(last)) => (first.start(), last.end()),
        _ => (word.len(), word.len()),
    };
    Word {
        lead: &word[..start],
        core: &word[start..end],
        trail: &word[end..],
    }
}

fn key(core: &str) -> String {
    re!(r"[^\p{L}\p{N}]", "u").remove_all(&core.to_lowercase())
}

fn is_negation(core: &str) -> bool {
    let word = core
        .to_lowercase()
        .replace(['\u{2018}', '\u{2019}', '\u{2bc}'], "'");
    NEGATIONS.contains(&&*word) || word.ends_with("n't")
}

/// "I, I think" gives "I think". Numbers, negations, and two sentences ("Go. Go.") stay.
pub fn remove_repeated_words(text: &str) -> String {
    let mut out: Vec<Word> = vec![];
    let mut changed = false;
    for word in js::words(text) {
        let word = split(word);
        let same = key(word.core);
        let number = re!(r"\p{N}", "u").test(&same) || NUMBERS.split(' ').any(|n| n == same);
        if let Some(before) = out.last_mut()
            && !same.is_empty()
            && same == key(before.core)
            && word.lead.is_empty()
            && !before.trail.contains(['.', '!', '?', '…'])
            && !number
            && !is_negation(word.core)
        {
            before.trail = word.trail;
            // The second one starts the sentence, or is a name.
            let capital = re!(r"\p{Lu}", "u");
            if !capital.test(before.core) && capital.test(word.core) {
                before.core = word.core;
            }
            changed = true;
        } else {
            out.push(word);
        }
    }
    if !changed {
        return text.into();
    }
    let words = out.iter().map(|w| [w.lead, w.core, w.trail].concat());
    words.collect::<Vec<_>>().join(" ")
}
