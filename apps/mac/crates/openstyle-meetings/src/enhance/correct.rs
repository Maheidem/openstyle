//! Which corrections of the model count (`nodes/correct-chunk.ts`). The model only corrects words that the
//! speech model misheard. What looks like another change does not count.

use super::{pieces::Line, spelling::starts_sentence};
use crate::repeats::remove_repeated_words;
use openstyle_providers::{
    js::{self, Re},
    re,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// So many words more than before, at most.
const MORE_WORDS: usize = 2;
/// So many new words in one place where no word was.
const NEW_IN_A_ROW: usize = 1;
/// This part of the old words stays, in its order.
const KEPT: f64 = 0.5;
const SHORTEST_STEM: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    UnknownId,
    DuplicateId,
    EmptyText,
    Unchanged,
    DeletesWords,
    TooDifferent,
    MeaningFlip,
    InflectionOnly,
    LowercasesName,
}

/// What the model wrote for one text.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Answer {
    pub id: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fix {
    pub id: String,
    pub text: String,
    /// Its place in the answer of the model. -1: code made it.
    pub seq: i64,
    /// The row of the call in `llm_calls`.
    pub call_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dropped {
    pub id: String,
    pub reason: Reason,
    pub seq: i64,
    pub call_id: Option<i64>,
}

fn marks() -> &'static Re {
    re!(r"[\p{P}\p{S}]", "u")
}

/// In small letters, without marks.
fn words(text: &str) -> Vec<String> {
    let text = marks().remove_all(&text.to_lowercase());
    js::words(&text).into_iter().map(Into::into).collect()
}

/// For each pair of places, how many words of the two ends are the same in the same order.
fn common(a: &[String], b: &[String]) -> Vec<Vec<usize>> {
    let mut all = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            all[i][j] = match a[i] == b[j] {
                true => all[i + 1][j + 1] + 1,
                false => all[i + 1][j].max(all[i][j + 1]),
            };
        }
    }
    all
}

/// The places where the two texts differ: the old words that go, by their place, and the new ones.
fn gaps<'w>(a: &[String], b: &'w [String]) -> Vec<(Vec<usize>, Vec<&'w String>)> {
    let common = common(a, b);
    let (mut i, mut j) = (0, 0);
    let (mut all, mut now) = (vec![], (vec![], vec![]));
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            all.push(std::mem::take(&mut now));
            (i, j) = (i + 1, j + 1);
        } else if j >= b.len() || (i < a.len() && common[i + 1][j] >= common[i][j + 1]) {
            now.0.push(i);
            i += 1;
        } else {
            now.1.push(&b[j]);
            j += 1;
        }
    }
    all.push(now);
    all.retain(|(old, new)| !old.is_empty() || !new.is_empty());
    all
}

/// A word goes and none comes. Only a word that comes two times in a row may go.
fn deletes_words(old: &[String], new: &[String]) -> bool {
    let again = |k: &usize| {
        let same = |other: Option<usize>| other.and_then(|o| old.get(o)) == Some(&old[*k]);
        same(k.checked_sub(1)) || same(Some(k + 1))
    };
    gaps(old, new)
        .iter()
        .any(|(gone, come)| come.is_empty() && !gone.iter().all(again))
}

/// Text of a neighbour, or a new text.
fn too_different(old: &[String], new: &[String]) -> bool {
    if new.len() > old.len() + MORE_WORDS {
        return true;
    }
    if old.is_empty() {
        return false;
    }
    if (common(old, new)[0][0] as f64) / (old.len() as f64) < KEPT {
        return true;
    }
    gaps(old, new)
        .iter()
        .any(|(gone, come)| gone.is_empty() && come.len() > NEW_IN_A_ROW)
}

fn negations(text: &str) -> usize {
    let text = text.to_lowercase();
    let text = text.replace(['\u{2018}', '\u{2019}', '\u{2bc}'], "'");
    let words = re!(r"[\p{L}']+", "u").matches(&text).into_iter();
    let no = |w: &&str| {
        ["not", "no", "never", "nothing", "none", "nobody"].contains(w) || w.ends_with("n't")
    };
    words.filter(no).count()
}

fn is_inflection(a: &str, b: &str) -> bool {
    const IRREGULAR: [&[&str]; 3] = [
        &["is", "are", "was", "were", "am", "be", "been"],
        &["has", "have", "had"],
        &["does", "do", "did"],
    ];
    fn stems(word: &str) -> Vec<&str> {
        let ends = ["", "es", "ed", "ing", "s", "d"].into_iter();
        let stems = ends.filter_map(|end| word.strip_suffix(end));
        stems
            .filter(|s| *s == word || js::len(s) >= SHORTEST_STEM)
            .collect()
    }
    let other = stems(b);
    a != b
        && (IRREGULAR.iter().any(|g| g.contains(&a) && g.contains(&b))
            || stems(a).iter().any(|s| other.contains(s)))
}

/// The small words of English and Portuguese. A small model adds them to spoken sentences.
const SMALL: &str = "a an the to of in on at for with from by about as into onto up out off over i you he she it we they me him her us them my your his its our their this that these those there is are was were be been am do does did have has had will would can could should shall may might must and or but so if then than just o os as ao aos à às um uma uns umas de do da dos das em no na nos nas num numa para pra pro por pelo pela com e ou que se eu ele ela nós eles elas me te lhe é foi ser está estar tá";

/// Spoken words, and how they are written.
const SPOKEN: [(&str, &str); 24] = [
    ("gonna", "going to"),
    ("wanna", "want to"),
    ("gotta", "got to"),
    ("hafta", "have to"),
    ("kinda", "kind of"),
    ("sorta", "sort of"),
    ("outta", "out of"),
    ("lotta", "lot of"),
    ("gimme", "give me"),
    ("lemme", "let me"),
    ("cause", "because"),
    ("cuz", "because"),
    ("cos", "because"),
    ("ya", "you"),
    ("yeah", "yes"),
    ("yep", "yes"),
    ("tá", "está"),
    ("tô", "estou"),
    ("tava", "estava"),
    ("pra", "para"),
    ("pro", "para o"),
    ("cê", "você"),
    ("vc", "você"),
    ("né", "não é"),
];

/// Only the grammar changes, or a spoken word becomes a written one.
fn grammar_only(old: &[String], new: &[String]) -> bool {
    let once = |words: &[String]| {
        let mut words = words.to_vec();
        words.dedup();
        words
    };
    let written = |words: &[String]| -> Vec<String> {
        let words = words.iter().flat_map(|w| {
            let own = SPOKEN.iter().find(|(spoken, _)| spoken == w);
            own.map_or(&**w, |(_, written)| written).split(' ')
        });
        words.map(Into::into).collect()
    };
    let (old, new) = (once(old), once(new));
    let (a, b) = (written(&old), written(&new));
    let gaps = gaps(&a, &b);
    let small = |w: &&String| SMALL.split(' ').any(|s| s == **w);
    let grammar = gaps.iter().all(|(gone, come)| match gone.len() {
        0 => come.iter().all(&small),
        n => n == come.len() && gone.iter().zip(come).all(|(g, c)| is_inflection(&a[*g], c)),
    });
    grammar && (!gaps.is_empty() || old != new)
}

/// "Tableau" becomes "tableau". The first word of a sentence does not count.
fn lowercases_name(old: &str, new: &str) -> bool {
    let bare = |w: &str| marks().remove_all(w);
    let new: HashSet<String> = js::words(new).into_iter().map(bare).collect();
    let old = js::words(old);
    old.iter().enumerate().any(|(k, token)| {
        let (word, small) = (bare(token), bare(token).to_lowercase());
        word != small
            && !starts_sentence(k.checked_sub(1).map(|k| &old[k]))
            && !new.contains(&word)
            && new.contains(&small)
    })
}

/// Takes one "Me:" or "Ana Lima:" away from the start. A small model sometimes writes it again.
pub fn without_label(text: &str, label: &str) -> String {
    let own = js::trim(label);
    let own = re!(r"[.*+?^${}()|[\]\\]", "").replace_all(own, |g| format!("\\{}", g.get(0)));
    let own = re!(r"\s+", "").replace_all(&own, |_| r"\s+".into());
    let own = if own.is_empty() {
        own
    } else {
        format!("|{own}")
    };
    let label = Re::new(&format!(r"^\s*(?:me|them(?:\s*\d+)?{own})\s*:"), "iu");
    js::trim(&label.remove_first(text)).into()
}

/// "[s1]" is "s1".
pub fn plain_id(id: &str) -> &str {
    let id = js::trim(id);
    let inner = id.strip_prefix('[').and_then(|i| i.strip_suffix(']'));
    js::trim(inner.unwrap_or(id))
}

fn fault(old: &str, text: &str) -> Option<Reason> {
    let (a, b) = (words(old), words(text));
    Some(match () {
        _ if text.is_empty() => Reason::EmptyText,
        _ if text == js::trim(old) => Reason::Unchanged,
        _ if deletes_words(&a, &b) => Reason::DeletesWords,
        _ if too_different(&a, &b) => Reason::TooDifferent,
        _ if negations(old) != negations(text) => Reason::MeaningFlip,
        _ if grammar_only(&a, &b) => Reason::InflectionOnly,
        _ if lowercases_name(old, text) => Reason::LowercasesName,
        _ => return None,
    })
}

/// The corrections that count, and the others with their reason. `lines`: what the model saw.
pub fn check(answers: &[Answer], lines: &[Line], call_id: Option<i64>) -> (Vec<Fix>, Vec<Dropped>) {
    let known: HashMap<&str, &Line> = lines.iter().map(|l| (&*l.id, l)).collect();
    let (mut seen, mut fixes, mut dropped) = (HashSet::new(), vec![], vec![]);
    for (seq, answer) in (0..).zip(answers) {
        let id = plain_id(&answer.id);
        let text = known
            .get(id)
            .map(|l| (*l, without_label(&answer.text, &l.display_label)));
        let reason = match &text {
            None => Some(Reason::UnknownId),
            // Only one that counts takes the place.
            Some(_) if seen.contains(id) => Some(Reason::DuplicateId),
            Some((line, text)) => fault(&line.text, text),
        };
        let id_text = id.to_owned();
        match (reason, text) {
            (None, Some((_, text))) => {
                seen.insert(id);
                fixes.push(Fix {
                    id: id_text,
                    text,
                    seq,
                    call_id,
                });
            }
            (reason, _) => dropped.push(Dropped {
                id: id_text,
                reason: reason.unwrap_or(Reason::UnknownId),
                seq,
                call_id,
            }),
        }
    }
    (fixes, dropped)
}

/// The last text of each line of one call: the correction of the model, else that of the code. `raw`: the
/// stored text, and `seen`: what the model saw, both by the id.
pub fn last_texts(
    ids: &[String],
    fixes: &[Fix],
    raw: &HashMap<String, String>,
    seen: &HashMap<String, String>,
) -> Vec<Fix> {
    let last = ids.iter().filter_map(|id| {
        let fix = match fixes.iter().rev().find(|f| f.id == *id) {
            Some(fix) => Fix {
                text: remove_repeated_words(&fix.text),
                ..fix.clone()
            },
            None => Fix {
                id: id.clone(),
                text: seen.get(id)?.clone(),
                seq: -1,
                call_id: None,
            },
        };
        (raw.get(id) != Some(&fix.text)).then_some(fix)
    });
    last.collect()
}
