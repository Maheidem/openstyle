//! The model `notes`: it answers the questions of Enhance and Summarize. The same question always gets the
//! same answer, and some questions get a fault. `notes-<ms>` waits first.

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

fn number(text: &str) -> u64 {
    let step = |n: u64, b: u8| (n ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
    text.bytes().fold(0xcbf2_9ce4_8422_2325, step) >> 7
}

fn inside<'t>(text: &'t str, tag: &str) -> Vec<&'t str> {
    let text = text.split_once(&format!("<{tag}>\n")).map(|(_, t)| t);
    let text = text.and_then(|t| t.split_once(&format!("\n</{tag}>")));
    text.map_or(vec![], |(t, _)| t.lines().collect())
}

/// The word after a cue.
fn after(text: &str, cue: &str) -> Option<String> {
    let word = text.split_once(cue)?.1.split(' ').next()?;
    Some(word.trim_matches(|c: char| !c.is_alphanumeric()).into())
}

fn write(name: &str, system: &str, user: &str, schema: &Value) -> Value {
    let lines = match inside(user, "transcript") {
        lines if lines.is_empty() => inside(system, "transcript"),
        lines => lines,
    };
    let said = |line: &&str| line.split_once(": ").map_or("", |(_, t)| t).to_owned();
    let who = |line: &&str| line.split_once(": ").map_or("", |(w, _)| w).to_owned();
    let with = |cue: &str| {
        lines
            .iter()
            .filter(|l| l.contains(cue))
            .copied()
            .collect::<Vec<_>>()
    };
    match name {
        "correct_chunk" => {
            let fixes = lines.iter().filter_map(|line| {
                let (id, rest) = line.trim_start_matches('[').split_once("] ")?;
                let (label, text) = rest.split_once(": ")?;
                let text = match number(line) % 7 {
                    0 => return None,
                    1 => text.replace("garden", "gardens"),
                    2 => format!("{label}: {}", text.replace("plan", "plans")),
                    3 => "All of it is different now".into(),
                    4 => text.into(),
                    _ => text
                        .replace("cooper netties", "Kubernetes")
                        .replace("teh", "the"),
                };
                let id = if number(text.as_str()).is_multiple_of(11) {
                    "s999"
                } else {
                    id
                };
                Some(json!({ "id": format!("[{id}]"), "text": text }))
            });
            json!({ "corrections": fixes.collect::<Vec<_>>() })
        }
        "identify_speakers" => {
            let labels = &schema["properties"]["speakers"]["items"]["properties"]["label"]["enum"];
            let labels = labels.as_array().cloned().unwrap_or_default();
            let all = lines.iter().enumerate().filter_map(|(i, line)| {
                let id = line.trim_start_matches('[').split_once(']')?.0;
                let text = said(line);
                let (name, kind) = match () {
                    () if text.contains("I am ") => (after(&text, "I am ")?, "name"),
                    () if text.contains("Thanks, ") => (after(&text, "Thanks, ")?, "name"),
                    () if i % 9 == 0 => ("the gardener".into(), "role"),
                    () => return None,
                };
                let own = who(line).rsplit(' ').next().unwrap_or_default().to_owned();
                let label = match labels.contains(&json!(own)) {
                    true => json!(format!("Them {own}")),
                    false => labels[i % labels.len()].clone(),
                };
                let quote: String = text.chars().take(40).collect();
                Some(json!({ "segmentId": id, "quote": quote, "label": label, "kind": kind, "name": name }))
            });
            json!({ "speakers": all.take(4).collect::<Vec<_>>() })
        }
        "summary_decisions" | "summary_open_questions" => {
            let (field, cue) = match name {
                "summary_decisions" => ("decisions", "decided"),
                _ => ("openQuestions", "?"),
            };
            let mut all: Vec<Value> = with(cue).iter().take(4).map(|l| json!({ "quote": said(l), "text": format!("{}.", said(l).trim_end_matches(['.', '?'])) })).collect();
            all.push(json!({ "quote": "nobody said this", "text": "Made up" }));
            json!({ field: all })
        }
        "summary_action_items" => {
            let all = with("I will").into_iter().take(4).map(|l| {
                let n = number(l);
                let owner = [json!(who(&l)), json!("N/A"), Value::Null, json!("Zed")]
                    [(n % 4) as usize]
                    .clone();
                let due = [json!("Friday"), Value::Null][(n / 4 % 2) as usize].clone();
                json!({ "task": said(&l).replace("I will ", ""), "owner": owner, "due": due })
            });
            json!({ "actionItems": all.collect::<Vec<_>>() })
        }
        "summary_action_timing" => {
            let all = inside(user, "tasks");
            let time = |t: &&str| {
                ["after the meeting", "during this call"][usize::from(number(t).is_multiple_of(3))]
            };
            json!({ "timings": all.iter().map(time).collect::<Vec<_>>() })
        }
        "summary_key_points" => {
            let all = lines
                .iter()
                .step_by(3)
                .take(5)
                .map(said)
                .collect::<Vec<_>>();
            json!({ "keyPoints": all })
        }
        "summary_overview" => {
            let n = number(&format!("{system}{user}")) % 100;
            json!({ "overview": format!("The team talked about {n} things. It went well. They meet again.") })
        }
        "meeting_tags" => {
            json!({ "tags": ["Garden", "machine_learning", "web", format!("t{}", number(user) % 9)] })
        }
        "meeting_title" => json!({ "title": format!("\"The plan {}.\"", number(user) % 50) }),
        "folder_description" => {
            let n = number(user) % 40;
            json!({ "description": format!("“The team plans {n} gardens.  It is large. It costs {n} euros! Nobody reads this.”") })
        }
        "folder_standing" => {
            let notes = inside(user, "notes");
            let named = |label: &str| {
                let all = notes.iter().filter_map(|l| {
                    let (names, text) = l
                        .trim_start_matches("- [")
                        .split_once(&format!("] {label}: "))?;
                    let sources = match number(l) % 5 {
                        0 => json!([]),
                        1 => json!([format!("[{names}]"), "M99"]),
                        _ => json!([names]),
                    };
                    Some(json!({ "text": format!("- {text}"), "sources": sources }))
                });
                all.collect::<Vec<_>>()
            };
            let points = notes.iter().step_by(4).take(8);
            json!({ "bullets": points.collect::<Vec<_>>(), "decisions": named("Decision"), "open_questions": named("Open question") })
        }
        // The number is from all of the question: two apps get the same answer only for the same one.
        "person_dossier" => {
            let n = number(&format!("{system}{user}"));
            let item = |i: u64| {
                let sources = match (n + i) % 5 {
                    0 => json!([]),
                    1 => json!(["M1", "[ m2 ]", "M99", "M1"]),
                    2 => json!(["M01", "M0"]),
                    _ => json!([format!("M{}", 1 + i % 3)]),
                };
                json!({ "text": format!("Knows  part {} of {}, and more.", i % 7, n % 1000), "sources": sources })
            };
            let all = |from: u64| (from..from + 9).map(item).collect::<Vec<_>>();
            json!({ "role_summary": format!(" Leads  the work on {}. ", n % 997), "expertise": all(0), "style": all(3), "open_loops_theirs": all(6), "open_loops_yours": all(9) })
        }
        other => panic!("no answer for {other}"),
    }
}

pub fn answer(body: &Value) -> Response {
    let all = body["messages"].as_array().unwrap();
    let text = |m: &Value| m["content"].as_str().unwrap_or_default().to_owned();
    let (system, user) = (text(&all[0]), text(&all[1]));
    let format = &body["response_format"]["json_schema"];
    let name = format["name"].as_str().unwrap_or_default();
    let mut content = write(name, &system, &user, &format["schema"]).to_string();
    let n = number(&format!("{name}{}", body["messages"]));
    let mut finish = "stop";
    if body["model"] == "notes-leaks" {
        finish = "sk-hidden-123456"; // a server that is broken and tells its key
    }
    match n % 29 {
        0 => return (StatusCode::SERVICE_UNAVAILABLE, "busy").into_response(),
        1 => content.truncate(content.len() / 2),
        2 | 3 if content.is_ascii() => {
            content.truncate(content.len() * 2 / 3);
            finish = "length";
        }
        4 => content = json!({ "wrong": 1 }).to_string(),
        _ => {}
    }
    Json(json!({
        "id": "x",
        "object": "chat.completion",
        "created": 1,
        "model": body["model"],
        "choices": [{ "index": 0, "message": { "role": "assistant", "content": content }, "finish_reason": finish }],
        "usage": { "prompt_tokens": system.len() / 4, "completion_tokens": content.len() / 4, "total_tokens": 1 },
    }))
    .into_response()
}
