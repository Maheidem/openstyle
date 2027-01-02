//! Who said what: gives each text of the others the voice that the diarizer found at that time
//! (`diarize.ts`). Only the sound of the Mac has several voices.

use crate::segmenter::{Span, Speech, Turn, order};
use crate::works::Works;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;

/// A text without a voice takes the nearest one, but not over a longer time.
const NEAREST: f64 = 2000.0;
/// Shorter turns are often wrong. They cut nothing, and they give a label only when no other turn does.
const SHORT: f64 = 1000.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Heard {
    #[serde(flatten)]
    pub turn: Turn,
    /// 0: the diarizer did not know the voice, and took the first one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_score: Option<f64>,
}

/// The voice of one text.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Winner {
    pub speaker_id: String,
    pub from_short_turn: bool,
}

/// The output of `fluidaudio-diarize`, by time: an object with `segments`, or only the list. `None`: it
/// has no turn that is good.
pub fn parse(output: &str) -> Option<Vec<Heard>> {
    let all: Value = serde_json::from_str(output).ok()?;
    let list = all.as_array().or_else(|| all["segments"].as_array())?;
    let mut turns: Vec<Heard> = list
        .iter()
        .filter_map(|t| {
            let time = |key: &str| t[key].as_f64();
            let turn = Turn {
                speaker_id: t["speakerId"].as_str()?.into(),
                start_time_seconds: time("startTimeSeconds")?,
                end_time_seconds: time("endTimeSeconds")?,
            };
            let good =
                !turn.speaker_id.is_empty() && turn.end_time_seconds > turn.start_time_seconds;
            good.then(|| Heard {
                turn,
                quality_score: time("qualityScore"),
            })
        })
        .collect();
    turns.sort_by(|a, b| {
        a.turn
            .start_time_seconds
            .total_cmp(&b.turn.start_time_seconds)
    });
    (!turns.is_empty()).then_some(turns)
}

/// What the diarizer heard.
#[derive(Clone, Debug, Default)]
pub struct Voices {
    pub turns: Vec<Heard>,
    /// The numbers of each voice, by its `speaker_id`. They never leave this Mac.
    pub vectors: Vec<(String, Vec<f64>)>,
}

/// The numbers of the voices in the output. An older helper gives none.
pub fn vectors(output: &str) -> Vec<(String, Vec<f64>)> {
    let all: Value = serde_json::from_str(output).unwrap_or_default();
    let all = all["embeddings"].as_object().cloned().unwrap_or_default();
    let all = all.into_iter().filter_map(|(id, numbers)| {
        let numbers: Option<Vec<f64>> = numbers.as_array()?.iter().map(Value::as_f64).collect();
        Some((id, numbers.filter(|n| !n.is_empty())?))
    });
    let mut all: Vec<_> = all.collect();
    // JavaScript gives the keys that are numbers first. Of two voices with one label, the first counts.
    all.sort_by_key(|(id, _)| {
        let number = id.parse::<u32>().ok().filter(|n| n.to_string() == *id);
        number.map_or(u64::MAX, u64::from)
    });
    all
}

impl Heard {
    fn is_short(&self) -> bool {
        (self.turn.end_time_seconds - self.turn.start_time_seconds) * 1000.0 < SHORT
    }
    fn start(&self) -> f64 {
        self.turn.start_time_seconds * 1000.0
    }
    fn end(&self) -> f64 {
        self.turn.end_time_seconds * 1000.0
    }
}

/// The turns that cut the sound and split a text.
pub fn long(turns: &[Heard]) -> Vec<Turn> {
    let long = turns.iter().filter(|t| !t.is_short());
    long.map(|t| t.turn.clone()).collect()
}

/// The turn that shares the most time. Of two equal ones, that with the nearer middle, then the first:
/// `parse` gives them by time.
fn most<'t>(start: f64, end: f64, turns: impl Iterator<Item = &'t Heard>) -> Option<&'t Heard> {
    let far = |t: &Heard| ((t.start() + t.end()) / 2.0 - (start + end) / 2.0).abs();
    let mut best: Option<(&Heard, f64)> = None;
    for turn in turns {
        let both = end.min(turn.end()) - start.max(turn.start());
        let better =
            best.is_none_or(|(old, most)| both > most || both == most && far(turn) < far(old));
        if both > 0.0 && better {
            best = Some((turn, both));
        }
    }
    best.map(|b| b.0)
}

fn nearest<'t>(start: f64, end: f64, turns: impl Iterator<Item = &'t Heard>) -> Option<&'t Heard> {
    let far = |t: &Heard| {
        let ends = [
            start - t.start(),
            start - t.end(),
            end - t.start(),
            end - t.end(),
        ];
        ends.map(f64::abs).into_iter().fold(f64::INFINITY, f64::min)
    };
    let near = turns.filter(|t| far(t) <= NEAREST);
    near.min_by(|a, b| far(a).total_cmp(&far(b)))
}

pub fn winner(span: Span, turns: &[Heard]) -> Option<Winner> {
    let (start, end) = (span.start_ms as f64, span.end_ms as f64);
    let long = || turns.iter().filter(|t| !t.is_short());
    let won = |turn: &Heard, from_short_turn| Winner {
        speaker_id: turn.turn.speaker_id.clone(),
        from_short_turn,
    };
    if let Some(turn) = most(start, end, long()).or_else(|| nearest(start, end, long())) {
        return Some(won(turn, false));
    }
    // With one voice in the meeting, a short turn cannot be wrong.
    let one = turns
        .iter()
        .all(|t| t.turn.speaker_id == turns[0].turn.speaker_id);
    let known = |t: &&Heard| t.is_short() && (one || t.quality_score.unwrap_or(0.0) > 0.0);
    most(start, end, turns.iter().filter(known)).map(|t| won(t, true))
}

/// The label of each text: "1" for the first voice, and so on. Voices from short turns come last, so
/// that they change no other number.
pub fn labels(winners: &[Option<Winner>]) -> Vec<Option<String>> {
    let mut voices: Vec<&str> = vec![];
    for short in [false, true] {
        for w in winners
            .iter()
            .flatten()
            .filter(|w| w.from_short_turn == short)
        {
            if !voices.contains(&&*w.speaker_id) {
                voices.push(&w.speaker_id);
            }
        }
    }
    let label = |w: &Winner| voices.iter().position(|v| *v == w.speaker_id);
    let all = winners.iter().map(|w| w.as_ref().and_then(label));
    all.map(|n| n.map(|n| (n + 1).to_string())).collect()
}

/// `fluidaudio-diarize` and the folder with its models. All faults are quiet: a meeting without voices is
/// better than no meeting.
#[derive(Clone)]
pub struct Diarizer {
    pub works: Works,
    pub program: PathBuf,
    pub models: PathBuf,
}

impl Diarizer {
    async fn run(&self, args: &[&std::ffi::OsStr], limit: Duration) -> Option<String> {
        let mut command = Command::new(&self.program);
        let command = command.args(args).arg("--models-dir").arg(&self.models);
        let output = tokio::time::timeout(limit, self.works.output(command));
        let (status, output) = output.await.ok()?.ok()?;
        String::from_utf8(output).ok().filter(|_| status.success())
    }

    /// The models are there and work.
    pub async fn is_ready(&self) -> bool {
        let answer = self
            .run(&["--probe".as_ref()], Duration::from_secs(30))
            .await;
        answer.is_some_and(|a| a.trim() == "READY")
    }

    /// Who speaks when in the track of the Mac.
    pub async fn voices(&self, track: &Path, ms: i64) -> Option<Voices> {
        if !self.is_ready().await {
            return None;
        }
        let limit = Duration::from_millis(ms.max(120_000) as u64);
        let args = [track.as_ref(), "--with-embeddings".as_ref()];
        let output = self.run(&args, limit).await?;
        Some(Voices {
            turns: parse(&output)?,
            vectors: vectors(&output),
        })
    }

    /// Where somebody speaks in a track (`vad.ts`). `None`: nobody knows.
    pub async fn speech(&self, track: &Path, ms: i64) -> Option<Vec<Speech>> {
        if !self.models.join("silero-vad").exists() {
            return None;
        }
        let limit = Duration::from_millis((ms / 2).max(60_000) as u64);
        let output = self.run(&["--vad".as_ref(), track.as_ref()], limit).await?;
        speech(&output)
    }
}

/// The answer of the voice detection. One bad time makes all of it unusable, and then each piece goes
/// out as a whole.
pub fn speech(output: &str) -> Option<Vec<Speech>> {
    let all: Vec<Value> = serde_json::from_str(output).ok()?;
    let span = |s: &Value| {
        Some(Speech {
            start_ms: s["startMs"].as_f64()?,
            end_ms: s["endMs"].as_f64()?,
        })
    };
    let all: Option<Vec<Speech>> = all.iter().map(span).collect();
    let mut all = all?;
    all.retain(|s| s.end_ms > s.start_ms);
    all.sort_by(|a, b| order(a.start_ms, b.start_ms));
    Some(all)
}
