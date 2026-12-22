//! Rendering a document to HTML.
//!
//! All output goes through [`Writer`], which escapes everything it is given and has no
//! way to accept markup. An attribute can only be made by a constructor of [`Attr`] that
//! fits its kind of value.
//!
//! The output must survive being parsed again unchanged, because hosts sanitize it by
//! parsing it. That is why links never nest and a newline that starts a `<pre>` is
//! written twice: HTML parsers would restructure the one and drop the other.

use std::collections::HashMap;
use std::fmt;

use crate::callback::{Callback, Rendered, RenderedChild};
use crate::dialect::{
    AttrValue, Builtin, Child, Dialect, DialectError, Element, Output, TagDef, VOID_ELEMENTS,
    is_url_attr,
};
use crate::lex::args_valid;
use crate::smf::LIST_TYPES;
use crate::tree::{Document, Kind, Node, normalize};
use crate::value::{ArgType, clean_url, one_line};

/// Options for [`Document::to_html`].
#[derive(Debug, Clone, Default)]
pub struct HtmlOptions {
    /// URLs for mentioned names. Names must match exactly; a name that is not here is
    /// written as plain text.
    pub mention_links: HashMap<String, String>,
}

/// Why a document could not be rendered. Only tags with a callback can cause this.
#[derive(Debug)]
#[non_exhaustive]
pub enum RenderError {
    /// A callback returned something its tag does not declare.
    Undeclared(DialectError),
    /// A callback failed.
    Callback(Box<dyn std::error::Error + Send + Sync>),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Undeclared(e) => e.fmt(f),
            Self::Callback(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for RenderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Undeclared(e) => Some(e),
            Self::Callback(e) => Some(&**e),
        }
    }
}

/// An attribute whose value has been checked for its kind, but not yet escaped.
struct Attr {
    name: String,
    value: String,
}

impl Attr {
    fn text(name: &str, value: &str) -> Self {
        Self {
            name: name.to_owned(),
            // Only text from the host can still hold a NUL.
            value: one_line(value).replace('\0', &char::REPLACEMENT_CHARACTER.to_string()),
        }
    }

    fn url(name: &str, raw: &str, dialect: &Dialect) -> Option<Self> {
        let value = clean_url(raw, &dialect.settings().url_schemes)?;
        Some(Self {
            name: name.to_owned(),
            value,
        })
    }

    /// A link target. A fragment gets the prefix that anchors in the text have.
    fn link(raw: &str, dialect: &Dialect) -> Option<Self> {
        let mut attr = Self::url("href", raw, dialect)?;
        attr.value = to_anchor(attr.value, dialect);
        Some(attr)
    }

    fn class(name: &str, dialect: &Dialect) -> Self {
        Self {
            name: "class".into(),
            value: format!("{}{name}", dialect.settings().class_prefix),
        }
    }

    /// `value` must come from a definition or from an argument type that allows no CSS
    /// syntax; `DialectBuilder::build` makes sure of that.
    fn style(property: &str, value: &str) -> Self {
        Self {
            name: "style".into(),
            value: format!("{property}: {value}"),
        }
    }
}

/// Points a link to a fragment at the anchor of that name in the text.
fn to_anchor(url: String, dialect: &Dialect) -> String {
    match url.strip_prefix('#') {
        Some(name) if !name.is_empty() => format!("#{}{name}", dialect.settings().anchor_prefix),
        _ => url,
    }
}

/// Where a `[url]` or `[iurl]` leads, or `None` if it does not become a link.
///
/// Without an argument the target is the tag's own text. If that is refused
/// (`bare_refused`), tags of that kind inside it are not links either. Reading the text at
/// every level of nested tags would take time that grows with the depth.
pub(crate) fn link_target(node: Node<'_>, dialect: &Dialect, bare_refused: bool) -> Option<String> {
    let attr = match node.arg("url") {
        Some(target) => Attr::link(target, dialect),
        None if bare_refused => None,
        None => Attr::link(&plain(node), dialect),
    };
    attr.map(|attr| attr.value)
}

/// Where an `[email]` leads, or `None` if it does not become a link.
pub(crate) fn email_target(node: Node<'_>, dialect: &Dialect) -> Option<String> {
    let address = node
        .arg("address")
        .map_or_else(|| plain(node), str::to_owned);
    let address = one_line(&address);
    let attr = Attr::url("href", &format!("mailto:{address}"), dialect);
    attr.filter(|_| !address.is_empty()).map(|attr| attr.value)
}

struct Writer<'d> {
    out: String,
    open: Vec<String>,
    /// The last thing written was `<pre>`.
    at_pre_start: bool,
    dialect: &'d Dialect,
}

impl Writer<'_> {
    fn start(&mut self, name: &str, attrs: &[Attr]) {
        debug_assert!(
            self.declared(name, attrs),
            "<{name}> is not in the vocabulary as written"
        );
        self.out.push('<');
        self.out.push_str(name);
        for attr in attrs {
            self.out.push(' ');
            self.out.push_str(&attr.name);
            self.out.push_str("=\"");
            self.escape(&attr.value);
            self.out.push('"');
        }
        self.out.push('>');
        self.at_pre_start = name == "pre";
    }

    fn declared(&self, name: &str, attrs: &[Attr]) -> bool {
        let vocabulary = self.dialect.output_vocabulary();
        vocabulary
            .elements
            .get(name)
            .is_some_and(|allowed| attrs.iter().all(|a| allowed.contains(&a.name)))
    }

    /// Writes an element that has no content or closing tag.
    fn void(&mut self, name: &str, attrs: &[Attr]) {
        self.start(name, attrs);
    }

    fn open(&mut self, name: &str, attrs: &[Attr]) {
        self.start(name, attrs);
        self.open.push(name.to_owned());
    }

    fn close(&mut self) {
        let name = self.open.pop().expect("every close follows an open");
        self.out.push_str("</");
        self.out.push_str(&name);
        self.out.push('>');
        self.at_pre_start = false;
    }

    fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.at_pre_start && text.starts_with('\n') {
            self.out.push('\n');
        }
        self.at_pre_start = false;
        self.escape(text);
    }

    fn escape(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '<' => self.out.push_str("&lt;"),
                '>' => self.out.push_str("&gt;"),
                '&' => self.out.push_str("&amp;"),
                '"' => self.out.push_str("&quot;"),
                '\'' => self.out.push_str("&#x27;"),
                _ => self.out.push(c),
            }
        }
    }
}

/// What the surrounding tags mean for the text inside them.
#[derive(Clone, Copy, Default)]
struct Context {
    link: bool,
    code: bool,
    preformatted: bool,
    /// See [`link_target`].
    bare_refused: bool,
}

struct Renderer<'a> {
    writer: Writer<'a>,
    dialect: &'a Dialect,
    options: &'a HtmlOptions,
}

impl Document {
    /// Renders the document to HTML.
    ///
    /// Everything the author typed is escaped, and the result contains only what
    /// [`Dialect::output_vocabulary`] lists.
    ///
    /// ```
    /// let doc = bb_king::parse("[b]a < b[/b]", &bb_king::Dialect::default());
    /// assert_eq!(doc.to_html(&Default::default())?, "<strong>a &lt; b</strong>");
    /// # Ok::<(), bb_king::RenderError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Fails only if a tag's callback fails or returns something undeclared.
    pub fn to_html(&self, options: &HtmlOptions) -> Result<String, RenderError> {
        let dialect = &self.0.dialect;
        let writer = Writer {
            out: String::with_capacity(self.source().len() * 5 / 4),
            open: Vec::new(),
            at_pre_start: false,
            dialect,
        };
        let mut renderer = Renderer {
            writer,
            dialect,
            options,
        };
        for node in self.nodes() {
            renderer.node(node, Context::default())?;
        }
        debug_assert!(renderer.writer.open.is_empty(), "every element is closed");
        Ok(renderer.writer.out)
    }
}

impl Renderer<'_> {
    fn node(&mut self, node: Node<'_>, context: Context) -> Result<(), RenderError> {
        let Some(def) = node.def() else {
            self.prose(node.text().unwrap_or_default(), context);
            return Ok(());
        };
        let inside = Context {
            code: context.code || def.code,
            preformatted: context.preformatted || def.preformatted,
            ..context
        };
        match &def.output {
            Output::None => self.content(node, inside),
            Output::Callback(callback) => self.callback(callback, def, node, inside),
            Output::Builtin(builtin) => self.builtin(*builtin, node, inside),
            Output::Elements(children) => {
                let Kind::Tag { args, .. } = &node.data().kind else {
                    return Ok(());
                };
                if args_valid(def, args, &self.dialect.settings().url_schemes) {
                    self.template(children, def, node, inside)
                } else {
                    self.content(node, inside)
                }
            }
        }
    }

    fn content(&mut self, node: Node<'_>, context: Context) -> Result<(), RenderError> {
        node.children()
            .try_for_each(|child| self.node(child, context))
    }

    /// Writes text from the tree, with its mentions and line breaks.
    fn prose(&mut self, text: &str, context: Context) {
        let mut from = 0;
        if !context.link && !context.code && !self.options.mention_links.is_empty() {
            for mention in self.dialect.find_mentions(text) {
                if let Some(href) = self.mention_url(mention.name) {
                    self.lines(&text[from..mention.range.start], context);
                    self.mention(href, "mention", mention.name);
                    from = mention.range.end;
                }
            }
        }
        self.lines(&text[from..], context);
    }

    fn lines(&mut self, text: &str, context: Context) {
        if context.preformatted {
            self.writer.text(text);
            return;
        }
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                self.writer.void("br", &[]);
                self.writer.text("\n");
            }
            self.writer.text(line);
        }
    }

    fn mention_url(&self, name: &str) -> Option<Attr> {
        Attr::url("href", self.options.mention_links.get(name)?, self.dialect)
    }

    fn mention(&mut self, href: Attr, class: &str, name: &str) {
        self.writer
            .open("a", &[href, Attr::class(class, self.dialect)]);
        self.writer.text("@");
        self.writer.text(name);
        self.writer.close();
    }

    /// Writes the declared output of a tag whose arguments are valid.
    fn template(
        &mut self,
        children: &[Child],
        def: &TagDef,
        node: Node<'_>,
        context: Context,
    ) -> Result<(), RenderError> {
        for child in children {
            match child {
                Child::Content => self.content(node, context)?,
                Child::Text(text) => self.writer.text(&normalize(text)),
                Child::Arg { name, default } => {
                    let value = node.arg(name).map(one_line).filter(|v| !v.is_empty());
                    self.writer
                        .text(&normalize(value.as_deref().unwrap_or(default)));
                }
                Child::Element(element) => {
                    // A link inside a link gives its content alone.
                    let nested = element.name == "a" && context.link;
                    let link = context.link || element.name == "a";
                    let context = Context { link, ..context };
                    if nested {
                        self.template(&element.children, def, node, context)?;
                        continue;
                    }
                    let attrs = self.attrs(element, def, node);
                    if VOID_ELEMENTS.contains(&element.name.as_str()) {
                        self.writer.void(&element.name, &attrs);
                    } else {
                        self.writer.open(&element.name, &attrs);
                        self.template(&element.children, def, node, context)?;
                        self.writer.close();
                    }
                }
            }
        }
        Ok(())
    }

    fn callback(
        &mut self,
        callback: &Callback,
        def: &TagDef,
        node: Node<'_>,
        context: Context,
    ) -> Result<(), RenderError> {
        let schemes = &self.dialect.settings().url_schemes;
        let Kind::Tag { args, .. } = &node.data().kind else {
            return Ok(());
        };
        if !args_valid(def, args, schemes) {
            return self.content(node, context);
        }
        let args = args.iter().filter_map(|(i, raw)| {
            let arg = &def.args[*i];
            let mut value = arg.ty.accept(raw, schemes)?;
            if arg.ty == ArgType::Url {
                value = to_anchor(value, self.dialect);
            }
            Some((arg.name.clone(), value))
        });
        let element = callback
            .render
            .render(&args.collect())
            .map_err(RenderError::Callback)?;
        callback
            .vocabulary
            .allows(&element)
            .map_err(RenderError::Undeclared)?;
        self.rendered(&element, node, context)
    }

    /// Writes an element from a callback, which has been checked as a whole.
    fn rendered(
        &mut self,
        element: &Rendered,
        node: Node<'_>,
        context: Context,
    ) -> Result<(), RenderError> {
        let is_link = element.name == "a";
        let nested = is_link && context.link;
        let context = Context {
            link: context.link || is_link,
            ..context
        };
        let attrs = element.attrs.iter().filter_map(|(name, value)| {
            if is_url_attr(name) {
                Attr::url(name, value, self.dialect)
            } else {
                Some(Attr::text(name, value))
            }
        });
        let attrs: Vec<Attr> = attrs.collect();
        if VOID_ELEMENTS.contains(&element.name.as_str()) {
            self.writer.void(&element.name, &attrs);
            return Ok(());
        }
        if !nested {
            self.writer.open(&element.name, &attrs);
        }
        for child in &element.children {
            match child {
                RenderedChild::Content => self.content(node, context)?,
                RenderedChild::Text(text) => self.lines(&normalize(text), context),
                RenderedChild::Element(element) => self.rendered(element, node, context)?,
            }
        }
        if !nested {
            self.writer.close();
        }
        Ok(())
    }

    fn attrs(&self, element: &Element, def: &TagDef, node: Node<'_>) -> Vec<Attr> {
        let accepted = |arg: &str| {
            let ty = &def.arg_def(arg)?.ty;
            ty.accept(node.arg(arg)?, &self.dialect.settings().url_schemes)
        };
        let attr = |(name, value): &(String, AttrValue)| match value {
            AttrValue::Fixed(text) => Some(Attr::text(name, text)),
            AttrValue::Class(class) => Some(Attr::class(class, self.dialect)),
            AttrValue::Arg(arg) if name == "href" => Attr::link(&accepted(arg)?, self.dialect),
            AttrValue::Arg(arg) => Some(Attr::text(name, &accepted(arg)?)),
            AttrValue::Style { property, arg } => Some(Attr::style(property, &accepted(arg)?)),
            AttrValue::FixedStyle { property, value } => Some(Attr::style(property, value)),
        };
        element.attrs.iter().filter_map(attr).collect()
    }

    fn builtin(
        &mut self,
        builtin: Builtin,
        node: Node<'_>,
        context: Context,
    ) -> Result<(), RenderError> {
        let dialect = self.dialect;
        let settings = dialect.settings();
        let in_link = Context {
            link: true,
            ..context
        };
        match builtin {
            Builtin::Link => {
                let target = if context.link {
                    None
                } else {
                    link_target(node, dialect, context.bare_refused)
                };
                let Some(target) = target else {
                    let bare_refused = context.bare_refused || node.arg("url").is_none();
                    let context = Context {
                        bare_refused,
                        ..context
                    };
                    return self.content(node, context);
                };
                let href = Attr {
                    name: "href".into(),
                    value: target,
                };
                let rel =
                    (!settings.link_rel.is_empty()).then(|| Attr::text("rel", &settings.link_rel));
                self.writer.open(
                    "a",
                    &[Some(href), rel].into_iter().flatten().collect::<Vec<_>>(),
                );
                self.content(node, in_link)?;
                self.writer.close();
            }
            Builtin::Email => {
                let label = plain(node);
                let address = one_line(node.arg("address").unwrap_or(&label));
                let label = if label.trim().is_empty() {
                    &address
                } else {
                    &label
                };
                let href = email_target(node, dialect).filter(|_| !context.link);
                let href = href.map(|value| Attr {
                    name: "href".into(),
                    value,
                });
                match href {
                    Some(href) => {
                        self.writer.open("a", &[href]);
                        self.writer.text(label);
                        self.writer.close();
                    }
                    None => self.writer.text(label),
                }
            }
            Builtin::Image => {
                let Some(src) = Attr::url("src", &plain(node), dialect) else {
                    return Ok(());
                };
                let mut attrs = vec![src, Attr::text("alt", "")];
                attrs.extend(
                    settings
                        .image_loading
                        .as_ref()
                        .map(|l| Attr::text("loading", l)),
                );
                for name in ["width", "height"] {
                    let size = node
                        .arg(name)
                        .and_then(|v| dimension(v, settings.max_image_size));
                    attrs.extend(size.map(|size| Attr::text(name, &size.to_string())));
                }
                self.writer.void("img", &attrs);
            }
            Builtin::Quote => {
                let quote = QuoteArgs::of(node);
                let mut attrs = vec![Attr::class("quote", dialect)];
                attrs.extend(quote.author.as_ref().map(|a| Attr::text("data-author", a)));
                attrs.extend(
                    quote
                        .post_id
                        .map(|id| Attr::text("data-post-id", &id.to_string())),
                );
                self.writer.open("blockquote", &attrs);
                if let Some(author) = &quote.author {
                    self.writer.open("cite", &[]);
                    self.writer.text(author);
                    self.writer.close();
                }
                self.content(node, context)?;
                self.writer.close();
            }
            Builtin::Code => {
                let language = node.arg("language").map(one_line).filter(|l| {
                    let allowed = |b: u8| b.is_ascii_alphanumeric() || b"+#-_".contains(&b);
                    !l.is_empty() && l.bytes().all(allowed)
                });
                let class = language.map(|l| Attr::text("class", &format!("language-{l}")));
                self.writer.open("pre", &[]);
                self.writer.open("code", class.as_slice());
                self.writer.text(&plain(node));
                self.writer.close();
                self.writer.close();
            }
            Builtin::List => {
                let ordered = node.arg("type").and_then(list_type);
                match ordered {
                    Some(kind) => self.writer.open("ol", &[Attr::text("type", kind)]),
                    None => self.writer.open("ul", &[]),
                }
                self.content(node, context)?;
                self.writer.close();
            }
            Builtin::Item => {
                self.writer.open("li", &[]);
                self.content(node, context)?;
                self.writer.close();
            }
            Builtin::Member => {
                let name = one_line(&plain(node));
                match self
                    .mention_url(&name)
                    .filter(|_| !context.link && !context.code)
                {
                    Some(href) => self.mention(href, "member-link", &name),
                    None => {
                        self.writer.text("@");
                        self.writer.text(&name);
                    }
                }
            }
            Builtin::Anchor => {
                // Cleaned as a link target is, so that a link to it has the same text.
                let name: String = plain(node).chars().filter(|c| !c.is_control()).collect();
                let name = name.trim();
                if !context.link && !name.is_empty() {
                    let id = format!("{}{name}", settings.anchor_prefix);
                    self.writer.open("a", &[Attr::text("id", &id)]);
                    self.writer.close();
                }
            }
            Builtin::Nobbc => {}
        }
        Ok(())
    }
}

/// All text below a node, without markup.
pub(crate) fn plain(node: Node<'_>) -> String {
    fn collect(node: Node<'_>, out: &mut String) {
        out.push_str(node.text().unwrap_or_default());
        node.children().for_each(|child| collect(child, out));
    }
    let mut out = String::new();
    collect(node, &mut out);
    out
}

/// A positive whole number, at most `max`.
fn dimension(raw: &str, max: u32) -> Option<u32> {
    let raw = raw.trim();
    let digits = !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit());
    // Too many digits for the type means a very large number.
    let value = digits.then(|| raw.parse::<u32>().unwrap_or(u32::MAX))?;
    (value > 0).then_some(value.min(max))
}

fn list_type(raw: &str) -> Option<&'static str> {
    let raw = raw.trim();
    let exact = LIST_TYPES.iter().find(|(name, _)| *name == raw);
    exact
        .or_else(|| {
            LIST_TYPES
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(raw))
        })?
        .1
}

/// The arguments of a `quote` tag, read for their meaning.
pub(crate) struct QuoteArgs {
    pub(crate) author: Option<String>,
    pub(crate) post_id: Option<i64>,
}

impl QuoteArgs {
    pub(crate) fn of(node: Node<'_>) -> Self {
        Self {
            author: node.arg("author").map(one_line).filter(|a| !a.is_empty()),
            post_id: node
                .arg("post")
                .and_then(crate::value::integer)
                .filter(|n| *n >= 0),
        }
    }
}
