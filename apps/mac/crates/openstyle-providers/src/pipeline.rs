//! The staged cleanup of one dictation (`dictation/pipeline.ts`): code stages around one short
//! model call for each part. A stage never fails: on a fault, its input goes on.

use crate::{
    js::trim,
    prompts::{self, Prompt, Tone},
    stages::{self, contact, guard, layout, numbers, structure},
};
use std::future::Future;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intensity {
    Low,
    Medium,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Cleanup,
    Polish,
    Tone,
}

pub type Build<'a> = &'a (dyn Fn(&str) -> Prompt + Sync);

pub trait Llm: Sync {
    /// `None`: the call failed or gave nothing to use.
    fn call(
        &self,
        stage: Stage,
        text: &str,
        build: Build,
    ) -> impl Future<Output = Option<String>> + Send;
}

pub struct Input<'a> {
    /// After `text::sanitize_transcript`.
    pub raw: &'a str,
    pub intensity: Intensity,
    pub tone: Option<&'a Tone>,
    pub languages: &'a [String],
}

async fn ask(llm: Option<&impl Llm>, stage: Stage, text: &str, build: Build<'_>) -> Option<String> {
    let answer = llm?.call(stage, text, build).await?;
    Some(trim(&answer).to_owned()).filter(|a| !a.is_empty())
}

/// Without a model, each model stage gives its input.
pub async fn run(input: Input<'_>, llm: Option<&impl Llm>) -> String {
    let (lang, languages) = stages::language_of(input.raw, input.languages);
    let clean = async |span: &str| -> String {
        let text = numbers::spoken_numbers(&contact::contact_info(span), lang);
        if trim(&text).is_empty() {
            return String::new();
        }
        let cleaned = match input.intensity {
            Intensity::Low => None,
            _ => {
                let build = |t: &str| prompts::cleanup(t, &languages);
                ask(llm, Stage::Cleanup, &text, &build).await
            }
        };
        cleaned.unwrap_or_else(|| layout::light_format(&text, lang))
    };

    let (parts, separators) = structure::split_line_commands(input.raw, lang);
    let mut cleaned = vec![];
    for part in parts {
        cleaned.push(if trim(part).is_empty() {
            String::new()
        } else if let Some(list) = structure::split_counted_list(part, lang) {
            let lead_in = clean(&list.lead_in).await;
            let mut items = vec![];
            for item in &list.items {
                items.push(clean(item).await);
            }
            structure::format_counted_list(&lead_in, &items)
        } else {
            clean(part).await
        });
    }
    let mut text = structure::join_parts(&cleaned, &separators);

    let polish = |t: &str| prompts::polish(t, &languages);
    let tone = |t: &str| {
        input
            .tone
            .map_or_else(|| polish(t), |tone| prompts::tone(t, &languages, tone))
    };
    let steps: [(bool, Stage, Build); 2] = [
        (input.intensity == Intensity::High, Stage::Polish, &polish),
        (input.tone.is_some(), Stage::Tone, &tone),
    ];
    for (on, stage, build) in steps {
        if on
            && !text.is_empty()
            && let Some(answer) = ask(llm, stage, &text, build).await
            && guard::lost(&text, &answer, lang).is_empty()
        {
            text = answer;
        }
    }
    // A model can write a digit as a word again.
    text = numbers::spoken_numbers(&text, lang);
    if input.intensity == Intensity::High {
        text = layout::list_markers(&text, input.raw, lang);
    }
    layout::fragments(layout::contact_end(&text), input.raw)
}
