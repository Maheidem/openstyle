//! The parts of the dictation cleanup that need no model (`apps/server/src/lib/dictation`).
//! They have rules for English, Spanish and Portuguese. Another language passes unchanged.

pub mod contact;
pub mod guard;
pub mod layout;
pub mod numbers;
pub mod structure;

use crate::{js::trim, re};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Es,
    Pt,
}

impl Lang {
    /// "pt-BR" gives Portuguese.
    pub fn of(code: &str) -> Option<Self> {
        match trim(code).to_lowercase().split(['-', '_']).next()? {
            "en" => Some(Self::En),
            "es" => Some(Self::Es),
            "pt" => Some(Self::Pt),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        ["en", "es", "pt"][self as usize]
    }

    /// Points for words and letters that only this one of the three uses.
    fn score(self, text: &str, words: &[&str]) -> usize {
        let (own, letters) = match self {
            Self::En => (
                "the and to of is for it you i we in on at this that my me with but can be are hi thanks",
                re!(r"$^", ""),
            ),
            Self::Es => (
                "el los las y del al lo se pero como muy esta este hola gracias usted mañana también",
                re!(r"[ñ¿¡]", "i"),
            ),
            Self::Pt => (
                "o os um uma e é do da dos das no na em não você isso obrigado obrigada olá está também amanhã com",
                re!(r"[ãõçâêô]", "i"),
            ),
        };
        let own: Vec<&str> = own.split(' ').collect();
        let letters = if letters.test(text) { 2 } else { 0 };
        letters + words.iter().filter(|w| own.contains(w)).count()
    }
}

/// The language of the rules, or `None`, and the languages that a model may answer in. Of several
/// languages the text decides, but only when all of them have rules: a German text never gets the
/// English ones.
pub fn language_of(text: &str, languages: &[String]) -> (Option<Lang>, Vec<String>) {
    let codes: Vec<&str> = languages
        .iter()
        .map(|l| trim(l))
        .filter(|l| !l.is_empty() && l.to_lowercase() != "auto")
        .collect();
    let all = || codes.iter().map(|c| c.to_string()).collect();
    if let [only] = codes[..] {
        return (Lang::of(only), vec![only.into()]);
    }
    let known: Option<Vec<(Lang, &str)>> = codes.iter().map(|c| Some((Lang::of(c)?, *c))).collect();
    let mut known = match known {
        None => return (None, all()),
        Some(k) if k.is_empty() => vec![(Lang::En, "en"), (Lang::Es, "es"), (Lang::Pt, "pt")],
        Some(k) => k,
    };
    let lower = text.to_lowercase();
    let words = re!(r"[^\p{L}']+", "u").split(&lower);
    known.sort_by_key(|(lang, _)| std::cmp::Reverse(lang.score(text, &words)));
    let best = known[0].0.score(text, &words);
    if best == 0 || known[1].0.score(text, &words) == best {
        return (None, all());
    }
    (Some(known[0].0), vec![known[0].1.into()])
}
