//! The format of an answer: a JSON Schema for the model, and the check of what it wrote
//! (`workflow/schemas.ts` with zod). The schema is the same text as in the Electron app, because some
//! models read it in the prompt.

use serde_json::{Map, Value, json};

pub struct Format {
    /// Goes on the wire.
    pub name: &'static str,
    /// Only for the record.
    pub version: i64,
    /// The fields of the answer.
    pub shape: Shape,
}

pub enum Shape {
    /// The most characters, and a hint for the model. The check does not count them.
    Text(Option<usize>, Option<&'static str>),
    /// The model sees these values. Another text is no fault here: the caller drops that entry alone.
    /// The function makes the value plain: "[s1]" is "s1".
    Hint(Vec<String>, fn(&str) -> String),
    /// Only these.
    OneOf(&'static [&'static str]),
    /// A text or nothing. The function says which words mean nothing.
    Maybe(Option<usize>, fn(&str) -> bool),
    List(Box<Shape>, Option<usize>),
    Object(Vec<(&'static str, Shape)>),
}

pub fn text(most: Option<usize>) -> Shape {
    Shape::Text(most, None)
}

pub fn list(of: Shape, most: Option<usize>) -> Shape {
    Shape::List(Box::new(of), most)
}

/// What JavaScript calls the type of a value.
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

impl Shape {
    fn json(&self) -> Map<String, Value> {
        let mut out = Map::new();
        let mut add = |key: &str, value: Value| {
            out.insert(key.into(), value);
        };
        match self {
            Self::Text(most, about) => {
                add("type", json!("string"));
                if let Some(about) = about {
                    add("description", json!(about));
                }
                if let Some(most) = most {
                    add("maxLength", json!(most));
                }
            }
            Self::Hint(values, _) => {
                let mut once: Vec<&String> = vec![];
                for value in values {
                    if !once.contains(&value) {
                        once.push(value);
                    }
                }
                add("enum", json!(once));
                add("type", json!("string"));
            }
            Self::OneOf(values) => {
                add("type", json!("string"));
                add("enum", json!(values));
            }
            Self::Maybe(most, _) => {
                let text = Self::Text(*most, None).json();
                add("anyOf", json!([text, { "type": "null" }]));
            }
            Self::List(of, most) => {
                add("type", json!("array"));
                add("items", of.json().into());
                if let Some(most) = most {
                    add("maxItems", json!(most));
                }
            }
            Self::Object(fields) => {
                let all = fields
                    .iter()
                    .map(|(name, s)| ((*name).into(), s.json().into()));
                let names: Vec<&str> = fields.iter().map(|(name, _)| *name).collect();
                add("type", json!("object"));
                add("properties", Value::Object(all.collect()));
                add("required", json!(names));
                add("additionalProperties", json!(false));
            }
        }
        out
    }

    /// The plain value without unknown fields. The faults name only the place and the type, and never
    /// what the model wrote.
    fn check(&self, value: Option<&Value>, at: &str, faults: &mut Vec<String>) -> Value {
        let place = if at.is_empty() { "(root)" } else { at };
        let wanted = match self {
            Self::List(..) => "array",
            Self::Object(_) => "object",
            _ => "string",
        };
        let inner = |name: &str| match at {
            "" => name.into(),
            at => format!("{at}.{name}"),
        };
        match (self, value) {
            (Self::OneOf(all), value) => {
                let text = value.and_then(Value::as_str).filter(|t| all.contains(t));
                if text.is_none() {
                    let all: Vec<String> = all.iter().map(|v| format!("\"{v}\"")).collect();
                    let all = all.join("|");
                    faults.push(format!("{place}: Invalid option: expected one of {all}"));
                }
                json!(text)
            }
            (Self::Maybe(..), Some(Value::Null)) => Value::Null,
            (Self::Maybe(_, nothing), Some(Value::String(t))) => {
                json!(Some(t).filter(|t| !nothing(t)))
            }
            (Self::Text(..), Some(Value::String(t))) => json!(t),
            (Self::Hint(_, plain), Some(Value::String(t))) => json!(plain(t)),
            (Self::List(of, _), Some(Value::Array(all))) => {
                let all = all.iter().enumerate();
                all.map(|(i, v)| of.check(Some(v), &inner(&i.to_string()), faults))
                    .collect()
            }
            (Self::Object(fields), Some(Value::Object(own))) => {
                let one = |(name, shape): &(&str, Shape)| {
                    let value = shape.check(own.get(*name), &inner(name), faults);
                    ((*name).into(), value)
                };
                Value::Object(fields.iter().map(one).collect())
            }
            _ => {
                let found = kind(value);
                faults.push(format!(
                    "{place}: Invalid input: expected {wanted}, received {found}"
                ));
                Value::Null
            }
        }
    }
}

impl Format {
    pub fn schema(&self) -> Value {
        let mut out = Map::new();
        let draft = "http://json-schema.org/draft-07/schema#";
        out.insert("$schema".into(), json!(draft));
        out.extend(self.shape.json());
        out.into()
    }

    /// The answer, or what is wrong with it: for the model, which can then try again.
    pub fn read(&self, value: &Value) -> Result<Value, String> {
        let mut faults = vec![];
        let plain = self.shape.check(Some(value), "", &mut faults);
        if faults.is_empty() {
            return Ok(plain);
        }
        Err(crate::js::first(&faults.join("; "), 500).into())
    }
}
