//! The meeting rules against the TypeScript of the Electron app, on made texts. All are fictional.

use openstyle_meetings::{
    merge::{self, Merged, Segment, Sync},
    names, repair, repeats,
};
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

/// The same numbers in each run, so a failure comes back.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn pick<'t, T>(&mut self, from: &'t [T]) -> &'t T {
        &from[self.below(from.len())]
    }
    fn text(&mut self, words: usize) -> String {
        const WORDS: &str = "I I, the The the, no No. not don't don’t oi, oi okay okay, thank you Thank you. thanks bye music for watching Subtitles by copyright www.example.com we ship it on Friday friday? yes Yes, can Ana ana 20 twenty 3.5 — … (the \"I naïve não Não às 你好 你好 ok! terms: Nguyen Openstyle";
        let list: Vec<&str> = WORDS.split(' ').collect();
        let count = self.below(words + 1);
        let mut out = String::new();
        for _ in 0..count {
            let word = *self.pick(&list);
            // Sometimes a loop of one to four words.
            let copies = if self.below(25) == 0 {
                2 + self.below(12)
            } else {
                1
            };
            let unit = match self.below(4) {
                0 if copies > 1 => format!("{word} {} ", self.pick(&list)),
                _ => format!("{word} "),
            };
            out += &unit.repeat(copies);
            if self.below(15) == 0 {
                out += *self.pick(&["\n", "  ", "\u{a0}"]);
            }
        }
        out
    }
}

fn compare(rule: &str, cases: Vec<(Vec<Value>, Value)>) {
    let tool = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/electron-db/meetings.mjs"
    );
    let mut child = Command::new("node")
        .arg(tool)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("node");
    let line = |(values, _): &(Vec<Value>, Value)| {
        let all: Vec<_> = [json!(rule)]
            .into_iter()
            .chain(values.iter().cloned())
            .collect();
        format!("{}\n", Value::Array(all))
    };
    let input: String = cases.iter().map(line).collect();
    let mut stdin = child.stdin.take().unwrap();
    let write = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "run pnpm install first");
    write.join().unwrap().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    let theirs: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(theirs.len(), cases.len(), "{rule}");
    let differ = cases.iter().zip(&theirs).filter(|((_, own), e)| own != *e);
    let wrong: Vec<String> = differ
        .map(|((values, own), e)| format!("{}\n  server: {e}\n  rust:   {own}", json!(values)))
        .collect();
    // A rule that answers the same for all would prove nothing.
    let kinds: std::collections::HashSet<String> = theirs.iter().map(Value::to_string).collect();
    println!(
        "{rule}: {} cases, {} answers, {} differ",
        cases.len(),
        kinds.len(),
        wrong.len()
    );
    assert!(
        wrong.is_empty(),
        "{rule}: {} of {} differ\n{}",
        wrong.len(),
        cases.len(),
        wrong[..wrong.len().min(5)].join("\n")
    );
}

fn segments(random: &mut Random, count: usize, labels: bool) -> Vec<Segment> {
    let mut at = 0;
    let mut out: Vec<Segment> = vec![];
    for i in 0..random.below(count + 1) {
        at += random.below(4000) as i64 - 500;
        let text = match random.below(5) {
            0 if i > 0 => out[i - 1].text.clone(),
            1 => (*random.pick(&[
                "Thank you.",
                "Thanks for watching!",
                "Terms: Nguyen",
                "you",
                "Subtitles by X",
                "",
            ]))
            .into(),
            _ => random.text(12),
        };
        let some = |r: &mut Random| r.below(3) == 0;
        out.push(Segment {
            start_ms: at,
            end_ms: at + random.below(9000) as i64,
            text,
            speaker_label: (labels && some(random)).then(|| (1 + random.below(3)).to_string()),
            id: some(random).then(|| format!("m:system:{i}")),
            enhanced_text: some(random).then(|| random.text(4)),
        });
    }
    out
}

#[test]
fn texts() {
    let mut random = Random(11);
    let mut texts: Vec<String> = (0..12_000).map(|_| random.text(16)).collect();
    texts.extend(
        [
            "",
            " ",
            "oi, ".repeat(9).as_str(),
            "oi, ".repeat(8).as_str(),
            "a b c ".repeat(9).as_str(),
            "a b c d ".repeat(9).as_str(),
            "- ".repeat(12).as_str(),
        ]
        .map(Into::into),
    );
    let plain = |f: &dyn Fn(&str) -> Value| texts.iter().map(|t| (vec![json!(t)], f(t))).collect();
    compare("loops", plain(&|t| json!(merge::collapse_loops(t))));
    compare(
        "repeated",
        plain(&|t| json!(repeats::remove_repeated_words(t))),
    );
    let mut names: Vec<String> = "Candidate|candidato 2|Speaker 1|speaker#12|Speaker  # 3|Ana Lima|  ANA   lima |anfitrião|Anfitria\u{303}o|ﬁona|Them|Them 4|them4|Me|Person Ana|falante 9|guest one|usuário|Ⅳ|①|".split('|').map(Into::into).collect();
    names.extend(texts.iter().take(500).cloned());
    let plain = |f: &dyn Fn(&str) -> Value| names.iter().map(|t| (vec![json!(t)], f(t))).collect();
    compare("name", plain(&|t| json!(names::normalize(t))));
    compare("role", plain(&|t| json!(names::is_role(t))));
}

#[test]
fn transcripts() {
    let mut random = Random(23);
    let mut one = vec![];
    let mut many = vec![];
    let mut merged = vec![];
    let mut pages = vec![];
    let terms = ["Nguyen".to_owned(), "Openstyle Friday".to_owned()];
    for i in 0..4_000 {
        let mic = segments(&mut random, 8, false);
        let mut system = segments(&mut random, 8, true);
        // The microphone hears the others: the same words, a bit later.
        for m in &mic {
            if random.below(3) == 0 {
                let late = random.below(3000) as i64 - 1500;
                system.push(Segment {
                    start_ms: m.start_ms + late,
                    end_ms: m.end_ms + late,
                    text: format!("{} {}", m.text, random.text(2)),
                    ..Segment::default()
                });
            }
        }
        one.extend(
            system
                .iter()
                .map(|s| (vec![json!(s)], json!(merge::is_hallucination(s)))),
        );
        many.push((
            vec![json!(system)],
            json!(merge::filter_repeats(system.clone())),
        ));
        let mut marks = |channel: &str| {
            let start = 1e12 + random.below(3000) as f64;
            let rate = [16_000.0, 16_000.0, 15_900.0][random.below(3)];
            let mark = |t: usize| json!({ "channel": channel, "wallclockMs": start + t as f64 * 1000.0, "totalSamples": (t as f64 * rate).round() });
            let marks: Vec<Value> = (0..random.below(4)).map(|n| mark(n * 10)).collect();
            (json!({ "channel": channel, "t0WallclockMs": start }), marks)
        };
        let ((a, m), (b, s)) = (marks("mic"), marks("system"));
        let both = [m, s].concat();
        let sync = match i % 4 {
            0 => Value::Null,
            1 => json!({ "sampleRate": 16000, "epochs": [a, b] }),
            2 => json!({ "sampleRate": 16000, "syncMarkers": both }),
            _ => json!({ "sampleRate": 16000, "epochs": [a, b], "syncMarkers": both }),
        };
        let own: Option<Sync> = serde_json::from_value(sync.clone()).unwrap();
        let vocabulary = if i % 2 == 0 { &terms[..] } else { &[] };
        let mut all = merge::merge(mic.clone(), system.clone(), own.as_ref(), vocabulary);
        merged.push((
            vec![json!(mic), json!(system), sync, json!(vocabulary)],
            json!(all),
        ));
        for m in &mut all {
            m.speaker_name = (random.below(4) == 0).then(|| "Ana".into());
        }
        let enhanced = i % 3 == 0;
        pages.push((
            vec![json!(all), json!(enhanced)],
            json!(merge::markdown(&all, enhanced)),
        ));
    }
    // The clock after an hour.
    let late: Merged = serde_json::from_value(
        json!({ "speaker": "Them", "startMs": 3_725_500, "endMs": 1, "text": "x" }),
    )
    .unwrap();
    pages.push((
        vec![json!([late]), json!(false)],
        json!(merge::markdown(&[late], false)),
    ));
    compare("hallucination", one);
    compare("filter_repeats", many);
    compare("merge", merged);
    compare("markdown", pages);
}

#[test]
fn tracks_with_a_wrong_rate() {
    let mut random = Random(37);
    let rates = [
        48000.0, 44100.0, 16000.0, 24000.0, 32000.0, 96000.0, 22050.0, 8000.0,
    ];
    let mut ratios = vec![
        (vec![json!(0)], Value::Null),
        (vec![json!(-1)], Value::Null),
    ];
    let mut plans = vec![];
    for i in 0..4_000 {
        let factor = random.pick(&rates) / random.pick(&rates);
        let near = factor * (1.0 + (random.below(3000) as f64 - 1500.0) / 1e6);
        ratios.push((vec![json!(near)], json!(repair::match_mismatch(near))));
        let mic = 16_000.0 * (20 + random.below(100)) as f64;
        let mut markers = vec![];
        let (mut at, mut samples) = (1e12, 0.0);
        for _ in 0..random.below(6) {
            markers
                .push(json!({ "channel": "system", "wallclockMs": at, "totalSamples": samples }));
            let ms = [4_000.0, 10_000.0, 12_000.0][random.below(3)];
            at += ms;
            samples += ms * 16.0 * factor * if random.below(12) == 0 { 1.5 } else { 1.0 };
        }
        if random.below(8) == 0 {
            markers.reverse();
            markers.push(json!({ "wallclockMs": "x" }));
        }
        let mut journal = json!({ "sharedClock": random.below(9) != 0, "sampleRate": 16000, "micSamples": mic, "systemSamples": (mic * near).round(), "syncMarkers": markers, "epochs": [{ "reason": *random.pick(&["start", "start", "start", "device", "pause", "fallback"]) }] });
        if i % 17 == 0 {
            journal["repair"] = json!({ "fromRate": 1 });
        }
        if i % 19 == 0 {
            journal["micSamples"] = json!("many");
        }
        let own = repair::plan(journal.as_object().unwrap());
        plans.push((vec![journal], json!(own)));
    }
    assert!(plans.iter().filter(|(_, p)| !p.is_null()).count() > 300);
    compare("rates", ratios);
    compare("repair", plans);
}
