//! Cuts a transcript into pieces that fit into one call (`chunking.ts`). A text is never cut.

use crate::merge::Speaker;
use openstyle_providers::js;
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// One text of the transcript, as the model sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub id: String,
    /// "Me", "Them 2", or a name.
    pub display_label: String,
    pub text: String,
}

impl Line {
    /// `[id] label: text`. The model names a text by its id.
    pub fn shown(&self) -> String {
        format!("[{}] {}: {}", self.id, self.display_label, self.text)
    }

    pub fn tokens(&self) -> usize {
        tokens(&self.shown()) + 1
    }
}

/// A text of the meeting, with all that the workflow knows about it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Text {
    #[serde(flatten)]
    pub line: Line,
    pub speaker: Speaker,
    pub start_ms: i64,
    /// The number of the voice. `None`: the person, or nobody knows it.
    pub speaker_label: Option<String>,
    pub enhanced_text: Option<String>,
    /// The name that the person confirmed.
    pub speaker_name: Option<String>,
}

/// About four letters for each token.
pub fn tokens(text: &str) -> usize {
    js::len(text).div_ceil(4)
}

/// As many as fit, and always at least one.
fn fitting(sizes: &[usize], budget: usize) -> Vec<Range<usize>> {
    let (mut out, mut start, mut used) = (vec![], 0, 0);
    for (i, size) in sizes.iter().enumerate() {
        if i > start && used + size > budget {
            out.push(start..i);
            (start, used) = (i, 0);
        }
        used += size;
    }
    if start < sizes.len() {
        out.push(start..sizes.len());
    }
    out
}

/// Each text is in exactly one piece.
pub fn pieces(lines: &[Line], budget: usize) -> Vec<Range<usize>> {
    fitting(&lines.iter().map(Line::tokens).collect::<Vec<_>>(), budget)
}

/// How much of the piece before comes again at the start of the next one.
pub fn overlap(budget: usize) -> usize {
    (budget / 10).min(400)
}

/// The texts of each piece, and in front of them the last ones of the piece before.
pub fn with_overlap(lines: &[String], budget: usize) -> Vec<String> {
    let sizes: Vec<usize> = lines.iter().map(|l| tokens(l) + 1).collect();
    let piece = |fresh: Range<usize>| {
        let mut left = overlap(budget);
        let again = sizes[..fresh.start].iter().rev().take_while(|size| {
            let fits = **size <= left;
            left = left.saturating_sub(**size);
            fits
        });
        lines[fresh.start - again.count()..fresh.end].join("\n")
    };
    fitting(&sizes, budget).into_iter().map(piece).collect()
}
