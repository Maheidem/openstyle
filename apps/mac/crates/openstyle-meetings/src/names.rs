//! Names of speakers (`speaker-labels.ts`, `speaker-names.ts`).

use crate::merge::{Merged, Speaker};
use openstyle_providers::{js, re};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

/// Names of a role and not of a person, in English and Portuguese.
const ROLES: &str = "candidate candidato candidata interviewer entrevistador entrevistadora speaker falante host anfitriao anfitrião guest convidado convidada client cliente participant participante moderator moderador presenter apresentador unknown desconhecido them me eu user usuario usuário assistant assistente narrator narrador recruiter recrutador person pessoa";

pub fn normalize(name: &str) -> String {
    let name: String = name.nfkc().collect();
    js::words(&name.to_lowercase()).join(" ")
}

/// "Candidate" or "Speaker 1": several persons have it, so it never becomes a voice that the app
/// looks for in other meetings.
pub fn is_role(name: &str) -> bool {
    let name = normalize(name);
    let numbered = re!(
        r"^(them|speaker|person|guest|participant|candidate|candidato|falante)\s*#?\d+$",
        "i"
    );
    name.is_empty() || ROLES.split(' ').any(|r| r == name) || numbered.test(&name)
}

/// What the person said about one voice of a meeting: a row of `meeting_speakers`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Known {
    pub speaker_label: String,
    pub display_name: Option<String>,
    /// This voice is the same person as another one. That one never points to a third.
    pub merged_into: Option<String>,
}

/// Gives each text of the others the voice that it belongs to, and the name that the person confirmed.
/// A voice without a row has no name yet.
pub fn resolve(segments: &mut [Merged], known: &[Known]) {
    // Of two rows for one voice the last, as in a `Map`.
    let row = |label: &str| known.iter().rev().find(|k| k.speaker_label == label);
    for m in segments.iter_mut().filter(|m| m.speaker == Speaker::Them) {
        let Some(label) = m.segment.speaker_label.as_mut().filter(|l| !l.is_empty()) else {
            continue;
        };
        if let Some(other) = row(label).and_then(|k| k.merged_into.clone()) {
            *label = other;
        }
        let name = row(label).and_then(|k| k.display_name.clone());
        if let Some(name) = name.filter(|n| !n.is_empty()) {
            m.speaker_name = Some(name);
        }
    }
}
