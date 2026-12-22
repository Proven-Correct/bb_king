//! Rendering a document to readable plain text.

use crate::dialect::{Builtin, Child, Output};
use crate::html::{QuoteArgs, plain};
use crate::lex::args_valid;
use crate::tree::{Document, Kind, Node, normalize};
use crate::value::one_line;

/// Options for [`Document::to_text`].
#[derive(Debug, Clone)]
pub struct TextOptions {
    /// Include spoilers, with their titles. On by default.
    pub spoilers: bool,
    /// Include quotes, with their authors. On by default.
    pub quotes: bool,
    /// What to write for an image. Nothing by default.
    pub image_placeholder: String,
    /// The most characters (Unicode code points) to return. No limit by default.
    pub max_length: Option<usize>,
}

impl Default for TextOptions {
    fn default() -> Self {
        Self {
            spoilers: true,
            quotes: true,
            image_placeholder: String::new(),
            max_length: None,
        }
    }
}

/// Elements that start on a line of their own.
const BLOCKS: &[&str] = &[
    "article",
    "aside",
    "blockquote",
    "details",
    "div",
    "figcaption",
    "figure",
    "footer",
    "header",
    "hr",
    "li",
    "pre",
    "section",
    "summary",
    "table",
    "tr",
];

/// Collects text. A boundary is only written once text follows it, so that boundaries
/// next to each other, or at either end, add nothing.
#[derive(Default)]
struct Lines {
    out: String,
    line_break: bool,
    tabs: usize,
}

impl Lines {
    fn boundary(&mut self) {
        // A tab that is still to come already separates what follows.
        self.line_break |= self.tabs == 0;
    }

    fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let separated = self.out.is_empty() || self.out.ends_with('\n') || text.starts_with('\n');
        if self.line_break && !separated {
            self.out.push('\n');
        }
        self.out.extend(std::iter::repeat_n('\t', self.tabs));
        self.line_break = false;
        self.tabs = 0;
        self.out.push_str(text);
    }

    /// The text without blank lines at either end, cut to `max` characters.
    fn finish(self, max: Option<usize>) -> String {
        let text = self.out.trim_end();
        let blank = text.len() - text.trim_start().len();
        let start = text[..blank].rfind('\n').map_or(0, |n| n + 1);
        let text = &text[start..];
        let end = max
            .and_then(|max| text.char_indices().nth(max))
            .map_or(text.len(), |(i, _)| i);
        text[..end].to_owned()
    }
}

struct TextRenderer<'a> {
    lines: Lines,
    options: &'a TextOptions,
    schemes: &'a [String],
}

impl Document {
    /// Returns the readable text, without markup. It is not escaped: `<` stays `<`.
    ///
    /// ```
    /// use bb_king::{Dialect, TextOptions, parse};
    ///
    /// let doc = parse("[quote=Bob]hi[/quote][b]Hello[/b] all", &Dialect::default());
    /// assert_eq!(doc.to_text(&TextOptions::default()), "Bob:\nhi\nHello all");
    /// let options = TextOptions { quotes: false, max_length: Some(5), ..Default::default() };
    /// assert_eq!(doc.to_text(&options), "Hello");
    /// ```
    #[must_use]
    pub fn to_text(&self, options: &TextOptions) -> String {
        let schemes = &self.0.dialect.settings().url_schemes;
        let mut renderer = TextRenderer {
            lines: Lines::default(),
            options,
            schemes,
        };
        self.nodes().for_each(|node| renderer.node(node));
        renderer.lines.finish(options.max_length)
    }
}

impl TextRenderer<'_> {
    fn node(&mut self, node: Node<'_>) {
        let Some(def) = node.def() else {
            self.lines.text(node.text().unwrap_or_default());
            return;
        };
        if def.spoiler && !self.options.spoilers {
            // What comes before and after must not run together.
            if def.block {
                self.lines.boundary();
            }
            return;
        }
        if def.block {
            self.lines.boundary();
        }
        match &def.output {
            // Only the callback knows what it adds, and it writes HTML.
            Output::None | Output::Callback(_) => self.content(node),
            Output::Builtin(builtin) => self.builtin(*builtin, node),
            Output::Elements(children) => {
                let Kind::Tag { args, .. } = &node.data().kind else {
                    return;
                };
                if args_valid(def, args, self.schemes) {
                    self.template(children, node);
                } else {
                    self.content(node);
                }
            }
        }
        if def.block {
            self.lines.boundary();
        }
    }

    fn content(&mut self, node: Node<'_>) {
        if node.tag_name() == Some("tr") {
            let row_start = self.lines.out.len();
            let pending = self.lines.tabs;
            for (i, cell) in node.children().enumerate() {
                if i > 0 {
                    // Cells are blocks, but here a tab separates them, not a line break.
                    if self.lines.out.len() > row_start {
                        self.lines.line_break = false;
                    }
                    self.lines.tabs += 1;
                }
                cell.children().for_each(|child| self.node(child));
            }
            // An empty row inside a cell leaves the tab before that cell to be written.
            self.lines.tabs = if self.lines.out.len() == row_start {
                pending
            } else {
                0
            };
            return;
        }
        node.children().for_each(|child| self.node(child));
    }

    fn template(&mut self, children: &[Child], node: Node<'_>) {
        for child in children {
            match child {
                Child::Content => self.content(node),
                Child::Text(text) => self.lines.text(&normalize(text)),
                Child::Arg { name, default } => {
                    let value = node.arg(name).map(one_line).filter(|v| !v.is_empty());
                    self.lines
                        .text(&normalize(value.as_deref().unwrap_or(default)));
                }
                Child::Element(element) if element.name == "br" => self.lines.text("\n"),
                Child::Element(element) => {
                    let block = BLOCKS.contains(&element.name.as_str());
                    if block {
                        self.lines.boundary();
                    }
                    self.template(&element.children, node);
                    if block {
                        self.lines.boundary();
                    }
                }
            }
        }
    }

    fn builtin(&mut self, builtin: Builtin, node: Node<'_>) {
        match builtin {
            Builtin::Quote => {
                if !self.options.quotes {
                    return;
                }
                if let Some(author) = QuoteArgs::of(node).author {
                    self.lines.text(&author);
                    self.lines.text(":");
                    self.lines.boundary();
                }
                self.content(node);
            }
            Builtin::Image => self.lines.text(&self.options.image_placeholder),
            Builtin::Email if plain(node).trim().is_empty() => {
                self.lines
                    .text(&node.arg("address").map(one_line).unwrap_or_default());
            }
            Builtin::Member => {
                self.lines.text("@");
                self.lines.text(&one_line(&plain(node)));
            }
            Builtin::Anchor => {}
            Builtin::Link
            | Builtin::Email
            | Builtin::Code
            | Builtin::List
            | Builtin::Item
            | Builtin::Nobbc => self.content(node),
        }
    }
}
