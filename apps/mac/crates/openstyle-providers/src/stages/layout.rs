//! Light format, list marks, the end of an address, and short fragments (`stages/layout.ts`).

use super::Lang;
use crate::{
    js::{capital, trim},
    re,
};

/// The text of low intensity, and of a cleanup call that failed: no filler sounds, capitals at the
/// start of sentences, and an end mark. It adds no commas.
pub fn light_format(text: &str, lang: Option<Lang>) -> String {
    let mut out = match lang {
        None => text.to_owned(),
        Some(Lang::En) => {
            let out = re!(
                r"(?<![\p{L}'])(?:um+|uh+|uhm+|erm+|er|ah+|hmm+|mm+)(?![\p{L}'])[,.]?\s*",
                "iu"
            )
            .remove_all(text);
            re!(r"(?<![\p{L}'])i(?=(?:'(?:m|ll|ve|d))?(?![\p{L}]))", "u")
                .replace_all(&out, |_| "I".into())
        }
        Some(Lang::Es) => re!(
            r"(?<![\p{L}])(?:eh+|em+|mmm+|ehm+)(?![\p{L}])[,.]?\s*",
            "iu"
        )
        .remove_all(text),
        Some(Lang::Pt) => re!(
            r"(?<![\p{L}])(?:hã+|hum+|ahn+|uhm+|éh+)(?![\p{L}])[,.]?\s*",
            "iu"
        )
        .remove_all(text),
    };
    let lines: Vec<String> = out
        .split('\n')
        .map(|line| {
            let line = re!(r"[ \t]+", "").replace_all(line, |_| " ".into());
            re!(r"(^|[.!?]\s+)(\p{Ll})", "u").replace_all(trim(&line), |g| {
                format!("{}{}", g.get(1), capital(g.get(2)))
            })
        })
        .collect();
    out = trim(&lines.join("\n")).into();
    if !out.is_empty() && !re!(r"[.!?:…;,]$", "u").test(&out) {
        out.push('.');
    }
    out
}

/// True when the person counted: two or more counting words.
fn counts_items(raw: &str, lang: Option<Lang>) -> bool {
    let cues = match lang {
        None => return true,
        Some(Lang::En) => [
            re!(r"\bone\b", "i"),
            re!(r"\btwo\b", "i"),
            re!(r"\bthree\b", "i"),
            re!(r"\bfirst(ly)?\b", "i"),
            re!(r"\bsecond(ly)?\b", "i"),
            re!(r"\bthird(ly)?\b", "i"),
        ],
        Some(Lang::Es) => [
            re!(r"\buno\b", "i"),
            re!(r"\bdos\b", "i"),
            re!(r"\btres\b", "i"),
            re!(r"\bprimero\b", "i"),
            re!(r"\bsegundo\b", "i"),
            re!(r"\btercero\b", "i"),
        ],
        Some(Lang::Pt) => [
            re!(r"(?<![\p{L}])um(?![\p{L}])", "iu"),
            re!(r"(?<![\p{L}])dois(?![\p{L}])", "iu"),
            re!(r"(?<![\p{L}])três(?![\p{L}])", "iu"),
            re!(r"(?<![\p{L}])primeiro(?![\p{L}])", "iu"),
            re!(r"(?<![\p{L}])segundo(?![\p{L}])", "iu"),
            re!(r"(?<![\p{L}])terceiro(?![\p{L}])", "iu"),
        ],
    };
    cues.iter().filter(|cue| cue.test(raw)).count() >= 2
}

/// A numbered list becomes bullets when the person did not count the items.
pub fn list_markers(text: &str, raw: &str, lang: Option<Lang>) -> String {
    let dash = |g: &crate::js::Groups| format!("{}- ", g.get(1));
    let text = re!(r"^(\s*)[*•]\s+", "m").replace_all(text, dash);
    if !re!(r"^\s*\d+\.\s", "m").test(&text) || counts_items(raw, lang) {
        return text;
    }
    re!(r"^(\s*)\d+\.\s+", "m").replace_all(&text, dash)
}

/// A period right after an address, path or file name reads as part of it.
pub fn contact_end(text: &str) -> &str {
    let Some(m) = re!(r"(\S+)\.$", "u").find(text) else {
        return text;
    };
    let word = &text[m.group(1).expect("in each match")];
    let address = re!(r"@|:\/\/|^www\.|^\/|\.[a-z][a-z0-9]{1,4}$", "i").test(word);
    if address && re!(r"[a-z0-9/]$", "i").test(word) {
        return &text[..text.len() - 1];
    }
    text
}

/// Three words or less are no sentence, so they have no period. With a digit they are.
pub fn fragments(text: &str, raw: &str) -> String {
    let words = re!(r"\S+", "").count(raw);
    if words > 3 || text.contains('\n') || re!(r"\d", "").test(text) {
        return text.into();
    }
    let body = text.strip_suffix('.').unwrap_or(text);
    if re!(r"[.!?]", "").test(body) {
        text
    } else {
        body
    }
    .into()
}
