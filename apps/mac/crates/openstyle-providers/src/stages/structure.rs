//! Spoken line commands and counted lists (`stages/structure.ts`).

use super::Lang;
use crate::{
    js::{Re, capital, trim},
    re,
};
use std::sync::LazyLock;

/// Cuts the text at "new line" and "new paragraph". A separator stands after each part but the last.
pub fn split_line_commands(raw: &str, lang: Option<Lang>) -> (Vec<&str>, Vec<&'static str>) {
    let commands = match lang {
        None => return (vec![raw], vec![]),
        Some(Lang::En) => re!(
            r"\s*(?<![\p{L}])(new paragraph|next paragraph|new line|newline|next line)(?![\p{L}])[.,;:!]?\s*",
            "iu"
        ),
        Some(Lang::Es) => re!(
            r"\s*(?<![\p{L}])(punto y aparte|nuevo p[aá]rrafo|nueva l[ií]nea|salto de l[ií]nea)(?![\p{L}])[.,;:!]?\s*",
            "iu"
        ),
        Some(Lang::Pt) => re!(
            r"\s*(?<![\p{L}])(ponto par[aá]grafo|novo par[aá]grafo|nova linha|pr[oó]xima linha)(?![\p{L}])[.,;:!]?\s*",
            "iu"
        ),
    };
    let (mut parts, mut separators, mut last) = (vec![], vec![], 0);
    for m in commands.all(raw) {
        parts.push(&raw[last..m.start()]);
        let paragraph = re!(r"paragraph|aparte|p[aá]rrafo|par[aá]grafo", "i");
        let command = &raw[m.group(1).expect("in each match")];
        separators.push(if paragraph.test(command) {
            "\n\n"
        } else {
            "\n"
        });
        last = m.end();
    }
    parts.push(&raw[last..]);
    (parts, separators)
}

pub fn join_parts(parts: &[String], separators: &[&str]) -> String {
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        out += trim(part);
        if let Some(separator) = separators.get(i).filter(|_| !out.is_empty()) {
            out.truncate(out.trim_end_matches([' ', '\t']).len());
            out += separator;
        }
    }
    trim(&re!(r"\n{3,}", "").replace_all(&out, |_| "\n\n".into())).into()
}

/// The counting words of a language: the plain ones, then the ordinals.
fn markers(lang: Lang) -> &'static [Vec<Re>; 2] {
    static ALL: LazyLock<[[Vec<Re>; 2]; 3]> = LazyLock::new(|| {
        [
            [
                "one two three four five six seven eight nine",
                "first second third fourth fifth sixth seventh eighth ninth",
            ],
            [
                "un|una|uno dos tres cuatro cinco seis siete ocho nueve",
                "primero|primera segundo|segunda tercero|tercera cuarto|cuarta quinto|quinta sexto|sexta séptimo|séptima octavo|octava noveno|novena",
            ],
            [
                "um|uma dois|duas três|tres quatro cinco seis sete oito nove",
                "primeiro|primeira segundo|segunda terceiro|terceira quarto|quarta quinto|quinta sexto|sexta sétimo|sétima oitavo|oitava nono|nona",
            ],
        ]
        .map(|language| {
            language.map(|words| {
                // Not inside a word and not beside a hyphen: "segunda-feira" is a day.
                words
                    .split(' ')
                    .map(|w| Re::new(&format!(r"(?<![\p{{L}}-])(?:{w})(?![\p{{L}}-])"), "iu"))
                    .collect()
            })
        })
    });
    &ALL[lang as usize]
}

/// "two adapters" is a quantity: one of the first two words is a plural. "two notify support" is
/// a task.
fn is_quantity(item: &str) -> bool {
    const NOT_PLURAL: &str = "this his hers its yes does has was plus less thus always perhaps unless also mais menos depois antes pues mas";
    let item = item.to_lowercase();
    re!(r"[^\p{L}]+", "u")
        .split(&item)
        .into_iter()
        .filter(|w| !w.is_empty())
        .take(2)
        .any(|w| {
            crate::js::len(w) >= 4
                && w.ends_with('s')
                && !w.ends_with("ss")
                && !NOT_PLURAL.split(' ').any(|n| n == w)
        })
}

#[derive(Debug, PartialEq)]
pub struct CountedList {
    pub lead_in: String,
    pub items: Vec<String>,
}

/// "one X two Y three Z" as a lead-in and items. The words must stand in order from the first one:
/// three or more plain numbers, or two or more ordinals.
pub fn split_counted_list(raw: &str, lang: Option<Lang>) -> Option<CountedList> {
    for (words, plain) in markers(lang?).iter().zip([true, false]) {
        let mut found = vec![];
        let mut from = 0;
        for word in words {
            let Some(m) = word.find_from(raw, from) else {
                break;
            };
            from = m.end();
            found.push(m.range());
        }
        if found.len() < if plain { 3 } else { 2 } {
            continue;
        }
        let items: Vec<String> = found
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let end = found.get(i + 1).map_or(raw.len(), |next| next.start);
                let item = re!(r"^[,:.]\s*", "").remove_first(trim(&raw[m.end..end]));
                re!(r"[,;]\s*$", "").remove_first(&item)
            })
            .collect();
        if items.iter().any(String::is_empty)
            || (plain && items[1..].iter().all(|i| is_quantity(i)))
        {
            continue;
        }
        let lead_in = re!(r"[,:]\s*$", "").remove_first(trim(&raw[..found[0].start]));
        return Some(CountedList { lead_in, items });
    }
    None
}

pub fn format_counted_list(lead_in: &str, items: &[String]) -> String {
    let head = re!(r"[.,:;!]+$", "").remove_first(lead_in);
    let mut out = match trim(&head) {
        "" => String::new(),
        head => format!("{head}:\n\n"),
    };
    let lines: Vec<String> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let item = re!(r"\.+$", "").remove_first(trim(item));
            let item = re!(r"^\p{Ll}", "u").replace_first(&item, |g| capital(g.get(0)));
            format!("{}. {item}", i + 1)
        })
        .collect();
    out += &lines.join("\n");
    out
}
