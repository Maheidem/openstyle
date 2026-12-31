//! The resolver of the Electron app and this one get the same random settings.

use openstyle_providers::sampling::Stored;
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
        let sampling = stored.sampling(name("provider"), name("model"));
        let budget = case["budget"].as_u64().unwrap() as u32;
        let found = json!({
            "temperature": sampling.temperature, "top_p": sampling.top_p,
            "max": sampling.budget(budget), "params": sampling.verbatim,
        });
        for key in ["temperature", "top_p", "max", "params"] {
            assert_eq!(found[key], case[key], "{key} of {case:#}");
        }
        kinds.insert(found.to_string());
    }
    println!("{} cases, {} different results", cases.len(), kinds.len());
    assert!(kinds.len() > 1_000);
}
