//! The word diff of the `diff` package 8 (`diffWords`), only for the count of changed words.
//! Of two equally short diffs it must choose the same one, so the search has the same order.

use crate::{js, re};
use std::{collections::HashMap, rc::Rc};

struct Token<'t> {
    core: &'t str,
    /// White space stands between this token and the one before it.
    spaced: bool,
}

fn tokens(text: &str) -> Vec<Token<'_>> {
    const WORD: &str = r"a-zA-Z0-9_\u{AD}\u{C0}-\u{D6}\u{D8}-\u{F6}\u{F8}-\u{2C6}\u{2C8}-\u{2D7}\u{2DE}-\u{2FF}\u{1E00}-\u{1EFF}";
    let (mut out, mut spaced) = (vec![], false);
    for part in re!(&format!(r"[{WORD}]+|\s+|[^{WORD}]"), "u").matches(text) {
        if js::trim(part).is_empty() {
            spaced = true;
        } else {
            out.push(Token {
                core: part,
                spaced: std::mem::take(&mut spaced),
            });
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Same,
    Added,
    Removed,
}

struct Run {
    kind: Kind,
    count: usize,
    before: Option<Rc<Run>>,
}

#[derive(Clone)]
struct Path {
    old: isize,
    last: Option<Rc<Run>>,
}

impl Path {
    fn push(&self, kind: Kind, count: usize, old: isize) -> Self {
        let (count, before) = match &self.last {
            Some(l) if l.kind == kind => (l.count + count, l.before.clone()),
            last => (count, last.clone()),
        };
        Self {
            old: self.old + old,
            last: Some(Rc::new(Run {
                kind,
                count,
                before,
            })),
        }
    }
}

/// A removal with an insertion right after it is one replacement and counts as the longer side.
pub fn changed_words(old: &str, new: &str) -> i64 {
    let (old, new) = (tokens(old), tokens(new));
    let mut runs = vec![];
    let mut next = shortest(&old, &new);
    while let Some(run) = next {
        runs.push((run.kind, run.count));
        next = run.before.clone();
    }
    runs.reverse();
    let words = |t: &[Token]| {
        t.iter()
            .enumerate()
            .filter(|(i, t)| *i == 0 || t.spaced)
            .count() as i64
    };
    let (mut o, mut n, mut total, mut removed) = (0, 0, 0, None);
    for (kind, count) in runs {
        match kind {
            Kind::Same => {
                total += removed.take().unwrap_or(0);
                o += count;
                n += count;
            }
            Kind::Removed => {
                total += removed.replace(words(&old[o..o + count])).unwrap_or(0);
                o += count;
            }
            Kind::Added => {
                total += words(&new[n..n + count]).max(removed.take().unwrap_or(0));
                n += count;
            }
        }
    }
    total + removed.unwrap_or(0)
}

fn shortest(old: &[Token], new: &[Token]) -> Option<Rc<Run>> {
    let (old_len, new_len) = (old.len() as isize, new.len() as isize);
    // Goes on over equal words. Gives the position in `new`.
    let follow = |path: &mut Path, diagonal: isize| {
        let from = path.old;
        while path.old + 1 < old_len
            && path.old - diagonal + 1 < new_len
            && old[(path.old + 1) as usize].core == new[(path.old - diagonal + 1) as usize].core
        {
            path.old += 1;
        }
        let same = (path.old - from) as usize;
        if same > 0 {
            *path = path.push(Kind::Same, same, 0);
        }
        path.old - diagonal
    };
    let mut start = Path {
        old: -1,
        last: None,
    };
    let at = follow(&mut start, 0);
    if start.old + 1 >= old_len && at + 1 >= new_len {
        return start.last;
    }
    let mut best = HashMap::from([(0, start)]);
    let (mut min, mut max) = (isize::MIN, isize::MAX);
    for edits in 1..=old_len + new_len {
        let mut d = min.max(-edits);
        while d <= max.min(edits) {
            let remove = best.remove(&(d - 1));
            let add = best.get(&(d + 1));
            let can_add = add.is_some_and(|p| (0..new_len).contains(&(p.old - d)));
            let can_remove = remove.as_ref().is_some_and(|p| p.old + 1 < old_len);
            let mut path = match (add, &remove) {
                (Some(a), Some(r)) if can_add && (!can_remove || r.old < a.old) => {
                    a.push(Kind::Added, 1, 0)
                }
                (Some(a), None) if can_add => a.push(Kind::Added, 1, 0),
                (_, Some(r)) if can_remove => r.push(Kind::Removed, 1, 1),
                _ => {
                    best.remove(&d);
                    d += 2;
                    continue;
                }
            };
            let at = follow(&mut path, d);
            let (old_done, new_done) = (path.old + 1 >= old_len, at + 1 >= new_len);
            if old_done && new_done {
                return path.last;
            }
            best.insert(d, path);
            if old_done {
                max = max.min(d - 1);
            }
            if new_done {
                min = min.max(d + 1);
            }
            d += 2;
        }
    }
    None
}
