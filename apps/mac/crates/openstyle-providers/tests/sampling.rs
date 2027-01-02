//! The resolver of the Electron app and this one get the same random settings.

use openstyle_providers::sampling::{Stored, Task, limit};
use serde_json::{Value, json};
use std::{collections::HashSet, process::Command};

#[test]
fn the_same_values_as_the_electron_app() {
    let tool = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/electron-db/sampling.mjs"
    );
    let out = Command::new("node").arg(tool).output().unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    let start = out.stdout.iter().position(|b| *b == b'[').unwrap();
    let text = String::from_utf8_lossy(&out.stdout[start..]);
    let text = &text[text.find("[{\"provider\"").unwrap()..];
    let cases: Vec<Value> = serde_json::from_str(text).unwrap();
    let mut kinds = HashSet::new();
    for case in &cases {
        let own = |key: &str| case["settings"][key].as_str().map(Into::into);
        let stored = Stored {
            presets: own("llm_parameter_presets"),
            links: own("llm_profile_links"),
            migrated: own("llm_profile_links_migrated") == Some(String::from("1")),
            assignments: own("llm_task_assignments"),
            legacy: own("cleanup_sampling"),
        };
        let name = |key: &str| case[key].as_str().unwrap();
        let task = match name("task") {
            "cleanup" => Task::Cleanup,
            "meetingEnhance" => Task::Enhance,
            "meetingChat" => Task::Ask,
            _ => Task::Summarize,
        };
        let all = stored.resolve(task, name("provider"), name("model"));
        let sampling = &all.sampling;
        // The Electron app has a fixed budget for the summary and for Ask. Its calls do not read it.
        let budget = match task {
            Task::Summarize => 4096,
            Task::Ask => 2048,
            _ => case["budget"].as_u64().unwrap() as u32,
        };
        let found = json!({
            "temperature": sampling.temperature, "top_p": sampling.top_p,
            "max": sampling.budget(budget), "params": sampling.verbatim,
            "source": all.source, "dropped": all.dropped, "own": all.own, "own_template": all.own_template,
        });
        for key in [
            "temperature",
            "top_p",
            "max",
            "params",
            "source",
            "dropped",
            "own",
            "own_template",
        ] {
            assert_eq!(found[key], case[key], "{key} of {case:#}");
        }
        kinds.insert(found.to_string());
    }
    println!("{} cases, {} different results", cases.len(), kinds.len());
    assert!(kinds.len() > 1_000);
}

#[test]
fn the_longest_wait_of_a_meeting_call() {
    for (setting, seconds) in [
        (None, 600),
        (Some(""), 600),
        (Some(" 30 "), 30),
        (Some("3600"), 3600),
        (Some("29"), 600),
        (Some("3601"), 600),
        (Some("+60"), 600),
        (Some("6e2"), 600),
        (Some("0060"), 60),
    ] {
        assert_eq!(limit(setting).as_secs(), seconds, "{setting:?}");
    }
}
