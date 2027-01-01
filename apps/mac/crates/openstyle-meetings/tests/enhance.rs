//! The rules of Enhance and Summarize against the TypeScript of the Electron app. All texts and names are
//! fictional.

mod common;

use common::{Random, compare};
use openstyle_meetings::enhance::{
    correct::{self, Answer, Fix},
    pieces::{self, Line, Text},
    prompts,
    speakers::{self, Kind, Known, Proposal, Shown},
    spelling,
    summary::{self, Action, Answer as Part, Proven, Stage, Summary},
    topics,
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
    let terms: Vec<String> = "Openstyle|OpenAI|GitHub|Tableau|Heidemann|Go|open|Straße|state-of-the-art|ACME Corp|openai|RAG|Água| |—|“Quoted”|Lima|Heidemanm|GitHubOpen".split('|').map(Into::into).collect();
    let mut texts = vec![];
    for _ in 0..12_000 {
        let mut own: Vec<String> = (0..random.below(7))
            .map(|_| random.pick(&terms).clone())
            .collect();
        if random.below(4) == 0 {
            own.push(word(&mut random).into());
        }
        const NEAR: &str = "openai OPENAI, open style open, style (open style) git hub Git-hub Heidemen Heidemenn HEIDEMANN heidemann, Heidemanm Tablaeu Tableaux tableau go rag straße state of the art acme corp água lima openstyle. Openstile “quoted” Heideman Heideman";
        let near: Vec<&str> = NEAR.split(' ').collect();
        let words: Vec<String> = sentence(&mut random, 14)
            .into_iter()
            .map(|w| match random.below(2) {
                0 => w,
                _ if random.below(12) == 0 => "git hub open".into(),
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
    const NAMES: [&str; 14] = [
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
        "Jo",
        "Timo",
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
            owner_name: some(&mut random, &["Mike Reilly", "Ana Lima", " ", "Jo Tan"]),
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
            let all = ["Jo", "Tim", "Ana", "Ana Lima", "ana souza", "Tom", "Tom Stone", "Tom Invented", "Haris", "Harris Kaya", "João", "Joao Prado", "José", "Mike", "Mike Reilly", "Them 2", "speaker 3", "2", "", " ", "李", "C.J.", "Recruiter", "xxxxxxxxx xxxxxxxxx xxxxxxxxx xxxxxxxxx xxxxxxxxx xxxxxxxxx xxxxxxxxx xxxxxxxxx xxxxx"];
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

/// Every prompt, letter by letter.
#[test]
fn prompts_of_the_workflow() {
    let mut random = Random(83);
    let mut cases = vec![];
    let long = "ä👍 ".repeat(260);
    for _ in 0..1_500 {
        let some =
            |r: &mut Random, all: &[&str]| (r.below(3) > 0).then(|| (*r.pick(all)).to_owned());
        let texts = [
            "",
            "  ",
            "Weekly",
            " a \"b\" {c} \n d ",
            "LANGUAGE ${x} $&",
            "Ana",
            &long,
        ];
        let list = |r: &mut Random| -> Vec<String> {
            (0..r.below(4)).map(|_| (*r.pick(&texts)).into()).collect()
        };
        let language = some(&mut random, &["en", "pt"]);
        let (a, b, c) = (
            some(&mut random, &texts),
            some(&mut random, &texts),
            some(&mut random, &texts),
        );
        let (d, e) = (random.pick(&texts).to_string(), some(&mut random, &texts));
        let (lines, other, third) = (list(&mut random), list(&mut random), list(&mut random));
        let (part, parts) = (random.below(3), random.below(4));
        let mut add = |name: &str, args: Vec<serde_json::Value>, own: serde_json::Value| {
            cases.push(([vec![json!(name)], args].concat(), own));
        };
        let r = |t: &Option<String>| t.clone();
        add(
            "buildPromptContext",
            vec![
                json!(a),
                json!({ "name": d, "description": b, "parent": e.as_ref().map(|e| json!({ "name": e, "description": c })) }),
            ],
            json!(prompts::context(
                a.as_deref(),
                Some((&d, b.as_deref())),
                e.as_deref().map(|e| (e, c.as_deref()))
            )),
        );
        add(
            "buildPromptContext",
            vec![json!(a), json!(null)],
            json!(prompts::context(a.as_deref(), None, None)),
        );
        add(
            "buildCorrectSystemPrompt",
            vec![json!({ "language": language, "vocabTerms": lines })],
            json!(prompts::correct(language.as_deref(), &lines)),
        );
        add(
            "buildCorrectUserPrompt",
            vec![json!(lines)],
            json!(prompts::correct_lines(&lines)),
        );
        let voices = prompts::Voices {
            labels: &lines,
            title: a.as_deref(),
            context: b.as_deref(),
            guests: &other,
            owner: c.as_deref(),
            regulars: &third,
        };
        add(
            "buildIdentifySystemPrompt",
            vec![
                json!({ "labels": lines, "title": a, "context": b, "attendeeNames": other, "ownerName": c, "folderRegularNames": third }),
            ],
            json!(prompts::voices(&voices)),
        );
        add(
            "buildIdentifyUserPrompt",
            vec![json!(lines)],
            json!(prompts::voices_lines(&lines)),
        );
        let own = prompts::Summary {
            language: language.as_deref(),
            instructions: &d,
            context: a.as_deref(),
            earlier: b.as_deref(),
        };
        let input =
            json!({ "language": language, "instructions": d, "context": a, "earlierMeetings": b });
        add(
            "buildSummaryTranscriptSystemPrompt",
            vec![input.clone(), json!(lines), json!(part), json!(parts)],
            json!(prompts::summary(&own, &lines, part, parts)),
        );
        for stage in [
            Stage::Decisions,
            Stage::ActionItems,
            Stage::KeyPoints,
            Stage::OpenQuestions,
        ] {
            add(
                "buildSummaryStageUserPrompt",
                vec![json!(stage), json!(part), json!(parts)],
                json!(prompts::summary_job(stage, part, parts)),
            );
        }
        add(
            "buildSummaryOverviewFromTranscriptUserPrompt",
            vec![json!(b)],
            json!(prompts::overview(b.as_deref())),
        );
        add(
            "buildSummaryOverviewSystemPrompt",
            vec![input],
            json!(prompts::overview_of_notes(&own)),
        );
        add(
            "buildActionTimingSystemPrompt",
            vec![],
            json!(prompts::action_timing()),
        );
        add(
            "buildActionTimingUserPrompt",
            vec![json!(lines), json!(other)],
            json!(prompts::action_timing_lines(&lines, &other)),
        );
        let actions = [Action {
            task: d.clone(),
            owner: r(&a),
            due: r(&b),
        }];
        add(
            "renderSummaryNotes",
            vec![
                json!({ "keyPoints": lines, "decisions": other, "actionItems": actions, "openQuestions": third }),
            ],
            json!(prompts::notes(&lines, &other, &actions, &third)),
        );
        add(
            "buildSummaryOverviewUserPrompt",
            vec![json!(d)],
            json!(prompts::overview_notes(&d)),
        );
        add(
            "buildTagsSystemPrompt",
            vec![json!({ "title": a, "context": b, "existingTags": lines, "maxTags": part })],
            json!(prompts::tags(a.as_deref(), b.as_deref(), &lines, part)),
        );
        add(
            "buildTagsUserPrompt",
            vec![json!(lines)],
            json!(prompts::tags_lines(&lines)),
        );
        add(
            "buildTitleSystemPrompt",
            vec![json!({ "language": language, "maxWords": part })],
            json!(prompts::title(language.as_deref(), part)),
        );
        add(
            "buildTitleUserPrompt",
            vec![json!({ "overview": d, "currentTitle": a })],
            json!(prompts::title_of(&d, a.as_deref())),
        );
    }
    compare("prompt", cases);
}

/// Items as a model writes them: some say the same in other words.
fn item(random: &mut Random) -> String {
    const ITEMS: &str = "We ship the Android app on Friday|Ship the iOS app on Friday|The Android app ships on Friday|Ana will send the deck|Send the deck|Ana sends the whole deck to Tom|Tom's team checks the budget for the new office|The team of Tom checks the new office budget again|We agreed to move the cluster to Kubernetes|move the cluster|Move the cluster to Kubernetes next week|ok|Is it done?|is  IT done?|Mudar o cluster para Kubernetes|# A title\nwith lines|line one\r\n  line two|";
    if random.below(3) == 0 {
        // Many of the same words.
        let words = "team checks budget new office again monday lisbon".split(' ');
        let words: Vec<&str> = words.filter(|_| random.below(5) > 0).collect();
        return words.join(" ");
    }
    let all: Vec<&str> = ITEMS.split('|').collect();
    (*random.pick(&all)).into()
}

#[test]
fn the_summary() {
    let mut random = Random(89);
    let (mut same, mut tasks, mut joined, mut owners, mut pages, mut later, mut calls) =
        (vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    let values = [
        "Ana",
        "ana ",
        "Them 2",
        "them  2",
        "null",
        "N/A",
        " none ",
        "Unknown",
        "",
        "Tom Stone",
        "Tom",
        "next Friday",
        "Zoé",
        "the team",
    ];
    for _ in 0..8_000 {
        let (a, b) = (item(&mut random), item(&mut random));
        same.push((vec![json!(a), json!(b)], json!(summary::is_same(&a, &b))));
        let list = |r: &mut Random| -> Vec<String> { (0..r.below(5)).map(|_| item(r)).collect() };
        let some = list(&mut random);
        tasks.push((
            vec![json!(a), json!(some)],
            json!(summary::repeats_task(&a, &some)),
        ));
        let maybe = |r: &mut Random| (r.below(3) > 0).then(|| (*r.pick(&values)).to_owned());
        let actions = |r: &mut Random| -> Vec<Action> {
            (0..r.below(5))
                .map(|_| Action {
                    task: item(r),
                    owner: maybe(r),
                    due: maybe(r),
                })
                .collect()
        };
        let lines: Vec<String> = (0..1 + random.below(5))
            .map(|_| {
                format!(
                    "{}: {}",
                    random.pick(&["Me", "Them 2", "Ana"]),
                    spoken(&mut random)
                )
            })
            .collect();
        let proven = |r: &mut Random| -> Vec<Proven> {
            (0..r.below(4))
                .map(|_| {
                    let line: Vec<&str> = r.pick(&lines).split(' ').skip(1).collect();
                    let from = r.below(line.len().max(1)).min(line.len());
                    let to = (from + 1 + r.below(8)).min(line.len());
                    let quote = if r.below(6) == 0 {
                        item(r)
                    } else {
                        line[from..to].join(" ").to_uppercase()
                    };
                    Proven {
                        quote,
                        text: item(r),
                    }
                })
                .collect()
        };
        let answers: Vec<Part> = (0..random.below(7))
            .map(|_| match random.below(4) {
                0 => Part {
                    key_points: Some(list(&mut random)),
                    ..Part::default()
                },
                1 => Part {
                    action_items: Some(actions(&mut random)),
                    ..Part::default()
                },
                2 => Part {
                    decisions: Some(proven(&mut random)),
                    ..Part::default()
                },
                _ => Part {
                    open_questions: Some(proven(&mut random)),
                    ..Part::default()
                },
            })
            .collect();
        let (own, no_decisions, no_questions) = summary::join(answers.clone(), &lines);
        let mut shown = json!(own);
        shown.as_object_mut().unwrap().remove("overview");
        joined.push((
            vec![json!(answers), json!(lines)],
            json!([shown, no_decisions, no_questions]),
        ));

        let before = actions(&mut random);
        let labels = ["Me", " Them 2", "Zoé"].map(String::from);
        let text = lines.join("\n");
        let mut after = before.clone();
        let dropped = summary::support_owners(&mut after, &labels, &text);
        owners.push((
            vec![json!(before), json!(labels), json!(text)],
            json!([after, dropped]),
        ));

        let times: Option<Vec<String>> = (random.below(5) > 0).then(|| {
            let count = if random.below(5) == 0 {
                2
            } else {
                before.len()
            };
            (0..count)
                .map(|_| (*random.pick(&[summary::LATER, summary::NOW])).into())
                .collect()
        });
        later.push((
            vec![json!(before), json!(times)],
            json!(summary::for_later(before.clone(), times.as_deref())),
        ));
        let page = Summary {
            overview: [item(&mut random), item(&mut random)].join("\n"),
            key_points: list(&mut random),
            decisions: list(&mut random),
            action_items: before,
            open_questions: list(&mut random),
        };
        pages.push((vec![json!(page)], json!(summary::markdown(&page))));
        let (tokens, budget) = (
            random.below(120_000),
            [1, 7, 4_000, 8_000, 20_000][random.below(5)],
        );
        let parts = summary::parts(tokens, budget);
        calls.push((
            vec![json!(tokens), json!(budget)],
            json!([parts, summary::calls(parts)]),
        ));
    }
    compare("same", same);
    compare("repeats_task", tasks);
    compare("join", joined);
    compare("owners", owners);
    compare("for_later", later);
    compare("summary_page", pages);
    compare("summary_calls", calls);
}

/// Answers that the limit cut at each place, and answers with a wrong form.
#[test]
fn answers_that_are_cut() {
    let mut random = Random(97);
    let all = [
        (
            Stage::Decisions,
            r#" {"decisions": [{"quote": "we \"ship\" it", "text": "Ship"}, {"quote":"a\\","text":"b"}], "x": 12.5e3, "y": [true, null, {"z": []}]}"#,
        ),
        (
            Stage::ActionItems,
            r#"{"actionItems":[{"task":"Send [it]","owner":"N/A","due":null},{"task":"é👍","owner":"Ana","due":"today"}]}"#,
        ),
        (
            Stage::ActionTiming,
            r#"{"timings": ["after the meeting", "during this call"]}"#,
        ),
        (
            Stage::KeyPoints,
            r#"{"a":1,"keyPoints": ["one", "t\u00e9xt, {", "three"]} tail"#,
        ),
        (
            Stage::OpenQuestions,
            r#"{"openQuestions":[{"quote":"q","text":"t"}]}"#,
        ),
        (
            Stage::Overview,
            r#"{"overview": "We ship v3.5. Is it \"good\"? Yes! \ud83d\ude80 Go。 また。」 We ship v3.5. Never", "b": 1}"#,
        ),
        (Stage::Overview, "{ \"overview\" : \"One\nline. Two.\"}"),
    ];
    let wrong = [
        (
            Stage::ActionItems,
            r#"{"actionItems":[{"task":"a","due":null}]}"#,
        ),
        (
            Stage::ActionItems,
            r#"{"actionItems":[{"task":"a","owner":5,"due":null}]}"#,
        ),
        (Stage::ActionTiming, r#"{"timings": ["later"]}"#),
        (Stage::KeyPoints, r#"{"keyPoints": ["a", 1]}"#),
        (Stage::KeyPoints, r#"{"keyPoints": null}"#),
        (Stage::KeyPoints, r#"["keyPoints"]"#),
        (Stage::KeyPoints, "5"),
        (Stage::Decisions, r#"{"decisions": [{"quote":"a"}]}"#),
        (Stage::Decisions, r#"{"other": []}"#),
        (Stage::Overview, r#"{"overview": null}"#),
        (Stage::Overview, r#"say {"overview": "x"}"#),
    ];
    let (mut read, mut cut, mut overviews) = (vec![], vec![], vec![]);
    for (stage, text) in all.into_iter().chain(wrong) {
        let whole = serde_json::from_str(text).ok().and_then(|v| stage.read(&v));
        read.push((vec![json!(stage), json!(text)], json!(whole)));
        for end in (0..=text.len()).filter(|e| text.is_char_boundary(*e)) {
            let text = &text[..end];
            cut.push((vec![json!(stage), json!(text)], json!(stage.read_cut(text))));
            overviews.push((vec![json!(text)], json!(summary::cut_overview(text))));
        }
    }
    // Noise of the same letters.
    for _ in 0..20_000 {
        let parts = [
            "{",
            "}",
            "[",
            "]",
            ",",
            ":",
            "\"",
            "\"keyPoints\"",
            "\"a\"",
            "\"b\"",
            " ",
            "12",
            "-1.5",
            "true",
            "nul",
            "\\",
            "\n",
        ];
        let body: String = (0..random.below(14))
            .map(|_| *random.pick(&parts))
            .collect();
        let text = format!(
            "{}{body}",
            random.pick(&["{", "{\"keyPoints\":[", "{\"keyPoints\":[\"x\",", ""])
        );
        cut.push((
            vec![json!(Stage::KeyPoints), json!(text)],
            json!(Stage::KeyPoints.read_cut(&text)),
        ));
        let text = format!(
            "{{\"overview\":\"{}",
            (0..random.below(20))
                .map(|_| *random.pick(&[
                    "a", "B", ". ", ".", "! ", "?", ")", " ", "\\n", "\\", "\\u00e9", "。", "\"",
                    "One. "
                ]))
                .collect::<String>()
        );
        overviews.push((vec![json!(text)], json!(summary::cut_overview(&text))));
    }
    compare("read_stage", read);
    compare("read_cut", cut);
    compare("cut_overview", overviews);
}

#[test]
fn tags_and_titles() {
    let mut random = Random(101);
    let (mut samples, mut tags, mut titles, mut overviews) = (vec![], vec![], vec![], vec![]);
    for _ in 0..8_000 {
        let lines: Vec<String> = (0..random.below(40))
            .map(|_| sentence(&mut random, 12).join(" "))
            .collect();
        let budget = random.below(300);
        samples.push((
            vec![json!(lines), json!(budget)],
            json!(topics::sample(&lines, budget)),
        ));
        let all = [
            "Kubernetes",
            "machine_learning",
            " Machine  Learning ",
            "__",
            "",
            "ÉTÉ",
            "a_b__c",
            "x y\u{a0}z",
            "0123456789012345678901234567890123456789",
            "01234567890123456789012345678901234567890",
            "👍👍👍👍👍👍👍👍👍👍👍👍👍👍👍👍👍👍👍👍",
            "one",
            "two",
            "three",
        ];
        let some: Vec<String> = (0..random.below(9))
            .map(|_| (*random.pick(&all)).into())
            .collect();
        tags.push((vec![json!(some)], json!(topics::tags(&some))));
        let marks = [
            "", "\"", "“", "**", "'", ".", "。", "...", " ", "\n", "Title: ", "TITLE :", "title",
            "«", "`",
        ];
        let count = [3, 8, 30][random.below(3)];
        let mut title = sentence(&mut random, count).join(random.pick(&[" ", "  ", "-"]));
        for _ in 0..random.below(5) {
            title = match random.below(2) {
                0 => format!("{}{title}", random.pick(&marks)),
                _ => format!("{title}{}", random.pick(&marks)),
            };
        }
        titles.push((vec![json!(title)], json!(topics::title(&title))));
        let text = title.repeat(1 + random.below(20));
        overviews.push((vec![json!(text)], json!(topics::overview(&text))));
    }
    let sources = [
        None,
        Some("default"),
        Some("file"),
        Some("calendar"),
        Some("user"),
        Some("ai"),
        Some(""),
    ];
    let mut stored = vec![];
    let jsons = [
        None,
        Some("{broken"),
        Some("null"),
        Some(r#"{"overview":5}"#),
        Some(r#"{"overview":" \n "}"#),
        Some(r#"{"overview":"We  ship\nit."}"#),
    ];
    let lines = [
        "# Title",
        "## *Bold*",
        "- item",
        "* x",
        "+ y",
        "1. one",
        "2) two",
        "3.no",
        "  - deep",
        "-no",
        "`code` __a__",
        "",
        " ",
        "\u{feff}# x",
        "text",
    ];
    for json in jsons {
        for _ in 0..60 {
            let count = random.below(6);
            let text: Vec<&str> = (0..count).map(|_| *random.pick(&lines)).collect();
            let text =
                (random.below(8) > 0).then(|| text.join(random.pick(&["\n", "\r\n", "\n\n"])));
            let own = topics::overview_of(json, text.as_deref());
            stored.push((vec![json!(json), json!(text)], json!(own)));
        }
    }
    compare("overview_of", stored);
    let sources = sources.map(|s| (vec![json!(s)], json!(topics::may_title(s))));
    compare("sample", samples);
    compare("tags", tags);
    compare("title", titles);
    compare("overview", overviews);
    compare("may_title", sources.into());
}
