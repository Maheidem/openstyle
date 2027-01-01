//! What one run has done so far (`workflow/{state,types}.ts`). It is also the save point of the run.

use super::{
    correct::{Dropped, Fix},
    pieces::Text,
    route::Failure,
    speakers::{Proposal, Shown, Suggestion, Verdict},
    summary::Summary,
};
use openstyle_providers::profile::Profile;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fmt::Write, ops::Range};

/// Another number means: the rules or this file changed, and a run that an older version began starts
/// again. The Electron app counts from 1 in the same column, so its numbers stay far away.
pub const VERSION: u32 = 1_001;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Ok,
    /// Some parts failed.
    Partial,
    Failed,
    #[default]
    Skipped,
    Cancelled,
}

impl Status {
    /// As the record of a step stores it.
    pub fn stored(self) -> &'static str {
        match self {
            Self::Ok => "succeeded",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Cancelled => "cancelled",
        }
    }

    /// Of several parts together.
    pub fn of(all: &[Self]) -> Self {
        let any = |wanted: &[Self]| all.iter().any(|s| wanted.contains(s));
        match () {
            () if any(&[Self::Failed, Self::Partial]) && any(&[Self::Ok, Self::Partial]) => {
                Self::Partial
            }
            () if any(&[Self::Failed]) => Self::Failed,
            () if any(&[Self::Cancelled]) => Self::Cancelled,
            () if all.is_empty() || any(&[Self::Skipped]) => Self::Skipped,
            () => Self::Ok,
        }
    }

    fn is_good(self) -> bool {
        matches!(self, Self::Ok | Self::Skipped)
    }
}

/// What the run read of the meeting at its start. Later changes do not count.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Prepared {
    pub language: Option<String>,
    pub title: Option<String>,
    /// What the person wrote about the meeting.
    pub context: Option<String>,
    /// Also with its folder.
    pub with_folder: Option<String>,
    pub terms: Vec<String>,
    /// Its folder at that time. What the run knows about it stays in this folder.
    #[serde(default)]
    pub folder: Option<String>,
    /// Of earlier meetings in the folder.
    #[serde(default)]
    pub memory: Option<crate::memory::Memory>,
    pub guests: Vec<String>,
    pub owner: Option<String>,
    pub regulars: Vec<String>,
    pub texts: Vec<Text>,
    pub pieces: Vec<Range<usize>>,
    /// The voices, and those without a name.
    pub voices: Vec<String>,
    pub open: Vec<String>,
    /// Of the person, for the summary.
    pub instructions: String,
    /// The most tokens of the transcript in one question.
    pub budget: usize,
}

/// The models that the run began with. It keeps them, also after the person chose others.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Models {
    /// The corrections, the names and the tags.
    pub enhance: Profile,
    /// The summary and the title.
    pub summarize: Profile,
}

/// The corrections of one answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unit {
    pub key: String,
    /// The texts of its question.
    pub ids: Vec<String>,
    pub status: Status,
    pub fixes: Vec<Fix>,
    pub dropped: Vec<Dropped>,
    pub failure: Option<Failure>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub status: Status,
    pub units: Vec<Unit>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Voices {
    pub status: Status,
    pub proposals: Vec<Proposal>,
    pub shown: Vec<Shown>,
    pub failure: Option<Failure>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Checked {
    pub status: Status,
    pub verdicts: Vec<Verdict>,
    pub suggestions: Vec<Suggestion>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Told {
    pub status: Status,
    pub summary: Option<Summary>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cost: Option<f64>,
    /// The rows of its calls.
    pub calls: Vec<Option<i64>>,
    /// A part of it comes from an answer that the limit cut.
    pub partial: bool,
    pub failure: Option<Failure>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// Something of this run is in the database.
    pub wrote: bool,
    pub corrected: usize,
    /// Answers that did not count. One that changes nothing is not in this number.
    pub dropped: usize,
    pub suggested: usize,
    pub failures: Vec<Failure>,
    /// The person deleted the meeting in the meantime.
    pub gone: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// False: only the summary.
    pub enhance: bool,
    pub prepared: Option<Prepared>,
    pub models: Option<Models>,
    /// By their place. A piece that is not here was not asked yet.
    pub pieces: BTreeMap<usize, Piece>,
    pub voices: Option<Voices>,
    pub checked: Option<Checked>,
    pub told: Option<Told>,
    pub saved: Option<Saved>,
    /// The step for the tags is over.
    pub tagged: bool,
}

/// How a run ended, as the database stores it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Succeeded,
    /// Some results are there.
    Partial,
    Failed,
    Cancelled,
    /// The meeting is gone, and its record with it.
    Gone,
}

impl End {
    pub fn stored(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Gone => "meeting_deleted",
        }
    }
}

impl State {
    /// Its parts fit together. A save point that somebody changed or that is damaged can hold anything.
    pub fn is_sound(&self) -> bool {
        let Some(p) = &self.prepared else {
            return self.pieces.is_empty();
        };
        let fits = |r: &Range<usize>| r.start < r.end && r.end <= p.texts.len();
        self.models.is_some()
            && !p.texts.is_empty()
            && p.pieces.iter().all(fits)
            && self.pieces.keys().all(|i| *i < p.pieces.len())
    }

    pub fn kind(&self) -> &'static str {
        if self.enhance { "enhance" } else { "summarize" }
    }

    /// The tags and the title do not count: a run without them is complete.
    pub fn end(&self, cancelled: bool) -> End {
        let saved = self.saved.as_ref();
        if saved.is_some_and(|s| s.gone) {
            return End::Gone;
        }
        if cancelled {
            return End::Cancelled;
        }
        let mut steps = vec![];
        if self.enhance {
            let pieces: Vec<Status> = self.pieces.values().map(|p| p.status).collect();
            steps.push(Status::of(&pieces));
            steps.push(self.voices.as_ref().map(|v| v.status).unwrap_or_default());
            steps.push(self.checked.as_ref().map(|c| c.status).unwrap_or_default());
        }
        steps.push(self.told.as_ref().map(|t| t.status).unwrap_or_default());
        let clean = saved.is_some_and(|s| s.failures.is_empty());
        match () {
            () if clean && steps.iter().all(|s| s.is_good()) => End::Succeeded,
            () if saved.is_some_and(|s| s.wrote) => End::Partial,
            () => End::Failed,
        }
    }

    /// The record of an Enhance run shows these numbers.
    pub fn counts(&self) -> Option<Value> {
        let mut all = serde_json::Map::new();
        if let Some(saved) = self.saved.as_ref().filter(|_| self.enhance) {
            all.insert("correctedCount".into(), json!(saved.corrected));
            all.insert("droppedCount".into(), json!(saved.dropped));
            all.insert("suggestionCount".into(), json!(saved.suggested));
        }
        // Only the ids: no text of another meeting stays in the record.
        if let Some(m) = self.prepared.as_ref().and_then(|p| p.memory.as_ref()) {
            let ids = json!({"modelId": m.model_id, "meetingIds": m.meeting_ids, "chunkIds": m.chunk_ids});
            all.insert("retrieval".into(), ids);
        }
        (!all.is_empty()).then_some(Value::Object(all))
    }
}

/// One text for the fingerprint.
pub struct Read<'t> {
    pub id: &'t str,
    pub text: &'t str,
    pub label: Option<&'t str>,
    pub enhanced: Option<&'t str>,
    pub name: Option<&'t str>,
}

/// What a run reads of the transcript.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reads {
    /// Enhance with its summary. It makes its own corrections, so the older ones do not count.
    Chain,
    Summarize,
    /// Enhance alone, as older versions of the Electron app did it.
    Enhance,
}

/// Another transcript gives another fingerprint. Then an interrupted run does not go on.
pub fn fingerprint(texts: &[Read], reads: Reads) -> String {
    let one = |t: &Read| match reads {
        Reads::Chain => json!([t.id, t.text, t.label, t.name]),
        Reads::Summarize => json!([t.id, t.text, t.label, t.enhanced, t.name]),
        Reads::Enhance => json!([t.id, t.text, t.label]),
    };
    let variant = match reads {
        Reads::Chain => "chain",
        Reads::Summarize => "summarize",
        Reads::Enhance => "enhance",
    };
    let texts: Vec<Value> = texts.iter().map(one).collect();
    let digest = Sha256::digest(json!([variant, texts]).to_string());
    digest.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}
