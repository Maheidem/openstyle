//! The rules of the search against the TypeScript of the Electron app, on made texts. All are fictional.

#[path = "../../openstyle-meetings/tests/common/mod.rs"]
mod common;

use common::{Random, compare};
use openstyle_search::{
    chunks::{self, Kind, Segment, utf16},
    query,
};
use serde_json::{Value, json};

const SENTENCES: &[&str] = &[
    "Dr. Souza said 3.5 percent, e.g. in the U.S. market.",
    "O Sr. João e a Sra. Maria vêm às 10h30. Certo?",
    "We moved the release to Friday because the numbers from March are late.",
    "Você pode mandar a segunda versão antes do almoço?",
    "Wait... what?!  Yes",
    "“Quoted.” He nodded.",
    "l’homme d’État. C’est ça",
    "Hey 👩‍💻👍🏽! Good",
    "See https://example.com/a?b=1&c=2. OK",
    "我们把发布推迟到星期五，因为三月份的数据还没有到。",
    "発表は金曜日に延期しました。次はいつですか？",
    "회의는 금요일입니다. 괜찮아요?",
    "no end here and it goes on",
    "tab\tand \"quotes\" \\ and a line\nNext",
    "\u{a0}",
];

fn text(random: &mut Random, parts: usize) -> String {
    let mut out = String::new();
    for _ in 0..random.below(parts + 1) {
        out += *random.pick(SENTENCES);
        out += *random.pick(&[" ", " ", " ", "", "\n", "  "]);
    }
    out
}

fn case(segments: &[(String, String, Option<i64>)], language: Option<&str>) -> (Vec<Value>, Value) {
    let theirs: Vec<Value> = segments
        .iter()
        .map(|(id, text, at)| json!({"id": id, "text": text, "startMs": at, "endMs": at.map(|a| a + 900)}))
        .collect();
    let own: Vec<Segment> = segments
        .iter()
        .map(|(id, text, at)| Segment {
            id: id.clone(),
            text: utf16(text),
            start_ms: *at,
            end_ms: at.map(|a| a + 900),
        })
        .collect();
    let chunks = chunks::chunks(&own, language, Kind::Transcript);
    let own = chunks.iter().enumerate().map(|(i, c)| {
        json!({"ordinal": i, "segmentIds": c.segments, "charStart": c.start, "charEnd": c.end,
            "startMs": c.start_ms, "endMs": c.end_ms, "text": String::from_utf16(&c.text).unwrap(),
            "tokenEstimate": c.tokens, "textHash": c.hash})
    });
    (vec![json!(theirs), json!(language)], own.collect())
}

#[test]
fn pieces() {
    let mut random = Random(5);
    let languages = [
        None,
        Some("auto"),
        Some("en"),
        Some("pt"),
        Some("ja"),
        Some("zh"),
        Some("fr"),
        Some("not a language"),
    ];
    let mut cases = vec![];
    for i in 0..1500 {
        // Short turns, some with one long speech, and a summary of one long text.
        let count = [1, 12, 60][i % 3];
        let most = [120, 4, 3][i % 3];
        let segments: Vec<_> = (0..count)
            .map(|n| {
                let long = random.below(20) == 0;
                let id = if random.below(30) == 0 {
                    String::new()
                } else {
                    format!("m:{n}")
                };
                let at = (random.below(5) > 0).then(|| n as i64 * 1000);
                (id, text(&mut random, if long { 80 } else { most }), at)
            })
            .collect();
        cases.push(case(&segments, *random.pick(&languages)));
    }
    // One sentence that is longer than a piece: cut at words, and one word without an edge.
    for words in [200, 500, 1200] {
        let long: String = (0..words)
            .map(|i| {
                format!(
                    "{} ",
                    ["word", "the", "naïve", "it's", "e.g", "10:30"][i * 7 % 6]
                )
            })
            .collect();
        cases.push(case(&[("a".into(), long, None)], Some("en")));
        cases.push(case(&[("a".into(), "x".repeat(words * 5), None)], None));
    }
    compare("chunks", cases);
}

#[test]
fn hashes() {
    let mut random = Random(6);
    let kinds = [
        (Kind::Transcript, "transcript"),
        (Kind::Meta, "meta"),
        (Kind::Summary, "summary"),
    ];
    let mut texts: Vec<String> = (0..400).map(|_| text(&mut random, 6)).collect();
    texts.extend((0..0x30).map(|c| char::from(c).to_string()));
    texts.extend(["\u{7f}\u{2028}\u{2029}".into(), "😀".into()]);
    let cases = texts.iter().flat_map(|t| {
        kinds.map(|(kind, name)| {
            (
                vec![json!(t), json!(name)],
                json!(chunks::text_hash(&utf16(t), kind)),
            )
        })
    });
    compare("chunk_hash", cases.collect());
}

#[test]
fn questions() {
    let mut random = Random(7);
    let mut texts: Vec<String> = (0..3000).map(|_| text(&mut random, 5)).collect();
    texts.extend((0..3000).map(|_| random.text(50)));
    texts.extend(
        [
            "",
            "NEAR(a b) \"x\" AND c*",
            "Não são às três?",
            "São Paulo",
            "İstanbul ΣΑΣ",
            "é e\u{301}",
            "😀 𝒳 x",
        ]
        .map(String::from),
    );
    compare(
        "fts_query",
        texts
            .iter()
            .map(|t| (vec![json!(t)], json!(query::fts(t))))
            .collect(),
    );
}

#[test]
fn numbers() {
    let mut random = Random(8);
    let mut lists = vec![];
    let mut vectors = vec![(vec![json!([0, 0])], json!(query::small(&[0.0, 0.0])))];
    for _ in 0..1000 {
        let two: [Vec<i64>; 2] = std::array::from_fn(|_| {
            let mut list: Vec<i64> = vec![];
            for _ in 0..random.below(50) {
                let id = random.below(70) as i64;
                if !list.contains(&id) {
                    list.push(id);
                }
            }
            list
        });
        lists.push((vec![json!(two)], json!(query::fuse(&[&two[0], &two[1]]))));
        let v: Vec<f32> = (0..1 + random.below(40))
            .map(|_| (random.below(2001) as f32 - 1000.0) / 7000.0)
            .collect();
        vectors.push((vec![json!(v)], json!(query::small(&v))));
    }
    compare("fuse", lists);
    compare("small", vectors);
    assert_eq!(query::small(&[1.0, f32::NAN]), None);
}
