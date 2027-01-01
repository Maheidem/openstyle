//! No key and no password in an error text, a log or a record.

use regress::Regex;
use std::sync::LazyLock;

/// What a text must hold before a pattern can match, in small letters. The look at it is fast, and the patterns
/// are not: most texts are long and hold no secret.
type Secret = (&'static [&'static str], Regex);

/// The first group of a pattern stays.
static SECRETS: LazyLock<Vec<Secret>> = LazyLock::new(|| {
    const NAMES: &[&str] = &[
        "token",
        "api",
        "secret",
        "passw",
        "signature",
        "credential",
        "authorization",
        "cookie",
    ];
    // The name of a field or of a part of an address. Its limit keeps a huge text fast.
    let name = r"[\w.-]{0,40}(?:token|api[_-]?key|secret|password|passwd|signature|credentials?|authorization|cookie)";
    let all: [(&[&str], String); 11] = [
        // JSON, and JSON inside of a JSON text.
        (NAMES, format!(r#"("{name}"\s*:\s*")(?:[^"\\]|\\.)*"#)),
        (NAMES, format!(r#"(\\+"{name}\\+"\s*:\s*\\+")[^"\\]*"#)),
        (NAMES, format!(r"('{name}'\s*:\s*')[^']*")),
        // A header. Its value can have its kind in front.
        (
            &["api", "authorization", "cookie"],
            r#"(\b(?:[\w-]{0,40}authorization|[\w-]{0,40}api[_-]?key|(?:set-)?cookie)\s*[:=]\s*)(?:(?:Bearer|Basic|Digest|Token|ApiKey)\s+)?[^\s"',;&<>}]+"#.into(),
        ),
        (&["bearer"], r#"\bBearer\s+[^\s"'\\<>]+"#.into()),
        // An address: `?token=…` and `https://name:password@…`.
        (NAMES, format!(r#"(\b{name}=)[^&\s"'<>]+"#)),
        (&["key=", "sig=", "auth="], r#"(\b(?:key|sig|auth)=)[^&\s"'<>]+"#.into()),
        (&["://"], r"(:\/\/)[^\/\s@]+(?=@)".into()),
        // The forms of the keys themselves.
        (
            &["sk-", "sk_", "key-", "key_", "xai-", "xai_", "pk-", "pk_"],
            r"\b(?:sk|gsk|key|xai|pk)[-_][\w*.-]{6,}".into(),
        ),
        (&["aiza"], r"\bAIza[\w-]{20,}".into()),
        (&["eyj"], r"\beyJ[\w-]+\.[\w-]+\.[\w-]*".into()),
    ];
    let make = |p: &str| Regex::with_flags(p, "i").unwrap_or_else(|e| panic!("{p}: {e}"));
    all.iter().map(|(words, p)| (*words, make(p))).collect()
});

/// Puts `[key]` in the place of all that looks like a secret.
pub fn hide(text: &str) -> String {
    let mut text = text.to_owned();
    let small = text.to_ascii_lowercase();
    for (words, secret) in SECRETS.iter() {
        if !words.iter().any(|w| small.contains(w)) {
            continue;
        }
        let (mut out, mut last) = (String::new(), 0);
        for m in secret.find_iter(&text) {
            let stays = m.group(1).map_or("", |r| &text[r]);
            // Already hidden.
            if text[m.range()].ends_with("[key]") || text[m.range()].ends_with("[key") {
                continue;
            }
            out += &text[last..m.start()];
            out += stays;
            out += "[key]";
            last = m.end();
        }
        out += &text[last..];
        text = out;
    }
    text
}

/// The value of a field with this name is a secret.
pub fn is_secret(name: &str) -> bool {
    let name: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    let name = name.to_ascii_lowercase();
    [
        "token",
        "apikey",
        "secret",
        "password",
        "passwd",
        "authorization",
        "cookie",
        "credential",
        "credentials",
    ]
    .iter()
    .any(|end| name.ends_with(end))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "Zq9-hidden_77";

    #[test]
    fn each_place_of_a_secret() {
        for text in [
            "x-api-key: {}",
            "X-API-Key={}",
            "x-goog-api-key: {}",
            "Authorization: {}",
            "authorization: Bearer {}",
            "Proxy-Authorization: Basic {}",
            "got authorization=Bearer {}, sorry",
            "Cookie: {}",
            r#"{"api_key":"{}"}"#,
            r#"{"error": {"token" : "{}", "code": 5}}"#,
            r#"{"authorization":"Bearer {}"}"#,
            r#"{"accessToken":"{}"}"#,
            r#"{"client_secret":"a\"{}"}"#,
            r#"{"x-api-key":"{}"#,
            r#"{"body":"{\"api_key\":\"{}\"}"}"#,
            r#"{"body":"{\\\"token\\\": \\\"{}\\\"}"}"#,
            "{'api_key': '{}'}",
            "https://a.io/v1?api_key={}&b=2",
            "https://a.io/v1?b=2&authorization={}",
            "https://a.io/v1?access_token={}",
            "wss://me:{}@a.io/v1",
            "https://{}@a.io/v1",
            "the key sk-{}",
            "Bearer {}",
        ] {
            let hidden = hide(&text.replace("{}", KEY));
            assert!(
                !hidden.contains("hidden") && hidden.contains("[key]"),
                "{text}: {hidden}"
            );
            assert_eq!(hide(&hidden), hidden, "a second time changes nothing");
        }
        let google = format!("AIza{}", "a1".repeat(18));
        assert_eq!(hide(&format!("bad {google}.")), "bad [key].");
        assert_eq!(hide("eyJhbGciOi.eyJzdWIi.c2ln now"), "[key] now");
    }

    #[test]
    fn a_huge_text_is_fast() {
        let began = std::time::Instant::now();
        let talk = "We talk about the plan: who waters the garden? ".repeat(20_000);
        assert_eq!(hide(&talk), talk);
        assert!(began.elapsed().as_secs() < 2, "{:?}", began.elapsed());
        for part in ["x", "a-", "\"a", "token", "://", "eyJ", "Bearer ", "key="] {
            hide(&part.repeat(200_000 / part.len()));
        }
        assert!(began.elapsed().as_secs() < 20, "{:?}", began.elapsed());
    }

    #[test]
    fn all_else_stays() {
        for text in [
            r#"{"error":{"message":"max_tokens: 5 is too large","type":"invalid","param":"max_tokens"}}"#,
            r#"{"prompt_tokens":9000,"context_tokens":8192,"token_count":3}"#,
            "the monkey=ape and key: none",
            "Unexpected token < in JSON at position 5",
            "GET https://a.io/v1/chat?model=nova failed, mail a@b.io",
            "The secret is out. My password policy is strict.",
        ] {
            assert_eq!(hide(text), text);
        }
        assert!(is_secret("X-API-Key") && is_secret("accessToken") && is_secret("Authorization"));
        assert!(!is_secret("max_tokens") && !is_secret("key") && !is_secret("token_count"));
    }
}
