//! Checks the input of a tool against its schema, with the sentences of the Electron app (zod).
use serde_json::{Map, Value};

/// The input without the keys that the tool does not know, or the sentence for the agent.
pub fn input(tool: &Value, args: &Value) -> Result<Value, String> {
    let mut wrong = vec![];
    let clean = check(&tool["inputSchema"], Some(args), &mut vec![], &mut wrong);
    if wrong.is_empty() {
        return Ok(clean);
    }
    let name = tool["name"].as_str().unwrap_or_default();
    Err(format!(
        "Input validation error: Invalid arguments for tool {name}: {}",
        wrong.join(", ")
    ))
}

fn at(path: &[String], text: String) -> String {
    match path {
        [] => text,
        _ => format!("{}: {text}", path.join(".")),
    }
}

fn kind(value: Option<&Value>) -> &'static str {
    match value {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

fn check(
    schema: &Value,
    value: Option<&Value>,
    path: &mut Vec<String>,
    wrong: &mut Vec<String>,
) -> Value {
    // The only choice in the schemas is "this or null".
    if let Some([real, _null]) = schema["anyOf"].as_array().map(Vec::as_slice) {
        return match value {
            Some(Value::Null) => Value::Null,
            _ => check(real, value, path, wrong),
        };
    }
    let wants = schema["type"].as_str().unwrap_or_default();
    if let Some(choices) = schema["enum"].as_array() {
        if !value.is_some_and(|v| choices.contains(v)) {
            let all: Vec<_> = choices.iter().map(Value::to_string).collect();
            let text = format!("Invalid option: expected one of {}", all.join("|"));
            wrong.push(at(path, text));
        }
        return value.cloned().unwrap_or_default();
    }
    let size = |what: &str, count: f64, least: &str, most: &str, unit: &str| {
        let say = |side: &str, sign: &str, limit: &Value| {
            format!("Too {side}: expected {what} to {sign}{limit}{unit}")
        };
        let verb = if unit.is_empty() { "be " } else { "have " };
        let limit = |key: &str| schema.get(key).and_then(|l| Some((l, l.as_f64()?)));
        if let Some((l, n)) = limit(least)
            && count < n
        {
            return Some(say("small", &format!("{verb}>="), l));
        }
        if let Some((l, n)) = limit("exclusiveMinimum")
            && count <= n
        {
            return Some(say("small", &format!("{verb}>"), l));
        }
        if let Some((l, n)) = limit(most)
            && count > n
        {
            return Some(say("big", &format!("{verb}<="), l));
        }
        None
    };
    let found = match (wants, value) {
        ("string", Some(Value::String(text))) => size(
            "string",
            text.encode_utf16().count() as f64,
            "minLength",
            "maxLength",
            " characters",
        ),
        ("integer", Some(Value::Number(n))) => {
            let n = n.as_f64().unwrap_or(f64::NAN);
            if n.fract() != 0.0 {
                Some("Invalid input: expected int, received number".into())
            } else if n.abs() > SAFE {
                let (side, sign) = if n > 0.0 { ("big", "<=") } else { ("small", ">=-") };
                Some(format!(
                    "Too {side}: expected int to be {sign}9007199254740991"
                ))
            } else {
                size("number", n, "minimum", "maximum", "")
            }
        }
        ("boolean", Some(Value::Bool(_))) => None,
        ("array", Some(Value::Array(all))) => {
            let mut clean = vec![];
            for (i, one) in all.iter().enumerate() {
                path.push(i.to_string());
                clean.push(check(&schema["items"], Some(one), path, wrong));
                path.pop();
            }
            let size = size("array", all.len() as f64, "minItems", "maxItems", " items");
            wrong.extend(size.map(|text| at(path, text)));
            return clean.into();
        }
        ("object", Some(Value::Object(given))) => {
            return object(schema, given, path, wrong);
        }
        _ => Some(format!(
            "Invalid input: expected {}, received {}",
            if wants == "integer" { "number" } else { wants },
            kind(value)
        )),
    };
    wrong.extend(found.map(|text| at(path, text)));
    match value {
        // `2.0` is the whole number 2 for JavaScript.
        Some(Value::Number(n)) if wants == "integer" && !n.is_i64() => {
            n.as_f64().map(|n| (n as i64).into()).unwrap_or_default()
        }
        _ => value.cloned().unwrap_or_default(),
    }
}

/// The biggest whole number of JavaScript.
const SAFE: f64 = 9_007_199_254_740_991.0;

fn object(
    schema: &Value,
    given: &Map<String, Value>,
    path: &mut Vec<String>,
    wrong: &mut Vec<String>,
) -> Value {
    let none = Map::new();
    let known = schema["properties"].as_object().unwrap_or(&none);
    let needs = schema["required"].as_array();
    let mut clean = Map::new();
    for (key, part) in known {
        let value = given.get(key);
        let needed = needs.is_some_and(|n| n.iter().any(|n| n == key));
        if value.is_none() && !needed {
            continue;
        }
        path.push(key.clone());
        clean.insert(key.clone(), check(part, value, path, wrong));
        path.pop();
    }
    if schema["additionalProperties"] == false {
        let extra: Vec<_> = given
            .keys()
            .filter(|k| !known.contains_key(*k))
            .map(|k| format!("{k:?}"))
            .collect();
        if !extra.is_empty() {
            let s = if extra.len() > 1 { "s" } else { "" };
            let text = format!("Unrecognized key{s}: {}", extra.join(", "));
            wrong.push(at(path, text));
        }
    }
    Value::Object(clean)
}
