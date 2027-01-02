//! The rules of Ask against the TypeScript of the Electron app, on made input.

#[path = "../../openstyle-meetings/tests/common/mod.rs"]
mod common;

use common::Random;
use openstyle_ask::{
    actions::{Curtain, Past, asks, split, without_rest},
    cites::{Source, Sources, clean, simple},
    dates,
    profile::profile,
    prompt::prompt,
    tools::tools,
};
use serde_json::{Value, json};

fn compare(rule: &str, cases: Vec<(Vec<Value>, Value)>) {
    common::compare_with("ask.mjs", rule, cases);
}

#[test]
fn marks() {
    let mut random = Random(7);
    let words = [
        "the", "offer", "Café", "naïve", "90", "euros", "goes", "to", "Ana.", "Lisboa!", "em",
        "março?", "\n", "-", "**bold**", "你好", "é",
    ];
    let marks = [
        "[S1]",
        "[S2]",
        " [S1, S3]",
        "[s2; S9]",
        "[S1 and S2]",
        "[S4 e S1]",
        "[S77]",
        "[1]",
        "[ ]",
        "[x]",
        "[S1](http://x)",
        "[S3 , S2]",
        "\t[S2]",
        "[ S1 ]",
        "[S]",
        "[S1,]",
        "[S2] .",
        "  ,",
    ];
    let mut cases = vec![];
    for _ in 0..1_500 {
        let text = |random: &mut Random, n: usize| {
            (0..random.below(n))
                .map(|_| *random.pick(&words))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let (mut own, mut theirs) = (Sources::default(), vec![]);
        for _ in 0..random.below(5) {
            let kind = ["transcript", "summary", "item"][random.below(3)];
            let source = Source {
                label: String::new(),
                kind,
                meeting: format!("m{}", random.below(2)),
                title: [None, Some("Plan".into())][random.below(2)].clone(),
                started_at: Some(5),
                start_ms: [None, Some(7)][random.below(2)],
                end_ms: None,
                item: None,
                text: text(&mut random, 4).repeat(1 + random.below(30)),
                shown: [None, Some("shown".into())][random.below(2)].clone(),
            };
            let turns: Option<Vec<(i64, String)>> = (random.below(2) == 0).then(|| {
                (0..random.below(4))
                    .map(|i| (i as i64 * 100, text(&mut random, 8)))
                    .collect()
            });
            theirs.push(json!({"kind": kind, "meetingId": source.meeting, "title": source.title, "startedAt": 5, "startMs": source.start_ms, "endMs": null, "itemId": null, "text": source.text, "citeText": source.shown, "turns": turns}));
            let label = own.add(source);
            if let Some(turns) = turns {
                own.turns.insert(label, turns);
            }
        }
        let answer: String = (0..random.below(14))
            .map(|_| {
                if random.below(3) == 0 {
                    (*random.pick(&marks)).to_owned()
                } else {
                    format!(" {}", text(&mut random, 9))
                }
            })
            .collect();
        let done = clean(&answer, &mut own);
        cases.push((
            vec![json!(answer), json!(theirs)],
            json!([done.text, done.cites]),
        ));
    }
    compare("cites", cases);
}

#[test]
fn names() {
    let mut random = Random(3);
    compare(
        "simple",
        (0..800)
            .map(|_| random.text(12))
            .map(|t| (vec![json!(t)], json!(simple(&t))))
            .collect(),
    );
}

#[test]
fn days() {
    let mut random = Random(11);
    let words = "what did we decide in on the of de em since between and may May march March marco março April june september Setembro sept. Sep oct 12 3rd 15. 31 30 1 2025 2026, 1999 2026-10-04 2026-02-30 12:30 last week this semana passada mês passado esta hoje yesterday ontem gestern heute aujourd’hui last 7 days últimos 30 dias letzten 3 tage 先週 今日 3月 4月12日 13月 août février mai juin März luglio dernier mois cette semaine ce mois-ci dia 15 de setembro de 2024 sept 12th, 2025 Ana's the 4th of july".split(' ').collect::<Vec<_>>();
    let mut cases = vec![];
    for _ in 0..6_000 {
        let text = (0..1 + random.below(7))
            .map(|_| *random.pick(&words))
            .collect::<Vec<_>>()
            .join(" ");
        let now = 1_700_000_000_000
            + random.below(1_200) as i64 * 86_400_000
            + random.below(86_400_000) as i64;
        cases.push((
            vec![json!(text), json!(now)],
            json!(dates::of_text(&text, now)),
        ));
    }
    compare("dates", cases);
    let all = [
        None,
        Some(""),
        Some("2026-10-04"),
        Some("2024-02-29"),
        Some("2026-02-29"),
        Some("2026-13-01"),
        Some("nonsense"),
        Some("2026-10-31"),
        // `Date.UTC` reads the years before 100 as 1900 and more.
        Some("0000-01-01"),
        Some("0000-02-29"),
        Some("0004-02-29"),
        Some("0026-10-04"),
        Some("0099-12-31"),
        Some("0100-01-01"),
        Some("9999-12-31"),
    ];
    let pairs = all.iter().flat_map(|a| all.iter().map(move |b| (*a, *b)));
    compare(
        "range",
        pairs
            .map(|(a, b)| (vec![json!(a), json!(b)], json!(dates::range(a, b))))
            .collect(),
    );
}

#[test]
fn models() {
    let mut cases = vec![];
    for model in [
        "gemma-4-e2b",
        "gemma-4-26B-A4B",
        "qwen-127b",
        "Qwen3-32b",
        "claude-opus-5-6",
        "70B",
        "x35b",
        "e4b",
    ] {
        for local in [true, false] {
            for window in [
                None,
                Some(0),
                Some(2_048),
                Some(4_096),
                Some(8_192),
                Some(16_384),
                Some(21_000),
                Some(32_768),
                Some(200_000),
            ] {
                cases.push((
                    vec![json!(model), json!(local), json!(window)],
                    json!(profile(model, local, window)),
                ));
            }
        }
    }
    compare("profile", cases);
    let mut cases = vec![];
    for context in ["", "  ", " [S1] A {plan}\n"] {
        for (tools, actions) in [(false, false), (true, false), (true, true), (false, true)] {
            cases.push((
                vec![
                    json!("2026-12-31"),
                    json!("All"),
                    json!(context),
                    json!(tools),
                    json!(actions),
                ],
                json!(prompt("2026-12-31", "All", context, tools, actions)),
            ));
        }
    }
    compare("prompt", cases);
}

#[test]
fn questions_that_ask_for_a_change() {
    let mut random = Random(3);
    let words = [
        "mark",
        "marcar",
        "concluída",
        "conclui",
        "reabre",
        "check  off",
        "set",
        "it",
        "as",
        "done",
        "open",
        "Tags",
        "untagged",
        "mova",
        "nova pasta",
        "the",
        "title",
        "título",
        "mude o",
        "change",
        "merge",
        "them 2",
        "them",
        "speaker_1",
        "falante 3",
        "falantes",
        "suggest",
        "nome",
        "sugira",
        "add",
        "update",
        "item",
        "yes",
        "sim",
        "do it",
        "faça",
        "pode",
        "please",
        "what",
        "was",
        "said",
        "\n",
        "Ana",
        "openstyle-action",
        "ação",
        "RENAME",
    ];
    let mut cases = vec![];
    for _ in 0..6_000 {
        let text = |r: &mut Random, n: usize| {
            (0..r.below(n))
                .map(|_| *r.pick(&words))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let question = text(&mut random, 6);
        let before: Vec<(String, bool)> = (0..random.below(4))
            .map(|_| (text(&mut random, 4), random.below(9) == 0))
            .collect();
        let past = before.iter().map(|(text, proposes)| Past {
            is_user: false,
            text: text.clone(),
            proposes: *proposes,
        });
        let own = asks(&question, &past.collect::<Vec<_>>());
        cases.push((vec![json!(question), json!(before)], json!(own)));
    }
    compare("asks", cases);
}

#[test]
fn blocks_for_the_app() {
    let mut random = Random(5);
    let parts = [
        "```openstyle-action\n",
        "```openstyle-action json\r\n",
        "  ```OPENSTYLE-action\n",
        "    ```openstyle-action\n",
        "```openstyle-actions\n",
        "```\n",
        "``` \n",
        "```",
        "{\"type\":\"x\"}\n",
        "[{\"a\":1},{\"b\":2}]\n",
        "{broken\n",
        "```js\n",
        "text",
        "Olá é\n",
        "\n",
        "\n\n\n",
        "`",
        "``",
        " ",
        "\t```openstyle-action\n",
        "\r\n",
        "- one\n",
    ];
    let (mut cuts, mut live) = (vec![], vec![]);
    for _ in 0..4_000 {
        let text: String = (0..random.below(12))
            .map(|_| *random.pick(&parts))
            .collect();
        cuts.push((vec![json!(text)], json!(split(&text).0)));
        let (mut chunks, mut now) = (vec![], String::new());
        for c in text.chars() {
            now.push(c);
            if random.below(6) == 0 {
                chunks.push(std::mem::take(&mut now));
            }
        }
        chunks.push(now);
        let mut curtain = Curtain::default();
        let mut shown: Vec<String> = chunks.iter().map(|c| curtain.push(c)).collect();
        shown.push(curtain.end());
        live.push((vec![json!(chunks)], json!(shown)));
    }
    compare("split", cuts);
    compare("curtain", live);
    let (text, all) = split(
        "Ok\n```openstyle-action\n[{\"a\":1},2]\n```\n\n\n\nDone\n```openstyle-action\n{no\n```\n```openstyle-action\n{\"b\":1}\n```",
    );
    assert_eq!(
        (&*text, json!(all)),
        ("Ok\nDone", json!([{"a": 1}, 2, {"b": 1}]))
    );
}

/// An answer that stops in a block for the app: no part of the block is in the text that the app saves.
#[test]
fn a_block_without_its_end() {
    let block = "```openstyle-action\n{\"type\":\"rename_meeting\",\n";
    for before in ["Ok", "Ok\n```js\nlet a;\n```", ""] {
        for (at, _) in block.char_indices().skip(1) {
            for space in ["", "  "] {
                let text = format!("{before}\n{space}{}", &block[..at]);
                let saved = without_rest(&split(&text).0, true);
                assert_eq!(saved, before, "{text:?}");
                let mut curtain = Curtain::default();
                assert_eq!(curtain.push(&text).trim_end(), before, "{text:?}");
            }
        }
    }
    // A model can also forget the end of the block.
    assert_eq!(without_rest(&format!("Ok\n{block}"), false), "Ok");
    // All else stays: a complete answer, the end of a block of code, and signs in a line.
    for (text, is_short) in [
        ("Ok\n```", false),
        ("Ok\n```js\nlet a;\n```", true),
        ("Ok\n```js\nlet a;", true),
        ("Use `x` or ```", true),
        ("Ok\n```openstyle-actions\nx", true),
        ("Ok\n```o\nx", true),
    ] {
        assert_eq!(without_rest(text, is_short), text);
    }
}

/// The numbers of the sources stay the same from the first word of an answer to the saved one.
#[test]
fn sources_of_a_text_that_grows() {
    let mut random = Random(41);
    let parts = [
        "One ", "two. ", "[S3]", "[S1, S2]", " [S9]", "\n", "[S2]", "[", "S1]", "é ", "[S4](x)",
    ];
    let mut sources = Sources::default();
    for n in 0..4 {
        sources.add(Source {
            label: String::new(),
            kind: "summary",
            meeting: format!("m{n}"),
            title: None,
            started_at: None,
            start_ms: None,
            end_ms: None,
            item: None,
            text: format!("text {n}"),
            shown: None,
        });
    }
    let mut orders = std::collections::HashSet::new();
    for _ in 0..500 {
        let (mut text, mut before) = (String::new(), vec![]);
        for _ in 0..random.below(12) {
            text += random.pick(&parts);
            let now = sources.named(&text);
            assert!(now.starts_with(&before), "{text:?}");
            before = now;
        }
        assert_eq!(before, clean(&text, &mut sources.clone()).cites);
        orders.insert(before.iter().map(|c| c.label.clone()).collect::<String>());
    }
    assert!(orders.contains("S2S1") || orders.contains("S3S1S2"));
}

/// What a model writes into a change: nothing is forgotten, and nothing is without measure.
#[test]
fn the_input_of_a_change() {
    let change = tools(true).last().unwrap();
    let good = json!({"type": "move_meeting", "meetings": vec!["M1"; 50], "folder": null});
    assert_eq!(change.input(&good), Ok(good));
    for (bad, why) in [
        (
            json!({"type": "rename_meeting", "meeting_id": "m9", "title": "x"}),
            "no field meeting_id",
        ),
        (
            json!({"type": "move_meeting", "meetings": vec!["M1"; 51]}),
            "at most 50 items",
        ),
        (
            json!({"type": "rename_meeting", "title": "x".repeat(4_001)}),
            "too long",
        ),
    ] {
        let text = change.input(&bad).unwrap_err();
        assert!(text.contains(why), "{text}");
    }
    // A tool that only reads takes what it knows.
    let read = json!({"query": "plan", "other": 1});
    assert_eq!(tools(false)[0].input(&read), Ok(json!({"query": "plan"})));
}
