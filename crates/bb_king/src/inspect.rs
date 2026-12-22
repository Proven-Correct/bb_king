//! What a document reports before it is rendered: its mentions and its quotes.

use std::collections::HashMap;

use crate::dialect::{Builtin, Child, Element, Output, TagDef};
use crate::html::{email_target, link_target, plain};
use crate::lex::args_valid;
use crate::tree::{Document, Kind, Node};
use crate::value::{integer, one_line};

/// Whether occurrences of a mention are inside some kind of tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Inside {
    /// At least one occurrence is inside.
    pub any: bool,
    /// Every occurrence is inside.
    pub all: bool,
}

/// A name mentioned in a document, by `@name` or by `[member]`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mention {
    /// The name, without `@`.
    pub name: String,
    /// Written as `[member]`.
    pub explicit: bool,
    /// The first id given with `[member=ID]`. The author can type any number.
    pub member_id: Option<i64>,
    /// Occurrences in code. These are never linked.
    pub in_code: Inside,
    /// Occurrences in the label of a link. These are never linked. A tag whose target is
    /// refused is not a link.
    pub in_link: Inside,
    /// Occurrences in a quote.
    pub in_quote: Inside,
}

/// A quote in a document. All of it is what the author typed, so none of it is trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Quote {
    /// Who is quoted.
    pub author: Option<String>,
    /// The number in `post=N`.
    pub post_id: Option<i64>,
    /// SMF's link, as written, such as `msg=5`.
    pub link: Option<String>,
    /// Seconds since 1970, as SMF writes it.
    pub date: Option<i64>,
    /// 1 for a quote that is not inside another.
    pub depth: usize,
}

impl Quote {
    pub(crate) fn of(node: Node<'_>, depth: usize) -> Self {
        let text = |name: &str| node.arg(name).filter(|v| !v.is_empty()).map(String::from);
        Self {
            author: text("author"),
            post_id: node.arg("post").and_then(integer).filter(|n| *n >= 0),
            link: text("link"),
            date: node.arg("date").and_then(integer),
            depth,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Place {
    code: bool,
    link: bool,
    quote: bool,
    /// See [`link_target`].
    bare_refused: bool,
}

#[derive(Default)]
struct Mentions {
    list: Vec<Mention>,
    index: HashMap<(String, bool), usize>,
}

impl Mentions {
    fn add(&mut self, name: &str, explicit: bool, id: Option<i64>, place: Place) {
        let key = (name.to_owned(), explicit);
        let first = !self.index.contains_key(&key);
        let i = *self.index.entry(key).or_insert(self.list.len());
        if first {
            let start = Inside {
                any: false,
                all: true,
            };
            self.list.push(Mention {
                name: name.to_owned(),
                explicit,
                member_id: None,
                in_code: start,
                in_link: start,
                in_quote: start,
            });
        }
        let mention = &mut self.list[i];
        mention.member_id = mention.member_id.or(id);
        for (inside, here) in [
            (&mut mention.in_code, place.code),
            (&mut mention.in_link, place.link),
            (&mut mention.in_quote, place.quote),
        ] {
            inside.any |= here;
            inside.all &= here;
        }
    }

    fn collect(&mut self, node: Node<'_>, doc: &Document, mut place: Place) {
        let Some(def) = node.def() else {
            for found in doc.0.dialect.find_mentions(node.text().unwrap_or_default()) {
                self.add(found.name, false, None, place);
            }
            return;
        };
        place.code |= def.code;
        match def.output {
            Output::Builtin(Builtin::Member) => {
                let id = node.arg("id").and_then(integer);
                self.add(&one_line(&plain(node)), true, id, place);
                return;
            }
            // Their content is an address or a name, not prose.
            Output::Builtin(Builtin::Image | Builtin::Anchor) => return,
            _ => {}
        }
        // Decided as the renderer does it: a refused target leaves the label unlinked, and a
        // mention in the label of a `[url]` is then linked.
        if !place.link {
            let bare = matches!(def.output, Output::Builtin(Builtin::Link));
            let dialect = &doc.0.dialect;
            place.link = match def.output {
                Output::Builtin(Builtin::Link) => {
                    link_target(node, dialect, place.bare_refused).is_some()
                }
                Output::Builtin(Builtin::Email) => email_target(node, dialect).is_some(),
                _ => is_link(def) && has_output(node, def, doc),
            };
            place.bare_refused |= bare && !place.link && node.arg("url").is_none();
        }
        place.quote |= is_quote(def);
        for child in node.children() {
            self.collect(child, doc, place);
        }
    }
}

/// Whether the arguments are valid. If not, the tag's content stands alone.
fn has_output(node: Node<'_>, def: &TagDef, doc: &Document) -> bool {
    match &node.data().kind {
        Kind::Tag { args, .. } => args_valid(def, args, &doc.0.dialect.settings().url_schemes),
        Kind::Text { .. } => false,
    }
}

pub(crate) fn is_quote(def: &TagDef) -> bool {
    matches!(def.output, Output::Builtin(Builtin::Quote))
}

/// Whether the tag's content ends up inside a link. A callback that may write links is
/// taken to do so.
fn is_link(def: &TagDef) -> bool {
    fn wraps(element: &Element, inside: bool) -> bool {
        let inside = inside || element.name == "a";
        element.children.iter().any(|child| match child {
            Child::Content => inside,
            Child::Element(element) => wraps(element, inside),
            _ => false,
        })
    }
    match &def.output {
        Output::Elements(children) => children.iter().any(|child| match child {
            Child::Element(element) => wraps(element, false),
            _ => false,
        }),
        // Links and addresses are decided by their target, before this.
        Output::None | Output::Builtin(_) => false,
        Output::Callback(callback) => callback.vocabulary.elements.contains_key("a"),
    }
}

impl Document {
    /// The names mentioned, in order of first appearance. Each name is listed once for
    /// `@name` and once for `[member]`. Names that differ in case are different names.
    ///
    /// ```
    /// let doc = bb_king::parse("@bob [code]@bob[/code]", &bb_king::Dialect::default());
    /// let mentions = doc.mentions();
    /// assert_eq!(mentions.len(), 1);
    /// assert!(mentions[0].in_code.any && !mentions[0].in_code.all);
    /// ```
    #[must_use]
    pub fn mentions(&self) -> Vec<Mention> {
        let mut mentions = Mentions::default();
        for node in self.nodes() {
            mentions.collect(node, self, Place::default());
        }
        mentions.list
    }

    /// The quotes, in the order they open.
    #[must_use]
    pub fn quotes(&self) -> Vec<Quote> {
        self.quote_nodes()
            .into_iter()
            .map(|(node, depth)| Quote::of(node, depth))
            .collect()
    }

    pub(crate) fn quote_nodes(&self) -> Vec<(Node<'_>, usize)> {
        fn collect<'a>(node: Node<'a>, depth: usize, out: &mut Vec<(Node<'a>, usize)>) {
            let depth = depth + usize::from(node.def().is_some_and(is_quote));
            if node.def().is_some_and(is_quote) {
                out.push((node, depth));
            }
            node.children().for_each(|child| collect(child, depth, out));
        }
        let mut out = Vec::new();
        self.nodes().for_each(|node| collect(node, 0, &mut out));
        out
    }
}
