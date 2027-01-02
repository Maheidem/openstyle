//! What a larger model can call (`chat-tools.ts`): four ways to read, and one to propose a change.

use openstyle_providers::{js, talk};
use serde::Deserialize;
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Clone, Debug, Deserialize)]
pub struct Tool {
    pub name: String,
    pub description: String,
    /// JSON Schema.
    pub schema: Value,
}

static ALL: LazyLock<Vec<Tool>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("tools.json")).expect("the file is part of the app")
});

const CHANGE: &str = "propose_action";
/// For a schema without its own limits. The schemas stay those of the Electron app, because the model reads them.
const ITEMS: f64 = 50.0;
const TEXT: f64 = 4_000.0;

/// `can_change`: the question asks for a change.
pub fn tools(can_change: bool) -> &'static [Tool] {
    let reads = ALL.len() - 1;
    if can_change { &ALL } else { &ALL[..reads] }
}

impl Tool {
    pub fn spec(&self) -> talk::Tool<'_> {
        talk::Tool {
            name: &self.name,
            description: &self.description,
            schema: &self.schema,
        }
    }

    /// The input with only the fields that the tool has. An error is for the model.
    pub fn input(&self, raw: &Value) -> Result<Value, String> {
        let fault = |why: String| format!("Invalid input for tool {}: {why}", self.name);
        let Some(all) = raw.as_object() else {
            return Err(fault("expected an object".into()));
        };
        let fields = self.schema["properties"].as_object();
        let required = self.schema["required"].as_array().into_iter().flatten();
        for name in required.filter_map(Value::as_str) {
            if !all.contains_key(name) {
                return Err(fault(format!("{name} is missing")));
            }
        }
        let known = |name: &str| fields.and_then(|f| f.get(name));
        // A change must be the one that the model means. To forget a field could change another meeting.
        if self.name == CHANGE
            && let Some(name) = all.keys().find(|name| known(name).is_none())
        {
            return Err(fault(format!("there is no field {}", js::first(name, 40))));
        }
        let mut own = all.clone();
        own.retain(|name, _| known(name).is_some());
        for (name, value) in &own {
            check(known(name).unwrap_or(&Value::Null), value)
                .map_err(|why| fault(format!("{name}: {why}")))?;
        }
        Ok(own.into())
    }
}

/// Only what the schemas of these tools use.
fn check(schema: &Value, value: &Value) -> Result<(), String> {
    if let Some(any) = schema["anyOf"].as_array() {
        let mut all = any.iter().map(|one| check(one, value));
        return all.find(Result::is_ok).unwrap_or_else(|| {
            Err("expected a text or null".into()) // the only one of this kind
        });
    }
    let kind = schema["type"].as_str().unwrap_or_default();
    let fits = match kind {
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "number" => value.is_number(),
        "integer" => value.as_f64().is_some_and(|n| n.fract() == 0.0),
        "array" => value.is_array(),
        "null" => value.is_null(),
        _ => true,
    };
    if !fits {
        return Err(format!("expected {kind}"));
    }
    if let Some(all) = schema["enum"].as_array()
        && !all.contains(value)
    {
        return Err(format!("expected one of {}", Value::from(all.clone())));
    }
    let limit = |name: &str| schema[name].as_f64();
    let n = value.as_f64().unwrap_or_default();
    if limit("minimum").is_some_and(|m| n < m) || limit("maximum").is_some_and(|m| n > m) {
        return Err(format!(
            "expected a number from {} to {}",
            schema["minimum"], schema["maximum"]
        ));
    }
    let text = value.as_str().map_or(0, js::len) as f64;
    if limit("minLength").is_some_and(|m| text < m) {
        return Err("the text is too short".into());
    }
    if text > limit("maxLength").unwrap_or(TEXT) {
        return Err("the text is too long".into());
    }
    let items = value.as_array();
    let count = items.map_or(0, Vec::len) as f64;
    let most = limit("maxItems").unwrap_or(ITEMS);
    if count > most {
        return Err(format!("at most {most} items"));
    }
    let mut items = items.into_iter().flatten();
    items.try_for_each(|item| check(&schema["items"], item))
}
