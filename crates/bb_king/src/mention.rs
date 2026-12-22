//! The one definition of what an `@name` mention is, for parsed text and plain strings.

use std::ops::Range;

use regex::Regex;

use crate::dialect::{Dialect, DialectError};

/// 1 to 30 letters, digits, `_` or `-`.
pub(crate) const DEFAULT_PATTERN: &str = "[A-Za-z0-9_-]{1,30}";

/// An `@name` found in a string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionMatch<'t> {
    /// The name, without the `@`.
    pub name: &'t str,
    /// Where the mention is, with the `@`, in bytes.
    pub range: Range<usize>,
}

/// Compiles a name pattern. The match starts right after the `@` and must end at a word
/// boundary, so `@bob-` is a mention of `bob`.
pub(crate) fn compile(pattern: &str) -> Result<Regex, DialectError> {
    // Compiled alone first: a pattern such as `a)(b` must not pass by closing the group.
    Regex::new(pattern)
        .and_then(|_| Regex::new(&format!(r"\A(?:{pattern})\b")))
        .map_err(|e| DialectError(format!("the mention pattern is not valid: {e}")))
}

impl Dialect {
    /// Finds every mention in a plain string, by the rule parsing uses.
    ///
    /// ```
    /// let found = bb_king::Dialect::default().find_mentions("mail@host, hi @bob");
    /// assert_eq!(found.len(), 1);
    /// assert_eq!((found[0].name, found[0].range.clone()), ("bob", 14..18));
    /// ```
    #[must_use]
    pub fn find_mentions<'t>(&self, text: &'t str) -> Vec<MentionMatch<'t>> {
        let mut found = Vec::new();
        let mut from = 0;
        while let Some(n) = text[from..].find('@') {
            let at = from + n;
            from = at + 1;
            let before = text[..at].chars().next_back();
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '&') {
                continue;
            }
            if let Some(m) = self.0.mention.find(&text[from..])
                && !m.is_empty()
            {
                from += m.end();
                found.push(MentionMatch {
                    name: m.as_str(),
                    range: at..from,
                });
            }
        }
        found
    }
}
