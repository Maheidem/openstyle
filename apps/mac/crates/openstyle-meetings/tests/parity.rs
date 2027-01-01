//! The meeting rules against the TypeScript of the Electron app, on made texts. All are fictional.

use openstyle_meetings::{
    align, calendar, carry,
    devices::{Confirmed, Memory, Snapshot, plan},
    diarize,
    frames::{Frames, Line, line},
    language,
    merge::{self, Merged, Segment, Sync},
    names, repair, repeats,
    segmenter::{self, Chunk, Span, Speech, Turn},
    terms, tracks,
};
use openstyle_providers::js;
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

/// The answers of the TypeScript.
fn ask(rule: &str, cases: &[(Vec<Value>, Value)]) -> Vec<Value> {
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
        .filter_map(|l| l.strip_prefix('\u{1e}'))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(theirs.len(), cases.len(), "{rule}");
    theirs
}

/// JavaScript writes 10.0 as 10.
fn whole(value: &mut Value) {
    match value {
        Value::Array(all) => all.iter_mut().for_each(whole),
        Value::Object(all) => all.values_mut().for_each(whole),
        Value::Number(n) => {
            if let Some(f) = n.as_f64().filter(|f| n.is_f64() && f.fract() == 0.0) {
                *value = json!(f as i64);
            }
        }
        _ => {}
    }
}

fn compare(rule: &str, mut cases: Vec<(Vec<Value>, Value)>) {
    let theirs = ask(rule, &cases);
    cases.iter_mut().for_each(|(_, own)| whole(own));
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

fn turns(random: &mut Random, seconds: f64) -> Vec<Turn> {
    let (mut at, mut out) = (random.below(3000) as f64 / 1000.0, vec![]);
    while at < seconds {
        let long =
            [0.3, 0.9, 2.0, 6.0, 15.0][random.below(5)] * (1.0 + random.below(100) as f64 / 100.0);
        out.push(Turn {
            speaker_id: format!("S{}", 1 + random.below(3)),
            start_time_seconds: at,
            end_time_seconds: at + long,
        });
        // A gap, or two persons at the same time.
        at += long + [0.0, 0.4, 2.5, -0.5][random.below(4)];
    }
    if random.below(10) == 0 {
        out.reverse();
    }
    out
}

/// A made channel: rooms with noise, speech of different loudness, and a recorder that is off.
fn sound(random: &mut Random) -> (Vec<i16>, u32) {
    let rate = *random.pick(&[16_000, 16_000, 16_000, 8_000, 11_025]);
    let mut pcm = vec![];
    for _ in 0..1 + random.below(14) {
        let loud = *random.pick(&[0, 0, 3, 40, 60, 120, 400, 3_000, 12_000]);
        let long = [0.1, 0.24, 0.27, 0.6, 1.5, 3.0, 9.0, 25.0, 45.0][random.below(9)];
        let count = (long * f64::from(rate)) as usize + random.below(300);
        // Words: the loudness goes up and down.
        let word = 1 + random.below(rate as usize);
        pcm.extend((0..count).map(|i| {
            let quiet = loud > 300 && (i / word) % 3 == 2;
            let loud = if quiet { loud / 20 } else { loud };
            (random.below(2 * loud + 1) as i64 - loud as i64) as i16
        }));
    }
    (pcm, rate)
}

fn wav(pcm: &[i16], rate: u32) -> Vec<u8> {
    let size = pcm.len() as u32 * 2;
    let mut out = [b"RIFF".as_slice(), &(size + 36).to_le_bytes(), b"WAVEfmt "].concat();
    out.extend(16u32.to_le_bytes());
    out.extend([1u16, 1].iter().flat_map(|v| v.to_le_bytes()));
    out.extend([rate, rate * 2].iter().flat_map(|v| v.to_le_bytes()));
    out.extend([2u16, 16].iter().flat_map(|v| v.to_le_bytes()));
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    out.extend(pcm.iter().flat_map(|s| s.to_le_bytes()));
    out
}

#[test]
fn pieces_of_speech() {
    let mut random = Random(53);
    let folder = tempfile::tempdir().unwrap();
    let (mut cases, mut speech) = (vec![], vec![]);
    for i in 0..500 {
        let (pcm, rate) = sound(&mut random);
        let seconds = pcm.len() as f64 / f64::from(rate);
        let turns = if i % 3 == 0 {
            vec![]
        } else {
            turns(&mut random, seconds)
        };
        let file = folder.path().join(format!("{i}.wav"));
        std::fs::write(&file, wav(&pcm, rate)).unwrap();
        let chunks = segmenter::segment(&pcm, rate, &turns);
        let found = |r: &mut Random| {
            // Also half milliseconds, and a start before the sound.
            let start_ms = r.below(seconds as usize * 2000 + 1) as f64 / 2.0 - 0.5;
            let end_ms = start_ms + r.below(16_000) as f64 / 2.0;
            Speech { start_ms, end_ms }
        };
        let spans: Vec<Speech> = (0..random.below(6)).map(|_| found(&mut random)).collect();
        let spans = (i % 5 != 0).then_some(spans);
        let mut own: Vec<Chunk> = chunks.clone();
        segmenter::attach_speech(&mut own, spans.as_deref());
        speech.push((vec![json!(chunks), json!(spans)], json!(own)));
        cases.push((vec![json!(file), json!(turns)], json!(chunks)));
    }
    // A short quiet time, then more noise, then a bit more. The last step is speech only while the
    // quiet time is still in the window of the noise floor, so one frame changes the answer.
    let mut kinds = std::collections::HashSet::new();
    for frame in 500..540 {
        let level = |i: usize| match i / 320 {
            0..20 => 100,
            f if (frame..frame + 20).contains(&f) => 320,
            _ => 230,
        };
        let pcm: Vec<i16> = (0..700 * 320).map(level).collect();
        let file = folder.path().join(format!("window-{frame}.wav"));
        std::fs::write(&file, wav(&pcm, 16_000)).unwrap();
        let chunks = segmenter::segment(&pcm, 16_000, &[]);
        kinds.insert(chunks.len());
        cases.push((vec![json!(file), json!([])], json!(chunks)));
    }
    assert_eq!(kinds.len(), 2, "with and without speech");
    let all: Vec<&Value> = cases
        .iter()
        .flat_map(|(_, c)| c.as_array().unwrap())
        .collect();
    assert!(
        all.len() > 1_500 && all.iter().any(|c| c["speaker"] == "S3"),
        "{}",
        all.len()
    );
    compare("segment", cases);
    compare("speech", speech);
}

#[test]
fn words_of_two_speakers() {
    let mut random = Random(71);
    let (mut cases, mut mixed) = (vec![], vec![]);
    const WORDS: &str = "yes no. sabe? Sabe?” tá? TÁ? né? ok? certo?\" beleza? really? we ship it on friday. today! ! — naïve 3.5 “stop.” (fine.) e a";
    let list: Vec<&str> = WORDS.split(' ').collect();
    for i in 0..12_000 {
        let turns = turns(&mut random, 40.0);
        let start = random.below(3000) as i64;
        let (mut at, mut words, mut source) = (0.0, vec![], vec![]);
        for _ in 0..random.below(60) {
            let token = *random.pick(&list);
            let long = random.below(900) as f64 + 0.5;
            source.push(token);
            words.push(align::Word {
                text: match i % 2 {
                    0 => token.into(),
                    _ => token
                        .trim_matches(|c: char| !c.is_alphanumeric())
                        .to_lowercase(),
                },
                start_ms: at,
                end_ms: at + long,
            });
            at += long + random.below(500) as f64 / 3.0;
        }
        if i % 7 == 0 {
            source.push("more");
        }
        let source = (i % 5 != 0).then(|| source.join(" "));
        let own = align::split(start, &words, &turns, source.as_deref());
        cases.push((
            vec![json!(start), json!(words), json!(turns), json!(source)],
            json!(own),
        ));
        let end = start + random.below(12_000) as i64;
        mixed.push((
            vec![json!(start), json!(end), json!(turns)],
            json!(align::is_mixed(start, end, &turns)),
        ));
    }
    assert!(
        cases
            .iter()
            .filter(|(_, c)| c["parts"].as_array().unwrap().len() > 2)
            .count()
            > 500
    );
    compare("align", cases);
    compare("mixed", mixed);
}

/// Lists of guests as a person copies them from a calendar. All persons and companies are fictional.
fn invitation(random: &mut Random) -> String {
    const PARTS: &str = "Ana|Ana Lima|ANA LIMA|João Prado|Jane Doe (Required)|(jane.doe@acme.com)|mike-reilly@mail.doe.com.br|support@acme.io|home@x.co|a.b@c.de|x@com.br|_@acme.com|grace.gao.lee@co.uk|@handle|acmeATM|Weekly|weekly sync|Organizer|Optional|Outside Working Hours|outside working hoursX|Q3|2026|I|-|O'Neil|Status of the|Launch Plan For Acme|with|catch-up|all-hands|é|İzmir|Bob Weekly Stone|<tom@acme.dev>|foo@-bar-.com|a@b|Tom.Stone@Acme.COM";
    let list: Vec<&str> = PARTS.split('|').collect();
    let parts = (0..random.below(9)).map(|_| {
        let end = *random.pick(&[" ", " ", ", ", "\n", "\r\n", " )\n(", "\u{a0}", ""]);
        format!("{}{end}", random.pick(&list))
    });
    parts.collect()
}

#[test]
fn words_for_the_speech_model() {
    let mut random = Random(97);
    let (mut context, mut hints, mut vocabulary) = (vec![], vec![], vec![]);
    let names = "Ana Lima|ana|  João  Prado |J|Zé|jane.doe@acme.com|jane@acme.com|éric.côté@x.fr|a.lima@x.br|ana.maria.lima@x.br|ANA.LIMA@x.br|@x|ﬁ.ona@x.br|Ünal.ß@x.de|ßa.ßb@x.de|李 小龙|1 2|O'Neil Tom|";
    let names: Vec<&str> = names.split('|').collect();
    let long: String = (0..45).map(|i| format!("Person{i} Name{i}\n")).collect();
    for i in 0..8_000 {
        let text = if i == 0 {
            long.clone()
        } else {
            invitation(&mut random)
        };
        context.push((vec![json!(text)], json!(terms::of_context(&text))));
        let count = if i % 50 == 0 { 45 } else { 5 };
        let guest = |r: &mut Random| match r.below(12) {
            0 => json!(null),
            1 => json!(["x"]),
            2 => json!({ "name": 5, "email": *r.pick(&names) }),
            3 => json!({ "name": *r.pick(&names) }),
            _ => json!({ "name": *r.pick(&names), "email": *r.pick(&names), "isOrganizer": true }),
        };
        let guests: Vec<Value> = (0..random.below(count))
            .map(|_| guest(&mut random))
            .collect();
        let guests = match random.below(12) {
            0 => None,
            1 => Some("{".to_owned()),
            2 => Some("{\"name\":\"Ana\"}".to_owned()),
            _ => Some(json!(guests).to_string()),
        };
        let owner = (i % 4 != 0).then(|| *random.pick(&names));
        let text = (i % 3 != 0).then_some(text);
        let own = terms::of_meeting(owner, guests.as_deref(), text.as_deref());
        let list = |r: &mut Random| -> Vec<String> {
            (0..r.below(6))
                .map(|_| r.pick(&names).to_string())
                .collect()
        };
        let words = list(&mut random);
        let all = terms::with_vocabulary(&own, &words);
        hints.push((vec![json!(owner), json!(guests), json!(text)], json!(own)));
        vocabulary.push((vec![json!(own), json!(words)], json!(all)));
        let (a, b) = (list(&mut random), list(&mut random));
        vocabulary.push((
            vec![json!(a), json!(b)],
            json!(terms::with_vocabulary(&a, &b)),
        ));
    }
    // 25 guests with different names: only the first 20 count.
    let guests: Vec<Value> = (b'a'..=b'y')
        .map(|c| json!({ "name": format!("Guest{} Lima", c as char) }))
        .collect();
    let guests = json!(guests).to_string();
    let own = terms::of_meeting(None, Some(&guests), None);
    assert_eq!(own.len(), 20);
    hints.push((vec![json!(null), json!(guests), json!(null)], json!(own)));
    // The first spelling in the vocabulary counts.
    let (one, words) = (["ana".to_owned()], ["ANA".to_owned(), "Ana".to_owned()]);
    let own = terms::with_vocabulary(&one, &words);
    assert_eq!(own, ["ANA"]);
    vocabulary.push((vec![json!(one), json!(words)], json!(own)));
    compare("context", context);
    compare("hints", hints);
    compare("vocabulary", vocabulary);
}

#[test]
fn names_and_the_language_probe() {
    let mut random = Random(113);
    let (mut named, mut probes) = (vec![], vec![]);
    for _ in 0..4_000 {
        let mic = segments(&mut random, 4, false);
        let system = segments(&mut random, 8, true);
        let all = merge::merge(mic, system, None, &[]);
        let label = |r: &mut Random| (1 + r.below(4)).to_string();
        let mut rows: Vec<names::Known> = vec![];
        for n in 1..=random.below(5) {
            rows.push(names::Known {
                speaker_label: n.to_string(),
                display_name: [None, Some("Ana"), Some("")][random.below(3)].map(Into::into),
                merged_into: (random.below(3) == 0).then(|| label(&mut random)),
            });
        }
        let mut own = all.clone();
        names::resolve(&mut own, &rows);
        named.push((vec![json!(all), json!(rows)], json!(own)));
        let chunks = |r: &mut Random| -> Vec<Chunk> {
            let one = |r: &mut Random| {
                let start = r.below(90_000);
                // Often of the same length.
                let end = start + [200, 900, 1_000, 5_000, r.below(30_000)][r.below(5)];
                serde_json::from_value(json!({ "startMs": start, "endMs": end })).unwrap()
            };
            (0..r.below(14)).map(|_| one(r)).collect()
        };
        let (mic, system) = (chunks(&mut random), chunks(&mut random));
        let probe = segmenter::language_probe(&mic, &system);
        probes.push((vec![json!(mic), json!(system)], json!(probe)));
    }
    compare("names", named);
    compare("probe", probes);
}

/// Numbers that a good recording never has. A broken file or helper can give them.
#[test]
fn odd_numbers() {
    let mut random = Random(131);
    let odd = [
        0.49999999999999994,
        -0.49999999999999994,
        0.5,
        -0.5,
        -0.0,
        0.0,
        1.5,
        -1.5,
        2.5,
        4503599627370497.0,
        -4503599627370497.0,
        9007199254740991.0,
        1e300,
        -1e300,
        5e-324,
    ];
    // -0 is 0 in the JSON of JavaScript, and `+ 0.0` makes it so here.
    let whole = |x: f64| {
        if x.abs() < 9e15 {
            json!(x as i64)
        } else {
            json!(x)
        }
    };
    let mut numbers = odd.to_vec();
    numbers.extend((0..4_000).map(|_| {
        let half = random.below(2_000_000) as f64 / 2.0 - 500_000.0;
        match random.below(3) {
            0 => half.next_down(),
            1 => half.next_up(),
            _ => half,
        }
    }));
    let one = |x: f64| (vec![json!(x)], whole(js::round(x)));
    compare(
        "round",
        numbers
            .iter()
            .copied()
            .filter(|x| x.abs() < 9e15)
            .map(one)
            .collect(),
    );
    for x in odd {
        let own = js::round(x);
        assert!(own == x || (own - x).abs() <= 0.5);
    }

    let mut cases = vec![];
    // The one that the review found, and its mirror.
    let of = |ms: [f64; 4], turns: [f64; 4]| {
        let word = |text: &str, a, b| align::Word {
            text: text.into(),
            start_ms: a,
            end_ms: b,
        };
        let turn = |id: &str, a, b| Turn {
            speaker_id: id.into(),
            start_time_seconds: a,
            end_time_seconds: b,
        };
        (
            vec![word("Hello.", ms[0], ms[1]), word("World", ms[2], ms[3])],
            vec![turn("A", turns[0], turns[1]), turn("B", turns[2], turns[3])],
        )
    };
    let mut all = vec![
        of([0.0, 500.0, 1000.0, 0.0], [0.0, 0.4, 0.45, 0.46]),
        of([500.0, 0.0, 1000.0, 1100.0], [0.0, 0.4, 0.9, 2.0]),
        of(
            [0.49999999999999994, 1.0, -0.0, 0.0],
            [-0.0, 0.0, 0.0, -0.0],
        ),
    ];
    for _ in 0..20_000 {
        // The words and turns go forward, but some end before they start.
        let mut at = 0.0;
        let mut next = |r: &mut Random, most: usize| {
            let start = match r.below(12) {
                0 => *r.pick(&odd[..9]),
                _ => at,
            };
            let long = r.below(most) as f64 / 2.0;
            at += long;
            match r.below(4) {
                0 => (start + long, start),
                1 => (start, start - long),
                _ => (start, start + long),
            }
        };
        let mut words = vec![];
        for _ in 0..random.below(12) {
            let (start_ms, end_ms) = next(&mut random, 2_400);
            let text = (*random.pick(&["yes", "No.", "fine.", "ok?", "—"])).into();
            words.push(align::Word {
                text,
                start_ms,
                end_ms,
            });
        }
        at = 0.0;
        let mut next = |r: &mut Random| {
            let start = if at == 0.0 { *r.pick(&[0.0, -0.0]) } else { at };
            let long = r.below(5_000) as f64 / 2_000.0;
            at += if r.below(5) == 0 { 0.0 } else { long };
            if r.below(4) == 0 {
                (start + long, start)
            } else {
                (start, start + long)
            }
        };
        let turns = (0..random.below(7)).map(|_| {
            let (start_time_seconds, end_time_seconds) = next(&mut random);
            Turn {
                speaker_id: format!("S{}", random.below(3)),
                start_time_seconds,
                end_time_seconds,
            }
        });
        all.push((words, turns.collect()));
    }
    for (words, turns) in all {
        let start = random.below(3) as i64;
        let own = align::split(start, &words, &turns, None);
        cases.push((
            vec![json!(start), json!(words), json!(turns), Value::Null],
            json!(own),
        ));
    }
    let two = cases
        .iter()
        .filter(|(_, c)| c["parts"].as_array().unwrap().len() > 1);
    assert!(two.count() > 500);
    compare("align", cases);

    // Markers at 0 and -0 keep their order.
    let mut plans = vec![];
    for _ in 0..3_000 {
        let markers: Vec<Value> = (0..4).map(|_| {
            let at = *random.pick(&[0.0, -0.0, 10_000.0, 20_000.0]);
            json!({ "wallclockMs": at, "totalSamples": random.pick(&[0.0, 480_000.0, 960_000.0]) })
        }).collect();
        let journal = json!({ "sharedClock": true, "sampleRate": 16000, "micSamples": 320_000, "systemSamples": 960_000, "syncMarkers": markers, "epochs": [{ "reason": "start" }] });
        let own = repair::plan(journal.as_object().unwrap());
        plans.push((vec![journal], json!(own)));
    }
    assert!(plans.iter().any(|(_, p)| !p.is_null()));
    compare("repair", plans);

    // Two rows for one voice: the last counts.
    let mut named = vec![];
    for _ in 0..2_000 {
        let segments: Vec<Merged> = (1..4).map(|n| serde_json::from_value(json!({ "speaker": "Them", "startMs": n, "endMs": n + 1, "text": "x", "speakerLabel": n.to_string() })).unwrap()).collect();
        let rows: Vec<names::Known> = (0..random.below(7))
            .map(|_| names::Known {
                speaker_label: (1 + random.below(3)).to_string(),
                display_name: [None, Some("Ana"), Some("Tom")][random.below(3)].map(Into::into),
                merged_into: (random.below(3) == 0).then(|| (1 + random.below(3)).to_string()),
            })
            .collect();
        let mut own = segments.clone();
        names::resolve(&mut own, &rows);
        named.push((vec![json!(segments), json!(rows)], json!(own)));
    }
    compare("names", named);
}

/// No time can stop the app. JavaScript has no whole numbers of this size, so there is nothing to compare.
#[test]
fn the_largest_times() {
    let ends = [i64::MIN, i64::MIN + 1, -1, 0, 1, i64::MAX - 1, i64::MAX];
    let mut all = vec![];
    for start_ms in ends {
        for end_ms in ends {
            let text = format!("we ship number {start_ms} and {end_ms}");
            all.push(Segment {
                start_ms,
                end_ms,
                text,
                ..Segment::default()
            });
        }
    }
    let sync: Sync = serde_json::from_value(json!({ "sampleRate": 16000, "epochs": [{ "channel": "mic", "t0WallclockMs": 1e300 }, { "channel": "system", "t0WallclockMs": -1e300 }] })).unwrap();
    for sync in [None, Some(&sync)] {
        let merged = merge::merge(all.clone(), all.clone(), sync, &[]);
        assert!(!merge::markdown(&merged, false).is_empty());
    }
    let chunks: Vec<Chunk> = all
        .iter()
        .map(|s| {
            serde_json::from_value(json!({ "startMs": s.start_ms, "endMs": s.end_ms })).unwrap()
        })
        .collect();
    segmenter::language_probe(&chunks, &chunks);
    for (a, b) in [
        (-1e300, 1e300),
        (1e300, -1e300),
        (f64::MAX, f64::MAX),
        (f64::NAN, 1.0),
    ] {
        let word = |text: &str, start_ms, end_ms| align::Word {
            text: text.into(),
            start_ms,
            end_ms,
        };
        let turn = |id: &str, start, end| Turn {
            speaker_id: id.into(),
            start_time_seconds: start,
            end_time_seconds: end,
        };
        for start in ends {
            align::split(
                start,
                &[word("Yes.", a, b), word("No", b, a)],
                &[turn("A", a, 0.0), turn("B", 0.0, b)],
                None,
            );
            align::is_mixed(start, i64::MAX, &[turn("A", a, b), turn("B", b, a)]);
        }
    }
}

#[test]
fn the_devices_of_a_recording() {
    let mut random = Random(131);
    let uids = [
        "AA-1:input",
        "AA-1:output",
        "BB-2:input",
        "BB-2:output",
        "Mac",
        "USB",
        "",
        "x",
    ];
    let names = [
        "Buds",
        "Default - USB (0d8c:0014)",
        "USB (Built-in)",
        "USB",
        "Mac",
        "(x)",
        "",
        " USB ",
    ];
    let transports = ["blue", "blue", "blea", "bltn", "usb ", "virt"];
    let mut cases = vec![];
    for i in 0..20_000 {
        let device = |r: &mut Random| match r.below(25) {
            0 => json!({ "uid": 4, "name": "x", "transport": "usb " }),
            1 => json!(null),
            _ => {
                json!({ "uid": *r.pick(&uids), "name": *r.pick(&names), "transport": *r.pick(&transports) })
            }
        };
        let list = |r: &mut Random| (0..r.below(5)).map(|_| device(r)).collect::<Vec<_>>();
        let now = match i % 60 {
            0 => json!([]),
            1 => json!({ "inputs": [] }),
            _ => {
                json!({ "defaultInput": *random.pick(&uids[..6]), "defaultOutput": *random.pick(&uids[..6]), "inputs": list(&mut random), "outputs": list(&mut random) })
            }
        };
        let mut now = now;
        if i % 3 == 1 && now.is_object() {
            // A headset that is both defaults, or nearly.
            let half = |uid: &str, r: &mut Random| json!({ "uid": uid, "name": *r.pick(&["Buds", "Mac"]), "transport": *r.pick(&["blue", "blue", "blea", "usb "]) });
            let (mic, sound) = (
                "AA-1:input",
                *random.pick(&["AA-1:output", "AA-1:output", "BB-2:output"]),
            );
            now["defaultInput"] = json!(mic);
            now["defaultOutput"] = json!(sound);
            for (list, uid) in [("inputs", mic), ("outputs", sound)] {
                let device = half(uid, &mut random);
                if let Some(list) = now[list].as_array_mut() {
                    list.insert(0, device);
                }
            }
        }
        let now = if i % 100 == 0 {
            "{".into()
        } else {
            now.to_string()
        };
        let some = |r: &mut Random| match r.below(5) {
            0 => Value::Null,
            _ => json!({ "uid": *r.pick(&uids), "name": *r.pick(&names) }),
        };
        let setting = match random.below(8) {
            0 => None,
            1 => Some("{".to_owned()),
            2 => Some("null".to_owned()),
            3 => Some(json!({ "userDefaultInputUid": 1, "lastMeeting": [] }).to_string()),
            _ => Some(json!({ "userDefaultInputUid": *random.pick(&uids), "lastMeeting": { "input": some(&mut random), "output": some(&mut random) } }).to_string()),
        };
        let chosen = (random.below(3) == 0).then(|| *random.pick(&names));
        let mut memory = Memory::parse(setting.as_deref());
        let mut own = vec![json!(memory)];
        let mut confirmed = None;
        if let Some(now) = Snapshot::parse(&now) {
            memory.see(&now);
            let plan = plan(&now, chosen, &memory);
            confirmed = [
                None,
                Some(plan.keys()),
                Some(Confirmed {
                    input: None,
                    output: None,
                }),
            ][random.below(3)]
            .clone();
            own.extend([
                json!(memory),
                json!(plan),
                json!(plan.needs_confirmation(confirmed.as_ref())),
            ]);
            memory.used(&plan);
            own.push(json!(memory));
        }
        cases.push((
            vec![json!(setting), json!(now), json!(chosen), json!(confirmed)],
            json!(own),
        ));
    }
    let skipped = cases
        .iter()
        .filter(|(_, c)| c[2]["skippedInput"].is_object())
        .count();
    assert!(skipped > 300, "{skipped}");
    compare("devices", cases);
}

#[test]
fn frames_of_the_helper() {
    let mut random = Random(151);
    let mut cases = vec![];
    for i in 0..4_000 {
        let mut all = vec![];
        for _ in 0..random.below(8) {
            let sound: Vec<u8> = (0..random.below(40)).map(|n| n as u8).collect();
            all.push(*random.pick(b"MS"));
            all.extend((sound.len() as u32).to_le_bytes());
            all.extend(sound);
        }
        if i % 10 == 0 {
            all.push(b'x');
        }
        let (mut parser, mut own, mut chunks) = (Frames::default(), vec![], vec![]);
        let mut rest = &all[..];
        let mut broken = false;
        while !rest.is_empty() {
            let (chunk, after) = rest.split_at((1 + random.below(30)).min(rest.len()));
            chunks.push(chunk.to_vec());
            rest = after;
            if !broken {
                match parser.push(chunk) {
                    Ok(frames) => own.extend(frames.iter().map(|f| json!(f))),
                    Err(_) => broken = true,
                }
            }
        }
        // Rust gives nothing from a broken piece, and the helper stops at once.
        if broken {
            continue;
        }
        cases.push((vec![json!(chunks)], json!(own)));
    }
    compare("frames", cases);
    let mut parser = Frames::default();
    assert!(parser.push(b"M\x02\0\0\0abX").is_err());
    assert!(
        Frames::default().push(b"M\xff\xff\xff\xff").is_err(),
        "4 GB in one frame"
    );
}

#[test]
fn lines_of_the_helper() {
    use merge::Channel::{Mic, System};
    let sync = Line::Sync {
        wallclock_ms: 5.5,
        samples: 7.0,
    };
    let fault = "ERR_MIC_NOT_FOUND My Mic";
    for (text, own) in [
        ("READY\r", Line::Ready),
        ("LEVEL 0.25", Line::Level(System, 0.25)),
        ("LEVEL_MIC 1", Line::Level(Mic, 1.0)),
        ("LEVEL NaN", Line::Other),
        ("SYNC 5.5 6 7", sync),
        ("SYNC 5 6", Line::Other),
        ("SYNC 5 6 7 8", Line::Other),
        ("OVERRUN 3", Line::Lost(3)),
        ("ERR_MIC_LOST", Line::MicLost),
        (fault, Line::Fault(fault.into())),
        ("DEVICE BuiltIn Mac", Line::Other),
        ("", Line::Other),
    ] {
        assert_eq!(line(text), own, "{text}");
    }
}

#[test]
fn a_track_with_another_rate() {
    let mut random = Random(163);
    let mut cases = vec![];
    for i in 0..160 {
        let rates = [48_000, 44_100, 16_000, 24_000, 11_025, 8_000];
        let (up, down) = (*random.pick(&rates), *random.pick(&rates));
        let count = if i < 4 { i } else { random.below(900) };
        let tone = 0.01 + random.below(100) as f64 / 40.0;
        let pcm: Vec<i16> = (0..count)
            .map(|n| match i % 3 {
                0 => (random.below(65_536) as i64 - 32_768) as i16,
                1 => ((n as f64 * tone).sin() * 32_767.0) as i16,
                _ => [-32_768, 32_767][n / 9 % 2],
            })
            .collect();
        let own = tracks::resample(&pcm, up, down);
        cases.push((vec![json!(pcm), json!(up), json!(down)], json!(own)));
    }
    compare("resample", cases);
}

#[test]
fn files_of_sound() {
    let folder = tempfile::tempdir().unwrap();
    let good = wav(&[1, -2, 300, -32_768], 22_050);
    let part = |name: &[u8], body: &[u8]| {
        let size = (body.len() as u32).to_le_bytes();
        let pad = &[0][..body.len() % 2];
        [name, &size, body, pad].concat()
    };
    let between = [&good[..36], &part(b"LIST", b"abc"), &good[36..]].concat();
    let long = [
        &good[..12],
        &part(b"fmt ", &[&good[20..36], &[0, 0]].concat()),
        &good[36..],
    ]
    .concat();
    let mut open = good.clone();
    open[40..44].fill(0xff); // as a program writes that cannot go back
    let mut cases = vec![];
    for (i, bytes) in [&good, &between, &long, &open, &good[..49].to_vec()]
        .iter()
        .enumerate()
    {
        let file = folder.path().join(format!("{i}.wav"));
        std::fs::write(&file, bytes).unwrap();
        let sound = tracks::read(&file).unwrap();
        cases.push((vec![json!(file)], json!([sound.rate, sound.pcm])));
    }
    compare("wav", cases);
    let mut stereo = good.clone();
    stereo[22] = 2;
    for bad in [&good[..8], &good[..40], b"RIFF1234WAVX", &stereo] {
        let file = folder.path().join("bad.wav");
        std::fs::write(&file, bad).unwrap();
        assert!(tracks::read(&file).is_err());
    }
}

/// The whole repair of a folder by both apps: the same sound, and the same `sync.json`.
#[test]
fn a_repair_on_the_disk() {
    let base = tempfile::tempdir().unwrap();
    let (rate, seconds) = (16_000, 36);
    let pcm: Vec<i16> = (0..rate * seconds / 3)
        .map(|n| (n * 37 % 9_000) as i16)
        .collect();
    let marks: Vec<Value> = (0..4)
        .map(|n| json!({ "wallclockMs": n * 12_000, "totalSamples": n * 12 * rate / 3 }))
        .collect();
    let journal = json!({ "meetingId": "m", "sampleRate": rate, "micSamples": rate * seconds, "systemSamples": pcm.len(), "sharedClock": true, "syncMarkers": marks, "epochs": [{ "reason": "start" }] });
    let make = |name: &str| {
        let folder = base.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("system.wav"), wav(&pcm, 16_000)).unwrap();
        std::fs::write(folder.join("sync.json"), journal.to_string()).unwrap();
        folder
    };
    let sound =
        |folder: &std::path::Path, name: &str| tracks::read(&folder.join(name)).unwrap().pcm;
    let state = |folder: &std::path::Path| -> Value {
        let text = std::fs::read(folder.join("sync.json")).unwrap();
        let mut all: Value = serde_json::from_slice(&text).unwrap();
        all["repair"]["repairedAt"].take();
        all
    };
    let (own, theirs) = (make("own"), make("theirs"));
    let done = tracks::repair_system(&own).unwrap();
    assert!(done.is_some());
    compare("repair_file", vec![(vec![json!(theirs)], json!(done))]);
    assert_eq!(state(&own), state(&theirs));
    assert_eq!(sound(&own, "system.wav"), sound(&theirs, "system.wav"));
    assert_eq!(sound(&own, "system.wav").len(), pcm.len() * 3);
    assert_eq!(sound(&own, tracks::ORIGINAL), pcm);
    assert_eq!(tracks::repair_system(&own).unwrap(), None, "only one time");

    // It stopped before the last step: the old file is the source again.
    let half = make("half");
    std::fs::rename(half.join("system.wav"), half.join(tracks::ORIGINAL)).unwrap();
    std::fs::write(half.join("system.wav"), b"half").unwrap();
    std::fs::write(half.join(tracks::REPAIR), b"half").unwrap();
    assert!(tracks::repair_system(&half).unwrap().is_some());
    assert_eq!(sound(&half, "system.wav"), sound(&own, "system.wav"));
    assert!(!half.join(tracks::REPAIR).exists());

    // It fails: the old sound is back, and the page can say why.
    let bad = make("bad");
    std::fs::create_dir(bad.join(tracks::REPAIR)).unwrap();
    std::fs::write(bad.join(tracks::REPAIR).join("x"), b"").unwrap();
    assert!(tracks::repair_system(&bad).is_err());
    assert_eq!(sound(&bad, "system.wav"), pcm);
    assert!(state(&bad)["repairError"]["message"].is_string());

    // It fails before it changes anything: both files stay where they are, as in the Electron app.
    let early = make("early");
    std::fs::copy(early.join("system.wav"), early.join(tracks::ORIGINAL)).unwrap();
    std::fs::write(early.join("system.wav"), b"half").unwrap();
    std::fs::create_dir(early.join(tracks::REPAIR)).unwrap();
    assert!(tracks::repair_system(&early).is_err());
    assert_eq!(std::fs::read(early.join("system.wav")).unwrap(), b"half");
    assert_eq!(sound(&early, tracks::ORIGINAL), pcm);

    // The last step fails: the old sound is back in its place.
    let last = make("last");
    std::fs::create_dir(last.join("sync.json.new")).unwrap();
    assert!(tracks::repair_system(&last).is_err());
    assert_eq!(sound(&last, "system.wav"), pcm);
    assert!(!last.join(tracks::ORIGINAL).exists());
}

#[test]
fn a_track_that_grows() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join(tracks::SYSTEM);
    let mut track = tracks::Track::create(&path).unwrap();
    assert!(
        tracks::Track::create(&path).is_err(),
        "never over a recording"
    );
    track.push(&[1, 0, 2, 0]);
    track.push_silence(2);
    track.flush().unwrap();
    track.push(&[3, 0]);
    assert_eq!(track.samples(), 5);
    // The app crashes: the header says 0, and the last piece is lost.
    std::fs::copy(&path, folder.path().join("crash.wav")).unwrap();
    std::fs::write(
        folder.path().join(tracks::REPAIR),
        b"not a sound file, and it stays as it is.....",
    )
    .unwrap();
    std::fs::write(folder.path().join("empty.wav"), b"").unwrap();
    track.finish().unwrap();
    assert_eq!(tracks::read(&path).unwrap().pcm, [1, 2, 0, 0, 3]);
    let crash = folder.path().join("crash.wav");
    assert!(tracks::read(&crash).unwrap().pcm.is_empty());
    std::fs::File::options()
        .append(true)
        .open(&crash)
        .unwrap()
        .write_all(&[0; 32_000])
        .unwrap();
    assert_eq!(tracks::repair_headers(folder.path()).unwrap(), Some(1000));
    assert_eq!(tracks::read(&crash).unwrap().pcm.len(), 16_004);
    let other = std::fs::read(folder.path().join(tracks::REPAIR)).unwrap();
    assert!(other.starts_with(b"not"));
}

#[test]
fn the_calendar() {
    let mut random = Random(173);
    let now = 1_798_754_400_000i64;
    let times: Vec<Value> = [
        0,
        1,
        59,
        86_399,
        951_782_400,
        1_798_754_399,
        4_102_444_799i64,
        -1,
        -86_401,
    ]
    .map(|s| json!(s * 1000 + 7))
    .into();
    let many =
        (0..3_000).map(|_| json!(random.below(5_000_000_000) as i64 * 1000 - 900_000_000_000));
    let iso = times.into_iter().chain(many);
    compare(
        "iso",
        iso.map(|t| (vec![t.clone()], json!(calendar::iso(t.as_i64().unwrap()))))
            .collect(),
    );

    let long = "üé".repeat(600);
    let texts = [
        "",
        "Weekly",
        "ana@acme.com",
        "https://meet.google.com/x",
        &long,
    ];
    let mut cases = vec![];
    for i in 0..6_000 {
        let time = |r: &mut Random| {
            let at = now + [-90, -30, -1, 0, 1, 4, 5, 6, 60][r.below(9)] * 60_000;
            let text = calendar::iso(at);
            match r.below(30) {
                0 => json!("tomorrow"),
                1 => json!(at),
                2..15 => json!(text.replace(".000", "")),
                _ => json!(text),
            }
        };
        let guest = |r: &mut Random| match r.below(12) {
            0 => json!(null),
            1 => json!({ "name": 4 }),
            _ => {
                json!({ "name": *r.pick(&texts), "email": *r.pick(&texts), "isOrganizer": r.below(2) == 0 })
            }
        };
        let event = |r: &mut Random| {
            let count = if r.below(200) == 0 { 230 } else { r.below(4) };
            let guests: Vec<Value> = (0..count).map(|_| guest(r)).collect();
            let mut event = json!({ "id": format!("e{}", r.below(9)), "title": *r.pick(&texts), "start": time(r), "end": time(r), "isAllDay": r.below(9) == 0, "attendees": guests });
            match r.below(12) {
                0 => event["id"] = json!(""),
                1 => event["attendees"] = json!("x"),
                2..=6 => event["meetingUrl"] = json!(*r.pick(&texts)),
                7 => event["meetingUrl"] = json!("u".repeat(2_049)),
                _ => {}
            }
            event
        };
        let events: Vec<Value> = (0..random.below(6)).map(|_| event(&mut random)).collect();
        let status = *random.pick(&[
            "fullAccess",
            "fullAccess",
            "fullAccess",
            "denied",
            "writeOnly",
            "maybe",
        ]);
        let output = match i % 50 {
            0 => "{".into(),
            1 => json!({ "status": "fullAccess" }).to_string(),
            2 => "null".into(),
            _ => json!({ "status": status, "events": events }).to_string(),
        };
        let own = calendar::parse(&output);
        let (access, events) = own.map_or((None, None), |(a, e)| (Some(a), e));
        let picked = events
            .as_ref()
            .and_then(|e| calendar::current(e, now).cloned());
        let picked = picked.map(calendar::Event::clamp);
        cases.push((
            vec![json!(output), json!(now)],
            json!([access, events, picked]),
        ));
    }
    assert!(cases.iter().filter(|(_, c)| c[2].is_object()).count() > 900);
    compare("calendar", cases);
}

#[test]
fn voices_of_the_texts() {
    let mut random = Random(191);
    let (mut outputs, mut winners) = (vec![], vec![]);
    for i in 0..8_000 {
        let voices = 1 + random.below(3);
        let turn = |r: &mut Random| {
            // Often at the same distance, so that the rules for equal turns count.
            let fine = if i % 3 == 0 {
                r.below(500) as f64 / 1000.0
            } else {
                0.0
            };
            let start = r.below(40) as f64 / 2.0 + fine;
            let long = [0.4, 0.5, 0.999, 1.0, 1.5, 3.0, 8.0][r.below(7)];
            let mut turn = json!({ "speakerId": format!("S{}", 1 + r.below(voices)), "startTimeSeconds": start, "endTimeSeconds": start + long });
            match r.below(30) {
                0 => turn["speakerId"] = json!(""),
                1 => turn["endTimeSeconds"] = json!(start),
                2 => turn["startTimeSeconds"] = json!("1"),
                3..18 => turn["qualityScore"] = json!([0.0, 0.2, 0.9][r.below(3)]),
                _ => {}
            }
            turn
        };
        let turns: Vec<Value> = (0..random.below(9)).map(|_| turn(&mut random)).collect();
        let output = match i % 40 {
            0 => "[".into(),
            1 => json!({ "segments": 4 }).to_string(),
            2..20 => json!(turns).to_string(),
            _ => json!({ "segments": turns, "embeddings": { "S1": [0.5] } }).to_string(),
        };
        let turns = diarize::parse(&output);
        outputs.push((vec![json!(output)], json!(turns)));
        let turns = turns.unwrap_or_default();
        let spans: Vec<Span> = (0..random.below(7))
            .map(|_| {
                let start_ms = random.below(50) as i64 * 500;
                let end_ms = start_ms + [0, 500, 1_000, 2_500, 9_000][random.below(5)];
                Span { start_ms, end_ms }
            })
            .collect();
        let own: Vec<_> = spans.iter().map(|s| diarize::winner(*s, &turns)).collect();
        let labels = diarize::labels(&own);
        winners.push((vec![json!(spans), json!(turns)], json!([own, labels])));
        if i % 4 == 0 {
            compare_later(&mut outputs, &turns);
        }
    }
    let short = winners
        .iter()
        .filter(|(_, w)| w.to_string().contains("\"fromShortTurn\":true"));
    assert!(short.count() > 300);
    let long: Vec<_> = outputs.extract_if(.., |(v, _)| v[0].is_array()).collect();
    compare("diarizer", outputs);
    compare("long", long);
    compare("winners", winners);
}

/// A case for the rule of the long turns, in the same list: its input is an array and not a text.
fn compare_later(cases: &mut Vec<(Vec<Value>, Value)>, turns: &[diarize::Heard]) {
    let own: Vec<diarize::Heard> = turns
        .iter()
        .filter(|t| diarize::long(turns).contains(&t.turn))
        .cloned()
        .collect();
    cases.push((vec![json!(turns)], json!(own)));
}

#[test]
fn names_after_a_new_run() {
    let mut random = Random(211);
    let mut cases = vec![];
    for _ in 0..6_000 {
        let voices = 1 + random.below(4);
        let mut at = 0;
        let old: Vec<carry::Said> = (0..random.below(12))
            .map(|_| {
                at += random.below(4) as i64 * 250;
                let start_ms = at;
                at += 500 + random.below(6) as i64 * 500;
                carry::Said {
                    start_ms,
                    end_ms: at,
                    label: (1 + random.below(voices)).to_string(),
                }
            })
            .collect();
        // The new run finds nearly the same texts, with other numbers, and sometimes another voice.
        let shift = random.below(voices);
        let wrong = [0, 9, 3][random.below(3)];
        let new: Vec<carry::Said> = old
            .iter()
            .map(|s| {
                let mut n: usize = s.label.parse().unwrap();
                if wrong > 0 && random.below(wrong) == 0 {
                    n += 1;
                }
                let move_by = random.below(3) as i64 * 200 - 200;
                carry::Said {
                    start_ms: s.start_ms + move_by,
                    end_ms: s.end_ms + move_by,
                    label: ((n + shift) % 5 + 1).to_string(),
                }
            })
            .collect();
        let some = |r: &mut Random, list: &[&str]| {
            let n = r.below(list.len() + 2);
            list.get(n).map(|s| (*s).to_owned())
        };
        let rows: Vec<carry::Row> = (1..=random.below(5))
            .map(|n| carry::Row {
                speaker_label: n.to_string(),
                display_name: some(&mut random, &["Ana", "Zoé", "Ana Lima", "Ângela", ""]),
                suggested_name: some(&mut random, &["Tom"]),
                suggested_evidence: None,
                suggested_kind: some(&mut random, &["name", "role"]),
                merged_into: some(&mut random, &["1", "2", "3"]),
                confirmed_at: (random.below(2) == 0).then_some(5),
                updated_at: 7,
            })
            .collect();
        let same = carry::same(&old, &new);
        let (kept, lost) = carry::carry(&rows, &same);
        cases.push((
            vec![json!(old), json!(new), json!(rows)],
            json!([same, kept, lost]),
        ));
    }
    compare("carry", cases);
}

/// `whatlang` against the library of the Electron app, on short texts of meetings. They need not agree.
/// The new one must not be worse.
#[test]
fn the_language_of_a_short_text() {
    let texts = [
        (
            "pt",
            "bom dia pessoal, vamos começar a reunião|eu acho que a gente pode deixar isso pra semana que vem|você consegue compartilhar a tela, por favor|o cliente pediu mais dois dias pra responder|tá, então fica combinado assim|não sei se todo mundo recebeu o convite|a gente precisa fechar o orçamento até sexta|alguém tem alguma dúvida antes de seguir|esse ponto ficou pendente da última vez|obrigado, gente, até amanhã",
        ),
        (
            "en",
            "good morning everyone, let's get started|I think we can leave that for next week|can you share your screen, please|the client asked for two more days to answer|okay, so that's what we agreed on|I'm not sure everyone got the invite|we need to close the budget by Friday|does anyone have a question before we move on|this point was left open last time|thanks everyone, see you tomorrow",
        ),
        (
            "es",
            "buenos días a todos, vamos a empezar la reunión|creo que podemos dejar eso para la semana que viene|puedes compartir la pantalla, por favor|el cliente pidió dos días más para responder|vale, entonces quedamos así|no sé si todos recibieron la invitación|tenemos que cerrar el presupuesto antes del viernes|alguien tiene alguna duda antes de seguir|este punto quedó pendente la última vez|gracias a todos, hasta mañana",
        ),
        (
            "fr",
            "bonjour à tous, on va commencer la réunion|je pense qu'on peut laisser ça pour la semaine prochaine|tu peux partager ton écran, s'il te plaît|le client a demandé deux jours de plus pour répondre|d'accord, alors on fait comme ça|je ne sais pas si tout le monde a reçu l'invitation|il faut boucler le budget avant vendredi|quelqu'un a une question avant de continuer|ce point est resté ouvert la dernière fois|merci à tous, à demain",
        ),
        (
            "de",
            "guten Morgen zusammen, wir fangen jetzt an|ich glaube, das können wir auf nächste Woche verschieben|kannst du bitte deinen Bildschirm teilen|der Kunde hat noch zwei Tage mehr verlangt|gut, dann machen wir das so|ich weiß nicht, ob alle die Einladung bekommen haben|wir müssen das Budget bis Freitag abschließen|hat noch jemand eine Frage, bevor wir weitermachen|dieser Punkt ist beim letzten Mal offen geblieben|danke an alle, bis morgen",
        ),
    ];
    let mut cases = vec![];
    for (own, list) in &texts {
        for text in list.split('|') {
            for (other, _) in &texts {
                if other != own {
                    // The first language is the wrong one, so that no answer is a wrong answer.
                    cases.push((vec![json!(text), json!([other, own])], json!(own)));
                }
            }
            cases.push((
                vec![json!(text), json!(["pt", "en", "es", "fr", "de"])],
                json!(own),
            ));
        }
    }
    let theirs = ask("tinyld", &cases);
    let good = theirs
        .iter()
        .zip(&cases)
        .filter(|(t, (_, own))| *t == own)
        .count();
    let mut wrong = vec![];
    for (values, own) in &cases {
        let among: Vec<String> = serde_json::from_value(values[1].clone()).unwrap();
        let found = language::detect(values[0].as_str().unwrap(), &among);
        if json!(found) != *own {
            wrong.push(format!("{} {} -> {found:?}", values[0], values[1]));
        }
    }
    let ours = cases.len() - wrong.len();
    println!(
        "language: {} cases, tinyld {good}, whatlang {ours}\n{}",
        cases.len(),
        wrong.join("\n")
    );
    assert!(
        ours >= good,
        "whatlang {ours}, tinyld {good} of {}",
        cases.len()
    );
}

/// What the voice detection prints, also broken.
#[test]
fn the_output_of_the_voice_detection() {
    let mut random = Random(151);
    let mut cases = vec![];
    for _ in 0..4_000 {
        let time = |r: &mut Random| match r.below(40) {
            0 => json!("1"),
            1 => json!(null),
            _ => json!(*r.pick(&[
                0.5,
                -0.5,
                -0.0,
                0.0,
                0.49999999999999994,
                1.5,
                2.5,
                7.0,
                1_000.25
            ])),
        };
        let all: Vec<Value> = (0..random.below(6))
            .map(|_| match random.below(60) {
                0 => json!(5),
                1 => json!({ "startMs": 1 }),
                _ => json!({ "startMs": time(&mut random), "endMs": time(&mut random), "x": 1 }),
            })
            .collect();
        let output = if random.below(50) == 0 {
            "{}".to_owned()
        } else {
            json!(all).to_string()
        };
        let own = diarize::speech(&output);
        cases.push((vec![json!(output)], json!(own)));
    }
    compare("vad", cases);
}
