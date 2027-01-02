//! The sampling values of one call to a language model: the presets and links that a person makes on the Models
//! page, else the values of the app. The rules are those of the Electron app (`task-profiles.ts`,
//! `profile-links.ts`). A test runs both on the same random settings.

use crate::{data::DATA, http};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

type Object = Map<String, Value>;

/// The stored settings that count here. `None`: the row does not exist.
#[derive(Clone, Debug, Default)]
pub struct Stored {
    /// `llm_parameter_presets`
    pub presets: Option<String>,
    /// `llm_profile_links`
    pub links: Option<String>,
    /// `llm_profile_links_migrated` is `1`.
    pub migrated: bool,
    /// `llm_task_assignments`
    pub assignments: Option<String>,
    /// `cleanup_sampling`, the setting before the presets.
    pub legacy: Option<String>,
}

/// What a call is for. Each one can have its own values and its own model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Task {
    Cleanup,
    Enhance,
    Summarize,
    /// A question of the person about the meetings.
    Ask,
}

impl Task {
    fn key(self) -> &'static str {
        match self {
            Self::Cleanup => "cleanup",
            Self::Enhance => "meetingEnhance",
            Self::Summarize => "meetingSummarize",
            Self::Ask => "meetingChat",
        }
    }

    /// An answer to the person sounds more natural with a little chance in it. All other work has none.
    fn temperature(self) -> Value {
        match self {
            Self::Ask => json!(0.35),
            _ => json!(0),
        }
    }
}

/// The values of one call, and for its record where they come from.
#[derive(Clone, Debug)]
pub struct Resolved {
    pub sampling: Sampling,
    pub source: Value,
    /// Keys of the person that do not go on the wire.
    pub dropped: Vec<Value>,
    /// Keys that the person chose, and not the app.
    pub own: Vec<String>,
    /// The same for the keys inside `chat_template_kwargs`.
    pub own_template: Vec<String>,
}

/// What goes on the wire. The numbers stay as the person wrote them.
#[derive(Clone, Debug, PartialEq)]
pub struct Sampling {
    pub temperature: Value,
    pub top_p: Option<Value>,
    /// The smallest budget for the answer. The length of the text can need more.
    pub floor: Option<Value>,
    /// For a server of the person and a local model: each value as it is.
    pub verbatim: Object,
}

fn local(provider: &str) -> bool {
    matches!(provider, "server" | "local-mlx-llm")
}

fn object(text: Option<&String>) -> Object {
    match text.and_then(|t| serde_json::from_str(t).ok()) {
        Some(Value::Object(map)) => map,
        _ => Object::new(),
    }
}

/// A key of an object that may be missing, but not have another type.
fn optional<'a, T>(
    of: &'a Object,
    key: &str,
    read: impl Fn(&'a Value) -> Option<T>,
) -> Result<Option<T>, ()> {
    of.get(key).map(|v| read(v).ok_or(())).transpose()
}

fn id_text(value: &Value) -> Option<&str> {
    let length = |t: &&str| (1..=80).contains(&t.encode_utf16().count());
    value.as_str().filter(length)
}

/// How a person set the values of a model: `preset` or `custom` (or `auto`).
struct Choice {
    mode: String,
    preset: Option<String>,
    params: Option<Object>,
    /// Another model for this task.
    model: Option<(String, String)>,
}

fn choice(value: &Value) -> Option<Choice> {
    let map = value.as_object()?;
    let mode = map.get("mode")?.as_str()?;
    if !matches!(mode, "auto" | "preset" | "custom") {
        return None;
    }
    let preset = optional(map, "presetId", id_text).ok()?;
    let params = optional(map, "params", Value::as_object).ok()?;
    let other = optional(map, "modelOverride", Value::as_object).ok()?;
    let filled = |of: &Object, key: &str| {
        let text = of.get(key).and_then(Value::as_str).unwrap_or_default();
        (!text.is_empty()).then(|| text.to_owned())
    };
    let model = match other {
        Some(of) => Some((filled(of, "provider")?, filled(of, "model_id")?)),
        None => None,
    };
    let preset = preset.map(|id| match id {
        "builtin:qwen-thinking" => "builtin:model:qwen3.8:thinking".into(),
        "builtin:qwen-fast" => "builtin:model:qwen3.8:instruct".into(),
        other => other.to_owned(),
    });
    Some(Choice {
        mode: mode.into(),
        preset,
        params: params.cloned(),
        model,
    })
}

/// A leading `<provider>/` is not part of the key.
fn link_key(provider: &str, id: &str) -> String {
    let short = id.strip_prefix(&format!("{provider}/")).unwrap_or(id);
    format!("{provider}::{short}")
}

/// The word of a preset name that points to one built-in model. The first hit counts.
const HINTS: [(&str, &str); 5] = [
    ("qwen", "qwen3.8-27b-4bit"),
    ("nemotron", "nemotron-3.5-bolt-e4b-4bit"),
    ("26b", "gemma-4-26b-a4b-qat-4bit"),
    ("e4b", "gemma-4-e4b-qat-4bit"),
    ("e2b", "gemma-4-e2b-qat-4bit"),
];

impl Stored {
    /// The model that the person chose for this task alone. The caller checks that it exists.
    pub fn model(&self, task: Task) -> Option<(String, String)> {
        self.assignment(task)?.model
    }

    fn assignment(&self, task: Task) -> Option<Choice> {
        choice(object(self.assignments.as_ref()).get(task.key())?)
    }

    /// Own presets, when the whole list is valid.
    fn own_presets(&self) -> Vec<(String, Object)> {
        let map = object(self.presets.as_ref());
        let Some(list) = map.get("presets").and_then(Value::as_array) else {
            return vec![];
        };
        let read = |p: &Value| {
            let map = p.as_object()?;
            let id = map.get("id").and_then(id_text)?;
            let name = map.get("name")?.as_str()?;
            let times = ["createdAt", "updatedAt"];
            let valid = id.starts_with("user_")
                && (1..=60).contains(&name.encode_utf16().count())
                && times
                    .iter()
                    .all(|t| map.get(*t).is_some_and(Value::is_string));
            valid.then_some(())?;
            Some((id.to_owned(), map.get("params")?.as_object()?.clone()))
        };
        let all: Option<Vec<_>> = list.iter().map(read).collect();
        all.filter(|_| list.len() <= 50).unwrap_or_default()
    }

    fn params(&self, choice: Choice) -> Object {
        match (choice.mode.as_str(), choice.preset) {
            ("custom", _) => choice.params.unwrap_or_default(),
            ("preset", Some(id)) => {
                let built_in = DATA.presets.iter().find(|p| p.id == id);
                let built_in = built_in.map(|p| p.params.clone());
                let own = || {
                    let mut own = self.own_presets().into_iter();
                    own.find(|(own, _)| *own == id).map(|(_, params)| params)
                };
                built_in.or_else(own).unwrap_or_default()
            }
            _ => Object::new(), // also a preset that is gone
        }
    }

    /// The link of this model for the task. An old database has only assignments. The Electron
    /// app writes their links one time. Here the answer is the same, and nothing is written.
    fn link(&self, task: Task, provider: &str, id: &str) -> Option<Choice> {
        let key = link_key(provider, id);
        if !self.migrated
            && let Some(old) = self.assignment(task).filter(|a| a.mode != "auto")
        {
            let target = match &old.model {
                Some((provider, id)) => Some(link_key(provider, id)),
                None => self.preset_name(old.preset.as_deref()).and_then(|name| {
                    let name = name.to_lowercase();
                    let hit = HINTS.iter().find(|(word, _)| name.contains(word))?;
                    let known = DATA.llm_models.iter().any(|m| m.id == hit.1);
                    known.then(|| link_key("local-mlx-llm", hit.1))
                }),
            };
            if target.as_deref() == Some(&key) {
                return Some(old);
            }
        }
        let links = object(self.links.as_ref());
        choice(links.get(&key)?.as_object()?.get(task.key())?).filter(|c| c.mode != "auto")
    }

    /// Here the list needs no other valid field, as in the Electron app.
    fn preset_name(&self, id: Option<&str>) -> Option<String> {
        let id = id?;
        let map = object(self.presets.as_ref());
        let own = map.get("presets").and_then(Value::as_array);
        let own = own.into_iter().flatten().find(|p| p["id"] == id);
        let own = own.and_then(|p| p["name"].as_str()).map(Into::into);
        let built_in = || DATA.presets.iter().find(|p| p.id == id);
        own.or_else(|| built_in().map(|p| p.name.clone()))
    }

    /// The values before the filter, where they come from, and whether the person chose them.
    fn raw(&self, task: Task, provider: &str, id: &str) -> (Object, Value, bool) {
        if let Some(link) = self.link(task, provider, id) {
            let mut source = json!({ "mode": link.mode });
            if let Some(preset) = &link.preset {
                source["presetId"] = json!(preset);
            }
            return (self.params(link), source, true);
        }
        let short = id.strip_prefix(&format!("{provider}/")).unwrap_or(id);
        let own = || DATA.instruct_profiles.get_key_value(short);
        let native = (provider == "local-mlx-llm").then(own).flatten();
        let family = || DATA.instruct_profiles.get_key_value(http::family(short)?);
        if let Some((key, profile)) = native.or_else(family) {
            let source =
                json!({ "mode": "preset", "presetId": format!("builtin:model:{key}:instruct") });
            let mut profile = profile.clone();
            profile.insert("temperature".into(), task.temperature());
            return (profile, source, false);
        }
        if task == Task::Cleanup && self.assignment(task).is_none() {
            let values = legacy(self.legacy.as_ref());
            if !values.is_empty() {
                return (values, json!({ "mode": "custom" }), true);
            }
        }
        (Object::new(), json!({ "mode": "auto" }), true)
    }

    pub fn sampling(&self, provider: &str, id: &str) -> Sampling {
        self.resolve(Task::Cleanup, provider, id).sampling
    }

    pub fn resolve(&self, task: Task, provider: &str, id: &str) -> Resolved {
        const NEVER: [&str; 6] = ["model", "messages", "stream", "tools", "tool_choice", "n"];
        // They would replace the answer format of a meeting call, or cut its JSON.
        const NOT_FOR_MEETINGS: [&str; 9] = [
            "response_format",
            "stop",
            "guided_json",
            "guided_regex",
            "guided_choice",
            "guided_grammar",
            "structured_outputs",
            "grammar",
            "json_schema",
        ];
        let (raw, source, chosen) = self.raw(task, provider, id);
        let (mut params, mut dropped) = (Object::new(), vec![]);
        let drop = |key: &str, value: &Value, reason: &str| json!({ "name": key, "value": value, "reason": reason });
        for (key, value) in raw {
            let never = NEVER.contains(&&*key)
                || matches!(task, Task::Enhance | Task::Summarize)
                    && NOT_FOR_MEETINGS.contains(&&*key);
            if never {
                dropped.push(drop(&key, &value, "denylist"));
            } else {
                params.insert(key, value);
            }
        }
        if !local(provider) {
            let other = |key: &str| !matches!(key, "temperature" | "max_tokens" | "top_p");
            let all = params.iter().filter(|(key, _)| other(key));
            dropped.extend(all.map(|(key, v)| drop(key, v, "not_in_safe_subset")));
        }
        let mut own: Vec<String> = params.keys().cloned().collect();
        own.retain(|key| key != "chat_template_kwargs");
        let mut own_template = match params.get("chat_template_kwargs") {
            Some(Value::Object(own)) => own.keys().cloned().collect(),
            Some(Value::Array(own)) => (0..own.len()).map(|i| i.to_string()).collect(),
            _ => vec![],
        };
        if !chosen {
            (own, own_template) = (vec![], vec![]);
        }
        let number = |key: &str| params.get(key).filter(|v| v.is_number()).cloned();
        let cloud = |key: &str| number(key).filter(|_| !local(provider));
        let (temperature, top_p) = (cloud("temperature"), cloud("top_p"));
        let floor = number("max_tokens");
        let mut verbatim = Object::new();
        if local(provider) {
            let mut template = Object::from_iter([("enable_thinking".into(), json!(false))]);
            match params.remove("chat_template_kwargs") {
                Some(Value::Object(own)) => template.extend(own),
                // JavaScript spreads a list as its numbered items.
                Some(Value::Array(own)) => {
                    let items = own.into_iter().enumerate();
                    template.extend(items.map(|(i, v)| (i.to_string(), v)));
                }
                _ => {}
            }
            verbatim = params;
            verbatim.insert("chat_template_kwargs".into(), template.into());
        }
        let sampling = Sampling {
            temperature: temperature.unwrap_or_else(|| task.temperature()),
            top_p,
            floor,
            verbatim,
        };
        Resolved {
            sampling,
            source,
            dropped,
            own,
            own_template,
        }
    }
}

/// The longest wait for one answer of a meeting call, from the setting in seconds. A model on this Mac
/// can need minutes.
pub fn limit(setting: Option<&str>) -> std::time::Duration {
    let text = setting.map(crate::js::trim).unwrap_or_default();
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let seconds = text
        .parse()
        .ok()
        .filter(|n| digits && (30..=3600).contains(n));
    std::time::Duration::from_secs(seconds.unwrap_or(600))
}

/// One value outside its limits makes the whole setting not count. A key that nobody knows does not.
fn legacy(stored: Option<&String>) -> Object {
    let map = object(stored);
    let mut out = Object::new();
    let within =
        |v: &Value, low: f64, high: f64| v.as_f64().is_some_and(|n| (low..=high).contains(&n));
    let whole = |v: &Value| v.as_f64().is_some_and(|n| n.fract() == 0.0);
    let word = |v: &Value| {
        let text = v.as_str().map(|t| t.encode_utf16().count());
        text.is_some_and(|n| (1..=32).contains(&n))
    };
    for (key, value) in map {
        let valid = match key.as_str() {
            "temperature" => within(&value, 0.0, 2.0),
            "top_p" => within(&value, 0.0, 1.0),
            "top_k" => whole(&value) && within(&value, 0.0, 500.0),
            "min_p" => within(&value, 0.0, 0.5),
            "repetition_penalty" => within(&value, 1.0, 1.5),
            "presence_penalty" => within(&value, -2.0, 2.0),
            "max_tokens" => whole(&value) && within(&value, 1.0, 32_768.0),
            "thinking_budget" => whole(&value) && within(&value, 0.0, 32_768.0),
            "reasoning_effort" => word(&value),
            "chat_template_kwargs" => {
                let Value::Object(own) = value else {
                    return Object::new();
                };
                let mut template = Object::new();
                for (key, value) in own {
                    let valid = match key.as_str() {
                        "enable_thinking" | "preserve_thinking" => value.is_boolean(),
                        "reasoning_effort" => word(&value),
                        _ => continue,
                    };
                    if !valid {
                        return Object::new();
                    }
                    template.insert(key, value);
                }
                out.insert(key, template.into());
                continue;
            }
            _ => continue,
        };
        if !valid {
            return Object::new();
        }
        out.insert(key, value);
    }
    out
}

impl Sampling {
    /// The budget for an answer that needs `answer` tokens.
    pub fn budget(&self, answer: u32) -> Value {
        match &self.floor {
            Some(floor) if floor.as_f64() > Some(answer.into()) => floor.clone(),
            _ => json!(answer),
        }
    }

    /// The same for the check of the window of a model.
    pub fn tokens(&self, answer: u32) -> u32 {
        self.budget(answer).as_f64().unwrap_or_default().ceil() as u32
    }
}
