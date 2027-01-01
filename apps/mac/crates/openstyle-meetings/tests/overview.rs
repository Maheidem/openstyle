//! The overview of a folder against the TypeScript of the Electron app, on made summaries. All are fictional.

mod common;

use common::{Random, compare};
use openstyle_meetings::{
    enhance::pieces::tokens,
    memory::{self, Place},
    overview::{self, Input, Kind, Marks, Meeting},
    standing,
};
use openstyle_providers::{
    profile::{Profile, Registry},
    sampling::Task,
};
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

#[test]
fn what_the_model_reads_and_writes() {
    let mut random = Random(23);
    let (mut prompts, mut groups, mut descriptions, mut all_points, mut all_items) =
        (vec![], vec![], vec![], vec![], vec![]);
    let marks = ["- ", "* ", "2. ", "3) ", "\u{201c}", "'", "", ""];
    let line = |r: &mut Random| {
        let more = if r.below(2) == 0 {
            r.text(60)
        } else {
            String::new()
        };
        format!(
            "{}{} {more}{}",
            r.pick(&marks),
            text(r),
            r.pick(&["", ".", "! Yes", "\u{201d}", "。"])
        )
    };
    for _ in 0..800 {
        let lines: Vec<String> = (0..random.below(25)).map(|_| line(&mut random)).collect();
        let (name, about) = (
            random.text(6),
            (random.below(2) > 0).then(|| line(&mut random).repeat(4)),
        );
        let language = (random.below(2) > 0).then_some("pt");
        prompts.push((
            vec![json!(name), json!(about), json!(language), json!(lines)],
            json!([
                standing::description_prompt(&name, language),
                standing::description_of(&lines),
                standing::standing_prompt(&name, about.as_deref(), language),
                standing::standing_of(&lines),
            ]),
        ));
        let window = [None, Some(700), Some(1_600), Some(8_192)][random.below(4)];
        let mut profile = Profile::new(Task::Summarize, "server", "m", None, &Registry::NotAsked);
        profile.window = window;
        let system = random.text(300);
        let long: Vec<String> = lines.iter().map(|l| l.repeat(1 + l.len() % 7)).collect();
        let own = [
            (300, standing::DESCRIPTION_INPUT),
            (900, standing::STANDING_INPUT),
        ]
        .map(|(most, input)| {
            standing::groups(
                &long,
                standing::room_for_notes(&profile, &system, most, input),
            )
        });
        groups.push((
            vec![json!(long), json!(window), json!(tokens(&system))],
            json!(own),
        ));
        let raw = lines.iter().take(6).cloned().collect::<Vec<_>>().join(" ");
        descriptions.push((vec![json!(raw)], json!(standing::clean_description(&raw))));
        all_points.push((
            vec![json!(lines)],
            json!(standing::points(lines.iter().map(String::as_str))),
        ));

        let count = 1 + random.below(4);
        let names: Vec<(String, usize)> = (1..=count).map(|i| (format!("M{i}"), i)).collect();
        let sources = ["M1", "[m2]", "M1, M3", "M9", "none", "M2 and M1", "M12"];
        let raw: Value = lines
            .iter()
            .map(|l| json!({"text": l, "sources": (0..random.below(3)).map(|_| *random.pick(&sources)).collect::<Vec<_>>()}))
            .collect();
        let input = Input {
            lines: vec![],
            description: None,
            language: None,
            hash: String::new(),
            names: names.iter().cloned().collect(),
        };
        for (kind, most) in [(Kind::Decision, 10), (Kind::Question, 8)] {
            let own: Vec<Value> = standing::items(&raw, kind, &input)
                .into_iter()
                .map(|i| json!([i.text, i.names]))
                .collect();
            all_items.push((vec![raw.clone(), json!(names), json!(most)], json!(own)));
        }
    }
    let formats = [standing::description_format(), standing::standing_format()]
        .map(|f| json!([f.name, f.version]));
    compare("folder_formats", vec![(vec![], json!(formats))]);
    compare("folder_prompts", prompts);
    compare("folder_groups", groups);
    compare("folder_description", descriptions);
    compare("folder_points", all_points);
    compare("folder_items", all_items);
}

#[test]
fn what_a_model_knows_of_earlier_meetings() {
    const WORDS: [&str; 30] = [
        "Ana", "Souza", "ana", "iPhone", "ecoATM", "CRM", "The", "We", "we", "Monday", "maio",
        "Não", "Então", "É", "Søren", "O'Neil", "Jean-Luc", "x", "X", "会議", "K8s", "Ok", "said",
        "price", "I'm", "Opnstyle", "ß", "ǅ", "2026", "𝐀b",
    ];
    const MARKS: [&str; 12] = [
        " ", " ", " ", " ", " ", ". ", "! ", "\n", " - ", ": ", "… ", ", ",
    ];
    let mut random = Random(24);
    let say = |r: &mut Random, most: usize| {
        let words = (0..r.below(most)).map(|_| format!("{}{}", r.pick(&WORDS), r.pick(&MARKS)));
        words.collect::<String>()
    };
    let (mut terms, mut texts) = (vec![], vec![]);
    for i in 0..1200 {
        let said: Vec<String> = (0..random.below(5)).map(|_| say(&mut random, 40)).collect();
        let own: Vec<String> = (0..random.below(4))
            .map(|_| (*random.pick(&WORDS)).into())
            .collect();
        let found = memory::terms(said.iter().map(String::as_str));
        let all = memory::with_terms(own.clone(), &found);
        terms.push((vec![json!(said), json!(own)], json!([found, all])));
        let places: Vec<Place> = (0..random.below(7))
            .map(|n| {
                // At noon in the time zone of the test, which is that of node too.
                let day = 1 + random.below(28);
                let at = (random.below(6) > 0).then(|| 1_772_280_000_000 + day as i64 * 86_400_000);
                Place {
                    id: (n * 7 % 5) as i64 + i * 10,
                    meeting: format!("m{}", random.below(4)),
                    kind: if random.below(2) == 0 {
                        "summary"
                    } else {
                        "transcript"
                    }
                    .into(),
                    at,
                    day: at.map(|t| openstyle_meetings::calendar::iso(t)[..10].into()),
                    text: say(&mut random, 90),
                }
            })
            .collect();
        let rows = places.iter().map(|p| json!({"chunkId": p.id, "meetingId": p.meeting, "kind": p.kind, "at": p.at, "text": p.text}));
        let rows: Vec<Value> = rows.collect();
        let own = memory::memory("m", places).map(|m| json!([m.text, m.chunk_ids]));
        texts.push((vec![json!(rows)], json!(own)));
    }
    compare("memory_terms", terms);
    compare("memory_text", texts);
}

/// 300 meetings with 4,800 items. Before each text was read only once, this took more than half a minute, also in a
/// release build.
#[test]
fn a_big_folder() {
    let mut random = Random(25);
    let words = [
        "river", "piano", "ladder", "window", "basket", "candle", "harbour", "engine", "meadow",
        "pencil", "bridge", "violin", "contract", "price",
    ];
    let mut list = |count: usize| -> Vec<String> {
        let item = |r: &mut Random| {
            let said: Vec<&str> = (0..14).map(|_| *r.pick(&words)).collect();
            format!("The team {} {}", said.join(" "), r.below(1000))
        };
        (0..count).map(|_| item(&mut random)).collect()
    };
    let all: Vec<Meeting> = (0..300)
        .map(|i| {
            let tasks: Vec<Value> = list(6).into_iter().map(|t| json!({ "task": t })).collect();
            let summary =
                json!({"decisions": list(5), "openQuestions": list(5), "actionItems": tasks});
            Meeting {
                id: format!("m{i}"),
                started_at: Some(i),
                summary: Some(summary.to_string()),
                ..Meeting::default()
            }
        })
        .collect();
    let began = std::time::Instant::now();
    assert!(overview::input(&all, &Marks::default(), None, None).is_some());
    let time = began.elapsed();
    println!("{time:?}");
    assert!(time.as_secs() < 15, "{time:?}");
}
