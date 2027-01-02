//! How much a model of this size reads and writes in one question (`profile.ts`).

use openstyle_providers::re;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub cls: &'static str,
    /// The steps with tools. 1: the model gets no tools, and answers from what the app found.
    pub max_steps: usize,
    /// All budgets are tokens.
    pub static_transcript_budget: usize,
    pub static_folder_budget: usize,
    pub dynamic_budget: usize,
    /// The places that the search gives.
    pub retrieve_k: usize,
    pub history_turns: usize,
    pub history_budget: usize,
    pub max_output_tokens: usize,
}

impl Profile {
    pub fn uses_tools(&self) -> bool {
        self.max_steps > 1
    }
}

const SMALL: Profile = Profile {
    cls: "small-local",
    max_steps: 1,
    static_transcript_budget: 10_000,
    static_folder_budget: 4_500,
    dynamic_budget: 4_500,
    retrieve_k: 10,
    history_turns: 6,
    history_budget: 3_000,
    max_output_tokens: 1_536,
};

const LARGE: Profile = Profile {
    cls: "large-local",
    max_steps: 5,
    static_transcript_budget: 16_000,
    static_folder_budget: 6_000,
    dynamic_budget: 8_000,
    retrieve_k: 12,
    history_turns: 10,
    history_budget: 4_500,
    max_output_tokens: 2_500,
};

const CLOUD: Profile = Profile {
    cls: "cloud",
    max_steps: 6,
    static_transcript_budget: 24_000,
    static_folder_budget: 8_000,
    dynamic_budget: 12_000,
    retrieve_k: 14,
    history_turns: 12,
    history_budget: 6_000,
    max_output_tokens: 4_096,
};

/// The tokens of the prompt around the sources.
const PROMPT: usize = 1_200;

/// `window`: the tokens that the model can hold. A small one makes all parts smaller.
pub fn profile(model: &str, is_local: bool, window: Option<usize>) -> Profile {
    let is_large = || re!(r"(?:^|[^\d])(?:26|27|31|32|35|70)b", "i").test(model);
    let base = match is_local {
        false => CLOUD,
        true if is_large() => LARGE,
        true => SMALL,
    };
    let Some(window) = window else {
        return base;
    };
    let most = base.max_output_tokens.min((window / 4).max(512));
    let room = window.saturating_sub(most + PROMPT).max(1_500);
    let wanted = base.static_transcript_budget + base.dynamic_budget + base.history_budget;
    if wanted <= room {
        return Profile {
            max_output_tokens: most,
            ..base
        };
    }
    let ratio = room as f64 / wanted as f64;
    let part = |budget: usize, least: usize| ((budget as f64 * ratio).floor() as usize).max(least);
    Profile {
        max_output_tokens: most,
        static_transcript_budget: part(base.static_transcript_budget, 800),
        static_folder_budget: part(base.static_folder_budget, 600),
        dynamic_budget: part(base.dynamic_budget, 600),
        history_budget: part(base.history_budget, 400),
        ..base
    }
}
