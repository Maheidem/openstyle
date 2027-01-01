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

/// A real language model answers the questions of Enhance and Summarize in their formats. It needs only
/// the worker and the folder with the model. All names and all words of the meeting are made.
#[tokio::test]
#[ignore = "needs the real worker, a real language model and the GPU"]
async fn real_questions() {
    use openstyle_meetings::enhance::{formats, prompts, summary::Stage};
    use openstyle_providers::{
        gateway::{Answer, Gateway, Halt, Record, Run, Target, Unit},
        http::Http,
        lanes::Lanes,
        local::{Local, Programs},
        pool::Pool,
        profile::{Profile, Registry},
        sampling::{Stored, Task},
        structured::Turn,
    };
    use std::{sync::Mutex, time::Duration};

    struct Book(Mutex<Vec<Record>>);
    impl Run for Book {
        async fn calm(&self) {}
        fn stopped(&self) -> bool {
            false
        }
        fn stop(&self, _: &'static str) {}
        fn place(&self, _: openstyle_providers::gateway::Place, _: bool) {}
        fn starts(&self, _: &str) {}
        fn ends(&self, record: Record) -> Option<(i64, i64)> {
            self.0.lock().unwrap().push(record);
            Some((1, 1))
        }
        fn finished(&self, _: &str) -> Option<Answer> {
            None
        }
    }

    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let id = format!("local-mlx-llm/{}", var("OPENSTYLE_REAL_LLM"));
    let programs = Programs {
        mlx: Some(var("OPENSTYLE_REAL_WORKER").into()),
        models: Some(var("OPENSTYLE_REAL_HF_HOME").into()),
        ..Programs::default()
    };
    let pool = Arc::new(Pool::new(programs.clone(), Local::default()));
    let lanes = Arc::<Lanes>::default();
    let gateway = Gateway::new(Http::new(Duration::ZERO), pool.clone(), lanes, &programs);
    let book = Book(Mutex::default());
    let halt = tokio::sync::watch::Sender::new(Halt::No);
    let lines = |ids: bool| -> Vec<String> {
        let all = [
            (
                "s1",
                "Them 1: we moved the web cluster to cooper netties last week.",
            ),
            (
                "s2",
                "Me: good. Then it is decided: the new plan starts on Friday.",
            ),
            (
                "s3",
                "Them 1: I will send the list of servers to Tom tomorrow.",
            ),
        ];
        let line = |(id, text): (&str, &str)| match ids {
            true => format!("[{id}] {text}"),
            false => text.into(),
        };
        all.map(line).into()
    };
    let ids = ["s1", "s2", "s3"].map(String::from);
    let terms = ["Kubernetes".to_owned()];
    let summary = prompts::Summary {
        language: Some("en"),
        ..Default::default()
    };
    let summary = prompts::summary(&summary, &lines(false), 0, 1);
    let job = |stage| (summary.clone(), prompts::summary_job(stage, 0, 1));
    let overview =
        "The team moved the web cluster to Kubernetes, and the new plan starts on Friday.";
    let correct = (
        prompts::correct(Some("en"), &terms),
        prompts::correct_lines(&lines(true)),
    );
    let title = (
        prompts::title(Some("en"), 8),
        prompts::title_of(overview, None),
    );
    let questions = [
        (
            "correctChunk",
            Task::Enhance,
            correct,
            formats::corrections(&ids),
            "Kubernetes",
        ),
        (
            "summarize",
            Task::Summarize,
            job(Stage::Decisions),
            formats::summary(Stage::Decisions, true, 0),
            "Friday",
        ),
        (
            "summarize",
            Task::Summarize,
            job(Stage::ActionItems),
            formats::summary(Stage::ActionItems, true, 0),
            "Tom",
        ),
        (
            "suggestTitle",
            Task::Summarize,
            title,
            formats::title(true),
            "",
        ),
    ];
    for (node, task, (system, question), format, wanted) in questions {
        let target = Target {
            profile: Profile::new(task, "local-mlx-llm", &id, None, &Registry::NotAsked),
            values: Stored::default().resolve(task, "local-mlx-llm", &id),
            endpoint: None,
            keep: Some(Duration::from_secs(60)),
            limit: Duration::from_secs(300),
        };
        let turns = [Turn::user(question)];
        let unit = Unit {
            key: format.name,
            node,
            system: &system,
            turns: &turns,
            format: &format,
            most: 600,
        };
        let start = Instant::now();
        let answer = gateway.ask(&target, &unit, &book, &halt.subscribe()).await;
        let answer = answer.unwrap_or_else(|f| panic!("{f:?}"));
        println!("{} {:?}\n  {}", format.name, start.elapsed(), answer.value);
        assert!(answer.value.to_string().contains(wanted));
    }
    for record in book.0.lock().unwrap().iter() {
        let heard = record.heard.as_ref().unwrap();
        println!("  {} {:?} {:?}", record.key, heard.served, heard.usage);
        assert!(
            heard.served.as_deref() == Some(&*record.requested) && heard.usage.output > Some(0)
        );
    }
    // A cancel in the middle of an answer, and the next question still works.
    let target = Target {
        profile: Profile::new(
            Task::Enhance,
            "local-mlx-llm",
            &id,
            None,
            &Registry::NotAsked,
        ),
        values: Stored::default().resolve(Task::Enhance, "local-mlx-llm", &id),
        endpoint: None,
        keep: Some(Duration::from_secs(60)),
        limit: Duration::from_secs(300),
    };
    let (format, turns) = (
        formats::tags(),
        [Turn::user(
            "Write two hundred different tags about gardens.",
        )],
    );
    let unit = Unit {
        key: "tags",
        node: "suggestTags",
        system: "Answer with tags.",
        turns: &turns,
        format: &format,
        most: 2_000,
    };
    let receiver = halt.subscribe();
    let (fault, ()) = tokio::join!(gateway.ask(&target, &unit, &book, &receiver), async {
        tokio::time::sleep(Duration::from_millis(700)).await;
        halt.send_replace(Halt::Cancelled);
    });
    assert_eq!(fault.unwrap_err().kind, "cancelled");
    halt.send_replace(Halt::No);
    let turns = [Turn::user("Write one tag about a garden.")];
    let unit = Unit {
        turns: &turns,
        most: 50,
        ..unit
    };
    let start = Instant::now();
    let answer = gateway.ask(&target, &unit, &book, &receiver).await.unwrap();
    println!("after a cancel: {:?} {}", start.elapsed(), answer.value);
    pool.stop().await;
    assert_eq!(children(), Vec::<String>::new());
}
