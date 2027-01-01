//! Cuts the texts of a meeting into pieces for the index (`chunker.ts`). Each place and each hash is that of
//! the Electron app: else the whole index of the person is made again after the move to this app.
//! All places count UTF-16 units, as JavaScript does.

use icu_locale_core::LanguageIdentifier;
use icu_segmenter::{
    SentenceSegmenter, WordSegmenter,
    options::{SentenceBreakOptions, WordBreakOptions},
};
use sha2::{Digest, Sha256};
use std::fmt::Write;

const TARGET: usize = 300;
const MOST: usize = 400;
const OVERLAP: usize = 45;
/// A shorter end joins the piece before it.
const SHORT_END: usize = 40;
/// Another number makes the whole index again.
pub const VERSION: u32 = 1;
/// What EmbeddingGemma 2 wants before a text.
pub const DOC_PROMPT: &str = "title: none | text: ";

/// One text of the transcript, after Enhance when there is one.
pub struct Segment {
    pub id: String,
    pub text: Vec<u16>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Transcript,
    /// The title and the tags.
    Meta,
    Summary,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub segments: Vec<String>,
    /// In the text of the first segment.
    pub start: usize,
    /// In the text of the last segment. `None`: to its end.
    pub end: Option<usize>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub text: Vec<u16>,
    pub tokens: usize,
    pub hash: String,
}

pub fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// About how many tokens the model makes of it: one for each sign of Chinese, Japanese and Korean.
pub fn tokens(text: &[u16]) -> usize {
    let wide = |c: &&u16| matches!(c, 0x1100..=0x11FF | 0x3040..=0x30FF | 0x3130..=0x318F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF);
    let signs = text.iter().filter(wide).count();
    signs + (text.len() - signs).div_ceil(4)
}

/// `String.prototype.trim`.
pub fn trim(text: &[u16]) -> &[u16] {
    let space =
        |c: &u16| char::from_u32(u32::from(*c)).is_some_and(openstyle_providers::js::is_space);
    let Some(from) = text.iter().position(|c| !space(c)) else {
        return &[];
    };
    let to = text.iter().rposition(|c| !space(c)).unwrap_or(from);
    &text[from..=to]
}

/// `JSON.stringify` of a text. Half of a pair stays visible as its number.
pub fn json_text(text: &[u16], out: &mut String) {
    out.push('"');
    for c in char::decode_utf16(text.iter().copied()) {
        let _ = match c {
            Ok('"') => out.write_str("\\\""),
            Ok('\\') => out.write_str("\\\\"),
            Ok('\u{8}') => out.write_str("\\b"),
            Ok('\u{c}') => out.write_str("\\f"),
            Ok('\n') => out.write_str("\\n"),
            Ok('\r') => out.write_str("\\r"),
            Ok('\t') => out.write_str("\\t"),
            Ok(c) if c < ' ' => write!(out, "\\u{:04x}", u32::from(c)),
            Ok(c) => out.write_char(c),
            Err(half) => write!(out, "\\u{:04x}", half.unpaired_surrogate()),
        };
    }
    out.push('"');
}

pub fn sha256(text: &str) -> String {
    let sum = Sha256::digest(text);
    sum.iter().fold(String::with_capacity(64), |mut all, b| {
        let _ = write!(all, "{b:02x}");
        all
    })
}

pub fn text_hash(text: &[u16], kind: Kind) -> String {
    let mut json = format!("[{VERSION},\"{DOC_PROMPT}\",");
    match kind {
        Kind::Transcript => {}
        Kind::Meta => json += "\"meta\",",
        Kind::Summary => json += "\"summary\",",
    }
    json_text(text, &mut json);
    json.push(']');
    sha256(&json)
}

/// The rules of one language.
struct Cutter {
    sentences: SentenceSegmenter,
    words: WordSegmenter,
}

impl Cutter {
    fn new(language: &str) -> Self {
        let wanted: Option<LanguageIdentifier> = language.parse().ok();
        let locale = wanted.as_ref();
        let mut sentences = SentenceBreakOptions::default();
        sentences.content_locale = locale;
        let mut words = WordBreakOptions::default();
        words.content_locale = locale;
        // The data is in the program, so it is always there.
        Self {
            sentences: SentenceSegmenter::try_new(sentences).expect("the rules of sentences"),
            words: WordSegmenter::try_new_auto(words).expect("the rules of words"),
        }
    }

    /// At the edges of words, into parts of at most `TARGET` tokens.
    fn by_words(&self, text: &[u16], start: usize, end: usize) -> Vec<(usize, usize)> {
        let mut parts = vec![];
        let (mut from, mut last) = (start, start);
        for edge in self
            .words
            .as_borrowed()
            .segment_utf16(&text[start..end])
            .skip(1)
        {
            let edge = start + edge;
            if last > from && tokens(&text[from..edge]) > TARGET {
                parts.push((from, last));
                from = last;
            }
            last = edge;
        }
        if last > from {
            parts.push((from, last));
        }
        // One "word" that is too long has no edge: then by signs.
        let small = |(s, e): (usize, usize)| {
            let step = if tokens(&text[s..e]) <= MOST {
                e - s
            } else {
                TARGET
            };
            (s..e)
                .step_by(step.max(1))
                .map(move |i| (i, e.min(i + step)))
                .collect::<Vec<_>>()
        };
        parts.into_iter().flat_map(small).collect()
    }

    fn split(&self, text: &[u16], segment: usize) -> Vec<Unit> {
        let mut sentences = vec![];
        let mut start = 0;
        for end in self.sentences.as_borrowed().segment_utf16(text).skip(1) {
            match tokens(&text[start..end]) > MOST {
                true => sentences.extend(self.by_words(text, start, end)),
                false => sentences.push((start, end)),
            }
            start = end;
        }
        let sizes: Vec<usize> = sentences
            .iter()
            .map(|(s, e)| tokens(&text[*s..*e]))
            .collect();
        let unit = |group: Group| Unit {
            segment,
            start: sentences[group.from].0,
            end: (group.to < sentences.len()).then(|| sentences[group.to - 1].1),
            tokens: group.tokens,
        };
        pack(&sizes).into_iter().map(unit).collect()
    }
}

/// A whole text, or a part of a long one.
struct Unit {
    segment: usize,
    start: usize,
    end: Option<usize>,
    tokens: usize,
}

struct Group {
    from: usize,
    to: usize,
    tokens: usize,
}

/// Whole parts up to `TARGET` tokens. The next group starts with the last parts of the one before, up to
/// `OVERLAP` tokens.
fn pack(sizes: &[usize]) -> Vec<Group> {
    let mut groups = vec![];
    let mut from = 0;
    while from < sizes.len() {
        let (mut to, mut sum) = (from, 0);
        while to < sizes.len() && (to == from || sum + sizes[to] <= TARGET) {
            sum += sizes[to];
            to += 1;
        }
        groups.push(Group {
            from,
            to,
            tokens: sum,
        });
        if to >= sizes.len() {
            break;
        }
        let (mut back, mut again) = (to, 0);
        while back - 1 > from && again + sizes[back - 1] <= OVERLAP {
            back -= 1;
            again += sizes[back];
        }
        from = back;
    }
    groups
}

/// The text from `start` in the first one to `end` in the last one, with one space between them.
pub fn span(texts: &[&[u16]], start: usize, end: Option<usize>) -> Vec<u16> {
    let mut out = vec![];
    for (i, text) in texts.iter().enumerate() {
        let to = end
            .filter(|_| i + 1 == texts.len())
            .unwrap_or(text.len())
            .min(text.len());
        let from = if i == 0 { start.min(to) } else { 0 };
        let part = trim(&text[from..to]);
        if part.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(u16::from(b' '));
        }
        out.extend_from_slice(part);
    }
    out
}

/// The pieces of one transcript or of one summary.
pub fn chunks(all: &[Segment], language: Option<&str>, kind: Kind) -> Vec<Chunk> {
    let language = language
        .filter(|l| !l.is_empty() && *l != "auto")
        .unwrap_or("en");
    let all: Vec<&Segment> = all
        .iter()
        .filter(|s| !s.id.is_empty() && !trim(&s.text).is_empty())
        .collect();
    // Most meetings have no text that is so long.
    let mut cutter = None;
    let mut units = vec![];
    for (segment, s) in all.iter().enumerate() {
        let tokens = tokens(&s.text);
        if tokens > TARGET {
            let cutter = cutter.get_or_insert_with(|| Cutter::new(language));
            units.extend(cutter.split(&s.text, segment));
        } else {
            units.push(Unit {
                segment,
                start: 0,
                end: None,
                tokens,
            });
        }
    }
    let mut groups = pack(&units.iter().map(|u| u.tokens).collect::<Vec<_>>());
    if let [.., before, end] = &mut groups[..] {
        let added: usize = units[before.to..end.to].iter().map(|u| u.tokens).sum();
        if end.tokens < SHORT_END && before.tokens + added <= MOST {
            (before.to, before.tokens) = (end.to, before.tokens + added);
            groups.pop();
        }
    }
    let chunk = |group: Group| {
        let units = &units[group.from..group.to];
        let (first, last) = (&units[0], &units[units.len() - 1]);
        let segments = &all[first.segment..=last.segment];
        let texts: Vec<&[u16]> = segments.iter().map(|s| &*s.text).collect();
        let text = span(&texts, first.start, last.end);
        Chunk {
            segments: segments.iter().map(|s| s.id.clone()).collect(),
            start: first.start,
            end: last.end,
            start_ms: segments[0].start_ms,
            end_ms: segments[segments.len() - 1].end_ms,
            tokens: tokens(&text),
            hash: text_hash(&text, kind),
            text,
        }
    };
    groups.into_iter().map(chunk).collect()
}
