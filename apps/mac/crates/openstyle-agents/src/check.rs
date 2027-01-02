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
    let mut say = |text: String| wrong.push(at(path, text));
    let fits = match (wants, value) {
        ("integer", Some(Value::Number(n))) => {
            let n = n.as_f64().unwrap_or_default();
            if n.fract() == 0.0 {
                true
            } else {
                say("Invalid input: expected int, received number".into());
                return Value::Null;
            }
        }
        ("integer", _) => false,
        _ => kind(value) == wants,
    };
    if !fits {
        let wants = if wants == "integer" { "number" } else { wants };
        let found = kind(value);
        say(format!("Invalid input: expected {wants}, received {found}"));
    }
    match value {
        Some(Value::Object(given)) if fits => object(schema, given, path, wrong),
        Some(Value::Array(all)) => {
            let mut clean = vec![];
            for (i, one) in all.iter().enumerate().take_while(|_| fits) {
                path.push(i.to_string());
                clean.push(check(&schema["items"], Some(one), path, wrong));
                path.pop();
            }
            let size = size(schema, "array", all.len() as f64);
            wrong.extend(size.map(|text| at(path, text)));
            clean.into()
        }
        // zod looks at the length of each value that has one, also when a list must be there.
        Some(Value::String(text)) => {
            let size = size(schema, "string", text.encode_utf16().count() as f64);
            wrong.extend(size.map(|text| at(path, text)));
            text.as_str().into()
        }
        Some(Value::Number(n)) if fits => {
            let n = n.as_f64().unwrap_or_default();
            if n > SAFE {
                say(format!("Too big: expected int to be <={SAFE}"));
            } else if n < -SAFE {
                say(format!("Too small: expected int to be >=-{SAFE}"));
            }
            wrong.extend(size(schema, "number", n).map(|text| at(path, text)));
            // `2.0` is the whole number 2 for JavaScript.
            (n as i64).into()
        }
        _ => value.cloned().unwrap_or_default(),
    }
}

/// The sentence for a value that is too big or too small.
fn size(schema: &Value, what: &str, count: f64) -> Option<String> {
    let (least, most, have) = match schema["type"].as_str()? {
        "string" => ("minLength", "maxLength", "have"),
        "array" => ("minItems", "maxItems", "have"),
        "integer" if what == "number" => ("minimum", "maximum", "be"),
        _ => return None,
    };
    let unit = match what {
        "string" => " characters",
        "array" => " items",
        _ => "",
    };
    let limit = |key: &str| schema[key].as_f64();
    // The schemas hold the limits of JavaScript for a number without its own ones.
    let own = |limit: &f64| limit.abs() < SAFE;
    let (side, sign, limit) = if let Some(l) = limit(least).filter(|l| own(l) && count < *l) {
        ("small", ">=", l)
    } else if let Some(l) = limit("exclusiveMinimum").filter(|l| count <= *l) {
        ("small", ">", l)
    } else {
        ("big", "<=", limit(most).filter(|l| own(l) && count > *l)?)
    };
    Some(format!(
        "Too {side}: expected {what} to {have} {sign}{limit}{unit}"
    ))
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
            .map(|k| format!("\"{k}\""))
            .collect();
        if !extra.is_empty() {
            let s = if extra.len() > 1 { "s" } else { "" };
            let text = format!("Unrecognized key{s}: {}", extra.join(", "));
            wrong.push(at(path, text));
        }
    }
    Value::Object(clean)
}
