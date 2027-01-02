//! A conversation with each provider against the AI SDK of the Electron app, on made answers: the same requests, the
//! same text and the same calls.

#[path = "../../openstyle-meetings/tests/common/mod.rs"]
mod common;

use common::Random;
use openstyle_ask::tools::tools;
use openstyle_providers::{
    http,
    sampling::Sampling,
    structured::{Role, Turn},
    talk::{Setup, Talk, Tool},
};
use serde_json::{Value, json};

const MODELS: [(&str, &str); 21] = [
    ("openai", "openai/gpt-5-mini"),
    ("openai", "gpt-4o-mini"),
    ("openai", "gpt-5.1"),
    ("groq", "llama-3.3-70b-versatile"),
    ("groq", "groq/qwen/qwen3.8-27b"),
    ("openrouter", "openrouter/openai/gpt-5-mini"),
    ("vercel", "anthropic/claude-haiku-5.5"),
    ("mistral", "mistral/mistral-small-latest"),
    ("mistral", "magistral-small-latest"),
    ("server", "server/s/org/model"),
    ("server", "server/s/gpt-5-mini"),
    ("local-mlx-llm", "local-mlx-llm/gemma-4-26b-a4b-qat-4bit"),
    ("anthropic", "claude-opus-5-5"),
    ("anthropic", "claude-haiku-4-5"),
    ("anthropic", "anthropic/claude-sonnet-5-5"),
    ("anthropic", "claude-3-haiku-20240307"),
    ("google", "google/gemini-3-flash-preview"),
    ("google", "gemini-2.5-flash"),
    ("google", "google/gemini-3.8-pro"),
    ("google", "google/gemma-3-27b-it"),
    ("openrouter", "openrouter/x/y"),
];

enum Piece {
    Thought(Vec<&'static str>),
    Text(Vec<&'static str>),
    Call(String, &'static str, &'static str),
}

/// One answer of a model, as this provider writes it.
fn answer(provider: &str, pieces: &[Piece], r: &mut Random) -> String {
    let end = *r.pick(&["\n", "\r\n"]);
    let mut out = String::new();
    let mut say = |kind: Option<&str>, value: Value| {
        if let Some(kind) = kind {
            out += &format!("event: {kind}{end}");
        }
        out += &format!("data: {value}{end}{end}");
    };
    let has_call = pieces.iter().any(|p| matches!(p, Piece::Call(..)));
    let usage = r.below(5) > 0;
    match provider {
        "anthropic" => {
            let usage = json!({"input_tokens": 10, "output_tokens": 1, "cache_read_input_tokens": r.below(4), "cache_creation_input_tokens": r.below(3)});
            say(
                Some("message_start"),
                json!({"type": "message_start", "message": {"id": "m", "type": "message", "role": "assistant", "content": [], "model": "c", "stop_reason": null, "stop_sequence": null, "usage": usage}}),
            );
            say(Some("ping"), json!({"type": "ping"}));
            for (index, piece) in pieces.iter().enumerate() {
                let start = match piece {
                    Piece::Thought(_) => {
                        json!({"type": "thinking", "thinking": "", "signature": ""})
                    }
                    Piece::Text(_) => json!({"type": "text", "text": ""}),
                    Piece::Call(id, name, _) => {
                        json!({"type": "tool_use", "id": id, "name": name, "input": {}})
                    }
                };
                say(
                    Some("content_block_start"),
                    json!({"type": "content_block_start", "index": index, "content_block": start}),
                );
                let mut deltas: Vec<Value> = match piece {
                    Piece::Thought(all) => all
                        .iter()
                        .map(|t| json!({"type": "thinking_delta", "thinking": t}))
                        .collect(),
                    Piece::Text(all) => all
                        .iter()
                        .map(|t| json!({"type": "text_delta", "text": t}))
                        .collect(),
                    Piece::Call(_, _, args) => {
                        let half = args.len() / 2;
                        [&args[..half], &args[half..]]
                            .iter()
                            .map(|a| json!({"type": "input_json_delta", "partial_json": a}))
                            .collect()
                    }
                };
                if matches!(piece, Piece::Thought(_)) {
                    deltas.push(
                        json!({"type": "signature_delta", "signature": format!("sig{index}")}),
                    );
                }
                for delta in deltas {
                    say(
                        Some("content_block_delta"),
                        json!({"type": "content_block_delta", "index": index, "delta": delta}),
                    );
                }
                say(
                    Some("content_block_stop"),
                    json!({"type": "content_block_stop", "index": index}),
                );
            }
            let why = if has_call {
                "tool_use"
            } else {
                *r.pick(&["end_turn", "max_tokens", "refusal", "stop_sequence"])
            };
            say(
                Some("message_delta"),
                json!({"type": "message_delta", "delta": {"stop_reason": why, "stop_sequence": null}, "usage": {"output_tokens": 9}}),
            );
            say(Some("message_stop"), json!({"type": "message_stop"}));
        }
        "google" => {
            for (at, piece) in pieces.iter().enumerate() {
                let signed = |mut part: Value| {
                    if at % 2 == 0 {
                        part["thoughtSignature"] = json!(format!("sig{at}"));
                    }
                    part
                };
                let parts: Vec<Value> = match piece {
                    Piece::Thought(all) => all
                        .iter()
                        .map(|t| json!({"text": t, "thought": true}))
                        .collect(),
                    Piece::Text(all) => all.iter().map(|t| signed(json!({"text": t}))).collect(),
                    Piece::Call(id, name, args) => vec![signed(
                        json!({"functionCall": {"id": id, "name": name, "args": serde_json::from_str::<Value>(args).unwrap_or(json!({}))}}),
                    )],
                };
                for part in parts {
                    say(
                        None,
                        json!({"candidates": [{"content": {"role": "model", "parts": [part]}}]}),
                    );
                }
            }
            let why = if has_call {
                "STOP"
            } else {
                *r.pick(&["STOP", "MAX_TOKENS", "SAFETY", "OTHER"])
            };
            let mut last = json!({"candidates": [{"content": {"role": "model", "parts": []}, "finishReason": why}]});
            if usage {
                last["usageMetadata"] = json!({"promptTokenCount": 10, "candidatesTokenCount": 4, "thoughtsTokenCount": 3, "totalTokenCount": 17, "cachedContentTokenCount": 2});
            }
            say(None, last);
        }
        _ => {
            let chunk = |delta: Value, why: Option<&str>| json!({"id": "x", "object": "chat.completion.chunk", "created": 1, "model": "m", "choices": [{"index": 0, "delta": delta, "finish_reason": why}]});
            say(
                None,
                chunk(json!({"role": "assistant", "content": ""}), None),
            );
            let mut calls = 0;
            for piece in pieces {
                match piece {
                    Piece::Thought(all) => {
                        for t in all {
                            say(
                                None,
                                match provider {
                                    "mistral" => chunk(
                                        json!({"content": [{"type": "thinking", "thinking": [{"type": "text", "text": t}]}]}),
                                        None,
                                    ),
                                    "groq" => chunk(json!({"reasoning": t}), None),
                                    _ => chunk(json!({"reasoning_content": t}), None),
                                },
                            );
                        }
                    }
                    Piece::Text(all) => all
                        .iter()
                        .for_each(|t| say(None, chunk(json!({"content": t}), None))),
                    Piece::Call(id, name, args) => {
                        say(
                            None,
                            chunk(
                                json!({"tool_calls": [{"index": calls, "id": id, "type": "function", "function": {"name": name, "arguments": ""}}]}),
                                None,
                            ),
                        );
                        let half = args.len() / 2;
                        for part in [&args[..half], &args[half..]] {
                            say(
                                None,
                                chunk(
                                    json!({"tool_calls": [{"index": calls, "function": {"arguments": part}}]}),
                                    None,
                                ),
                            );
                        }
                        calls += 1;
                    }
                }
            }
            let why = if has_call {
                "tool_calls"
            } else {
                *r.pick(&["stop", "length", "content_filter", "odd"])
            };
            let mut last = chunk(json!({}), Some(why));
            let all = json!({"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15, "prompt_tokens_details": {"cached_tokens": 4}});
            match provider {
                _ if !usage => {}
                "groq" => last["x_groq"] = json!({"id": "r", "usage": all}),
                "mistral" => last["usage"] = all.clone(),
                _ => {}
            }
            say(None, last);
            if usage && !matches!(provider, "groq" | "mistral") {
                say(
                    None,
                    json!({"id": "x", "object": "chat.completion.chunk", "created": 1, "model": "m", "choices": [], "usage": all}),
                );
            }
            out += &format!("data: [DONE]{end}{end}");
        }
    }
    out
}

#[test]
fn the_same_conversation_as_the_ai_sdk() {
    let mut r = Random(23);
    let words = [
        "Hi",
        " you",
        "Olá é ",
        "你好\n",
        "- **one**\n",
        " [S1]",
        "\"q\" \\ ",
    ];
    let args = [
        ("search", "{\"query\":\"plan é\"}"),
        ("search", "{\"query\":\"abc\",\"k\":3}"),
        ("list_meetings", "{}"),
        ("list_meetings", ""),
        (
            "read_meeting",
            "{\"meeting_id\":\"m1\",\"part\":\"transcript\"}",
        ),
        ("list_items", "{ \"status\": \"all\" }"),
    ];
    let mut cases = vec![];
    for n in 0..1_260 {
        let (provider, model) = MODELS[n % MODELS.len()];
        let own = matches!(provider, "server" | "local-mlx-llm");
        let sampling = Sampling {
            temperature: [json!(0.35), json!(0), json!(1.4)][r.below(3)].clone(),
            top_p: (!own && r.below(3) == 0).then(|| json!(0.9)),
            floor: None,
            verbatim: match own && r.below(2) == 0 {
                true => json!({"top_k": 5, "temperature": 0.7, "chat_template_kwargs": {"enable_thinking": false}}).as_object().unwrap().clone(),
                false => Default::default(),
            },
        };
        let mut messages = vec![];
        for _ in 0..r.below(4) {
            messages.push((
                ["user", "assistant", "user"][r.below(3)],
                format!("old {}", r.pick(&words)),
            ));
        }
        messages.push(("user", "the question".into()));
        let with = ["", "read", "change"][r.below(3)];
        let steps = 1 + r.below(4);
        let mut answers = vec![];
        for step in 0..steps {
            let mut pieces = vec![];
            for p in 0..r.below(4) {
                let some = |r: &mut Random| {
                    (0..1 + r.below(3))
                        .map(|_| *r.pick(&words))
                        .collect::<Vec<_>>()
                };
                pieces.push(match r.below(3) {
                    // One thought after the other is one for some providers.
                    0 if p == 0 => Piece::Thought(some(&mut r)),
                    _ => Piece::Text(some(&mut r)),
                });
            }
            let goes_on = !with.is_empty() && r.below(3) > 0;
            if goes_on {
                for c in 0..1 + r.below(3) {
                    let (name, args) = *r.pick(&args);
                    pieces.push(Piece::Call(format!("c{step}{c}"), name, args));
                }
            }
            if pieces.is_empty() {
                pieces.push(Piece::Text(vec!["."]));
            }
            answers.push((200, answer(provider, &pieces, &mut r)));
            if !goes_on {
                break;
            }
        }
        let case = json!({
            "provider": provider, "model": model, "temperature": sampling.temperature, "topP": sampling.top_p,
            "sampling": sampling.verbatim, "system": "SYS é", "messages": messages, "most": 321, "tools": with, "steps": steps,
            "answers": answers,
        });

        let wire = match provider {
            "local-mlx-llm" => "hf/gemma-4-26b-a4b-qat-4bit".into(),
            _ => http::wire_model(provider, model),
        };
        let all = tools(with == "change").iter();
        let all: Vec<Tool> = all
            .filter(|_| !with.is_empty())
            .map(|t| Tool {
                name: &t.name,
                description: &t.description,
                schema: &t.schema,
            })
            .collect();
        let turns: Vec<Turn> = messages
            .iter()
            .map(|(role, text)| Turn {
                role: if *role == "user" {
                    Role::User
                } else {
                    Role::Assistant
                },
                text: text.clone(),
            })
            .collect();
        let mut talk = Talk::new(&Setup {
            provider,
            model: &wire,
            sampling: &sampling,
            most: 321,
            system: "SYS é",
            turns: &turns,
            tools: &all,
        });
        let (mut requests, mut text, mut calls) = (vec![], String::new(), vec![]);
        let (mut usage, mut finish) = ([None; 3], "");
        for (_, bytes) in &answers {
            let mut body = talk.body();
            let body_map = body.as_object_mut().unwrap();
            if provider == "groq" {
                // Here its thoughts are off, as in all other work of the app.
                body_map.remove("reasoning_format");
                body_map.remove("reasoning_effort");
            }
            if provider == "server" && with.is_empty() {
                assert_eq!(body_map.remove("tool_choice"), Some(json!("none")));
            }
            requests.push(json!([talk.path(), body]));
            let mut rest = bytes.as_bytes();
            while !rest.is_empty() {
                let (now, next) = rest.split_at(1 + r.below(rest.len().min(90)));
                text += &talk.push(now);
                rest = next;
            }
            let end = talk.end();
            assert_eq!(end.fault, None);
            finish = end.heard.finish;
            let own = [
                end.heard.usage.input,
                end.heard.usage.output,
                end.heard.usage.cached,
            ];
            for (all, own) in usage.iter_mut().zip(own) {
                *all = match (*all, own) {
                    (None, None) => None,
                    (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
                };
            }
            calls.extend(
                end.calls
                    .iter()
                    .map(|c| json!([c.name, c.input.clone().unwrap()])),
            );
            if end.calls.is_empty() {
                break;
            }
            talk.results(
                &end.calls
                    .iter()
                    .map(|c| format!("Result of {}", c.name))
                    .collect::<Vec<_>>(),
            );
        }
        cases.push((vec![case], json!({"requests": requests, "text": text, "calls": calls, "end": [finish, usage[0], usage[1], usage[2]]})));
    }
    let theirs = common::ask_with("talk.mjs", "talk", &cases);
    let mut kinds = std::collections::HashSet::new();
    for ((case, own), theirs) in cases.iter_mut().zip(theirs) {
        common::whole(own);
        let provider = case[0]["provider"].as_str().unwrap();
        let of = format!("{provider} {} {}", case[0]["model"], case[0]["messages"]);
        assert_eq!(theirs["error"], Value::Null, "{of}");
        for key in ["text", "calls", "end"] {
            assert_eq!(
                own[key], theirs[key],
                "{key} {of}\n{:#}",
                case[0]["answers"]
            );
        }
        let (own, theirs) = (
            own["requests"].as_array().unwrap(),
            theirs["requests"].as_array().unwrap(),
        );
        assert_eq!(own.len(), theirs.len(), "{of}");
        for (own, theirs) in own.iter().zip(theirs) {
            let url = theirs["url"].as_str().unwrap();
            assert!(url.ends_with(own[0].as_str().unwrap()), "{url} {}", own[0]);
            let mut body = theirs["body"].clone();
            if provider == "anthropic" {
                // The app waits for the whole call, so it needs no early parts of it.
                let tools = body["tools"].as_array_mut().into_iter().flatten();
                tools.for_each(|t| _ = t.as_object_mut().unwrap().remove("eager_input_streaming"));
            }
            let names = body.as_object().unwrap().keys();
            // There the instructions get lost when the first message is an answer.
            let lost = of.contains("gemma-3") && case[0]["messages"][0][0] == "assistant";
            for name in names.chain(own[1].as_object().unwrap().keys()) {
                if lost && name == "contents" {
                    assert!(own[1][name][1].to_string().contains("SYS é"));
                    continue;
                }
                assert_eq!(own[1][name], body[name], "{name} {of}");
            }
            kinds.insert(body.to_string());
        }
    }
    println!(
        "{} conversations, {} different requests",
        cases.len(),
        kinds.len()
    );
    assert!(kinds.len() > 1_500);
}

/// A server that never ends its line, or its answer.
#[test]
fn a_stream_without_measure() {
    let sampling = Sampling {
        temperature: json!(0),
        top_p: None,
        floor: None,
        verbatim: Default::default(),
    };
    let setup = Setup {
        provider: "server",
        model: "m",
        sampling: &sampling,
        most: 9,
        system: "",
        turns: &[],
        tools: &[],
    };
    let line = vec![b'x'; 1 << 20];
    let event = format!("data: {{\"choices\":[]}}\n\n{}", ": ping\n".repeat(150_000));
    for (part, most) in [(&line[..], 8), (event.as_bytes(), 80)] {
        let mut talk = Talk::new(&setup);
        let count = (0..200).take_while(|_| {
            talk.push(part);
            !talk.is_over()
        });
        assert!(count.count() < most);
        assert_eq!(talk.end().fault.as_deref(), Some("The answer is too long."));
    }
}

/// The connection ends in the middle of an event. That is no complete answer.
#[test]
fn a_stream_without_its_end() {
    let part = r#"data: {"choices":[{"delta":{"content":"Hi"}}]}"#;
    let last = r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#;
    let talk = |bytes: &str| {
        let sampling = Sampling {
            temperature: json!(0),
            top_p: None,
            floor: None,
            verbatim: Default::default(),
        };
        let mut talk = Talk::new(&Setup {
            provider: "server",
            model: "m",
            sampling: &sampling,
            most: 9,
            system: "",
            turns: &[],
            tools: &[],
        });
        let text = talk.push(bytes.as_bytes());
        (text, talk.end().fault.is_some())
    };
    let hi = |is_bad| ("Hi".to_string(), is_bad);
    let good = format!("{part}\n\n{last}\n\n");
    for end in [
        "",
        "data: [DONE]\n\n",
        "data: [DONE]\n",
        "data: [DONE]",
        "data:[DONE]\r",
        ": ping",
        "\n",
    ] {
        assert_eq!(talk(&format!("{good}{end}")), hi(false), "{end:?}");
    }
    for end in [
        "data",
        "data: ",
        "data: {\"choi",
        "event: x",
        &format!("{last}\n"),
        last,
        &format!("{last}\ndata"),
        "data: [DONE]\ndata: x\n",
    ] {
        assert_eq!(talk(&format!("{good}{end}")), hi(true), "{end:?}");
    }
    // Each cut in the last event.
    for at in 1..last.len() + 1 {
        let (_, is_bad) = talk(&format!("{part}\n\n{}", &last[..at]));
        assert!(is_bad, "{}", &last[..at]);
    }
}
