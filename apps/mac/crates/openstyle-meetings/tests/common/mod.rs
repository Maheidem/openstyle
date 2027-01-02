#![allow(dead_code)] // each test file uses a part
//! Made input, and the same input for the TypeScript of the Electron app.

use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

/// The same numbers in each run, so a failure comes back.
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    pub fn pick<'t, T>(&mut self, from: &'t [T]) -> &'t T {
        &from[self.below(from.len())]
    }
    pub fn text(&mut self, words: usize) -> String {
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
pub fn ask(rule: &str, cases: &[(Vec<Value>, Value)]) -> Vec<Value> {
    ask_with("meetings.mjs", rule, cases)
}

/// `tool`: a file of `tools/electron-db`.
pub fn ask_with(tool: &str, rule: &str, cases: &[(Vec<Value>, Value)]) -> Vec<Value> {
    let tool = format!(
        "{}/../../tools/electron-db/{tool}",
        env!("CARGO_MANIFEST_DIR")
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
        // The reader of Node also ends a line at these two signs.
        let json = Value::Array(all).to_string();
        json.replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029")
            + "\n"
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
pub fn whole(value: &mut Value) {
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

pub fn compare(rule: &str, cases: Vec<(Vec<Value>, Value)>) {
    compare_with("meetings.mjs", rule, cases);
}

pub fn compare_with(tool: &str, rule: &str, mut cases: Vec<(Vec<Value>, Value)>) {
    let theirs = ask_with(tool, rule, &cases);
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
