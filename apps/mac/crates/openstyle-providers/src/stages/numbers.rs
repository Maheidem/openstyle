//! Spoken numbers become digits (`stages/numbers.ts`): dates, times, money, percent, phone numbers
//! and counts. These stay words: a lone "one", an ordinal outside a date, and a lone "mil".
//!
//! Number style: en 3,500 (a year has no comma), es 3500 and 12.000, pt 3.500 and 12.000.

use super::Lang;
use crate::re;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Lower case without accents.
fn fold(text: &str) -> String {
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
}

/// The word at `k`, folded. Empty outside the text.
struct Words<'t> {
    raw: Vec<&'t str>,
    folded: Vec<String>,
}

impl Words<'_> {
    fn at(&self, k: isize) -> &str {
        usize::try_from(k)
            .ok()
            .and_then(|k| self.folded.get(k))
            .map_or("", String::as_str)
    }
}

/// The place of a word in a list of words, each with "|" between its forms.
fn index(list: &str, word: &str) -> Option<i64> {
    if word.is_empty() {
        return None;
    }
    list.split(' ')
        .position(|forms| forms.split('|').any(|f| f == word))
        .map(|i| i as i64)
}

#[derive(Clone, Copy)]
struct Number {
    value: i64,
    /// Words used.
    n: isize,
    ordinal: bool,
}

/// The words from `.0` to `.1`, both included, become `.2`.
type Change = (isize, isize, String);

const EN_UNITS: &str = "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen";
const EN_TENS: &str = "twenty thirty forty fifty sixty seventy eighty ninety";
const EN_ORDINALS: &str = "first second third fourth fifth sixth seventh eighth ninth tenth eleventh twelfth thirteenth fourteenth fifteenth sixteenth seventeenth eighteenth nineteenth twentieth";
const EN_MONTHS: &str =
    "January February March April May June July August September October November December";

fn en_unit(w: &str) -> Option<i64> {
    index(EN_UNITS, w)
}
fn en_tens(w: &str) -> Option<i64> {
    index(EN_TENS, w).map(|i| i * 10 + 20)
}
fn en_digit(w: &str) -> Option<i64> {
    match w {
        "oh" | "o" => Some(0),
        w => en_unit(w).filter(|d| *d < 10),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    None,
    Unit,
    Teen,
    Tens,
    And,
    Hundred,
    Big,
}

/// A cardinal or ordinal. "a hundred" is 100.
fn parse_en(words: &Words, k: isize) -> Option<Number> {
    use State::*;
    let (mut total, mut cur, mut used, mut last, mut ordinal) = (0, 0, 0, None, false);
    for i in k.max(0)..words.folded.len() as isize {
        let (w, next) = (words.at(i), words.at(i + 1));
        if w == "a" && last == None && ["hundred", "thousand", "million"].contains(&next) {
            cur = 1;
            last = Unit;
        } else if w == "and" && last == Hundred {
            if en_unit(next).is_none() && en_tens(next).is_none() {
                break;
            }
        } else if let Some(v) = index(EN_ORDINALS, w)
            .map(|i| i + 1)
            .or((w == "thirtieth").then_some(30))
        {
            if last == None || last == Hundred || last == Big || (v < 10 && last == Tens) {
                cur += v;
                used += 1;
                ordinal = true;
            }
            break;
        } else if let Some(v) = en_unit(w) {
            if last == Unit || last == Teen || (v >= 10 && last == Tens) {
                break;
            }
            cur += v;
            last = if v < 10 { Unit } else { Teen };
        } else if let Some(v) = en_tens(w) {
            if last == Unit || last == Teen || last == Tens {
                break;
            }
            cur += v;
            last = Tens;
        } else if w == "hundred" && (last == Unit || last == Teen) {
            cur *= 100;
            last = Hundred;
        } else if (w == "thousand" || w == "million") && last != None && last != Big {
            total += cur * if w == "thousand" { 1000 } else { 1_000_000 };
            cur = 0;
            last = Big;
        } else {
            break;
        }
        used += 1;
    }
    (used > 0).then_some(Number {
        value: total + cur,
        n: used,
        ordinal,
    })
}

/// "twenty twenty seven", "nineteen ninety", "twenty oh five", "two thousand twenty".
fn parse_en_year(words: &Words, k: isize) -> Option<Number> {
    let a = parse_en(words, k).filter(|a| !a.ordinal)?;
    if (1900..=2100).contains(&a.value) && a.n >= 2 {
        return Some(a);
    }
    if a.n != 1 || (a.value != 19 && a.value != 20) {
        return None;
    }
    let oh = words.at(k + 1) == "oh";
    let b = parse_en(words, k + 1 + oh as isize).filter(|b| !b.ordinal)?;
    let fits = if oh {
        b.n == 1 && (1..=9).contains(&b.value)
    } else {
        (10..100).contains(&b.value)
    };
    fits.then_some(Number {
        value: a.value * 100 + b.value,
        n: 1 + oh as isize + b.n,
        ordinal: false,
    })
}

/// Groups of three digits.
fn grouped(n: i64, mark: char) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(mark);
        }
        out.push(d);
    }
    out
}

fn format_en(n: i64) -> String {
    if (1900..=2099).contains(&n) {
        n.to_string()
    } else {
        grouped(n, ',')
    }
}

fn suffix(n: i64) -> &'static str {
    match (n % 100, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    }
}

fn rule_en(k: isize, words: &Words) -> Option<Change> {
    let w = words.at(k);
    // Seven or more digit words are a phone number.
    if w != "o" && w != "oh" && en_digit(w).is_some() {
        let mut d = String::new();
        while let Some(digit) = en_digit(words.at(k + d.len() as isize)) {
            d += &digit.to_string();
        }
        if d.len() >= 7 {
            let end = k + d.len() as isize - 1;
            let text = match d.len() {
                7 => format!("{}-{}", &d[..3], &d[3..]),
                10 => format!("{}-{}-{}", &d[..3], &d[3..6], &d[6..]),
                _ => d,
            };
            return Some((k, end, text));
        }
    }
    // A month and a day, and a year. "may" is also a verb.
    if let Some(month) = EN_MONTHS.split(' ').find(|m| m.to_lowercase() == w)
        && w != "may"
        && let Some(day) = parse_en(words, k + 1).filter(|d| (1..=31).contains(&d.value))
    {
        let mut end = k + day.n;
        let ordinal = if day.ordinal { suffix(day.value) } else { "" };
        let mut text = format!("{month} {}{ordinal}", day.value);
        if let Some(year) = parse_en_year(words, end + 1) {
            text += &format!(", {}", year.value);
            end += year.n;
        }
        return Some((k, end, text));
    }
    if let Some(year) = parse_en_year(words, k)
        && year.n >= 2
        && parse_en(words, k).is_none_or(|n| n.n != year.n)
    {
        return Some((k, k + year.n - 1, year.value.to_string()));
    }
    let n = parse_en(words, k)?;
    let after = k + n.n;
    if !n.ordinal && (1..=12).contains(&n.value) {
        // Times: H [MM] am/pm, H o'clock, "at H MM".
        let oh = words.at(after) == "oh";
        let minute = parse_en(words, after + oh as isize)
            .filter(|m| !m.ordinal)
            .filter(|m| if oh { 1..=9 } else { 10..=59 }.contains(&m.value))
            .map(|m| (m.value, after + oh as isize + m.n));
        let half = |w: &str| ["am", "pm"].contains(&w);
        let (minutes, end) = match minute {
            Some((m, end)) if half(words.at(end)) => (format!(":{m:02}"), end),
            _ => (String::new(), after),
        };
        if half(words.at(end)) {
            let text = format!("{}{minutes} {}", n.value, words.at(end).to_uppercase());
            return Some((k, end, text));
        }
        if ["o'clock", "o’clock"].contains(&words.at(after)) {
            return Some((k, after, format!("{} o'clock", n.value)));
        }
        const BEFORE: &str = "at by until till from around before after";
        if let Some((m, end)) = minute
            && n.n == 1
            && index(BEFORE, words.at(k - 1)).is_some()
        {
            return Some((k, end - 1, format!("{}:{m:02}", n.value)));
        }
    }
    if n.ordinal {
        return None;
    }
    if re!(r"^(dollars?|bucks|euros?|pounds?|cents?|yen)$", "").test(words.at(after)) {
        return Some((k, after - 1, format_en(n.value)));
    }
    if words.at(after) == "percent" {
        return Some((k, after, format!("{}%", n.value)));
    }
    if words.at(after) == "per" && words.at(after + 1) == "cent" {
        return Some((k, after + 1, format!("{}%", n.value)));
    }
    if words.at(after) == "point" {
        let digit = |w: &str| en_digit(w).filter(|_| w != "o");
        if let Some((digits, end)) = digits(words, after + 1, digit) {
            return Some((k, end, format!("{}.{digits}", n.value)));
        }
    }
    if keeps_word(n, words, k, parse_en) {
        return None;
    }
    Some((k, after - 1, format_en(n.value)))
}

/// The digits after a decimal word, and the last word used.
fn digits(
    words: &Words,
    from: isize,
    digit: impl Fn(&str) -> Option<i64>,
) -> Option<(String, isize)> {
    let mut out = String::new();
    while let Some(d) = digit(words.at(from + out.len() as isize)) {
        out += &d.to_string();
    }
    let end = from + out.len() as isize - 1;
    (!out.is_empty()).then_some((out, end))
}

/// True for a word that is a number but no count. "one cable two adapters" is a count: a number of
/// two or more stands within three words.
fn keeps_word(
    n: Number,
    words: &Words,
    k: isize,
    parse: impl Fn(&Words, isize) -> Option<Number>,
) -> bool {
    const AFTER: &str = "of the a an de del la el los las o os do da dos das que";
    const BEFORE: &str = "no any every some each this that the which another";
    if n.ordinal {
        return true;
    }
    if n.n != 1 {
        return false;
    }
    if words.at(k) == "mil" {
        return true;
    }
    if n.value != 1 {
        return false;
    }
    if index(AFTER, words.at(k + 1)).is_some() || index(BEFORE, words.at(k - 1)).is_some() {
        return true;
    }
    !(k + 2..=k + 4).any(|j| {
        // "por ciento" is no count.
        !["por", "per"].contains(&words.at(j - 1))
            && parse(words, j)
                .is_some_and(|m| !m.ordinal && m.value >= 2 && !(m.n == 1 && words.at(j) == "mil"))
    })
}

struct Romance {
    spanish: bool,
    units: fn(&str) -> Option<i64>,
    tens: &'static str,
    /// From 100 to 900.
    hundreds: &'static str,
    and: &'static str,
    million: &'static str,
    months: &'static str,
    /// Zero to nine, without the female forms.
    digits: &'static str,
    currency: &'static str,
    percent: &'static str,
    decimal: &'static str,
    half: &'static str,
    quarter: &'static str,
}

const ES: Romance = Romance {
    spanish: true,
    units: |w| {
        index(
            "cero un|uno|una dos tres cuatro cinco seis siete ocho nueve diez once doce trece catorce quince dieciseis diecisiete dieciocho diecinueve veinte veintiun|veintiuno|veintiuna veintidos veintitres veinticuatro veinticinco veintiseis veintisiete veintiocho veintinueve",
            w,
        )
    },
    tens: "treinta cuarenta cincuenta sesenta setenta ochenta noventa",
    hundreds: "cien|ciento doscientos|doscientas trescientos|trescientas cuatrocientos|cuatrocientas quinientos|quinientas seiscientos|seiscientas setecientos|setecientas ochocientos|ochocientas novecientos|novecientas",
    and: "y",
    million: "millon|millones",
    months: "enero febrero marzo abril mayo junio julio agosto septiembre octubre noviembre diciembre",
    digits: "cero uno dos tres cuatro cinco seis siete ocho nueve",
    currency: "dolares|dolar|euro|euros|peso|pesos|centavo|centavos|libra|libras",
    percent: "ciento",
    decimal: "coma",
    half: "media",
    quarter: "cuarto",
};

const PT: Romance = Romance {
    spanish: false,
    units: |w| {
        index(
            "zero um|uma dois|duas tres quatro cinco seis sete oito nove dez onze doze treze catorze|quatorze quinze dezesseis|dezasseis dezessete|dezassete dezoito dezenove|dezanove",
            w,
        )
    },
    tens: "vinte trinta quarenta cinquenta sessenta setenta oitenta noventa",
    hundreds: "cem|cento duzentos|duzentas trezentos|trezentas quatrocentos|quatrocentas quinhentos|quinhentas seiscentos|seiscentas setecentos|setecentas oitocentos|oitocentas novecentos|novecentas",
    and: "e",
    million: "milhao|milhoes",
    months: "janeiro fevereiro marco abril maio junho julho agosto setembro outubro novembro dezembro",
    digits: "zero um dois tres quatro cinco seis sete oito nove",
    currency: "reais|real|dolares|dolar|euro|euros|centavo|centavos|libra|libras",
    percent: "cento",
    decimal: "virgula",
    half: "meia",
    quarter: "quinze",
};

impl Romance {
    fn tens(&self, w: &str) -> Option<i64> {
        let first = if self.spanish { 30 } else { 20 };
        index(self.tens, w).map(|i| i * 10 + first)
    }
    fn hundreds(&self, w: &str) -> Option<i64> {
        index(self.hundreds, w).map(|i| (i + 1) * 100)
    }
    fn digit(&self, w: &str) -> Option<i64> {
        index(self.digits, w)
    }
    fn format(&self, n: i64) -> String {
        if self.spanish && n < 10_000 {
            n.to_string()
        } else {
            grouped(n, '.')
        }
    }
    fn phone(&self, d: &str) -> String {
        match (self.spanish, d.len()) {
            (true, 9) => format!("{} {} {} {}", &d[..3], &d[3..5], &d[5..7], &d[7..]),
            (false, 11) => format!("{} {}-{}", &d[..2], &d[2..7], &d[7..]),
            (false, 10) => format!("{} {}-{}", &d[..2], &d[2..6], &d[6..]),
            (false, 9) => format!("{}-{}", &d[..5], &d[5..]),
            (false, 8) => format!("{}-{}", &d[..4], &d[4..]),
            _ => d.into(),
        }
    }

    fn parse(&self, words: &Words, k: isize) -> Option<Number> {
        use State::*;
        let (mut total, mut cur, mut used, mut last) = (0, 0, 0, None);
        for i in k.max(0)..words.folded.len() as isize {
            let (w, next) = (words.at(i), words.at(i + 1));
            let joins = last == Tens || (!self.spanish && (last == Hundred || last == Big));
            if w == self.and && joins {
                let unit = (self.units)(next);
                let ok = if last == Tens {
                    unit.is_some_and(|u| u < 10)
                } else {
                    unit.or(self.tens(next)).or(self.hundreds(next)).is_some()
                };
                if !ok {
                    break;
                }
                last = And;
            } else if let Some(v) = (self.units)(w) {
                if last == Unit || last == Tens {
                    break;
                }
                cur += v;
                last = Unit;
            } else if let Some(v) = self.tens(w) {
                if last == Unit || last == Tens {
                    break;
                }
                cur += v;
                last = Tens;
            } else if let Some(v) = self.hundreds(w) {
                if last != None && last != Big && last != And {
                    break;
                }
                cur += v;
                last = Hundred;
            } else if w == "mil" && last != Big {
                total += cur.max(1) * 1000;
                cur = 0;
                last = Big;
            } else if index(self.million, w).is_some() && last != None {
                total += cur.max(1) * 1_000_000;
                cur = 0;
                last = Big;
            } else {
                break;
            }
            used += 1;
        }
        if last == And {
            used -= 1; // the joiner at the end is not part of the number
        }
        (used > 0).then_some(Number {
            value: total + cur,
            n: used,
            ordinal: false,
        })
    }

    fn rule(&self, k: isize, words: &Words) -> Option<Change> {
        let parse = |j| self.parse(words, j);
        let w = words.at(k);
        if self.digit(w).is_some() {
            // "meia" is 6, but only inside a phone number.
            let digit = |w: &str| {
                self.digit(w)
                    .or((!self.spanish && w == "meia").then_some(6))
            };
            if let Some((d, end)) = digits(words, k, digit)
                && d.len() >= 7
            {
                return Some((k, end, self.phone(&d)));
            }
        }
        // Dates: N de month [de year].
        let day = if w == "primero" || w == "primeiro" {
            Some((1, 1))
        } else {
            parse(k).map(|d| (d.value, d.n))
        };
        if let Some((value, n)) = day
            && (1..=31).contains(&value)
            && words.at(k + n) == "de"
            && index(self.months, words.at(k + n + 1)).is_some()
        {
            let mut end = k + n + 1;
            let first = if self.spanish { "1" } else { "1º" };
            let value = if value == 1 {
                first.into()
            } else {
                value.to_string()
            };
            let mut text = format!("{value} de {}", words.raw[end as usize].to_lowercase());
            if words.at(end + 1) == "de"
                && let Some(year) = parse(end + 2).filter(|y| (1900..=2100).contains(&y.value))
            {
                text += &format!(" de {}", year.value);
                end += 1 + year.n;
            }
            return Some((k, end, text));
        }
        // Times: "a las H", "às H", with a half, a quarter or minutes.
        let hour_word = if self.spanish {
            ["las", "la"].contains(&w) && index("a son desde hasta", words.at(k - 1)).is_some()
        } else {
            // "as" without the accent is an article.
            words.raw[k as usize].to_lowercase() == "às"
        };
        if hour_word && let Some(hour) = parse(k + 1).filter(|h| (1..=24).contains(&h.value)) {
            let (mut end, mut value, mut minutes) = (k + 1 + hour.n, hour.value, None);
            let (a, b) = (words.at(end), words.at(end + 1));
            if a == self.and && b == self.half {
                (minutes, end) = (Some(30), end + 2);
            } else if a == self.and && b == self.quarter {
                (minutes, end) = (Some(15), end + 2);
            } else if a == "menos" && b == "cuarto" {
                (minutes, end) = (Some(45), end + 2);
                value = if value == 1 { 12 } else { value - 1 };
            } else if a == self.and
                && let Some(m) = parse(end + 1).filter(|m| (1..60).contains(&m.value))
            {
                (minutes, end) = (Some(m.value), end + 1 + m.n);
            }
            let minutes = minutes.map_or(String::new(), |m| format!(":{m:02}"));
            return Some((k + 1, end - 1, format!("{value}{minutes}")));
        }
        let n = parse(k)?;
        let after = k + n.n;
        if index(self.currency, words.at(after)).is_some() && !(n.value == 1 && n.n == 1) {
            return Some((k, after - 1, self.format(n.value)));
        }
        if words.at(after) == "por" && words.at(after + 1) == self.percent {
            let space = if self.spanish { " " } else { "" };
            return Some((k, after + 1, format!("{}{space}%", n.value)));
        }
        if words.at(after) == self.decimal
            && let Some((d, end)) = digits(words, after + 1, |w| self.digit(w))
        {
            return Some((k, end, format!("{},{d}", n.value)));
        }
        if keeps_word(n, words, k, |w, j| self.parse(w, j)) {
            return None;
        }
        Some((k, after - 1, self.format(n.value)))
    }
}

pub fn spoken_numbers(text: &str, lang: Option<Lang>) -> String {
    let Some(lang) = lang else {
        return text.into();
    };
    let text = re!(r"\b([ap])\.\s?m\.", "i").replace_all(text, |g| format!("{}m", g.get(1)));
    let mut tokens: Vec<String> = re!(r"[\p{L}\p{M}'’]+|\d+(?:[.,:]\d+)*|\s+|.", "su")
        .matches(&text)
        .into_iter()
        .map(Into::into)
        .collect();
    // One change, then from the start again on the new text. The limit is that of the server.
    for _ in 0..500 {
        let places: Vec<usize> = (0..tokens.len())
            .filter(|i| re!(r"[\p{L}\d]", "u").test(&tokens[*i]))
            .collect();
        let raw: Vec<&str> = places.iter().map(|i| tokens[*i].as_str()).collect();
        let words = Words {
            folded: raw.iter().map(|w| fold(w)).collect(),
            raw,
        };
        let change = (0..places.len() as isize).find_map(|k| match lang {
            Lang::En => rule_en(k, &words),
            Lang::Es => ES.rule(k, &words),
            Lang::Pt => PT.rule(k, &words),
        });
        let Some((from, to, text)) = change else {
            break;
        };
        tokens.splice(places[from as usize]..=places[to as usize], [text]);
    }
    tokens.concat()
}
