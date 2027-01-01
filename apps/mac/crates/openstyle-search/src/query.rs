//! What a search asks, and how two lists of results become one (`fts.ts`, `retrieve.ts`, `embedder.ts`).

use openstyle_providers::js::{self, Re};
use std::{collections::HashMap, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;

/// A longer question keeps its first words.
const MOST_WORDS: usize = 32;
/// Words that say nothing, in English and Portuguese, without accents.
const STOP: &str = "a an and are as at be by did do does for from had has have how i in is it of on or our that the their there they this to was we were what when where which who whom why will with you your \
a o os as um uma uns umas de do da dos das em no na nos nas por para com sem que qual quais quando onde quem como foi sao e ou se ao aos ha tem temos tinha ele ela eles elas nos eu voce";
/// The constant of the fusion.
const RANK: f64 = 60.0;

fn plain(word: &str) -> String {
    static MARKS: LazyLock<Re> = LazyLock::new(|| Re::new(r"\p{M}+", "u"));
    MARKS
        .remove_all(&word.nfd().collect::<String>())
        .to_lowercase()
}

/// The words of a question that say something, in small letters and each one time.
pub fn words(text: &str) -> Vec<String> {
    static NO_WORD: LazyLock<Re> = LazyLock::new(|| Re::new(r"[^\p{L}\p{N}]+", "u"));
    let mut words: Vec<String> = vec![];
    for word in NO_WORD.split(text) {
        let word = word.to_lowercase();
        let folded = plain(&word);
        let empty = js::len(&word) < 2 || STOP.split(' ').any(|s| s == folded);
        if empty || words.contains(&word) {
            continue;
        }
        words.push(word);
        if words.len() == MOST_WORDS {
            break;
        }
    }
    words
}

/// The question for FTS5: each word in quotes, so that no sign of the person is a command. Empty: no word is left.
pub fn fts(text: &str) -> String {
    let quoted: Vec<String> = words(text).iter().map(|w| format!("\"{w}\"")).collect();
    quoted.join(" OR ")
}

/// Reciprocal rank fusion. The same score: the smaller id first.
pub fn fuse(lists: &[&[i64]]) -> Vec<i64> {
    let mut scores: HashMap<i64, f64> = HashMap::new();
    for list in lists {
        for (i, id) in list.iter().enumerate() {
            *scores.entry(*id).or_default() += 1.0 / (RANK + i as f64 + 1.0);
        }
    }
    let mut all: Vec<(i64, f64)> = scores.into_iter().collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    all.into_iter().map(|(id, _)| id).collect()
}

/// The vector of the model as `vec0` stores it. `None`: a number in it is no number.
pub fn small(vector: &[f32]) -> Option<Vec<i8>> {
    if vector.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let length = vector
        .iter()
        .map(|x| f64::from(*x) * f64::from(*x))
        .sum::<f64>()
        .sqrt();
    let scale = if length > 0.0 { 127.0 / length } else { 0.0 };
    let one = |x: &f32| js::round(f64::from(*x) * scale).clamp(-127.0, 127.0) as i8;
    Some(vector.iter().map(one).collect())
}

pub fn cosine(a: &[i8], b: &[i8]) -> f64 {
    let sum = |a: &[i8], b: &[i8]| {
        a.iter()
            .zip(b)
            .map(|(x, y)| f64::from(*x) * f64::from(*y))
            .sum::<f64>()
    };
    let (dot, a, b) = (sum(a, b), sum(a, a), sum(b, b));
    if a > 0.0 && b > 0.0 {
        dot / (a * b).sqrt()
    } else {
        0.0
    }
}
