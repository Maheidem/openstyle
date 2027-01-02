//! Which voice is which person, against the TypeScript of the Electron app. All voices and names are made.

mod common;

use common::{Random, compare};
use openstyle_meetings::voices::{self, Hints, Person, Voice};
use serde_json::{Value, json};
use std::collections::HashMap;

const NAMES: [&str; 14] = [
    "Ana Souza",
    "ana",
    "Ana",
    "Søren Lind",
    "soren",
    "Søren",
    "Jo",
    "Jo Lind",
    "Candidate",
    "Speaker 2",
    "Zoe",
    " zoe  ",
    "Émile@example.com",
    "",
];
const TITLES: [&str; 7] = [
    "Interview with Ana",
    "Entrevista técnica",
    "Weekly plan",
    "Screening: Emile",
    "Live  coding with Zoe",
    "The interviews of May",
    "candidate Søren",
];

fn names(random: &mut Random, most: usize) -> Vec<String> {
    (0..random.below(most))
        .map(|_| (*random.pick(&NAMES)).into())
        .collect()
}

/// Near one of four voices, or far from all.
fn vector(random: &mut Random) -> Vec<f32> {
    let (center, noise) = (random.below(4), [0.0, 0.1, 0.35, 0.7, 1.2][random.below(5)]);
    let all = (0..12).map(|i| {
        let own = if i % 4 == center { 1.0 } else { 0.1 };
        own + noise * (random.below(2001) as f64 / 1000.0 - 1.0)
    });
    voices::unit(all).unwrap()
}

fn persons(random: &mut Random) -> Vec<Person> {
    let all = (0..random.below(7)).map(|i| Person {
        id: format!("p{i}"),
        name: (*random.pick(&NAMES[..12])).into(),
        aliases: names(random, 3),
        is_owner: random.below(9) == 0,
        vector: if random.below(20) == 0 {
            vec![]
        } else {
            vector(random)
        },
        samples: random.below(4) as i64,
    });
    all.collect()
}

fn as_json(p: &Person) -> Value {
    json!({"id": p.id, "displayName": p.name, "nameNorm": "", "aliases": p.aliases, "isOwner": p.is_owner, "embedding": p.vector, "sampleCount": p.samples, "totalSpeechMs": 1})
}

const SPEECH: [i64; 9] = [
    0, 4_000, 7_999, 8_000, 14_999, 15_000, 29_000, 31_000, 900_000,
];

#[test]
fn numbers_and_names() {
    let mut random = Random(31);
    let (mut blends, mut assigned, mut aliases) = (vec![], vec![], vec![]);
    for n in 0..1200 {
        let size = 1 + random.below(20);
        let mut numbers = |zero: bool| -> Vec<f64> {
            (0..size)
                .map(|_| {
                    if zero {
                        0.0
                    } else {
                        random.below(20_001) as f64 / 999.0 - 10.0
                    }
                })
                .collect()
        };
        let (a, b) = (numbers(n % 50 == 0), numbers(n % 70 == 0));
        let (x, y) = (
            *random.pick(&[0, 1, 20_000, 480_000]),
            *random.pick(&[0, 9_000, 120_000, 3_000_000]),
        );
        let own = match (voices::unit(a.clone()), voices::unit(b.clone())) {
            (Some(one), Some(two)) => json!([
                voices::likeness(&one, &two),
                voices::blend((&one, x), (&two, y))
            ]),
            (one, two) => json!([one, two]),
        };
        blends.push((vec![json!(a), json!(x), json!(b), json!(y)], own));

        let (rows, columns) = (random.below(7), 1 + random.below(7));
        let scores: Vec<Vec<f64>> = (0..rows)
            .map(|_| {
                (0..columns)
                    .map(|_| {
                        if random.below(3) == 0 {
                            -1.0
                        } else {
                            random.below(100) as f64 / 100.0
                        }
                    })
                    .collect()
            })
            .collect();
        let own: Vec<i64> = voices::assign(&scores)
            .into_iter()
            .map(|c| c.map_or(-1, |c| c as i64))
            .collect();
        assigned.push((vec![json!(scores)], json!(own)));

        let text = match random.below(8) {
            0 => "{broken".into(),
            1 => "{}".into(),
            2 => json!([1, null, "Ana", ["x"]]).to_string(),
            _ => json!(names(&mut random, 6)).to_string(),
        };
        let name = *random.pick(&NAMES);
        let all = voices::aliases(&text);
        let clean = voices::clean_aliases(all.iter().map(String::as_str), Some(name));
        aliases.push((vec![json!(text), json!(name)], json!([all, clean])));
    }
    compare("voice_blend", blends);
    compare("voice_assign", assigned);
    compare("voice_aliases", aliases);
}

#[test]
fn who_speaks() {
    let mut random = Random(32);
    let (mut found, mut guests, mut sure) = (vec![], vec![], 0);
    for _ in 0..3000 {
        let persons = persons(&mut random);
        let count = random.below(5);
        let voices: Vec<Voice> = (0..count)
            .map(|i| Voice {
                label: format!("{}", i + 1),
                vector: vector(&mut random),
                speech_ms: *random.pick(&SPEECH),
            })
            .collect();
        let mut rejected = vec![];
        for v in &voices {
            for p in &persons {
                if random.below(12) == 0 {
                    rejected.push((v.label.clone(), p.id.clone()));
                }
            }
        }
        let hints = Hints {
            guests: names(&mut random, 4),
            regulars: names(&mut random, 4),
            owner: names(&mut random, 3),
            with_owner: random.below(3) == 0,
            not: rejected.iter().cloned().collect(),
        };
        let clusters: Vec<Value> = voices
            .iter()
            .map(|v| json!({"label": v.label, "embedding": v.vector, "speechMs": v.speech_ms}))
            .collect();
        let prints: Vec<Value> = persons.iter().map(as_json).collect();
        let own: Vec<Value> = voices::find(&voices, &persons, &hints)
            .into_iter()
            .map(|m| {
                sure += usize::from(m.is_sure);
                json!({"label": m.label, "displayName": m.name, "rawCosine": m.likeness, "boostedScore": m.score, "margin": m.before, "decision": if m.is_sure { "auto" } else { "suggest" }})
            })
            .collect();
        let input = json!({
            "clusters": clusters, "voiceprints": prints, "attendeeNames": hints.guests, "folderRegularNames": hints.regulars,
            "ownerNames": hints.owner, "includeOwner": hints.with_owner, "rejected": rejected,
        });
        found.push((vec![input], json!(own)));

        // Mostly one voice, or one that says almost all.
        let labels: Vec<String> = (1..=[1, 1, 1, 2, 3, 0][random.below(6)])
            .map(|i| i.to_string())
            .collect();
        let all: HashMap<String, (Option<Vec<f32>>, i64)> = labels
            .iter()
            .filter_map(|l| {
                if random.below(10) == 0 {
                    return None;
                }
                let ms = if l == "1" {
                    *random.pick(&[400_000, 900_000, 7_000])
                } else {
                    *random.pick(&[5_000, 20_000, 30_000, 200_000])
                };
                Some((
                    l.clone(),
                    ((random.below(5) > 0).then(|| vector(&mut random)), ms),
                ))
            })
            .collect();
        let hints = Hints {
            guests: if random.below(4) == 0 {
                names(&mut random, 4)
            } else {
                vec![(*random.pick(&NAMES)).into()]
            },
            owner: if random.below(3) == 0 {
                names(&mut random, 2)
            } else {
                vec![]
            },
            ..Hints::default()
        };
        let title = (random.below(3) > 0).then(|| *random.pick(&TITLES));
        let own = voices::only_guest(&labels, title, &all, &persons, &hints);
        let speech: Vec<Value> = all.iter().map(|(l, (_, ms))| json!([l, ms])).collect();
        let vectors: Vec<Value> = all
            .iter()
            .filter_map(|(l, (v, _))| v.as_ref().map(|v| json!([l, v])))
            .collect();
        let input = json!({
            "allThemLabels": labels, "attendeeNames": hints.guests, "ownerNames": hints.owner, "meetingTitle": title,
            "speech": speech, "vectors": vectors, "voiceprints": prints,
        });
        guests.push((
            vec![input],
            json!(own.map(|(label, name)| json!({"label": label, "displayName": name}))),
        ));
    }
    println!("{sure} names without a question");
    assert!(sure > 50);
    compare("voice_find", found);
    let named = guests.iter().filter(|(_, own)| !own.is_null()).count();
    assert!(named > 500, "{named}");
    compare("voice_only_guest", guests);
}
