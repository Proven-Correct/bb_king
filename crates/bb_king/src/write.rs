//! Writing BBCode that the parser reads back as intended.
//!
//! Two facts about the parser carry the guarantees here:
//!
//! - A `[` inside `[nobbc]` is text, and nothing else can start a tag.
//! - An opening tag whose text values are all in quotation marks, with `"` and `\`
//!   escaped, is read the same way whatever comes after it. A tag as an author typed it
//!   may not be: an unfinished `"` can find its partner in later text.

use std::fmt::Write;
use std::ops::Range;

use crate::dialect::{Dialect, DialectError, TagDef};
use crate::inspect::{Quote, is_quote};
use crate::lex::may_start_tag;
use crate::parse::parse;
use crate::tree::{Document, Kind, Node};

/// The arguments of a quote to write.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct QuoteFields {
    /// Who is quoted. Empty is the same as none.
    pub author: Option<String>,
    /// The id of the quoted post. A negative number is left out.
    pub post_id: Option<i64>,
    /// SMF's link, such as `msg=5`.
    pub link: Option<String>,
    /// Seconds since 1970.
    pub date: Option<i64>,
}

impl From<Quote> for QuoteFields {
    fn from(quote: Quote) -> Self {
        let Quote {
            author,
            post_id,
            link,
            date,
            ..
        } = quote;
        Self {
            author,
            post_id,
            link,
            date,
        }
    }
}

impl QuoteFields {
    fn opening_tag(&self) -> String {
        let mut out = String::from("[quote");
        let text = |value: &Option<String>| value.clone().filter(|v| !v.is_empty());
        if let Some(author) = text(&self.author) {
            push_arg(&mut out, "author", &author);
        }
        if let Some(id) = self.post_id.filter(|id| *id >= 0) {
            push_arg(&mut out, "post", &id.to_string());
        }
        if let Some(link) = text(&self.link) {
            push_arg(&mut out, "link", &link);
        }
        if let Some(date) = self.date {
            push_arg(&mut out, "date", &date.to_string());
        }
        out + "]"
    }
}

/// Adds ` name=value`: numbers as they are, everything else in quotation marks.
fn push_arg(out: &mut String, name: &str, value: &str) {
    let digits = value.strip_prefix('-').unwrap_or(value);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        write!(out, " {name}={value}").expect("writing to a string cannot fail");
    } else {
        let value = value.replace('\\', "\\\\").replace('"', "\\\"");
        write!(out, " {name}=\"{value}\"").expect("writing to a string cannot fail");
    }
}

/// Returns BBCode that parses to exactly `text`, with no tags.
///
/// Only tags are escaped: an `@name` in the text is still a mention.
///
/// ```
/// assert_eq!(bb_king::escape("a [b] c"), "a [nobbc][[/nobbc]b] c");
/// assert_eq!(bb_king::escape("plain"), "plain");
/// ```
#[must_use]
pub fn escape(text: &str) -> String {
    let (Some(first), Some(last)) = (text.find('['), text.rfind('[')) else {
        return text.to_owned();
    };
    let inside = &text[first..=last];
    let lower = inside.to_ascii_lowercase();
    if lower.contains("[nobbc") || lower.contains("[/nobbc") {
        return text.replace('[', "[nobbc][[/nobbc]");
    }
    format!(
        "{}[nobbc]{inside}[/nobbc]{}",
        &text[..first],
        &text[last + 1..]
    )
}

/// Returns `body` in a quote. The result parses to that one quote, whatever `body`
/// holds and whatever text is put after it.
///
/// Tags in the body keep their meaning, unless the quote pushes them past the dialect's
/// nesting limit. Brackets that match nothing become text.
///
/// ```
/// use bb_king::{Dialect, QuoteFields, quote};
///
/// let fields = QuoteFields { author: Some("Bob".into()), post_id: Some(12), ..Default::default() };
/// let bbcode = quote("[b]hi[/b]", &fields, &Dialect::default())?;
/// assert_eq!(bbcode, "[quote author=\"Bob\" post=12][b]hi[/b][/quote]");
/// # Ok::<(), bb_king::DialectError>(())
/// ```
///
/// # Errors
///
/// Fails if the dialect does not have the built-in `quote` tag.
pub fn quote(body: &str, fields: &QuoteFields, dialect: &Dialect) -> Result<String, DialectError> {
    let tag = dialect.lookup("quote").map(|i| dialect.tag(i));
    if !tag.is_some_and(is_quote) {
        return Err(DialectError(
            "the dialect does not have the built-in tag \"quote\"".into(),
        ));
    }
    let doc = parse(body, dialect);
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    doc.nodes().for_each(|node| seal(node, &doc, &mut edits));
    for head in doc
        .0
        .escapes
        .iter()
        .filter(|head| body[(*head).clone()].contains('"'))
    {
        edits.push((head.clone(), "[nobbc]".to_owned()));
    }
    edits.sort_by_key(|(range, _)| range.start);

    let mut out = fields.opening_tag();
    // The parser removes one newline at each edge of a quote.
    if body.starts_with(['\n', '\r']) {
        out.push('\n');
    }
    out += &splice(body, &edits);
    if body.ends_with('\r') {
        // A lone `\n` would join the `\r` and make one line ending of the two.
        out.push('\r');
    }
    if body.ends_with(['\n', '\r']) {
        out.push('\n');
    }
    Ok(out + "[/quote]")
}

/// Collects the edits after which nothing in the source depends on what follows it.
fn seal(node: Node<'_>, doc: &Document, edits: &mut Vec<(Range<usize>, String)>) {
    let source = doc.source();
    let data = node.data();
    match &data.kind {
        Kind::Text { spans, .. } => {
            for span in spans {
                for (n, _) in source[span.clone()].match_indices('[') {
                    let at = span.start + n;
                    if may_start_tag(source, at, &doc.0.dialect) {
                        edits.push((at..at + 1, "[nobbc][[/nobbc]".to_owned()));
                    }
                }
            }
        }
        Kind::Tag { .. } => {
            if let Some(def) = node.def()
                && source[data.head.clone()].contains('"')
            {
                edits.push((data.head.clone(), opening_tag(node, def)));
            }
        }
    }
    node.children().for_each(|child| seal(child, doc, edits));
}

/// Replaces ranges of `source`, which must be in order and must not overlap.
fn splice(source: &str, edits: &[(Range<usize>, String)]) -> String {
    let mut out = String::with_capacity(source.len());
    let mut from = 0;
    for (range, new) in edits {
        out.push_str(&source[from..range.start]);
        out.push_str(new);
        from = range.end;
    }
    out + &source[from..]
}

/// Gives `change` the arguments of each quote in turn and writes back those it returns.
///
/// For `None` the quote's opening tag stays as it is. Nothing but opening tags of quotes
/// changes. Quotes inside code are not quotes and are left out.
///
/// In a source with unfinished markup, such as a `[code]` or a `"` that is never closed, a
/// new opening tag could change how the rest is read. If that would happen, the source is
/// returned as it is.
///
/// ```
/// use bb_king::{Dialect, QuoteFields, rewrite_quotes};
///
/// let source = "[quote author=Bob link=msg=5]x[/quote]";
/// let result = rewrite_quotes(source, &Dialect::default(), |quote| {
///     Some(QuoteFields { author: quote.author.clone(), post_id: Some(9001), ..Default::default() })
/// });
/// assert_eq!(result, "[quote author=\"Bob\" post=9001]x[/quote]");
/// ```
pub fn rewrite_quotes(
    source: &str,
    dialect: &Dialect,
    mut change: impl FnMut(&Quote) -> Option<QuoteFields>,
) -> String {
    let result = try_rewrite_quotes(source, dialect, |quote| {
        Ok::<_, std::convert::Infallible>(change(quote))
    });
    match result {
        Ok(out) => out,
        Err(never) => match never {},
    }
}

/// [`rewrite_quotes`] with a function that can fail.
///
/// # Errors
///
/// Returns the first error from `change`.
pub fn try_rewrite_quotes<E>(
    source: &str,
    dialect: &Dialect,
    mut change: impl FnMut(&Quote) -> Result<Option<QuoteFields>, E>,
) -> Result<String, E> {
    let doc = parse(source, dialect);
    let mut edits = Vec::new();
    let mut expected = Vec::new();
    for (node, depth) in doc.quote_nodes() {
        let mut quote = Quote::of(node, depth);
        if let Some(fields) = change(&quote)? {
            let tag = fields.opening_tag();
            // What the new tag means where nothing disturbs it.
            let alone = parse(&format!("{tag}[/quote]"), dialect).quotes().pop();
            quote = Quote {
                depth,
                ..alone.expect("a tag this file writes is read as a quote")
            };
            edits.push((node.data().head.clone(), tag));
        }
        expected.push(quote);
    }
    if edits.is_empty() {
        return Ok(source.to_owned());
    }
    let result = splice(source, &edits);
    let new = parse(&result, dialect);
    let intended = new.quotes() == expected && same_apart_from_quotes(doc.nodes(), new.nodes());
    Ok(if intended { result } else { source.to_owned() })
}

/// Whether two lists of nodes differ in nothing but the arguments of quotes.
fn same_apart_from_quotes<'a>(
    mut old: impl Iterator<Item = Node<'a>>,
    mut new: impl Iterator<Item = Node<'a>>,
) -> bool {
    loop {
        let (old, new) = match (old.next(), new.next()) {
            (None, None) => return true,
            (Some(old), Some(new)) => (old, new),
            _ => return false,
        };
        let same = old.text() == new.text()
            && old.tag_name() == new.tag_name()
            && (old.def().is_some_and(is_quote) || old.args().eq(new.args()))
            && same_apart_from_quotes(old.children(), new.children());
        if !same {
            return false;
        }
    }
}

fn opening_tag(node: Node<'_>, def: &TagDef) -> String {
    let mut out = format!("[{}", def.name);
    for (name, value) in node.args() {
        push_arg(&mut out, name, value);
    }
    out + "]"
}

impl Document {
    /// Writes the document as BBCode in one canonical form.
    ///
    /// Parsing the result with the same dialect gives an equal document. It is not the
    /// text the document was parsed from: see [`Document::source`] for that.
    ///
    /// ```
    /// use bb_king::{Dialect, parse};
    ///
    /// let doc = parse("[LIST][*]a[*]b[/LIST]", &Dialect::default());
    /// assert_eq!(doc.to_bbcode(), "[list][li]a[/li][li]b[/li][/list]");
    /// ```
    #[must_use]
    pub fn to_bbcode(&self) -> String {
        let mut out = String::new();
        self.nodes().for_each(|node| canonical(node, &mut out));
        out
    }
}

fn canonical(node: Node<'_>, out: &mut String) {
    let Some(def) = node.def() else {
        out.push_str(&escape(node.text().unwrap_or_default()));
        return;
    };
    out.push_str(&opening_tag(node, def));
    if def.singleton {
        return;
    }
    // The parser removes one newline at each edge of a block, so give it one to remove.
    let edge = |child: Option<Node<'_>>, test: fn(&str) -> bool| {
        def.block && child.and_then(Node::text).is_some_and(test)
    };
    if edge(node.children().next(), |t| t.starts_with('\n')) {
        out.push('\n');
    }
    if def.verbatim {
        node.children()
            .for_each(|child| out.push_str(child.text().unwrap_or_default()));
    } else {
        node.children().for_each(|child| canonical(child, out));
    }
    if edge(node.children().last(), |t| t.ends_with('\n')) {
        out.push('\n');
    }
    out.push_str("[/");
    out.push_str(&def.name);
    out.push(']');
}
