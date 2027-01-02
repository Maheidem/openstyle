//! The tools for the agents against the real MCP server of the Electron app (tools/electron-db/mcp.mjs).
use openstyle_agents::{check, tool, tools};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

const MAC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// The real server on the database of this folder.
struct Electron {
    child: Child,
    to: Option<ChildStdin>,
    from: BufReader<ChildStdout>,
}

impl Electron {
    fn start(folder: &Path, mode: &str) -> Self {
        let vec0 = "electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib";
        let mut child = Command::new("node")
            .arg(format!("{MAC}/tools/electron-db/mcp.mjs"))
            .arg(mode)
            // The server looks for models and settings in the home folder.
            .env("HOME", folder)
            .env("OPENSTYLE_DB_PATH", folder.join("openstyle.db"))
            .env("OPENSTYLE_SQLITE_VEC_PATH", format!("{MAC}/../{vec0}"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self {
            to: child.stdin.take(),
            from: BufReader::new(child.stdout.take().unwrap()),
            child,
        }
    }

    fn hear(&mut self) -> Value {
        loop {
            let mut line = String::new();
            assert_ne!(
                self.from.read_line(&mut line).unwrap(),
                0,
                "the server ended"
            );
            if let Some(answer) = line.strip_prefix('\u{1e}') {
                return serde_json::from_str(answer).unwrap();
            }
        }
    }

    /// The text of the answer, and if it is an error.
    fn call(&mut self, tool: &str, args: &Value) -> (String, bool) {
        let to = self.to.as_mut().unwrap();
        writeln!(to, "{}", json!([tool, args])).unwrap();
        let answer = self.hear();
        let text = answer["content"][0]["text"].as_str();
        let text = text.unwrap_or_else(|| panic!("{tool} {args}: {answer}"));
        (text.into(), answer["isError"] == true)
    }
}

impl Drop for Electron {
    fn drop(&mut self) {
        self.to = None;
        let _ = self.child.wait();
    }
}

#[test]
fn the_tools_are_the_ones_of_the_electron_app() {
    let folder = tempfile::tempdir().unwrap();
    let real = Electron::start(folder.path(), "list").hear();
    assert_eq!(real.as_array().unwrap().len(), 50);
    assert_eq!(real, json!(tools()));
}

fn real_part(schema: &Value) -> &Value {
    schema["anyOf"].get(0).unwrap_or(schema)
}

/// A good value with each field.
fn good(schema: &Value) -> Value {
    let schema = real_part(schema);
    if let Some(first) = schema["enum"].get(0) {
        return first.clone();
    }
    match schema["type"].as_str().unwrap() {
        "string" => "ab".into(),
        "integer" => 1.into(),
        "boolean" => false.into(),
        "array" => json!([good(&schema["items"])]),
        _ => {
            let all = schema["properties"].as_object().unwrap();
            all.iter().map(|(k, s)| (k.clone(), good(s))).collect()
        }
    }
}

/// `value` with each other value at each place of the schema.
fn variants(schema: &Value, value: &Value, out: &mut Vec<Value>) {
    let part = real_part(schema);
    let any = [
        json!(null),
        json!(""),
        json!("a"),
        json!("x".repeat(9)),
        json!(0),
        json!(-1),
        json!(1.5),
        json!(2.0),
        json!(51),
        json!(1e300),
        json!(-1e300),
        json!(true),
        json!([]),
        json!({}),
        json!([null, 1]),
    ];
    out.extend(any);
    for (key, unit) in [("maxLength", "🎧"), ("maxLength", "é")] {
        if let Some(most) = part[key].as_u64() {
            // 🎧 counts as two characters in JavaScript.
            let most = most as usize / unit.encode_utf16().count();
            out.extend([json!(unit.repeat(most)), json!(unit.repeat(most + 1))]);
        }
    }
    for key in ["minimum", "maximum"] {
        if let Some(limit) = part[key].as_i64().filter(|l| l.abs() < 1 << 40) {
            out.extend([json!(limit - 1), json!(limit), json!(limit + 1)]);
        }
    }
    if let Some(items) = part.get("items") {
        let one = &value[0];
        if let Some(most) = part["maxItems"].as_u64().filter(|m| *m < 1000) {
            out.push(vec![one.clone(); most as usize + 1].into());
        }
        let mut inner = vec![];
        variants(items, one, &mut inner);
        out.extend(inner.into_iter().map(|v| json!([one, v])));
    }
    let Some(known) = part["properties"].as_object() else {
        return;
    };
    for (key, schema) in known {
        let with = |v: Option<Value>| {
            let mut object = value.as_object().unwrap().clone();
            object.shift_remove(key);
            object.extend(v.map(|v| (key.clone(), v)));
            Value::Object(object)
        };
        out.push(with(None));
        let mut inner = vec![];
        variants(schema, &value[key], &mut inner);
        out.extend(inner.into_iter().map(|v| with(Some(v))));
    }
    let mut more = value.clone();
    more["zz"] = 1.into();
    more["a \"b\""] = 2.into();
    out.push(more);
}

#[test]
fn a_wrong_input_gets_the_sentence_of_the_electron_app() {
    const WRONG: &str = "Input validation error: ";
    let folder = tempfile::tempdir().unwrap();
    let mut real = Electron::start(folder.path(), "call");
    let (mut all, mut wrong, mut other) = (0, 0, vec![]);
    for tool in tools() {
        let name = tool["name"].as_str().unwrap();
        let schema = &tool["inputSchema"];
        let mut cases = vec![];
        variants(schema, &good(schema), &mut cases);
        // MCP gives an object always.
        for args in cases.into_iter().filter(Value::is_object) {
            let (text, _) = real.call(name, &args);
            let real = text.starts_with(WRONG).then_some(text);
            let own = check::input(tool, &args).err();
            all += 1;
            wrong += usize::from(real.is_some());
            if own != real {
                let args: String = args.to_string().chars().take(300).collect();
                other.push(format!("{name} {args}\n  real {real:?}\n  own  {own:?}"));
            }
        }
    }
    println!("{all} inputs, {wrong} wrong");
    let first: Vec<_> = other.iter().take(25).cloned().collect();
    assert!(
        other.is_empty(),
        "{} of {all}:\n{}",
        other.len(),
        first.join("\n")
    );
    assert!(wrong > 1000);
}

#[test]
fn the_check_takes_away_what_the_tool_does_not_know() {
    let tool = tool("list_tags").unwrap();
    let clean = check::input(tool, &json!({ "limit": 2.0, "zz": 1 }));
    assert_eq!(clean, Ok(json!({ "limit": 2 })));
}
