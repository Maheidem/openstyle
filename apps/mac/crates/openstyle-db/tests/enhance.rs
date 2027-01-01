//! The writes of Enhance and Summarize, and the save points. All data is fictional.

use openstyle_db::{
    Db,
    enhance::{Checkpoint, Suggestion, Summary},
    runs::{Call, Link, NewRun},
};
use serde_json::json;
use std::path::Path;

fn open(folder: &Path) -> Db {
    let vec0 = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../electron/node_modules/sqlite-vec-darwin-arm64/vec0.dylib"
    );
    let mut db = Db::open_or_create(folder, vec0.as_ref()).unwrap();
    db.conn
        .execute_batch(
            "INSERT INTO meetings (id, status, title, title_source) VALUES ('a', 'transcribed', 'Meeting', 'default');
             INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label)
               VALUES ('s1', 'a', 'mic', 0, 0, 1, 'hi', 'ok', NULL), ('s2', 'a', 'system', 1, 1, 2, 'yo', 'ok', '2'),
                 ('s3', 'a', 'system', 2, 2, 3, ' ', 'ok', '1'), ('s4', 'a', 'system', 3, 3, 4, 'x', 'failed', '1');
             INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, merged_into, updated_at)
               VALUES ('a', '2', 'Old', '1', 1), ('a', '1', 'Ana', NULL, 1);",
        )
        .unwrap();
    let run = NewRun {
        id: "r".into(),
        scope: "meeting".into(),
        scope_id: "a".into(),
        kind: "enhance".into(),
        started_by: "button".into(),
        graph_version: 1,
        started_at: 1,
    };
    assert!(db.start_run(&run).unwrap());
    db
}

fn link(target: &str) -> Link {
    Link {
        target: "segment".into(),
        target_id: target.into(),
        seq: 0,
        applied: true,
        reason: None,
        text: Some("x".into()),
        verdict: None,
    }
}

fn count(db: &Db, table: &str) -> i64 {
    db.conn
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn the_results_of_a_run() {
    let folder = tempfile::tempdir().unwrap();
    let mut db = open(folder.path());
    // The voice after the merge, and its name. No empty text, and none that failed.
    let input = db.enhance_input("a").unwrap();
    let shown: Vec<_> = input
        .iter()
        .map(|i| (&*i.id, i.label.as_deref(), i.name.as_deref()))
        .collect();
    assert_eq!(shown, [("s1", None, None), ("s2", Some("1"), Some("Ana"))]);

    let (call, _) = db
        .add_call(&Call {
            run: "r".into(),
            ..Call::default()
        })
        .unwrap()
        .unwrap();
    let texts = [
        ("s1".to_owned(), Some("Hi.".to_owned())),
        ("s2".into(), None),
    ];
    db.save_corrections(&texts, &[(call, link("s1"))]).unwrap();
    assert_eq!(
        db.segments("a").unwrap()[0].enhanced.as_deref(),
        Some("Hi.")
    );
    assert_eq!(count(&db, "llm_call_links"), 1);

    // The name of the person stays.
    let suggestion = Suggestion {
        label: "1".into(),
        name: "Bea".into(),
        evidence: "I am Bea".into(),
        kind: "name".into(),
    };
    db.save_suggestions("a", &[suggestion], &[], 5).unwrap();
    let voices = db.speaker_rows("a").unwrap();
    let one = voices.iter().find(|v| v.label == "1").unwrap();
    assert_eq!(
        (one.name.as_deref(), one.suggested_name.as_deref()),
        (Some("Ana"), Some("Bea"))
    );

    for n in 1..=2 {
        let summary = Summary {
            markdown: format!("# {n}"),
            json: "{}".into(),
            created_at: n,
            ..Summary::default()
        };
        db.save_summary("a", Some("r"), &summary, &[]).unwrap();
        // The same once more, as after a crash.
        db.save_summary("a", Some("r"), &summary, &[]).unwrap();
    }
    assert_eq!(db.summary_texts("a").unwrap().1.as_deref(), Some("# 2"));
    assert_eq!(
        (
            count(&db, "meeting_summaries"),
            count(&db, "meeting_summary_versions")
        ),
        (1, 1)
    );
    assert_eq!(db.enhance_facts("a").unwrap().unwrap().status, "summarized");

    // At most twenty tags, and none twice.
    let names = |from: usize, to: usize| (from..to).map(|n| format!("t{n:02}")).collect::<Vec<_>>();
    assert_eq!(db.suggest_tags("a", &names(0, 15), 1).unwrap().len(), 15);
    assert_eq!(
        db.suggest_tags("a", &names(10, 30), 1).unwrap(),
        names(15, 20)
    );
    assert_eq!(
        db.suggest_tags("gone", &names(0, 2), 1).unwrap(),
        Vec::<String>::new()
    );
    db.conn
        .execute(
            "INSERT INTO meetings (id, status) VALUES ('b', 'transcribed')",
            [],
        )
        .unwrap();
    db.suggest_tags("b", &names(7, 8), 1).unwrap();
    assert_eq!(db.tags_by_use(2).unwrap(), ["t07", "t00"]);

    assert!(db.suggest_title("a", "The garden").unwrap());
    assert!(
        !db.suggest_title("a", "Again").unwrap(),
        "it has a title already"
    );
    assert!(
        !db.suggest_title("b", "No").unwrap(),
        "nobody knows who gave the old title"
    );
}

/// A save point of the Electron app is no error. The run only cannot go on from there.
#[test]
fn save_points() {
    let folder = tempfile::tempdir().unwrap();
    let mut db = open(folder.path());
    assert_eq!(db.checkpoint("r", 1).unwrap(), Checkpoint::None);
    for n in 0..2 {
        db.save_checkpoint("r", 1, &json!({ "n": n })).unwrap();
    }
    assert_eq!(
        db.checkpoint("r", 1).unwrap(),
        Checkpoint::Own(json!({ "n": 1 }))
    );
    assert_eq!(
        (
            db.checkpoint("r", 2).unwrap(),
            count(&db, "llm_checkpoints")
        ),
        (Checkpoint::Foreign, 1)
    );
    db.conn
        .execute("UPDATE llm_checkpoints SET checkpoint = x'7b'", [])
        .unwrap();
    assert_eq!(
        db.checkpoint("r", 1).unwrap(),
        Checkpoint::Foreign,
        "half of a text"
    );

    db.delete_checkpoints("r").unwrap();
    db.conn
        .execute("INSERT INTO llm_checkpoints (thread_id, checkpoint_ns, checkpoint_id, type, checkpoint, metadata) VALUES ('r', '', '1ef', 'json', '{\"v\":4}', '{}')", [])
        .unwrap();
    assert_eq!(db.checkpoint("r", 1).unwrap(), Checkpoint::Foreign);
    assert_eq!(count(&db, "llm_checkpoints"), 1, "looking changes nothing");
    db.delete_checkpoints("r").unwrap();
    assert_eq!(db.checkpoint("r", 1).unwrap(), Checkpoint::None);
}
