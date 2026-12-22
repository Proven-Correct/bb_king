//! The last two parse passes: pair the tags, then build the tree.
//!
//! Pairing uses one stack per tag name. The partner it finds is the one a search inside
//! the enclosing tag would find, because counting forward from an opening tag depends
//! only on later tags of the same name. The build pass then keeps a pair only if both
//! halves lie in the same enclosing node; otherwise each half is text.
//!
//! The build pass uses an explicit stack, so deep nesting cannot overflow the thread's.
//!
//! Lists, tables and rows hold only items, rows and cells. When one opens, the tokens
//! that start its parts are found first. Everything outside a part goes into an implied
//! one, which is dropped if it turns out blank.

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;

use crate::dialect::{Builtin, Container, Dialect, Output};
use crate::lex::{NONE, Token, TokenKind, lex};
use crate::tree::{Document, Inner, Kind, NodeData, NodeId, normalize};

/// Parses BBCode. Malformed markup is never an error; it becomes text.
///
/// ```
/// let doc = bb_king::parse("[b]bold[/b] [i]not closed", &bb_king::Dialect::default());
/// let mut nodes = doc.nodes();
/// assert_eq!(nodes.next().unwrap().tag_name(), Some("b"));
/// assert_eq!(nodes.next().unwrap().text(), Some(" [i]not closed"));
/// ```
#[must_use]
pub fn parse(source: &str, dialect: &Dialect) -> Document {
    let mut steps = 0;
    let mut tokens = lex(source, dialect, &mut steps);
    pair(&mut tokens, dialect);
    steps += tokens.len();
    let root = Frame {
        tag: NONE,
        token: NONE,
        end: tokens.len(),
        start: 0,
        lines: false,
        next_part: NONE,
        children: Vec::new(),
    };
    let mut builder = Builder {
        source,
        dialect,
        tokens,
        nodes: Vec::new(),
        frames: vec![root],
        unbalanced: false,
        used: BTreeSet::new(),
        escapes: Vec::new(),
        steps,
    };
    builder.run();
    let roots = std::mem::take(&mut builder.frames[0].children);
    Document(Arc::new(Inner {
        source: source.to_owned(),
        dialect: dialect.clone(),
        nodes: builder.nodes,
        roots,
        unbalanced: builder.unbalanced,
        used: builder.used,
        escapes: builder.escapes,
        steps: builder.steps,
    }))
}

/// Pass 3: gives each opening token the index of its closing token.
fn pair(tokens: &mut [Token], dialect: &Dialect) {
    let mut open: Vec<Vec<usize>> = vec![Vec::new(); dialect.0.tags.len()];
    for i in 0..tokens.len() {
        match tokens[i].kind {
            TokenKind::Open => open[tokens[i].tag].push(i),
            TokenKind::Close => {
                if let Some(start) = open[tokens[i].tag].pop() {
                    tokens[start].partner = i;
                }
            }
            _ => {}
        }
    }
}

/// A node whose content is being read.
struct Frame {
    tag: usize,
    /// The opening token. `NONE` for the root and for implied parts.
    token: usize,
    /// The token at which the content ends.
    end: usize,
    start: usize,
    /// Each line of text directly inside is an item of its own.
    lines: bool,
    /// For a part of a container: where the next part starts.
    next_part: usize,
    children: Vec<NodeId>,
}

struct Builder<'a> {
    source: &'a str,
    dialect: &'a Dialect,
    tokens: Vec<Token>,
    nodes: Vec<NodeData>,
    frames: Vec<Frame>,
    unbalanced: bool,
    /// Names of the tags and markers that were recognised.
    used: BTreeSet<String>,
    escapes: Vec<Range<usize>>,
    steps: usize,
}

fn strip_first_newline(s: &str) -> &str {
    s.strip_prefix("\r\n")
        .or_else(|| s.strip_prefix(['\n', '\r']))
        .unwrap_or(s)
}

fn strip_last_newline(s: &str) -> &str {
    s.strip_suffix("\r\n")
        .or_else(|| s.strip_suffix(['\n', '\r']))
        .unwrap_or(s)
}

impl Builder<'_> {
    fn top(&self) -> &Frame {
        self.frames.last().expect("the root frame is never popped")
    }

    fn run(&mut self) {
        let mut at = 0;
        let mut i = 0;
        loop {
            self.steps += 1;
            let text_end = self
                .tokens
                .get(i)
                .map_or(self.source.len(), |t| t.range.start);
            let mut text = at..text_end;
            let top = self.top();
            if top.end == i && top.tag != NONE && self.dialect.tag(top.tag).block {
                text.end = at + strip_last_newline(&self.source[text.clone()]).len();
            }
            self.push_source(text);
            if let Some(end) = self.close_frames(i, text_end) {
                at = end;
                i += 1;
                continue;
            }
            if i == self.tokens.len() {
                return;
            }
            (at, i) = self.token(i);
        }
    }

    /// Closes every node that ends at token `i`. Returns where to go on reading if the
    /// token was the closing tag of one of them.
    fn close_frames(&mut self, i: usize, at: usize) -> Option<usize> {
        while self.frames.len() > 1 && self.top().end == i {
            let token = self.top().token;
            let explicit = token != NONE && self.tokens[token].kind == TokenKind::Open;
            let next_part = self.top().next_part;
            let end = if explicit {
                self.tokens[i].range.end
            } else {
                at
            };
            self.finish(end);
            if explicit {
                self.imply_parts(next_part, end, false);
                return Some(end);
            }
        }
        None
    }

    /// Handles token `i`, which does not end a node. Returns where to go on.
    fn token(&mut self, i: usize) -> (usize, usize) {
        let token = &self.tokens[i];
        let (range, head_end, tag) = (token.range.clone(), token.head_end, token.tag);
        let literal = match &token.kind {
            TokenKind::Close | TokenKind::Stray => true,
            TokenKind::Star => {
                let next = token.next_part;
                if next != NONE && self.container() == Container::List {
                    self.used.insert("*".to_owned());
                    let item = self.part("li");
                    self.open(item, i, next, range.start);
                    return (range.end, i + 1);
                }
                true
            }
            TokenKind::Singleton => {
                if self.fits(i) {
                    let args = std::mem::take(&mut self.tokens[i].args);
                    self.add_tag(tag, args, vec![], range.clone(), range.clone());
                    return (range.end, i + 1);
                }
                true
            }
            TokenKind::Verbatim { content } => {
                let content = content.clone();
                let def = self.dialect.tag(tag);
                if matches!(def.output, Output::Builtin(Builtin::Nobbc)) {
                    self.used.insert(def.name.clone());
                    self.escapes.push(range.start..head_end);
                    self.push_text(&normalize(&self.source[content]), None);
                    return (range.end, i + 1);
                }
                let nameless = matches!(def.output, Output::Builtin(Builtin::Member))
                    && self.source[content.clone()].trim().is_empty();
                if !nameless && self.fits(i) {
                    let mut raw = &self.source[content];
                    if def.block {
                        raw = strip_last_newline(strip_first_newline(raw));
                    }
                    let mut children = Vec::new();
                    if !raw.is_empty() {
                        let kind = Kind::Text {
                            text: normalize(raw),
                            spans: vec![],
                        };
                        children.push(self.add(kind, range.clone(), 0..0));
                    }
                    let args = std::mem::take(&mut self.tokens[i].args);
                    self.add_tag(tag, args, children, range.start..head_end, range.clone());
                    return (range.end, i + 1);
                }
                true
            }
            TokenKind::Open => {
                let partner = token.partner;
                if partner == NONE || partner >= self.top().end || !self.allowed(i) {
                    true
                } else if self.fits(i) {
                    self.open(tag, i, partner, range.start);
                    let mut at = head_end;
                    if self.dialect.tag(tag).block {
                        let close = self.tokens[partner].range.start;
                        let content = &self.source[at..close];
                        at += content.len() - strip_first_newline(content).len();
                    }
                    let first = self.find_parts(i, partner);
                    self.imply_parts(first, at, first == partner);
                    return (at, i + 1);
                } else {
                    // Too deep: the whole tag, content included, is text.
                    self.unbalanced = true;
                    self.push_source(range.start..self.tokens[partner].range.end);
                    return (self.tokens[partner].range.end, partner + 1);
                }
            }
        };
        self.unbalanced |= literal;
        self.push_source(range.clone());
        (range.end, i + 1)
    }

    fn container(&self) -> Container {
        match self.top().tag {
            NONE => Container::None,
            tag => self.dialect.tag(tag).container,
        }
    }

    fn part(&self, name: &str) -> usize {
        self.dialect
            .lookup(name)
            .expect("checked when the dialect was built")
    }

    /// Whether the tag may stand directly inside the current node.
    fn allowed(&self, i: usize) -> bool {
        let token = &self.tokens[i];
        let def = self.dialect.tag(token.tag);
        let parent = (self.top().tag != NONE).then(|| self.dialect.tag(self.top().tag));
        !token.refused
            && (def.parents.is_empty() || parent.is_some_and(|p| def.parents.contains(&p.name)))
            && parent
                .and_then(|p| p.children.as_ref())
                .is_none_or(|children| children.contains(&def.name))
    }

    /// Whether the tag is allowed here and within the nesting limit. A container also
    /// needs room for its parts, so that it is never left holding bare text.
    fn fits(&self, i: usize) -> bool {
        let parts = self.dialect.tag(self.tokens[i].tag).container.parts().len();
        self.allowed(i) && self.frames.len() + parts <= self.dialect.settings().max_depth
    }

    fn open(&mut self, tag: usize, token: usize, end: usize, start: usize) {
        let next_part = self.tokens[token].next_part;
        self.frames.push(Frame {
            tag,
            token,
            end,
            start,
            lines: false,
            next_part,
            children: Vec::new(),
        });
    }

    /// Links the tokens that start the parts of the container opened by `open`, and
    /// returns the first. Block tags are jumped over: their content is their own. So
    /// each token is visited for its nearest enclosing block only.
    fn find_parts(&mut self, open: usize, close: usize) -> usize {
        let def = self.dialect.tag(self.tokens[open].tag);
        if def.container == Container::None {
            return NONE;
        }
        let mut first = close;
        let mut last = NONE;
        let mut i = open + 1;
        while i < close {
            self.steps += 1;
            let token = &self.tokens[i];
            let paired = token.kind == TokenKind::Open && token.partner < close && !token.refused;
            let (is_part, jump) = match token.kind {
                TokenKind::Star => (def.container == Container::List, false),
                TokenKind::Open if paired => {
                    let child = self.dialect.tag(token.tag);
                    let is_part = child.parents.contains(&def.name);
                    (
                        is_part,
                        is_part || (child.block && child.parents.is_empty()),
                    )
                }
                _ => (false, false),
            };
            let next = if jump { token.partner + 1 } else { i + 1 };
            if is_part {
                match last {
                    NONE => first = i,
                    _ => self.tokens[last].next_part = i,
                }
                self.tokens[i].next_part = close;
                last = i;
            }
            i = next;
        }
        first
    }

    /// If the current node is a container, starts the implied part that will hold
    /// whatever comes before token `end`. In a list without any marker, each line is an
    /// item.
    fn imply_parts(&mut self, end: usize, at: usize, no_markers: bool) {
        let container = self.container();
        let lines = no_markers && container == Container::List;
        for part in container.parts() {
            let tag = self.part(part);
            self.push_implied(tag, end, at, lines);
        }
    }

    fn push_implied(&mut self, tag: usize, end: usize, start: usize, lines: bool) {
        self.frames.push(Frame {
            tag,
            token: NONE,
            end,
            start,
            lines,
            next_part: NONE,
            children: Vec::new(),
        });
    }

    fn add(&mut self, kind: Kind, range: Range<usize>, head: Range<usize>) -> NodeId {
        self.nodes.push(NodeData { kind, range, head });
        self.nodes.len() - 1
    }

    fn add_tag(
        &mut self,
        tag: usize,
        args: Vec<(usize, String)>,
        children: Vec<NodeId>,
        head: Range<usize>,
        range: Range<usize>,
    ) {
        // Implied parts have no opening tag, and `[*]` is reported under its own name.
        if !head.is_empty() && !self.source[head.clone()].starts_with("[*") {
            self.used.insert(self.dialect.tag(tag).name.clone());
        }
        let id = self.add(
            Kind::Tag {
                tag,
                args,
                children,
            },
            range,
            head,
        );
        self.frames
            .last_mut()
            .expect("the root frame is never popped")
            .children
            .push(id);
    }

    /// Ends the current node and adds it to its parent. `end` is a source position.
    fn finish(&mut self, end: usize) {
        let mut frame = self.frames.pop().expect("only called below the root");
        let explicit = frame.token != NONE && self.tokens[frame.token].kind == TokenKind::Open;
        if !explicit {
            self.trim(&mut frame.children);
            if frame.token == NONE && frame.children.is_empty() {
                return;
            }
        }
        let (args, head) = match frame.token {
            NONE => (vec![], 0..0),
            t => {
                let token = &mut self.tokens[t];
                (
                    std::mem::take(&mut token.args),
                    token.range.start..token.head_end,
                )
            }
        };
        self.add_tag(frame.tag, args, frame.children, head, frame.start..end);
    }

    /// Removes white space at both ends of a part that has no tags of its own. Its
    /// edges are where the author happened to break the line.
    fn trim(&mut self, children: &mut Vec<NodeId>) {
        if let Some(&id) = children.last()
            && let Kind::Text { text, .. } = &mut self.nodes[id].kind
        {
            text.truncate(text.trim_end().len());
            if text.is_empty() {
                children.pop();
            }
        }
        if let Some(&id) = children.first()
            && let Kind::Text { text, .. } = &mut self.nodes[id].kind
        {
            text.drain(..text.len() - text.trim_start().len());
            if text.is_empty() {
                children.remove(0);
            }
        }
    }

    /// Adds source text to the current node.
    fn push_source(&mut self, range: Range<usize>) {
        if !self.top().lines {
            self.push_text(&normalize(&self.source[range.clone()]), Some(range));
            return;
        }
        let (tag, end) = (self.top().tag, self.top().end);
        let mut start = range.start;
        while let Some(n) = self.source[start..range.end].find(['\n', '\r']) {
            let line = start..start + n;
            self.push_text(&normalize(&self.source[line.clone()]), Some(line.clone()));
            self.finish(line.end);
            start = line.end + 1;
            self.push_implied(tag, end, start, true);
        }
        let rest = start..range.end;
        self.push_text(&normalize(&self.source[rest.clone()]), Some(rest));
    }

    /// Adds text to the current node, joining it to text that is already last there.
    fn push_text(&mut self, new: &str, span: Option<Range<usize>>) {
        if new.is_empty() {
            return;
        }
        if let Some(&id) = self.top().children.last()
            && let Kind::Text { text, spans } = &mut self.nodes[id].kind
        {
            text.push_str(new);
            let end = span.as_ref().map(|s| s.end);
            spans.extend(span);
            if let Some(end) = end {
                self.nodes[id].range.end = end;
            }
            return;
        }
        let range = span.clone().unwrap_or(0..0);
        let kind = Kind::Text {
            text: new.to_owned(),
            spans: span.into_iter().collect(),
        };
        let id = self.add(kind, range, 0..0);
        self.frames
            .last_mut()
            .expect("the root frame is never popped")
            .children
            .push(id);
    }
}
