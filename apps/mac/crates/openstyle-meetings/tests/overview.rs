//! The overview of a folder against the TypeScript of the Electron app, on made summaries. All are fictional.

mod common;

use common::{Random, compare};
use openstyle_meetings::overview::{self, Kind, Meeting};
use serde_json::{Value, json};

const ITEMS: [&str; 16] = [
    "We ship the new release on Friday.",
    "Ship the new release on Friday",
    "Agreed to ship the new release on friday with the team.",
    "The price of the lamp goes up to 90 euros",
    "The price of the lamp goes up to 95 euros",
    "Ana sends the contract to the client",
    "Send the contract to the client",
    "  Enviar  o contrato\nao cliente na segunda ",
    "Enviar o contrato ao cliente na segunda",
    "Who pays for the garden?",
    "Who pays for the garden and the gate?",
    "Ok",
    "",
    "   ",
    "会議は金曜日です。",
    "The force 6 wind is too strong for the 3.5 m boat, so we wait one more week and then we decide again about the long trip along the coast with all of the people who said yes in the last meeting, and also with the others who did not answer until now but who can still come",
];

fn text(random: &mut Random) -> String {
    match random.below(6) {
        0 => random.text(12),
        _ => (*random.pick(&ITEMS)).into(),
    }
}

fn texts(random: &mut Random) -> Value {
    match random.below(12) {
        0 => Value::Null,
        1 => json!("no list"),
        2 => json!([1, null, text(random)]),
        _ => (0..random.below(5)).map(|_| json!(text(random))).collect(),
    }
}

fn summary(random: &mut Random) -> Option<String> {
    let who = |r: &mut Random| {
        json!([None, Some("Ana"), Some(" ana "), Some("Søren"), Some("")][r.below(5)])
    };
    match random.below(12) {
        0 => return None,
        1 => return Some("{broken".into()),
        2 => return Some("7".into()),
        3 => return Some("[]".into()),
        _ => {}
    }
    let tasks: Vec<Value> = (0..random.below(5))
        .map(|_| json!({"task": text(random), "owner": who(random), "due": who(random)}))
        .collect();
    let parts = [random.text(20), text(random), String::new()];
    Some(
        json!({
            "overview": format!("{} {}", random.pick(&parts), text(random)),
            "keyPoints": texts(random), "decisions": texts(random), "openQuestions": texts(random),
            "actionItems": if random.below(8) == 0 { json!([null, 3]) } else { json!(tasks) },
        })
        .to_string(),
    )
}

fn meetings(random: &mut Random) -> Vec<Meeting> {
    let count = random.below(8);
    (0..count)
        .map(|i| Meeting {
            id: format!("m{i}"),
            title: [None, Some("Weekly  plan".into()), Some(random.text(8))][random.below(3)]
                .clone(),
            started_at: (random.below(6) > 0)
                .then(|| (i as i64 - random.below(2) as i64) * 86_400_000),
            language: [None, Some("en"), Some("pt"), Some("")][random.below(4)].map(Into::into),
            summary: summary(random),
            markdown: match random.below(3) {
                0 => None,
                1 => Some(format!(
                    "# Title\n\n- **{}**\n1. {}",
                    text(random),
                    random.text(9)
                )),
                _ => Some("\n  \n".into()),
            },
        })
        .collect()
}

fn row(m: &Meeting) -> Value {
    json!({"id": m.id, "title": m.title, "started_at": m.started_at, "language": m.language, "summary_json": m.summary, "markdown": m.markdown})
}

#[test]
fn small_rules() {
    let mut random = Random(21);
    let (mut keys, mut cuts) = (vec![], vec![]);
    for i in 0..1500 {
        let text = if i % 2 == 0 {
            text(&mut random)
        } else {
            random.text(60)
        };
        let own = [
            overview::key("m1", &text),
            overview::curated_key(Kind::Decision, &text),
            overview::curated_key(Kind::Question, &text),
        ];
        keys.push((vec![json!("m1"), json!(text)], json!(own)));
        let most = 5 + random.below(160);
        cuts.push((
            vec![json!(text), json!(most)],
            json!(overview::cut(&text, most)),
        ));
    }
    compare("overview_keys", keys);
    compare("overview_cut", cuts);
}

#[test]
fn notes_and_groups() {
    let mut random = Random(22);
    let (mut gists, mut notes, mut languages, mut groups) = (vec![], vec![], vec![], vec![]);
    for _ in 0..600 {
        let all = meetings(&mut random);
        for m in &all {
            let read = overview::read(m.summary.as_deref());
            let gist = overview::gist(read.as_ref(), m.markdown.as_deref());
            gists.push((vec![json!(m.summary), json!(m.markdown)], json!(gist)));
            notes.push((vec![row(m)], json!(overview::note(m))));
        }
        let rows = json!(all.iter().map(row).collect::<Vec<_>>());
        languages.push((
            vec![rows.clone()],
            json!(overview::main_language(all.iter())),
        ));
        let (decisions, tasks, questions) = overview::collect(&all);
        let own = [(decisions, false), (tasks, true), (questions, false)].map(|(list, by_owner)| {
            let items = overview::group(&list, &all, by_owner).into_iter();
            let items = items.map(|i| json!({"text": i.text, "owner": i.owner, "due": i.due, "sources": i.meetings, "keys": i.keys}));
            items.collect::<Vec<_>>()
        });
        groups.push((vec![rows], json!(own)));
    }
    compare("overview_gist", gists);
    compare("overview_note", notes);
    compare("overview_language", languages);
    compare("overview_groups", groups);
}
