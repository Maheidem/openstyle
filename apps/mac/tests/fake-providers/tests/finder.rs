//! The two small models of the search: their download at one commit, their programs, and what goes wrong.

mod common;

use common::{Fake, pids, worker};
use openstyle_providers::{
    data::{DATA, LlmModel},
    finder::{BATCH, Finder, Kind, model},
    http::{Error, Http},
    local::{Local, Programs},
    models::{Models, State},
    pool::{Pool, Shared},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const EMBED: (&str, &str) = ("local-mlx-embed", "embeddinggemma-2-bf16-text");

struct Case {
    dir: tempfile::TempDir,
    fake: Fake,
    worker: PathBuf,
    programs: Programs,
}

impl Case {
    fn new() -> Self {
        let (dir, fake, worker) = (tempfile::tempdir().unwrap(), Fake::start(), worker());
        let programs = Programs {
            mlx: Some(worker.clone()),
            models: Some(dir.path().into()),
            hub: Some(fake.url.clone()),
            ram: Some(64 << 30), // a small Mac has no room for both models
            ..Programs::default()
        };
        Self {
            dir,
            fake,
            worker,
            programs,
        }
    }

    async fn load(&self, models: &Arc<Models>, (provider, id): (&str, &str)) -> State {
        models.download(provider, id).unwrap();
        for _ in 0..4_000 {
            match models.state(provider, id).unwrap() {
                State::Downloading { .. } => tokio::time::sleep(Duration::from_millis(5)).await,
                end => return end,
            }
        }
        panic!("no end")
    }

    async fn ready(&self) -> Finder {
        let models = Arc::new(Models::new(self.programs.clone()));
        let rerank = ("local-mlx-rerank", &*DATA.rerank_model.id);
        assert_eq!(self.load(&models, EMBED).await, State::Ready);
        assert_eq!(self.load(&models, rerank).await, State::Ready);
        self.finder(&self.pool())
    }

    fn pool(&self) -> Shared {
        Arc::new(Pool::new(self.programs.clone(), Local::default()))
    }

    fn finder(&self, pool: &Shared) -> Finder {
        Finder::new(
            Http::new(Duration::ZERO),
            self.programs.clone(),
            pool.clone(),
        )
    }

    fn mode(&self, mode: &str) {
        std::fs::write(self.worker.with_file_name("finder.mode"), mode).unwrap();
    }

    fn calls(&self) -> Vec<String> {
        let calls = std::fs::read_to_string(self.worker.with_file_name("finder.calls"));
        calls.unwrap_or_default().lines().map(Into::into).collect()
    }

    fn repo(&self) -> PathBuf {
        let name = DATA.embed_models[0].hf_id.replace('/', "--");
        self.dir.path().join(format!("hub/models--{name}"))
    }
}

fn texts(all: &[&str]) -> Vec<String> {
    all.iter().map(|t| t.to_string()).collect()
}

#[tokio::test]
async fn a_download_of_one_commit() {
    let case = Case::new();
    let models = Arc::new(Models::new(case.programs.clone()));
    let own = model(EMBED.1).unwrap();
    assert_eq!(models.state(EMBED.0, EMBED.1), Some(State::Missing));

    // Another commit in the folder is not this model, although it is complete.
    let other = case
        .repo()
        .join("snapshots/0123456789abcdef0123456789abcdef01234567");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::create_dir_all(case.repo().join("refs")).unwrap();
    std::fs::write(other.join("model.safetensors"), "x").unwrap();
    std::fs::write(case.repo().join("refs/main"), "0123").unwrap();
    assert!(case.programs.has_model(&own.hf_id));
    assert_eq!(models.state(EMBED.0, EMBED.1), Some(State::Missing));

    case.fake.hub("other-commit");
    let refused = case.load(&models, EMBED).await;
    assert!(
        matches!(&refused, State::Failed(text) if text.contains("is not valid")),
        "{refused:?}"
    );
    assert!(!case.repo().join("blobs").exists(), "no file came");
    models.cancel(EMBED.0, EMBED.1);
    case.fake.hub("ok");
    assert_eq!(case.load(&models, EMBED).await, State::Ready);
    let names = |folder: &Path| {
        let all = std::fs::read_dir(folder).unwrap();
        let mut all: Vec<String> = all
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        all.sort();
        all
    };
    let version = case.repo().join("snapshots").join(&own.revision);
    assert_eq!(
        names(&version),
        ["config.json", "model.safetensors"],
        "only what the model needs"
    );
    let main = std::fs::read_to_string(case.repo().join("refs/main")).unwrap();
    assert_eq!(main, "0123", "an old commit is not `main`");
    assert!(other.join("model.safetensors").exists());
    assert!(models.state("local-mlx-embed", "no such model").is_none());
}

#[tokio::test]
async fn vectors_and_scores() {
    let case = Case::new();
    case.ready().await;
    let pool = case.pool();
    let finder = case.finder(&pool);
    let own = model(EMBED.1).unwrap();
    let many: Vec<String> = (0..BATCH * 2 + 3)
        .map(|i| format!("text number {i}"))
        .collect();
    let vectors = finder.embed(own, Kind::Document, &many).await.unwrap();
    assert_eq!(vectors.len(), many.len());
    // Each vector is that of its text, whatever the order of the answer is.
    for i in [0, 15, 16, 34] {
        let one = finder.embed(own, Kind::Query, &many[i..=i]).await.unwrap();
        assert_eq!(one[0], vectors[i], "{i}");
    }
    assert_ne!(vectors[0], vectors[1]);
    let calls = case.calls();
    let counts: Vec<&str> = calls
        .iter()
        .take(3)
        .map(|c| c.split(' ').nth(1).unwrap())
        .collect();
    assert_eq!(counts, ["16", "16", "3"]);
    assert!(
        calls[0].ends_with("title: none | text: text number 0"),
        "{}",
        calls[0]
    );
    assert!(
        calls[3].ends_with("task: search result | query: text number 0"),
        "{}",
        calls[3]
    );
    assert_eq!(
        finder.embed(own, Kind::Document, &[]).await.unwrap().len(),
        0
    );

    let found = texts(&["the price of the lamp", "nothing", "the lamp"]);
    let scores = finder.rerank("lamp price", &found).await.unwrap();
    assert_eq!(scores, [1.0, 0.0, 0.5]);
    assert_eq!(finder.rerank("lamp", &[]).await.unwrap(), [0.0; 0]);
    assert_eq!(pids(&case.worker).len(), 2, "one program for each");
    pool.stop().await;
    assert_eq!(pids(&case.worker).len(), 0);
}

/// Never a part of the vectors, and never a wrong one in the index.
#[tokio::test]
async fn what_goes_wrong() {
    let case = Case::new();
    let own = model(EMBED.1).unwrap();
    let text = texts(&["one", "two"]);
    let none = case.finder(&case.pool());
    assert!(!none.has(own) && !none.can_rerank());
    let missing = none.embed(own, Kind::Query, &text).await;
    assert!(matches!(missing, Err(Error::Missing(id)) if id == EMBED.1));
    assert!(matches!(
        none.rerank("a", &text).await,
        Err(Error::Missing(_))
    ));
    assert!(
        case.calls().is_empty() && pids(&case.worker).is_empty(),
        "no program starts"
    );

    case.ready().await;
    let pool = case.pool();
    let finder = case.finder(&pool);
    assert!(finder.has(own) && finder.can_rerank());
    for mode in ["short", "missing", "null", "refuse"] {
        case.mode(mode);
        let wrong = finder.embed(own, Kind::Document, &text).await;
        assert!(
            matches!(wrong, Err(Error::Answer(_) | Error::Refused(..))),
            "{mode}: {wrong:?}"
        );
    }
    for mode in ["missing", "refuse"] {
        case.mode(mode);
        assert!(finder.rerank("a", &text).await.is_err(), "{mode}");
    }
    // A program that dies is a new one the next time.
    case.mode("crash");
    assert!(finder.embed(own, Kind::Document, &text).await.is_err());
    case.mode("");
    assert_eq!(
        finder
            .embed(own, Kind::Document, &text)
            .await
            .unwrap()
            .len(),
        2
    );
    finder.warm(own).await.unwrap();
    pool.stop().await;
}

/// They take their memory from the pool of the language models, and a dictation always gets its place.
#[tokio::test]
async fn the_memory_of_this_mac() {
    let mut case = Case::new();
    case.ready().await;
    let (own, text) = (model(EMBED.1).unwrap(), texts(&["one"]));
    let mut all: Vec<&LlmModel> = DATA.llm_models.iter().collect();
    all.sort_by_key(|m| m.peak_bytes);
    let llm = all[0];
    common::add_model(case.dir.path(), &llm.hf_id);
    // Room for the language model, and for nothing beside it.
    let others = (4.65 * (1_u64 << 30) as f64) as u64;
    case.programs.ram = Some(llm.peak_bytes + others + (200 << 20));
    let pool = case.pool();
    let finder = case.finder(&pool);
    let write = || pool.with(llm, Some(Duration::from_secs(60)), async |_| Ok(()));
    let count = || pids(&case.worker).len();

    finder.embed(own, Kind::Document, &text).await.unwrap();
    assert_eq!(count(), 1);
    write().await.unwrap();
    assert_eq!(count(), 1, "the model of the search made room");

    // Also in the middle of its work: that is short, and the language model waits for it.
    case.mode("slow");
    let (found, written) = tokio::join!(finder.embed(own, Kind::Document, &text), async {
        tokio::time::sleep(Duration::from_millis(900)).await;
        write().await
    });
    assert!(found.is_ok() && written.is_ok(), "{found:?} {written:?}");
    assert_eq!(count(), 1);
    case.mode("");

    // The model of the dictation stays, so the search finds no room, and starts nothing.
    pool.pin(Some(&llm.id));
    let before = pids(&case.worker);
    let refused = finder.embed(own, Kind::Document, &text).await;
    assert!(matches!(refused, Err(Error::NoRoom(_))), "{refused:?}");
    assert_eq!(pids(&case.worker), before);

    pool.stop().await;
    assert_eq!(count(), 0);
    for refused in [finder.warm(own).await, write().await] {
        assert!(refused.is_err(), "nothing starts after the end");
    }
    assert!(finder.rerank("one", &text).await.is_err());
    assert_eq!(count(), 0);
}
