//! The dates that a question names (`dates.ts`), in UTC. English and Portuguese in full, and the usual words of some
//! other languages. Without a year, a range that would start after today is of the year before.

use openstyle_providers::{
    js::{self, Re},
    re,
};
use std::{ops::Range, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;

const DAY: i64 = 86_400_000;

/// In small letters and without accents: English, Portuguese, Spanish, German, French and Italian.
const MONTHS: [[&str; 12]; 6] = [
    [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ],
    [
        "janeiro",
        "fevereiro",
        "marco",
        "abril",
        "maio",
        "junho",
        "julho",
        "agosto",
        "setembro",
        "outubro",
        "novembro",
        "dezembro",
    ],
    [
        "enero",
        "febrero",
        "marzo",
        "abril",
        "mayo",
        "junio",
        "julio",
        "agosto",
        "septiembre",
        "octubre",
        "noviembre",
        "diciembre",
    ],
    [
        "januar",
        "februar",
        "marz",
        "april",
        "mai",
        "juni",
        "juli",
        "august",
        "september",
        "oktober",
        "november",
        "dezember",
    ],
    [
        "janvier",
        "fevrier",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "aout",
        "septembre",
        "octobre",
        "novembre",
        "decembre",
    ],
    [
        "gennaio",
        "febbraio",
        "marzo",
        "aprile",
        "maggio",
        "giugno",
        "luglio",
        "agosto",
        "settembre",
        "ottobre",
        "novembre",
        "dicembre",
    ],
];
/// They count only next to a day.
const SHORT: [(&str, u32); 12] = [
    ("jan", 1),
    ("feb", 2),
    ("mar", 3),
    ("apr", 4),
    ("jun", 6),
    ("jul", 7),
    ("aug", 8),
    ("sep", 9),
    ("sept", 9),
    ("oct", 10),
    ("nov", 11),
    ("dec", 12),
];
/// Also names of persons, or usual words. They need a day, or one of the words below before them.
const AMBIGUOUS: [&str; 6] = ["may", "march", "april", "june", "august", "marco"];
const BEFORE: [&str; 15] = [
    "in", "during", "of", "from", "until", "till", "since", "by", "before", "after", "em", "en",
    "im", "nel", "durante",
];
const BEFORE_MARCO: [&str; 4] = ["em", "en", "nel", "in"];

#[derive(Clone, Copy)]
enum Relative {
    Today,
    Yesterday,
    ThisWeek,
    LastWeek,
    ThisMonth,
    LastMonth,
}

const RELATIVE: [(Relative, &[&str]); 6] = [
    (
        Relative::LastWeek,
        &[
            "last week",
            "previous week",
            "semana passada",
            "semana pasada",
            "letzte woche",
            "letzter woche",
            "vergangene woche",
            "vergangenen woche",
            "la semaine derniere",
            "semaine derniere",
            "semaine passee",
            "settimana scorsa",
            "la settimana scorsa",
        ],
    ),
    (
        Relative::LastMonth,
        &[
            "last month",
            "previous month",
            "mes passado",
            "mes pasado",
            "letzten monat",
            "letzter monat",
            "vergangenen monat",
            "le mois dernier",
            "mois dernier",
            "mese scorso",
            "il mese scorso",
        ],
    ),
    (
        Relative::ThisWeek,
        &[
            "this week",
            "esta semana",
            "essa semana",
            "nesta semana",
            "diese woche",
            "dieser woche",
            "cette semaine",
            "questa settimana",
        ],
    ),
    (
        Relative::ThisMonth,
        &[
            "this month",
            "este mes",
            "esse mes",
            "neste mes",
            "diesen monat",
            "dieses monat",
            "ce mois",
            "ce mois ci",
            "questo mese",
        ],
    ),
    (
        Relative::Yesterday,
        &["yesterday", "ontem", "gestern", "ayer", "ieri"],
    ),
    (
        Relative::Today,
        &["today", "hoje", "heute", "hoy", "aujourd hui", "oggi"],
    ),
];
const JAPANESE: [(Relative, &str); 6] = [
    (Relative::LastWeek, "先週"),
    (Relative::LastMonth, "先月"),
    (Relative::ThisWeek, "今週"),
    (Relative::ThisMonth, "今月"),
    (Relative::Yesterday, "昨日"),
    (Relative::Today, "今日"),
];

/// The first and the last day, as 2026-12-31.
pub type Days = Option<(String, String)>;

/// Days since 1970 of a date, and back. They are right for all years of the calendar of today.
fn days(y: i64, m: u32, d: u32) -> i64 {
    let (y, m) = (if m <= 2 { y - 1 } else { y }, i64::from(m));
    let era = y.div_euclid(400);
    let (year, month) = (y - era * 400, (m + 9) % 12);
    let day = (153 * month + 2) / 5 + i64::from(d) - 1;
    era * 146_097 + year * 365 + year / 4 - year / 100 + day - 719_468
}

fn date(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day = z - era * 146_097;
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let m = if month < 10 { month + 3 } else { month - 9 };
    let d = of_year - (153 * month + 2) / 5 + 1;
    (year + era * 400 + i64::from(m <= 2), m as u32, d as u32)
}

fn last_day(y: i64, m: u32) -> u32 {
    let (next, month) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    (days(next, month, 1) - days(y, m, 1)) as u32
}

/// A day since 1970 as 2026-12-31.
pub fn iso(day: i64) -> String {
    let (y, m, d) = date(day);
    format!("{y:04}-{m:02}-{d:02}")
}

fn month(word: &str) -> Option<u32> {
    let long = MONTHS
        .iter()
        .find_map(|l| l.iter().position(|m| *m == word));
    let long = long
        .map(|at| at as u32 + 1)
        .or((word == "sept").then_some(9));
    long.or_else(|| SHORT.iter().find(|(s, _)| *s == word).map(|(_, m)| *m))
}

/// All names, the longest first: so a short one never hides a long one.
fn names(all: impl Iterator<Item = &'static str>) -> String {
    let mut seen: Vec<&str> = vec![];
    all.for_each(|m| {
        if !seen.contains(&m) {
            seen.push(m)
        }
    });
    seen.sort_by_key(|m| std::cmp::Reverse(m.len()));
    seen.join("|")
}

const YEAR: &str = r"(?:\s*,?\s*(?:de|del|of)?\s*((?:19|20)\d{2}))?";
static LONG: LazyLock<String> =
    LazyLock::new(|| names(MONTHS.iter().flatten().copied().chain(["sept"])));
static ALL: LazyLock<String> =
    LazyLock::new(|| format!("{}|{}", *LONG, names(SHORT.iter().map(|(s, _)| *s))));
/// "12 of september", "dia 15 de setembro"
static DAY_FIRST: LazyLock<Re> = LazyLock::new(|| {
    Re::new(
        &format!(
            r"(?:^|\s)(\d{{1,2}})(?:st|nd|rd|th|o|\.)?(?:\s+(?:of|de|del|di|d|the|dia|day|el|le|il|am|im|am))*\s+({})\.?{YEAR}(?=\s|$|\.)",
            *ALL
        ),
        "",
    )
});
/// "september 12", "sept 12th, 2025"
static MONTH_FIRST: LazyLock<Re> = LazyLock::new(|| {
    Re::new(
        &format!(
            r"(?:^|\s)({})\.?(?:\s+(?:the|dia|day|el))?\s+(\d{{1,2}})(?:st|nd|rd|th|o)?(?![\d:]){YEAR}(?=\s|$|\.)",
            *ALL
        ),
        "",
    )
});
static MONTH_ONLY: LazyLock<Re> =
    LazyLock::new(|| Re::new(&format!(r"(?:^|\s)({}){YEAR}(?=\s|$|\.)", *LONG), ""));

fn fold(text: &str) -> String {
    let text: String = js::first(text, 2_000).to_lowercase().nfd().collect();
    let text = re!(r"\p{M}", "u").remove_all(&text);
    let text = text.replace(['\'', '’', '`'], " ");
    let text = re!(r"[^\p{L}\p{N}.\s-]", "u").replace_all(&text, |_| " ".into());
    js::words(&text).join(" ")
}

struct Part {
    y: Option<i64>,
    m: u32,
    d: Option<u32>,
}

fn parts(text: &str) -> Vec<Part> {
    let (mut out, mut taken): (Vec<Part>, Vec<Range<usize>>) = (vec![], vec![]);
    let number = |r: Option<Range<usize>>| r.and_then(|r| text[r].parse::<u32>().ok());
    let is_taken = |taken: &[Range<usize>], r: &Range<usize>| {
        taken.iter().any(|t| r.start < t.end && r.end > t.start)
    };
    for m in re!(r"(?:^|\s)((?:19|20)\d{2})-(\d{2})-(\d{2})(?=\s|$)", "").all(text) {
        taken.push(m.range());
        if let (Some(y), Some(mo), Some(d)) =
            (number(m.group(1)), number(m.group(2)), number(m.group(3)))
            && (1..=12).contains(&mo)
            && (1..=last_day(y.into(), mo)).contains(&d)
        {
            out.push(Part {
                y: Some(y.into()),
                m: mo,
                d: Some(d),
            });
        }
    }
    for (pattern, name, day) in [(&*DAY_FIRST, 2, 1), (&*MONTH_FIRST, 1, 2)] {
        for m in pattern.all(text) {
            let found = m.group(name).and_then(|r| month(&text[r]));
            let day = number(m.group(day)).filter(|d| (1..=31).contains(d));
            if let (Some(mo), Some(d), false) = (found, day, is_taken(&taken, &m.range())) {
                taken.push(m.range());
                out.push(Part {
                    y: number(m.group(3)).map(Into::into),
                    m: mo,
                    d: Some(d),
                });
            }
        }
    }
    for m in re!(r"(\d{1,2})月\s*(\d{1,2})日", "").all(text) {
        if let (Some(mo @ 1..=12), Some(d @ 1..=31)) = (number(m.group(1)), number(m.group(2))) {
            taken.push(m.range());
            out.push(Part {
                y: None,
                m: mo,
                d: Some(d),
            });
        }
    }
    for m in MONTH_ONLY.all(text) {
        let Some(name) = m.group(1).filter(|_| !is_taken(&taken, &m.range())) else {
            continue;
        };
        let word = &text[name.clone()];
        if AMBIGUOUS.contains(&word) {
            let before = text[..name.start]
                .trim_end()
                .rsplit(' ')
                .next()
                .unwrap_or_default();
            let good: &[&str] = if word == "marco" {
                &BEFORE_MARCO
            } else {
                &BEFORE
            };
            if !good.contains(&before) {
                continue;
            }
        }
        if let Some(mo) = month(word) {
            out.push(Part {
                y: number(m.group(2)).map(Into::into),
                m: mo,
                d: None,
            });
        }
    }
    for m in re!(r"(\d{1,2})月", "").all(text) {
        if let (Some(mo @ 1..=12), false) = (number(m.group(1)), is_taken(&taken, &m.range())) {
            out.push(Part {
                y: None,
                m: mo,
                d: None,
            });
        }
    }
    out
}

impl Part {
    /// A day that the month does not have gives the whole month.
    fn range(&self, today: i64) -> (i64, i64) {
        let of = |y: i64| match self.d.filter(|d| *d <= last_day(y, self.m)) {
            Some(d) => (days(y, self.m, d), days(y, self.m, d)),
            None => (days(y, self.m, 1), days(y, self.m, last_day(y, self.m))),
        };
        let year = self.y.unwrap_or(date(today).0);
        match of(year) {
            (from, _) if self.y.is_none() && from > today => of(year - 1),
            range => range,
        }
    }
}

/// `now` in milliseconds.
pub fn of_text(text: &str, now: i64) -> Days {
    let today = now.div_euclid(DAY);
    let (y, m, _) = date(today);
    let folded = fold(text);
    if folded.is_empty() {
        return None;
    }
    let days_of = |(from, to): (i64, i64)| Some((iso(from), iso(to)));
    let all: Vec<(i64, i64)> = parts(&folded).iter().map(|p| p.range(today)).collect();
    if let (Some(from), Some(to)) = (all.iter().map(|r| r.0).min(), all.iter().map(|r| r.1).max()) {
        return days_of((from, to));
    }
    let last = re!(
        r"(?:^|\s)(?:last|past|ultimos|ultimas|letzten|derniers|ultimi)\s+(\d{1,3})\s+(?:days?|dias|tage|jours|giorni)(?=\s|$)",
        ""
    );
    if let Some(n) = last
        .find(&folded)
        .and_then(|m| folded[m.group(1)?].parse::<i64>().ok())
    {
        return days_of((today - (n.clamp(1, 366) - 1), today));
    }
    let padded = format!(" {folded} ");
    let word = RELATIVE
        .iter()
        .find(|(_, words)| words.iter().any(|w| padded.contains(&format!(" {w} "))));
    let word = word.map(|(r, _)| *r).or_else(|| {
        JAPANESE
            .iter()
            .find(|(_, w)| text.contains(w))
            .map(|(r, _)| *r)
    })?;
    let monday = today - (today + 3).rem_euclid(7);
    days_of(match word {
        Relative::Today => (today, today),
        Relative::Yesterday => (today - 1, today - 1),
        Relative::ThisWeek => (monday, today),
        Relative::LastWeek => (monday - 7, monday - 1),
        Relative::ThisMonth => (days(y, m, 1), today),
        Relative::LastMonth => {
            let (y, m) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
            (days(y, m, 1), days(y, m, last_day(y, m)))
        }
    })
}

fn day(text: &str) -> Option<i64> {
    let m = re!(r"^(\d{4})-(\d{2})-(\d{2})$", "").find(text)?;
    let part = |n: usize| text[m.group(n)?].parse::<u32>().ok();
    let (y, mo, d) = (i64::from(part(1)?), part(2)?, part(3)?);
    // As `Date.UTC`: 0026 is 1926.
    let y = if y < 100 { y + 1900 } else { y };
    ((1..=12).contains(&mo) && (1..=last_day(y, mo)).contains(&d)).then(|| days(y, mo, d))
}

/// The milliseconds from the start of the first day to the end of the last one. An open end has no limit. `None`: no
/// day, or a text that is none.
pub fn range(from: Option<&str>, to: Option<&str>) -> Option<(i64, i64)> {
    const NO_END: i64 = 9_007_199_254_740_991;
    let (from, to) = (from.filter(|t| !t.is_empty()), to.filter(|t| !t.is_empty()));
    if from.is_none() && to.is_none() {
        return None;
    }
    let from = from.map_or(Some(0), |t| Some(day(t)? * DAY))?;
    let to = to.map_or(Some(NO_END), |t| Some((day(t)? + 1) * DAY))?;
    Some((from, to))
}
