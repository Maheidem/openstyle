//! Which voice belongs to which person (`speaker-auto-id.ts`). The diarizer gives each voice of a meeting 256 numbers.
//! The numbers of a person come only from voices whose name the person at this Mac confirmed. They never leave it.

use crate::{
    diarize::Voices,
    names::{is_role, normalize},
};
use openstyle_providers::{js, re};
use std::collections::{HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;

/// The least speech to learn a voice, to look for it, and to give it a name without a question.
pub const LEARN_MS: i64 = 10_000;
pub const LOOK_MS: i64 = 8_000;
const SURE_MS: i64 = 15_000;
/// The least likeness for a name without a question: of the voices alone, with the hints, and before the next person.
const SURE: f64 = 0.74;
const SURE_WITH_HINTS: f64 = 0.76;
const SURE_BEFORE: f64 = 0.08;
/// The same for a question to the person.
pub const MAYBE: f64 = 0.58;
/// A voice that is less like the known one of this person is probably somebody else.
pub const COHERENT: f64 = 0.5;
pub const KNOWN_MS: i64 = 30_000;
const GUEST: f64 = 0.05;
const REGULAR: f64 = 0.03;
/// One long meeting does not count more than this.
pub const MOST_MS: i64 = 120_000;
/// The only other guest has another voice.
const OTHER_VOICE: f64 = 0.45;
const MOST_OF_IT: f64 = 0.9;
const REST_MS: i64 = 30_000;
const REST: f64 = 0.05;

pub type Vector = Vec<f32>;

/// The most numbers of one voice. The diarizer gives 256.
const MOST: usize = 4_096;

/// With the length 1. `None`: there is no voice in it, or a number is too large to be one of a voice.
pub fn unit(numbers: impl IntoIterator<Item = f64>) -> Option<Vector> {
    let (mut all, mut sum) = (vec![], 0.0);
    for n in numbers {
        // A large number has no end as an `f32`.
        if !(n as f32).is_finite() || all.len() == MOST {
            return None;
        }
        all.push(n as f32);
        sum += n * n;
    }
    let length = sum.sqrt();
    let scale = 1.0 / length;
    (length > 1e-8).then(|| all.iter().map(|n| (f64::from(*n) * scale) as f32).collect())
}

pub fn to_bytes(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|n| n.to_le_bytes()).collect()
}

pub fn from_bytes(bytes: &[u8]) -> Option<Vector> {
    if bytes.len() > MOST * 4 {
        return None;
    }
    let (all, rest) = bytes.as_chunks::<4>();
    let all: Vector = all.iter().map(|b| f32::from_le_bytes(*b)).collect();
    (rest.is_empty() && !all.is_empty() && all.iter().all(|n| n.is_finite())).then_some(all)
}

/// From -1 to 1.
pub fn likeness(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return -1.0;
    }
    let (mut dot, mut x, mut y) = (0.0, 0.0, 0.0);
    for (a, b) in a.iter().zip(b) {
        let (a, b) = (f64::from(*a), f64::from(*b));
        dot += a * b;
        x += a * a;
        y += b * b;
    }
    let length = f64::sqrt(x) * f64::sqrt(y);
    if length <= 1e-8 {
        -1.0
    } else {
        (dot / length).clamp(-1.0, 1.0)
    }
}

/// The known voice and a new sample of it, each with its milliseconds.
pub fn blend((old, old_ms): (&[f32], i64), (new, new_ms): (&[f32], i64)) -> Option<Vector> {
    if old.len() != new.len() || old.is_empty() {
        return None;
    }
    let (a, b) = (old_ms.max(1) as f64, new_ms.clamp(1, MOST_MS) as f64);
    unit(
        old.iter()
            .zip(new)
            .map(|(x, y)| f64::from(*x) * a + f64::from(*y) * b),
    )
}

/// Some parts of one voice as one. Also its milliseconds.
pub fn join(parts: impl IntoIterator<Item = (Vector, i64)>) -> Option<(Vector, i64)> {
    let mut all: Option<(Vector, i64)> = None;
    for (vector, ms) in parts {
        let ms = ms.max(0);
        all = match all {
            None => Some((vector, ms)),
            Some((old, sum)) => match blend((&old, sum), (&vector, ms)) {
                Some(new) => Some((new, sum + ms)),
                None => Some((old, sum)),
            },
        };
    }
    all
}

/// Each row gets its own column, so that the sum is the largest. `None`: this row gets none.
pub fn assign(scores: &[Vec<f64>]) -> Vec<Option<usize>> {
    let (rows, columns) = (scores.len(), scores.first().map_or(0, Vec::len));
    if columns == 0 {
        return vec![None; rows];
    }
    let n = rows.max(columns);
    let finite = scores.iter().flatten().copied().filter(|s| s.is_finite());
    let most = finite.fold(0.0, f64::max);
    let cost = |r: usize, c: usize| match scores.get(r).and_then(|r| r.get(c)) {
        None => most,
        Some(s) if s.is_finite() => most - s,
        Some(_) => most + 1e6,
    };
    // Kuhn and Munkres. The place 0 is a helper.
    let (mut u, mut v) = (vec![0.0; n + 1], vec![0.0; n + 1]);
    let (mut row_of, mut way) = (vec![0; n + 1], vec![0; n + 1]);
    for i in 1..=n {
        row_of[0] = i;
        let mut at = 0;
        let (mut least, mut used) = (vec![f64::INFINITY; n + 1], vec![false; n + 1]);
        loop {
            used[at] = true;
            let (row, mut delta, mut next) = (row_of[at], f64::INFINITY, 0);
            for j in (1..=n).filter(|j| !used[*j]) {
                let now = cost(row - 1, j - 1) - u[row] - v[j];
                if now < least[j] {
                    (least[j], way[j]) = (now, at);
                }
                if least[j] < delta {
                    (delta, next) = (least[j], j);
                }
            }
            for j in 0..=n {
                if used[j] {
                    u[row_of[j]] += delta;
                    v[j] -= delta;
                } else {
                    least[j] -= delta;
                }
            }
            at = next;
            if row_of[at] == 0 {
                break;
            }
        }
        while at != 0 {
            row_of[at] = row_of[way[at]];
            at = way[at];
        }
    }
    let mut found = vec![None; rows];
    for (column, row) in row_of[1..=columns].iter().enumerate() {
        if let Some(place) = found.get_mut(row - 1) {
            *place = Some(column);
        }
    }
    found
}

/// A voice of one meeting.
#[derive(Clone, Debug)]
pub struct Voice {
    pub label: String,
    pub vector: Vector,
    pub speech_ms: i64,
}

/// The voices of a meeting with the labels that its texts have. `texts`: the start, the end and the label of each.
pub fn of_labels(heard: &Voices, texts: &[(i64, i64, String)]) -> Vec<Voice> {
    let mut speech: HashMap<&str, i64> = HashMap::new();
    // For each voice of the diarizer: how long it speaks in the texts of each label.
    let mut shared: HashMap<&str, Vec<(&str, f64)>> = HashMap::new();
    for (start, end, label) in texts {
        *speech.entry(label).or_default() += (end - start).max(0);
        for turn in heard.turns.iter().map(|h| &h.turn) {
            let (from, to) = (
                turn.start_time_seconds * 1000.0,
                turn.end_time_seconds * 1000.0,
            );
            let both = (*end as f64).min(to) - (*start as f64).max(from);
            if both <= 0.0 {
                continue;
            }
            let own = shared.entry(&turn.speaker_id).or_default();
            match own.iter_mut().find(|(l, _)| l == label) {
                Some((_, sum)) => *sum += both,
                None => own.push((label, both)),
            }
        }
    }
    let mut found: Vec<Voice> = vec![];
    for (id, numbers) in &heard.vectors {
        let mut best = ("", 0.0);
        for (label, sum) in shared.get(&**id).into_iter().flatten() {
            if *sum > best.1 {
                best = (label, *sum);
            }
        }
        if best.0.is_empty() || found.iter().any(|v| v.label == best.0) {
            continue;
        }
        if let Some(vector) = unit(numbers.iter().copied()) {
            let speech_ms = speech.get(best.0).copied().unwrap_or(0);
            found.push(Voice {
                label: best.0.into(),
                vector,
                speech_ms,
            });
        }
    }
    found
}

/// A person whose voice the app knows.
#[derive(Clone, Debug)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// Other names of the same person.
    pub aliases: Vec<String>,
    pub is_owner: bool,
    pub vector: Vector,
    pub samples: i64,
}

/// What the meeting says about who is there.
#[derive(Clone, Debug, Default)]
pub struct Hints {
    pub guests: Vec<String>,
    /// Persons that were in other meetings of this folder.
    pub regulars: Vec<String>,
    /// All names of the person at this Mac.
    pub owner: Vec<String>,
    /// The person at this Mac can be one of the others: the sound is a file, and not a recording here.
    pub with_owner: bool,
    /// The label of a voice, and the id of a person that it is not.
    pub not: HashSet<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub label: String,
    pub name: String,
    pub likeness: f64,
    pub score: f64,
    pub before: f64,
    /// The name needs no question.
    pub is_sure: bool,
}

/// The names that are in a list from the database, each one time.
pub fn aliases(json: &str) -> Vec<String> {
    let all: Vec<serde_json::Value> = serde_json::from_str(json).unwrap_or_default();
    clean_aliases(all.iter().filter_map(|a| a.as_str()), None)
}

/// `name`: of the person. It is no alias.
pub fn clean_aliases<'n>(
    all: impl IntoIterator<Item = &'n str>,
    name: Option<&str>,
) -> Vec<String> {
    let mut seen: HashSet<String> = name.map(normalize).into_iter().collect();
    let all = all.into_iter().map(js::trim);
    all.filter(|a| !normalize(a).is_empty() && seen.insert(normalize(a)))
        .map(Into::into)
        .collect()
}

/// "Ana" and "Ana Souza" can be the same person, but not "Jo" and "Jo Lind".
fn same_person(a: &str, b: &str) -> bool {
    let (a, b) = (normalize(a), normalize(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let first = |short: &str, long: &str| {
        !short.contains(' ') && js::len(short) >= 3 && long.split(' ').next() == Some(short)
    };
    a == b || first(&a, &b) || first(&b, &a)
}

impl Person {
    fn has_name(&self, name: &str) -> bool {
        same_person(&self.name, name) || self.aliases.iter().any(|a| same_person(a, name))
    }
    fn is_known(&self) -> bool {
        self.samples > 0 && !self.vector.is_empty() && !is_role(&self.name)
    }
}

/// The best person for each voice, and no person twice.
pub fn find(voices: &[Voice], persons: &[Person], hints: &Hints) -> Vec<Match> {
    let voices = voices
        .iter()
        .filter(|v| v.speech_ms >= LOOK_MS && !v.vector.is_empty());
    let voices: Vec<&Voice> = voices.collect();
    let is_owner = |p: &Person| p.is_owner || hints.owner.iter().any(|o| p.has_name(o));
    let persons = persons
        .iter()
        .filter(|p| p.is_known() && (hints.with_owner || !is_owner(p)));
    let persons: Vec<&Person> = persons.collect();
    if voices.is_empty() || persons.is_empty() {
        return vec![];
    }
    let scores = voices.iter().map(|v| {
        let one = |p: &&Person| {
            if hints.not.contains(&(v.label.clone(), p.id.clone())) {
                return (-1.0, -1.0);
            }
            let raw = likeness(&v.vector, &p.vector);
            let mut more = 0.0;
            if hints.guests.iter().any(|n| p.has_name(n)) {
                more += GUEST;
            }
            if hints.regulars.iter().any(|n| p.has_name(n)) {
                more += REGULAR;
            }
            (raw, if raw >= MAYBE { raw + more } else { -1.0 })
        };
        persons.iter().map(one).unzip()
    });
    let (raw, with_hints): (Vec<Vec<f64>>, Vec<Vec<f64>>) = scores.unzip();
    let mut found = vec![];
    for (v, place) in assign(&with_hints).into_iter().enumerate() {
        let Some(p) = place.filter(|p| raw[v][*p] >= MAYBE) else {
            continue;
        };
        let (likeness, score) = (raw[v][p], with_hints[v][p]);
        let others = (0..persons.len()).filter(|o| *o != p);
        let others = others.map(|o| {
            if with_hints[v][o] > -1.0 {
                with_hints[v][o]
            } else {
                raw[v][o]
            }
        });
        let second = others.fold(-1.0, f64::max);
        let before = if second <= -1.0 { 1.0 } else { score - second };
        found.push(Match {
            label: voices[v].label.clone(),
            name: persons[p].name.clone(),
            likeness,
            score,
            before,
            is_sure: voices[v].speech_ms >= SURE_MS
                && likeness >= SURE
                && score >= SURE_WITH_HINTS
                && before >= SURE_BEFORE,
        });
    }
    found
}

/// The words of a name or of a title, without accents.
fn plain(text: &str) -> Vec<String> {
    let text: String = normalize(text).nfd().collect();
    let text = re!(r"\p{Diacritic}", "gu").remove_all(&text);
    let words = re!(r"[a-z0-9]+", "g").matches(&text);
    words
        .into_iter()
        .filter(|w| w.len() >= 3)
        .map(Into::into)
        .collect()
}

/// The only other voice, or the one that says almost all of it.
fn only_voice<'l>(labels: &'l [String], speech: &HashMap<String, i64>) -> Option<&'l String> {
    if let [one] = labels {
        return Some(one);
    }
    if labels.is_empty() || speech.is_empty() {
        return None;
    }
    let all: Option<Vec<i64>> = labels
        .iter()
        .map(|l| speech.get(l).copied().filter(|ms| *ms >= 0))
        .collect();
    let all = all?;
    let (sum, most) = (all.iter().sum::<i64>() as f64, *all.iter().max()?);
    let first = all.iter().position(|ms| *ms == most)?;
    let share = |ms: i64| ms as f64 / sum;
    let small = |(i, ms): (usize, &i64)| i == first || *ms < REST_MS && share(*ms) < REST;
    (sum > 0.0 && most >= LOOK_MS && share(most) >= MOST_OF_IT && all.iter().enumerate().all(small))
        .then(|| &labels[first])
}

/// A meeting of two: the only other guest of the event is the only other voice. Gives its label and the name.
pub fn only_guest(
    labels: &[String],
    title: Option<&str>,
    voices: &HashMap<String, (Option<Vector>, i64)>,
    persons: &[Person],
    hints: &Hints,
) -> Option<(String, String)> {
    let speech = voices.iter().map(|(l, (_, ms))| (l.clone(), *ms)).collect();
    let label = only_voice(labels, &speech)?;
    let mut seen = HashSet::new();
    let others = hints.guests.iter().map(|g| js::trim(g)).filter(|g| {
        let own = hints.owner.iter().any(|o| same_person(g, o));
        !normalize(g).is_empty() && !own && seen.insert(normalize(g))
    });
    let others: Vec<&str> = others.collect();
    let [guest] = others[..] else { return None };
    // The event of an interview often has only the recruiter, and not the person who speaks.
    let interview = re!(
        r"\b(interview|entrevista|screening|candidate|candidato|candidata|technical\s+test|live\s+coding|coding\s+challenge)\b",
        "i"
    );
    if let Some(title) = title.filter(|t| interview.test(t)) {
        let (title, name) = (
            plain(title),
            plain(guest.split('@').next().unwrap_or_default()),
        );
        if !name.iter().any(|n| title.contains(n)) {
            return None;
        }
    }
    if let Some((Some(vector), _)) = voices.get(label) {
        let own = persons.iter().filter(|p| p.is_known() && p.has_name(guest));
        let best = own.map(|p| likeness(vector, &p.vector)).reduce(f64::max);
        if best.is_some_and(|b| b < OTHER_VOICE) {
            return None;
        }
    }
    Some((label.clone(), guest.into()))
}

/// How well the app knows a voice, from the milliseconds of speech.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strength {
    Weak,
    Good,
    Strong,
}

pub fn strength(speech_ms: i64) -> Strength {
    match speech_ms {
        180_000.. => Strength::Strong,
        KNOWN_MS.. => Strength::Good,
        _ => Strength::Weak,
    }
}

const SIMILAR: f64 = 0.65;
const SAME: f64 = 0.78;
const SAME_WITH_NAME: f64 = 0.7;

/// Two persons with a voice that is almost the same. `true`: probably one person. `None`: two persons.
pub fn pair(a: (&str, &[f32]), b: (&str, &[f32])) -> Option<(f64, bool)> {
    let likeness = likeness(a.1, b.1);
    let (x, y) = (a.0.to_lowercase(), b.0.to_lowercase());
    let has = |all: &str, other: &str| {
        let first = other
            .split(|c| c == '@' || js::is_space(c))
            .next()
            .unwrap_or_default();
        !first.is_empty() && all.contains(first)
    };
    let hint = has(&x, &y) || has(&y, &x);
    let same = likeness >= SAME || likeness >= SAME_WITH_NAME && hint;
    (likeness >= SIMILAR).then_some((likeness, same))
}

/// For one page: the names do not count there.
pub fn is_same(likeness: f64) -> bool {
    likeness >= SAME
}

/// Voices without a name that are the same in some meetings. Each group has the places of its voices, and the group
/// with the most meetings is the first.
pub fn gather(voices: &[(&str, Vector, i64)]) -> Vec<Vec<usize>> {
    struct Group {
        center: Vector,
        weight: f64,
        voices: Vec<usize>,
    }
    let mut groups: Vec<Group> = vec![];
    for (i, (meeting, vector, ms)) in voices.iter().enumerate() {
        let (mut best, mut most) = (None, 0.7);
        for (g, group) in groups.iter().enumerate() {
            // One person is not two voices of one meeting.
            if group.voices.iter().any(|v| voices[*v].0 == *meeting) {
                continue;
            }
            let likeness = likeness(vector, &group.center);
            if likeness >= most {
                (best, most) = (Some(g), likeness);
            }
        }
        let weight = (*ms).max(1) as f64;
        let Some(group) = best.map(|g| &mut groups[g]) else {
            groups.push(Group {
                center: vector.clone(),
                weight,
                voices: vec![i],
            });
            continue;
        };
        let sums = group.center.iter().zip(vector);
        let sums: Vec<f64> = sums
            .map(|(c, v)| f64::from(*c) * group.weight + f64::from(*v) * weight)
            .collect();
        let length: f64 = sums.iter().map(|v| v * v).sum();
        let scale = if length > 1e-8 {
            1.0 / length.sqrt()
        } else {
            1.0
        };
        // Two times a rounding, as in JavaScript with its lists of small numbers.
        group.center = sums
            .iter()
            .map(|v| (f64::from(*v as f32) * scale) as f32)
            .collect();
        group.weight += weight;
        group.voices.push(i);
    }
    groups.retain(|g| g.voices.len() > 1);
    let speech = |g: &Group| g.voices.iter().map(|v| voices[*v].2).sum::<i64>();
    groups.sort_by_key(|g| std::cmp::Reverse((g.voices.len(), speech(g))));
    groups.into_iter().map(|g| g.voices).collect()
}
