//! Measured parity: the TypeScript rules of the Electron app and the Rust rules get the same
//! texts and must give the same answers (tools/electron-db/parity.mjs). The texts are those of the
//! TypeScript tests, and made ones from the words that the rules look for. All are fictional.

use openstyle_providers::{
    bias, budget, http, language,
    pipeline::{self, Build, Input, Intensity, Llm, Stage},
    prompts::{self, Prompt, Target, Tones},
    stages::{self, Lang, contact, guard, layout, numbers, structure},
    text,
};
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn node(args: &[&str], input: &str) -> String {
    let tool = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/electron-db/parity.mjs"
    );
    let mut child = Command::new("node")
        .arg(tool)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("node");
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_owned();
    let write = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let out = child.wait_with_output().unwrap();
    write.join().unwrap().unwrap();
    assert!(out.status.success(), "run pnpm install first");
    String::from_utf8(out.stdout).unwrap()
}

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
}

const COMMON: &str = r#". , ! ? : ; - " ' … — 1. 2) 3 12 7:30 a.m. p. m. * • 😀 你好 이번 über naïve <think> </think> <fin> /tmp/a.txt sam@example.com https://a.io/x"#;
const EN: &str = "one two three four seven nine ten eleven twelve thirteen twenty thirty ninety hundred thousand million and a oh o zero point percent per cent dollars euros am pm o'clock at by march may december first second third twentieth thirtieth nineteen ninety new line paragraph dot com org uk slash underscore dash hyphen www example alex colon https um uh er no wait actually i i'm the of no-one this cables adapters notify support call tomorrow monday report terms: technical ship it is";
const ES: &str = "uno un una dos tres cinco siete nueve once dieciséis veinte veintidós treinta noventa y cien ciento doscientas quinientos mil millón millones por ciento coma dólares pesos a las la son media cuarto menos de enero marzo diciembre primero segundo tercero nueva línea punto aparte arroba com es barra guion bajo eh no espera mejor el los hola mañana reunión cables llamar";
const PT: &str = "um uma dois duas três cinco sete nove onze dezesseis vinte trinta noventa e cem cento duzentos quinhentas mil milhão milhões por cento vírgula reais dólares às as meia quinze de janeiro março dezembro primeiro segundo terceiro segunda-feira nova linha novo parágrafo ponto com br arroba barra underline traço hum não espera na verdade o os você amanhã reunião cabos ligar";

/// The date words of the guard stage.
const DATES: [&str; 3] = [
    "today tomorrow tonight yesterday monday tuesday wednesday thursday friday saturday sunday january february march april june july august september october november december",
    "hoy mañana ayer lunes martes miércoles jueves viernes sábado domingo enero febrero marzo abril mayo junio julio agosto septiembre octubre noviembre diciembre",
    "hoje amanhã ontem segunda terça quarta quinta sexta sábado domingo janeiro fevereiro março abril maio junho julho agosto setembro outubro novembro dezembro",
];
const FILLERS: &str =
    "um umm uh uhm erm er ah hmm mm mhm eh em mmm ehm hã hum ahn éh i i'm i'll i've i'd";

fn texts(random: &mut Random, count: usize) -> Vec<String> {
    let mut out: Vec<String> = serde_json::from_str(&node(&["corpus"], "")).unwrap();
    assert!(out.len() > 300, "the TypeScript tests have texts");
    let common: Vec<&str> = COMMON.split(' ').collect();
    let words = [EN, ES, PT].map(|w| w.split(' ').collect::<Vec<_>>());
    let spaces = [
        " ", " ", " ", " ", " ", " ", " ", ", ", ". ", "\n", "\n\n", "  ", "", "\u{a0}",
    ];
    for i in 0..count {
        let mut text = String::new();
        for _ in 0..random.below(14) + 1 {
            let list = if random.below(8) == 0 {
                &common
            } else {
                &words[i % 3]
            };
            let word = *random.pick(list);
            text += &match random.below(12) {
                0 => word.to_uppercase(),
                _ => word.into(),
            };
            text += random.pick(&spaces);
        }
        out.push(text);
    }
    // Counted lists: tasks and quantities.
    let counts = [EN, ES, PT].map(|w| w.split(' ').take(4).collect::<Vec<_>>());
    let items = "red pens,call sam,four big bags,pass it on,its lid,send the notes,cars,no ss boss,tres mesas,ligar já".split(',').collect::<Vec<_>>();
    let sequences = [
        "one two three four",
        "first second third",
        "uno dos tres cuatro",
        "primero segunda tercero",
        "um dois três quatro",
        "primeiro segunda terceiro",
    ];
    for i in 0..count / 10 {
        let mut text = random.pick(&counts[i % 3]).to_string();
        for word in sequences[i % 6].split(' ').take(2 + random.below(3)) {
            text += &format!(
                " {word}{} {}",
                random.pick(&["", "", ",", ":"]),
                random.pick(&items)
            );
        }
        out.push(text);
    }
    out.push(
        "open example dot com slash v1 slash users slash 7 slash files slash a slash b slash c"
            .into(),
    );
    for filler in FILLERS.split(' ') {
        out.extend([format!("{filler} so {filler}, go {filler}."), filler.into()]);
    }
    out
}

/// Sends all cases to the TypeScript rule and compares.
fn compare(rule: &str, cases: Vec<(Vec<Value>, Value)>) {
    let mut input = String::new();
    for (values, _) in &cases {
        let mut line = vec![json!(rule)];
        line.extend(values.iter().cloned());
        input += &format!("{}\n", Value::Array(line));
    }
    let out = node(&[], &input);
    let expected: Vec<&str> = out.lines().collect();
    assert_eq!(expected.len(), cases.len(), "{rule}");
    let wrong: Vec<String> = cases
        .iter()
        .zip(&expected)
        .filter(|((_, rust), e)| *rust != serde_json::from_str::<Value>(e).unwrap())
        .map(|((values, rust), e)| format!("{}\n  server: {e}\n  rust:   {rust}", json!(values)))
        .collect();
    println!("{rule}: {} cases, {} differ", cases.len(), wrong.len());
    assert!(
        wrong.is_empty(),
        "{rule}: {} of {} differ\n{}",
        wrong.len(),
        cases.len(),
        wrong[..wrong.len().min(8)].join("\n")
    );
}

const LANGS: [Option<Lang>; 4] = [Some(Lang::En), Some(Lang::Es), Some(Lang::Pt), None];

/// Each text with each language, or only one of them.
fn by_language(rule: &str, texts: &[String], f: impl Fn(&str, Option<Lang>) -> Value) {
    let cases = texts
        .iter()
        .flat_map(|t| LANGS.map(|l| (vec![json!(t), json!(l.map(Lang::code))], f(t, l))));
    compare(rule, cases.collect());
}

fn plain(rule: &str, texts: &[String], f: impl Fn(&str) -> Value) {
    compare(rule, texts.iter().map(|t| (vec![json!(t)], f(t))).collect());
}

fn owned(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn text_rules() {
    let mut random = Random(11);
    let texts = texts(&mut random, 4000);
    plain("sanitize", &texts, |t| json!(text::sanitize_transcript(t)));
    plain("collapse", &texts, |t| {
        json!(text::collapse_asr_line_breaks(t))
    });
    plain("normalize", &texts, |t| json!(text::normalize(t)));
    // Half of the words, so that the share of vocabulary in a text takes many values.
    let terms: Vec<String> = [EN, ES, PT]
        .join(" ")
        .split(' ')
        .step_by(2)
        .map(Into::into)
        .collect();
    for rule in ["is_leak", "strip_leak"] {
        let cases = texts.iter().map(|t| {
            let own = match rule {
                "is_leak" => json!(text::is_vocab_leak(t, &terms)),
                _ => json!(text::strip_vocab_leak(t, &terms)),
            };
            (vec![json!(t), json!(terms)], own)
        });
        compare(rule, cases.collect());
    }
    // A text against a changed copy of itself, and against another text.
    let pairs = texts.iter().enumerate().map(|(i, t)| {
        let other = if i % 2 == 0 {
            t.replace(" two ", " 2 ")
                .replace("um ", "")
                .replace(" de", ", de")
        } else {
            texts[(i + 1) % texts.len()].clone()
        };
        (
            vec![json!(t), json!(other)],
            json!(text::count_fixes(t, Some(&other))),
        )
    });
    compare("fixes", pairs.collect());
}

#[test]
fn code_stages() {
    let mut random = Random(23);
    let texts = texts(&mut random, 6000);
    plain("contact", &texts, |t| json!(contact::contact_info(t)));
    by_language("numbers", &texts, |t, l| {
        json!(numbers::spoken_numbers(t, l))
    });
    by_language("light", &texts, |t, l| json!(layout::light_format(t, l)));
    by_language("lines", &texts, |t, l| {
        json!(structure::split_line_commands(t, l))
    });
    by_language("counted", &texts, |t, l| {
        structure::split_counted_list(t, l).map_or(
            Value::Null,
            |c| json!({ "leadIn": c.lead_in, "items": c.items }),
        )
    });
    plain("contact_end", &texts, |t| json!(layout::contact_end(t)));
    let next = |i: usize| &texts[(i + 1) % texts.len()];
    let pairs = |f: &dyn Fn(&str, &str, Option<Lang>) -> Value| -> Vec<(Vec<Value>, Value)> {
        texts
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let l = LANGS[i % 4];
                let list = format!("{t}\n1. {}\n * x", next(i));
                (
                    vec![json!(list), json!(next(i)), json!(l.map(Lang::code))],
                    f(&list, next(i), l),
                )
            })
            .collect()
    };
    // One word of each kind is lost at a time.
    let dates = DATES.iter().zip(LANGS).flat_map(|(words, l)| {
        words.split(' ').flat_map(move |w| {
            [(format!("{w}, 12 x"), "x 12"), (format!("x {w}"), w)].map(|(a, b)| {
                let values = vec![json!(a), json!(b), json!(l.map(Lang::code))];
                (values, json!(guard::lost(&a, b, l)))
            })
        })
    });
    let mut lost = pairs(&|a, b, l| json!(guard::lost(a, b, l)));
    lost.extend(dates);
    compare("lost", lost);
    compare(
        "markers",
        pairs(&|a, b, l| json!(layout::list_markers(a, b, l))),
    );
    let short = texts
        .iter()
        .map(|t| (vec![json!(t), json!(t)], json!(layout::fragments(t, t))));
    compare("fragments", short.collect());
    let parts = texts.chunks(3).map(|c| {
        let separators = ["\n\n", "\n"];
        (
            vec![json!(c), json!(separators)],
            json!(structure::join_parts(c, &separators)),
        )
    });
    compare("join_parts", parts.collect());
    let lists = texts.chunks(3).map(|c| {
        (
            vec![json!(c[0]), json!(c)],
            json!(structure::format_counted_list(&c[0], c)),
        )
    });
    compare("format_list", lists.collect());
}

#[test]
fn languages_and_vocabulary() {
    let mut random = Random(37);
    let texts = texts(&mut random, 2000);
    let settings = [
        None,
        Some(""),
        Some("[]"),
        Some(r#"["pt","en"]"#),
        Some(r#"[" PT ","auto","pt","en","es","de","fr","it"]"#),
        Some("en"),
        Some("{}"),
        Some("3"),
        Some("auto"),
    ];
    let mut cases = vec![];
    for new in settings {
        for old in [None, Some(""), Some("es"), Some("auto")] {
            cases.push((
                vec![json!(new), json!(old)],
                json!(language::stored_languages(new, old)),
            ));
        }
    }
    compare("stored_languages", cases);
    let sets = [
        owned(&[]),
        owned(&["pt"]),
        owned(&["en", "pt"]),
        owned(&["en", "es", "pt-BR"]),
        owned(&["en", "de"]),
        owned(&["zh-Hans", "xx"]),
    ];
    let pins = [
        None,
        Some(""),
        Some("pt"),
        Some(" PT "),
        Some("de"),
        Some("english"),
    ];
    let (mut all, mut one) = (vec![], vec![]);
    for set in &sets {
        for pin in pins {
            let values = vec![json!(pin), json!(set)];
            all.push((values.clone(), json!(language::effective(pin, set))));
            one.push((values, json!(language::pinned(pin, set))));
        }
    }
    compare("effective", all);
    compare("pinned", one);
    let names = [
        "en",
        "EN",
        "English",
        "pt_BR",
        "en-US",
        "Cantonese",
        "xx",
        "",
        " portuguese ",
        "zh-hans",
        "norwegian",
        "no",
        "uk",
        "auto",
        "e1",
    ];
    compare(
        "iso",
        names
            .iter()
            .map(|n| (vec![json!(n)], json!(language::iso(n))))
            .collect(),
    );
    let models = [
        ("qwen3-1.7b-8bit", "qwen3-asr"),
        ("parakeet-tdt-0.6b-v3", "parakeet"),
        ("cohere-transcribe-2.0-8bit", "cohere-asr-v2"),
    ];
    let mut cases = vec![];
    for (model, family) in models {
        for name in names {
            cases.push((
                vec![json!(model), json!(name)],
                json!(language::for_mlx(Some(family), Some(name))),
            ));
        }
    }
    compare("for_mlx", cases);
    let mut cases = vec![];
    for t in &texts {
        for set in &sets {
            let (lang, llm) = stages::language_of(t, set);
            cases.push((
                vec![json!(t), json!(set)],
                json!([lang.map(Lang::code), llm]),
            ));
        }
    }
    compare("language_of", cases);

    let addresses = [
        "http://localhost:8123",
        "http://127.0.0.1:8123/v1/",
        " HTTPS://Example.com/Proxy/v1/models ",
        "http://[::1]:80",
        "https://a.io:443/x//",
        "http://a.io/v1x",
        "http://10.0.0.2:1234/v1/audio/transcriptions",
    ];
    let cases = |f: &dyn Fn(&str) -> Value| addresses.map(|a| (vec![json!(a)], f(a))).into();
    compare("server_base", cases(&|a| json!(http::server_base(a))));
    compare("server_key", cases(&|a| json!(http::server_key(a))));

    // Short and long vocabularies, longest term first as in the app.
    let mut lists = vec![vec![], owned(&["", " "]), owned(&["Ana", "ana ", "Ánа"])];
    for size in [3, 40, 120, 700] {
        let mut list: Vec<String> = (0..size)
            .map(|i| texts[(i * 7) % texts.len()].replace('😀', ""))
            .collect();
        list.sort_by_key(|t| std::cmp::Reverse(t.chars().count()));
        lists.push(list);
        lists.push((0..size).map(|i| format!("Term {i} número")).collect());
    }
    let mut cases = vec![];
    for provider in [
        "openai",
        "groq",
        "local-whisper",
        "local-mlx",
        "server",
        "unknown",
    ] {
        for list in &lists {
            cases.push((
                vec![json!(provider), json!(list)],
                json!(bias::prompt(provider, list)),
            ));
        }
    }
    compare("bias", cases);
    let long: Vec<String> = texts
        .chunks(9)
        .map(|c| c.join(" ").replace('😀', ""))
        .collect();
    let mut cases = vec![];
    for (i, t) in long.iter().enumerate() {
        let terms =
            bias::prompt(["openai", "server"][i % 2], &lists[3 + i % 8]).unwrap_or_default();
        cases.push((
            vec![json!(terms), json!(t)],
            json!(bias::combine(&terms, t)),
        ));
    }
    compare("combine", cases);
    let sent = [
        None,
        Some("Terms: a, b."),
        Some("Technical terms: c"),
        Some("x terms: y"),
    ];
    compare(
        "sent_terms",
        sent.map(|s| (vec![json!(s)], json!(bias::sent_terms(s))))
            .into(),
    );
}

#[test]
fn token_budget() {
    let mut random = Random(41);
    let texts = texts(&mut random, 3000);
    plain("estimate", &texts, |t| json!(budget::estimate(t)));
    let long: Vec<String> = texts.chunks(40).map(|c| c.join("\n")).collect();
    plain("answer", &long, |t| json!(budget::answer(t)));
    let mut cases = vec![];
    for t in texts.iter().chain(&long).filter(|t| !t.contains('😀')) {
        for max in [4, 30, 300] {
            cases.push((
                vec![json!(t), json!(max)],
                json!(budget::split(t, &|p| budget::estimate(p) <= max)),
            ));
        }
    }
    compare("split", cases);
    let parts = texts.chunks(4).map(|c| {
        let cleaned: Vec<Option<String>> = c
            .iter()
            .enumerate()
            .map(|(i, t)| (i % 3 != 0).then(|| t.to_uppercase()))
            .collect();
        (
            vec![json!(c), json!(cleaned)],
            json!(budget::join(c, &cleaned)),
        )
    });
    compare("join", parts.collect());
}

const PERSONAL: [&str; 4] = ["off", "casual", "very_casual", "polished"];

fn tones(i: usize) -> (Tones, Target, bool, Value) {
    let pick = |list: &[&str], i: usize| list[i % list.len()].to_owned();
    let tones = Tones {
        personal: pick(&PERSONAL, i),
        work: pick(&["direct", "off", "friendly", "formal"], i / 2),
        email: pick(&["casual", "warm", "off", "formal"], i / 3),
        overall: pick(&["neutral", "off", "casual", "professional"], i / 5),
    };
    let (target, name) = [
        (Target::Overall, "overall"),
        (Target::Personal, "personal"),
        (Target::Work, "work"),
        (Target::Email, "email"),
    ][(i / 4) % 4];
    let discord = i.is_multiple_of(3) && target == Target::Personal;
    let value = json!({
        "target": name, "discord": discord, "personal": tones.personal,
        "work": tones.work, "email": tones.email, "overall": tones.overall,
    });
    (tones, target, discord, value)
}

fn prompt(p: Prompt) -> Value {
    json!({ "system": p.system, "prompt": p.user })
}

#[test]
fn prompts_and_targets() {
    let sets = [
        owned(&[]),
        owned(&["auto"]),
        owned(&["pt-BR"]),
        owned(&["zh_CN"]),
        owned(&["en", "xx"]),
        owned(&["xx"]),
    ];
    let (mut cleanup, mut polish, mut tone, mut custom) = (vec![], vec![], vec![], vec![]);
    for i in 0..96 {
        let set = &sets[i % sets.len()];
        let (t, target, discord, options) = tones(i);
        let block = t.block(target, discord);
        let values = vec![json!("olá \"x\""), json!(set)];
        cleanup.push((values.clone(), prompt(prompts::cleanup("olá \"x\"", set))));
        polish.push((values.clone(), prompt(prompts::polish("olá \"x\"", set))));
        let own = block
            .as_ref()
            .map_or(Value::Null, |b| prompt(prompts::tone("olá \"x\"", set, b)));
        tone.push(([values, vec![options.clone()]].concat(), own));
        let text = [None, Some(""), Some("  Fix it. ")][i % 3];
        custom.push((
            vec![json!("a"), json!(text), json!(set), options],
            prompt(prompts::custom("a", text, block.as_ref(), set)),
        ));
    }
    compare("cleanup_prompt", cleanup);
    compare("polish_prompt", polish);
    compare("tone_prompt", tone);
    compare("custom_prompt", custom);

    let contexts = [
        None,
        Some(""),
        Some("not json discord"),
        Some("{}"),
        Some(r#"{"app":" Slack "}"#),
        Some(r#"{"app":"Discord"}"#),
        Some(r#"{"app":"Safari","url":"https://mail.google.com/x"}"#),
        Some(r#"{"app":"Chrome","windowTitle":"Gmail - Discord"}"#),
        Some(r#"{"app":"Notes","title":"WhatsApp"}"#),
        Some(r#"{"app":"Code"}"#),
        Some(r#"{"app":"Hey","url":""}"#),
    ];
    let rules = [
        None,
        Some("x"),
        Some(r#"[{"match":"CODE","label":"Code","kind":"app","destination":"work"}]"#),
        Some(
            r#"[{"match":"discord","label":"D","kind":"site","destination":"personal"},{"match":"mail","label":"M","kind":"site","destination":"overall"}]"#,
        ),
        Some(r#"[{"match":" ","label":"D","kind":"site","destination":"work"}]"#),
        Some(r#"[{"match":"slack","label":"D","kind":"nope","destination":"work"}]"#),
    ];
    let mut cases = vec![];
    for context in contexts {
        for rule in rules {
            let (target, discord) = prompts::target(context, rule);
            let name = format!("{target:?}").to_lowercase();
            cases.push((vec![json!(context), json!(rule)], json!([name, discord])));
        }
    }
    compare("target", cases);
}

/// The same fixed rule as `model` in parity.mjs.
struct Model;

impl Llm for Model {
    async fn call(&self, stage: Stage, text: &str, _: Build<'_>) -> Option<String> {
        let length = text.encode_utf16().count();
        let words: Vec<&str> = text.split(' ').collect();
        if length.is_multiple_of(7) {
            None
        } else if stage == Stage::Cleanup {
            Some(format!("{text}."))
        } else if length.is_multiple_of(3) {
            Some(words[1..].join(" "))
        } else {
            Some(words.join("  "))
        }
    }
}

#[tokio::test]
async fn whole_pipeline() {
    let mut random = Random(53);
    let sets = [
        owned(&[]),
        owned(&["en"]),
        owned(&["en", "es", "pt"]),
        owned(&["pt"]),
        owned(&["de"]),
    ];
    let mut cases = vec![];
    for (i, t) in texts(&mut random, 6000).iter().enumerate() {
        let (intensity, name) = [
            (Intensity::Low, "low"),
            (Intensity::Medium, "medium"),
            (Intensity::High, "high"),
        ][i % 3];
        let (tone, target, discord, options) = tones(i);
        let set = &sets[i % sets.len()];
        let block = tone.block(target, discord);
        let input = Input {
            raw: t,
            intensity,
            tone: block.as_ref(),
            languages: set,
        };
        let own = pipeline::run(input, Some(&Model)).await;
        cases.push((vec![json!(t), json!(name), json!(set), options], json!(own)));
    }
    compare("pipeline", cases);
}

#[test]
fn generated_files_are_current() {
    let out = Command::new("node")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/electron-db/export.mjs"
        ))
        .arg("--check")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn hints_of_each_engine() {
    use bias::Hint;
    let mut random = Random(77);
    let words: Vec<&str> = [EN, ES, PT].iter().flat_map(|w| w.split(' ')).collect();
    let models = [
        ("deepgram", "deepgram/nova-3"),
        ("deepgram", "nova-2-general"),
        ("deepgram", "base"),
        ("elevenlabs", "elevenlabs/scribe_v2"),
        ("elevenlabs", "scribe_v1"),
        ("soniox", "soniox/stt-rt-v5"),
        ("local-coreml", "local-coreml/parakeet-tdt-0.6b-v3-coreml"),
        ("local-coreml", "cohere-2-nano-coreml"),
        ("local-coreml", "unknown"),
        ("openai", "openai/gpt-transcribe"),
        ("server", "server/s/m"),
    ];
    let mut cases = vec![];
    for i in 0..1100 {
        let (provider, model) = models[i % models.len()];
        let count = [0, 3, 30, 130, 700][random.below(5)];
        let mut term = || -> String {
            let n = random.below(9) + 1;
            (0..n)
                .map(|_| *random.pick(&words))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let terms: Vec<String> = (0..count).map(|_| term()).collect();
        let (live, notes) = (i % 2 == 0, (i % 3 == 0).then_some("Ana: a person"));
        let own = match bias::hint(provider, model, &terms, live, notes) {
            None => Value::Null,
            Some(Hint::Prompt(text)) => json!({ "kind": "prompt", "text": text }),
            Some(Hint::Keyterms(t)) => json!({ "kind": "deepgram-keyterms", "terms": t }),
            Some(Hint::Keywords(t)) => json!({ "kind": "deepgram-keywords", "terms": t }),
            Some(Hint::Scribe(t)) => json!({ "kind": "elevenlabs-keyterms", "terms": t }),
            Some(Hint::CoreMl(t)) => json!({ "kind": "coreml-vocab", "terms": t }),
            Some(Hint::Soniox { terms, notes: None }) => {
                json!({ "kind": "soniox-context", "terms": terms })
            }
            Some(Hint::Soniox { terms, notes }) => {
                json!({ "kind": "soniox-context", "terms": terms, "text": notes })
            }
        };
        let input = vec![
            json!(provider),
            json!(model),
            json!(terms),
            json!(live),
            json!(notes),
        ];
        cases.push((input, own));
    }
    compare("hint", cases);
}

#[test]
fn server_models_and_settings() {
    use openstyle_providers::servers::{self, Kind};
    let names = "Qwen3-ASR-1.7B whisper-large-v3 nomic-embed-text bge-m3 gte_small e5 jina-reranker-v2 kokoro-82m my-text-to-speech bark markitdown llama-4 gpt-4o-transcribe voxtral-mini embark asrx org/parakeet.tdt wav2vec2-base speech-to-text MiniLM-L6 tts-1 bge-reranker-v2 orpheus/whisper";
    let names: Vec<String> = names.split(' ').map(Into::into).collect();
    plain("kind", &names, |id| {
        json!(match servers::kind_of_name(id) {
            Kind::Speech => "speech",
            Kind::Llm => "llm",
            Kind::Embedding => "embedding",
            Kind::Rerank => "rerank",
            Kind::Tts => "tts",
            Kind::Other => "other",
            Kind::Unknown => "unknown",
        })
    });

    let rule = |m: &str, label: &str, kind: &str, to: &str| json!({ "match": m, "label": label, "kind": kind, "destination": to, "more": 1 });
    let long = "x".repeat(121);
    let rules = [
        json!([]),
        json!({}),
        json!([rule(" Slack ", " Slack ", "app", "work")]),
        json!([
            rule("a", "A", "app", "work"),
            rule("mail.x", "M", "site", "email")
        ]),
        json!([rule("", "A", "app", "work")]),
        json!([rule("a", " ", "app", "work")]),
        json!([rule("a", "A", "tab", "work")]),
        json!([rule("a", "A", "app", "home")]),
        json!([rule(&long, "A", "app", "work")]),
        json!([rule(&long[1..], "A", "app", "work")]),
        json!([{ "match": "a", "label": "A", "kind": "app" }]),
        json!(vec![rule("a", "A", "app", "overall"); 200]),
        json!(vec![rule("a", "A", "app", "overall"); 201]),
    ];
    let mut values: Vec<String> = rules.iter().map(Value::to_string).collect();
    values.push("no json".into());
    let list = |t: &str| json!(prompts::rules(t).unwrap_or_default());
    plain("app_rules", &values, list);
    let words = "clean verbatim low medium high custom polished casual very_casual off direct friendly formal warm neutral professional 0 1 3650 3651 007 -1 1.5 99999999999 Low";
    values.extend(words.split(' ').map(Into::into));
    values.extend(["", " ", " 30 ", "3 0"].map(Into::into));
    values.extend([20_000, 20_001].map(|n| "é".repeat(n)));
    let preset = |id: &str, name: &str, size: usize| json!({ "id": id, "name": name, "params": { "stop": "s".repeat(size) }, "createdAt": "a", "updatedAt": "b" });
    let presets = |all: Vec<Value>| json!({ "presets": all });
    let own = [
        json!({ "provider": "a", "model_id": "b" }),
        json!({ "provider": "a", "model_id": "b", "model_name": "c" }),
        json!({ "provider": "a", "model_id": "b", "model_name": 5 }),
        json!({ "provider": "a", "model_id": "b", "model_name": null }),
        json!({ "provider": "a", "model_id": "" }),
        json!(["a"]),
        json!([""]),
        json!([1]),
        json!(vec!["a"; 200]),
        json!(vec!["a"; 201]),
        presets(vec![]),
        presets(vec![preset("user_1", "One", 5)]),
        presets(vec![preset("other", "One", 5)]),
        presets(vec![preset("user_1", "", 5)]),
        presets(vec![preset("user_1", &"n".repeat(60), 5)]),
        presets(vec![preset("user_1", &"n".repeat(61), 5)]),
        presets(vec![preset("user_1", "Big", 8181)]),
        presets(vec![preset("user_1", "Big", 8182)]),
        presets(vec![preset("user_1", "One", 5); 50]),
        presets(vec![preset("user_1", "One", 5); 51]),
        json!({ "presets": [{ "id": "user_1", "name": "One", "params": [] }] }),
    ];
    values.extend(own.iter().map(Value::to_string));
    values.extend([64, 65, 100, 101, 4000, 4001].map(|n| "x".repeat(n)));
    let some = [
        "true",
        "false",
        "29",
        "30",
        "3600",
        "3601",
        " 60 ",
        "two\nlines",
        "Control+Alt+K",
        "é",
        "\t",
    ];
    values.extend(some.map(Into::into));
    let keys = "asr_transcript_mode cleanup_intensity cleanup_custom_prompt cleanup_personal_tone cleanup_work_tone cleanup_email_tone cleanup_overall_tone cleanup_app_assignments history_retention_days languages constructor owner_name meeting_summary_instructions meeting_summary_timeout_seconds meeting_enhance_timeout_seconds meeting_stt_model chat_hotkey chat_auto_allow_folders llm_parameter_presets calendar_enabled mcp_enabled meeting_auto_title meeting_chat_enabled meeting_enhance_auto_run meeting_project_memory";
    let mut cases = vec![];
    for key in keys.split(' ') {
        for value in &values {
            let own = json!(servers::setting_fault(key, value));
            cases.push((vec![json!(key), json!(value)], own));
        }
    }
    compare("setting", cases);
}
