//! The rules of Enhance and Summarize against the TypeScript of the Electron app. All texts and names are
//! fictional.

mod common;

use common::{Random, compare};
use openstyle_meetings::enhance::{
    correct::{self, Answer, Fix},
    pieces::{self, Line, Text},
    speakers::{self, Kind, Known, Proposal, Shown},
    spelling,
};
use openstyle_meetings::merge::Speaker;
use serde_json::json;
use std::collections::HashMap;

/// Many words that the rules look for, so that each rule acts.
const WORDS: &str = "we ship the plan plans planned planning on Friday friday Tableau tableau RAG rag OpenAI openai GitHub git hub open style Openstyle Heidemann Heidemen heideman Ana ana gonna going to wanna want kinda kind of né não é tá está pra para pro o is are was has have had does do did no not never don't don’t can't nothing look looks looked looking at a an of in it you ya yes yeah yep because cause cuz cos I me Me them Them: 7 20 3.5 — … go. Go. ok? “quoted” (paren) state-of-the-art naïve ÇA ß Straße 你好 good bad house garden trees água ÁGUA is, the the, really really";

fn word<'w>(random: &mut Random) -> &'w str {
    let all: Vec<&str> = WORDS.split(' ').collect();
    random.pick(&all)
}

fn sentence(random: &mut Random, most: usize) -> Vec<String> {
    (0..random.below(most + 1))
        .map(|_| word(random).into())
        .collect()
}

/// What a model makes of a text: mostly small changes, sometimes a bad one.
fn changed(random: &mut Random, old: &[String]) -> Vec<String> {
    let mut new = old.to_vec();
    for _ in 0..random.below(4) {
        let at = random.below(new.len() + 1);
        let there = at < new.len();
        match random.below(9) {
            0 if there => _ = new.remove(at),
            1 => new.insert(at, word(random).into()),
            2 if there => new[at] = new[at].to_lowercase(),
            3 if there => new[at] = new[at].to_uppercase(),
            4 if there => new[at].push_str(random.pick(&["s", "ed", "ing", "es", ".", ",", "!"])),
            5 if there => new.insert(at, new[at].clone()),
            6 if there => {
                let all = [
                    ("is", "are"),
                    ("gonna", "going to"),
                    ("né", "não é"),
                    ("has", "had"),
                    ("not", "now"),
                    ("don’t", "do"),
                    ("plan", "plans"),
                    ("because", "cause"),
                ];
                if let Some((_, other)) = all.iter().find(|(w, _)| *w == new[at]) {
                    new[at] = (*other).into();
                }
            }
            7 => new.extend(sentence(random, 3)),
            _ if there => new[at] = word(random).into(),
            _ => {}
        }
    }
    new
}

fn spaced(random: &mut Random, words: &[String]) -> String {
    let mut out = String::new();
    for word in words {
        out += word;
        out += *random.pick(&[" ", " ", " ", " ", " ", "  ", "\n", "\u{a0}"]);
    }
    if random.below(3) > 0 {
        out.trim_end().into()
    } else {
        out
    }
}

const LABELS: [&str; 8] = [
    "Me",
    "Them",
    "Them 2",
    "Ana Lima",
    " Zoé  (ACME) ",
    "C++ [x]",
    "",
    "ß",
];

#[test]
fn corrections_that_count() {
    let mut random = Random(17);
    let (mut checked, mut last, mut labels) = (vec![], vec![], vec![]);
    let mut kinds: HashMap<String, usize> = HashMap::new();
    for n in 0..9_000 {
        let lines: Vec<Line> = (0..1 + random.below(4))
            .map(|i| {
                let words = sentence(&mut random, 12);
                Line {
                    id: format!("s{i}"),
                    display_label: (*random.pick(&LABELS)).into(),
                    text: spaced(&mut random, &words),
                }
            })
            .collect();
        let answers: Vec<Answer> = (0..random.below(6))
            .map(|_| {
                let line = random.pick(&lines).clone();
                let old: Vec<String> = line.text.split_whitespace().map(Into::into).collect();
                let mut new = changed(&mut random, &old);
                if random.below(6) == 0 {
                    // About half of it is new.
                    new = old
                        .iter()
                        .map(|w| match random.below(2) {
                            0 => w.clone(),
                            _ => word(&mut random).into(),
                        })
                        .collect();
                }
                let text = spaced(&mut random, &new);
                let label = match random.below(8) {
                    0 => format!("{}: ", line.display_label),
                    1 => format!("{} : ", line.display_label.to_uppercase()),
                    2 => "them  4:".into(),
                    _ => String::new(),
                };
                let id = match random.below(12) {
                    0 => "s9".into(),
                    1 => format!(" [{}] ", line.id),
                    2 => format!("[ {}", line.id),
                    _ => line.id,
                };
                labels.push((
                    vec![json!(format!("{label}{text}")), json!(line.display_label)],
                    json!(correct::without_label(
                        &format!("{label}{text}"),
                        &line.display_label
                    )),
                ));
                Answer {
                    id,
                    text: format!("{label}{text}"),
                }
            })
            .collect();
        let call = (n % 2 == 0).then_some(n);
        let (fixes, dropped) = correct::check(&answers, &lines, call);
        *kinds.entry("fix".into()).or_default() += fixes.len();
        for d in &dropped {
            *kinds.entry(format!("{:?}", d.reason)).or_default() += 1;
        }
        let ids: Vec<String> = lines.iter().map(|l| l.id.clone()).collect();
        let raw: HashMap<_, _> = lines
            .iter()
            .map(|l| (l.id.clone(), l.text.clone()))
            .collect();
        // Code changed some of them before the model saw them.
        let seen: HashMap<_, _> = raw
            .iter()
            .map(|(id, text)| {
                (
                    id.clone(),
                    openstyle_meetings::repeats::remove_repeated_words(text),
                )
            })
            .collect();
        last.push((
            vec![json!(ids), json!(fixes), json!(raw), json!(seen)],
            json!(correct::last_texts(&ids, &fixes, &raw, &seen)),
        ));
        checked.push((
            vec![json!(answers), json!(lines), json!(call)],
            json!([fixes, dropped]),
        ));
    }
    println!("{kinds:?}");
    // Each rule must act often, or this test proves nothing for it.
    assert!(
        kinds.len() == 10 && kinds.values().all(|n| *n > 30),
        "{kinds:?}"
    );
    compare("corrections", checked);
    compare("label", labels);
    compare("last_texts", last);
}

#[test]
fn spelling_that_code_can_correct() {
    let mut random = Random(29);
    let terms: Vec<String> = "Openstyle|OpenAI|GitHub|Tableau|Heidemann|Go|open|Straße|state-of-the-art|ACME Corp|openai|RAG|Água| |—|“Quoted”|Lima|Heidemanm".split('|').map(Into::into).collect();
    let mut texts = vec![];
    for _ in 0..12_000 {
        let mut own: Vec<String> = (0..random.below(7))
            .map(|_| random.pick(&terms).clone())
            .collect();
        if random.below(4) == 0 {
            own.push(word(&mut random).into());
        }
        const NEAR: &str = "openai OPENAI, open style open, style (open style) git hub Git-hub Heidemen Heidemenn HEIDEMANN heidemann, Heidemanm Tablaeu Tableaux tableau go rag straße state of the art acme corp água lima openstyle. Openstile “quoted”";
        let near: Vec<&str> = NEAR.split(' ').collect();
        let words: Vec<String> = sentence(&mut random, 14)
            .into_iter()
            .map(|w| match random.below(2) {
                0 => w,
                _ => (*random.pick(&near)).into(),
            })
            .collect();
        let text = spaced(&mut random, &words);
        let done = spelling::vocabulary(&text, &own);
        texts.push((vec![json!(text), json!(own)], json!(done)));
    }
    let acted = texts.iter().filter(|(v, own)| v[0] != *own).count();
    assert!(acted > 1_000, "{acted}");
    compare("spelling", texts);

    let names: Vec<&str> = "Ana Lima|ana lima|Anna Lima|Ana|Anaa|Zoé|Zoe Prado|Mike Reilly|Mick Reilly|Miko|Mike|  Mike   Stone |\"Mike\"|<b>Tom</b>|Jo|Joe|Tomas|Thomas Lee|李 小龙||\u{202e}Ana|a b c|ﬁona".split('|').collect();
    let long = "x".repeat(90);
    let (mut persons, mut distances) = (vec![], vec![]);
    for _ in 0..12_000 {
        let name = |r: &mut Random| {
            if r.below(40) == 0 {
                long.clone()
            } else {
                (*r.pick(&names)).to_owned()
            }
        };
        let guests: Vec<String> = (0..random.below(6)).map(|_| name(&mut random)).collect();
        let one = name(&mut random);
        persons.push((
            vec![json!(one), json!(guests)],
            json!(spelling::person(&one, &guests)),
        ));
        let other = name(&mut random);
        distances.push((
            vec![json!(one), json!(other)],
            json!(spelling::distance(&one, &other)),
        ));
    }
    compare("person", persons);
    compare("distance", distances);
}

#[test]
fn pieces_of_a_transcript() {
    let mut random = Random(41);
    let (mut whole, mut again) = (vec![], vec![]);
    for _ in 0..3_000 {
        // Some are longer than the largest piece.
        let (count, longest) = if random.below(20) == 0 {
            (200, 1)
        } else {
            (30, 3)
        };
        let lines: Vec<Line> = (0..random.below(count))
            .map(|i| {
                let long = [90, 20, 3][random.below(longest)];
                let words = sentence(&mut random, long);
                Line {
                    id: format!("{i}"),
                    display_label: (*random.pick(&LABELS)).into(),
                    text: words.join(" "),
                }
            })
            .collect();
        let budget = [0, 5, 40, 300, 1_200, 4_500, 9_000][random.below(7)];
        let own: Vec<Vec<&str>> = pieces::pieces(&lines, budget)
            .into_iter()
            .map(|r| lines[r].iter().map(|l| &*l.id).collect())
            .collect();
        whole.push((vec![json!(lines), json!(budget)], json!(own)));
        let texts: Vec<String> = lines.iter().map(|l| l.text.clone()).collect();
        let shown: Vec<String> = texts.iter().map(|t| format!("Me: {t}")).collect();
        again.push((
            vec![json!(texts), json!(budget)],
            json!(pieces::with_overlap(&shown, budget)),
        ));
    }
    compare("pieces", whole);
    compare("overlap", again);
}

/// What `last_texts` gives is the text that the meeting keeps.
#[test]
fn the_last_text_of_a_line() {
    let of = |all: &[(&str, &str)]| -> HashMap<String, String> {
        all.iter()
            .map(|(id, text)| ((*id).into(), (*text).into()))
            .collect()
    };
    let raw = of(&[("a", "we ship ship it"), ("b", "fine"), ("c", "open style")]);
    let seen = of(&[("a", "we ship it"), ("b", "fine"), ("c", "Openstyle")]);
    let fix = Fix {
        id: "a".into(),
        text: "we we skip it".into(),
        seq: 2,
        call_id: Some(7),
    };
    let ids = ["a", "b", "c"].map(String::from);
    let last = correct::last_texts(&ids, std::slice::from_ref(&fix), &raw, &seen);
    let code = Fix {
        id: "c".into(),
        text: "Openstyle".into(),
        seq: -1,
        call_id: None,
    };
    assert_eq!(
        last,
        [
            Fix {
                text: "we skip it".into(),
                ..fix
            },
            code
        ]
    );
}

/// Sentences with names as people say them, in several languages.
fn spoken(random: &mut Random) -> String {
    const NAMES: [&str; 12] = [
        "Ana",
        "Ana Lima",
        "Tom",
        "Tom Stone",
        "Haris",
        "Harris",
        "João",
        "José",
        "Mike",
        "mike",
        "李",
        "C.J.",
    ];
    const FORMS: &str = "I'm @.|i’m @|I am @ and I ship.|This is @|it's @ here|@ here.|@ speaking|my name is @|My name's @!|aqui é o @|Aqui é a @|sou o @|meu nome é @|me chamo @|soy @|je m'appelle @|ich bin @|Thanks, @.|Hello, @. How are you?|So @, SVP of kiosks|ok @, diretora de arte|And then. @, engineer here|@ said no|we ship it. I think I'm late|I am Happy|It's Friday|he works as a recruiter|Ok. “@” is good|@and|not @ly";
    let forms: Vec<&str> = FORMS.split('|').collect();
    let mut out = vec![];
    for _ in 0..1 + random.below(3) {
        let name = *random.pick(&NAMES);
        out.push(random.pick(&forms).replace('@', name));
        if random.below(3) == 0 {
            out.push(sentence(random, 8).join(" "));
        }
    }
    out.join(" ")
}

fn texts(random: &mut Random, most: usize) -> Vec<Text> {
    (0..random.below(most + 1))
        .map(|i| {
            let label = match random.below(6) {
                0 | 1 => None,
                n => Some((n - 1).to_string()),
            };
            let speaker = if label.is_none() && random.below(3) > 0 {
                Speaker::Me
            } else {
                Speaker::Them
            };
            let display_label = match (&label, speaker) {
                (Some(n), _) => format!("Them {n}"),
                (None, Speaker::Me) => "Me".into(),
                (None, _) => "Them".into(),
            };
            Text {
                line: Line {
                    id: format!("s{i}"),
                    display_label,
                    text: spoken(random),
                },
                speaker,
                start_ms: random.below(40) as i64 * 100,
                speaker_label: label,
                enhanced_text: None,
                speaker_name: None,
            }
        })
        .collect()
}

#[test]
fn names_of_the_voices() {
    let mut random = Random(61);
    let (mut lines, mut names) = (vec![], vec![]);
    let mut kinds: HashMap<String, usize> = HashMap::new();
    for _ in 0..8_000 {
        let segments = texts(&mut random, 24);
        let open: Vec<String> = (1..5)
            .filter(|_| random.below(4) > 0)
            .map(|n| n.to_string())
            .collect();
        let budget = [0, 60, 150, 300, 6_000][random.below(5)];
        let (found, stats) = speakers::candidates(&segments, &open, budget);
        let ids: Vec<&str> = found.iter().map(|t| &*t.line.id).collect();
        lines.push((
            vec![json!(segments), json!(open), json!(budget)],
            json!([ids, stats]),
        ));

        let guests = [
            "Ana Lima",
            "Tom Stone",
            "Haris Kaya",
            "João Prado",
            "Mike Reilly",
            "Jose Ruiz",
        ];
        let some =
            |r: &mut Random, all: &[&str]| (r.below(3) == 0).then(|| (*r.pick(all)).to_owned());
        let known = Known {
            open,
            title: some(&mut random, &["Weekly with Tom Stone", "", "Plan"]),
            context: some(&mut random, &["Ana Souza leads it", "x"]),
            attendee_names: guests
                .iter()
                .filter(|_| random.below(3) == 0)
                .map(|g| (*g).into())
                .collect(),
            owner_name: some(&mut random, &["Mike Reilly", "Ana Lima", " ", "Jo"]),
            segments,
        };
        let shown: Vec<Shown> = ["candidates", "candidates/0"]
            .iter()
            .map(|key| Shown {
                unit_key: (*key).into(),
                call_id: Some(random.below(9) as i64),
                segment_ids: known
                    .segments
                    .iter()
                    .filter(|_| random.below(8) > 0)
                    .map(|t| t.line.id.clone())
                    .collect(),
            })
            .collect();
        let proposals: Vec<Proposal> = (0..random.below(9)).map(|seq| {
            let text = known.segments.get(random.below(known.segments.len().max(1)));
            let words: Vec<&str> = text.map_or(vec![], |t| t.line.text.split(' ').collect());
            let from = random.below(words.len().max(1));
            let to = (from + 1 + random.below(7)).min(words.len());
            let quote = match random.below(14) {
                0 => String::new(),
                1 => "x ".repeat(90),
                2 => "I never said it".into(),
                3 => words[from.min(to)..to].join("  ").to_uppercase(),
                4 | 5 => words[from.min(to)..to].join(" "),
                _ => text.map_or(String::new(), |t| t.line.text.clone()),
            };
            let all = ["Ana", "Ana Lima", "ana souza", "Tom", "Tom Stone", "Tom Invented", "Haris", "Harris Kaya", "João", "Joao Prado", "José", "Mike", "Mike Reilly", "Them 2", "speaker 3", "2", "", " ", "李", "C.J.", "Recruiter", "xxxxxxxxx xxxxxxxxx xxxxxxxxx xxxxxxxxx xxxxxxxxx xxxxxxxxx xxxxxxxxx xxxxxxxxx xxxxx"];
            Proposal {
                unit_key: (*random.pick(&["candidates", "candidates", "candidates/0", "candidates/0", "candidates", "other"])).into(),
                llm_call_id: (random.below(5) > 0).then(|| random.below(9) as i64),
                seq: seq as i64,
                segment_id: text.map_or("s99".into(), |t| t.line.id.clone()),
                quote,
                label: match text.and_then(|t| t.speaker_label.clone()) {
                    Some(own) if random.below(2) == 0 => own,
                    _ => (1 + random.below(5)).to_string(),
                },
                kind: if random.below(5) == 0 { Kind::Role } else { Kind::Name },
                name: (*random.pick(&all)).into(),
            }
        }).collect();
        // The model often says the same name again for another line.
        let again: Vec<Proposal> = proposals
            .iter()
            .filter(|_| random.below(3) == 0)
            .map(|p| Proposal {
                seq: p.seq + 20,
                llm_call_id: Some(3),
                ..p.clone()
            })
            .collect();
        let proposals = [proposals, again].concat();
        let (verdicts, suggestions) = speakers::verify(&known, &proposals, &shown);
        for v in &verdicts {
            *kinds.entry(format!("{:?}", v.reason)).or_default() += 1;
            *kinds.entry("respelled".into()).or_default() +=
                usize::from(v.respelled_from.is_some());
            *kinds.entry("first name only".into()).or_default() +=
                usize::from(v.reason.is_none() && v.detail.is_some());
        }
        names.push((
            vec![json!(known), json!(proposals), json!(shown)],
            json!([verdicts, suggestions]),
        ));
    }
    println!("{kinds:?}");
    assert!(
        kinds.len() == 15 && kinds.values().all(|n| *n > 30),
        "{kinds:?}"
    );
    compare("candidates", lines);
    compare("verify", names);
}
