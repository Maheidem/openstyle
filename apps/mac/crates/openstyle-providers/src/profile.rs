//! How one model is asked: its limits, how it keeps to a format, and how its thinking goes off or stays
//! small (`llm/model-profiles.ts`). It holds no key, so a run can store it.

use crate::{data::DATA, re, sampling::Task};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How the model is told the format. Each provider has a ladder of them: after a refusal comes the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    JsonSchemaStrict,
    JsonSchema,
    /// The format is the input of a tool that the model must call.
    JsonTool,
    JsonObject,
    PromptOnly,
}

impl Mode {
    /// The format is only in the prompt.
    pub fn is_weak(self) -> bool {
        matches!(self, Self::JsonObject | Self::PromptOnly)
    }

    pub(crate) fn ladder(provider: &str) -> &'static [Self] {
        use Mode::*;
        match provider {
            "groq" | "openai" | "openrouter" | "vercel" => {
                &[JsonSchemaStrict, JsonObject, PromptOnly]
            }
            "anthropic" => &[JsonSchema, JsonTool, PromptOnly],
            "google" | "mistral" => &[JsonSchema, JsonObject, PromptOnly],
            "server" | "local-mlx-llm" => &[JsonSchemaStrict, PromptOnly],
            _ => &[PromptOnly],
        }
    }

    /// `None`: there is nothing below it.
    pub fn lower(self, provider: &str) -> Option<Self> {
        let ladder = Self::ladder(provider);
        let at = ladder.iter().position(|m| *m == self)?;
        ladder.get(at + 1).copied()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thinking {
    pub on: bool,
    /// In tokens. 0 when it is off.
    pub budget: u32,
    /// The thoughts use the limit of the answer.
    pub counts: bool,
    /// For models that take a word and not a number.
    pub level: Option<String>,
    /// Off, also when the person chose it: the thoughts used all of the room.
    pub force: bool,
    /// The word that switches it off at OpenAI. `None`: nothing is sent.
    pub off: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub task: Task,
    pub provider: String,
    /// The name in the app.
    pub model: String,
    /// The most tokens of a request with its answer, and of the answer. `None`: not known.
    pub window: Option<u32>,
    pub most: Option<u32>,
    pub mode: Mode,
    pub thinking: Thinking,
    /// For the record. They hold no text of the person.
    pub warnings: Vec<String>,
}

/// What models.dev says about the models.
pub enum Registry<'a> {
    /// A local model is not in it.
    NotAsked,
    Failed,
    Is(&'a Value),
}

/// The entry of one model.
#[derive(Default)]
struct Facts {
    structured: Option<bool>,
    thinks: Option<bool>,
    window: Option<u32>,
    most: Option<u32>,
    efforts: Vec<String>,
}

pub(crate) fn short<'a>(provider: &str, id: &'a str) -> &'a str {
    let own = id
        .strip_prefix(provider)
        .and_then(|id| id.strip_prefix('/'));
    own.unwrap_or(id)
}

fn facts(registry: &Registry, provider: &str, id: &str) -> Facts {
    let Registry::Is(all) = registry else {
        return Facts::default();
    };
    let models = &all[provider]["models"];
    let entry = models.get(id).filter(|e| !e.is_null());
    let Some(entry) = entry.or_else(|| models.get(short(provider, id))) else {
        return Facts::default();
    };
    let count = |name: &str| {
        let n = entry["limit"][name].as_f64().filter(|n| *n > 0.0);
        n.map(|n| n as u32)
    };
    let words = |list: &Value| -> Option<Vec<String>> {
        let list = list.as_array()?.iter();
        list.map(|v| v.as_str().map(Into::into)).collect()
    };
    let options = &entry["reasoning_options"];
    let places = [
        options,
        &options["efforts"],
        &options["effort"],
        &options["levels"],
    ];
    Facts {
        structured: entry["structured_output"].as_bool(),
        thinks: entry["reasoning"].as_bool(),
        window: count("context"),
        most: count("output"),
        efforts: places.into_iter().find_map(words).unwrap_or_default(),
    }
}

/// Claude 4.7 and newer decide themselves how long they think. Older ones take a number.
pub(crate) fn adapts(short: &str) -> bool {
    let re = re!(
        r"^claude-(?:opus|sonnet|haiku|fable)-(\d+)(?:[-.](\d+))?",
        ""
    );
    let Some(m) = re.find(short) else {
        return false;
    };
    let part = |i| {
        m.group(i)
            .and_then(|r| short[r].parse().ok())
            .unwrap_or(0u64)
    };
    part(1) > 4 || part(1) == 4 && part(2) >= 7
}

/// Gemini 3 and 4 take a word.
pub(crate) fn has_levels(short: &str) -> bool {
    short.starts_with("gemini-3") || short.starts_with("gemini-4")
}

/// Groq models with a switch for the thoughts, and the word that makes them smallest.
pub(crate) fn groq_effort(short: &str) -> Option<&'static str> {
    match short {
        "qwen/qwen3-32b" | "qwen/qwen3.8-27b" => Some("none"),
        "openai/gpt-oss-20b" | "openai/gpt-oss-120b" => Some("low"),
        _ => None,
    }
}

fn first_mode(provider: &str, short: &str, structured: Option<bool>) -> Mode {
    const STRICT_AT_GROQ: [&str; 5] = [
        "openai/gpt-oss-20b",
        "openai/gpt-oss-120b",
        "openai/gpt-oss-safeguard-20b",
        "qwen/qwen3.8-27b",
        "meta-models/muse-spark-open",
    ];
    let no = structured == Some(false);
    let claude = || re!(r"^claude-(?:opus|sonnet|haiku|fable)-[4-9]", "").test(short);
    let ladder = Mode::ladder(provider);
    let first = match provider {
        "groq" => STRICT_AT_GROQ.contains(&short) && !no,
        "anthropic" => claude() && !no,
        // models.dev does not know them.
        "server" | "local-mlx-llm" => true,
        _ => !no,
    };
    ladder[usize::from(!first).min(ladder.len() - 1)]
}

impl Profile {
    /// `think`: the tokens for the thoughts of a step that may think.
    pub fn new(
        task: Task,
        provider: &str,
        id: &str,
        think: Option<u32>,
        registry: &Registry,
    ) -> Self {
        let name = short(provider, id);
        let facts = facts(registry, provider, id);
        let local = DATA.llm_models.iter().find(|m| m.id == name);
        let local = local.filter(|_| provider == "local-mlx-llm");
        let (adapts, levels) = (adapts(name), has_levels(name));
        // Whether the provider has a switch, whether it is a word, and the smallest number.
        let (switch, word, least) = match provider {
            "server" | "local-mlx-llm" => (true, false, 0),
            "openai" | "openrouter" | "mistral" => (true, true, 0),
            "anthropic" if adapts => (true, true, 0),
            "anthropic" => (true, false, 1024),
            "google" => (true, levels, 0),
            "groq" => (groq_effort(name).is_some(), true, 0),
            _ => (false, false, 0),
        };
        let budget = think.filter(|_| switch);
        let level = |tokens| match tokens {
            0..=1024 => "low",
            1025..=4096 => "medium",
            _ => "high",
        };
        let off = || {
            let efforts = &facts.efforts;
            if facts.thinks == Some(false) {
                return None;
            }
            if efforts.iter().any(|e| e == "none") {
                return Some("none".into());
            }
            const ORDER: [&str; 5] = ["none", "minimal", "low", "medium", "high"];
            let place = |e: &&String| ORDER.iter().position(|o| o == e).map_or(0, |i| i + 1);
            efforts.iter().min_by_key(place).cloned()
        };
        Self {
            task,
            provider: provider.into(),
            model: id.into(),
            window: facts.window.or(local.map(|m| m.context_tokens)),
            most: facts.most.or(local.map(|m| m.max_output_tokens)),
            mode: first_mode(provider, name, facts.structured),
            thinking: Thinking {
                on: budget.is_some(),
                budget: budget.map_or(0, |b| b.max(least)),
                counts: provider != "anthropic",
                level: budget.filter(|_| word).map(|b| level(b).into()),
                force: false,
                off: (provider == "openai").then(off).flatten(),
            },
            warnings: match registry {
                Registry::Failed => vec!["registry_unavailable".into()],
                _ => vec![],
            },
        }
    }

    /// The same model without its thoughts, whatever the person chose.
    pub fn without_thinking(&self) -> Self {
        let mut own = self.clone();
        own.thinking = Thinking {
            on: false,
            budget: 0,
            level: None,
            force: true,
            ..own.thinking
        };
        own
    }

    pub fn is_server(&self) -> bool {
        self.provider == "server"
    }

    /// A model of the person: no key at a cloud, and each value of the person goes on the wire.
    pub fn is_own(&self) -> bool {
        matches!(&*self.provider, "server" | "local-mlx-llm")
    }
}
