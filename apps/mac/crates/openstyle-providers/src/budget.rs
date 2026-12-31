//! How much text fits in one call (`llm/token-budget.ts`, `stt/tokens.ts`).

use crate::{js, prompts::Prompt, re};

/// A high estimate of the tokens, in thirtieths for each UTF-16 unit.
pub fn estimate(text: &str) -> u32 {
    let sum: u32 = text
        .encode_utf16()
        .map(|c| match c {
            0x30..=0x39 => 30,
            0..0x80 => 10,
            0x80..=0x24f | 0x370..=0x6ff => 15,
            0xac00..=0xd7af | 0x1100..=0x11ff | 0x3130..=0x318f => 27,
            0x3040..=0x30ff | 0x3400..=0x9fff | 0xf900..=0xfaff => 24,
            _ => 30,
        })
        .sum();
    sum.div_ceil(30)
}

/// The room for the answer: about one and a half times the text.
pub fn answer(text: &str) -> u32 {
    let tokens = (js::len(text) as u32).div_ceil(4);
    ((tokens * 3).div_ceil(2) + 256).clamp(512, 8192)
}

/// `None` as the window: the size is not known, so there is no check.
pub fn fits(prompt: &Prompt, answer: u32, window: Option<u32>) -> bool {
    window.is_none_or(|w| 40 + estimate(&prompt.system) + estimate(&prompt.user) + answer <= w)
}

fn cut_once(text: &str) -> Vec<&str> {
    for separator in [
        re!(r"\n\s*\n", ""),
        re!(r"\n", ""),
        re!(r"(?<=[.!?…])\s+|(?<=[。！？])", ""),
        re!(r"\s+", ""),
    ] {
        let (mut out, mut last) = (vec![], 0);
        for m in separator.all(text) {
            if m.end() > last && m.end() < text.len() {
                out.push(&text[last..m.end()]);
                last = m.end();
            }
        }
        if last > 0 {
            out.push(&text[last..]);
            return out;
        }
    }
    let half = js::first(text, js::len(text).div_ceil(2)).len();
    vec![&text[..half], &text[half..]]
}

/// Cuts at paragraphs, else at lines, sentences and words. The parts together are the text.
pub fn split(text: &str, fits: &dyn Fn(&str) -> bool) -> Vec<String> {
    if fits(text) || text.chars().nth(1).is_none() {
        return vec![text.into()];
    }
    let (mut out, mut current) = (vec![], String::new());
    for part in cut_once(text) {
        if !current.is_empty() {
            let both = current.clone() + part;
            if fits(&both) {
                current = both;
                continue;
            }
            out.push(std::mem::take(&mut current));
        }
        if fits(part) {
            current = part.into();
        } else {
            out.extend(split(part, fits));
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// Joins the cleaned parts of one text. `None`: that call failed, so its raw text stays.
pub fn join(parts: &[String], cleaned: &[Option<String>]) -> String {
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        let text = js::trim(cleaned[i].as_deref().unwrap_or(part));
        out += text;
        if i + 1 < parts.len() && !text.is_empty() {
            let space = &part[part.trim_end_matches(js::is_space).len()..];
            out += match space {
                "" => "",
                s if s.contains('\n') => s,
                _ => " ",
            };
        }
    }
    out
}
