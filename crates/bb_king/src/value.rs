//! Argument types: the only way a value typed by an author can reach an attribute.
//!
//! Each type validates the raw text of an argument and returns the exact string to
//! output, or nothing. Escaping is not done here; the HTML writer escapes every value
//! again on its way out, so a mistake in this file cannot break out of an attribute.

use url::{ParseError, Url};

/// The type of a tag argument. A value is output only after its type accepts it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ArgType {
    /// A whole number between `min` and `max`, both included.
    Integer {
        /// The smallest accepted value.
        min: i64,
        /// The largest accepted value.
        max: i64,
    },
    /// One of a fixed set. An exact match wins; otherwise case is ignored.
    OneOf(Vec<String>),
    /// `#` and 3 to 6 hex digits, or a name of 1 to 20 letters.
    Color,
    /// A font size: digits with a unit, or a bare number (1 to 7 is a step on SMF's scale, any other is points).
    Size,
    /// A font list: letters, spaces, hyphens and commas, at most 100 characters.
    Font,
    /// A link target that passes the dialect's URL policy.
    Url,
    /// Any text. Newlines are removed.
    Text,
    /// 1 to 64 ASCII letters, digits, `_` or `-`.
    Identifier,
}

impl ArgType {
    /// Returns the text to output for `raw`, or `None` when the value is invalid.
    pub(crate) fn accept(&self, raw: &str, schemes: &[String]) -> Option<String> {
        match self {
            Self::Integer { min, max } => integer(raw)
                .filter(|n| (min..=max).contains(&n))
                .map(|n| n.to_string()),
            Self::OneOf(values) => {
                let raw = raw.trim();
                values
                    .iter()
                    .find(|v| *v == raw)
                    .or_else(|| values.iter().find(|v| v.eq_ignore_ascii_case(raw)))
                    .cloned()
            }
            Self::Color => color(raw),
            Self::Size => font_size(raw),
            Self::Font => font(raw),
            Self::Url => clean_url(raw, schemes),
            Self::Text => Some(one_line(raw)),
            Self::Identifier => {
                let raw = raw.trim();
                let valid = (1..=64).contains(&raw.len())
                    && raw
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
                valid.then(|| raw.to_owned())
            }
        }
    }
}

/// Removes newlines. No attribute has a use for one, and deleting (instead of
/// replacing with a space) keeps a broken URL or class name in one piece.
pub(crate) fn one_line(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| !matches!(c, '\n' | '\r'))
        .collect()
}

/// A whole number, with surrounding space allowed.
pub(crate) fn integer(raw: &str) -> Option<i64> {
    let raw = raw.trim();
    let digits = raw.strip_prefix('-').unwrap_or(raw);
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then(|| raw.parse().ok())?
}

fn color(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let valid = match raw.strip_prefix('#') {
        Some(hex) => (3..=6).contains(&hex.len()) && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        None => (1..=20).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_alphabetic()),
    };
    valid.then(|| raw.to_owned())
}

/// 1 to 3 digits with `px`, `pt`, `em` or `rem` pass through. A bare 1 to 7 is a step on
/// SMF's scale (its `Subs.php`), and any other bare number is points.
fn font_size(raw: &str) -> Option<String> {
    const SMF_SCALE: [&str; 7] = [
        "0.7em", "1.0em", "1.35em", "1.45em", "2.0em", "2.65em", "3.95em",
    ];
    let raw = raw.trim();
    let digits = raw.bytes().take_while(u8::is_ascii_digit).count();
    let (number, unit) = raw.split_at(digits);
    if !(1..=3).contains(&digits) {
        return None;
    }
    // Sanitizers write numbers without leading zeros, so do that here.
    let number = match number.trim_start_matches('0') {
        "" => "0",
        number => number,
    };
    match unit {
        "px" | "pt" | "em" | "rem" => Some(format!("{number}{unit}")),
        "" => match number {
            "1" | "2" | "3" | "4" | "5" | "6" | "7" => {
                Some(SMF_SCALE[usize::from(number.as_bytes()[0] - b'1')].to_owned())
            }
            _ => Some(format!("{number}pt")),
        },
        _ => None,
    }
}

fn font(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let valid = (1..=100).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphabetic() || matches!(b, b' ' | b'-' | b','));
    valid.then(|| raw.to_owned())
}

/// Applies the URL policy: an allowed scheme or a relative target, and nothing that a
/// browser would read as another host.
///
/// Control characters are removed first, because browsers ignore some of them inside a
/// scheme. An absolute URL must also parse. nh3 uses the same parser and drops what it
/// rejects, so accepting such a URL here would break the promise that nh3 keeps our output.
pub(crate) fn clean_url(raw: &str, schemes: &[String]) -> Option<String> {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim();
    let mut start = cleaned.chars();
    let is_slash = |c: Option<char>| matches!(c, Some('/' | '\\'));
    if cleaned.is_empty() || (is_slash(start.next()) && is_slash(start.next())) {
        return None;
    }
    // Judged with spaces removed too: stricter than browsers, never laxer.
    let probe: String = cleaned.chars().filter(|c| !c.is_whitespace()).collect();
    if let Some(colon) = probe.find(':') {
        let scheme = &probe[..colon];
        let is_scheme = !scheme.contains(['/', '\\', '?', '#']);
        if is_scheme && !schemes.iter().any(|s| s.eq_ignore_ascii_case(scheme)) {
            return None;
        }
    }
    match Url::parse(cleaned) {
        Ok(url) if schemes.iter().any(|s| s == url.scheme()) => Some(cleaned.to_owned()),
        Err(ParseError::RelativeUrlWithoutBase) => Some(cleaned.to_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schemes() -> Vec<String> {
        ["http", "https", "mailto"].map(String::from).to_vec()
    }

    fn check(ty: &ArgType, cases: &[(&str, Option<&str>)]) {
        for (raw, expected) in cases {
            assert_eq!(
                ty.accept(raw, &schemes()).as_deref(),
                *expected,
                "{ty:?} on {raw:?}"
            );
        }
    }

    #[test]
    fn integers() {
        check(
            &ArgType::Integer { min: 1, max: 10 },
            &[
                ("1", Some("1")),
                (" 10 ", Some("10")),
                ("007", Some("7")),
                ("0", None),
                ("11", None),
                ("-1", None),
                ("", None),
                ("+3", None),
                ("1.5", None),
                ("99999999999999999999", None),
            ],
        );
        check(
            &ArgType::Integer { min: -5, max: 5 },
            &[("-5", Some("-5")), ("--5", None)],
        );
    }

    #[test]
    fn fixed_sets_prefer_an_exact_match() {
        let ty = ArgType::OneOf(["a", "A", "left"].map(String::from).to_vec());
        check(
            &ty,
            &[
                ("a", Some("a")),
                ("A", Some("A")),
                ("LEFT", Some("left")),
                ("b", None),
            ],
        );
    }

    #[test]
    fn colors() {
        check(
            &ArgType::Color,
            &[
                ("#abc", Some("#abc")),
                (" #FF0000 ", Some("#FF0000")),
                ("red", Some("red")),
                ("#ab", None),
                ("#1234567", None),
                ("#ggg", None),
                ("", None),
                ("abcdefghijklmnopqrstu", None),
                ("red;position:fixed", None),
                ("rgb(1,2,3)", None),
            ],
        );
    }

    #[test]
    fn sizes() {
        check(
            &ArgType::Size,
            &[
                ("14px", Some("14px")),
                ("1em", Some("1em")),
                ("999rem", Some("999rem")),
                ("1", Some("0.7em")),
                ("3", Some("1.35em")),
                ("7", Some("3.95em")),
                ("8", Some("8pt")),
                ("12", Some("12pt")),
                ("0", Some("0pt")),
                ("01", Some("0.7em")),
                ("010px", Some("10px")),
                ("00em", Some("0em")),
                ("1000px", None),
                ("1.1em", None),
                ("12vw", None),
                ("small", None),
                ("", None),
            ],
        );
    }

    #[test]
    fn fonts() {
        let long = "a".repeat(101);
        check(
            &ArgType::Font,
            &[
                ("Verdana, sans-serif", Some("Verdana, sans-serif")),
                ("a;b", None),
                ("a\nb", None),
                ("'Arial'", None),
                ("", None),
                (&long, None),
            ],
        );
    }

    #[test]
    fn text_and_identifiers() {
        check(&ArgType::Text, &[(" a\nb <c> ", Some("ab <c>"))]);
        check(
            &ArgType::Identifier,
            &[("a-b_1", Some("a-b_1")), ("a b", None), ("", None)],
        );
    }

    #[test]
    fn urls() {
        check(
            &ArgType::Url,
            &[
                ("http://e.example/", Some("http://e.example/")),
                ("HTTPS://e.example/", Some("HTTPS://e.example/")),
                ("mailto:a@b", Some("mailto:a@b")),
                (" /a/b ", Some("/a/b")),
                ("?t=12:30", Some("?t=12:30")),
                ("#top", Some("#top")),
                ("a/b:c", Some("a/b:c")),
                ("www.e.example", Some("www.e.example")),
                ("http://e.example/\npath", Some("http://e.example/path")),
                ("javascript:alert(1)", None),
                ("JaVaScRiPt:alert(1)", None),
                ("java\tscript:alert(1)", None),
                ("java script:alert(1)", None),
                ("\x01javascript:alert(1)", None),
                ("data:text/html,x", None),
                ("ftp://e.example/", None),
                ("//evil.example/", None),
                ("/\\evil.example/", None),
                ("\\/evil.example/", None),
                ("\\\\evil.example/", None),
                ("/\t/evil.example/", None),
                ("http://[bad/", None),
                ("http://", None),
                ("", None),
                (" \n ", None),
            ],
        );
    }
}
