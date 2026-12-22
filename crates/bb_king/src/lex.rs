//! The first two parse passes: find verbatim regions, then turn the source into tokens.
//!
//! Both are linear for any input. Input made of many unfinished tags is the danger: each
//! `[` could trigger a scan to the end. Two rules prevent that:
//!
//! - The next `]` and the next `"` are remembered and only searched for again once passed.
//! - A reading that honours quotation marks may run past the first `]`, and may fail
//!   there. The keys such a reading passed are remembered, and a later reading that
//!   reaches one of them fails at once. Unquoted values end where the next key starts,
//!   and quoted ones at the next `"`, so no stretch of text is scanned from two keys.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::dialect::{Builtin, Container, Dialect, OnInvalid, Output, TagDef};
use crate::tree::normalize;
use crate::value::ArgType;

pub(crate) const NONE: usize = usize::MAX;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Open,
    Close,
    Singleton,
    /// A whole verbatim tag, from its opening to its closing tag.
    Verbatim {
        content: Range<usize>,
    },
    /// The item marker `[*]`.
    Star,
    /// A known tag that can only be text, such as a verbatim tag that is never closed.
    Stray,
}

#[derive(Debug)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) range: Range<usize>,
    /// Where the opening tag ends. Differs from the range's end only for verbatim tags.
    pub(crate) head_end: usize,
    pub(crate) tag: usize,
    pub(crate) args: Vec<(usize, String)>,
    /// The arguments are invalid and the definition makes such a tag text.
    pub(crate) refused: bool,
    /// The index of the matching closing token, set by the pairing pass.
    pub(crate) partner: usize,
    /// For a token that starts an item, row or cell: the token that starts the next one
    /// or ends the container. Set by the build pass.
    pub(crate) next_part: usize,
}

struct Value {
    range: Range<usize>,
    quoted: bool,
}

enum RawArgs {
    None,
    Single(Value),
    Keyed(Vec<(Range<usize>, Value)>),
}

struct Head {
    end: usize,
    args: RawArgs,
}

/// Remembers the next position of a byte, so that asking again costs nothing.
struct Seek {
    needle: u8,
    from: usize,
    at: usize,
}

impl Seek {
    fn new(needle: u8) -> Self {
        Self {
            needle,
            from: 1,
            at: 0,
        }
    }

    /// The first position of the byte at or after `from`, or the input's length.
    fn next(&mut self, bytes: &[u8], from: usize, steps: &mut usize) -> usize {
        if from < self.from || from > self.at {
            let found = bytes[from..].iter().position(|b| *b == self.needle);
            self.from = from;
            self.at = found.map_or(bytes.len(), |n| from + n);
            *steps += self.at - from + 1;
        }
        self.at
    }
}

struct Heads<'a> {
    bytes: &'a [u8],
    bracket: Seek,
    quote: Seek,
    /// Keys from which a reading that honours quotation marks fails.
    failed_keys: HashSet<usize>,
    steps: usize,
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// The end of a name of 1 to 20 letters that starts at `at`.
fn name_end(bytes: &[u8], at: usize) -> Option<usize> {
    let rest = &bytes[at.min(bytes.len())..];
    let n = rest
        .iter()
        .take(21)
        .take_while(|b| b.is_ascii_alphabetic())
        .count();
    (1..=20).contains(&n).then_some(at + n)
}

/// The end of the key of an argument. Unlike a tag name it may hold digits, after a letter.
fn key_end(bytes: &[u8], at: usize) -> Option<usize> {
    let rest = &bytes[at.min(bytes.len())..];
    let n = rest
        .iter()
        .take(21)
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    ((1..=20).contains(&n) && rest[0].is_ascii_alphabetic()).then_some(at + n)
}

/// Whether the `]` at `bracket` ends a closing tag that starts at or after `from`.
fn ends_closing_tag(bytes: &[u8], from: usize, bracket: usize) -> bool {
    let value = &bytes[from..bracket];
    let n = value
        .iter()
        .rev()
        .take(21)
        .take_while(|b| b.is_ascii_alphabetic())
        .count();
    (1..=20).contains(&n) && value[..value.len() - n].ends_with(b"[/")
}

/// The end of the closing tag that starts at `at`, and its name.
fn closing_tag(bytes: &[u8], at: usize) -> Option<(Range<usize>, usize)> {
    let end = name_end(bytes, at + 2)?;
    (bytes.get(end) == Some(&b']')).then_some((at + 2..end, end + 1))
}

/// Whether the `[` at `at` could begin a tag or marker of the dialect, given the right
/// text after it.
pub(crate) fn may_start_tag(source: &str, at: usize, dialect: &Dialect) -> bool {
    let bytes = source.as_bytes();
    let name = at + 1 + usize::from(bytes.get(at + 1) == Some(&b'/'));
    let known = |end: usize| dialect.lookup(&source[name..end]).is_some();
    // At the end of the text, more letters could follow.
    bytes.get(at + 1) == Some(&b'*') || name_end(bytes, name).is_some_and(known)
}

/// The position of the `"` that ends a quoted value whose text starts at `at`.
fn quoted_end(bytes: &[u8], mut at: usize) -> Option<usize> {
    loop {
        match bytes.get(at)? {
            b'"' => return Some(at),
            b'\\' if matches!(bytes.get(at + 1), Some(b'"' | b'\\')) => at += 2,
            _ => at += 1,
        }
    }
}

/// Reads ` key=value ...]` from `at`. Fails with the position it got to.
///
/// Honours quotation marks if `failed` is given. It holds the keys that are known to lead
/// to a failure, and this adds to it.
fn keyed(bytes: &[u8], at: usize, mut failed: Option<&mut HashSet<usize>>) -> Result<Head, usize> {
    let mut keys = Vec::new();
    let result = read_keyed(bytes, at, |key| {
        keys.push(key);
        failed.as_ref().map(|failed| failed.contains(&key))
    });
    if let (Err(_), Some(failed)) = (&result, &mut failed) {
        failed.extend(keys);
    }
    result
}

/// The loop of [`keyed`]. `visit` is told of each key, and answers whether it is known to
/// fail, or `None` if quotation marks have no meaning.
fn read_keyed(
    bytes: &[u8],
    mut at: usize,
    mut visit: impl FnMut(usize) -> Option<bool>,
) -> Result<Head, usize> {
    let skip_space = |mut i: usize| {
        while bytes.get(i).is_some_and(|b| is_space(*b)) {
            i += 1;
        }
        i
    };
    let key_at = |i| key_end(bytes, i).filter(|end| bytes.get(*end) == Some(&b'='));
    let mut args = Vec::new();
    loop {
        let key = skip_space(at);
        if bytes.get(key) == Some(&b']') && !args.is_empty() {
            return Ok(Head {
                end: key + 1,
                args: RawArgs::Keyed(args),
            });
        }
        let key_end = key_at(key).ok_or(key)?;
        let start = key_end + 1;
        let known = visit(key);
        if known == Some(true) {
            return Err(key);
        }
        if known.is_some() && bytes.get(start) == Some(&b'"') {
            let end = quoted_end(bytes, start + 1).ok_or(bytes.len())?;
            if !bytes
                .get(end + 1)
                .is_some_and(|b| is_space(*b) || *b == b']')
            {
                return Err(end + 1);
            }
            args.push((
                key..key_end,
                Value {
                    range: start + 1..end,
                    quoted: true,
                },
            ));
            at = end + 1;
            continue;
        }
        let mut end = start;
        let mut value_end = start;
        loop {
            match bytes.get(end) {
                None => return Err(end),
                Some(b']') if ends_closing_tag(bytes, start, end) => return Err(end),
                Some(b']') => break,
                Some(b) if is_space(*b) => {
                    let next = skip_space(end);
                    if key_at(next).is_some() {
                        break;
                    }
                    end = next;
                }
                Some(_) => {
                    end += 1;
                    value_end = end;
                }
            }
        }
        args.push((
            key..key_end,
            Value {
                range: start..value_end,
                quoted: false,
            },
        ));
        at = end;
    }
}

impl<'a> Heads<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            bytes: source.as_bytes(),
            bracket: Seek::new(b']'),
            quote: Seek::new(b'"'),
            failed_keys: HashSet::new(),
            steps: 0,
        }
    }

    /// Reads the rest of an opening tag whose name ends at `at`.
    fn read(&mut self, at: usize) -> Option<Head> {
        let bytes = self.bytes;
        match bytes.get(at)? {
            b']' => {
                return Some(Head {
                    end: at + 1,
                    args: RawArgs::None,
                });
            }
            b'=' => {}
            b if is_space(*b) => {}
            _ => return None,
        }
        let bracket = self.bracket.next(bytes, at, &mut self.steps);
        if bracket == bytes.len() {
            return None;
        }
        let has_quote = self.quote.next(bytes, at, &mut self.steps) < bracket;
        if has_quote {
            match self.read_quoted(at) {
                Ok(head) => {
                    self.steps += head.end - at;
                    return Some(head);
                }
                Err(failed_at) => {
                    self.steps += failed_at - at;
                }
            }
        }
        self.read_plain(at)
    }

    /// Reads the rest of an opening tag without honouring quotation marks: it ends at the
    /// first `]`, and is not a tag if that would end a closing tag.
    fn read_plain(&mut self, at: usize) -> Option<Head> {
        let bytes = self.bytes;
        match bytes.get(at)? {
            b']' => {
                return Some(Head {
                    end: at + 1,
                    args: RawArgs::None,
                });
            }
            b'=' => {}
            b if is_space(*b) => {}
            _ => return None,
        }
        let bracket = self.bracket.next(bytes, at, &mut self.steps);
        if bracket == bytes.len() || ends_closing_tag(bytes, at, bracket) {
            return None;
        }
        if bytes[at] == b'=' {
            let value = Value {
                range: at + 1..bracket,
                quoted: false,
            };
            return Some(Head {
                end: bracket + 1,
                args: RawArgs::Single(value),
            });
        }
        let head = keyed(bytes, at, None).ok()?;
        self.steps += head.end - at;
        Some(head)
    }

    fn read_quoted(&mut self, at: usize) -> Result<Head, usize> {
        let bytes = self.bytes;
        if bytes[at] != b'=' {
            return keyed(bytes, at, Some(&mut self.failed_keys));
        }
        if bytes.get(at + 1) != Some(&b'"') {
            return Err(at);
        }
        let end = quoted_end(bytes, at + 2).ok_or(bytes.len())?;
        if bytes.get(end + 1) != Some(&b']') {
            return Err(end + 1);
        }
        let value = Value {
            range: at + 2..end,
            quoted: true,
        };
        Ok(Head {
            end: end + 2,
            args: RawArgs::Single(value),
        })
    }
}

/// Pass 1: where each verbatim tag's content ends.
///
/// For every opening and closing tag of one verbatim name, `closer` is the closing tag
/// that ends content starting just before it. Content is looked up from the true end of
/// an opening tag, so what is inside that tag, or before it, cannot change the answer.
///
/// Opening tags within content are recognised by the plain reading only. That reading
/// never contains a closing tag, so stray quotation marks cannot hide one.
#[derive(Default)]
struct VerbatimTags {
    starts: Vec<usize>,
    closer: Vec<Option<Range<usize>>>,
    next: usize,
}

impl VerbatimTags {
    /// The closing tag of content that starts at `at`. Calls must not go backwards.
    fn close(&mut self, at: usize) -> Option<Range<usize>> {
        while self.starts.get(self.next).is_some_and(|start| *start < at) {
            self.next += 1;
        }
        self.closer.get(self.next)?.clone()
    }
}

/// Where a tag starts and, for a closing tag, its whole range.
type VerbatimTag = (usize, Option<Range<usize>>);

fn verbatim_index(
    source: &str,
    dialect: &Dialect,
    steps: &mut usize,
) -> HashMap<usize, VerbatimTags> {
    let bytes = source.as_bytes();
    let mut heads = Heads::new(source);
    let mut seek = Seek::new(b'[');
    let mut found: HashMap<usize, Vec<VerbatimTag>> = HashMap::new();
    let mut at = 0;
    loop {
        at = seek.next(bytes, at, steps);
        if at == bytes.len() {
            break;
        }
        *steps += 1;
        let verbatim = |name: Range<usize>| {
            dialect
                .lookup(&source[name])
                .filter(|t| dialect.tag(*t).verbatim)
        };
        let mut next = at + 1;
        if bytes.get(at + 1) == Some(&b'/') {
            if let Some((name, end)) = closing_tag(bytes, at)
                && let Some(tag) = verbatim(name)
            {
                found.entry(tag).or_default().push((at, Some(at..end)));
                next = end;
            }
        } else if let Some(end) = name_end(bytes, at + 1)
            && let Some(tag) = verbatim(at + 1..end)
            && let Some(head) = heads.read_plain(end)
        {
            found.entry(tag).or_default().push((at, None));
            next = head.end;
        }
        at = next;
    }
    *steps += heads.steps;
    found
        .into_iter()
        .map(|(tag, tags)| (tag, closers(tags)))
        .collect()
}

fn closers(tags: Vec<VerbatimTag>) -> VerbatimTags {
    let mut partner = vec![NONE; tags.len()];
    let mut open = Vec::new();
    for (i, (_, close)) in tags.iter().enumerate() {
        if close.is_none() {
            open.push(i);
        } else if let Some(start) = open.pop() {
            partner[start] = i;
        }
    }
    // From the end: a nested pair is skipped by taking the answer from just after it.
    let mut closer: Vec<Option<Range<usize>>> = vec![None; tags.len()];
    for i in (0..tags.len()).rev() {
        closer[i] = match &tags[i].1 {
            Some(close) => Some(close.clone()),
            None if partner[i] == NONE => None,
            None => closer.get(partner[i] + 1).cloned().flatten(),
        };
    }
    let starts = tags.into_iter().map(|(start, _)| start).collect();
    VerbatimTags {
        starts,
        closer,
        next: 0,
    }
}

/// Passes 1 and 2: the tokens of `source` in order. What lies between them is text.
pub(crate) fn lex(source: &str, dialect: &Dialect, steps: &mut usize) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut verbatim = verbatim_index(source, dialect, steps);
    let has_lists = dialect
        .0
        .tags
        .iter()
        .any(|t| t.container == Container::List);
    let mut heads = Heads::new(source);
    let mut seek = Seek::new(b'[');
    let mut tokens = Vec::new();
    let mut at = 0;
    loop {
        at = seek.next(bytes, at, steps);
        if at == bytes.len() {
            break;
        }
        *steps += 1;
        let token = match bytes.get(at + 1) {
            Some(b'*') if has_lists && bytes.get(at + 2) == Some(&b']') => {
                Some(Token::new(TokenKind::Star, at..at + 3, NONE))
            }
            Some(b'/') => closing_tag(bytes, at).and_then(|(name, end)| {
                let tag = dialect.lookup(&source[name])?;
                let def = dialect.tag(tag);
                let stray = def.singleton || def.verbatim;
                let kind = if stray {
                    TokenKind::Stray
                } else {
                    TokenKind::Close
                };
                Some(Token::new(kind, at..end, tag))
            }),
            _ => opening(source, dialect, &mut heads, &mut verbatim, at),
        };
        at = token.as_ref().map_or(at + 1, |t| t.range.end);
        tokens.extend(token);
    }
    *steps += heads.steps;
    tokens
}

impl Token {
    fn new(kind: TokenKind, range: Range<usize>, tag: usize) -> Self {
        Self {
            kind,
            head_end: range.end,
            range,
            tag,
            args: Vec::new(),
            refused: false,
            partner: NONE,
            next_part: NONE,
        }
    }
}

fn opening(
    source: &str,
    dialect: &Dialect,
    heads: &mut Heads<'_>,
    verbatim: &mut HashMap<usize, VerbatimTags>,
    at: usize,
) -> Option<Token> {
    let end = name_end(source.as_bytes(), at + 1)?;
    let tag = dialect.lookup(&source[at + 1..end])?;
    let head = heads.read(end)?;
    let def = dialect.tag(tag);
    let mut token = Token::new(TokenKind::Open, at..head.end, tag);
    if def.singleton {
        token.kind = TokenKind::Singleton;
    } else if def.verbatim {
        token.kind = match verbatim.get_mut(&tag).and_then(|tags| tags.close(head.end)) {
            Some(close) => {
                token.range.end = close.end;
                TokenKind::Verbatim {
                    content: head.end..close.start,
                }
            }
            None => TokenKind::Stray,
        };
    }
    if !matches!(def.output, Output::Builtin(Builtin::Nobbc)) {
        token.args = declared_args(source, def, head.args);
    }
    token.refused = def.on_invalid == OnInvalid::Literal
        && !args_valid(def, &token.args, &dialect.settings().url_schemes);
    Some(token)
}

/// Whether every given argument is valid and every required one is present.
pub(crate) fn args_valid(def: &TagDef, args: &[(usize, String)], schemes: &[String]) -> bool {
    def.args.iter().enumerate().all(
        |(i, arg)| match args.iter().find(|(given, _)| *given == i) {
            // An empty text is no text: a tag that needs a name or title has none.
            Some((_, value)) => arg
                .ty
                .accept(value, schemes)
                .is_some_and(|v| !(arg.required && arg.ty == ArgType::Text && v.is_empty())),
            None => !arg.required,
        },
    )
}

/// Keeps the arguments the tag declares, ordered by declaration. The first of a repeated
/// key wins.
fn declared_args(source: &str, def: &TagDef, raw: RawArgs) -> Vec<(usize, String)> {
    let index = |name: &str| {
        def.args
            .iter()
            .position(|a| a.name.eq_ignore_ascii_case(name))
    };
    let text = |value: &Value| {
        let text = normalize(&source[value.range.clone()]);
        if value.quoted {
            unescape(&text)
        } else {
            text.trim().to_owned()
        }
    };
    let mut args = Vec::new();
    match raw {
        RawArgs::None => {}
        RawArgs::Single(value) => {
            let Some(main) = def.value_arg.as_deref().and_then(index) else {
                return args;
            };
            let mut main_value = text(&value);
            if let Some(name) = &def.trailing_arg
                && !value.quoted
                && let Some((before, number)) = split_trailing(&main_value, name)
                && let Some(trailing) = index(name)
            {
                args.push((trailing, number.to_owned()));
                main_value = before.to_owned();
            }
            args.push((main, main_value));
        }
        RawArgs::Keyed(pairs) => {
            for (key, value) in &pairs {
                if let Some(i) = index(&source[key.clone()])
                    && !args.iter().any(|(given, _)| *given == i)
                {
                    args.push((i, text(value)));
                }
            }
        }
    }
    args.sort_by_key(|(i, _)| *i);
    args
}

/// Splits `Bob post=12` into `Bob` and `12`.
fn split_trailing<'v>(value: &'v str, name: &str) -> Option<(&'v str, &'v str)> {
    let (before, last) = value.trim_end().rsplit_once([' ', '\t', '\n'])?;
    let (key, number) = last.split_once('=')?;
    let digits = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    (digits && key.eq_ignore_ascii_case(name)).then_some((before.trim_end(), number))
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let escaped = (c == '\\').then(|| chars.next_if(|next| matches!(next, '"' | '\\')));
        out.push(escaped.flatten().unwrap_or(c));
    }
    out
}
