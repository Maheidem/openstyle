//! Spoken addresses, file names and paths in their written form (`stages/contact.ts`).

use crate::{js::Re, re};
use std::sync::LazyLock;

const WEB: &str =
    "com|org|net|io|dev|ai|app|co|uk|us|es|mx|ar|cl|br|de|fr|it|cn|jp|edu|gov|info|me|tv";
const FILES: &str = "txt|pdf|md|json|csv|ts|js|py|html|docx|xlsx|pptx|png|jpg|zip|yaml|yml|sh|log";
const DOT: &str = r"(?:\s+(?:dot|punto|ponto)\s+)";
const AT: &str = r"(?:\s+(?:at|arroba)\s+|\s*@\s*)";
const ATOM: &str = r"[A-Za-z0-9][A-Za-z0-9_\-]*";
/// A correction inside an address: "a@b.com no wait b.org".
const CUE: &str = "(?:no wait|wait no|no espera|espera no|actually no|no actually|actually|i mean|sorry|wait|no|en realidad no|en realidad|mejor|perd[oó]n|n[aã]o espera|espera n[aã]o|na verdade|ali[aá]s|quer dizer|n[aã]o)";

struct Rules {
    underscore: Re,
    dash: Re,
    email: Re,
    domain: Re,
    email_fix: Re,
    domain_fix: Re,
}

static RULES: LazyLock<Rules> = LazyLock::new(|| {
    let re = |pattern: String| Re::new(&pattern, "iu");
    let last = format!("(?:{WEB}|{FILES})");
    Rules {
        underscore: re(format!(
            r"({ATOM})\s+(?:underscore|gui[oó]n bajo|underline|sublinhado)\s+({ATOM})"
        )),
        dash: re(format!(
            r"({ATOM})\s+(?:dash|hyphen|gui[oó]n|tra[cç]o|h[ií]fen)\s+({ATOM})(?={DOT})"
        )),
        email: re(format!(
            r"(?<![A-Za-z0-9.@])({ATOM}(?:{DOT}{ATOM})*){AT}({ATOM}(?:{DOT}{ATOM})*{DOT}{last})(?![A-Za-z0-9])"
        )),
        domain: re(format!(
            r"(?<![A-Za-z0-9@])({ATOM}(?:{DOT}{ATOM})*{DOT}{last})(?![A-Za-z0-9])"
        )),
        email_fix: re(format!(
            r"([A-Za-z0-9._\-]+)@([A-Za-z0-9\-]+(?:\.[A-Za-z0-9\-]+)+)[,.]?\s*{CUE}[,.]?\s+(?:(?:to|a|al)\s+)?([A-Za-z0-9\-]+(?:\.[A-Za-z0-9\-]+)+)(?![A-Za-z0-9@])"
        )),
        domain_fix: re(format!(
            r"(?<![@A-Za-z0-9])([A-Za-z0-9\-]+(?:\.[A-Za-z0-9\-]+)+)[,.]?\s*{CUE}[,.]?\s+([A-Za-z0-9\-]+(?:\.[A-Za-z0-9\-]+)+)(?![A-Za-z0-9@])"
        )),
    }
});

fn dots(text: &str) -> String {
    re!(DOT, "iu").replace_all(text, |_| ".".into())
}

pub fn contact_info(text: &str) -> String {
    let rules = &*RULES;
    let mut out = re!(
        r"\b(https?)\s+(?:colon|dos puntos|dois pontos)\s+(?:slash|barra)\s+(?:slash|barra)\s*",
        "iu"
    )
    .replace_all(text, |g| format!("{}://", g.get(1).to_lowercase()));
    for _ in 0..4 {
        let join =
            |mark: char| move |g: &crate::js::Groups| format!("{}{mark}{}", g.get(1), g.get(2));
        out = rules.underscore.replace_all(&out, join('_'));
        out = rules.dash.replace_all(&out, join('-'));
    }
    out = rules.email.replace_all(&out, |g| {
        // "meet me at example dot com" is no address.
        const STOP: &str =
            "me us him her them you it i we home work look is are was be meet arrive leave office";
        let name = g.get(1);
        let first = re!(r"\s+", "").split(name)[0].to_lowercase();
        if STOP.split(' ').any(|s| s == first) {
            return g.get(0).into();
        }
        format!("{}@{}", dots(name), dots(g.get(2))).to_lowercase()
    });
    out = rules.domain.replace_all(&out, |g| {
        // A country code that is also a word needs "www" or a second dot: "no ponto de ônibus".
        const WORDS: &str = "de es it me us co ar cl br mx fr ai tv uk cn jp";
        let joined = dots(g.get(0));
        let parts: Vec<String> = joined.split('.').map(str::to_lowercase).collect();
        let end = parts.last().map_or("", String::as_str);
        if WORDS.split(' ').any(|w| w == end) && parts.len() < 3 && parts[0] != "www" {
            return g.get(0).into();
        }
        // A web name is lower case. A file name keeps its case.
        if WEB.split('|').any(|w| w == end) {
            joined.to_lowercase()
        } else {
            joined
        }
    });
    out = rules
        .email_fix
        .replace_all(&out, |g| format!("{}@{}", g.get(1), g.get(3)));
    out = rules.domain_fix.replace_all(&out, |g| g.get(2).into());
    for _ in 0..6 {
        out = re!(
            r"((?:https?:\/\/)?[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+(?:\/[A-Za-z0-9_.-]+)*)\s+(?:slash|barra)\s+([A-Za-z0-9_.-]+)",
            "iu"
        )
        .replace_all(&out, |g| format!("{}/{}", g.get(1), g.get(2)));
    }
    re!(
        r"(^|[\s(])((?:(?:slash|barra)\s+[A-Za-z0-9_.-]+\s*){2,})",
        "iu"
    )
    .replace_all(&out, |g| {
        let path = g.get(2);
        let written: String = re!(r"\s*(?:slash|barra)\s+", "i")
            .split(crate::js::trim(path))
            .into_iter()
            .filter(|p| !p.is_empty())
            .map(|p| format!("/{}", crate::js::trim(p)))
            .collect();
        let space = if re!(r"\s$", "").test(path) { " " } else { "" };
        format!("{}{written}{space}", g.get(1))
    })
}
