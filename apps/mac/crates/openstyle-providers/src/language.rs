//! The language of a dictation: the setting, the hotkey, and what a speech engine takes and gives.

use crate::{data::DATA, js::trim, re};

/// The stored list of the setting `languages`. Only when that row does not exist, the old single
/// `language` counts. Empty: the engine finds the language.
pub fn stored_languages(languages: Option<&str>, old: Option<&str>) -> Vec<String> {
    match languages {
        None => clean(old.iter().copied().filter(|l| !l.is_empty())),
        Some("") => vec![],
        Some(text) => match serde_json::from_str::<serde_json::Value>(text) {
            Ok(serde_json::Value::Array(list)) => clean(list.iter().filter_map(|v| v.as_str())),
            Ok(_) => vec![],
            Err(_) => clean([text]),
        },
    }
}

fn clean<'a>(codes: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for code in codes {
        let code = trim(code).to_lowercase();
        if !code.is_empty() && code != "auto" && !out.contains(&code) {
            out.push(code);
        }
    }
    out.truncate(5);
    out
}

/// The language of a hotkey, only when it is one of the languages of the person.
pub fn pinned(pin: Option<&str>, languages: &[String]) -> Option<String> {
    let pin = trim(pin?).to_lowercase();
    languages.contains(&pin).then_some(pin)
}

/// The languages of one dictation: a valid hotkey language alone, else all.
pub fn effective(pin: Option<&str>, languages: &[String]) -> Vec<String> {
    pinned(pin, languages).map_or_else(|| languages.to_vec(), |p| vec![p])
}

/// "en", "English" and "en-US" all give "en".
pub fn iso(value: &str) -> Option<String> {
    let value = trim(value).to_lowercase();
    if re!(r"^[a-z]{2}(?:[-_][a-z]{2,4})?$", "").test(&value) {
        return Some(value[..2].into());
    }
    DATA.language_names
        .iter()
        .find(|(_, name)| name.to_lowercase() == value)
        .map(|(code, _)| code.clone())
}

/// What the MLX worker takes for this model: Qwen3 a name, Cohere a code of its list.
pub fn for_mlx(family: Option<&str>, language: Option<&str>) -> Option<String> {
    let language = language.filter(|l| !l.is_empty() && *l != "auto")?;
    match family {
        // Of the languages of the app, Qwen3 does not have Norwegian and Ukrainian.
        Some("qwen3-asr") => DATA
            .language_names
            .get(language)
            .filter(|name| !["Norwegian", "Ukrainian"].contains(&name.as_str()))
            .cloned(),
        Some("cohere-asr-v2") => iso(language).filter(|l| {
            [
                "ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh",
            ]
            .contains(&l.as_str())
        }),
        _ => Some(language.into()),
    }
}
