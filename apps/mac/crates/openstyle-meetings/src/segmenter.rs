//! Finds the pieces of speech in one channel by its loudness, and cuts them where the speaker changes
//! (`segmenter.ts`).

use crate::merge::Channel;
use openstyle_providers::js::round;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

const FRAME_MS: f64 = 20.0;
/// The noise floor is the lowest level of the last 10 seconds without speech.
const FLOOR_FRAMES: usize = 500;
const LOWEST_FLOOR: f64 = -70.0;
const OPEN: f64 = 9.0;
const CLOSE: f64 = 6.0;
const SHORTEST_FRAMES: usize = 13; // 250 ms, rounded as Math.round
const HANGOVER_FRAMES: usize = 35;
const PAD_BEFORE: f64 = 300.0;
const PAD_AFTER: f64 = 400.0;
const COALESCE: f64 = 2000.0;
pub const LONGEST: i64 = 30_000;
/// Pieces grow to this length, over a pause of at most `WIDEST_GAP`.
const TARGET: i64 = 22_500;
const WIDEST_GAP: i64 = 4000;

const SILENCE: f64 = -100.0;
/// The recorder was off: this is no noise of a room.
const DIGITAL_SILENCE: f64 = -90.0;
/// A frame has a voice when it is so much louder than the noise.
const VOICED: f64 = 6.0;
/// A piece of the microphone with less voice does not go to the model: for noise, it writes "Okay.".
pub const LEAST_VOICED_MS: i64 = 60;

/// A shorter turn is a flicker of the diarizer.
const FLICKER: f64 = 1000.0;
const SHORT_PART: f64 = 1500.0;
const SNAP: f64 = 300.0;

/// Who spoke when, in seconds, as `fluidaudio-diarize` gives it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Turn {
    pub speaker_id: String,
    pub start_time_seconds: f64,
    pub end_time_seconds: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start_ms: i64,
    pub end_ms: i64,
}

/// A time with speech, as the voice detection gives it: it can have parts of a millisecond.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Speech {
    pub start_ms: f64,
    pub end_ms: f64,
}

/// One piece of a channel that goes to the speech model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chunk {
    pub start_ms: i64,
    pub end_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    /// How long it is louder than the noise. `None`: nobody measured it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voiced_ms: Option<i64>,
    /// Where the voice detection found speech. Empty: nowhere. `None`: it did not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speech_spans: Option<Vec<Speech>>,
}

/// The order of `a - b` in JavaScript: 0 and -0 are equal, so they keep their places.
pub(crate) fn order(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

/// A piece before its times are whole numbers.
#[derive(Clone, Debug)]
struct Part {
    start: f64,
    end: f64,
    speaker: Option<String>,
}

impl Part {
    fn new(start: f64, end: f64) -> Self {
        Self {
            start,
            end,
            speaker: None,
        }
    }
    fn length(&self) -> f64 {
        self.end - self.start
    }
}

/// The level of each 20 ms, and the noise of the channel, in dBFS.
struct Levels {
    db: Vec<f64>,
    floor: f64,
}

fn levels(pcm: &[i16], rate: u32) -> Vec<f64> {
    let frame = (round(FRAME_MS / 1000.0 * f64::from(rate)) as usize).max(1);
    let level = |frame: &[i16]| {
        let square = |s: &i16| (f64::from(*s) / 32768.0).powi(2);
        let rms = (frame.iter().map(square).sum::<f64>() / frame.len() as f64).sqrt();
        match rms > 0.0 {
            true => (20.0 * rms.log10()).max(SILENCE),
            false => SILENCE,
        }
    };
    pcm.chunks(frame).map(level).collect()
}

/// The frames with speech, as start and end, and the noise of the channel: the middle level of all
/// frames without speech.
fn gate(db: &[f64]) -> (Vec<(usize, usize)>, f64) {
    let mut openings = vec![];
    let mut open: Option<(usize, usize)> = None; // the start and the last loud frame
    let mut smooth = db.first().copied().unwrap_or(SILENCE);
    let mut floor = smooth.max(LOWEST_FLOOR);
    // The lowest level of a moving window. It stands still while somebody speaks.
    let mut window: std::collections::VecDeque<(usize, f64)> = Default::default();
    let mut quiet_levels: Vec<f64> = vec![];
    for (i, &level) in db.iter().enumerate() {
        smooth = 0.7 * smooth + 0.3 * level;
        if open.is_none() {
            let at = quiet_levels.len();
            quiet_levels.push(smooth);
            while window.back().is_some_and(|(_, v)| *v >= smooth) {
                window.pop_back();
            }
            window.push_back((at, smooth));
            while window[0].0 + FLOOR_FRAMES <= at + 1 {
                window.pop_front();
            }
            floor = window[0].1.max(LOWEST_FLOOR);
        }
        match &mut open {
            None if level > floor + OPEN => open = Some((i, i)),
            None => {}
            Some((_, last)) if level >= floor + CLOSE => *last = i,
            Some((start, last)) if i - *last >= HANGOVER_FRAMES => {
                openings.push((*start, *last + 1));
                open = None;
            }
            Some(_) => {}
        }
    }
    if let Some((start, _)) = open {
        openings.push((start, db.len()));
    }
    openings.retain(|(start, end)| end - start >= SHORTEST_FRAMES);
    quiet_levels.retain(|v| *v > DIGITAL_SILENCE);
    quiet_levels.sort_by(f64::total_cmp);
    let middle = quiet_levels.get(quiet_levels.len() / 2);
    (openings, middle.copied().unwrap_or(floor).max(LOWEST_FLOOR))
}

fn join(parts: Vec<Part>, gap: f64) -> Vec<Part> {
    let mut out: Vec<Part> = vec![];
    for part in parts {
        match out.last_mut() {
            Some(last) if part.start - last.end < gap + f64::EPSILON => {
                last.end = last.end.max(part.end);
            }
            _ => out.push(part),
        }
    }
    out
}

/// The quietest frame. The first one counts when two are equal.
fn quietest(db: &[f64], from: usize, to: usize) -> usize {
    (from + 1..to).fold(from, |best, i| if db[i] < db[best] { i } else { best })
}

/// Splits a long piece at the quietest frame of its middle half, until no part is too long.
fn split(part: Part, db: &[f64], out: &mut Vec<Part>) {
    if part.length() <= LONGEST as f64 {
        return out.push(part);
    }
    let first = (part.start / FRAME_MS).floor() as usize;
    let end = db.len().min((part.end / FRAME_MS).ceil() as usize);
    let span = (end - first) as f64;
    let from = first + (span * 0.25).floor() as usize;
    let to = first + (span * 0.75).ceil() as usize;
    let mut cut = round((quietest(db, from, to) as f64 + 0.5) * FRAME_MS);
    if cut <= part.start || cut >= part.end {
        cut = round((part.start + part.end) / 2.0);
    }
    split(Part::new(part.start, cut), db, out);
    split(Part::new(cut, part.end), db, out);
}

struct Slice {
    speaker: String,
    start: f64,
    end: f64,
}

fn join_same(turns: Vec<Slice>) -> Vec<Slice> {
    let mut out: Vec<Slice> = vec![];
    for turn in turns {
        match out.last_mut() {
            Some(last) if last.speaker == turn.speaker => last.end = last.end.max(turn.end),
            _ => out.push(turn),
        }
    }
    out
}

/// A turn of less than a second belongs to the one before it. The first one belongs to the next.
fn absorb_flicker(turns: Vec<Slice>) -> Vec<Slice> {
    let short = |t: &Slice| t.end - t.start < FLICKER;
    let mut out: Vec<Slice> = vec![];
    for turn in turns {
        match out.last_mut() {
            Some(last) if short(&turn) => last.end = last.end.max(turn.end),
            _ => out.push(turn),
        }
    }
    if out.len() >= 2 && short(&out[0]) {
        let first = out.remove(0);
        out[0].start = first.start;
    }
    out
}

/// The quietest frame near a cut, but always inside of the piece.
fn snap(cut: f64, part: &Part, db: &[f64]) -> f64 {
    let from = part.start.max(cut - SNAP);
    let to = part.end.min(cut + SNAP);
    let first = (from / FRAME_MS).ceil().max(0.0) as usize;
    let end = db.len().min((to / FRAME_MS).floor() as usize + 1);
    let cut = match end <= first {
        true => cut,
        false => round((quietest(db, first, end) as f64 + 0.5) * FRAME_MS),
    };
    cut.max(part.start + 1.0).min(part.end - 1.0)
}

/// The speaker with the longest turn in a part.
fn owner(start: f64, end: f64, turns: &[Slice]) -> Option<String> {
    let mut best = (None, 0.0);
    for turn in turns {
        let both = end.min(turn.end) - start.max(turn.start);
        if both > best.1 {
            best = (Some(&turn.speaker), both);
        }
    }
    best.0.cloned()
}

/// A short part goes to the one before it, and the first one to the next. The longer one gives the
/// speaker.
fn join_short(parts: Vec<Part>) -> Vec<Part> {
    let mut parts = parts.into_iter();
    let mut out: Vec<Part> = parts.next().into_iter().collect();
    for part in parts {
        let last = out.last_mut().expect("the first part");
        if part.length() < SHORT_PART {
            if part.length() > last.length() {
                last.speaker = part.speaker;
            }
            last.end = part.end;
        } else {
            out.push(part);
        }
    }
    if out.len() > 1 && out[0].length() < SHORT_PART {
        let first = out.remove(0);
        if first.length() > out[0].length() {
            out[0].speaker = first.speaker;
        }
        out[0].start = first.start;
    }
    out
}

fn cut_at_speakers(mut part: Part, turns: &[Slice], db: &[f64], out: &mut Vec<Part>) {
    let inside = turns
        .iter()
        .filter(|t| t.end > part.start && t.start < part.end);
    let inside = inside.map(|t| Slice {
        speaker: t.speaker.clone(),
        start: t.start.max(part.start),
        end: t.end.min(part.end),
    });
    let turns = join_same(absorb_flicker(join_same(inside.collect())));
    if turns.len() <= 1 {
        part.speaker = turns.into_iter().next().map(|t| t.speaker);
        return out.push(part);
    }
    let cuts = turns[1..].iter().map(|t| snap(t.start, &part, db));
    let mut bounds: Vec<f64> = [part.start].into_iter().chain(cuts).collect();
    bounds.push(part.end);
    // Two cuts can snap to the same frame.
    for i in 1..bounds.len() {
        if bounds[i] <= bounds[i - 1] {
            bounds[i] = (bounds[i - 1] + 1.0).min(part.end);
        }
    }
    let parts = bounds.windows(2).map(|b| Part {
        start: b[0],
        end: b[1],
        speaker: owner(b[0], b[1], &turns),
    });
    out.extend(join_short(parts.collect()));
}

/// The pieces of speech of one channel. `turns`: only for the sound of the Mac.
pub fn segment(pcm: &[i16], rate: u32, turns: &[Turn]) -> Vec<Chunk> {
    if pcm.is_empty() || rate == 0 {
        return vec![];
    }
    let db = levels(pcm, rate);
    let (openings, floor) = gate(&db);
    let levels = Levels { db, floor };
    let chunks = pieces(
        &levels,
        openings,
        pcm.len() as f64 / f64::from(rate) * 1000.0,
        turns,
    );
    let mut chunks = grow(chunks);
    for chunk in &mut chunks {
        chunk.voiced_ms = Some(voiced(&levels, chunk));
    }
    chunks
}

fn pieces(
    levels: &Levels,
    openings: Vec<(usize, usize)>,
    total: f64,
    turns: &[Turn],
) -> Vec<Chunk> {
    let padded = openings.into_iter().map(|(start, end)| {
        let end = total.min(end as f64 * FRAME_MS);
        let start = start as f64 * FRAME_MS;
        Part::new((start - PAD_BEFORE).max(0.0), total.min(end + PAD_AFTER))
    });
    let joined = join(join(padded.collect(), 0.0), COALESCE);
    let mut parts = vec![];
    joined
        .into_iter()
        .for_each(|p| split(p, &levels.db, &mut parts));
    if !turns.is_empty() {
        let slice = |t: &Turn| Slice {
            speaker: t.speaker_id.clone(),
            start: round(t.start_time_seconds * 1000.0),
            end: round(t.end_time_seconds * 1000.0),
        };
        let mut turns: Vec<Slice> = turns.iter().map(slice).collect();
        turns.sort_by(|a, b| order(a.start, b.start));
        let mut cut = vec![];
        parts
            .into_iter()
            .for_each(|p| cut_at_speakers(p, &turns, &levels.db, &mut cut));
        parts = cut;
    }
    let whole = |p: Part| Chunk {
        start_ms: round(p.start) as i64,
        end_ms: round(p.end) as i64,
        speaker: p.speaker,
        voiced_ms: None,
        speech_spans: None,
    };
    parts.into_iter().map(whole).collect()
}

/// Joins neighbours to pieces of about 22 seconds, but never two known speakers.
fn grow(chunks: Vec<Chunk>) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = vec![];
    for mut next in chunks {
        let Some(last) = out.last_mut() else {
            out.push(next);
            continue;
        };
        let gap = next.start_ms - last.end_ms;
        let differ =
            last.speaker.is_some() && next.speaker.is_some() && last.speaker != next.speaker;
        if gap <= WIDEST_GAP
            && next.end_ms - last.start_ms <= LONGEST
            && last.end_ms - last.start_ms < TARGET
            && !differ
        {
            last.end_ms = next.end_ms;
            last.speaker = last.speaker.take().or(next.speaker);
            continue;
        }
        // The sound between two speakers can hold a word, so one of them takes it.
        if differ && (1..=WIDEST_GAP).contains(&gap) {
            if next.end_ms - last.end_ms <= LONGEST {
                next.start_ms = last.end_ms;
            } else if next.start_ms - last.start_ms <= LONGEST {
                last.end_ms = next.start_ms;
            }
        }
        out.push(next);
    }
    out
}

fn voiced(levels: &Levels, chunk: &Chunk) -> i64 {
    let first = (chunk.start_ms as f64 / FRAME_MS).floor().max(0.0) as usize;
    let end = levels
        .db
        .len()
        .min((chunk.end_ms as f64 / FRAME_MS).ceil() as usize);
    let frames = levels.db.get(first..end).unwrap_or_default();
    let loud = frames.iter().filter(|v| **v > levels.floor + VOICED);
    loud.count() as i64 * FRAME_MS as i64
}

/// Gives each piece the speech that the voice detection found in it. `None`: it did not run.
pub fn attach_speech(chunks: &mut [Chunk], spans: Option<&[Speech]>) {
    let Some(spans) = spans else { return };
    for chunk in chunks {
        let (start, end) = (chunk.start_ms as f64, chunk.end_ms as f64);
        let inside = spans
            .iter()
            .filter(|s| s.end_ms > start && s.start_ms < end);
        let clipped = inside.map(|s| Speech {
            start_ms: s.start_ms.max(start),
            end_ms: s.end_ms.min(end),
        });
        chunk.speech_spans = Some(clipped.collect());
    }
}

/// The piece that tells the language of the meeting: the longest of the first ten of each channel
/// (`pickProbeSegment` in `language.ts`).
pub fn language_probe(mic: &[Chunk], system: &[Chunk]) -> Option<(Channel, Span)> {
    let first = |channel, chunks: &[Chunk]| {
        let spans = chunks.iter().take(10).map(|c| Span {
            start_ms: c.start_ms,
            end_ms: c.end_ms,
        });
        spans.map(|s| (channel, s)).collect::<Vec<_>>()
    };
    let all = [first(Channel::Mic, mic), first(Channel::System, system)].concat();
    // Of two equal ones the first, and `max_by_key` gives the last.
    all.into_iter()
        .rev()
        .max_by_key(|(_, s)| s.end_ms.saturating_sub(s.start_ms))
}
