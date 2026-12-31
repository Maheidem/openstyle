//! JavaScript strings and regular expressions. The rules of the Electron app are written for them,
//! so the patterns here are the same text as in the TypeScript code.

use regress::{Match, Regex};

pub struct Re(Regex);

impl Re {
    /// `flags`: `i`, `m`, `s` and `u`. There is no `g`: the methods say what they do.
    pub fn new(pattern: &str, flags: &str) -> Self {
        Self(Regex::with_flags(pattern, flags).unwrap_or_else(|e| panic!("{pattern}: {e}")))
    }
    pub fn test(&self, text: &str) -> bool {
        self.0.find(text).is_some()
    }
    pub fn find(&self, text: &str) -> Option<Match> {
        self.0.find(text)
    }
    /// The first match at or after `from`. A look-behind also sees the text before it.
    pub fn find_from(&self, text: &str, from: usize) -> Option<Match> {
        self.0.find_from(text, from).next()
    }
    pub fn all(&self, text: &str) -> Vec<Match> {
        self.0.find_iter(text).collect()
    }
    pub fn count(&self, text: &str) -> usize {
        self.0.find_iter(text).count()
    }
    /// `text.match(/…/g)`
    pub fn matches<'t>(&self, text: &'t str) -> Vec<&'t str> {
        self.all(text)
            .into_iter()
            .map(|m| &text[m.range()])
            .collect()
    }
    /// `text.replace(/…/g, f)`
    pub fn replace_all(&self, text: &str, f: impl Fn(&Groups) -> String) -> String {
        self.replace(text, self.all(text), f)
    }
    /// `text.replace(/…/, f)`
    pub fn replace_first(&self, text: &str, f: impl Fn(&Groups) -> String) -> String {
        self.replace(text, self.find(text), f)
    }
    pub fn remove_all(&self, text: &str) -> String {
        self.replace_all(text, |_| String::new())
    }
    pub fn remove_first(&self, text: &str) -> String {
        self.replace_first(text, |_| String::new())
    }
    fn replace(
        &self,
        text: &str,
        matches: impl IntoIterator<Item = Match>,
        f: impl Fn(&Groups) -> String,
    ) -> String {
        let (mut out, mut last) = (String::new(), 0);
        for m in matches {
            out += &text[last..m.start()];
            out += &f(&Groups { text, m: &m });
            last = m.end();
        }
        out + &text[last..]
    }
    /// `text.split(/…/)`, for a pattern that never matches nothing.
    pub fn split<'t>(&self, text: &'t str) -> Vec<&'t str> {
        let (mut out, mut last) = (vec![], 0);
        for m in self.all(text) {
            out.push(&text[last..m.start()]);
            last = m.end();
        }
        out.push(&text[last..]);
        out
    }
}

pub struct Groups<'t, 'm> {
    text: &'t str,
    m: &'m Match,
}

impl<'t> Groups<'t, '_> {
    /// Empty when the group took no part in the match. 0 is all of it.
    pub fn get(&self, group: usize) -> &'t str {
        self.m.group(group).map_or("", |r| &self.text[r])
    }
}

/// A regular expression that is made once.
#[macro_export]
macro_rules! re {
    ($pattern:expr, $flags:expr) => {{
        static RE: std::sync::LazyLock<$crate::js::Re> =
            std::sync::LazyLock::new(|| $crate::js::Re::new($pattern, $flags));
        &*RE
    }};
}

/// The white space of `trim()` and `\s`: not the same set as in Rust.
pub fn is_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

/// The words between any white space.
pub fn words(text: &str) -> Vec<&str> {
    text.split(is_space).filter(|w| !w.is_empty()).collect()
}

pub fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `text.length`: UTF-16 units.
pub fn len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// `text.slice(0, n)`. It never cuts a character in two halves, as JavaScript does.
pub fn first(text: &str, n: usize) -> &str {
    let mut used = 0;
    for (at, c) in text.char_indices() {
        used += c.len_utf16();
        if used > n {
            return &text[..at];
        }
    }
    text
}

/// `text.slice(-n)`, with the same rule.
pub fn last(text: &str, n: usize) -> &str {
    let mut used = 0;
    for (at, c) in text.char_indices().rev() {
        used += c.len_utf16();
        if used > n {
            return &text[at + c.len_utf8()..];
        }
    }
    text
}

/// The first letter as a capital.
pub fn capital(text: &str) -> String {
    text.to_uppercase()
}

/// `Math.round`: a half goes up. `(x + 0.5).floor()` is not the same: the sum of 0.49999999999999994
/// and a half is 1.
pub fn round(x: f64) -> f64 {
    let down = x.floor();
    if x - down < 0.5 { down } else { down + 1.0 }
}
