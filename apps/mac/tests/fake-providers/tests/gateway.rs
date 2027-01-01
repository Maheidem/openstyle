//! Questions to a language model on the wire: tries, records, cancel, and the order of the calls.

mod common;

use common::{Fake, LLM, PROGRAM};
use openstyle_providers::{
    format::{Format, Shape, list, text},
    gateway::{Answer, Gateway, Halt, Record, Run, Target, Unit},
    http::{Endpoint, Http, server_base},
    lanes::Lanes,
    local::{Local, Programs},
    pool::{Member, Pool, budget, find, plan},
    profile::{Profile, Registry},
    sampling::{Stored, Task},
    structured::{Fault, Turn},
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::watch;

#[derive(Default)]
struct Book {
    records: Mutex<Vec<Record>>,
    starts: Mutex<Vec<String>>,
    stopped: Mutex<Option<&'static str>>,
    /// A dictation runs.
    busy: Mutex<bool>,
    finished: Option<Value>,
}

impl Run for Book {
    async fn calm(&self) {
        while *self.busy.lock().unwrap() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    fn stopped(&self) -> bool {
        self.stopped.lock().unwrap().is_some()
    }
    fn stop(&self, kind: &'static str) {
        *self.stopped.lock().unwrap() = Some(kind);
    }
    fn place(&self, _: openstyle_providers::gateway::Place, _: bool) {}
    fn starts(&self, key: &str) {
        self.starts.lock().unwrap().push(key.into());
    }
    fn ends(&self, record: Record) -> Option<(i64, i64)> {
        let mut all = self.records.lock().unwrap();
        all.push(record);
        Some((all.len() as i64, all.len() as i64))
    }
    fn finished(&self, _: &str) -> Option<Answer> {
        Some(Answer {
            value: self.finished.clone()?,
            finish_raw: "stop".into(),
            row: Some((7, 1)),
            usage: Default::default(),
            model: "m".into(),
        })
    }
}

impl Book {
    /// The kind of the fault of each record, and of the one before it.
    fn kinds(&self) -> Vec<(Option<&'static str>, Option<&'static str>)> {
        let all = self.records.lock().unwrap();
        all.iter()
            .map(|r| (r.fault.as_ref().map(|f| f.0), r.again))
            .collect()
    }
}

struct Desk {
    fake: Fake,
    gateway: Arc<Gateway>,
    pool: Arc<Pool>,
    lanes: Arc<Lanes>,
    halt: watch::Sender<Halt>,
}

fn desk() -> Desk {
    desk_with(PROGRAM.as_ref())
}

fn desk_with(worker: &std::path::Path) -> Desk {
    desk_of(worker, false)
}

fn desk_of(worker: &std::path::Path, offline: bool) -> Desk {
    let fake = Fake::start();
    let models = [LLM, "mlx-community/gemma-4-E4B-it-qat-4bit"];
    let programs = Programs {
        mlx: Some(worker.into()),
        models: Some(common::hf_home(&models).keep()),
        hub: Some(fake.url.clone()),
        offline,
        ram: Some(64 << 30), // a small Mac has no room for two models
        ..Programs::default()
    };
    let pool = Arc::new(Pool::new(programs.clone(), Local::default()));
    let lanes = Arc::<Lanes>::default();
    let http = Http::new(Duration::from_millis(10));
    let gateway = Gateway::new(http, pool.clone(), lanes.clone(), &programs);
    Desk {
        fake,
        gateway: gateway.into(),
        pool,
        lanes,
        halt: watch::Sender::new(Halt::No),
    }
}

fn format() -> Format {
    Format {
        name: "tags",
        version: 1,
        shape: Shape::Object(vec![("tags", list(text(None), None))]),
    }
}

impl Desk {
    fn target(&self, provider: &str, id: &str) -> Target {
        let local = provider == "local-mlx-llm";
        Target {
            profile: Profile::new(Task::Enhance, provider, id, None, &Registry::NotAsked),
            values: Stored::default().resolve(Task::Enhance, provider, id),
            endpoint: (!local).then(|| Endpoint {
                base: server_base(&self.fake.url),
                key: Some("k".into()),
            }),
            keep: Some(Duration::from_secs(60)),
            limit: Duration::from_secs(20),
        }
    }

    async fn ask(&self, target: &Target, book: &Book, script: Value) -> Result<Answer, Box<Fault>> {
        let turns = [Turn::user(format!("Hi <say>{script}</say>"))];
        let unit = Unit {
            key: "chunk:1",
            node: "correctChunk",
            system: "Be brief.",
            turns: &turns,
            format: &format(),
            most: 100,
        };
        self.gateway
            .ask(target, &unit, book, &self.halt.subscribe())
            .await
    }

    fn sent(&self, path: &str) -> Vec<Value> {
        self.fake
            .seen()
            .into_iter()
            .filter(|r| r["path"] == path)
            .collect()
    }
}

fn good() -> Value {
    json!({ "content": { "tags": ["garden"] } })
}

#[tokio::test]
async fn a_good_answer_and_its_record() {
    let (desk, book) = (desk(), Book::default());
    let target = desk.target("server", "server/s/any");
    let answer = desk.ask(&target, &book, json!([good()])).await.unwrap();
    assert_eq!(answer.value, json!({ "tags": ["garden"] }));
    assert_eq!((answer.row, &*answer.finish_raw), (Some((1, 1)), "stop"));
    let sent = &desk.sent("chat")[0];
    assert_eq!(
        (&sent["key"], &sent["prefix_cache"]),
        (&json!("Bearer k"), &Value::Null)
    );
    assert_eq!(
        sent["body"]["response_format"]["json_schema"]["name"],
        "tags"
    );
    let record = book.records.lock().unwrap()[0].clone();
    assert_eq!(
        (&*record.key, &*record.node, &*record.requested),
        ("chunk:1", "correctChunk", "any")
    );
    assert_eq!(
        record.messages[0],
        json!({ "role": "system", "content": "Be brief." })
    );
    assert_eq!(
        record.messages[1]["content"],
        sent["body"]["messages"][1]["content"]
    );
    assert_eq!(record.parsed, Some(answer.value));
    assert!(record.fault.is_none() && record.again.is_none());
    assert!(!record.params.to_string().contains("Bearer"), "no key");
    assert!(record.finished_at >= record.started_at && record.latency_ms < 5_000);
    assert_eq!(*book.starts.lock().unwrap(), ["chunk:1"]);

    // After a stop of the app, the same question is not asked again. An answer in a wrong format is.
    for (finished, calls) in [(json!({ "tags": ["old"] }), 1), (json!({ "tag": 1 }), 2)] {
        let book = Book {
            finished: Some(finished.clone()),
            ..Book::default()
        };
        let answer = desk.ask(&target, &book, json!([good()])).await.unwrap();
        assert_eq!(answer.value == finished, calls == 1);
        assert_eq!(answer.row == Some((7, 1)), calls == 1);
        assert_eq!(desk.sent("chat").len(), calls);
    }
}

#[tokio::test]
async fn the_second_try() {
    let (desk, book) = (desk(), Book::default());
    let target = desk.target("server", "server/s/any");
    let wrong = json!({ "content": { "tags": "garden" } });
    let answer = desk
        .ask(&target, &book, json!([wrong, good()]))
        .await
        .unwrap();
    assert_eq!(answer.row, Some((2, 2)));
    assert_eq!(
        book.kinds(),
        [(Some("schema"), None), (None, Some("schema"))]
    );
    let sent = desk.sent("chat");
    let last = sent[1]["body"]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()["content"]
        .clone();
    assert_eq!(
        last,
        "Your last reply was not valid. Problem: tags: Invalid input: expected array, received string. Return the corrected JSON only."
    );

    // There is no third one.
    let book = Book::default();
    let fault = desk
        .ask(&target, &book, json!([wrong, wrong, good(), 1]))
        .await
        .unwrap_err();
    assert_eq!(
        (fault.kind, fault.row, fault.sent),
        ("schema", Some((2, 2)), true)
    );

    // The server is busy.
    let book = Book::default();
    let starts = Instant::now();
    let busy = json!({ "status": 503, "content": "no" });
    desk.ask(&target, &book, json!([busy, good(), 2]))
        .await
        .unwrap();
    assert_eq!(
        book.kinds(),
        [
            (Some("provider_unavailable"), None),
            (None, Some("provider_unavailable"))
        ]
    );
    assert!(starts.elapsed() >= Duration::from_secs(1));
}

/// A wrong key is wrong for the whole run: the next question does not go out.
#[tokio::test]
async fn a_fault_for_all() {
    let (desk, book) = (desk(), Book::default());
    let target = desk.target("server", "server/s/any");
    let slow = json!([{ "status": 401, "content": "no", "wait": 100 }]);
    let (first, second) = tokio::join!(desk.ask(&target, &book, slow), async {
        tokio::time::sleep(Duration::from_millis(30)).await;
        desk.ask(&target, &book, json!([good()])).await
    });
    assert_eq!(
        (first.unwrap_err().kind, second.unwrap_err().kind),
        ("provider_auth", "cancelled")
    );
    assert_eq!(*book.stopped.lock().unwrap(), Some("provider_auth"));
    assert_eq!(desk.sent("chat").len(), 1);
    assert_eq!(book.records.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_cancel_ends_at_once() {
    let desk = desk();
    let target = desk.target("server", "server/s/any");
    let slow = json!([{ "content": {}, "wait": 20_000 }]);
    for (halt, kind) in [
        (Halt::Cancelled, "cancelled"),
        (Halt::Deadline, "deadline_exceeded"),
    ] {
        let (running, waiting) = (Book::default(), Book::default());
        desk.halt.send_replace(Halt::No);
        let starts = Instant::now();
        let (a, b, ()) = tokio::join!(
            desk.ask(&target, &running, slow.clone()),
            async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                desk.ask(&target, &waiting, json!([good()])).await
            },
            async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                desk.halt.send_replace(halt);
            }
        );
        assert!(starts.elapsed() < Duration::from_secs(5));
        let (a, b) = (a.unwrap_err(), b.unwrap_err());
        assert_eq!((a.kind, a.sent, a.row), (kind, true, Some((1, 1))));
        // The one that waited was never sent, so it has no record.
        assert_eq!((b.kind, b.sent, b.row), (kind, false, None));
        assert_eq!(
            (running.kinds(), waiting.kinds()),
            (vec![(Some(kind), None)], vec![])
        );
    }
    // In the wait before the second try.
    desk.halt.send_replace(Halt::No);
    let book = Book::default();
    let busy = json!([{ "status": 429, "content": "no" }]);
    let (fault, ()) = tokio::join!(desk.ask(&target, &book, busy), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        desk.halt.send_replace(Halt::Cancelled);
    });
    assert_eq!(
        fault.unwrap_err().message,
        "Cancelled during the retry wait."
    );
    assert_eq!(book.records.lock().unwrap().len(), 1);
}

/// A model of the person would need the same time again. A cloud can be faster the next time.
#[tokio::test]
async fn an_answer_that_does_not_come() {
    let desk = desk();
    let slow = |n: i32| json!([{ "content": {}, "wait": 20_000 }, good(), n]);
    let target = |provider, id| Target {
        limit: Duration::from_millis(300),
        ..desk.target(provider, id)
    };
    let book = Book::default();
    let fault = desk
        .ask(&target("server", "server/s/any"), &book, slow(1))
        .await
        .unwrap_err();
    assert_eq!((fault.kind, book.kinds().len()), ("provider_timeout", 1));
    let book = Book::default();
    desk.ask(&target("groq", "any"), &book, slow(2))
        .await
        .unwrap();
    assert_eq!(
        book.kinds(),
        [
            (Some("provider_timeout"), None),
            (None, Some("provider_timeout"))
        ]
    );
}

/// Some models of llama.cpp only think in a chat. Then the question goes out as a raw completion, and the
/// next one of this step starts there.
#[tokio::test]
async fn the_raw_completion() {
    for (model, templates) in [("any", 1), ("a/swap", 2)] {
        let (desk, book) = (desk(), Book::default());
        let target = desk.target("server", &format!("server/s/{model}"));
        let thinks = json!({ "content": "", "thoughts": "hm", "finish": "length" });
        desk.ask(&target, &book, json!([thinks, good()]))
            .await
            .unwrap();
        assert_eq!(
            book.kinds(),
            [
                (Some("reasoning_leak"), None),
                (None, Some("reasoning_leak"))
            ]
        );
        assert!(!book.stopped(), "the second try is not for nothing");
        assert_eq!(desk.sent("template").len(), templates);
        let body = desk.sent("completion")[0]["body"].clone();
        assert_eq!(body["json_schema"]["required"], json!(["tags"]));
        assert!(body["messages"].is_null() && body["prompt"].as_str().unwrap().starts_with("Hi"));
        desk.ask(&target, &book, json!([good(), 5])).await.unwrap();
        assert_eq!(
            (desk.sent("chat").len(), desk.sent("completion").len()),
            (1, 2)
        );
    }
}

/// A server that does not know the format gets it in the prompt, from then on always.
#[tokio::test]
async fn another_way_to_tell_the_format() {
    let (desk, book) = (desk(), Book::default());
    let target = desk.target("server", "server/s/any");
    let refuses = json!({ "status": 400, "content": "response_format is not supported" });
    desk.ask(&target, &book, json!([refuses, good()]))
        .await
        .unwrap();
    desk.ask(&target, &book, json!([good(), 7])).await.unwrap();
    let sent = desk.sent("chat");
    let strict: Vec<bool> = sent
        .iter()
        .map(|s| !s["body"]["response_format"].is_null())
        .collect();
    assert_eq!(strict, [true, false, false]);
    let system = sent[1]["body"]["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("matches this JSON Schema"));
}

#[tokio::test]
async fn a_question_that_cannot_go_out() {
    let (desk, book) = (desk(), Book::default());
    let mut target = desk.target("server", "server/s/any");
    target.profile.window = Some(120);
    let fault = desk.ask(&target, &book, json!([good()])).await.unwrap_err();
    assert!(fault.kind == "length" && fault.input && !fault.sent);
    target.endpoint = None;
    assert_eq!(
        desk.ask(&target, &book, json!([good()]))
            .await
            .unwrap_err()
            .kind,
        "model_unavailable"
    );
    let absent = desk.target("local-mlx-llm", "local-mlx-llm/gemma-4-26b-a4b-qat-4bit");
    let fault = desk.ask(&absent, &book, json!([good()])).await.unwrap_err();
    assert_eq!(fault.kind, "model_missing");
    assert!(
        fault
            .message
            .starts_with("model_missing|mlx-llm|gemma-4-26b-a4b-qat-4bit|"),
        "{}",
        fault.message
    );
    assert!(book.kinds().is_empty() && book.starts.lock().unwrap().is_empty());
    assert!(desk.sent("chat").is_empty());
}

#[tokio::test]
async fn a_dictation_comes_first() {
    let desk = desk();
    let target = desk.target("server", "server/s/any");
    let book = Book {
        busy: Mutex::new(true),
        ..Book::default()
    };
    let (answer, ()) = tokio::join!(desk.ask(&target, &book, json!([good()])), async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(desk.sent("chat").is_empty());
        *book.busy.lock().unwrap() = false;
    });
    answer.unwrap();
    // The same server under another address is the same place.
    let port = desk.fake.url.rsplit(':').next().unwrap();
    let place = desk
        .lanes
        .urgent(&format!("http://127.0.0.1:{port}"), 1)
        .await;
    let ask = desk.ask(&target, &book, json!([good(), 2]));
    let mut ask = std::pin::pin!(ask);
    assert!(
        tokio::time::timeout(Duration::from_millis(200), &mut ask)
            .await
            .is_err()
    );
    drop(place);
    ask.await.unwrap();
}

/// The model of the dictation stays when the meeting uses another one.
#[tokio::test]
async fn two_local_models() {
    let (desk, book) = (desk(), Book::default());
    desk.pool.pin(Some("local-mlx-llm/gemma-4-e2b-qat-4bit"));
    for id in [
        "gemma-4-e2b-qat-4bit",
        "gemma-4-e4b-qat-4bit",
        "gemma-4-e2b-qat-4bit",
    ] {
        let target = desk.target("local-mlx-llm", &format!("local-mlx-llm/{id}"));
        desk.ask(&target, &book, json!([good()])).await.unwrap();
    }
    let models: Vec<String> = book
        .records
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.requested.clone())
        .collect();
    assert_eq!(models, [LLM, "mlx-community/gemma-4-E4B-it-qat-4bit", LLM]);
    assert!(!desk.pool.loading());
    desk.pool.stop().await;
}

/// The worker would write the answer to its end, and the next dictation would wait for it.
#[tokio::test]
async fn a_cancel_also_ends_the_work_of_a_local_model() {
    let worker = common::worker();
    let (desk, book) = (desk_with(&worker), Book::default());
    let target = desk.target("local-mlx-llm", "local-mlx-llm/gemma-4-e2b-qat-4bit");
    desk.ask(&target, &book, json!([good()])).await.unwrap();
    assert_eq!(common::models(&worker), 1);
    let slow = json!([{ "content": {}, "wait": 20_000 }]);
    let (fault, ()) = tokio::join!(desk.ask(&target, &book, slow.clone()), async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        desk.halt.send_replace(Halt::Cancelled);
    });
    assert_eq!(fault.unwrap_err().kind, "cancelled");
    assert_eq!(common::models(&worker), 0);
    desk.halt.send_replace(Halt::No);
    desk.ask(&target, &book, json!([good(), 2])).await.unwrap();

    // Also when the whole work is dropped: the next use starts another one.
    let before = common::pids(&worker);
    let soon = Duration::from_millis(200);
    assert!(
        tokio::time::timeout(soon, desk.ask(&target, &book, slow))
            .await
            .is_err()
    );
    desk.ask(&target, &book, json!([good(), 3])).await.unwrap();
    let after = common::pids(&worker);
    assert!(after.len() == 1 && after != before, "{before:?} {after:?}");
    desk.pool.stop().await;
}

/// Nobody has to call anything: the work of the model ends with its caller.
#[tokio::test]
async fn a_question_that_is_dropped_stops_its_model() {
    let worker = common::worker();
    let (desk, book) = (desk_with(&worker), Book::default());
    let target = desk.target("local-mlx-llm", "local-mlx-llm/gemma-4-e2b-qat-4bit");
    desk.ask(&target, &book, json!([good()])).await.unwrap();
    let slow = json!([{ "content": {}, "wait": 20_000 }]);
    let soon = Duration::from_millis(200);
    let ask = tokio::time::timeout(soon, desk.ask(&target, &book, slow.clone()));
    assert!(ask.await.is_err());
    let began = Instant::now();
    while common::models(&worker) > 0 {
        assert!(began.elapsed() < Duration::from_secs(3), "it still works");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // A question that only waits for the model takes nothing from the dictation that uses it.
    desk.ask(&target, &book, json!([good(), 2])).await.unwrap();
    let before = common::pids(&worker);
    let model = find("gemma-4-e2b-qat-4bit").unwrap();
    let (used, _) = tokio::join!(
        desk.pool.with(model, None, async |_| {
            tokio::time::sleep(Duration::from_millis(500)).await;
            Ok(())
        }),
        tokio::time::timeout(soon, desk.ask(&target, &book, slow)),
    );
    used.unwrap();
    assert_eq!(common::pids(&worker), before);
    desk.pool.stop().await;
}

/// Between two requests of a dictation its model does nothing. It still keeps its place, also when it is
/// not the chosen model any more.
#[tokio::test]
async fn no_meeting_takes_the_model_of_a_running_dictation() {
    let worker = common::worker();
    let (small, large) = ("gemma-4-e2b-qat-4bit", "gemma-4-e4b-qat-4bit");
    let peak = |id: &str| find(id).unwrap().peak_bytes;
    let room = peak(small) + peak(large) - 1;
    std::fs::write(worker.with_file_name("memory"), room.to_string()).unwrap();
    let (desk, book) = (desk_with(&worker), Book::default());
    let first = desk.pool.reserve(&format!("local-mlx-llm/{small}"));
    let second = desk.pool.reserve(small);
    desk.pool.pin(None);
    let work = async |_| Ok(());
    desk.pool
        .with(find(small).unwrap(), None, work)
        .await
        .unwrap();
    let dictation = common::pids(&worker);
    let meeting = desk.target("local-mlx-llm", &format!("local-mlx-llm/{large}"));
    let refused = desk
        .ask(&meeting, &book, json!([good()]))
        .await
        .unwrap_err();
    assert!(
        refused.message.contains("not_enough_memory"),
        "{}",
        refused.message
    );
    drop(first);
    desk.ask(&meeting, &book, json!([good()]))
        .await
        .unwrap_err();
    assert_eq!(common::pids(&worker), dictation, "one dictation still runs");
    drop(second);
    desk.ask(&meeting, &book, json!([good()])).await.unwrap();
    let after = common::pids(&worker);
    assert!(after.len() == 1 && after != dictation);
    desk.pool.stop().await;
}

#[test]
fn which_models_stay() {
    let one = |id: &str, peak, used| Member {
        id: id.into(),
        peak,
        used,
        busy: false,
        pinned: false,
    };
    let (a, b, c) = (one("a", 5, 1), one("b", 5, 2), one("c", 5, 3));
    let all = [b.clone(), a.clone(), c.clone()];
    assert_eq!(plan(&all, "d", 5, 20), Ok(vec![]));
    assert_eq!(plan(&all, "d", 5, 15), Ok(vec!["a".into()]));
    assert_eq!(plan(&all, "a", 5, 1), Ok(vec![]), "it runs already");
    assert_eq!(
        plan(&all, "d", 50, 10),
        Ok(vec!["a".into(), "b".into(), "c".into()]),
        "alone it may try"
    );
    assert_eq!(plan(&[], "d", 50, -1), Ok(vec![]));
    let pinned = Member { pinned: true, ..a };
    let busy = Member { busy: true, ..b };
    assert_eq!(
        plan(&[pinned, busy, c], "d", 5, 10),
        Err((vec!["a".into(), "b".into()], 15))
    );
    assert_eq!(
        (budget(16 << 30, false) / (1u64 << 30) as f64 * 100.0).round(),
        1135.0
    );
    assert_eq!(
        (budget(32 << 30, true) / (1u64 << 30) as f64 * 100.0).round(),
        2379.0
    );
}

#[tokio::test]
async fn the_limits_of_the_cloud_models() {
    let desk = desk();
    for _ in 0..2 {
        let all = desk.gateway.registry().await.unwrap();
        let profile = Profile::new(Task::Enhance, "groq", "groq/any", None, &Registry::Is(&all));
        assert_eq!((profile.window, profile.most), (Some(1000), Some(50)));
    }
    let seen = desk.sent("registry");
    assert_eq!((seen.len(), &seen[0]["key"]), (1, &Value::Null));
}

/// No answer, another address and an answer without an end. Each one counts for some minutes.
#[tokio::test]
async fn models_dev_that_does_not_answer() {
    for mode in ["registry-gone", "registry-moved", "registry-endless"] {
        let desk = desk();
        desk.fake.hub(mode);
        for _ in 0..5 {
            assert!(desk.gateway.registry().await.is_none(), "{mode}");
        }
        assert_eq!(desk.sent("registry").len(), 1, "{mode}");
    }
    let desk = desk_of(PROGRAM.as_ref(), true);
    assert!(desk.gateway.registry().await.is_none());
    assert!(desk.sent("registry").is_empty(), "nothing goes out");
}
