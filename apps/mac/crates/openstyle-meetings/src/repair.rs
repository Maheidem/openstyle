//! Finds a track of the Mac that was recorded with a wrong sample rate and plays too fast
//! (`track-repair.ts`). This part only reads `sync.json`.

use crate::segmenter::order;
use serde::Serialize;
use serde_json::{Map, Value};

/// The common ones first: 16000/48000 and 8000/24000 are the same factor.
const RATES: [u32; 11] = [
    48000, 44100, 16000, 24000, 32000, 96000, 88200, 22050, 12000, 11025, 8000,
];
const TOLERANCE: f64 = 1e-3;
const SHORTEST_INTERVAL_MS: f64 = 10_000.0;
const INTERVAL_TOLERANCE: f64 = 0.02;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mismatch {
    /// The rate that the recorder assumed.
    pub from_rate: u32,
    /// The real one.
    pub to_rate: u32,
}

/// Samples of the Mac for each sample of the microphone, when that is not nearly 1 and the tracks
/// have at least 30 seconds.
pub fn ratio_warning(mic: &Value, system: &Value, rate: &Value) -> Option<f64> {
    let some = |v: &Value| v.as_f64().filter(|n| *n > 0.0);
    let (mic, system, rate) = (some(mic)?, some(system)?, some(rate)?);
    let ratio = system / mic;
    (mic.max(system) >= 30.0 * rate && !(0.95..=1.05).contains(&ratio)).then_some(ratio)
}

pub fn match_mismatch(ratio: f64) -> Option<Mismatch> {
    if !ratio.is_finite() || ratio <= 0.0 {
        return None;
    }
    let mut best: Option<(Mismatch, f64, usize)> = None;
    for (i, from_rate) in RATES.into_iter().enumerate() {
        for (j, to_rate) in RATES.into_iter().enumerate() {
            let factor = f64::from(to_rate) / f64::from(from_rate);
            let error = (ratio - factor).abs() / factor;
            if i == j || error > TOLERANCE {
                continue;
            }
            if best.is_none_or(|(_, e, rank)| error < e || (error == e && i + j < rank)) {
                best = Some((Mismatch { from_rate, to_rate }, error, i + j));
            }
        }
    }
    best.map(|(found, ..)| found)
}

/// Each long interval has the same factor. Else the recording has more than one rate.
fn is_uniform(markers: &Value, rate: f64, factor: f64) -> bool {
    let point = |m: &Value| Some((m["wallclockMs"].as_f64()?, m["totalSamples"].as_f64()?));
    let markers = markers.as_array().into_iter().flatten();
    let mut points: Vec<(f64, f64)> = markers.filter_map(point).collect();
    points.sort_by(|a, b| order(a.0, b.0));
    let intervals = points
        .windows(2)
        .map(|p| (p[1].0 - p[0].0, p[1].1 - p[0].1));
    let mut long = intervals
        .filter(|(ms, _)| *ms >= SHORTEST_INTERVAL_MS)
        .peekable();
    long.peek().is_some()
        && long.all(|(ms, samples)| {
            (samples / (ms / 1000.0 * rate) - factor).abs() <= INTERVAL_TOLERANCE * factor
        })
}

/// The repair that `sync.json` calls for. `None`: the track is good, already repaired, or its fault
/// is another one.
pub fn plan(journal: &Map<String, Value>) -> Option<Mismatch> {
    let get = |key: &str| journal.get(key).unwrap_or(&Value::Null);
    if journal.contains_key("repair") || get("sharedClock") != &Value::Bool(true) {
        return None;
    }
    // After a pause the markers count from zero again.
    let epochs = get("epochs").as_array().into_iter().flatten();
    let mut reasons = epochs.map(|e| &e["reason"]);
    if reasons.any(|r| r == "fallback" || r == "pause") {
        return None;
    }
    let ratio = ratio_warning(get("micSamples"), get("systemSamples"), get("sampleRate"))?;
    let found = match_mismatch(ratio)?;
    let factor = f64::from(found.to_rate) / f64::from(found.from_rate);
    let rate = get("sampleRate").as_f64()?;
    is_uniform(get("syncMarkers"), rate, factor).then_some(found)
}

/// For a person: samples that do not fit, or the wrong rate and if the track is repaired.
pub fn state(journal: &Map<String, Value>) -> (Option<f64>, Option<(Mismatch, bool)>) {
    let rate = |key: &str| {
        let rate = journal.get("repair")?[key].as_u64()?;
        u32::try_from(rate).ok().filter(|r| *r > 0)
    };
    if let (Some(from_rate), Some(to_rate)) = (rate("fromRate"), rate("toRate")) {
        return (None, Some((Mismatch { from_rate, to_rate }, true)));
    }
    if let Some(found) = plan(journal).filter(|_| !journal.contains_key("repairError")) {
        return (None, Some((found, false)));
    }
    let part = |key: &str| journal.get(key).unwrap_or(&Value::Null);
    let [mic, system, rate] = ["micSamples", "systemSamples", "sampleRate"].map(part);
    (ratio_warning(mic, system, rate), None)
}
