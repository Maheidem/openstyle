//! The real MLX worker and real models, by hand: no CI has them.
//!
//!   OPENSTYLE_REAL_WORKER=<program> OPENSTYLE_REAL_HF_HOME=<folder with hub/> \
//!   OPENSTYLE_REAL_WAV=<16 kHz mono WAV of `SPOKEN`> OPENSTYLE_REAL_ASR=<catalog id> \
//!   OPENSTYLE_REAL_LLM=<catalog id> cargo nextest run -p fake-providers --run-ignored only --no-capture real
//!
//! Take the GPU lock first. Synthetic speech only. The worker runs offline: it downloads nothing.
//! Spoken: "um send the quarterly report to Sarah tomorrow at nine thirty a m".

use openstyle_core::{
    Cancel, CoreError, DictationOptions, ModelChoice, ModelKind, OpenstyleCore, Programs,
    SecretStore,
};
use std::{process::Command, sync::Arc, time::Instant};

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: String) -> Result<Option<String>, CoreError> {
        let secret = { None };
        Ok(secret)
    }
    fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
        Ok(())
    }
}

/// The processes that this test started, and theirs.
fn children() -> Vec<String> {
    let me = std::process::id().to_string();
    let out = Command::new("/bin/ps")
        .args(["-axo", "pid=,ppid=,rss=,command="])
        .output();
    let text = String::from_utf8_lossy(&out.unwrap().stdout).into_owned();
    let rows: Vec<Vec<&str>> = text
        .lines()
        .map(|l| l.split_whitespace().collect())
        .collect();
    let mut family = vec![me];
    let mut found = vec![];
    for _ in 0..4 {
        for row in &rows {
            let own = family.iter().any(|p| p == row[1]) && !family.iter().any(|p| p == row[0]);
            if own && row[3] != "/bin/ps" {
                family.push(row[0].into());
                found.push(row.join(" "));
            }
        }
    }
    found
}

#[tokio::test]
#[ignore = "needs the real worker, real models and the GPU"]
async fn real_worker_and_models() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let dir = tempfile::tempdir().unwrap();
    let vec0 = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
    );
    let programs = Programs {
        mlx_worker: Some(var("OPENSTYLE_REAL_WORKER")),
        hf_home: Some(var("OPENSTYLE_REAL_HF_HOME")),
        ..Programs::default()
    };
    let folder = dir.path().to_string_lossy().into_owned();
    let core = OpenstyleCore::new(folder, vec0.into(), programs, Arc::new(NoSecrets)).unwrap();
    for (kind, provider, id) in [
        (ModelKind::Voice, "local-mlx", var("OPENSTYLE_REAL_ASR")),
        (ModelKind::Llm, "local-mlx-llm", var("OPENSTYLE_REAL_LLM")),
    ] {
        let model = ModelChoice {
            provider: provider.into(),
            id: format!("{provider}/{id}"),
            name: id,
        };
        core.set_default_model(kind, model).unwrap();
    }
    let wav = std::fs::read(var("OPENSTYLE_REAL_WAV")).unwrap();
    let run = async |name: &str| {
        let start = Instant::now();
        let done = core
            .dictate(
                wav.clone(),
                DictationOptions::default(),
                Cancel::new(),
                None,
            )
            .await
            .unwrap();
        println!(
            "{name}: {:?}\n  raw:  {}\n  text: {}",
            start.elapsed(),
            done.raw,
            done.text
        );
        println!("  fault: {:?}", done.cleanup_fault);
        done
    };
    // The language is not set: the model finds it.
    let speech = run("speech, first").await;
    assert!(speech.raw.to_lowercase().contains("quarterly report"));
    let row = &core.history("quarterly".into(), None, 1, 0).unwrap().items[0];
    println!("  language: {:?}", row.language);
    core.set_setting("languages".into(), Some(r#"["en"]"#.into()))
        .unwrap();
    core.add_vocabulary("Sarah".into(), None).unwrap();
    run("speech, warm, with a language and a hint").await;
    core.set_setting("llm_cleanup".into(), Some("true".into()))
        .unwrap();
    for name in ["with the cleanup, first", "with the cleanup, warm"] {
        let done = run(name).await;
        assert!(done.llm_model.is_some(), "{:?}", done.cleanup_fault);
        assert!(done.text.contains("9:30"), "{}", done.text);
    }
    let running = children();
    println!("running:\n  {}", running.join("\n  "));
    assert!(running.len() >= 2);
    let start = Instant::now();
    let stop = core.clone();
    tokio::task::spawn_blocking(move || stop.stop())
        .await
        .unwrap();
    println!("stop: {:?}", start.elapsed());
    assert_eq!(children(), Vec::<String>::new());
}

/// The real aligner gives each word of a text its place in the sound. It needs only the worker, the
/// folder with the aligner, and the WAV.
#[tokio::test]
#[ignore = "needs the real worker, the real aligner and the GPU"]
async fn real_aligner() {
    use openstyle_providers::{http::Http, local::Programs, speech::Speech};
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let programs = Programs {
        mlx: Some(var("OPENSTYLE_REAL_WORKER").into()),
        models: Some(var("OPENSTYLE_REAL_HF_HOME").into()),
        ..Programs::default()
    };
    let speech = Speech::new(Http::new(std::time::Duration::ZERO), programs);
    assert!(speech.can_align());
    let wav = std::fs::read(var("OPENSTYLE_REAL_WAV")).unwrap();
    let seconds = (wav.len() - 44) as f64 / 32_000.0;
    let text = "Um, send the quarterly report to Sarah. Tomorrow at nine thirty a m.";
    let start = Instant::now();
    let words = speech.align(&wav, text, "English", None).await.unwrap();
    println!("{:?} for {seconds:.1} s", start.elapsed());
    for w in &words {
        println!("  {:5.2} {:5.2} {}", w.start, w.end, w.text);
    }
    assert_eq!(words.len(), text.split(' ').count());
    assert!(words.windows(2).all(|w| w[0].start <= w[1].start));
    assert!(
        words
            .iter()
            .all(|w| w.start <= w.end && w.end <= seconds + 0.1)
    );
    speech.stop().await;
    assert_eq!(children(), Vec::<String>::new());
}
