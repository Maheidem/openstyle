//! An answer of the polish or tone stage must keep numbers, addresses, paths and date words.

use super::Lang;
use crate::re;

fn dates(text: &str, lang: Option<Lang>) -> Vec<String> {
    let words = match lang {
        None => return vec![],
        Some(Lang::En) => re!(
            r"\b(today|tomorrow|tonight|yesterday|monday|tuesday|wednesday|thursday|friday|saturday|sunday|january|february|march|april|june|july|august|september|october|november|december)\b",
            "iu"
        ),
        Some(Lang::Es) => re!(
            r"(?<![\p{L}])(hoy|mañana|ayer|lunes|martes|miércoles|jueves|viernes|sábado|domingo|enero|febrero|marzo|abril|mayo|junio|julio|agosto|septiembre|octubre|noviembre|diciembre)(?![\p{L}])",
            "iu"
        ),
        Some(Lang::Pt) => re!(
            r"(?<![\p{L}])(hoje|amanhã|ontem|segunda|terça|quarta|quinta|sexta|sábado|domingo|janeiro|fevereiro|março|abril|maio|junho|julho|agosto|setembro|outubro|novembro|dezembro)(?![\p{L}])",
            "iu"
        ),
    };
    words
        .matches(text)
        .iter()
        .map(|w| w.to_lowercase())
        .collect()
}

/// What `before` has and `after` lost. Empty: the answer is safe.
pub fn lost(before: &str, after: &str, lang: Option<Lang>) -> Vec<String> {
    // A list number is layout and not a fact.
    let body = re!(r"^(\s*)\d+[.)]\s", "m").replace_all(before, |g| g.get(1).into());
    let facts = re!(
        r"[^\s@]+@[^\s@]+\.[a-z]{2,}|https?:\/\/\S+|(?:\/[\w.-]+){2,}|\d[\d,.:-]*\d|\d",
        "iu"
    )
    .matches(&body)
    .into_iter()
    .map(|t| re!(r"[.,;:!?)]+$", "").remove_first(t).to_lowercase())
    .collect::<Vec<_>>();
    let (lower, kept_dates) = (after.to_lowercase(), dates(after, lang));
    let mut out: Vec<String> = vec![];
    for token in facts.into_iter().chain(dates(before, lang)) {
        let kept = if re!(r"\d|@|\/", "").test(&token) {
            lower.contains(&token)
        } else {
            kept_dates.contains(&token)
        };
        if !kept && !out.contains(&token) {
            out.push(token);
        }
    }
    out
}
