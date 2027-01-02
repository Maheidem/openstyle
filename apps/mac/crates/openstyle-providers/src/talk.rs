//! A conversation with a language model that writes its answer piece by piece, and that can call tools
//! (`chat/engine.ts` with the AI SDK). Each provider is a small machine without a network: what comes in gives the
//! text, and at the end of each answer the calls. tests/talk.rs gives the same bytes to the AI SDK.

use crate::{
    http,
    profile::Mode,
    prompts::Prompt,
    sampling::Sampling,
    structured::{self, Heard, Role, Turn},
};
use serde_json::{Map, Value, json};

/// The bytes of one answer with all its thoughts, and of one line of it.
const LONGEST: usize = 64 << 20;
const LONGEST_LINE: usize = 4 << 20;

/// What the model can call.
#[derive(Clone, Debug)]
pub struct Tool<'a> {
    pub name: &'a str,
    pub description: &'a str,
    /// JSON Schema.
    pub schema: &'a Value,
}

pub struct Setup<'a> {
    pub provider: &'a str,
    /// The name of the model on the wire.
    pub model: &'a str,
    pub sampling: &'a Sampling,
    /// The most tokens of one answer.
    pub most: u32,
    pub system: &'a str,
    /// The last one is the question.
    pub turns: &'a [Turn],
    pub tools: &'a [Tool<'a>],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    /// `Err`: the model wrote no JSON.
    pub input: Result<Value, String>,
    /// As the model wrote it.
    raw: String,
}

/// A part of an answer, in the order in which it came. The next request has all of them.
#[derive(Clone, Debug)]
enum Part {
    /// With the signature of the provider.
    Thought(String, Option<String>),
    /// Anthropic: a thought that nobody may read.
    Hidden(Value),
    Text(String, Option<String>),
    Call(Call, Option<String>),
}

/// What an answer was, after its last byte.
#[derive(Clone, Debug)]
pub struct Ended {
    pub calls: Vec<Call>,
    pub heard: Heard,
    /// The provider says that something went wrong in the middle.
    pub fault: Option<String>,
}

impl Ended {
    /// It has a text or a call.
    pub(crate) fn is_some(&self) -> bool {
        !self.calls.is_empty() || !self.heard.text.is_empty()
    }
}

/// An answer that still comes.
#[derive(Default)]
struct Now {
    bytes: Vec<u8>,
    /// Of the whole answer.
    size: usize,
    is_over: bool,
    data: Option<String>,
    parts: Vec<Part>,
    /// The place of a call on the wire, and its place in `parts`.
    calls: Vec<(Option<u64>, usize)>,
    /// The fields that come once, in the form of a whole answer.
    whole: Value,
    fault: Option<String>,
}

pub struct Talk {
    provider: String,
    model: String,
    body: Map<String, Value>,
    messages: Vec<Value>,
    now: Now,
    /// For a provider that gives its calls no names.
    count: usize,
}

fn add(to: &mut Map<String, Value>, more: Value) {
    if let Value::Object(more) = more {
        to.extend(more);
    }
}

impl Talk {
    pub fn new(setup: &Setup) -> Self {
        let (provider, model) = (setup.provider, setup.model);
        let prompt = Prompt {
            system: setup.system.into(),
            user: String::new(),
        };
        let body = http::chat_body(provider, model, &prompt, setup.most, setup.sampling);
        let Value::Object(mut body) = body else {
            unreachable!("each body is an object");
        };
        let text = |t: &str| json!({ "type": "text", "text": t });
        let mut messages: Vec<Value> = vec![];
        match provider {
            "anthropic" => {
                for turn in setup.turns {
                    let role = turn.json()["role"].clone();
                    match messages.last_mut().filter(|m| m["role"] == role) {
                        // Two turns of one side are one message.
                        Some(last) => {
                            if let Some(parts) = last["content"].as_array_mut() {
                                parts.push(text(&turn.text));
                            }
                        }
                        None => {
                            messages.push(json!({ "role": role, "content": [text(&turn.text)] }))
                        }
                    }
                }
            }
            "google" => {
                let gemma = model.to_lowercase().starts_with("gemma-");
                let first = setup.turns.iter().position(|t| t.role == Role::User);
                for (at, turn) in setup.turns.iter().enumerate() {
                    let mut parts = vec![json!({ "text": turn.text })];
                    if gemma && first == Some(at) {
                        // It has no system text of its own.
                        parts.insert(0, json!({ "text": format!("{}\n\n", setup.system) }));
                    }
                    let role = match turn.role {
                        Role::User => "user",
                        Role::Assistant => "model",
                    };
                    messages.push(json!({ "role": role, "parts": parts }));
                }
            }
            _ => {
                messages.push(body["messages"][0].clone()); // the system text
                messages.extend(setup.turns.iter().map(|turn| {
                    let mut message = turn.json();
                    if provider == "mistral" && turn.role == Role::User {
                        message["content"] = json!([text(&turn.text)]);
                    }
                    message
                }));
            }
        }
        if provider != "google" {
            body.insert("stream".into(), json!(true));
        }
        if !matches!(provider, "anthropic" | "google" | "groq" | "mistral") {
            let usage = json!({ "include_usage": true });
            body.insert("stream_options".into(), usage);
        }
        if !setup.tools.is_empty() {
            let tools = setup.tools.iter();
            add(
                &mut body,
                match provider {
                    "anthropic" => json!({
                        "tools": tools.map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.schema })).collect::<Value>(),
                        "tool_choice": { "type": "auto" },
                    }),
                    "google" => json!({
                        "tools": [{ "functionDeclarations": tools.map(|t| json!({ "name": t.name, "description": t.description, "parametersJsonSchema": t.schema })).collect::<Value>() }],
                        "toolConfig": { "functionCallingConfig": { "mode": "AUTO" } },
                    }),
                    _ => json!({
                        "tools": tools.map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.schema } })).collect::<Value>(),
                        "tool_choice": "auto",
                    }),
                },
            );
        } else if provider == "server" && !body.contains_key("tool_choice") {
            // Some servers add tools of their own, and the model calls one in the place of an answer.
            body.insert("tool_choice".into(), json!("none"));
        }
        Self {
            provider: provider.into(),
            model: model.into(),
            body,
            messages,
            now: Now::default(),
            count: 0,
        }
    }

    /// The next request.
    pub fn body(&self) -> Value {
        let mut body = self.body.clone();
        let name = match &*self.provider {
            "google" => "contents",
            _ => "messages",
        };
        body.insert(name.into(), self.messages.clone().into());
        body.into()
    }

    /// The model gets no tools any more: it has to answer now.
    pub fn no_more_tools(&mut self) {
        match &*self.provider {
            "google" => {
                self.body["toolConfig"]["functionCallingConfig"]["mode"] = json!("NONE");
            }
            "anthropic" => self.body["tool_choice"] = json!({ "type": "none" }),
            _ => self.body["tool_choice"] = json!("none"),
        }
    }

    /// The same request goes out again.
    pub(crate) fn forget(&mut self) {
        self.now = Now::default();
    }

    /// The path after the address of the provider.
    pub fn path(&self) -> String {
        match &*self.provider {
            "google" => format!("/models/{}:streamGenerateContent?alt=sse", self.model),
            provider => http::chat_path(provider, &self.model),
        }
    }

    /// Some bytes of the answer. Gives the text in them.
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.now.size += bytes.len();
        if self.now.size > LONGEST || self.now.bytes.len() + bytes.len() > LONGEST_LINE {
            self.now.bytes.clear();
            self.now.data = None;
            self.now.is_over = true;
            self.fail("The answer is too long.");
            return String::new();
        }
        self.now.bytes.extend_from_slice(bytes);
        let mut out = String::new();
        let bytes = std::mem::take(&mut self.now.bytes);
        let mut rest = &bytes[..];
        // A line ends with one of the two signs or with both. Only the next byte can say that.
        while let Some(at) = rest.iter().position(|b| matches!(b, b'\n' | b'\r')) {
            let next = rest.get(at + 1);
            if rest[at] == b'\r' && next.is_none() {
                break;
            }
            let both = rest[at] == b'\r' && next == Some(&b'\n');
            self.line(&String::from_utf8_lossy(&rest[..at]), &mut out);
            rest = &rest[at + 1 + usize::from(both)..];
        }
        self.now.bytes = rest.to_vec();
        out
    }

    fn line(&mut self, line: &str, out: &mut String) {
        if line.is_empty() {
            if let Some(data) = self.now.data.take().filter(|d| d != "[DONE]") {
                match serde_json::from_str(&data) {
                    Ok(event) => self.event(&event, out),
                    Err(_) => self.fail("The answer is not complete."),
                }
            }
            return;
        }
        let Some(data) = line.strip_prefix("data:") else {
            return;
        };
        let data = data.strip_prefix(' ').unwrap_or(data);
        match &mut self.now.data {
            Some(all) => {
                all.push('\n');
                all.push_str(data);
            }
            None => self.now.data = Some(data.into()),
        }
    }

    fn fail(&mut self, text: &str) {
        self.now.fault.get_or_insert_with(|| text.into());
    }

    fn event(&mut self, event: &Value, out: &mut String) {
        if let Some(error) = event.get("error").filter(|e| !e.is_null()) {
            let text = error["message"].as_str().or(error.as_str());
            return self.fail(text.unwrap_or("The provider stopped its answer."));
        }
        match &*self.provider {
            "anthropic" => self.anthropic(event, out),
            "google" => self.google(event, out),
            _ => self.chat(event, out),
        }
    }

    fn text(&mut self, text: &str, signature: Option<&str>, out: &mut String) {
        out.push_str(text);
        let signature = signature.map(str::to_owned);
        match self.now.parts.last_mut() {
            Some(Part::Text(all, own)) => {
                all.push_str(text);
                *own = signature.or(own.take());
            }
            _ if text.is_empty() => {}
            _ => self.now.parts.push(Part::Text(text.into(), signature)),
        }
    }

    fn thought(&mut self, text: &str, signature: Option<&str>) {
        let signature = signature.map(str::to_owned);
        match self.now.parts.last_mut() {
            Some(Part::Thought(all, own)) => {
                all.push_str(text);
                *own = signature.or(own.take());
            }
            _ => self.now.parts.push(Part::Thought(text.into(), signature)),
        }
    }

    fn call(&mut self, place: Option<u64>, id: Option<&str>, name: &str, signature: Option<&str>) {
        let filled = id.filter(|i| !i.trim().is_empty());
        self.count += 1;
        let id = filled.map_or_else(|| format!("call_{}", self.count), Into::into);
        self.now.calls.push((place, self.now.parts.len()));
        let call = Call {
            id,
            name: name.into(),
            input: Ok(json!({})),
            raw: String::new(),
        };
        let signature = signature.map(Into::into);
        self.now.parts.push(Part::Call(call, signature));
    }

    fn written(&mut self, at: usize) -> Option<&mut Call> {
        match self.now.parts.get_mut(at) {
            Some(Part::Call(call, _)) => Some(call),
            _ => None,
        }
    }

    /// The form of OpenAI.
    fn chat(&mut self, event: &Value, out: &mut String) {
        let usage = match &*self.provider {
            "groq" => &event["x_groq"]["usage"],
            _ => &event["usage"],
        };
        if !usage.is_null() {
            self.now.whole["usage"] = usage.clone();
        }
        if event["model"].is_string() {
            self.now.whole["model"] = event["model"].clone();
        }
        let first = &event["choices"][0];
        if first["finish_reason"].is_string() {
            self.now.whole["finish"] = first["finish_reason"].clone();
        }
        let delta = &first["delta"];
        for name in ["reasoning", "reasoning_content"] {
            if let Some(thought) = delta[name].as_str().filter(|t| !t.is_empty()) {
                self.thought(thought, None);
            }
        }
        match &delta["content"] {
            Value::String(text) => self.text(text, None, out),
            // Mistral
            Value::Array(all) => {
                for part in all {
                    if let Some(text) = part["text"].as_str() {
                        self.text(text, None, out);
                    }
                    for part in part["thinking"].as_array().into_iter().flatten() {
                        self.thought(part["text"].as_str().unwrap_or_default(), None);
                    }
                }
            }
            _ => {}
        }
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            let (place, id) = (call["index"].as_u64(), call["id"].as_str());
            let id = id.filter(|i| !i.trim().is_empty());
            let name = call["function"]["name"].as_str();
            let name = name.filter(|n| !n.trim().is_empty());
            let known = self.now.calls.iter().rev();
            let known = known
                .filter(|(p, _)| place.is_none() || *p == place)
                .map(|(_, at)| *at)
                .next();
            // Some servers count all their calls as the first one: another id with a name is another call.
            let other = known.is_some_and(|at| {
                let own = self.written(at).map(|c| c.id.clone());
                name.is_some() && id.is_some() && own.as_deref() != id
            });
            let at = match known.filter(|_| !other) {
                Some(at) => at,
                None => {
                    let Some(name) = name else { continue };
                    self.call(place, id, name, None);
                    self.now.parts.len() - 1
                }
            };
            let more = call["function"]["arguments"].as_str().unwrap_or_default();
            if let Some(call) = self.written(at) {
                call.raw.push_str(more);
            }
        }
    }

    fn anthropic(&mut self, event: &Value, out: &mut String) {
        let place = event["index"].as_u64();
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => {
                let message = &event["message"];
                self.now.whole["usage"] = message["usage"].clone();
                self.now.whole["model"] = message["model"].clone();
            }
            "message_delta" => {
                self.now.whole["finish"] = event["delta"]["stop_reason"].clone();
                for (name, value) in event["usage"].as_object().into_iter().flatten() {
                    if !value.is_null() {
                        self.now.whole["usage"][name] = value.clone();
                    }
                }
            }
            "content_block_start" => {
                let block = &event["content_block"];
                match block["type"].as_str().unwrap_or_default() {
                    "text" => {
                        let text = Part::Text(String::new(), None);
                        self.now.parts.push(text);
                    }
                    "thinking" => {
                        let thought = Part::Thought(String::new(), None);
                        self.now.parts.push(thought);
                    }
                    "redacted_thinking" => {
                        self.now.parts.push(Part::Hidden(block.clone()));
                    }
                    "tool_use" => {
                        let name = block["name"].as_str().unwrap_or_default();
                        self.call(place, block["id"].as_str(), name, None);
                        let input = &block["input"];
                        let at = self.now.parts.len() - 1;
                        if input.as_object().is_some_and(|i| !i.is_empty())
                            && let Some(call) = self.written(at)
                        {
                            call.raw = input.to_string();
                        }
                    }
                    _ => {}
                }
            }
            "content_block_delta" => {
                let delta = &event["delta"];
                let text = |name: &str| delta[name].as_str().unwrap_or_default();
                match delta["type"].as_str().unwrap_or_default() {
                    "text_delta" => self.text(text("text"), None, out),
                    "thinking_delta" => self.thought(text("thinking"), None),
                    "signature_delta" => self.thought("", Some(text("signature"))),
                    "input_json_delta" => {
                        let known = self.now.calls.iter().rev().find(|(p, _)| *p == place);
                        if let Some(at) = known.map(|(_, at)| *at)
                            && let Some(call) = self.written(at)
                        {
                            call.raw.push_str(text("partial_json"));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn google(&mut self, event: &Value, out: &mut String) {
        if event["usageMetadata"].is_object() {
            self.now.whole["usage"] = event["usageMetadata"].clone();
        }
        if let Some(why) = event["promptFeedback"]["blockReason"].as_str() {
            self.now.whole["finish"] = json!("PROHIBITED_CONTENT");
            return self.fail(&format!("Google did not take the question ({why})."));
        }
        let first = &event["candidates"][0];
        for part in first["content"]["parts"].as_array().into_iter().flatten() {
            let signature = part["thoughtSignature"].as_str().filter(|s| !s.is_empty());
            if let Some(text) = part["text"].as_str() {
                match part["thought"] == true {
                    true if text.is_empty() => {}
                    true => self.thought(text, signature),
                    false => self.text(text, signature, out),
                }
            }
            let call = &part["functionCall"];
            if let Some(name) = call["name"].as_str() {
                self.call(None, call["id"].as_str(), name, signature);
                let at = self.now.parts.len() - 1;
                if let Some(own) = self.written(at).filter(|_| call["args"].is_object()) {
                    own.raw = call["args"].to_string();
                }
            }
        }
        if first["finishReason"].is_string() {
            self.now.whole["finish"] = first["finishReason"].clone();
        }
    }

    /// The answer is longer than any good one. The rest of its bytes counts for nothing.
    pub fn is_over(&self) -> bool {
        self.now.is_over
    }

    /// The answer has no more bytes. When it has calls, `results` is next.
    pub fn end(&mut self) -> Ended {
        // A lone `\r` ends a line.
        let mut more = String::new();
        if self.now.bytes.last() == Some(&b'\r') {
            let line = std::mem::take(&mut self.now.bytes);
            self.line(&String::from_utf8_lossy(&line[..line.len() - 1]), &mut more);
        }
        // An event without its end: the connection broke. Only the last word of the provider can lack it.
        let rest = std::mem::take(&mut self.now.bytes);
        let rest = String::from_utf8_lossy(&rest);
        let data = self.now.data.take();
        let is_end = |t: &str| t.trim() == "[DONE]";
        let good = match (data.as_deref(), rest.strip_prefix("data:")) {
            (None, None) => rest.trim().is_empty() || rest.starts_with(':'),
            (None, Some(data)) => is_end(data),
            (Some(data), _) => is_end(data) && rest.trim().is_empty(),
        };
        if !good {
            self.fail("The answer is not complete.");
        }
        for part in &mut self.now.parts {
            if let Part::Call(call, _) = part {
                let text = call.raw.trim();
                call.input = match text.is_empty() {
                    true => Ok(json!({})),
                    false => serde_json::from_str(text).map_err(|e| e.to_string()),
                };
            }
        }
        let calls: Vec<Call> = self
            .now
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Call(call, _) => Some(call.clone()),
                _ => None,
            })
            .collect();
        let (whole, finish) = (&self.now.whole, &self.now.whole["finish"]);
        let (mut text, mut thoughts) = (String::new(), String::new());
        for part in &self.now.parts {
            match part {
                Part::Text(t, _) => text += t,
                Part::Thought(t, _) => thoughts += t,
                _ => {}
            }
        }
        // The same reading as for an answer that comes in one piece.
        let answer = match &*self.provider {
            "anthropic" => json!({
                "content": [{ "type": "text", "text": text }, { "type": "thinking", "thinking": thoughts }],
                "stop_reason": finish, "usage": whole["usage"], "model": whole["model"],
            }),
            "google" => json!({
                "candidates": [{ "finishReason": finish, "content": { "parts": [{ "text": text }, { "text": thoughts, "thought": true }] } }],
                "usageMetadata": whole["usage"],
            }),
            _ => json!({
                "choices": [{ "finish_reason": finish, "message": { "content": text, "reasoning": thoughts } }],
                "usage": whole["usage"], "model": whole["model"],
            }),
        };
        let heard = structured::hear(&self.provider, Mode::PromptOnly, &self.model, &answer);
        let mut heard = heard.unwrap_or_default();
        if self.provider == "google" && heard.finish == "stop" && !calls.is_empty() {
            heard.finish = "tool-calls";
        }
        if self.now.fault.is_some() {
            heard.finish = "error";
        }
        Ended {
            calls,
            heard,
            fault: self.now.fault.clone(),
        }
    }

    /// What the tools said, one text for each call. Then the next request can go out.
    pub fn results(&mut self, texts: &[String]) {
        let now = std::mem::take(&mut self.now);
        let own = |call: &Call| match &call.input {
            Ok(input) if input.is_object() => input.clone(),
            _ => json!({}),
        };
        let calls: Vec<&Call> = now
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Call(call, _) => Some(call),
                _ => None,
            })
            .collect();
        let calls = calls.into_iter().zip(texts);
        match &*self.provider {
            "anthropic" => {
                let parts = now.parts.iter().filter_map(|part| match part {
                    // Without its signature, nobody takes it back.
                    Part::Thought(text, Some(signature)) => Some(json!({ "type": "thinking", "thinking": text, "signature": signature })),
                    Part::Hidden(block) => Some(block.clone()),
                    Part::Text(text, _) if !text.is_empty() => Some(json!({ "type": "text", "text": text })),
                    Part::Call(call, _) => Some(json!({ "type": "tool_use", "id": call.id, "name": call.name, "input": own(call) })),
                    _ => None,
                });
                let parts: Value = parts.collect();
                let results: Value = calls
                    .map(|(c, t)| json!({ "type": "tool_result", "tool_use_id": c.id, "content": t }))
                    .collect();
                self.messages.extend([
                    json!({ "role": "assistant", "content": parts }),
                    json!({ "role": "user", "content": results }),
                ]);
            }
            "google" => {
                let signed = |mut part: Value, signature: &Option<String>| {
                    if let Some(signature) = signature {
                        part["thoughtSignature"] = json!(signature);
                    }
                    Some(part)
                };
                // Gemini 3 wants a signature with the first call. This word stands for one that did not come.
                let none = Some("skip_thought_signature_validator".to_owned());
                let wants = http::gemini_signs(&self.model);
                let mut has_one = false;
                let parts = now.parts.iter().filter_map(|part| match part {
                    Part::Thought(text, s) => signed(json!({ "text": text, "thought": true }), s),
                    Part::Text(text, s) if !text.is_empty() => signed(json!({ "text": text }), s),
                    Part::Call(c, s) => {
                        let s = if s.is_none() && wants && !has_one { &none } else { s };
                        has_one |= s.is_some() && *s != none;
                        signed(json!({ "functionCall": { "id": c.id, "name": c.name, "args": own(c) } }), s)
                    }
                    _ => None,
                });
                let parts: Value = parts.collect();
                let results: Value = calls
                    .map(|(c, t)| json!({ "functionResponse": { "id": c.id, "name": c.name, "response": { "name": c.name, "content": t } } }))
                    .collect();
                self.messages.extend([
                    json!({ "role": "model", "parts": parts }),
                    json!({ "role": "user", "parts": results }),
                ]);
            }
            provider => {
                let (mut text, mut thoughts) = (String::new(), String::new());
                let mut written = vec![];
                for part in &now.parts {
                    match part {
                        Part::Text(t, _) => text += t,
                        Part::Thought(t, _) => thoughts += t,
                        Part::Call(c, _) => written.push(json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": own(c).to_string() } })),
                        Part::Hidden(_) => {}
                    }
                }
                let content = match provider {
                    "mistral" if !thoughts.is_empty() => now.parts.iter().filter_map(|part| match part {
                        Part::Text(t, _) => Some(json!({ "type": "text", "text": t })),
                        Part::Thought(t, _) => Some(json!({ "type": "thinking", "thinking": [{ "type": "text", "text": t }], "closed": true })),
                        _ => None,
                    }).collect(),
                    "mistral" | "groq" => json!(text),
                    _ => json!(Some(text).filter(|t| !t.is_empty())),
                };
                let mut message =
                    json!({ "role": "assistant", "content": content, "tool_calls": written });
                if provider == "groq" && !thoughts.is_empty() {
                    message["reasoning"] = json!(thoughts);
                }
                self.messages.push(message);
                for (call, text) in calls {
                    let mut message =
                        json!({ "role": "tool", "tool_call_id": call.id, "content": text });
                    if provider == "mistral" {
                        message["name"] = json!(call.name);
                    }
                    self.messages.push(message);
                }
            }
        }
    }
}
