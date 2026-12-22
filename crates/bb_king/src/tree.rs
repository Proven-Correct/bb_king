//! The parsed document: an immutable tree that owns its source.
//!
//! Nodes live in one arena and refer to each other by index. The parser may leave unused
//! nodes in the arena, so readers must start from the roots and never walk it directly.
//! The nesting limit bounds the depth of the tree, so code that reads it may recurse.

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;

use crate::dialect::{Dialect, TagDef};

pub(crate) type NodeId = usize;

#[derive(Debug)]
pub(crate) enum Kind {
    /// `spans` are the source ranges that the text was read from, without text from
    /// `nobbc`: they show which brackets were literal only because nothing matched them.
    Text {
        text: String,
        spans: Vec<Range<usize>>,
    },
    /// `args` holds the values as written, by index into the tag's declared arguments.
    Tag {
        tag: usize,
        args: Vec<(usize, String)>,
        children: Vec<NodeId>,
    },
}

#[derive(Debug)]
pub(crate) struct NodeData {
    pub(crate) kind: Kind,
    /// The whole node in the source.
    pub(crate) range: Range<usize>,
    /// The opening tag in the source; empty for text and for implied nodes.
    pub(crate) head: Range<usize>,
}

#[derive(Debug)]
pub(crate) struct Inner {
    pub(crate) source: String,
    pub(crate) dialect: Dialect,
    pub(crate) nodes: Vec<NodeData>,
    pub(crate) roots: Vec<NodeId>,
    pub(crate) unbalanced: bool,
    pub(crate) used: BTreeSet<String>,
    /// The opening tags of `nobbc`, which have no node.
    pub(crate) escapes: Vec<Range<usize>>,
    pub(crate) steps: usize,
}

/// A parsed document. It never changes, and clones share the same data.
///
/// Two documents are equal when their trees are equal. Where a node stood in the source
/// does not matter.
#[derive(Debug, Clone)]
pub struct Document(pub(crate) Arc<Inner>);

impl Document {
    /// The top-level nodes.
    pub fn nodes(&self) -> impl Iterator<Item = Node<'_>> {
        self.0.roots.iter().map(|&id| Node { doc: &self.0, id })
    }

    /// The names of the tags that were recognised, with `*` for the item marker `[*]`.
    /// Tags that fell back to text are not included.
    pub fn tags_used(&self) -> impl Iterator<Item = &str> {
        self.0.used.iter().map(String::as_str)
    }

    /// Whether any tag of the dialect fell back to text: for lack of a partner, a
    /// parent, valid arguments or room below the nesting limit.
    #[must_use]
    pub fn has_unbalanced(&self) -> bool {
        self.0.unbalanced
    }

    /// The text this document was parsed from.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.0.source
    }
}

impl PartialEq for Document {
    fn eq(&self, other: &Self) -> bool {
        self.nodes().eq(other.nodes())
    }
}

/// A node of a [`Document`]: either text or a tag.
#[derive(Debug, Clone, Copy)]
pub struct Node<'a> {
    doc: &'a Inner,
    id: NodeId,
}

impl<'a> Node<'a> {
    pub(crate) fn data(self) -> &'a NodeData {
        &self.doc.nodes[self.id]
    }

    pub(crate) fn def(self) -> Option<&'a TagDef> {
        match self.data().kind {
            Kind::Text { .. } => None,
            Kind::Tag { tag, .. } => Some(self.doc.dialect.tag(tag)),
        }
    }

    /// The text of a text node.
    #[must_use]
    pub fn text(self) -> Option<&'a str> {
        match &self.data().kind {
            Kind::Text { text, .. } => Some(text),
            Kind::Tag { .. } => None,
        }
    }

    /// The name of a tag node, in lower case.
    #[must_use]
    pub fn tag_name(self) -> Option<&'a str> {
        self.def().map(|def| def.name.as_str())
    }

    /// The declared arguments that were given, as written, in the order of declaration.
    pub fn args(self) -> impl Iterator<Item = (&'a str, &'a str)> {
        let args: &[(usize, String)] = match &self.data().kind {
            Kind::Text { .. } => &[],
            Kind::Tag { args, .. } => args,
        };
        let def = self.def();
        args.iter()
            .filter_map(move |(i, value)| Some((def?.args[*i].name.as_str(), value.as_str())))
    }

    /// One argument as written.
    #[must_use]
    pub fn arg(self, name: &str) -> Option<&'a str> {
        self.args()
            .find(|(n, _)| *n == name)
            .map(|(_, value)| value)
    }

    /// The nodes inside a tag node.
    pub fn children(self) -> impl Iterator<Item = Node<'a>> {
        let children: &[NodeId] = match &self.data().kind {
            Kind::Text { .. } => &[],
            Kind::Tag { children, .. } => children,
        };
        children.iter().map(move |&id| Node { doc: self.doc, id })
    }

    /// Where the node is in the source, in bytes.
    #[must_use]
    pub fn range(self) -> Range<usize> {
        self.data().range.clone()
    }
}

impl PartialEq for Node<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.text() == other.text()
            && self.tag_name() == other.tag_name()
            && self.args().eq(other.args())
            && self.children().eq(other.children())
    }
}

/// Reads source text as content: `\r\n` and `\r` become `\n`, and NUL becomes U+FFFD.
pub(crate) fn normalize(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push('\n');
            }
            '\0' => out.push(char::REPLACEMENT_CHARACTER),
            _ => out.push(c),
        }
    }
    out
}
