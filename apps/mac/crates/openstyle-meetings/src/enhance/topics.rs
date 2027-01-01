//! The tags and the title that the model suggests (`nodes/suggest-tags.ts`, `meeting-title.ts`).

use super::pieces::tokens;
use openstyle_providers::{js, re};

pub const MOST_TAGS: usize = 5;
const LONGEST_TAG: usize = 40;
pub const LONGEST_TITLE: usize = 80;
/// For the prompt.
pub const WORDS_OF_A_TITLE: usize = 8;
const LONGEST_OVERVIEW: usize = 1500;

/// Lines from the whole meeting, as many as fit, at equal distances.
pub fn sample(lines: &[String], budget: usize) -> Vec<String> {
    let costs: Vec<usize> = lines.iter().map(|l| tokens(l) + 1).collect();
    let total: usize = costs.iter().sum();
    if total <= budget {
        return lines.to_vec();
    }
    let share = budget as f64 / total as f64;
    let (mut out, mut used, mut credit) = (vec![], 0, 0.0);
    for (line, cost) in lines.iter().zip(costs) {
        credit += cost as f64 * share;
        if credit >= cost as f64 && used + cost <= budget {
            out.push(line.clone());
            used += cost;
            credit -= cost as f64;
        }
    }
    out
}

/// The tags to store. A small model writes "machine_learning".
pub fn tags(answer: &[String]) -> Vec<String> {
    let mut all: Vec<String> = vec![];
    for tag in answer {
        let tag = js::words(&tag.replace('_', " ")).join(" ").to_lowercase();
        if (1..=LONGEST_TAG).contains(&js::len(&tag)) && !all.contains(&tag) {
            all.push(tag);
        }
    }
    all.truncate(MOST_TAGS);
    all
}

/// The title to store: one line without quotes and without a point at its end. Empty when nothing is left.
pub fn title(answer: &str) -> String {
    let line = js::words(answer).join(" ");
    let mut title = re!(r"^title\s*:\s*", "i").remove_first(&line);
    for _ in 0..2 {
        title = re!(r#"^["'“”‘’«»`*]+|["'“”‘’«»`*]+$"#, "").remove_all(&title);
        title = re!(r"[.。]+$", "u").remove_first(&title);
        title = js::trim(&title).into();
    }
    if js::len(&title) <= LONGEST_TITLE {
        return title;
    }
    let head = js::first(&title, LONGEST_TITLE);
    // At the end of a word, when that is not too short.
    let word = head.rfind(' ').map(|at| &head[..at]);
    let word = word.filter(|w| js::len(w) > LONGEST_TITLE / 2);
    js::trim(word.unwrap_or(head)).into()
}

/// The overview for the prompt of the title.
pub fn overview(text: &str) -> String {
    js::first(&js::words(text).join(" "), LONGEST_OVERVIEW).into()
}

/// The same from a stored summary. An old one has only its text.
pub fn overview_of(json: Option<&str>, markdown: Option<&str>) -> String {
    let json: Option<serde_json::Value> = json.and_then(|j| serde_json::from_str(j).ok());
    let own = json.as_ref().and_then(|j| j["overview"].as_str());
    if let Some(own) = own.filter(|o| !js::trim(o).is_empty()) {
        return overview(own);
    }
    let line = |l: &str| {
        let line = re!(r"^\s*(#+|[-*+]|\d+[.)])\s+", "").remove_first(l);
        let line = re!(r"[*_`]", "").remove_all(&line);
        js::trim(&line).to_owned()
    };
    let lines = markdown.unwrap_or_default().split('\n').map(line);
    let lines: Vec<String> = lines.filter(|l| !l.is_empty()).collect();
    overview(&lines.join(" "))
}

/// Only a title that no person and no calendar gave. An old row without a source can be of the person.
pub fn may_title(source: Option<&str>) -> bool {
    matches!(source, Some("default" | "file"))
}
