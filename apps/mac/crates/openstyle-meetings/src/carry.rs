//! Keeps the names of the voices when a meeting is transcribed again (`speaker-carry.ts`). The voice "2"
//! of the new run can be another person than the old "2", so a name moves only when nearly all of the
//! time of both voices is the same.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const SHARE: f64 = 0.8;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Said {
    pub start_ms: i64,
    pub end_ms: i64,
    pub label: String,
}

/// A row of `meeting_speakers`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub speaker_label: String,
    pub display_name: Option<String>,
    pub suggested_name: Option<String>,
    pub suggested_evidence: Option<String>,
    pub suggested_kind: Option<String>,
    pub merged_into: Option<String>,
    pub confirmed_at: Option<i64>,
    pub updated_at: i64,
}

/// The old label of each new one that is the same voice.
pub fn same(old: &[Said], new: &[Said]) -> BTreeMap<String, String> {
    let mut shared: BTreeMap<&str, BTreeMap<&str, i64>> = BTreeMap::new();
    let mut of_old: BTreeMap<&str, i64> = BTreeMap::new();
    for n in new {
        for o in old {
            let ms = n.end_ms.min(o.end_ms) - n.start_ms.max(o.start_ms);
            if ms > 0 {
                *shared
                    .entry(&n.label)
                    .or_default()
                    .entry(&o.label)
                    .or_default() += ms;
                *of_old.entry(&o.label).or_default() += ms;
            }
        }
    }
    let clear = shared.into_iter().filter_map(|(new, row)| {
        let all: i64 = row.values().sum();
        // Two equal ones have at most a half each, so no name moves.
        let (old, ms) = row.into_iter().max_by_key(|(_, ms)| *ms)?;
        let enough = |all: i64| ms as f64 >= SHARE * all as f64;
        (enough(all) && enough(of_old[old])).then(|| (new.to_owned(), old.to_owned()))
    });
    clear.collect()
}

/// The rows for the new labels, and the confirmed names that have no place any more.
pub fn carry(rows: &[Row], same: &BTreeMap<String, String>) -> (Vec<Row>, Vec<String>) {
    let new = |old: &str| same.iter().find(|(_, o)| *o == old).map(|(n, _)| n.clone());
    let (mut kept, mut lost): (Vec<Row>, Vec<String>) = (vec![], vec![]);
    for row in rows {
        match new(&row.speaker_label) {
            Some(speaker_label) => kept.push(Row {
                speaker_label,
                merged_into: row.merged_into.as_deref().and_then(new),
                ..row.clone()
            }),
            None => lost.extend(row.display_name.clone().filter(|n| !n.is_empty())),
        }
    }
    lost.sort();
    lost.dedup();
    lost.retain(|name| kept.iter().all(|r| r.display_name.as_ref() != Some(name)));
    (kept, lost)
}
