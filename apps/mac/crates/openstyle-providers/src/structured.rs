//! One call that wants an answer in a format: its request, and what the answer is worth
//! (`llm/gateway.ts`). Nothing here sends. The bodies are those of the AI SDK in the Electron app.

use crate::{
    budget,
    format::Format,
    http::{self, Claude},
    js,
    profile::{self, Mode, Profile},
    re,
    sampling::Resolved,
};
use openstyle_model::secrets::hide;
use serde_json::{Map, Value, json};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug)]
pub struct Turn {
    pub role: Role,
    pub text: String,
}

impl Turn {
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            text: text.into(),
        }
    }
    /// As the record shows it.
    pub fn json(&self) -> Value {
        json!({ "role": self.role(), "content": self.text })
    }
    fn role(&self) -> &'static str {
        match self.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

/// What a second try does differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Nothing,
    /// The model reads what was wrong.
    SayWhatWasWrong,
    LowerMode,
    /// llama.cpp: its chat lets some models think without an end. Its raw completion does not.
    RawCompletion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Retry {
    pub change: Change,
    pub wait: Duration,
}

/// Why there is no answer. The message holds no text of the person and none of the model.
#[derive(Clone, Debug, Default)]
pub struct Fault {
    /// As the database stores it.
    pub kind: &'static str,
    pub message: String,
    /// `None`: a second try does not help.
    pub retry: Option<Retry>,
    /// Each other call of the run would have the same fault.
    pub for_all: bool,
    /// With the kind `length`: the question is too long, and not the answer.
    pub input: bool,
    /// The part of an answer that the limit cut.
    pub cut: Option<String>,
    /// For the model: what was wrong with its answer.
    pub wrong: Option<String>,
    /// What can still be read of an answer that does not count. Only for the record.
    pub rest: Option<Value>,
    /// What the provider counted.
    pub tokens: Option<u32>,
    pub window: Option<u32>,
    /// How the model ended, when it answered.
    pub finish: Option<&'static str>,
    pub finish_raw: Option<String>,
    /// The model does not take the format in this way.
    pub format_refused: bool,
    /// The request went out.
    pub sent: bool,
    /// Its row in the record, and which try of its step it was. `None` with `sent`: the record is lost.
    pub row: Option<(i64, i64)>,
    pub usage: Usage,
    /// The model that answered.
    pub model: Option<String>,
}

impl Fault {
    pub fn new(kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            // A provider can have written anything into it, also a key.
            message: hide(&message.into()),
            ..Self::default()
        }
    }
    fn for_all(mut self) -> Self {
        self.for_all = true;
        self
    }
    pub(crate) fn again(mut self, change: Change, wait: Duration) -> Self {
        self.retry = Some(Retry { change, wait });
        self
    }
}

/// About a second. Calls that failed together do not come again together.
pub(crate) fn soon() -> Duration {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    Duration::from_millis(1000 + now.map_or(0, |t| u64::from(t.subsec_micros()) % 250))
}

/// One question.
pub struct Ask<'a> {
    pub system: &'a str,
    pub turns: &'a [Turn],
    pub format: &'a Format,
    /// The most tokens of the answer.
    pub most: u32,
}

/// The request, and for the record what of it the provider does not take.
#[derive(Debug)]
pub struct Request {
    pub body: Value,
    pub params: Value,
    /// The system text as it went out.
    pub system: String,
}

/// The system text. A model without a format on the wire reads it there.
pub fn system(ask: &Ask, mode: Mode) -> String {
    if !mode.is_weak() {
        return ask.system.into();
    }
    let schema = ask.format.schema();
    format!(
        "{}\n\nReturn one JSON object that matches this JSON Schema. Return no other text.\n{schema}",
        ask.system
    )
}

/// A high estimate of the tokens of the question.
pub fn tokens(system: &str, turns: &[Turn]) -> u32 {
    let turns = turns.iter().map(|t| 8 + budget::estimate(&t.text));
    32 + budget::estimate(system) + turns.sum::<u32>()
}

struct Body {
    all: Map<String, Value>,
    /// What the model does not take.
    refused: Vec<&'static str>,
    warnings: Vec<&'static str>,
}

/// `name`: the model on the wire.
pub fn request(
    profile: &Profile,
    mode: Mode,
    name: &str,
    values: &Resolved,
    ask: &Ask,
    raw: bool,
) -> Request {
    let system = system(ask, mode);
    let Body {
        all,
        refused,
        warnings: own,
    } = match &*profile.provider {
        "anthropic" => anthropic(profile, mode, name, values, &system, ask),
        "google" => google(profile, mode, name, values, &system, ask),
        _ => chat(profile, mode, name, values, &system, ask),
    };
    let mut warnings = profile.warnings.clone();
    warnings.extend(own.into_iter().map(Into::into));
    if raw {
        let text = "llama.cpp: /v1/completions, JSON grammar from the first token";
        warnings.push(text.into());
    }
    let (thinking, sampling) = (&profile.thinking, &values.sampling);
    let chosen = |key: &str| values.own_template.iter().any(|k| k == key);
    if profile.is_own() && thinking.on {
        if chosen("enable_thinking") {
            warnings.push("reasoning plan overridden by preset: enable_thinking".into());
        }
        if values.own.iter().any(|k| k == "thinking_budget") {
            warnings.push("reasoning plan overridden by preset: thinking_budget".into());
        }
    } else if profile.is_own()
        && !thinking.force
        && chosen("enable_thinking")
        && sampling.verbatim["chat_template_kwargs"]["enable_thinking"] == true
    {
        warnings.push("reasoning on by preset".into());
    }
    let mut dropped = values.dropped.clone();
    let refused = refused.into_iter();
    dropped.extend(refused.map(|name| json!({ "name": name, "reason": "sdk_unsupported" })));
    if !has_switch(profile) {
        dropped.push(json!({ "name": "reasoning", "reason": "no_reasoning_control" }));
    }
    let sdk = profile.is_own() || profile.provider == "openrouter";
    let (mut top, mut extra) = (Map::new(), Map::new());
    for (key, value) in &all {
        // The prompt is in the record already.
        if !matches!(&**key, "messages" | "system" | "contents") {
            let own = match !sdk || KNOWN.contains(&&**key) {
                true => &mut top,
                false => &mut extra,
            };
            own.insert(key.clone(), without_schemas(value));
        }
    }
    let params = json!({
        "topLevel": top,
        "extraBody": extra,
        "dropped": dropped,
        "source": values.source,
        "capturedFrom": "wire",
        "warnings": warnings,
        "structuredMode": mode,
    });
    Request {
        body: all.into(),
        params,
        system,
    }
}

/// Keys that the AI SDK of the Electron app writes. The record shows all others apart.
const KNOWN: [&str; 24] = [
    "model",
    "logit_bias",
    "logprobs",
    "top_logprobs",
    "user",
    "parallel_tool_calls",
    "max_tokens",
    "temperature",
    "top_p",
    "frequency_penalty",
    "presence_penalty",
    "response_format",
    "stop",
    "seed",
    "verbosity",
    "max_completion_tokens",
    "store",
    "metadata",
    "prediction",
    "reasoning_effort",
    "service_tier",
    "safety_identifier",
    "tools",
    "tool_choice",
];

fn without_schemas(value: &Value) -> Value {
    const SCHEMAS: [&str; 4] = [
        "schema",
        "input_schema",
        "responseSchema",
        "responseJsonSchema",
    ];
    match value {
        Value::Array(all) => all.iter().map(without_schemas).collect(),
        Value::Object(all) => {
            let own = all.iter().filter(|(key, _)| !SCHEMAS.contains(&&***key));
            Value::Object(own.map(|(k, v)| (k.clone(), without_schemas(v))).collect())
        }
        other => other.clone(),
    }
}

/// The app knows how to switch off the thoughts of this model.
fn has_switch(p: &Profile) -> bool {
    match &*p.provider {
        "openai" => p.thinking.on || p.thinking.off.is_some(),
        "groq" => profile::groq_effort(profile::short("groq", &p.model)).is_some(),
        "anthropic" | "google" | "mistral" | "openrouter" | "server" | "local-mlx-llm" => true,
        _ => false,
    }
}

/// The form of OpenAI, which most providers and all local servers take.
fn chat(p: &Profile, mode: Mode, name: &str, values: &Resolved, system: &str, ask: &Ask) -> Body {
    let (provider, thinking, sampling) = (&*p.provider, &p.thinking, &values.sampling);
    let mut all = Map::new();
    let mut refused = vec![];
    let level = || thinking.level.clone().unwrap_or_else(|| "low".into());
    // A server of the person can have a model with the name of one of OpenAI.
    let gpt = matches!(provider, "openai" | "server").then(|| http::gpt(name));
    let gpt = gpt.flatten();
    let effort = match provider {
        "openai" if thinking.on => Some(level()),
        "openai" => thinking.off.clone(),
        "mistral" if NO_EFFORT.contains(&name) => None,
        "mistral" if thinking.on => Some("high".into()),
        "mistral" => {
            let least = re!(r"^(?:mistral-large-4|zai-glm-5-3)", "");
            let short = profile::short(provider, &p.model);
            Some(if least.test(short) { "low" } else { "none" }.into())
        }
        "groq" => profile::groq_effort(name).map(|least| match thinking.on {
            true => "medium".into(),
            false => least.to_owned(),
        }),
        _ => None,
    };
    let known = |effort: &String| gpt.as_ref().is_none_or(|g| g.takes(effort));
    if effort.as_ref().is_some_and(|e| !known(e)) {
        refused.push("reasoningEffort");
    }
    let effort = effort.filter(known);
    let plain = gpt
        .as_ref()
        .is_none_or(|g| g.plain && effort.as_deref() == Some("none"));
    // The values of the person for a local model come later, as they are.
    let temperature = if p.is_own() {
        json!(0)
    } else {
        sampling.temperature.clone()
    };
    all.insert("model".into(), json!(name));
    let most = if gpt.is_some() {
        "max_completion_tokens"
    } else {
        "max_tokens"
    };
    all.insert(most.into(), json!(ask.most));
    if plain {
        all.insert("temperature".into(), temperature);
    } else {
        refused.push("temperature");
    }
    if let Some(top_p) = &sampling.top_p {
        if plain {
            all.insert("top_p".into(), top_p.clone());
        } else {
            refused.push("topP");
        }
    }
    let schema = || {
        let strict = provider != "mistral";
        let own =
            json!({ "schema": ask.format.schema(), "strict": strict, "name": ask.format.name });
        json!({ "type": "json_schema", "json_schema": own })
    };
    match mode {
        Mode::PromptOnly => {}
        Mode::JsonObject => {
            all.insert("response_format".into(), json!({ "type": "json_object" }));
        }
        _ => {
            all.insert("response_format".into(), schema());
        }
    }
    if provider == "groq" && effort.is_some() {
        all.insert("reasoning_format".into(), json!("hidden"));
    }
    if let Some(effort) = effort {
        all.insert("reasoning_effort".into(), json!(effort));
    }
    let system = match (provider, mode) {
        ("mistral", Mode::JsonObject) => format!("{system}\n\nYou MUST answer with JSON."),
        _ => system.into(),
    };
    let role = if gpt.is_some() { "developer" } else { "system" };
    let mut messages = vec![json!({ "role": role, "content": system })];
    messages.extend(ask.turns.iter().map(|t| {
        let content = match (provider, t.role) {
            ("mistral", Role::User) => json!([{ "type": "text", "text": t.text }]),
            _ => json!(t.text),
        };
        json!({ "role": t.role(), "content": content })
    }));
    all.insert("messages".into(), messages.into());
    if provider == "openrouter" {
        // Without this, OpenRouter can choose a place that does not know the format.
        all.insert("provider".into(), json!({ "require_parameters": true }));
        let effort = if thinking.on { level() } else { "none".into() };
        all.insert("reasoning".into(), json!({ "effort": effort }));
    }
    if p.is_own() {
        let room = p
            .window
            .map(|w| w.saturating_sub(tokens(&system, ask.turns)));
        own_values(&mut all, p, values, room);
    }
    Body {
        all,
        refused,
        warnings: vec![],
    }
}

const NO_EFFORT: [&str; 14] = [
    "codestral-2508",
    "codestral-latest",
    "ministral-14b-2512",
    "ministral-14b-latest",
    "ministral-3b-2512",
    "ministral-3b-latest",
    "ministral-8b-2512",
    "ministral-8b-latest",
    "mistral-code-fim-latest",
    "mistral-code-latest",
    "mistral-large-latest",
    "mistral-large-2512",
    "voxtral-small-2507",
    "voxtral-small-latest",
];

/// Each value of the person goes to a local model as it is. `room`: what the window has left.
fn own_values(all: &mut Map<String, Value>, p: &Profile, values: &Resolved, room: Option<u32>) {
    let own = all.get("max_tokens").and_then(Value::as_u64);
    for (key, value) in &values.sampling.verbatim {
        all.insert(key.clone(), value.clone());
    }
    // The number of the person is the least room, and never more than the window has.
    if let Some(floor) = values
        .sampling
        .verbatim
        .get("max_tokens")
        .filter(|v| v.is_number())
    {
        let n = floor.as_f64().unwrap_or_default();
        let own = own.unwrap_or(0) as f64;
        let most = room.map_or(f64::INFINITY, |r| f64::from(r).max(own));
        let value = match n.max(own).min(most) {
            v if v == n => floor.clone(),
            v => json!(v as u64),
        };
        all.insert("max_tokens".into(), value);
    }
    let thinking = &p.thinking;
    if thinking.on || thinking.force {
        let template = all.remove("chat_template_kwargs");
        let mut template = match template {
            Some(Value::Object(own)) => own,
            _ => Map::new(),
        };
        let chosen = |all: &[String], key: &str| all.iter().any(|k| k == key);
        if thinking.force {
            template.insert("enable_thinking".into(), json!(false));
            template.shift_remove("reasoning_effort");
            all.shift_remove("reasoning_effort");
            all.shift_remove("thinking_budget");
        } else {
            if !chosen(&values.own, "thinking_budget") {
                all.insert("thinking_budget".into(), json!(thinking.budget));
            }
            if !chosen(&values.own_template, "enable_thinking") {
                template.insert("enable_thinking".into(), json!(true));
            }
        }
        all.insert("chat_template_kwargs".into(), template.into());
    }
    // Some servers add tools of their own, and the model calls one in the place of an answer.
    if p.is_server() && !all.contains_key("tools") && !all.contains_key("tool_choice") {
        all.insert("tool_choice".into(), json!("none"));
    }
}

fn anthropic(
    p: &Profile,
    mode: Mode,
    name: &str,
    values: &Resolved,
    system: &str,
    ask: &Ask,
) -> Body {
    let claude = http::claude(name);
    let Claude { most, samples, .. } = claude;
    let (mut refused, sampling) = (vec![], &values.sampling);
    let short = profile::short("anthropic", &p.model);
    let given = &sampling.temperature;
    let temperature = match given.as_f64().unwrap_or_default() {
        n if n > 1.0 => json!(1),
        n if n < 0.0 => json!(0),
        _ => given.clone(),
    };
    if temperature != *given {
        refused.push("temperature");
    }
    if !samples {
        refused.push("temperature");
        if sampling.top_p.is_some() {
            refused.push("topP");
        }
    }
    let tool = mode == Mode::JsonTool;
    // These do not let anyone force a tool.
    let tool = if tool && claude.no_forced_tool {
        refused.push("providerOptions.anthropic.structuredOutputMode");
        false
    } else {
        tool
    };
    let (mut thinking, mut effort) = match p.thinking.on {
        true if profile::adapts(short) => (
            Some(json!({ "type": "adaptive" })),
            p.thinking.level.clone(),
        ),
        true => {
            let budget = p.thinking.budget.max(1024);
            (
                Some(json!({ "type": "enabled", "budget_tokens": budget })),
                None,
            )
        }
        false => (Some(json!({ "type": "disabled" })), None),
    };
    // These always think, so they get the least of it.
    if !p.thinking.on && re!(r"^claude-(?:fable-5|mythos-5|opus-5-5)", "").test(short) {
        effort = Some("low".into());
    }
    if !p.thinking.on && claude.always_thinks {
        refused.push("providerOptions.anthropic.thinking");
        thinking = claude
            .between_tools
            .then(|| json!({ "type": "between_tools" }));
    }
    let mut budget = 0;
    if let Some(own) = thinking.as_ref().and_then(|t| t["budget_tokens"].as_u64()) {
        if claude.no_budget {
            refused.push("providerOptions.anthropic.thinking");
            thinking = Some(json!({ "type": "adaptive" }));
        } else {
            budget = own as u32;
        }
    }
    let thinks = thinking.as_ref().is_some_and(|t| t["type"] != "disabled");
    let mut all = Map::new();
    all.insert("model".into(), json!(name));
    let wanted = ask.most + if thinks { budget } else { 0 };
    let over = most.filter(|m| wanted > *m);
    all.insert("max_tokens".into(), json!(over.unwrap_or(wanted)));
    if samples && thinks {
        refused.push("temperature");
        if sampling.top_p.is_some() {
            refused.push("topP");
        }
    } else if samples {
        all.insert("temperature".into(), temperature);
        // Claude takes only one of the two.
        if let Some(top_p) = &sampling.top_p {
            if name.contains("claude-") {
                refused.push("topP");
            } else {
                all.insert("top_p".into(), top_p.clone());
            }
        }
    }
    if over.is_some() {
        refused.push("maxOutputTokens");
    }
    if let Some(thinking) = thinking {
        all.insert("thinking".into(), thinking);
    }
    let mut config = Map::new();
    if let Some(effort) = effort {
        config.insert("effort".into(), json!(effort));
    }
    if !tool && !mode.is_weak() {
        let schema = simple_schema(&ask.format.schema());
        config.insert(
            "format".into(),
            json!({ "type": "json_schema", "schema": schema }),
        );
    }
    if !config.is_empty() {
        all.insert("output_config".into(), config.into());
    }
    let text = |text: &str| json!({ "type": "text", "text": text });
    all.insert("system".into(), json!([text(system)]));
    // Two turns of one side are one message.
    let mut messages: Vec<(&str, Vec<Value>)> = vec![];
    for turn in ask.turns {
        match messages.last_mut() {
            Some((role, parts)) if *role == turn.role() => parts.push(text(&turn.text)),
            _ => messages.push((turn.role(), vec![text(&turn.text)])),
        }
    }
    let messages = messages.into_iter();
    let messages = messages.map(|(role, parts)| json!({ "role": role, "content": parts }));
    all.insert("messages".into(), messages.collect());
    if tool {
        let own = json!({
            "name": "json",
            "description": "Respond with a JSON object.",
            "input_schema": ask.format.schema(),
        });
        all.insert("tools".into(), json!([own]));
        // A model that thinks with a budget also takes no forced tool.
        let kind = if budget > 0 { "auto" } else { "any" };
        if budget > 0 {
            refused.push("toolChoice");
        }
        let choice = json!({ "type": kind, "disable_parallel_tool_use": true });
        all.insert("tool_choice".into(), choice);
    }
    Body {
        all,
        refused,
        warnings: vec![],
    }
}

/// Anthropic takes no limits in a schema. They go into the description.
fn simple_schema(schema: &Value) -> Value {
    let Value::Object(all) = schema else {
        return schema.clone();
    };
    let mut out = Map::new();
    let mut limits = vec![];
    for (key, value) in all {
        let value = match &**key {
            "maxLength" => {
                limits.push(format!("max length: {value}"));
                continue;
            }
            "maxItems" => {
                limits.push(format!("max items: {value}"));
                continue;
            }
            "properties" => {
                let all = value.as_object().into_iter().flatten();
                Value::Object(all.map(|(k, v)| (k.clone(), simple_schema(v))).collect())
            }
            "items" => simple_schema(value),
            "anyOf" => value
                .as_array()
                .into_iter()
                .flatten()
                .map(simple_schema)
                .collect(),
            _ => value.clone(),
        };
        out.insert(key.clone(), value);
    }
    if !limits.is_empty() {
        let limits = format!("{}.", limits.join("; "));
        let text = match out.get("description").and_then(Value::as_str) {
            Some(own) => format!("{own}\n{limits}"),
            None => limits,
        };
        out.insert("description".into(), json!(text));
    }
    out.into()
}

fn google(p: &Profile, mode: Mode, name: &str, values: &Resolved, system: &str, ask: &Ask) -> Body {
    let (sampling, thinking) = (&values.sampling, &p.thinking);
    let mut warnings = vec![];
    let mut config = json!({ "maxOutputTokens": ask.most });
    if http::google_samples(name) {
        config["temperature"] = sampling.temperature.clone();
        if let Some(top_p) = &sampling.top_p {
            config["topP"] = top_p.clone();
        }
    }
    if mode != Mode::PromptOnly {
        config["responseMimeType"] = json!("application/json");
    }
    if !mode.is_weak() {
        config["responseJsonSchema"] = ask.format.schema();
    }
    config["thinkingConfig"] = if profile::has_levels(profile::short("google", &p.model)) {
        if !thinking.on {
            warnings.push("reasoning cannot be turned off: thinkingLevel low");
        }
        json!({ "thinkingLevel": thinking.level.as_deref().unwrap_or("low") })
    } else {
        json!({ "thinkingBudget": thinking.budget })
    };
    let gemma = name.to_lowercase().starts_with("gemma-");
    let mut contents: Vec<Value> = vec![];
    for (i, turn) in ask.turns.iter().enumerate() {
        let mut parts = vec![json!({ "text": turn.text })];
        if gemma && i == 0 {
            // It has no system text of its own.
            parts.insert(0, json!({ "text": format!("{system}\n\n") }));
        }
        let role = match turn.role {
            Role::User => "user",
            Role::Assistant => "model",
        };
        contents.push(json!({ "role": role, "parts": parts }));
    }
    let mut all = Map::new();
    all.insert("generationConfig".into(), config);
    all.insert("contents".into(), contents.into());
    if !gemma {
        let system = json!({ "parts": [{ "text": system }] });
        all.insert("systemInstruction".into(), system);
    }
    Body {
        all,
        refused: vec![],
        warnings,
    }
}

/// llama.cpp: the chat of the model as plain text, from its own template.
pub fn template_body(chat: &Value) -> Value {
    let template = &chat["chat_template_kwargs"];
    let template = if template.is_object() {
        template.clone()
    } else {
        json!({})
    };
    json!({
        "model": chat["model"],
        "messages": chat["messages"],
        "chat_template_kwargs": template,
    })
}

/// llama.cpp: the same question as a raw completion. The format holds from the first letter.
pub fn completion_body(chat: &Value, prompt: &str) -> Value {
    const ONLY_CHAT: [&str; 10] = [
        "messages",
        "response_format",
        "chat_template_kwargs",
        "stream",
        "stream_options",
        "continue_final_message",
        "add_generation_prompt",
        "reasoning_format",
        "tools",
        "tool_choice",
    ];
    let mut all = chat.as_object().cloned().unwrap_or_default();
    all.retain(|key, _| !ONLY_CHAT.contains(&&**key));
    all.insert("prompt".into(), json!(prompt));
    let format = &chat["response_format"];
    let schema = match format["type"].as_str() {
        Some("json_schema") => Some(format["json_schema"]["schema"].clone()),
        Some("json_object") => Some(json!({ "type": "object" })),
        _ => None,
    };
    if let Some(schema) = schema {
        all.insert("json_schema".into(), schema);
    }
    all.into()
}

/// The answer to a raw completion in the form of a chat.
pub fn completion_answer(mut answer: Value) -> Value {
    // Only reading: a place that is not there would stop the app when something is put there.
    let first = answer.pointer("/choices/0").cloned().unwrap_or_default();
    let text = first["text"].as_str().unwrap_or_default();
    let message = json!({ "role": "assistant", "content": text });
    if !answer.is_object() {
        answer = json!({});
    }
    answer["choices"] = json!([{ "message": message, "finish_reason": first["finish_reason"] }]);
    answer
}

/// What came back, in one form for all providers.
#[derive(Clone, Debug, Default)]
pub struct Heard {
    pub text: String,
    /// `stop`, `length`, `content-filter`, `tool-calls`, `error` or `other`.
    pub finish: &'static str,
    /// The word of the provider.
    pub finish_raw: Option<String>,
    /// The model that answered.
    pub served: Option<String>,
    /// How much it thought, in UTF-16 units.
    pub thoughts: usize,
    pub usage: Usage,
    refused: bool,
    llama: bool,
}

/// `None`: the provider did not say it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub reasoning: Option<i64>,
    pub cached: Option<i64>,
    pub cache_write: Option<i64>,
}

fn filled(value: &Value) -> Option<&str> {
    value.as_str().filter(|t| !js::trim(t).is_empty())
}

/// The format went out as a tool that the model must call.
fn by_tool(provider: &str, mode: Mode, name: &str) -> bool {
    provider == "anthropic" && mode == Mode::JsonTool && !http::claude(name).no_forced_tool
}

/// `name`: the model on the wire. `None`: that is no answer of a language model.
pub fn hear(provider: &str, mode: Mode, name: &str, answer: &Value) -> Option<Heard> {
    let count = |of: &Value, name: &str| of[name].as_i64();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    match provider {
        "anthropic" => {
            let parts = answer["content"].as_array()?;
            let usage = answer.get("usage")?;
            let by_tool = by_tool(provider, mode, name);
            let own = |p: &&Value| by_tool && p["type"] == "tool_use" && p["name"] == "json";
            let tool = parts.iter().find(own);
            let of = |kind: &str, name: &str| -> String {
                let own = parts.iter().filter(|p| p["type"] == kind);
                own.map(|p| text(&p[name])).collect()
            };
            let raw = answer["stop_reason"].as_str();
            let more = ["cache_read_input_tokens", "cache_creation_input_tokens"];
            let [cached, written] = more.map(|name| count(usage, name).unwrap_or(0));
            Some(Heard {
                text: match tool {
                    Some(tool) => tool["input"].to_string(),
                    None if by_tool => String::new(),
                    None => of("text", "text"),
                },
                finish: match raw {
                    Some("end_turn" | "pause_turn" | "stop_sequence") => "stop",
                    Some("tool_use") if tool.is_some() => "stop",
                    Some("tool_use") => "tool-calls",
                    Some("refusal") => "content-filter",
                    Some("max_tokens" | "model_context_window_exceeded") => "length",
                    _ => "other",
                },
                finish_raw: raw.map(Into::into),
                served: filled(&answer["model"]).map(Into::into),
                thoughts: js::len(&of("thinking", "thinking")),
                usage: Usage {
                    input: count(usage, "input_tokens").map(|n| n + cached + written),
                    output: count(usage, "output_tokens"),
                    reasoning: count(&usage["output_tokens_details"], "thinking_tokens"),
                    cached: Some(cached),
                    cache_write: Some(written).filter(|n| *n > 0),
                },
                ..Heard::default()
            })
        }
        "google" => {
            let first = &answer["candidates"][0];
            let parts = first["content"]["parts"].as_array().into_iter().flatten();
            let of = |thought: bool| -> String {
                let own = parts.clone().filter(|p| (p["thought"] == true) == thought);
                own.map(|p| text(&p["text"])).collect()
            };
            let raw = first["finishReason"].as_str();
            let usage = answer.get("usageMetadata").filter(|u| u.is_object());
            let own = |name: &str| usage.map(|u| count(u, name).unwrap_or(0));
            Some(Heard {
                text: of(false),
                finish: match raw {
                    Some("STOP") => "stop",
                    Some("MAX_TOKENS" | "CONTINUATION") => "length",
                    Some(
                        "IMAGE_SAFETY" | "RECITATION" | "SAFETY" | "BLOCKLIST"
                        | "PROHIBITED_CONTENT" | "SPII",
                    ) => "content-filter",
                    Some("MALFORMED_FUNCTION_CALL") => "error",
                    _ => "other",
                },
                finish_raw: raw.map(Into::into),
                // It names the version behind a name like "latest", so it says nothing about a mistake.
                served: None,
                thoughts: js::len(&of(true)),
                usage: Usage {
                    input: own("promptTokenCount"),
                    output: own("candidatesTokenCount")
                        .zip(own("thoughtsTokenCount"))
                        .map(|(a, b)| a + b),
                    reasoning: own("thoughtsTokenCount"),
                    cached: own("cachedContentTokenCount"),
                    cache_write: None,
                },
                ..Heard::default()
            })
        }
        _ => {
            let first = answer["choices"].as_array()?.first()?;
            let message = &first["message"];
            let parts = message["content"].as_array().into_iter().flatten();
            let parts = parts.filter(|p| p["type"] == "text");
            let parts: String = parts.map(|p| text(&p["text"])).collect();
            let raw = first["finish_reason"].as_str();
            let names = ["reasoning_content", "reasoning"];
            let thoughts = names.iter().find_map(|n| filled(&message[*n]));
            let usage = &answer["usage"];
            Some(Heard {
                text: text(&message["content"]) + &parts,
                finish: match raw {
                    Some("stop") => "stop",
                    Some("length") => "length",
                    Some("model_length") if provider == "mistral" => "length",
                    Some("error") if provider == "mistral" => "error",
                    Some("content_filter") if provider != "mistral" => "content-filter",
                    Some("function_call") if provider != "mistral" => "tool-calls",
                    Some("tool_calls") => "tool-calls",
                    _ => "other",
                },
                finish_raw: raw.map(Into::into),
                served: filled(&answer["model"]).map(Into::into),
                thoughts: thoughts.map_or(0, js::len),
                usage: Usage {
                    input: count(usage, "prompt_tokens"),
                    output: count(usage, "completion_tokens"),
                    reasoning: count(&usage["completion_tokens_details"], "reasoning_tokens")
                        .filter(|_| provider != "mistral"),
                    cached: count(&usage["prompt_tokens_details"], "cached_tokens")
                        .filter(|n| provider != "mistral" || *n > 0),
                    cache_write: None,
                },
                refused: filled(&message["refusal"]).is_some(),
                llama: answer["timings"]["predicted_n"].is_number(),
            })
        }
    }
}

/// The model that answered is the one of the request, perhaps with the date of its version.
pub fn is_same_model(wanted: &str, served: &str) -> bool {
    let [wanted, served] = [wanted, served].map(|m| js::trim(m).to_lowercase());
    let version = |of: &str| {
        let rest = served.strip_prefix(of);
        let re = re!(r"^(?:-\d{8}|-\d{4}-\d{2}-\d{2}|-v\d+(?:\.\d+)*)$", "");
        rest.is_some_and(|r| re.test(r))
    };
    wanted == served || version(&wanted) || wanted.strip_suffix("-latest").is_some_and(version)
}

/// For the second try: the model reads what was wrong with its answer.
pub fn correction(wrong: &str) -> Turn {
    Turn::user(format!(
        "Your last reply was not valid. Problem: {wrong}. Return the corrected JSON only."
    ))
}

/// The question and its answer do not fit into the window. It is not sent, and the caller cuts it.
pub fn too_long(profile: &Profile, tokens: u32, most: u32) -> Option<Fault> {
    let window = profile.window.filter(|w| tokens + most > *w)?;
    Some(Fault {
        input: true,
        tokens: Some(tokens),
        window: Some(window),
        ..Fault::new(
            "length",
            "The request is too long for the model. It was not sent.",
        )
    })
}

/// No answer in time. A local model would only need the same time again.
pub fn timeout(profile: &Profile, again: bool) -> Fault {
    let fault = Fault::new("provider_timeout", "Provider error: timeout");
    match again || profile.is_own() {
        true => fault,
        false => fault.again(Change::Nothing, soon()),
    }
}

/// Nobody answered.
pub fn unreachable(again: bool) -> Fault {
    let fault = Fault::new("provider_unavailable", "Provider error: unavailable");
    match again {
        true => fault,
        false => fault.again(Change::Nothing, soon()),
    }
}

/// The server said that all is well, but this is not the answer of a language model.
pub fn unreadable(profile: &Profile, answer: Option<&Value>, again: bool, raw: bool) -> Fault {
    match answer {
        _ if raw => unreachable(again),
        Some(answer) if profile.provider != "anthropic" && answer["choices"].is_array() => {
            unreachable(again)
        }
        _ => refusal(profile, 200, "", None, false, again),
    }
}

/// How long the server wants to be left alone, in milliseconds.
pub fn retry_after(header: impl Fn(&str) -> Option<String>) -> Option<f64> {
    let number = |text: &str| {
        let m = re!(r"^\s*[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?", "i").find(text)?;
        js::trim(&text[m.range()])
            .parse()
            .ok()
            .filter(|n: &f64| *n >= 0.0)
    };
    if let Some(ms) = header("retry-after-ms").and_then(|t| number(&t)) {
        return Some(ms);
    }
    let text = header("retry-after")?;
    if let Some(seconds) = number(&text) {
        return Some(seconds * 1000.0);
    }
    let date = httpdate::parse_http_date(js::trim(&text)).ok()?;
    let wait = date.duration_since(std::time::SystemTime::now());
    Some(wait.map_or(0.0, |w| w.as_millis() as f64))
}

/// Reads the answer. A model that got the format only in the prompt can put a fence around it.
fn read(format: &Format, mode: Mode, text: &str) -> Result<Value, (&'static str, String)> {
    let fence = re!(r"^\s*```[a-zA-Z0-9]*\s*\n([\s\S]*?)\n\s*```\s*$", "");
    let inner = fence.find(text).filter(|_| mode.is_weak());
    let inner = inner.and_then(|m| m.group(1)).map_or(text, |r| &text[r]);
    let value: Value = serde_json::from_str(inner)
        .map_err(|_| ("json", "The answer is not valid JSON.".into()))?;
    format.read(&value).map_err(|wrong| ("schema", wrong))
}

/// The answer in its format, or why it does not count. `again`: this was the second try already, so
/// there is no other. `raw`: it was a raw completion of llama.cpp.
pub fn judge(
    profile: &Profile,
    mode: Mode,
    name: &str,
    ask: &Ask,
    heard: &Heard,
    again: bool,
    raw: bool,
) -> Result<Value, Box<Fault>> {
    let most = ask.most;
    let quiet = !profile.thinking.on;
    let only_thoughts = js::trim(&heard.text).is_empty()
        && (heard.thoughts > 0 || heard.usage.reasoning.unwrap_or(0) > 0);
    let leak = |message: String, empty: bool| {
        let fault = Fault {
            for_all: quiet,
            ..Fault::new("reasoning_leak", message)
        };
        let raw = !again && !raw && quiet && empty && profile.is_server() && heard.llama;
        match raw {
            true => fault.again(Change::RawCompletion, Duration::ZERO),
            false => fault,
        }
    };
    let second = |fault: Fault, change, wait| match again {
        true => fault,
        false => fault.again(change, wait),
    };
    let finish_raw = heard.finish_raw.as_deref().unwrap_or_default();
    let stop = match (&*profile.provider, mode) {
        ("anthropic", mode) if by_tool("anthropic", mode, name) => "tool_use",
        ("anthropic", _) => "end_turn",
        ("google", _) => "STOP",
        _ => "stop",
    };
    let fault = match heard.finish {
        "length" if quiet && only_thoughts => {
            let text = format!(
                "The model used its output limit ({most}) on reasoning and wrote no answer."
            );
            return Err(leak(text, true).into());
        }
        "length" => Some(Fault {
            cut: Some(heard.text.clone()),
            ..Fault::new(
                "length",
                format!("The answer was cut at the token limit ({most})."),
            )
        }),
        "content-filter" => Some(Fault::new(
            "content_filter",
            "The provider filtered the answer.",
        )),
        "tool-calls" => Some(Fault::new(
            "unexpected_tool_calls",
            "The model asked for a tool call. The step sends no tools.",
        )),
        finish @ ("error" | "other") => {
            let text = format!("The provider stopped with finish reason {finish}.");
            Some(second(
                Fault::new("abnormal_stop", text),
                Change::Nothing,
                soon(),
            ))
        }
        _ if heard.refused => Some(Fault::new("content_filter", "The model refused to answer.")),
        _ if finish_raw.is_empty() => {
            let text = "The provider gave no raw finish reason.";
            Some(Fault::new("abnormal_stop", text).for_all())
        }
        _ if finish_raw != stop => {
            let start = js::first(finish_raw, 40);
            let text = format!("The raw finish reason \"{start}\" is not a known stop.");
            Some(Fault::new("abnormal_stop", text).for_all())
        }
        _ => None,
    };
    let parsed = read(ask.format, mode, &heard.text);
    if let Some(mut fault) = fault {
        fault.rest = parsed.ok();
        return Err(fault.into());
    }
    let tag = re!(r"<\s*\/?\s*think\s*>", "i").test(&heard.text);
    if tag || only_thoughts {
        let kind = if tag {
            "think_tag"
        } else {
            "empty_content_with_reasoning"
        };
        let text = format!("The answer holds reasoning text ({kind}).");
        return Err(leak(text, !tag).into());
    }
    if let Some(served) = heard.served.as_deref().filter(|s| !is_same_model(name, s)) {
        let text = format!("The served model differs from the requested one ({name} / {served}).");
        let mut fault = Fault::new("model_mismatch", text).for_all();
        fault.rest = parsed.ok();
        return Err(fault.into());
    }
    parsed.map_err(|(stage, wrong)| {
        let text = format!("The answer does not match the schema ({stage}).");
        let fault = Fault {
            wrong: Some(wrong),
            ..Fault::new("schema", text)
        };
        second(fault, Change::SayWhatWasWrong, Duration::ZERO).into()
    })
}

/// The server said no. `after`: how long it wants to be left alone. `lower`: another way to tell the
/// format is left.
pub fn refusal(
    profile: &Profile,
    status: u16,
    body: &str,
    after: Option<f64>,
    lower: bool,
    again: bool,
) -> Fault {
    let fault =
        |kind, reason: &str| Fault::new(kind, format!("Provider error: {reason} (HTTP {status})"));
    let second = |fault: Fault, change, wait| match again {
        true => fault,
        false => fault.again(change, wait),
    };
    if status == 413 || status == 400 && http::says_too_long(body) {
        let number = |name: &str| {
            let after = body.split_once(&format!("\"{name}\""))?.1;
            let after = js::trim(js::trim(after).strip_prefix(':')?);
            let end = after
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(after.len());
            after[..end].parse().ok()
        };
        return Fault {
            input: true,
            tokens: number("prompt_tokens"),
            window: number("context_tokens").or(profile.window),
            ..Fault::new("length", "The request was too long for the model.")
        };
    }
    match status {
        408 => {
            let fault = fault("provider_timeout", "timeout");
            match profile.is_own() {
                true => fault, // it only costs the same time again
                false => second(fault, Change::Nothing, soon()),
            }
        }
        429 => {
            let fault = fault("provider_rate_limited", "rate_limited");
            match after {
                None => second(fault, Change::Nothing, soon()),
                Some(ms) if ms > 60_000.0 => fault,
                Some(ms) => second(
                    fault,
                    Change::Nothing,
                    Duration::from_millis(ms.ceil() as u64),
                ),
            }
        }
        401 | 403 => fault("provider_auth", "auth").for_all(),
        400 | 404 | 422 if lower && is_about_format(body) => {
            let mut fault = fault("provider_invalid_request", "invalid_request");
            fault.format_refused = true;
            second(fault, Change::LowerMode, Duration::ZERO)
        }
        409 | 500.. => second(
            fault("provider_unavailable", "unavailable"),
            Change::Nothing,
            soon(),
        ),
        _ => fault("provider_invalid_request", "invalid_request").for_all(),
    }
}

/// The provider does not take the format in this way.
pub fn is_about_format(body: &str) -> bool {
    re!(r"response_format|json_schema|schema", "i").test(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_secret_in_a_fault() {
        let fault = Fault::new(
            "model_mismatch",
            "The served model is sk-hidden-123456 now.",
        );
        assert_eq!(fault.message, "The served model is [key] now.");
    }

    /// A server can answer anything.
    #[test]
    fn a_completion_without_its_parts() {
        for answer in [
            json!(null),
            json!([]),
            json!("x"),
            json!({}),
            json!({ "choices": [] }),
            json!({ "choices": null }),
            json!({ "choices": [5] }),
        ] {
            let chat = completion_answer(answer);
            let heard = hear("server", Mode::JsonSchemaStrict, "m", &chat).unwrap();
            assert_eq!((&*heard.text, heard.finish), ("", "other"));
        }
    }

    #[test]
    fn when_to_come_again() {
        let wait = |name: &'static str, value: &str| {
            let value = value.to_owned();
            retry_after(move |n| (n == name).then(|| value.clone()))
        };
        assert_eq!(wait("retry-after", "2"), Some(2000.0));
        assert_eq!(wait("retry-after-ms", "15.5"), Some(15.5));
        assert_eq!(wait("retry-after", "-1"), None);
        assert_eq!(
            wait("retry-after", "Wed, 21 Oct 2015 07:28:00 GMT"),
            Some(0.0)
        );
        let later = std::time::SystemTime::now() + Duration::from_secs(30);
        let ms = wait("retry-after", &httpdate::fmt_http_date(later)).unwrap();
        assert!((28_000.0..=30_000.0).contains(&ms), "{ms}");
    }
}
