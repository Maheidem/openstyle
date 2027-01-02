//! The search through the API of Swift, with false models: the index that keeps itself fresh, and the same
//! places as the Electron app. All texts are made.

mod common;

use common::{Fake, pids, worker};
use openstyle_core::{
    search::{Ask, Scope, Way, Within},
    *,
};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

const MODEL: &str = "embeddinggemma-2-bf16-text";
const SUBJECTS: [&str; 12] = [
    "the price of the lamp",
    "o farol de Lisboa",
    "the release on Friday",
    "a segunda versão do contrato",
    "the numbers from March",
    "les clés du bureau",
    "the garden and the gate",
    "das Angebot für Søren",
    "the budget for the second year",
    "uma reunião com a equipe",
    "the 3.5 percent of Dr. Souza",
    "会議は金曜日です。予算を見ます。",
];

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: String) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    fn set(&self, _: String, _: Option<String>) -> Result<(), CoreError> {
        Ok(())
    }
}

struct Random(u64);
impl Random {
    fn pick<'t, T>(&mut self, from: &'t [T]) -> &'t T {
        &from[self.below(from.len())]
    }
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn text(&mut self, parts: usize) -> String {
        let all = (0..1 + self.below(parts)).map(|_| {
            let words = [
                "We talk about",
                "Falamos sobre",
                "And then",
                "Nobody knows",
                "\"Yes\", and",
            ];
            let end = [". ", "? ", ", ", ".\n", " "][self.below(5)];
            format!("{} {}{end}", words[self.below(5)], SUBJECTS[self.below(12)])
        });
        all.collect()
    }
}

struct Case {
    dir: tempfile::TempDir,
    fake: Fake,
    worker: PathBuf,
    core: Arc<OpenstyleCore>,
}

fn text(path: impl AsRef<Path>) -> String {
    path.as_ref().to_string_lossy().into_owned()
}

impl Case {
    fn new() -> Self {
        let (dir, fake, worker) = (tempfile::tempdir().unwrap(), Fake::start(), worker());
        let programs = Programs {
            mlx_worker: Some(text(&worker)),
            hf_home: Some(text(dir.path().join("hf"))),
            false_cloud: Some(format!("{}/v1", fake.url)),
            ..Programs::default()
        };
        Self::of(dir, fake, worker, programs)
    }

    fn of(dir: tempfile::TempDir, fake: Fake, worker: PathBuf, programs: Programs) -> Self {
        let vec0 = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
        );
        let data = text(dir.path().join("data"));
        let core = OpenstyleCore::new(data, vec0.into(), programs, Arc::new(NoSecrets)).unwrap();
        Self {
            dir,
            fake,
            worker,
            core,
        }
    }

    /// The app starts again with the same data.
    fn again(&mut self) {
        let programs = Programs {
            mlx_worker: Some(text(&self.worker)),
            hf_home: Some(text(self.dir.path().join("hf"))),
            false_cloud: Some(format!("{}/v1", self.fake.url)),
            ..Programs::default()
        };
        let vec0 = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
        );
        let data = text(self.dir.path().join("data"));
        self.core = OpenstyleCore::new(data, vec0.into(), programs, Arc::new(NoSecrets)).unwrap();
    }

    fn file(&self) -> PathBuf {
        self.dir.path().join("data/openstyle-native.sqlite")
    }

    fn sql_in(&self, file: &Path, sql: &str) -> String {
        let mut child = Command::new("/usr/bin/sqlite3")
            .args(["-json", "-cmd", ".timeout 5000"])
            .arg(file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let sql = format!("PRAGMA trusted_schema = ON; PRAGMA foreign_keys = ON;\n{sql}");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(sql.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    }
    fn sql(&self, sql: &str) -> String {
        self.sql_in(&self.file(), sql)
    }

    async fn load(&self, provider: &str, id: &str) {
        self.core
            .download_model(provider.into(), id.into())
            .unwrap();
        let repo = self.dir.path().join("hf/hub");
        let name = if provider.ends_with("embed") {
            "embeddinggemma"
        } else {
            "Reranker"
        };
        for _ in 0..2_000 {
            let there = std::fs::read_dir(&repo).into_iter().flatten().flatten();
            let there = there.filter(|e| e.file_name().to_string_lossy().contains(name));
            let snapshots = there.flat_map(|e| {
                std::fs::read_dir(e.path().join("snapshots"))
                    .into_iter()
                    .flatten()
                    .flatten()
            });
            if snapshots
                .into_iter()
                .any(|s| s.path().join("model.safetensors").exists())
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("{id} does not come");
    }

    /// With the model of the search.
    async fn ready(&self) {
        self.load("local-mlx-embed", MODEL).await;
        self.core
            .use_search_model(Some(MODEL.into()))
            .await
            .unwrap();
    }

    async fn until(&self, what: &str, good: impl Fn(&SearchStatus) -> bool) -> SearchStatus {
        for _ in 0..1_500 {
            let status = self.core.search_status().unwrap();
            if good(&status) {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{what}: {:?}", self.core.search_status());
    }

    /// The requests to the model of the search, without those that only ask.
    fn embedded(&self) -> Vec<String> {
        let calls =
            std::fs::read_to_string(self.worker.with_file_name("finder.calls")).unwrap_or_default();
        let _ = std::fs::write(self.worker.with_file_name("finder.calls"), "");
        calls
            .lines()
            .filter(|l| l.contains("title: none"))
            .map(Into::into)
            .collect()
    }
    fn mode(&self, mode: &str) {
        std::fs::write(self.worker.with_file_name("finder.mode"), mode).unwrap();
    }

    async fn ask(&self, question: &str, within: MeetingsIn) -> Vec<SearchHit> {
        self.core
            .search_meetings(question.into(), within, vec![], 10)
            .await
            .unwrap()
    }

    /// Meetings with texts, tags, folders and summaries.
    fn fill(&self, count: usize) {
        let mut random = Random(9);
        let mut sql = String::from(
            "BEGIN; INSERT INTO meeting_folders (id, name, parent_id, created_at, updated_at) VALUES ('work', 'Work', NULL, 1, 1), ('inner', 'Inner', 'work', 1, 1), ('home', 'Home', NULL, 1, 1);
             INSERT INTO tags (id, name, created_at) VALUES ('t1', 'money', 1), ('t2', 'urgent', 1);\n",
        );
        let quoted = |t: &str| format!("'{}'", t.replace('\'', "''"));
        for m in 0..count {
            let folder = ["NULL", "'work'", "'inner'", "'home'"][m % 4];
            let title = if m % 5 == 4 {
                "NULL".into()
            } else {
                quoted(&format!("Talk {m}: {}", SUBJECTS[m % 12]))
            };
            let language = ["NULL", "'en'", "'pt'", "'auto'", "'ja'"][m % 5];
            sql += &format!(
                "INSERT INTO meetings (id, title, status, started_at, created_at, folder_id, language) VALUES ('m{m:02}', {title}, 'summarized', {}, 5, {folder}, {language});\n",
                m * 1_000
            );
            for s in 0..1 + random.below(40) {
                let long = if random.below(15) == 0 { 70 } else { 3 };
                let (own, better) = (random.text(long), random.below(3) == 0);
                let better = if better {
                    quoted(&random.text(3))
                } else {
                    "NULL".into()
                };
                let source = ["'mic'", "'system'"][random.below(2)];
                sql += &format!(
                    "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, enhanced_text, status) VALUES ('m{m:02}:{s}', 'm{m:02}', {source}, {s}, {}, {}, {}, {better}, 'ok');\n",
                    s * 9_000,
                    s * 9_000 + 8_000,
                    quoted(&own)
                );
            }
            if m % 3 == 0 {
                sql += &format!(
                    "INSERT INTO meeting_summaries (meeting_id, markdown, created_at) VALUES ('m{m:02}', {}, 1);\n",
                    quoted(&format!("# Summary\n\n{}", random.text(50)))
                );
            }
            for (n, tag) in [(2, "t1"), (7, "t2")] {
                if m % n == 0 {
                    sql += &format!(
                        "INSERT INTO meeting_tags (meeting_id, tag_id, source, created_at) VALUES ('m{m:02}', '{tag}', 'user', 1);\n"
                    );
                }
            }
        }
        self.sql(&(sql + "COMMIT;"));
    }

    /// Also speakers, guests, summaries with tasks and the name of the owner.
    fn fill_ask(&self) {
        let mut random = Random(77);
        let quoted = |t: &str| format!("'{}'", t.replace('\'', "''"));
        let names = [
            "Ana Souza",
            "Søren Lind",
            "  Zoe ",
            "Élodie",
            "Bo",
            "ana  souza",
        ];
        let mut sql = String::from(
            "INSERT INTO settings (key, value) VALUES ('owner_name', ' Dora '); UPDATE meeting_folders SET description = 'All about  the offers. ' || hex(zeroblob(90)) WHERE id = 'work'; UPDATE meetings SET started_at = 1790000000000 + rowid * 86400000 * 3, duration_ms = CASE rowid % 3 WHEN 0 THEN NULL ELSE rowid * 100000 END WHERE rowid % 7 <> 2; UPDATE meeting_segments SET speaker_label = '1' WHERE source = 'system' AND idx % 3 = 0; UPDATE meeting_segments SET speaker_label = '2' WHERE source = 'system' AND idx % 3 = 1; UPDATE meeting_segments SET status = 'empty' WHERE idx % 11 = 5; UPDATE meeting_segments SET end_ms = end_ms + 60000, start_ms = start_ms + 60000 WHERE idx > 9; UPDATE meeting_segments SET start_ms = NULL, end_ms = NULL WHERE rowid % 37 = 5; UPDATE meeting_segments SET start_ms = NULL WHERE rowid % 41 = 7;",
        );
        for m in 0..24 {
            for (label, into) in [
                ("1", None),
                ("2", (m % 5 == 0).then_some("1")),
                ("3", Some("2")),
            ] {
                let name = if random.below(4) == 0 {
                    "NULL".into()
                } else {
                    quoted(random.pick(&names))
                };
                let into = into.map_or("NULL".into(), quoted);
                sql += &format!(
                    "INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, merged_into, updated_at) VALUES ('m{m:02}', '{label}', {name}, {into}, 1);"
                );
            }
            let guests = json!([{"name": random.pick(&names), "email": "x@example.com"}, {"name": " ", "email": "guest@example.com"}, 3]);
            if m % 2 == 0 {
                sql += &format!(
                    "UPDATE meetings SET calendar_attendees = {} WHERE id = 'm{m:02}';",
                    quoted(&guests.to_string())
                );
            }
            if m % 4 != 1 {
                let list =
                    |r: &mut Random| (0..r.below(4)).map(|_| json!(r.text(9))).collect::<Value>();
                let tasks: Value = (0..random.below(4)).map(|n| json!({"task": format!("Do {n} {}", random.text(5)), "owner": ([None, Some(*random.pick(&names))][random.below(2)]), "due": ([None, Some("Friday")][random.below(2)])})).collect();
                let summary = json!({"overview": random.text(60), "keyPoints": list(&mut random), "decisions": list(&mut random), "openQuestions": list(&mut random), "actionItems": tasks});
                sql += &format!(
                    "INSERT OR REPLACE INTO meeting_summaries (meeting_id, summary_json, markdown, created_at) VALUES ('m{m:02}', {}, '# Old  text', 1);",
                    quoted(&summary.to_string())
                );
            }
        }
        self.sql(&format!("BEGIN; {sql} COMMIT;"));
    }

    /// The code of the Electron app on a copy of the database.
    fn electron(&self, file: &Path, mode: &str, questions: &[Value]) -> Vec<Value> {
        let tool = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/electron-db/search.mjs"
        );
        let mut child = Command::new("node")
            .args([tool, &text(file), mode])
            .env("TMPDIR", std::env::temp_dir())
            .env(
                "HF_HOME",
                std::env::var("OPENSTYLE_REAL_HF_HOME")
                    .map_or(self.dir.path().join("hf"), Into::into),
            )
            .env("HF_HUB_OFFLINE", "1")
            .env("OPENSTYLE_MLX_EMBED_WORKER", &self.worker)
            .env("OPENSTYLE_MLX_RERANK_WORKER", &self.worker)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("node");
        let input: String = questions.iter().map(|q| format!("{q}\n")).collect();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let out = String::from_utf8(out.stdout).unwrap();
        let lines = out.lines().filter_map(|l| l.strip_prefix('\u{1e}'));
        lines.map(|l| serde_json::from_str(l).unwrap()).collect()
    }
}

/// Open items that an agent wrote.
const LEDGER: &str = "INSERT INTO ledger_meetings (meeting_id, writer_model, marks, written_at) VALUES ('m01', 'x', 2, 1);
        INSERT INTO ledger_items (id, folder_id, kind, text, first_meeting_id, created_at) VALUES ('i1', 'work', 'action', 'Send the offer', 'm01', 1), ('i2', 'work', 'question', 'Who pays?', 'm01', 2), ('i3', 'work', 'decision', 'We ship', 'm05', 3);
        INSERT INTO ledger_marks (id, item_id, meeting_id, meeting_date, status, owner, reason, blocked_by, quote, quote_ok, writer_model, written_at) VALUES ('k1', 'i1', 'm01', 5, 'open', 'Ana Souza', 'late', NULL, 'q', 1, 'x', 1), ('k2', 'i1', 'm05', 9, 'changed', NULL, 'new', 'Bo', 'q', 0, 'x', 1), ('k3', 'i2', 'm01', 9, 'raised', NULL, NULL, NULL, 'q', 1, 'x', 1), ('k4', 'i3', 'm05', 2, 'done', NULL, NULL, NULL, 'q', 1, 'x', 1);";

/// All but the time.
const INDEX: &str = "SELECT c.meeting_id, ordinal, kind, segment_ids, char_start, char_end, start_ms, end_ms, token_estimate, text_hash, model_id
    FROM meeting_chunks c ORDER BY 1, 2;
  SELECT meeting_id, model_id, source_hash, folder_key, chunk_count, error_kind, attempts FROM meeting_index_state ORDER BY 1;";

#[tokio::test(flavor = "multi_thread")]
async fn the_same_as_the_electron_app() {
    let case = Case::new();
    case.fill(24);
    let copy = case.dir.path().join("copy.db");
    case.sql(&format!("VACUUM INTO '{}';", text(&copy)));
    case.load("local-mlx-rerank", "qwen3-reranker-0.6b").await;
    case.ready().await;
    case.until("the index", |s| s.ready == 24).await;
    case.sql_in(
        &copy,
        &format!("INSERT INTO settings (key, value) VALUES ('search_embedding_model', '{MODEL}');"),
    );
    let done = case.electron(&copy, "index", &[]);
    assert!(done.iter().all(|d| d[1] == "indexed"), "{done:?}");
    let (own, theirs) = (case.sql(INDEX), case.sql_in(&copy, INDEX));
    assert!(own.lines().count() > 150);
    for (own, theirs) in own.lines().zip(theirs.lines()) {
        assert_eq!(own, theirs);
    }
    assert_eq!(own, theirs);

    // The Electron app finds nothing to do in the index that Rust made: nobody waits for a new one.
    let moved = case.dir.path().join("moved.db");
    case.sql(&format!("VACUUM INTO '{}';", text(&moved)));
    let again = case.electron(&moved, "index", &[]);
    assert!(again.iter().all(|d| d[1] == "done"), "{again:?}");

    let folder = |id: &str| {
        (
            Within::Folder(id.into()),
            json!({"kind": "folder", "folderId": id}),
        )
    };
    let places = [
        (Within::All, json!({"kind": "all"})),
        (Within::NoFolder, json!({"kind": "unfiled"})),
        folder("work"),
        folder("inner"),
        folder("gone"),
        (
            Within::Meeting("m03".into()),
            json!({"kind": "meeting", "meetingId": "m03"}),
        ),
    ];
    let not: [&[&str]; 3] = [
        &[],
        &["m01", "m02"],
        &["m01", "m02", "m03", "m05", "m06", "m07", "m09", "m01"],
    ];
    let mut asked = vec![];
    for (n, subject) in SUBJECTS.iter().enumerate() {
        for (p, (within, scope)) in places.iter().enumerate() {
            let (not, tags): (_, &[&str]) = (
                not[(n + p) % 3],
                [&[][..], &["money"], &["money", "urgent"]][n % 3],
            );
            let time = (n % 4 == 1).then_some((3_000, 15_000));
            let (mut question, way) = match n % 4 {
                0 | 1 => (json!({"mode": "dense"}), Way::Near),
                2 => (json!({"mode": "hybrid"}), Way::NearAndWords { answers: 0 }),
                _ => (
                    json!({"mode": "hybrid", "rerank": {"candidates": 15}}),
                    Way::NearAndWords { answers: 15 },
                ),
            };
            question["query"] = json!({"kind": "text", "text": format!("What about {subject}?")});
            if p == 0 && n % 2 == 0 {
                question["query"] = json!({"kind": "meeting", "meetingId": "m04"});
            }
            question["scope"] = scope.clone();
            question["tags"] = json!(tags);
            question["excludeMeetingIds"] = json!(not);
            question["k"] = json!(8);
            if let Some((from, to)) = time {
                question["dateRange"] = json!({"fromMs": from, "toMs": to});
            }
            let all = |t: &[&str]| t.iter().map(|t| t.to_string()).collect();
            let scope = Scope {
                within: within.clone(),
                tags: all(tags),
                time,
                not: all(not),
            };
            asked.push((question, scope, way));
        }
    }
    let questions: Vec<Value> = asked.iter().map(|a| a.0.clone()).collect();
    // On the same rows: two places with the same score stand in the order of their row numbers.
    let theirs = case.electron(&moved, "ask", &questions);
    assert_eq!(theirs.len(), asked.len());
    let (mut full, mut answered) = (0, 0);
    for ((question, scope, way), theirs) in asked.iter().zip(&theirs) {
        let ask = match question["query"]["text"].as_str() {
            Some(text) => Ask::Text(text),
            None => Ask::Like("m04"),
        };
        let own = case.core.find_places(ask, scope, *way, 8).await.unwrap();
        let theirs = theirs.as_array().unwrap();
        full += usize::from(!theirs.is_empty());
        let names = |h: &Value| json!([h[0], h[1], h[2], h[3], h[6]]);
        let places: Vec<Value> = own
            .iter()
            .map(|(h, text)| {
                json!([
                    h.piece.meeting,
                    h.piece.ordinal,
                    h.piece.kind,
                    h.piece.start_ms,
                    text
                ])
            })
            .collect();
        assert_eq!(
            places,
            theirs.iter().map(names).collect::<Vec<_>>(),
            "{question}"
        );
        for ((own, _), theirs) in own.iter().zip(theirs) {
            assert!(
                (own.score - theirs[4].as_f64().unwrap()).abs() < 1e-6,
                "{question}"
            );
            assert_eq!(own.answers, theirs[5].as_f64(), "{question}");
            answered += usize::from(own.answers.is_some());
        }
    }
    assert!(
        full > 45 && answered > 50,
        "{full} with a place, {answered} with an answer"
    );
    let core = case.core.clone();
    tokio::task::spawn_blocking(move || core.stop())
        .await
        .unwrap();
    assert_eq!(pids(&case.worker).len(), 0, "nothing runs after the end");
}

/// Each change comes into the index by itself, and only new texts go to the model.
#[tokio::test(flavor = "multi_thread")]
async fn the_index_stays_fresh() {
    let case = Case::new();
    case.fill(8);
    let off = case
        .core
        .search_meetings("lamp".into(), MeetingsIn::All, vec![], 5)
        .await;
    assert!(matches!(off, Err(CoreError::Setup { text }) if text.contains("Models")));
    assert_eq!(
        case.core.search_status().unwrap(),
        SearchStatus {
            model: None,
            ready: 0,
            meetings: 8,
            failed: 0
        }
    );
    let too_early = case.core.use_search_model(Some(MODEL.into())).await;
    assert!(matches!(too_early, Err(CoreError::Setup { .. })));
    case.ready().await;
    let status = case.until("the index", |s| s.ready == 8).await;
    assert_eq!(status.model.as_deref(), Some(MODEL));
    assert!(!case.embedded().is_empty());

    // A title: only the piece with the title is new.
    case.core
        .rename_meeting("m01".into(), "Zebra crossing".into())
        .unwrap();
    let began = std::time::Instant::now();
    for _ in 0..500 {
        if case.ask("zebra crossing", MeetingsIn::All).await[0].place == SearchPlace::Title {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "told at once, and not found by a look at all meetings"
    );
    let first = &case.ask("zebra crossing", MeetingsIn::All).await[0];
    assert_eq!(
        (&*first.meeting, first.place, &*first.text),
        ("m01", SearchPlace::Title, "Zebra crossing")
    );
    assert_eq!(first.title.as_deref(), Some("Zebra crossing"));
    let calls = case.embedded();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(calls[0].starts_with("embed 1 "), "{calls:?}");

    // A move: found in the new folder at once, and the model is not asked.
    case.core
        .move_meetings(vec!["m01".into()], Some("home".into()))
        .unwrap();
    let home = || MeetingsIn::Folder { id: "home".into() };
    assert_eq!(case.ask("zebra crossing", home()).await[0].meeting, "m01");
    assert!(
        case.ask("zebra crossing", MeetingsIn::NoFolder)
            .await
            .iter()
            .all(|h| h.meeting != "m01")
    );
    let inside = case
        .ask("release", MeetingsIn::Folder { id: "work".into() })
        .await;
    let inner = |h: &SearchHit| h.folder.as_deref() == Some("inner");
    assert!(
        inside.iter().any(inner)
            && inside
                .iter()
                .all(|h| inner(h) || h.folder.as_deref() == Some("work"))
    );
    tokio::time::sleep(Duration::from_millis(4_500)).await; // a look at all meetings
    assert_eq!(case.embedded(), Vec::<String>::new());

    // A tag, and a meeting that is gone.
    case.core
        .set_meeting_tags("m01".into(), vec!["stripes".into()])
        .unwrap();
    let tagged = case
        .core
        .search_meetings("zebra".into(), MeetingsIn::All, vec!["stripes".into()], 50)
        .await;
    assert!(tagged.unwrap().iter().all(|h| h.meeting == "m01"));
    case.core.delete_meeting("m01".into()).await.unwrap();
    assert!(
        case.ask("zebra crossing", MeetingsIn::All)
            .await
            .iter()
            .all(|h| h.meeting != "m01")
    );
    case.until("seven", |s| s.ready == 7 && s.meetings == 7)
        .await;

    // Something outside this app changed a text: the next look at all meetings finds it.
    case.sql("UPDATE meeting_segments SET enhanced_text = 'A giraffe in the kitchen.' WHERE id = 'm02:0';");
    let mut found = false;
    for _ in 0..400 {
        found = case.ask("giraffe kitchen", MeetingsIn::All).await[0]
            .text
            .contains("giraffe");
        if found {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(found);
    assert!(matches!(
        case.ask("giraffe", MeetingsIn::All).await[0].place,
        SearchPlace::Transcript { .. }
    ));
    assert!(case.ask("  ", MeetingsIn::All).await.is_empty());

    case.core.use_search_model(None).await.unwrap();
    assert_eq!(case.core.search_status().unwrap().ready, 0);
    assert!(case.fake.seen().is_empty(), "nothing left this Mac");
}

/// A fault of the model is no end: the meeting comes again, and the others go on.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_fails() {
    let case = Case::new();
    case.ready().await;
    case.mode("short");
    case.fill(3);
    let status = case.until("the faults", |s| s.failed == 3).await;
    assert_eq!(status.ready, 0);
    let kinds =
        case.sql("SELECT DISTINCT error_kind AS k, attempts AS a FROM meeting_index_state;");
    assert!(
        kinds.contains(r#"[{"k":"embed_bad_response","a":1}]"#),
        "{kinds}"
    );
    let asked = case
        .core
        .search_meetings("lamp".into(), MeetingsIn::All, vec![], 5)
        .await;
    assert!(matches!(asked, Err(CoreError::Helper { .. })));
    case.mode("");
    assert!(
        case.ask("lamp", MeetingsIn::All).await.is_empty(),
        "the rows are not there yet"
    );
    // Its time has come.
    case.sql("UPDATE meeting_index_state SET indexed_at = indexed_at - 61000;");
    case.until("all", |s| s.ready == 3 && s.failed == 0).await;
}

/// After the last try, a meeting waits for another text. Here another app writes it, so nobody tells it.
#[tokio::test(flavor = "multi_thread")]
async fn another_text_after_the_last_try() {
    let case = Case::new();
    case.ready().await;
    case.mode("short");
    case.fill(1);
    case.until("the fault", |s| s.failed == 1).await;
    // Four failures: there is no next time.
    case.sql("UPDATE meeting_index_state SET attempts = 4, indexed_at = 1;");
    case.mode("");
    case.embedded();
    tokio::time::sleep(Duration::from_millis(5_000)).await; // a look at all meetings
    let status = case.core.search_status().unwrap();
    assert_eq!(
        (status.ready, status.failed),
        (0, 1),
        "the same text does not come again"
    );
    assert!(case.embedded().is_empty());
    case.sql("UPDATE meeting_segments SET text = 'A giraffe in the kitchen.' WHERE id = 'm00:0';");
    let status = case.until("the new text", |s| s.ready == 1).await;
    assert_eq!(status.failed, 0);
    let found = case.ask("giraffe kitchen", MeetingsIn::All).await;
    assert!(found[0].text.contains("giraffe"));
}

/// The end of the app: each way to the models is closed, and no program runs or starts.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_after_the_end() {
    let case = Case::new();
    case.fill(4);
    case.load("local-mlx-rerank", "qwen3-reranker-0.6b").await;
    case.ready().await;
    case.until("the index", |s| s.ready == 4).await;
    assert_eq!(pids(&case.worker).len(), 1);
    // A search runs in this moment.
    case.mode("slow");
    let core = case.core.clone();
    let late = tokio::spawn(async move {
        core.search_meetings("lamp".into(), MeetingsIn::All, vec![], 5)
            .await
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (core, began) = (case.core.clone(), std::time::Instant::now());
    tokio::task::spawn_blocking(move || core.stop())
        .await
        .unwrap();
    assert!(began.elapsed() < Duration::from_secs(10));
    assert!(matches!(late.await.unwrap(), Err(CoreError::Cancelled)));
    case.mode("");
    assert_eq!(pids(&case.worker).len(), 0);
    let _ = std::fs::write(case.worker.with_file_name("finder.calls"), "");
    case.sql("UPDATE meeting_segments SET text = 'Another text.';");
    let search = case
        .core
        .search_meetings("lamp".into(), MeetingsIn::All, vec![], 5)
        .await;
    assert!(matches!(search, Err(CoreError::Cancelled)), "{search:?}");
    for id in [Some(MODEL.to_owned()), None] {
        let used = case.core.use_search_model(id).await;
        assert!(matches!(used, Err(CoreError::Cancelled)), "{used:?}");
    }
    for way in [Way::Near, Way::NearAndWords { answers: 5 }] {
        let found = case
            .core
            .find_places(Ask::Text("lamp"), &Scope::default(), way, 5)
            .await;
        assert!(matches!(found, Err(CoreError::Cancelled)));
    }
    tokio::time::sleep(Duration::from_millis(4_500)).await; // the time of a look at all meetings
    assert_eq!(pids(&case.worker).len(), 0, "no program starts again");
    let calls = std::fs::read_to_string(case.worker.with_file_name("finder.calls"));
    assert_eq!(calls.unwrap_or_default(), "");
}

/// The gate of phase 3-1: the 147 searches of the old chat eval with the real models, in both engines. By hand:
///
///   OPENSTYLE_REAL_WORKER=<program> OPENSTYLE_REAL_HF_HOME=<an own folder> \
///   cargo nextest run -p fake-providers --test search --run-ignored only --no-capture
///
/// Take the GPU lock first. What is missing in that folder comes from Hugging Face: about 1.8 GB.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the real worker, real models and the GPU"]
async fn real_searches() {
    use openstyle_providers::{local, models};
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let (worker, home) = (var("OPENSTYLE_REAL_WORKER"), var("OPENSTYLE_REAL_HF_HOME"));
    let began = std::time::Instant::now();
    let downloads = Arc::new(models::Models::new(local::Programs {
        models: Some(home.clone().into()),
        ..Default::default()
    }));
    for (provider, id) in [
        ("local-mlx-embed", MODEL),
        ("local-mlx-rerank", "qwen3-reranker-0.6b"),
    ] {
        downloads.download(provider, id).unwrap();
        loop {
            match downloads.state(provider, id).unwrap() {
                models::State::Downloading { .. } => {
                    tokio::time::sleep(Duration::from_millis(500)).await
                }
                end => break assert_eq!(end, models::State::Ready, "{id}"),
            }
        }
    }
    println!("models: {:.0?}", began.elapsed());
    let programs = Programs {
        mlx_worker: Some(worker.clone()),
        hf_home: Some(home),
        ..Programs::default()
    };
    let case = Case::of(
        tempfile::tempdir().unwrap(),
        Fake::start(),
        worker.into(),
        programs,
    );
    let tool = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/electron-db/chat-corpus.mjs"
    );
    let out = Command::new("node")
        .arg(tool)
        .arg(case.file())
        .env("TMPDIR", std::env::temp_dir())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = String::from_utf8(out.stdout).unwrap();
    let lines = out.lines().filter_map(|l| l.strip_prefix('\u{1e}'));
    let searches: Vec<Value> = lines.map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(searches.len(), 147);
    let copy = case.dir.path().join("copy.db");
    case.sql(&format!("VACUUM INTO '{}';", text(&copy)));
    case.sql_in(
        &copy,
        &format!("INSERT INTO settings (key, value) VALUES ('search_embedding_model', '{MODEL}');"),
    );

    let began = std::time::Instant::now();
    case.core
        .use_search_model(Some(MODEL.into()))
        .await
        .unwrap();
    println!("start of the model: {:.1?}", began.elapsed());
    let began = std::time::Instant::now();
    let status = loop {
        let status = case.core.search_status().unwrap();
        if status.ready + status.failed == 30 {
            break status;
        }
        assert!(began.elapsed() < Duration::from_secs(300), "{status:?}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(status.ready, 30);
    println!("index: {:.1?} in Rust", began.elapsed());
    let began = std::time::Instant::now();
    case.electron(&copy, "index", &[]);
    println!(
        "index: {:.1?} in the Electron code, with the start of node and of the model",
        began.elapsed()
    );
    assert_eq!(case.sql(INDEX), case.sql_in(&copy, INDEX), "the same index");
    let moved = case.dir.path().join("moved.db");
    case.sql(&format!("VACUUM INTO '{}';", text(&moved)));

    let day = |date: &Value, after: i64| {
        let days = date
            .as_str()?
            .splitn(3, '-')
            .map(|n| n.parse().unwrap())
            .collect::<Vec<i64>>();
        // The corpus is from August to October 2026. The number is its 1 September.
        let before = [(8, -31), (9, 0), (10, 30)]
            .iter()
            .find(|(m, _)| *m == days[1])
            .expect("its month")
            .1;
        Some(1_788_220_800_000 + (before + days[2] - 1 + after) * 86_400_000)
    };
    let ways = [
        ("near", json!({"mode": "dense"}), Way::Near),
        (
            "and words",
            json!({"mode": "hybrid"}),
            Way::NearAndWords { answers: 0 },
        ),
        (
            "and the second model",
            json!({"mode": "hybrid", "rerank": {"candidates": 30}}),
            Way::NearAndWords { answers: 30 },
        ),
    ];
    for (name, mode, way) in ways {
        let scopes = searches.iter().map(|s| Scope {
            time: day(&s["dateFrom"], 0).zip(day(&s["dateTo"], 1)),
            ..Scope::default()
        });
        let scopes: Vec<Scope> = scopes.collect();
        let question = |(s, scope): (&Value, &Scope)| {
            let mut question = mode.clone();
            question["query"] = json!({"kind": "text", "text": s["text"]});
            question["scope"] = json!({"kind": "all"});
            question["k"] = json!(10);
            if let Some((from, to)) = scope.time {
                question["dateRange"] = json!({"fromMs": from, "toMs": to});
            }
            question
        };
        let questions: Vec<Value> = searches.iter().zip(&scopes).map(question).collect();
        let theirs = case.electron(&moved, "ask", &questions);
        let (mut same, mut places, mut first, mut ten, mut largest) = (0, 0, 0, 0, 0_f64);
        let began = std::time::Instant::now();
        let mut other = vec![];
        for ((search, scope), theirs) in searches.iter().zip(&scopes).zip(&theirs) {
            let ask = Ask::Text(search["text"].as_str().unwrap());
            let own = case.core.find_places(ask, scope, way, 10).await.unwrap();
            let own_places: Vec<Value> = own
                .iter()
                .map(|(h, _)| json!([h.piece.meeting, h.piece.ordinal]))
                .collect();
            let theirs = theirs.as_array().unwrap();
            let their_places: Vec<Value> = theirs.iter().map(|h| json!([h[0], h[1]])).collect();
            places += own_places.len();
            match own_places == their_places {
                true => same += 1,
                false => other.push(format!(
                    "{}: {own_places:?}\n{their_places:?}",
                    search["id"]
                )),
            }
            for ((h, _), theirs) in own.iter().zip(theirs) {
                largest = largest.max((h.score - theirs[4].as_f64().unwrap()).abs());
            }
            let good = |(h, _): &(openstyle_core::search::Hit, String)| {
                let inside: Vec<Value> = serde_json::from_str(&h.piece.segments).unwrap();
                search["good"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|g| inside.contains(g))
            };
            first += usize::from(own.first().is_some_and(good));
            ten += usize::from(own.iter().any(good));
        }
        println!(
            "{name}: {same} of 147 searches equal, {places} places, largest difference of a score {largest:.1e}; right at the first place {first}, in the first ten {ten}; {:.0?} for each in Rust",
            began.elapsed() / 147
        );
        assert!(
            other.is_empty(),
            "{}",
            other[..other.len().min(3)].join("\n\n")
        );
    }
    let core = case.core.clone();
    tokio::task::spawn_blocking(move || core.stop())
        .await
        .unwrap();
}

/// A stopped run knows texts of its folder. It does not bring them into another one.
#[tokio::test(flavor = "multi_thread")]
async fn resume_after_folder_move_does_not_leak_old_memory() {
    // What happens between the two starts of the app, and if the run may go on.
    for (between, goes_on) in [
        ("SELECT 1;", true),
        (
            "UPDATE meetings SET folder_id = 'home' WHERE id = 'm21';",
            false,
        ),
        (
            "UPDATE meetings SET folder_id = NULL WHERE id = 'm21';",
            false,
        ),
        // The others went, and the meeting stays.
        (
            "UPDATE meetings SET folder_id = 'home' WHERE folder_id = 'work' AND id <> 'm21';",
            false,
        ),
    ] {
        let mut case = Case::new();
        case.fill(24);
        let server = case.core.add_server(case.fake.url.clone(), None).unwrap();
        let model = ModelChoice {
            provider: "server".into(),
            id: format!("server/{server}/notes-400"),
            name: "notes".into(),
        };
        case.core.set_default_model(ModelKind::Llm, model).unwrap();
        case.ready().await;
        case.until("the index", |s| s.ready == 24).await;
        let rows = |case: &Case, sql: &str| -> Vec<Value> {
            serde_json::from_str(&case.sql(sql)).unwrap_or_default()
        };
        let calls = |case: &Case| {
            let all = rows(case, "SELECT messages_json FROM llm_calls");
            let all = all.iter().map(|c| c["messages_json"].to_string());
            all.filter(|m| m.contains("Earlier meetings in this folder"))
                .count()
        };
        case.core.summarize_meeting("m21".into()).unwrap();
        // The save point with the memory is there, and the first question is out.
        let point = "SELECT 1 AS x FROM llm_checkpoints WHERE instr(CAST(checkpoint AS TEXT), 'Earlier meetings in this folder') > 0";
        for n in 0.. {
            if !rows(&case, point).is_empty() {
                break;
            }
            assert!(n < 500, "no save point");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let core = case.core.clone();
        tokio::task::spawn_blocking(move || core.stop())
            .await
            .unwrap();
        let before = calls(&case);
        case.sql(between);
        case.again();
        for n in 0.. {
            // Before it goes on, the app asks the server if it is there.
            let open = rows(
                &case,
                "SELECT 1 AS x FROM llm_runs WHERE status = 'running' OR status = 'interrupted' AND error_kind IS NULL",
            );
            if open.is_empty() && case.core.meeting_job("m21".into()).is_none() {
                break;
            }
            assert!(n < 1_000, "the run does not end");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let run = &rows(
            &case,
            "SELECT status, error_kind FROM llm_runs WHERE scope_id = 'm21'",
        )[0];
        if goes_on {
            assert_ne!(run["error_kind"], "folder_changed", "{run}");
            assert!(calls(&case) > before, "{run}");
        } else {
            assert_eq!(run["error_kind"], "folder_changed", "{between} {run}");
            assert_eq!(calls(&case), before, "{between}");
            assert!(case.core.resume_meeting("m21".into()).is_err());
            assert!(
                rows(&case, point).is_empty(),
                "the old texts are gone from the save point"
            );
        }
    }
}

/// What the summary of a meeting reads of earlier meetings in its folder, and the names for its corrections.
#[tokio::test(flavor = "multi_thread")]
async fn the_memory_of_a_folder() {
    let case = Case::new();
    case.fill(24);
    let server = case.core.add_server(case.fake.url.clone(), None).unwrap();
    let model = ModelChoice {
        provider: "server".into(),
        id: format!("server/{server}/notes"),
        name: "notes".into(),
    };
    case.core.set_default_model(ModelKind::Llm, model).unwrap();
    case.ready().await;
    let run = async |id: &str| -> (Value, String) {
        case.until("the index", |s| s.ready == 24).await;
        case.core.enhance_meeting(id.into()).unwrap();
        while case.core.meeting_job(id.into()).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let rows =
            |sql: &str| -> Vec<Value> { serde_json::from_str(&case.sql(sql)).unwrap_or_default() };
        let of = format!(
            "(SELECT id FROM llm_runs WHERE scope_id = '{id}' AND kind = 'enhance' ORDER BY rowid DESC LIMIT 1)"
        );
        let result = rows(&format!("SELECT result_json FROM llm_runs WHERE id = {of}"));
        let result = result[0]["result_json"]
            .as_str()
            .and_then(|r| serde_json::from_str::<Value>(r).ok());
        let calls = rows(&format!(
            "SELECT messages_json FROM llm_calls WHERE run_id = {of}"
        ));
        let calls = calls
            .iter()
            .map(|c| c["messages_json"].as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        (result.unwrap_or_default()["retrieval"].clone(), calls)
    };
    let (mut with, mut without, mut overviews) = (0, 0, 0);
    for (m, folder) in [
        (21, "work"),
        (1, "work"),
        (9, "work"),
        (22, "inner"),
        (23, "home"),
        (7, "home"),
    ] {
        let id = format!("m{m:02}");
        // The index of the meeting before can still change after its run. Only the same index gives the same memory.
        let others = || {
            case.sql(&format!(
                "SELECT group_concat(id) AS ids FROM meeting_chunks WHERE meeting_id <> '{id}'"
            ))
        };
        let (theirs, ids, calls) = loop {
            case.until("the index", |s| s.ready == 24).await;
            let before = others();
            let copy = case.dir.path().join(format!("{id}.db"));
            let _ = std::fs::remove_file(&copy);
            case.sql(&format!("VACUUM INTO '{}';", text(&copy)));
            let theirs = case
                .electron(
                    &copy,
                    "memory",
                    &[json!({"meetingId": id, "folderId": folder})],
                )
                .remove(0);
            let (ids, calls) = run(&id).await;
            if others() == before {
                break (theirs, ids, calls);
            }
            println!("{id}: the index changed, so once more");
        };
        if theirs.is_null() {
            assert!(
                ids.is_null() && !calls.contains("Earlier meetings in this folder"),
                "{id}"
            );
            without += 1;
            continue;
        }
        with += 1;
        for name in ["modelId", "meetingIds", "chunkIds"] {
            assert_eq!(ids[name], theirs[name], "{id} {name}");
        }
        for meeting in ids["meetingIds"].as_array().unwrap() {
            let n: usize = meeting.as_str().unwrap()[1..].parse().unwrap();
            assert!(
                n < m && n % 4 == m % 4,
                "{meeting} is earlier and in the same folder"
            );
        }
        let block = theirs["summaryBlock"].to_string();
        // The false model also fails sometimes. Then there is no question for the overview.
        let asks = calls.contains("rite the overview of");
        assert_eq!(
            calls.contains(block.trim_matches('"')),
            asks,
            "{id}: {block}"
        );
        overviews += usize::from(asks);
        for term in theirs["terms"].as_array().unwrap() {
            assert!(calls.contains(term.as_str().unwrap()), "{id} {term}");
        }
    }
    assert!(overviews > 2, "{overviews}");
    assert_eq!(
        (with, without),
        (5, 1),
        "the first meeting of a folder has nothing before it"
    );

    // The person does not want it, or the search is off.
    case.core
        .set_setting("meeting_project_memory".into(), Some("false".into()))
        .unwrap();
    assert!(run("m21").await.0.is_null());
    case.core
        .set_setting("meeting_project_memory".into(), None)
        .unwrap();
    assert!(!run("m21").await.0.is_null());
    case.core.use_search_model(None).await.unwrap();
    case.core.enhance_meeting("m17".into()).unwrap();
    while case.core.meeting_job("m17".into()).is_some() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let calls = case.sql("SELECT messages_json, result_json FROM llm_calls c JOIN llm_runs r ON r.id = c.run_id WHERE r.scope_id = 'm17'");
    assert!(!calls.contains("retrieval") && !calls.contains("Earlier meetings in this folder"));
    assert!(calls.len() > 100, "the summary comes without it too");
}

/// What Ask reads before it answers: one meeting, a folder and all of them, for models of three sizes, with and without
/// the search.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_context_as_the_electron_app() {
    let case = Case::new();
    case.fill(24);
    case.fill_ask();
    let mut questions: Vec<Value> = vec![];
    let asked = [
        "What did we decide in September?",
        "and Ana?",
        "What are the open tasks of Søren Lind?",
        "Tell me about Talk 7",
        "decisões da semana passada?",
        "back to the first question: who pays for it",
        "What about the offer and the price of the garden trees in the long plan for next year, please",
        "Work",
        "what is open",
        "2026-10-04",
        "é",
        "   ",
        "What happened in March 1999?",
        "Mark the tasks of Ana Souza as done",
        "sim, pode aplicar",
        "move Talk 7 to the folder Home",
    ];
    for (at, question) in asked.iter().enumerate() {
        for scope in [
            json!({"kind": "all", "id": null}),
            json!({"kind": "folder", "id": "work"}),
            json!({"kind": "folder", "id": "inner"}),
            json!({"kind": "folder", "id": "home"}),
            json!({"kind": "meeting", "id": format!("m{:02}", at % 24)}),
            json!({"kind": "meeting", "id": format!("m{:02}", (at * 7 + 1) % 24)}),
        ] {
            for (model, local, window) in [
                ("gemma-4-e2b", true, Some(2_500)),
                ("gemma-4-26b", true, Some(32_768)),
                ("claude", false, None),
            ] {
                let before: Vec<Value> = (0..at % 3)
                    .flat_map(|i| {
                        [
                            json!(["user", asked[i * 2 + 1]]),
                            json!(["assistant", "I can rename it."]),
                        ]
                    })
                    .collect();
                questions.push(json!({"scope": scope, "question": question, "before": before, "model": {"modelId": model, "isLocal": local, "contextWindow": window}, "now": 1_792_300_000_000_i64}));
            }
        }
    }
    let compare = async |when: &str| {
        let copy = case.dir.path().join(format!("{when}.db"));
        case.sql(&format!("VACUUM INTO '{}';", text(&copy)));
        let theirs = case
            .electron(&copy, "context", &questions)
            .into_iter()
            .map(|mut all| {
                // The second model of the search is not there: one app says why, and the other one only that.
                let note = all["steps"][0][2]
                    .as_str()
                    .map(|n| n.replace("hybrid:error", "hybrid:unavailable"));
                all["steps"][0][2] = json!(note);
                all
            });
        let theirs: Vec<Value> = theirs.collect();
        let (mut ways, mut kinds) = (
            std::collections::BTreeMap::<String, usize>::new(),
            std::collections::HashSet::new(),
        );
        for (q, theirs) in questions.iter().zip(&theirs) {
            let before: Vec<(&str, &str)> = q["before"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| (b[0].as_str().unwrap(), b[1].as_str().unwrap()))
                .collect();
            let model = (
                q["model"]["modelId"].as_str().unwrap(),
                q["model"]["isLocal"].as_bool().unwrap(),
                q["model"]["contextWindow"].as_u64().map(|w| w as usize),
            );
            let own = case
                .core
                .ask_reads(
                    &q["scope"],
                    q["question"].as_str().unwrap(),
                    &before,
                    model,
                    q["now"].as_i64().unwrap(),
                )
                .await
                .unwrap();
            // A part is longer than the whole budget of a very small model: the Electron app sends all of it.
            let is_cut = |key: &str| {
                let (shown, whole) = (own[key].as_str().unwrap(), theirs[key].as_str().unwrap());
                let same = shown.chars().zip(whole.chars());
                let same: String = same.take_while(|(a, b)| a == b).map(|(a, _)| a).collect();
                shown != whole && shown[same.len()..].starts_with('…')
            };
            if is_cut("found") || is_cut("fixed") {
                let window = q["model"]["contextWindow"].as_u64().unwrap_or(u64::MAX);
                assert!(window <= 4_096, "{q}");
                // The list of what can change is short, and it comes after the budget.
                let size = |key: &str| {
                    let text = own[key].as_str().unwrap();
                    let text = text.split("AVAILABLE WRITE TARGETS").next().unwrap();
                    openstyle_providers::budget::estimate(text) as u64
                };
                assert!(size("found") + size("fixed") < window, "{q}");
                let part = if is_cut("found") { "found" } else { "fixed" };
                let kind = q["scope"]["kind"].as_str().unwrap();
                *ways.entry(format!("cut {part} {kind}")).or_default() += 1;
                continue;
            }
            for key in ["heading", "fixed", "found", "cites", "steps"] {
                assert_eq!(own[key], theirs[key], "{when}: {key} of {q}");
            }
            let sorted = |v: &Value| {
                let mut all = v["turns"].as_array().unwrap().clone();
                // A turn without its time: the Electron app keeps the null, and then counts it as 0.
                let turns = all.iter_mut().flat_map(|t| t[1].as_array_mut().unwrap());
                for turn in turns.filter(|t| t[0].is_null()) {
                    turn[0] = json!(0);
                }
                all.sort_by_key(Value::to_string);
                all
            };
            assert_eq!(sorted(&own), sorted(theirs), "{when}: {q}");
            *ways
                .entry(format!(
                    "{} {}",
                    own["steps"][0][0],
                    own["steps"][0][2]
                        .as_str()
                        .unwrap_or_default()
                        .split(' ')
                        .next()
                        .unwrap_or_default()
                        .replace(|c: char| c.is_ascii_digit(), "")
                ))
                .or_default() += 1;
            kinds.insert(own["found"].to_string());
        }
        println!(
            "{when}: {} questions, {} different texts, {ways:?}",
            questions.len(),
            kinds.len()
        );
        (ways, kinds.len())
    };
    let (ways, _) = compare("without").await;
    for kind in ["all", "folder", "meeting"] {
        let cut = format!("cut found {kind}");
        assert!(ways.contains_key(&cut), "{ways:?}");
    }
    case.ready().await;
    case.until("the index", |s| s.ready == 24).await;
    compare("with").await;
    case.sql(LEDGER);
    let (mut ways, kinds) = compare("with_items").await;
    ways.retain(|way, _| !way.starts_with("cut"));
    assert!(ways.len() == 4 && kinds > 100, "{ways:?} {kinds}");
    let open = case
        .core
        .ask_reads(
            &json!({"kind": "all"}),
            "What is open?",
            &[],
            ("claude", false, None),
            1,
        )
        .await
        .unwrap();
    assert!(
        open["found"]
            .as_str()
            .unwrap()
            .contains("[action] Send the offer (owner: Ana Souza)"),
        "{}",
        open["found"]
    );
    // The search is off, and its index is still there: only the words count.
    case.core.use_search_model(None).await.unwrap();
    let (ways, _) = compare("off").await;
    println!("{ways:?}");
}

/// The changes that Ask proposes: the targets that the model reads, the check of what it writes, and the rows after.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_changes_as_the_electron_app() {
    let case = Case::new();
    case.fill(24);
    case.fill_ask();
    case.sql("UPDATE folder_action_item_state SET done = 1; INSERT INTO meeting_folders (id, name, parent_id, created_at, updated_at) VALUES ('low', 'anvil', 'home', 1, 1), ('accent', 'Évora  2', NULL, 1, 1);");
    let mut random = Random(41);
    let long = |n: usize| "x".repeat(n);
    let (long_title, long_folder, long_name) = (long(513), long(81), long(121));
    let meetings = [
        json!("M1"),
        json!("m2"),
        json!(" M3 "),
        json!("M15"),
        json!("M16"),
        json!("m03"),
        json!("m07"),
        json!("gone"),
        json!("Talk 7: uma reunião com a equipe"),
        json!("talk 7 uma reuniao com a equipe"),
        json!(""),
        Value::Null,
        json!(5),
    ];
    let folders = [
        json!("F1"),
        json!("f3"),
        json!("F9"),
        json!("work"),
        json!("Work / Inner"),
        json!("home anvil"),
        json!("evora 2"),
        json!("Nope"),
        json!("null"),
        json!("unfiled"),
        Value::Null,
        json!(7),
    ];
    let voices = [
        json!("SP1"),
        json!("sp2"),
        json!("SP3"),
        json!("SP9"),
        json!("SP13"),
        json!("Them 1"),
        json!("speaker 2"),
        json!("2"),
        json!("Falante  1"),
        json!("ana souza"),
        json!("Elodie"),
        json!("Bo"),
        json!(""),
        Value::Null,
    ];
    let names = [
        json!("Maria"),
        json!("  Søren Lind "),
        json!(long_name),
        json!(""),
        Value::Null,
        json!(1),
    ];
    let tags = [
        json!(["Money", " new  tag "]),
        json!([]),
        json!(["URGENT", "urgent", 4, ""]),
        json!([long(41)]),
        json!("money"),
        Value::Null,
    ];
    // `safe`: only what both apps save in the same way.
    let mut raw = |safe: bool| {
        let mut one = serde_json::Map::new();
        let r = &mut random;
        let mut put = |r: &mut Random, keys: &[&str], from: &[Value]| {
            if r.below(8) > 0 {
                one.insert((*r.pick(keys)).into(), r.pick(from).clone());
            }
        };
        let kind = [
            "set_action_item_done",
            "set_meeting_tags",
            "move_meeting",
            "rename_meeting",
            "rename_speaker",
            "delete",
            "",
        ][r.below(if safe { 5 } else { 7 })];
        match kind {
            "set_action_item_done" => {
                let items: Vec<Value> = (0..22)
                    .map(|n| json!(format!("{}{n}", ["A", "a"][n % 2])))
                    .collect();
                put(r, &["item", "item_key", "alias"], &items);
                put(r, &["done"], &[json!(true), json!(false), json!("yes")]);
            }
            "set_meeting_tags" => {
                put(r, &["meeting", "meeting_id"], &meetings);
                put(r, &["add"], &tags);
                put(r, &["remove"], &tags);
            }
            "move_meeting" => {
                let one_meeting = r.pick(&meetings).clone();
                let mut some = [&one_meeting, r.pick(&meetings), r.pick(&meetings)];
                if safe {
                    some = [&one_meeting; 3];
                }
                let some = json!(some);
                put(
                    r,
                    &["meetings", "meeting", "meeting_id"],
                    &[some, one_meeting],
                );
                put(r, &["folder", "folder_id"], &folders);
                if r.below(3) == 0 {
                    put(
                        r,
                        &["create_folder", "create_folder_name"],
                        &[
                            json!("New one"),
                            json!("home"),
                            json!("a/b"),
                            json!(long_folder),
                            json!(" "),
                        ],
                    );
                }
            }
            "rename_meeting" => {
                put(r, &["meeting", "meeting_id"], &meetings);
                put(
                    r,
                    &["title", "new_title"],
                    &[
                        json!(" The  plan "),
                        json!(""),
                        json!(long_title),
                        json!("Talk 7"),
                        json!(3),
                    ],
                );
            }
            "rename_speaker" => {
                put(r, &["speaker", "speaker_label"], &voices);
                if r.below(4) == 0 && !safe {
                    put(r, &["meeting", "meeting_id"], &meetings);
                }
                let named = safe || r.below(3) > 0;
                if named {
                    put(
                        r,
                        &["name", "display_name"],
                        if safe { &names[..1] } else { &names },
                    );
                }
                if r.below(2) == 0 {
                    put(r, &["merge_into", "merged_into"], &voices);
                }
                let no_name = one.get("name").or(one.get("display_name")).is_none();
                if safe && no_name {
                    one.insert("name".into(), json!("Maria"));
                }
            }
            _ => {}
        }
        one.insert("type".into(), json!(kind));
        Value::Object(one)
    };
    let scopes = [
        json!({"kind": "all", "id": null}),
        json!({"kind": "folder", "id": "work"}),
        json!({"kind": "folder", "id": "inner"}),
        json!({"kind": "folder", "id": "gone"}),
        json!({"kind": "meeting", "id": "m03"}),
        json!({"kind": "meeting", "id": "m11"}),
        json!({"kind": "meeting", "id": "gone"}),
    ];
    let asked = [
        "Mark the tasks of Ana Souza as done",
        "move Talk 7 and the equipe",
        "rename it",
        "",
        "Do 2 ship Zoe",
    ];
    for apply in [false, true] {
        let mut questions = vec![];
        for round in 0..if apply { 20 } else { 4 } {
            for (at, scope) in scopes.iter().enumerate() {
                for question in asked
                    .iter()
                    .skip(if apply { (at + round) % 5 } else { 0 })
                    .take(if apply { 1 } else { 5 })
                {
                    let mut all: Vec<Value> = (0..if apply { 6 } else { 25 })
                        .map(|_| raw(apply))
                        .collect();
                    if !apply {
                        all.extend([json!("x"), json!([]), Value::Null]);
                    }
                    questions.push(
                        json!({"scope": scope, "question": question, "raw": all, "apply": apply}),
                    );
                }
            }
        }
        let copy = case.dir.path().join(format!("changes{apply}.db"));
        case.sql(&format!("VACUUM INTO '{}';", text(&copy)));
        let theirs = case.electron(&copy, "changes", &questions);
        let (mut good, mut bad) = (
            std::collections::BTreeMap::<String, usize>::new(),
            std::collections::BTreeMap::<String, usize>::new(),
        );
        for (q, theirs) in questions.iter().zip(&theirs) {
            let raw = q["raw"].as_array().unwrap();
            let (targets, own) = case
                .core
                .ask_changes(&q["scope"], q["question"].as_str().unwrap(), raw, apply)
                .unwrap();
            assert_eq!(targets, theirs[0].as_str().unwrap(), "{}", q["scope"]);
            for ((raw, own), theirs) in raw.iter().zip(own).zip(theirs[1].as_array().unwrap()) {
                let plain = |v: &Value| match v {
                    // These two limits are those of the other pages of this app.
                    Value::String(t) => json!(
                        t.replace("<= 80 chars", "<= n chars")
                            .replace("<= 60 chars", "<= n chars")
                            .replace("<= 120 chars", "<= n chars")
                    ),
                    Value::Object(all) => {
                        let mut all = all.clone();
                        all.remove("id");
                        all.remove("kind");
                        Value::Object(all)
                    }
                    _ => v.clone(),
                };
                let (own, theirs) = (plain(&own), plain(theirs));
                let kind = raw["type"].as_str().unwrap_or("none").to_owned();
                // A meeting that nobody knows: the Electron app forgets it, and changes the others or the first voice
                // with this name. Here it is an error.
                let strict = own == "Meeting not found or outside the current scope."
                    || own == "Speaker not found or outside the current scope.";
                let names_one = raw["meetings"].is_array()
                    || kind == "rename_speaker"
                        && ["meeting", "meeting_id"].iter().any(|k| !raw[*k].is_null());
                if !apply && own != theirs && strict && names_one {
                    *bad.entry("a stranger".into()).or_default() += 1;
                    continue;
                }
                assert_eq!(own, theirs, "{} {} {raw}", q["scope"], q["question"]);
                let count = if theirs.is_object() || theirs == json!(true) {
                    &mut good
                } else {
                    &mut bad
                };
                *count
                    .entry(if theirs.is_string() {
                        theirs.to_string()
                    } else {
                        kind
                    })
                    .or_default() += 1;
            }
        }
        println!("apply {apply}: {good:?}\n  refused: {bad:?}");
        assert_eq!(good.len(), 5);
        if apply {
            let rows = "SELECT m.id, m.title, f.name AS folder FROM meetings m LEFT JOIN meeting_folders f ON f.id = m.folder_id ORDER BY 1;
                SELECT mt.meeting_id, t.name, mt.source FROM meeting_tags mt JOIN tags t ON t.id = mt.tag_id ORDER BY 1, 2;
                SELECT folder_id, item_key, done FROM folder_action_item_state ORDER BY 1, 2;
                SELECT meeting_id, speaker_label, display_name, merged_into, auto_assigned FROM meeting_speakers ORDER BY 1, 2;
                SELECT name, parent_id FROM meeting_folders ORDER BY 1, 2;";
            let (own, theirs) = (case.sql(rows), case.sql_in(&copy, rows));
            assert!(own == theirs, "{own}\n\n{theirs}");
        }
    }
}

/// The tools that a larger model calls: each text, each mark and each line of the record.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_tools_as_the_electron_app() {
    let case = Case::new();
    case.fill(24);
    case.fill_ask();
    case.sql("UPDATE meeting_segments SET speaker_label = NULL WHERE source = 'system' AND idx % 13 = 3; UPDATE meeting_segments SET start_ms = start_ms * 9, end_ms = end_ms * 9 WHERE meeting_id IN ('m03', 'm05');");
    let mut random = Random(97);
    let mut call = || {
        let r = &mut random;
        let mut all = serde_json::Map::new();
        let some = |r: &mut Random,
                    name: &str,
                    from: &[Value],
                    all: &mut serde_json::Map<String, Value>| {
            if r.below(3) == 0 {
                all.insert(name.into(), r.pick(from).clone());
            }
        };
        let days = [
            json!("2026-09-25"),
            json!("2026-10-20"),
            json!("2026-12-01"),
            json!("1970-01-01"),
            json!("soon"),
            json!(""),
        ];
        let meetings = [
            json!(["m03"]),
            json!(["m01", "m02", "m07"]),
            json!([]),
            json!(["gone"]),
            json!(["m04", "gone"]),
        ];
        let name = [
            "search",
            "search",
            "read_meeting",
            "read_meeting",
            "list_meetings",
            "list_items",
            "propose_action",
        ][r.below(7)];
        match name {
            "search" => {
                let words = [
                    "the price of the lamp",
                    "contrato",
                    "Friday",
                    "nothing like this xyz",
                    "a b",
                    "Søren offer",
                    "会議",
                ];
                all.insert("query".into(), json!(r.pick(&words)));
                some(r, "meeting_ids", &meetings, &mut all);
                some(
                    r,
                    "kind",
                    &[json!("transcript"), json!("summary")],
                    &mut all,
                );
                some(r, "k", &[json!(1), json!(3), json!(20)], &mut all);
                if r.below(4) == 0 {
                    some(r, "date_from", &days, &mut all);
                    some(r, "date_to", &days, &mut all);
                }
            }
            "read_meeting" => {
                let ids = [
                    json!("m03"),
                    json!("m05"),
                    json!("m07"),
                    json!("m01"),
                    json!("gone"),
                ];
                all.insert("meeting_id".into(), r.pick(&ids).clone());
                some(
                    r,
                    "part",
                    &[json!("transcript"), json!("transcript"), json!("summary")],
                    &mut all,
                );
                some(
                    r,
                    "from_minute",
                    &[json!(0), json!(1.5), json!(15), json!(40), json!(900)],
                    &mut all,
                );
            }
            "list_meetings" => {
                some(r, "date_from", &days, &mut all);
                some(r, "date_to", &days, &mut all);
                some(
                    r,
                    "participant",
                    &[json!("ana"), json!("ELODIE"), json!("nobody"), json!("")],
                    &mut all,
                );
                some(r, "limit", &[json!(1), json!(5), json!(60)], &mut all);
            }
            "list_items" => {
                some(
                    r,
                    "kind",
                    &[json!("action"), json!("decision"), json!("question")],
                    &mut all,
                );
                some(
                    r,
                    "status",
                    &[json!("open"), json!("done"), json!("all")],
                    &mut all,
                );
                some(
                    r,
                    "owner",
                    &[json!("ana"), json!("Søren"), json!("nobody")],
                    &mut all,
                );
                some(r, "meeting_ids", &meetings, &mut all);
                some(r, "limit", &[json!(1), json!(50)], &mut all);
            }
            _ => {
                let kinds = [
                    json!("rename_meeting"),
                    json!("set_action_item_done"),
                    json!("move_meeting"),
                ];
                all.insert("type".into(), r.pick(&kinds).clone());
                some(r, "meeting", &[json!("M1"), json!("M99")], &mut all);
                some(r, "item", &[json!("A1"), json!("A99")], &mut all);
                some(r, "title", &[json!("New")], &mut all);
                some(r, "folder", &[json!("F1"), Value::Null], &mut all);
            }
        }
        json!([name, all])
    };
    let scopes = [
        json!({"kind": "all", "id": null}),
        json!({"kind": "folder", "id": "work"}),
        json!({"kind": "meeting", "id": "m03"}),
        json!({"kind": "meeting", "id": "m07"}),
    ];
    let questions: Vec<Value> = (0..240)
        .map(|n| json!({"scope": scopes[n % 4], "question": "rename Talk 3", "calls": (0..6).map(|_| call()).collect::<Value>()}))
        .collect();
    let run = async |when: &str| {
        let copy = case.dir.path().join(format!("tools-{when}.db"));
        case.sql(&format!("VACUUM INTO '{}';", text(&copy)));
        let theirs = case.electron(&copy, "tools", &questions);
        let (mut kinds, mut dated) = (std::collections::HashSet::new(), 0);
        let mut strangers = 0;
        for (q, theirs) in questions.iter().zip(theirs) {
            let calls: Vec<(&str, Value)> = q["calls"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| (c[0].as_str().unwrap(), c[1].clone()))
                .collect();
            // Without the search by meaning, the Electron app forgets the dates of the question.
            let forgets = |c: &(&str, Value)| {
                c.0 == "search"
                    && ["date_from", "date_to"].iter().any(|d| {
                        c.1[*d]
                            .as_str()
                            .is_some_and(|t| t.starts_with("20") || t.starts_with("19"))
                    })
            };
            if calls.iter().any(forgets) {
                dated += 1;
                continue;
            }
            let own = case
                .core
                .ask_tools(&q["scope"], "rename Talk 3", &calls)
                .await
                .unwrap();
            // The Electron app forgets a meeting that does not fit to the task or to the voice.
            let strict = |t: &Value| {
                let text = t.as_str().unwrap();
                text.ends_with("is not in that meeting.")
                    || text == "Error: Meeting not found or outside the current scope."
            };
            let (own_texts, texts) = (own["texts"].as_array().unwrap(), &theirs["texts"]);
            if own_texts
                .iter()
                .enumerate()
                .any(|(i, t)| strict(t) && *t != texts[i])
            {
                strangers += 1;
                continue;
            }
            for key in ["texts", "steps", "cites", "proposed"] {
                assert_eq!(own[key], theirs[key], "{when}: {key} of {q}");
            }
            for (call, text) in calls.iter().zip(own["texts"].as_array().unwrap()) {
                kinds.insert(format!("{} {text}", call.0));
            }
        }
        println!(
            "{when}: {} questions, {dated} left out, {strangers} with a stranger, {} different texts",
            questions.len(),
            kinds.len()
        );
        assert!(kinds.len() > 100 && dated < 60 && strangers < 60);
    };
    run("without").await;
    case.ready().await;
    case.until("the index", |s| s.ready == 24).await;
    run("with").await;
    case.sql(LEDGER);
    run("with_items").await;
    let dated = json!({"query": "Friday", "date_from": "2026-10-20", "date_to": "2026-10-30"});
    let found = case
        .core
        .ask_tools(&scopes[0], "", &[("search", dated)])
        .await
        .unwrap();
    assert!(
        found["cites"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| (1_792_400_000_000..1_793_500_000_000)
                .contains(&c["started_at"].as_i64().unwrap())),
        "{found}"
    );
    // Nothing is found in a time without meetings, also not with the words alone.
    let later = json!({"query": "Friday", "date_from": "2031-01-01"});
    let found = case
        .core
        .ask_tools(&scopes[0], "", &[("search", later)])
        .await
        .unwrap();
    assert!(
        found["texts"][0]
            .as_str()
            .unwrap()
            .starts_with("No passages"),
        "{found}"
    );
    // What the schemas refuse is a text for the model.
    let wrong = [
        ("search", json!({"k": 3})),
        ("search", json!({"query": "x"})),
        ("search", json!({"query": "xx", "k": 99})),
        ("read_meeting", json!({"meeting_id": "m03", "part": "all"})),
        ("list_items", json!([])),
        ("rm", json!({})),
    ];
    let found = case.core.ask_tools(&scopes[0], "", &wrong).await.unwrap();
    assert_eq!(
        found["texts"],
        json!([
            "Invalid input for tool search: query is missing",
            "Invalid input for tool search: query: the text is too short",
            "Invalid input for tool search: k: expected a number from 1 to 20",
            "Invalid input for tool read_meeting: part: expected one of [\"summary\",\"transcript\"]",
            "Invalid input for tool list_items: expected an object",
            "There is no tool 'rm'. Available tools: search, read_meeting, list_meetings, list_items, propose_action.",
        ])
    );
}

/// Whole conversations with a false server: the same requests, and the same messages in the database.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_answers_as_the_electron_app() {
    let case = Case::new();
    case.fill(24);
    case.fill_ask();
    let servers = |url: &str| {
        format!("DELETE FROM own_servers; INSERT INTO own_servers (id, base_url, api_key, server_key) VALUES ('s', '{url}', NULL, 'k'); DELETE FROM model_configs WHERE type = 'llm';
        INSERT INTO model_configs (type, provider, model_id, model_name, is_default) VALUES ('llm', 'server', 'server/s/MODEL', 'x', 1);")
    };
    let say = |question: &str, script: Value| format!("{question} <say>{script}</say>");
    let fence = |action: Value| format!("```openstyle-action\n{action}\n```\n");
    let small = [
        (
            json!({"kind": "meeting", "id": "m03"}),
            vec![
                say(
                    "What did we decide?",
                    json!([{"content": ["We ship", " on Friday [S1", "]. And [S99] more [S1, S2].", "\n\n- one [s2]"]}]),
                ),
                say("and Ana?", json!([{"content": "Ana said  nothing ."}])),
                say(
                    "third",
                    json!([{"content": "x ", "repeat": 5000, "finish": "length"}]),
                ),
                say("Who pays?", json!([{"content": "Nobody [S3]"}])),
            ],
        ),
        (
            json!({"kind": "folder", "id": "work"}),
            vec![
                say(
                    "rename the meeting M1 please",
                    json!([{"content": ["Sure.\n\n``", "`openstyle-action\n{\"type\":\"rename_meeting\",", "\"meeting\":\"M1\",\"title\":\"New plan\"}\n`", "``\nDone?"]}]),
                ),
                say(
                    "yes, do it",
                    json!([{"content": fence(json!({"type": "set_meeting_tags", "meeting": "M2", "add": ["plan"]})) + &fence(json!({"type": "rename_speaker", "speaker": "SP1", "name": "Maria"})) + &fence(json!({"type": "nothing"}))}]),
                ),
                say("What is open?", json!([{"content": "One [S1] task."}])),
            ],
        ),
        (
            json!({"kind": "all"}),
            vec![
                say(
                    "move Talk 7 to the folder Home",
                    json!([{"content": fence(json!({"type": "move_meeting", "meetings": ["M1"], "folder": "F1"}))}]),
                ),
                say(
                    "What about the price?",
                    json!([{"content": "Half of it", "fault": "it broke"}]),
                ),
                say("breaks at once", json!([{"fault": "no memory"}])),
                say("after that", json!([{"content": "Fine [S1]"}])),
                say(
                    "refused",
                    json!([{"status": 400, "content": "no such model"}]),
                ),
            ],
        ),
    ];
    let large = [
        (
            json!({"kind": "folder", "id": "work"}),
            vec![
                say(
                    "What about the lamp?",
                    json!([{"calls": [["search", {"query": "price of the lamp"}]]}, {"calls": [["list_items", {"status": "all"}]]}, {"calls": [["read_meeting", {"meeting_id": "m01", "part": "transcript"}]]}, {"content": "It costs 90 [S1][S4]."}]),
                ),
                say("and who said it?", json!([{"content": "Ana [S2]."}])),
            ],
        ),
        (
            json!({"kind": "all"}),
            vec![
                say(
                    "mark the tasks of Ana as done",
                    json!([{"calls": [["propose_action", {"type": "set_action_item_done", "item": "A1", "done": true}], ["propose_action", {"type": "set_action_item_done", "item": "A99"}]]}, {"content": "Two. ".to_owned() + "\n" + &fence(json!({"type": "set_action_item_done", "item": "A1", "done": true})) + &fence(json!({"type": "rename_meeting", "meeting": "M1", "title": "T"}))}]),
                ),
                say(
                    "list them",
                    json!([{"calls": [["list_meetings", {"limit": 3}]]}, {"content": "Three."}]),
                ),
            ],
        ),
    ];
    for (model, talks, always) in [
        ("gemma-4-e2b", &small[..], false),
        ("gemma-4-26b", &large[..], false),
        ("gemma-4-e2b", &small[1..2], true),
    ] {
        let other = Fake::start();
        let when = format!("{model}{always}");
        let allow = if always {
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('chat_auto_allow_folders', '[\"work\"]');"
        } else {
            ""
        };
        let copy = case.dir.path().join(format!("answers-{when}.db"));
        let sql = |url: &str| servers(url).replace("MODEL", model) + allow;
        case.sql(&format!("VACUUM INTO '{}';", text(&copy)));
        case.sql_in(&copy, &sql(&other.url));
        case.sql(&sql(&case.fake.url));
        let before = case.fake.seen().len();
        let asked: Vec<Value> = talks
            .iter()
            .map(|(scope, questions)| json!({"scope": scope, "questions": questions}))
            .collect();
        let theirs = case.electron(&copy, "answers", &asked);
        for ((scope, questions), theirs) in talks.iter().zip(&theirs) {
            let id = scope["id"].as_str().unwrap_or_default().to_owned();
            let scope = match scope["kind"].as_str().unwrap() {
                "meeting" => AskScope::Meeting { id },
                "folder" => AskScope::Folder { id },
                _ => AskScope::All,
            };
            let thread = case.core.new_ask_thread(scope).unwrap().id;
            for (question, theirs) in questions.iter().zip(theirs["live"].as_array().unwrap()) {
                case.core.ask(thread.clone(), question.clone()).unwrap();
                let mut live = AskLive::default();
                while let Some(next) = case.core.ask_live(thread.clone(), live.number).await {
                    assert!(next.number > live.number && next.text.starts_with(&live.text));
                    live = next;
                }
                let now = case.core.ask_conversation(thread.clone()).unwrap();
                let last = now.messages.last().unwrap();
                if !last.is_user {
                    assert_eq!(live.sources, last.sources, "the numbers stay: {question}");
                }
                let failure = now.failure;
                assert_eq!(
                    failure.is_some(),
                    theirs["error"].is_string(),
                    "{question} {failure:?} {theirs}"
                );
            }
            let found = case.core.ask_conversation(thread.clone()).unwrap();
            assert_eq!(found.thread.title.as_deref(), theirs["title"].as_str());
            let rows = case.sql(&format!("SELECT role, content, blocks_json AS blocks, cites_json AS cites, trace_json AS trace, model_id, provider FROM chat_messages WHERE thread_id = '{thread}' ORDER BY id;"));
            let rows: Vec<Value> = serde_json::from_str(&rows).unwrap();
            let all = theirs["messages"].as_array().unwrap();
            assert_eq!(rows.len(), all.len());
            for (own, theirs) in rows.iter().zip(all) {
                for key in ["role", "content", "model_id", "provider"] {
                    assert_eq!(own[key], theirs[key], "{when} {key}");
                }
                for key in ["blocks", "cites", "trace"] {
                    let plain = |mut v: Value| {
                        // New ids, other times, and the note that an answer is not complete.
                        for block in v
                            .as_array_mut()
                            .into_iter()
                            .flatten()
                            .filter(|b| b["kind"] == "action_proposal")
                        {
                            let block = block.as_object_mut().unwrap();
                            block.remove("id");
                            block.retain(|_, v| !v.is_null());
                        }
                        if let Some(steps) = v.get_mut("steps").and_then(Value::as_array_mut) {
                            for step in steps {
                                step["ms"] = json!(0);
                                let note = step["note"]
                                    .as_str()
                                    .unwrap_or_default()
                                    .replace("hybrid:error", "hybrid:unavailable")
                                    .replace("cut", "");
                                step["note"] = json!(note);
                            }
                        }
                        v
                    };
                    let own: Value = own[key]
                        .as_str()
                        .map_or(Value::Null, |t| serde_json::from_str(t).unwrap());
                    assert_eq!(plain(own), plain(theirs[key].clone()), "{when} {key}");
                }
            }
        }
        let own: Vec<Value> = case.fake.seen().split_off(before);
        let theirs = other.seen();
        assert!(
            own.len() == theirs.len() && !own.is_empty(),
            "{} {}",
            own.len(),
            theirs.len()
        );
        for (own, theirs) in own.iter().zip(&theirs) {
            let mut body = own["body"].clone();
            if body.get("tools").is_none() {
                assert_eq!(
                    body.as_object_mut().unwrap().remove("tool_choice"),
                    Some(json!("none"))
                );
            }
            for (name, value) in theirs["body"].as_object().unwrap() {
                assert_eq!(body[name], *value, "{when} {name}");
            }
        }
        println!("{when}: {} requests", own.len());
    }
    let runs = case.sql("SELECT status, count(*) AS n FROM llm_runs WHERE scope = 'chat' GROUP BY 1 ORDER BY 1; SELECT count(*) AS calls FROM llm_calls WHERE scope = 'chat';");
    println!("{runs}");
}

/// What the person does while an answer comes, and with its proposals.
#[tokio::test(flavor = "multi_thread")]
async fn the_person_and_an_answer() {
    let case = Case::new();
    case.fill(24);
    case.fill_ask();
    case.sql("UPDATE meeting_segments SET source = 'system', speaker_label = 1 + idx % 2 WHERE meeting_id = 'm01';");
    let core = &case.core;
    let meeting = AskScope::Meeting { id: "m01".into() };
    let gone = AskScope::Folder { id: "gone".into() };
    assert!(matches!(
        core.new_ask_thread(gone),
        Err(CoreError::Invalid { .. })
    ));
    let thread = core.new_ask_thread(meeting.clone()).unwrap().id;

    // Without a model that can answer, nothing is saved.
    let refused = |question: &str| {
        core.ask(thread.clone(), question.into())
            .unwrap_err()
            .to_string()
    };
    assert!(refused("Hi").contains("Choose one in Models"));
    case.sql("INSERT INTO model_configs (type, provider, model_id, model_name, is_default) VALUES ('llm', 'local-mlx-llm', 'local-mlx-llm/gemma-4-e2b-qat-4bit', 'x', 1);");
    assert!(refused("Hi").contains("is not on this Mac"));
    case.sql(&format!("INSERT INTO own_servers (id, base_url, api_key, server_key) VALUES ('s', '{}', NULL, 'k'); UPDATE model_configs SET provider = 'server', model_id = 'server/s/gemma-4-26b';", case.fake.url));
    assert!(refused("  ").contains("between 1 and 1000"));
    assert!(refused(&"x".repeat(1_001)).contains("between 1 and 1000"));
    let conversation = || core.ask_conversation(thread.clone()).unwrap();
    assert!(conversation().messages.is_empty() && conversation().thread.title.is_none());

    let ask = |question: &str, script: Value| {
        core.ask(thread.clone(), format!("{question} <say>{script}</say>"))
    };
    let until = async |good: &dyn Fn(&AskLive) -> bool| {
        let mut live = AskLive::default();
        loop {
            match core.ask_live(thread.clone(), live.number).await {
                Some(next) if good(&next) => return Some(next),
                Some(next) => live = next,
                None => return None,
            }
        }
    };
    let end = async || {
        assert!(until(&|_| false).await.is_none());
        let c = core.ask_conversation(thread.clone()).unwrap();
        assert!(!c.is_answering);
        c
    };

    // A stop keeps the text. Its proposals do not count.
    let long = json!([{"content": ["One [S1].\n", "```openstyle-action\n{\"type\":\"rename_meeting\",\"meeting\":\"M1\",\"title\":\"T\"}\n```\n", "a", "b", "c", "d", "e", "f"], "gap": 250}]);
    ask("rename it", long.clone()).unwrap();
    assert!(refused("Hi").contains("has no answer yet"));
    let live = until(&|l| l.text.contains('a')).await.unwrap();
    assert!(
        !live.text.contains("openstyle")
            && !live.sources.is_empty()
            && live.stage == AskStage::Thinking
    );
    core.stop_ask(thread.clone());
    let c = end().await;
    let last = c.messages.last().unwrap();
    assert!(
        last.end == AskEnd::Stopped
            && last.text.starts_with("One [S1].\na")
            && last.proposals.is_empty(),
        "{last:?}"
    );
    assert!(last.sources.len() == 1 && last.sources[0].is_there && c.failure.is_none());

    // Before the first word there is nothing to keep.
    ask("Who?", json!([{"content": "x", "wait": 5_000}])).unwrap();
    core.stop_ask(thread.clone());
    let c = end().await;
    assert!(c.messages.last().unwrap().is_user && c.failure.is_none());
    // A fault says why, until the next question.
    ask("Who?", json!([{"status": 400, "content": "no such model"}])).unwrap();
    let c = end().await;
    assert_eq!(
        c.failure.as_deref(),
        Some("The server could not answer (HTTP 400). Try again.")
    );
    // The same question again is not a second one.
    let count = c.messages.len();
    ask("Who?", json!([{"status": 400, "content": "no such model"}])).unwrap();
    assert_eq!(end().await.messages.len(), count);
    ask("Empty", json!([{"content": " "}])).unwrap();
    assert_eq!(
        end().await.failure.as_deref(),
        Some("The AI model gave no answer. Try again.")
    );
    ask("Long", json!([{"content": "Half", "finish": "length"}])).unwrap();
    let c = end().await;
    assert!(c.failure.is_none() && c.messages.last().unwrap().end == AskEnd::Cut);

    // A model that only looks for more has to answer in the end. Two parts of an answer are two paragraphs.
    let look = json!({"content": "Let me look.", "calls": [["list_meetings", {}]]});
    let mute = json!({"calls": [["list_meetings", {}]]});
    ask("Look", json!([look, {"content": "Found."}])).unwrap();
    assert_eq!(
        end().await.messages.last().unwrap().text,
        "Let me look.\n\nFound."
    );
    let before = case.fake.seen().len();
    ask(
        "Only tools",
        json!([mute, mute, mute, mute, mute, {"content": "At last."}]),
    )
    .unwrap();
    assert_eq!(end().await.messages.last().unwrap().text, "At last.");
    let choices: Vec<Value> = case.fake.seen()[before..]
        .iter()
        .map(|r| r["body"]["tool_choice"].clone())
        .collect();
    assert_eq!(
        json!(choices),
        json!(["auto", "auto", "auto", "auto", "auto", "none"])
    );

    // The person says yes, no, and always.
    let fence = |action: Value| format!("```openstyle-action\n{action}\n```\n");
    let rename =
        |title: &str| fence(json!({"type": "rename_meeting", "meeting": "M1", "title": title}));
    let title = || case.core.meeting("m01".into()).unwrap().title;
    let old = title();
    ask("rename", json!([{"content": rename("One") + &rename("Two") + &fence(json!({"type": "rename_speaker", "speaker": "Them 2", "merge_into": "Them 1"}))}])).unwrap();
    let c = end().await;
    let last = c.messages.last().unwrap().clone();
    assert!(
        last.text.is_empty() && last.proposals.len() == 3 && title() == old,
        "{last:?}"
    );
    assert_eq!(
        last.proposals[0].change,
        AskChange::RenameMeeting {
            from: old,
            to: "One".into()
        }
    );
    assert_eq!(last.proposals[0].folder.as_deref(), Some("Work"));
    let of = |m: &AskMessage| {
        m.proposals
            .iter()
            .map(|p| p.state.clone())
            .collect::<Vec<_>>()
    };
    let refused = core
        .refuse_ask_change(thread.clone(), last.proposals[0].id.clone())
        .unwrap();
    assert_eq!(
        of(&refused),
        [
            AskChangeState::Refused,
            AskChangeState::Waits,
            AskChangeState::Waits
        ]
    );
    assert!(
        core.apply_ask_change(thread.clone(), last.proposals[0].id.clone(), false)
            .is_err()
    );
    // The name of a voice stays when it becomes a part of another one.
    let name = "SELECT display_name, merged_into FROM meeting_speakers WHERE meeting_id = 'm01' AND speaker_label = '2';";
    case.sql("UPDATE meeting_speakers SET display_name = 'Bea', merged_into = NULL WHERE meeting_id = 'm01' AND speaker_label = '2';");
    core.apply_ask_change(thread.clone(), last.proposals[2].id.clone(), false)
        .unwrap();
    assert!(
        case.sql(name).contains("\"Bea\",\"merged_into\":\"1\""),
        "{}",
        case.sql(name)
    );
    let done = core
        .apply_ask_change(thread.clone(), last.proposals[1].id.clone(), true)
        .unwrap();
    assert_eq!(
        done.proposals[1].state,
        AskChangeState::Done { by_itself: false }
    );
    assert_eq!(title().as_deref(), Some("Two"));
    assert!(
        core.refuse_ask_change(thread.clone(), last.proposals[1].id.clone())
            .is_err()
    );
    assert_eq!(
        core.ask_allowed_folders()
            .unwrap()
            .iter()
            .map(|f| &*f.name)
            .collect::<Vec<_>>(),
        ["Work"]
    );
    ask("rename again", json!([{"content": rename("Three")}])).unwrap();
    let last = end().await.messages.pop().unwrap();
    assert_eq!(of(&last), [AskChangeState::Done { by_itself: true }]);
    assert_eq!(title().as_deref(), Some("Three"));
    core.disallow_ask_folder("work".into()).unwrap();
    ask("rename once more", json!([{"content": rename("Four")}])).unwrap();
    let last = end().await.messages.pop().unwrap();
    assert_eq!(of(&last), [AskChangeState::Waits]);

    // It also counts for a folder in that one. But nothing changes a meeting while the app works on it.
    core.apply_ask_change(thread.clone(), last.proposals[0].id.clone(), true)
        .unwrap();
    let inner = core
        .new_ask_thread(AskScope::Meeting { id: "m02".into() })
        .unwrap()
        .id;
    let script = json!([{"content": rename("Inside")}]);
    let rename_inner = async || {
        core.ask(inner.clone(), format!("rename <say>{script}</say>"))
            .unwrap();
        while core.ask_live(inner.clone(), u64::MAX).await.is_some() {}
        let last = core
            .ask_conversation(inner.clone())
            .unwrap()
            .messages
            .pop()
            .unwrap();
        of(&last).remove(0)
    };
    assert_eq!(
        rename_inner().await,
        AskChangeState::Done { by_itself: true }
    );
    let default = |model: &str| {
        case.sql(&format!(
            "UPDATE model_configs SET model_id = 'server/s/{model}';"
        ))
    };
    default("notes-4000");
    core.enhance_meeting("m02".into()).unwrap();
    default("gemma-4-26b");
    let busy = rename_inner().await;
    assert!(
        matches!(&busy, AskChangeState::Failed { text } if text.contains("works on this meeting now")),
        "{busy:?}"
    );
    core.cancel_meeting_job("m02".into());
    // A server that is busy for a moment gets another try.
    default("busy-twice");
    ask("Again", json!([{"content": "At last."}])).unwrap();
    assert_eq!(end().await.messages.last().unwrap().text, "At last.");
    default("gemma-4-26b");

    // What does not work any more says why, and the person can try it again.
    let all = core.new_ask_thread(AskScope::All).unwrap().id;
    let script = json!([{"content": "Yes [S1].\n".to_owned() + &rename("Five")}]);
    core.ask(all.clone(), format!("rename Talk 1 <say>{script}</say>"))
        .unwrap();
    while core.ask_live(all.clone(), u64::MAX).await.is_some() {}
    let last = core
        .ask_conversation(all.clone())
        .unwrap()
        .messages
        .pop()
        .unwrap();
    let id = last.sources[0].meeting.clone();
    case.sql("DELETE FROM meetings;");
    let failed = core
        .apply_ask_change(all.clone(), last.proposals[0].id.clone(), false)
        .unwrap();
    assert!(
        matches!(&of(&failed)[..], [AskChangeState::Failed { text }] if text.contains("not there any more")),
        "{failed:?}"
    );
    assert!(!failed.sources[0].is_there && !id.is_empty());
    // The conversation goes away with its meeting. The others stay.
    assert!(
        core.ask_conversation(thread.clone()).is_err()
            && core.ask_threads(meeting).unwrap().is_empty()
    );
    core.rename_ask_thread(all.clone(), " My talk ".into())
        .unwrap();
    assert_eq!(
        core.ask_threads(AskScope::All).unwrap()[0].title.as_deref(),
        Some("My talk")
    );
    core.delete_ask_thread(all).unwrap();
    assert!(core.ask_threads(AskScope::All).unwrap().is_empty());
}

/// The kinds of answers that older versions of the Electron app stored.
#[tokio::test(flavor = "multi_thread")]
async fn old_answers_stay_readable() {
    let case = Case::new();
    let thread = case.core.new_ask_thread(AskScope::All).unwrap().id;
    let cite = json!({"label": "S1", "kind": "live", "meeting_id": "gone", "title": null, "started_at": null, "start_ms": 5, "item_id": null, "text": "x"});
    let item = json!({"text": "Send it", "meeting_id": null, "meeting_title": "Plan", "item_id": null, "done": true, "owner": "Ana", "due": null, "label": "S1"});
    let all = json!([
        {"kind": "text", "text": "Two things.", "cites": []}, {"kind": "text", "text": "one", "cites": ["S1"], "bullet": true}, {"kind": "text", "text": "two", "cites": [], "bullet": true},
        {"kind": "list", "list": "action_items", "total": 1, "items": [item]}, {"kind": "count", "n": 3, "what": "decisions"},
        {"kind": "status", "bullets": ["It goes on"], "open_actions": 1, "open_questions": 0}, {"kind": "read_only"},
        {"kind": "clarify", "why": "intent", "subject": null, "options": [{"label": "Summary", "key": "summary", "ask": "x"}, {"label": "Steps", "key": null, "ask": "y"}]},
        {"kind": "not_found", "scope": {"kind": "all"}, "reason": "no_sources", "nearest": [cite], "searched": 4, "wider": null},
    ]);
    let row = |role: &str, content: &str, blocks: &str, cites: &str| {
        case.sql(&format!("INSERT INTO chat_messages (thread_id, role, content, blocks_json, cites_json, created_at) VALUES ('{thread}', '{role}', '{content}', {blocks}, {cites}, 1);"))
    };
    row("user", "What?", "NULL", "NULL");
    row(
        "assistant",
        "",
        &format!("'{all}'"),
        &format!("'{}'", json!([cite])),
    );
    row("assistant", "Only text", "'[]'", "'[]'");
    row("assistant", "broken", "'{'", "'[]'");
    // As in the Electron app, a row with a damaged record is no answer.
    let trace = |trace: &str| {
        case.sql(&format!("INSERT INTO chat_messages (thread_id, role, content, blocks_json, cites_json, trace_json, created_at) VALUES ('{thread}', 'assistant', 'traced', '[]', '[]', '{trace}', 1);"))
    };
    let good = json!({"intent": null, "router": "skipped", "calls": 1, "sources_dropped": [], "history_turns_dropped": 0, "source_tokens": 5,
        "steps": [{"stage": "answer", "name": "direct", "rows": 1, "ms": 5, "note": "stopped"}]});
    for bad in ["{", "null", "[]", "{}"] {
        trace(bad);
    }
    for (key, value) in [
        ("router", json!("x")),
        ("calls", json!(1.5)),
        ("steps", json!([{"stage": "answer"}])),
        ("scope", json!({"kind": "x"})),
    ] {
        let mut bad = good.clone();
        bad[key] = value;
        trace(&bad.to_string());
    }
    let found = case.core.ask_conversation(thread.clone()).unwrap().messages;
    assert_eq!(found.len(), 3);
    trace(&good.to_string());
    let last = case.core.ask_conversation(thread).unwrap().messages.pop();
    assert_eq!(last.unwrap().end, AskEnd::Stopped);
    assert_eq!(
        found[1].text,
        "Two things.\n\n- one [S1]\n- two\n\n1 task:\n\n- Send it (Ana, Plan, done) [S1]\n\n3 decisions.\n\n- It goes on\n\n1 task, 0 open questions.\n\nOpenstyle did not change anything.\n\nWhat do you mean?\n\n- Summary\n- Steps\n\nOpenstyle found no answer in these meetings. The nearest places: [S1]"
    );
    assert!(!found[1].sources[0].is_there && found[1].sources[0].kind == AskSourceKind::Transcript);
    assert_eq!(found[2].text, "Only text");
}

/// The app ends in the middle of an answer: the text that is there is the answer.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_at_the_end_of_the_app() {
    let case = Case::new();
    case.fill(24);
    case.sql(&format!("INSERT INTO own_servers (id, base_url, api_key, server_key) VALUES ('s', '{}', NULL, 'k'); INSERT INTO model_configs (type, provider, model_id, model_name, is_default) VALUES ('llm', 'server', 'server/s/x', 'x', 1);", case.fake.url));
    let thread = case.core.new_ask_thread(AskScope::All).unwrap().id;
    let script = json!([{"content": ["One ", "two ", "three ", "four ", "five "], "gap": 400}]);
    case.core
        .ask(thread.clone(), format!("Hi <say>{script}</say>"))
        .unwrap();
    let mut live = AskLive::default();
    while live.text.is_empty() {
        live = case
            .core
            .ask_live(thread.clone(), live.number)
            .await
            .unwrap();
    }
    let core = case.core.clone();
    tokio::task::spawn_blocking(move || core.stop())
        .await
        .unwrap();
    let rows = case.sql("SELECT role, content FROM chat_messages ORDER BY id; SELECT status FROM llm_runs WHERE scope = 'chat';");
    assert!(
        rows.contains("\"assistant\",\"content\":\"One\"") && rows.contains("cancelled"),
        "{rows}"
    );
    assert!(case.core.ask(thread, "Again".into()).is_err());
}

/// The 190 questions of the old chat eval with the real models: Gemma 4 E2B, the search and its second model. Both apps
/// ask at temperature 0. They must send the same words to the model. Fictional data.
///
///   OPENSTYLE_REAL_WORKER=<program> OPENSTYLE_REAL_HF_HOME=<folder with hub/> \
///   cargo nextest run -p fake-providers --test search --run-ignored only --no-capture real_answers
///
/// Take the GPU lock first. The models must be in that folder.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the real worker, real models and the GPU"]
async fn real_answers() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let (worker, home) = (var("OPENSTYLE_REAL_WORKER"), var("OPENSTYLE_REAL_HF_HOME"));
    let programs = Programs {
        mlx_worker: Some(worker.clone()),
        hf_home: Some(home),
        offline: true,
        ..Programs::default()
    };
    let case = Case::of(
        tempfile::tempdir().unwrap(),
        Fake::start(),
        worker.into(),
        programs,
    );
    let tool = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/electron-db/chat-corpus.mjs"
    );
    let out = Command::new("node")
        .arg(tool)
        .arg(case.file())
        .arg("questions")
        .env("TMPDIR", std::env::temp_dir())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = String::from_utf8(out.stdout).unwrap();
    let mut questions: Vec<Value> = out
        .lines()
        .filter_map(|l| l.strip_prefix('\u{1e}'))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(questions.len(), 190);
    if let Ok(most) = std::env::var("OPENSTYLE_REAL_MOST") {
        questions.truncate(most.parse().unwrap());
    }
    case.sql("INSERT INTO model_configs (type, provider, model_id, model_name, is_default) VALUES ('llm', 'local-mlx-llm', 'local-mlx-llm/gemma-4-e2b-qat-4bit', 'x', 1);
        INSERT INTO settings (key, value) VALUES ('llm_profile_links_migrated', '1'), ('llm_profile_links', '{\"local-mlx-llm::gemma-4-e2b-qat-4bit\":{\"meetingChat\":{\"mode\":\"custom\",\"params\":{\"temperature\":0}}}}');");
    case.core
        .use_search_model(Some(MODEL.into()))
        .await
        .unwrap();
    case.until("the index", |s| s.ready == 30).await;
    let copy = case.dir.path().join("copy.db");
    case.sql(&format!("VACUUM INTO '{}';", text(&copy)));

    let quoted = |t: &str| format!("'{}'", t.replace('\'', "''"));
    let began = std::time::Instant::now();
    let mut own = vec![];
    let mut asked = vec![];
    for q in &questions {
        let id = q["scope"]["id"].as_str().unwrap_or_default().to_owned();
        let scope = match q["scope"]["kind"].as_str().unwrap() {
            "meeting" => AskScope::Meeting { id },
            "folder" => AskScope::Folder { id },
            _ => AskScope::All,
        };
        let thread = case.core.new_ask_thread(scope).unwrap().id;
        let mut before = vec![];
        for turn in q["history"].as_array().unwrap() {
            before.push(json!(["user", turn["q"]]));
            before.push(json!(["assistant", turn["a"]]));
        }
        for m in &before {
            case.sql(&format!("INSERT INTO chat_messages (thread_id, role, content, blocks_json, cites_json, created_at) VALUES ('{thread}', {}, {}, '[]', '[]', 1);", quoted(m[0].as_str().unwrap()), quoted(m[1].as_str().unwrap())));
        }
        let question = q["text"].as_str().unwrap().to_owned();
        case.core.ask(thread.clone(), question.clone()).unwrap();
        while case.core.ask_live(thread.clone(), u64::MAX).await.is_some() {}
        own.push(thread);
        asked.push(json!({"scope": q["scope"], "before": before, "questions": [question]}));
    }
    println!("this app: {:.0?}", began.elapsed());
    let core = case.core.clone();
    tokio::task::spawn_blocking(move || core.stop())
        .await
        .unwrap();
    let began = std::time::Instant::now();
    let theirs = case.electron(&copy, "answers", &asked);
    println!("the Electron app: {:.0?}", began.elapsed());

    let calls = |file: &Path, thread: &str| -> Value {
        let rows = case.sql_in(
            file,
            &format!(
                "SELECT messages_json AS messages FROM llm_calls WHERE scope_id = '{thread}';"
            ),
        );
        let rows: Value = serde_json::from_str(&rows).unwrap_or_default();
        serde_json::from_str(rows[0]["messages"].as_str().unwrap_or("null")).unwrap()
    };
    let (mut same_words, mut same_answers, mut with_sources) = (0, 0, 0);
    for ((q, thread), theirs) in questions.iter().zip(&own).zip(&theirs) {
        let other = theirs["messages"].as_array().unwrap().last().unwrap();
        let (ours, its) = (
            calls(&case.file(), thread),
            calls(&copy, other["thread_id"].as_str().unwrap()),
        );
        // The Electron app keeps the instructions in another row.
        let ours = ours.as_array().unwrap();
        let skip = usize::from(its[0]["role"] != "system");
        let equal = json!(ours[skip..]) == its;
        same_words += usize::from(equal);
        let rows = case.sql(&format!("SELECT role, content, cites_json AS cites FROM chat_messages WHERE thread_id = '{thread}' ORDER BY id DESC LIMIT 1;"));
        let row: Value = serde_json::from_str(&rows).unwrap();
        let cites: Value = serde_json::from_str(row[0]["cites"].as_str().unwrap()).unwrap();
        let same = row[0]["role"] == other["role"]
            && row[0]["content"] == other["content"]
            && cites == other["cites"];
        same_answers += usize::from(same);
        with_sources += usize::from(!cites.as_array().unwrap().is_empty());
        if !equal || !same {
            println!(
                "{} words {equal} answer {same}: {}\n  this app: {}\n  Electron: {}",
                q["id"], q["text"], row[0]["content"], other["content"]
            );
        }
    }
    let all = questions.len();
    println!(
        "{all} questions: {same_words} with the same words, {same_answers} with the same answer, {with_sources} with sources"
    );
    assert_eq!(same_words, all);
}

/// With a server that gives the answers of a script.
fn with_server(case: &Case) {
    case.sql(&format!("INSERT INTO own_servers (id, base_url, api_key, server_key) VALUES ('s', '{}', NULL, 'k'); INSERT INTO model_configs (type, provider, model_id, model_name, is_default) VALUES ('llm', 'server', 'server/s/gemma-4-26b', 'x', 1);", case.fake.url));
}

async fn first_word(core: &OpenstyleCore, thread: &str) -> AskLive {
    let mut live = AskLive::default();
    while live.text.is_empty() {
        let next = core.ask_live(thread.into(), live.number).await;
        let why = || format!("{:?}", core.ask_conversation(thread.into()));
        live = next.unwrap_or_else(|| panic!("no answer comes: {}", why()));
    }
    live
}

/// The person deletes the conversation, its meeting or its folder while an answer comes.
#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_that_goes_away_in_the_middle() {
    let case = Case::new();
    case.fill(8);
    with_server(&case);
    case.sql("INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES ('empty', 'Empty', 1, 1);");
    let core = &case.core;
    let meeting = AskScope::Meeting { id: "m01".into() };
    let folder = AskScope::Folder { id: "empty".into() };
    // It would need 20 seconds.
    let script = json!([{"content": "word ", "repeat": 200, "gap": 100}]);
    for (at, scope) in [AskScope::All, meeting, folder].into_iter().enumerate() {
        let thread = core.new_ask_thread(scope).unwrap().id;
        let other = core.new_ask_thread(AskScope::All).unwrap().id;
        let ask = |id: &String| core.ask(id.clone(), format!("Hi <say>{script}</say>"));
        ask(&thread).unwrap();
        first_word(core, &thread).await;
        // The other one waits: this server answers one question after the other.
        ask(&other).unwrap();
        let began = Instant::now();
        match at {
            0 => core.delete_ask_thread(thread.clone()).unwrap(),
            1 => core.delete_meeting("m01".into()).await.unwrap(),
            _ => core.delete_meeting_folder("empty".into()).unwrap(),
        }
        while core.ask_live(thread.clone(), u64::MAX).await.is_some() {}
        assert!(began.elapsed() < Duration::from_secs(5), "{at}");
        assert!(core.ask_conversation(thread.clone()).is_err());
        let rows = format!("SELECT 1 FROM chat_messages WHERE thread_id = '{thread}';");
        assert_eq!(case.sql(&rows), "");
        let run = format!("SELECT status FROM llm_runs WHERE scope_id = '{thread}';");
        assert!(case.sql(&run).contains("cancelled"));
        // The other answer comes now.
        first_word(core, &other).await;
        core.stop_ask(other.clone());
        while core.ask_live(other.clone(), u64::MAX).await.is_some() {}
    }
}

/// A model on this Mac does not write on when nobody waits for its answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_also_stops_the_model_of_this_mac() {
    let case = Case::new();
    case.fill(4);
    let id = "gemma-4-e2b-qat-4bit";
    let model = openstyle_providers::pool::find(id).unwrap();
    common::add_model(&case.dir.path().join("hf"), &model.hf_id);
    case.sql(&format!("INSERT INTO model_configs (type, provider, model_id, model_name, is_default) VALUES ('llm', 'local-mlx-llm', 'local-mlx-llm/{id}', 'x', 1);"));
    let thread = case.core.new_ask_thread(AskScope::All).unwrap().id;
    let long = json!([{"content": "word ", "repeat": 300, "gap": 100}]);
    case.core
        .ask(thread.clone(), format!("Hi <say>{long}</say>"))
        .unwrap();
    first_word(&case.core, &thread).await;
    assert_eq!(common::models(&case.worker), 1);
    case.core.stop_ask(thread.clone());
    while case.core.ask_live(thread.clone(), u64::MAX).await.is_some() {}
    for _ in 0..300 {
        if common::models(&case.worker) == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(common::models(&case.worker), 0);
    // After a complete answer the model stays for the next question.
    let short = json!([{"content": "Done."}]);
    case.core
        .ask(thread.clone(), format!("Again <say>{short}</say>"))
        .unwrap();
    while case.core.ask_live(thread.clone(), u64::MAX).await.is_some() {}
    let last = case.core.ask_conversation(thread).unwrap();
    assert_eq!(last.messages.last().unwrap().text, "Done.");
    assert_eq!(common::models(&case.worker), 1);
}

/// A stop in the middle of a proposal: the saved answer has nothing of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_in_a_block_for_the_app() {
    let case = Case::new();
    case.fill(4);
    with_server(&case);
    let parts = [
        "Yes.\n",
        "```openstyle-action\n",
        "{\"type\":",
        "\"x\"",
        ",\"y\":1",
        "}",
    ];
    let script = json!([{"content": parts, "gap": 300}]);
    for wait in [450, 750, 1_050] {
        let thread = case.core.new_ask_thread(AskScope::All).unwrap().id;
        case.core
            .ask(thread.clone(), format!("Hi <say>{script}</say>"))
            .unwrap();
        first_word(&case.core, &thread).await;
        tokio::time::sleep(Duration::from_millis(wait)).await;
        case.core.stop_ask(thread.clone());
        while case.core.ask_live(thread.clone(), u64::MAX).await.is_some() {}
        let last = case.core.ask_conversation(thread).unwrap();
        let last = last.messages.last().unwrap();
        assert_eq!((&*last.text, last.end), ("Yes.", AskEnd::Stopped));
    }
}

/// A folder is what it is now: for each new question, and for a proposal that waited. Old answers stay as they are.
#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_that_leaves_the_folder() {
    let case = Case::new();
    case.fill(8);
    with_server(&case);
    let core = &case.core;
    let folder = AskScope::Folder { id: "home".into() };
    let thread = core.new_ask_thread(folder.clone()).unwrap().id;
    let rename = "Yes [S1].\n```openstyle-action\n{\"type\":\"rename_meeting\",\"meeting\":\"M1\",\"title\":\"New\"}\n```";
    let script = json!([{"content": rename}]);
    core.ask(
        thread.clone(),
        format!("rename the meeting <say>{script}</say>"),
    )
    .unwrap();
    while core.ask_live(thread.clone(), u64::MAX).await.is_some() {}
    let conversation = || core.ask_conversation(thread.clone()).unwrap();
    let last = conversation().messages.pop().unwrap();
    let proposal = last.proposals[0].id.clone();
    assert_eq!(core.ask_scope_size(folder.clone()).unwrap(), 2);
    core.move_meetings(vec!["m03".into(), "m07".into()], Some("work".into()))
        .unwrap();
    let failed = core
        .apply_ask_change(thread.clone(), proposal.clone(), false)
        .unwrap();
    assert!(
        matches!(&failed.proposals[0].state, AskChangeState::Failed { text } if text.contains("not in the folder")),
        "{failed:?}"
    );
    assert!(!case.sql("SELECT title FROM meetings;").contains("\"New\""));
    // The place of an old answer still opens.
    assert!(!failed.sources.is_empty() && failed.sources[0].is_there);
    // A new question reads only what is there now.
    assert_eq!(core.ask_scope_size(folder).unwrap(), 0);
    let before = case.fake.seen().len();
    core.ask(thread.clone(), "What about it?".into()).unwrap();
    while core.ask_live(thread.clone(), u64::MAX).await.is_some() {}
    let asked = case.fake.seen()[before..].to_vec();
    let system = asked[0]["body"]["messages"][0].to_string();
    assert!(
        !system.contains("Talk 3") && !system.contains("Talk 7"),
        "{system}"
    );
    // Back in the folder, the same proposal works.
    core.move_meetings(vec!["m03".into(), "m07".into()], Some("home".into()))
        .unwrap();
    let done = core.apply_ask_change(thread.clone(), proposal, false);
    assert!(matches!(
        done.unwrap().proposals[0].state,
        AskChangeState::Done { .. }
    ));
}

/// A damaged index names a segment of another meeting. Its text stays there.
#[tokio::test(flavor = "multi_thread")]
async fn a_place_with_the_segment_of_another_meeting() {
    let case = Case::new();
    case.fill(8);
    case.ready().await;
    case.until("all", |s| s.meetings > 0 && s.ready == s.meetings)
        .await;
    case.sql("UPDATE meeting_segments SET text = 'the secret of the other one', enhanced_text = NULL WHERE meeting_id = 'm02';");
    case.sql("UPDATE meeting_chunks SET segment_ids = (SELECT json_group_array(id) FROM meeting_segments WHERE meeting_id = 'm02') WHERE meeting_id = 'm01' AND kind = 'transcript';");
    let places = case
        .core
        .find_places(Ask::Text("the"), &Scope::default(), Way::Near, 500)
        .await
        .unwrap();
    let own = |h: &openstyle_core::search::Hit, meeting: &str| {
        h.piece.meeting == meeting && h.piece.kind == "transcript"
    };
    assert!(
        places
            .iter()
            .any(|(h, t)| own(h, "m02") && t.contains("secret"))
    );
    assert!(places.iter().any(|(h, _)| own(h, "m01")));
    for (hit, text) in places.iter().filter(|(h, _)| own(h, "m01")) {
        assert_eq!(text, "", "{hit:?}");
    }
    // Ask reads the same places with the names of their speakers. Only these two meetings are left.
    case.sql(
        "DELETE FROM meetings WHERE id <> 'm01' AND id <> 'm02'; DELETE FROM meeting_summaries;",
    );
    let model = ("claude", false, None);
    let read = case
        .core
        .ask_reads(&json!({"kind": "all"}), "the", &[], model, 1)
        .await
        .unwrap();
    let cites = read["cites"].as_array().unwrap();
    let secret = |c: &&Value| c["text"].as_str().unwrap().contains("secret");
    assert!(
        cites.iter().any(|c| c["meeting_id"] == "m02" && secret(&c)),
        "{cites:?}"
    );
    assert!(!cites.iter().any(|c| c["meeting_id"] == "m01" && secret(&c)));
}

/// A scope that nobody knows is an error, and never all meetings.
#[tokio::test(flavor = "multi_thread")]
async fn a_scope_without_sense() {
    let case = Case::new();
    for scope in [
        json!(null),
        json!({}),
        json!({"kind": "folders", "id": "work"}),
        json!({"kind": "folder"}),
        json!({"kind": "meeting", "id": ""}),
    ] {
        assert!(case.core.ask_tools(&scope, "Hi", &[]).await.is_err());
        assert!(case.core.ask_changes(&scope, "Hi", &[], false).is_err());
    }
    let all = json!({"kind": "all"});
    assert!(case.core.ask_tools(&all, "Hi", &[]).await.is_ok());
}

/// The meeting leaves the folder between the proposal and the end of the answer. Also "always" stops there.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_by_itself_looks_at_the_folder_again() {
    let case = Case::new();
    case.fill(8);
    with_server(&case);
    case.sql("INSERT INTO settings (key, value) VALUES ('chat_auto_allow_folders', '[\"home\",\"work\"]');");
    let core = &case.core;
    let rename = json!({"type": "rename_meeting", "meeting": "M1", "title": "New"});
    let script = json!([{"calls": [["propose_action", rename]]}, {"content": ["Now ", "it ", "is ", "so."], "gap": 400}]);
    for moves in [true, false] {
        let folder = AskScope::Folder { id: "home".into() };
        let thread = core.new_ask_thread(folder).unwrap().id;
        core.ask(
            thread.clone(),
            format!("rename the meeting {moves} <say>{script}</say>"),
        )
        .unwrap();
        first_word(core, &thread).await;
        let all = vec!["m03".to_owned(), "m07".to_owned()];
        if moves {
            core.move_meetings(all.clone(), Some("work".into()))
                .unwrap();
        }
        while core.ask_live(thread.clone(), u64::MAX).await.is_some() {}
        let mut last = core.ask_conversation(thread).unwrap().messages;
        let state = last.pop().unwrap().proposals.remove(0).state;
        if moves {
            assert!(
                matches!(&state, AskChangeState::Failed { text } if text.contains("not in the folder")),
                "{state:?}"
            );
            core.move_meetings(all, Some("home".into())).unwrap();
        } else {
            assert_eq!(state, AskChangeState::Done { by_itself: true });
        }
    }
}

/// Asks, waits for the end, and gives the last message.
async fn whole(core: &OpenstyleCore, thread: &str, text: &str, script: &Value) -> AskConversation {
    core.ask(thread.into(), format!("{text} <say>{script}</say>"))
        .unwrap();
    while core.ask_live(thread.into(), u64::MAX).await.is_some() {}
    core.ask_conversation(thread.into()).unwrap()
}

fn fence(action: &Value) -> String {
    format!("\n```openstyle-action\n{action}\n```\n")
}

fn titles(case: &Case) -> String {
    case.sql("SELECT id, title, folder_id FROM meetings ORDER BY id;")
}

/// "Always" counts for the folder that a meeting leaves and for the one where it goes, and only while it is there.
#[tokio::test(flavor = "multi_thread")]
async fn a_move_by_itself_stays_in_the_allowed_folders() {
    let case = Case::new();
    case.fill(8);
    with_server(&case);
    case.sql("INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES ('soon', 'Soon gone', 1, 1);
        INSERT INTO settings (key, value) VALUES ('chat_auto_allow_folders', '[\"home\",\"work\",\"soon\"]');
        UPDATE meetings SET folder_id = 'soon' WHERE id = 'm00';");
    let core = &case.core;
    let to = |folder: Value| json!({"type": "move_meeting", "meeting": "m03", "folder": folder});
    let waits = AskChangeState::Waits;
    let done = AskChangeState::Done { by_itself: true };
    case.sql("INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES ('other', 'Other', 1, 1);");
    let new = json!({"type": "move_meeting", "meeting": "m03", "create_folder": "Brand new"});
    let from = json!({"type": "move_meeting", "meeting": "m04", "folder": "work"});
    for (n, (action, state)) in [
        (to(json!("other")), &waits),
        (to(json!(null)), &waits),
        (new, &waits),
        // `m04` is in no folder.
        (from, &waits),
        (to(json!("inner")), &done),
    ]
    .iter()
    .enumerate()
    {
        let before = titles(&case);
        let thread = core.new_ask_thread(AskScope::All).unwrap().id;
        let script = json!([{"content": format!("Yes.{}", fence(action))}]);
        let all = whole(core, &thread, &format!("move the meeting {n}"), &script).await;
        let last = all.messages.last().unwrap();
        assert_eq!(&last.proposals[0].state, *state, "{action}");
        assert_eq!(titles(&case) == before, *state == &waits, "{action}");
    }
    assert!(
        !case
            .sql("SELECT name FROM meeting_folders;")
            .contains("Brand new")
    );

    // The folder goes away between the proposal and the end. Its id is still in the setting.
    let rename = json!({"type": "rename_meeting", "meeting": "m00", "title": "New"});
    let script = json!([{"calls": [["propose_action", rename]]}, {"content": ["Now ", "it ", "is ", "so."], "gap": 400}]);
    let thread = core.new_ask_thread(AskScope::All).unwrap().id;
    core.ask(
        thread.clone(),
        format!("rename the meeting <say>{script}</say>"),
    )
    .unwrap();
    first_word(core, &thread).await;
    core.move_meetings(vec!["m00".into()], Some("work".into()))
        .unwrap();
    core.delete_meeting_folder("soon".into()).unwrap();
    while core.ask_live(thread.clone(), u64::MAX).await.is_some() {}
    let last = core.ask_conversation(thread).unwrap().messages.pop();
    assert_eq!(last.unwrap().proposals[0].state, waits);
    assert!(!titles(&case).contains("\"New\""));
}

/// The name and the join of a voice are one change.
#[tokio::test(flavor = "multi_thread")]
async fn a_speaker_changes_whole_or_not_at_all() {
    let case = Case::new();
    case.fill(4);
    case.sql("UPDATE meeting_segments SET source = 'system', speaker_label = 1 + idx % 2 WHERE meeting_id = 'm01';
        INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label) VALUES ('x1', 'm01', 'system', 90, 1, 2, 'One', 'ok', '1'), ('x2', 'm01', 'system', 91, 3, 4, 'Two', 'ok', '2');
        CREATE TRIGGER no BEFORE INSERT ON meeting_speakers WHEN NEW.display_name = 'Boom' BEGIN SELECT RAISE(ABORT, 'no'); END;");
    let scope = json!({"kind": "meeting", "id": "m01"});
    let rows = || {
        case.sql(
            "SELECT speaker_label, display_name, merged_into FROM meeting_speakers ORDER BY 1;",
        )
    };
    let change = |name: &str| {
        let raw =
            json!({"type": "rename_speaker", "speaker": "1", "merge_into": "2", "name": name});
        let all = case.core.ask_changes(&scope, "", &[raw], true).unwrap();
        all.1[0] == true
    };
    assert!(!change("Boom"));
    assert_eq!(rows(), "");
    assert!(change("Ana"));
    let now: Value = serde_json::from_str(&rows()).unwrap();
    let all = json!([{"speaker_label": "1", "display_name": "Ana", "merged_into": "2"}]);
    assert_eq!(now, all);
}

/// A model that got no tools calls one. Nothing runs, and no second request goes out.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_without_tools() {
    let case = Case::new();
    case.fill(4);
    with_server(&case);
    case.sql("UPDATE model_configs SET model_id = 'server/s/gemma-4-e2b';");
    let rename = json!({"type": "rename_meeting", "meeting": "M1", "title": "New"});
    let thread = case.core.new_ask_thread(AskScope::All).unwrap().id;
    for (text, script) in [
        (
            "rename it",
            json!([{"content": "Yes.", "calls": [["propose_action", rename]]}, {"content": "Again."}]),
        ),
        (
            "rename that",
            json!([{"calls": [["propose_action", rename]]}, {"content": "Again."}]),
        ),
    ] {
        let before = case.fake.seen().len();
        let all = whole(&case.core, &thread, text, &script).await;
        assert_eq!(case.fake.seen().len(), before + 1);
        let last = all.messages.last().unwrap();
        match &*last.text {
            "Yes." => assert!(last.proposals.is_empty() && all.failure.is_none()),
            _ => assert!(last.is_user && all.failure.is_some()),
        }
    }
}

/// The answer cannot be saved. Then its changes are not made, and the next try makes them once.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_is_not_saved_changes_nothing() {
    let case = Case::new();
    case.fill(8);
    with_server(&case);
    case.sql("INSERT INTO settings (key, value) VALUES ('chat_auto_allow_folders', '[\"home\"]');
        CREATE TRIGGER no BEFORE INSERT ON chat_messages WHEN NEW.role = 'assistant' BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;");
    let core = &case.core;
    let folder = AskScope::Folder { id: "home".into() };
    let thread = core.new_ask_thread(folder).unwrap().id;
    let rename = json!({"type": "rename_meeting", "meeting": "M1", "title": "New"});
    let script = json!([{"content": format!("Yes.{}", fence(&rename))}]);
    let before = titles(&case);
    let all = whole(core, &thread, "rename the meeting", &script).await;
    assert_eq!(
        all.failure.as_deref(),
        Some("Openstyle could not save the answer.")
    );
    assert!(all.messages.len() == 1 && titles(&case) == before);
    case.sql("DROP TRIGGER no;");
    let all = whole(core, &thread, "rename the meeting", &script).await;
    assert!(all.messages.len() == 2 && all.failure.is_none());
    assert_eq!(
        all.messages[1].proposals[0].state,
        AskChangeState::Done { by_itself: true }
    );
    assert_eq!(titles(&case).matches("\"New\"").count(), 1);
}

/// A model that does not end: the app takes only a part of its text and of its calls.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_without_measure() {
    let case = Case::new();
    case.fill(4);
    with_server(&case);
    let core = &case.core;
    let thread = core.new_ask_thread(AskScope::All).unwrap().id;
    let calls: Vec<Value> = (0..30).map(|_| json!(["list_meetings", {}])).collect();
    let script = json!([{"calls": calls}, {"content": "Done."}]);
    let all = whole(core, &thread, "Look", &script).await;
    assert_eq!(all.messages.last().unwrap().text, "Done.");
    let seen = case.fake.seen();
    let texts = seen.last().unwrap()["body"]["messages"].as_array().unwrap();
    let texts: Vec<&str> = texts
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap())
        .collect();
    assert_eq!(texts.len(), 30);
    let refused = texts.iter().filter(|t| t.contains("at most 8 calls"));
    assert_eq!(refused.count(), 22);

    let script = json!([{"content": "word ".repeat(100), "repeat": 700}]);
    let all = whole(core, &thread, "Write", &script).await;
    let last = all.messages.last().unwrap();
    assert_eq!(last.end, AskEnd::Cut);
    assert!(
        (200_000..300_000).contains(&last.text.len()),
        "{}",
        last.text.len()
    );
}

/// The model names a meeting that nobody knows, or one that does not fit. Nothing else takes its place.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_a_meeting_that_nobody_knows() {
    let case = Case::new();
    case.fill(8);
    case.sql("UPDATE meeting_segments SET source = 'system', speaker_label = '1' WHERE idx = 0;
        INSERT OR REPLACE INTO meeting_summaries (meeting_id, summary_json, markdown, created_at) VALUES ('m01', '{\"overview\":\"x\",\"keyPoints\":[],\"decisions\":[],\"openQuestions\":[],\"actionItems\":[{\"task\":\"Send it\",\"owner\":null,\"due\":null}]}', 'x', 1);");
    let scope = json!({"kind": "meeting", "id": "m01"});
    let all = json!({"kind": "all"});
    let say = |scope: &Value, raw: Value| {
        let all = case.core.ask_changes(scope, "", &[raw], false).unwrap();
        all.1[0].clone()
    };
    for key in ["meeting", "meeting_id"] {
        for (scope, mut raw) in [
            (&scope, json!({"type": "rename_meeting", "title": "New"})),
            (&scope, json!({"type": "set_meeting_tags", "add": ["x"]})),
            (
                &scope,
                json!({"type": "rename_speaker", "speaker": "1", "name": "Ana"}),
            ),
            (
                &scope,
                json!({"type": "set_action_item_done", "item": "A1"}),
            ),
            (&scope, json!({"type": "move_meeting", "folder": "home"})),
        ] {
            assert!(say(scope, raw.clone()).is_object(), "{raw}");
            raw[key] = json!("gone");
            assert!(say(scope, raw.clone()).is_string(), "{raw}");
        }
    }
    let task =
        |meeting: &str| json!({"type": "set_action_item_done", "item": "A1", "meeting": meeting});
    assert!(say(&all, task("m01")).is_object());
    assert!(say(&all, task("m02")).is_string());
    let voice = |meeting: &str| json!({"type": "rename_speaker", "speaker": "SP1", "name": "Ana", "meeting": meeting});
    let own: Vec<bool> = (0..8)
        .map(|m| say(&all, voice(&format!("m0{m}"))).is_object())
        .collect();
    assert_eq!(own.iter().filter(|o| **o).count(), 1, "{own:?}");
    let many = |names: Value| json!({"type": "move_meeting", "folder": "home", "meetings": names});
    assert!(say(&all, many(json!(["m01", "m02"]))).is_object());
    assert!(say(&all, many(json!(["m01", "gone"]))).is_string());
}
