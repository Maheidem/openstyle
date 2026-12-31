//! The two channels of a meeting as one transcript (`merge.ts`). The microphone is "Me" and the sound
//! of the Mac is "Them".

use openstyle_providers::{
    re,
    text::{is_vocab_leak, normalize, similarity},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Speaker {
    Me,
    Them,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Mic,
    System,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Segment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    /// The number that the diarizer gave to a voice. Never on the microphone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker_label: Option<String>,
    /// The row in `meeting_segments`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The text after Enhance. `None`: it changed nothing, or did not run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enhanced_text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Merged {
    pub speaker: Speaker,
    #[serde(flatten)]
    pub segment: Segment,
    /// A name that the person confirmed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_name: Option<String>,
}

/// When a channel started, by the clock of the Mac.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Epoch {
    pub channel: Channel,
    pub t0_wallclock_ms: f64,
}

/// How many samples a channel had at a moment.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Marker {
    pub channel: Channel,
    pub wallclock_ms: f64,
    pub total_samples: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sync {
    pub sample_rate: f64,
    #[serde(default)]
    pub epochs: Vec<Epoch>,
    #[serde(default)]
    pub sync_markers: Vec<Marker>,
}

/// A smaller correction is noise.
const DRIFT: f64 = 500.0;
/// The microphone hears the speaker of the Mac at the same time as the other channel, so an echo
/// overlaps by the whole speech. A real reply touches the text before it only with the padding of the
/// segmenter, at most 1400 ms.
const ECHO: i64 = 1500;
const ECHO_SIMILARITY: f64 = 0.7;
/// So many equal texts in a row are a loop of the model.
const REPEATS: usize = 3;
/// In one text, 1 to 3 words more than 8 times in a row are a loop.
const LOOP_WORDS: usize = 3;
const LOOP_REPEATS: usize = 8;

/// What Whisper writes for silence.
const SILENCE: [&str; 12] = [
    "thank you",
    "thanks",
    "thank you for watching",
    "thanks for watching",
    "bye",
    "bye bye",
    "you",
    "the end",
    "silence",
    "music",
    "applause",
    "laughter",
];
/// Two of them can never match, because the text has no punctuation here. They stay as in the
/// Electron app.
const SILENCE_STARTS: [&str; 12] = [
    "subtitles by",
    "subtitled by",
    "captions by",
    "captioning by",
    "transcribed by",
    "translated by",
    "copyright",
    "www.",
    "please subscribe",
    "don't forget to subscribe",
    "thanks for watching",
    "thank you for watching",
];

/// A loop inside a text keeps its first copy.
pub fn collapse_loops(text: &str) -> String {
    let words = re!(r"\S+", "").all(text);
    let normal: Vec<String> = words.iter().map(|w| normalize(&text[w.range()])).collect();
    let (mut out, mut from, mut i) = (String::new(), 0, 0);
    while i < words.len() {
        let looped = (1..=LOOP_WORDS).find_map(|len| {
            let unit = normal.get(i..i + len)?;
            if unit.iter().any(String::is_empty) {
                return None;
            }
            let copies = normal[i..].chunks_exact(len).take_while(|c| *c == unit);
            let end = i + copies.count() * len;
            (end - i > LOOP_REPEATS * len).then_some((len, end))
        });
        let Some((len, end)) = looped else {
            i += 1;
            continue;
        };
        out += &text[from..words[i + len - 1].end()];
        from = words[end - 1].end();
        i = end;
    }
    out + &text[from..]
}

/// The model wrote something for silence. A short "thank you" of a known voice is real.
pub fn is_hallucination(segment: &Segment) -> bool {
    let text = normalize(&segment.text);
    if text.is_empty() {
        return true;
    }
    text.split(' ').count() <= 8
        && (segment.speaker_label.is_none() && SILENCE.contains(&&*text)
            || SILENCE_STARTS.iter().any(|s| text.starts_with(s)))
}

/// Three or more equal texts of one voice in a row keep the first.
pub fn filter_repeats(segments: Vec<Segment>) -> Vec<Segment> {
    let same = |a: &Segment, b: &Segment| {
        normalize(&a.text) == normalize(&b.text) && a.speaker_label == b.speaker_label
    };
    let runs = segments.chunk_by(same);
    let kept = runs.flat_map(|run| if run.len() >= REPEATS { &run[..1] } else { run });
    kept.cloned().collect()
}

/// The clock of the Mac as `a * time in the channel + b`.
fn fit(channel: Channel, sync: &Sync) -> Option<(f64, f64)> {
    let epoch = sync.epochs.iter().find(|e| e.channel == channel);
    let epoch = epoch.map(|e| (0.0, e.t0_wallclock_ms));
    let markers = sync.sync_markers.iter().filter(|m| m.channel == channel);
    let markers = markers.map(|m| (m.total_samples / sync.sample_rate * 1000.0, m.wallclock_ms));
    let points: Vec<(f64, f64)> = epoch.into_iter().chain(markers).collect();
    match points[..] {
        [] => return None,
        [(x, y)] => return Some((1.0, y - x)),
        _ => {}
    }
    let n = points.len() as f64;
    let (mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0);
    for (x, y) in points {
        sx += x;
        sy += y;
        sxx += x * x;
        sxy += x * y;
    }
    let below = n * sxx - sx * sx;
    if below == 0.0 {
        return Some((1.0, (sy - sx) / n));
    }
    let a = (n * sxy - sx * sy) / below;
    Some((a, (sy - a * sx) / n))
}

/// Both channels on one clock that starts with the earlier one.
fn correct_drift(mic: &mut [Segment], system: &mut [Segment], sync: &Sync) {
    let (Some(m), Some(s)) = (fit(Channel::Mic, sync), fit(Channel::System, sync)) else {
        return;
    };
    let base = m.1.min(s.1);
    for (segments, (a, b)) in [(mic, m), (system, s)] {
        let map = |t: i64| a * t as f64 + b - base;
        let far = |t: i64| (map(t) - t as f64).abs() > DRIFT;
        if segments.iter().any(|s| far(s.start_ms) || far(s.end_ms)) {
            // As Math.round: a half goes up.
            let round = |t: i64| (map(t) + 0.5).floor() as i64;
            for s in segments {
                (s.start_ms, s.end_ms) = (round(s.start_ms), round(s.end_ms));
            }
        }
    }
}

/// One transcript in the order of the time, without loops, texts for silence, echoes of the
/// vocabulary and the echo of the others in the microphone.
pub fn merge(
    mut mic: Vec<Segment>,
    mut system: Vec<Segment>,
    sync: Option<&Sync>,
    vocabulary: &[String],
) -> Vec<Merged> {
    if let Some(sync) = sync {
        correct_drift(&mut mic, &mut system, sync);
    }
    // The leaks go before the repeats, or one of several equal leaks would stay.
    let clean = |segments: Vec<Segment>| {
        let segments = segments.into_iter().map(|mut s| {
            s.text = collapse_loops(&s.text);
            s
        });
        let real = |s: &Segment| !is_hallucination(s) && !is_vocab_leak(&s.text, vocabulary);
        filter_repeats(segments.filter(real).collect())
    };
    let (mut mic, system) = (clean(mic), clean(system));
    mic.retain(|m| {
        !system.iter().any(|s| {
            m.end_ms.min(s.end_ms) - m.start_ms.max(s.start_ms) > ECHO
                && similarity(&m.text, &s.text) > ECHO_SIMILARITY
        })
    });
    let of = |speaker| {
        move |segment| Merged {
            speaker,
            segment,
            speaker_name: None,
        }
    };
    let mic = mic.into_iter().map(of(Speaker::Me));
    let system = system.into_iter().map(of(Speaker::Them));
    let mut all: Vec<Merged> = mic.chain(system).collect();
    all.sort_by_key(|m| (m.segment.start_ms, m.segment.end_ms));
    all
}

/// `m:ss`, or `h:mm:ss` after an hour.
pub fn clock(ms: i64) -> String {
    let s = (ms as f64 / 1000.0 + 0.5).floor().max(0.0) as i64;
    let (h, m, s) = (s / 3600, s % 3600 / 60, s % 60);
    match h {
        0 => format!("{m}:{s:02}"),
        _ => format!("{h}:{m:02}:{s:02}"),
    }
}

/// Always in English: the prompts and the files do not depend on the language of the app.
pub fn display_label(m: &Merged, unlabeled: &str) -> String {
    match (
        m.speaker,
        &m.speaker_name,
        m.segment.speaker_label.as_deref(),
    ) {
        (Speaker::Me, ..) => "Me".into(),
        (_, Some(name), _) => name.clone(),
        (_, _, Some(label)) if !label.is_empty() => format!("Them {label}"),
        _ => unlabeled.into(),
    }
}

/// `transcript.md`, or `transcript-enhanced.md` with `enhanced`.
pub fn markdown(segments: &[Merged], enhanced: bool) -> String {
    let line = |m: &Merged| {
        let own = m.segment.enhanced_text.as_ref().filter(|_| enhanced);
        let text = own.unwrap_or(&m.segment.text);
        let label = display_label(m, "Unidentified");
        format!("**[{}] {label}:** {text}", clock(m.segment.start_ms))
    };
    let lines: Vec<String> = segments.iter().map(line).collect();
    let text = match lines.is_empty() {
        true => "_No speech was detected in this recording._".into(),
        false => lines.join("\n\n"),
    };
    format!("# Transcript\n\n{text}\n")
}
