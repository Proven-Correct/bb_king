//! Dialects: which tags exist, what arguments they take and what they output.
//!
//! A [`TagDef`] is plain data. It names elements and attributes but never holds markup,
//! so no definition can produce unescaped output. All checks happen once, in
//! [`DialectBuilder::build`], which also works out the full output vocabulary. A built
//! [`Dialect`] never changes and is cheap to clone and share.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;

use regex::Regex;

use crate::callback::{Callback, CallbackVocabulary, TagCallback};
use crate::describe::Form;
use crate::lex::args_valid;
use crate::mention;
use crate::parse::parse;
use crate::smf;
use crate::tree::{Kind, Node};
use crate::value::{self, ArgType, one_line};

/// The deepest nesting limit a dialect may set. Renderers recurse over the finished
/// tree, so the limit also bounds their stack use.
pub const MAX_NESTING_LIMIT: usize = 256;

/// How deep the elements that one tag outputs may nest.
///
/// Rendering recurses through them at every level of nested tags, so this and
/// [`MAX_NESTING_LIMIT`] together bound the stack it needs.
pub const MAX_ELEMENT_DEPTH: usize = 8;

/// Why a dialect could not be built, or why a callback's result was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialectError(pub(crate) String);

impl fmt::Display for DialectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DialectError {}

/// What a tag does when an argument is invalid or a required one is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnInvalid {
    /// Render the content without the tag's own output.
    ContentAlone,
    /// Treat the opening and closing tags as text.
    Literal,
}

/// One declared argument of a tag.
#[derive(Debug, Clone)]
pub(crate) struct ArgDef {
    pub(crate) name: String,
    pub(crate) ty: ArgType,
    pub(crate) required: bool,
}

/// The value of an output attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AttrValue {
    /// Text that is the same every time.
    Fixed(String),
    /// A class name, to which the dialect's class prefix is added.
    Class(String),
    /// The value of the named argument. Without it, the attribute is left out.
    Arg(String),
    /// One CSS declaration whose value is the named argument.
    Style {
        /// The CSS property.
        property: String,
        /// The argument that gives its value.
        arg: String,
    },
    /// One CSS declaration that is the same every time (used by the built-in tags).
    FixedStyle {
        /// The CSS property.
        property: String,
        /// Its value: letters and hyphens only.
        value: String,
    },
}

/// Something inside an output element.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Child {
    /// The content the author put inside the tag.
    Content,
    /// Another element.
    Element(Element),
    /// Text that is the same every time.
    Text(String),
    /// The value of an argument, or the given text when it is absent.
    Arg {
        /// The argument's name.
        name: String,
        /// Used when the argument is absent.
        default: String,
    },
}

/// An output element: a name, attributes and children. It is data, not markup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub(crate) name: String,
    pub(crate) attrs: Vec<(String, AttrValue)>,
    pub(crate) children: Vec<Child>,
}

impl Element {
    /// An element with no attributes and no children.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            attrs: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Adds an attribute. Attributes are output in the order they are added.
    #[must_use]
    pub fn attr(mut self, name: impl Into<String>, value: AttrValue) -> Self {
        self.attrs.push((name.into(), value));
        self
    }

    /// Adds a `class` attribute whose value gets the dialect's class prefix.
    #[must_use]
    pub fn class(self, name: impl Into<String>) -> Self {
        self.attr("class", AttrValue::Class(name.into()))
    }

    /// Adds a `style` attribute with one property taken from an argument.
    #[must_use]
    pub fn style(self, property: impl Into<String>, arg: impl Into<String>) -> Self {
        self.attr(
            "style",
            AttrValue::Style {
                property: property.into(),
                arg: arg.into(),
            },
        )
    }

    /// Adds a child.
    #[must_use]
    pub fn child(mut self, child: Child) -> Self {
        self.children.push(child);
        self
    }

    /// Places the tag's content here.
    #[must_use]
    pub fn content(self) -> Self {
        self.child(Child::Content)
    }

    /// Adds fixed text.
    #[must_use]
    pub fn text(self, text: impl Into<String>) -> Self {
        self.child(Child::Text(text.into()))
    }
}

/// Built-in tags whose output depends on more than their arguments: on whether they are
/// inside a link, on their content, or on dialect settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Builtin {
    Link,
    Email,
    Image,
    Quote,
    Code,
    List,
    Item,
    Member,
    Anchor,
    Nobbc,
}

#[derive(Debug, Clone)]
pub(crate) enum Output {
    None,
    Elements(Vec<Child>),
    Callback(Callback),
    Builtin(Builtin),
}

/// Tags whose direct children have a fixed shape. Content that does not fit is given an
/// implied item, row or cell, because browsers would otherwise move it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Container {
    None,
    List,
    Table,
    Row,
}

impl Container {
    /// The tags that content placed directly in this container is wrapped in.
    pub(crate) fn parts(self) -> &'static [&'static str] {
        match self {
            Self::None => &[],
            Self::List => &["li"],
            Self::Table => &["tr", "td"],
            Self::Row => &["td"],
        }
    }
}

/// The definition of one tag.
///
/// ```
/// use bb_king::{ArgType, Child, Dialect, Element, TagDef};
///
/// // [nsfw]...[/nsfw]: rendered like a spoiler with a fixed title.
/// let nsfw = TagDef::paired("nsfw").block().output(
///     Element::new("details")
///         .class("spoiler")
///         .child(Child::Element(Element::new("summary").text("Not safe for work")))
///         .child(Child::Element(Element::new("div").class("spoiler-content").content())),
/// );
/// let dialect = Dialect::smf().tag(nsfw).build()?;
/// assert!(dialect.has_tag("nsfw"));
///
/// // [mark=red]...[/mark]: a validated colour in a style attribute.
/// let mark = TagDef::paired("mark")
///     .required_arg("color", ArgType::Color)
///     .value_arg("color")
///     .output(Element::new("mark").style("background-color", "color").content());
/// assert!(Dialect::empty().tag(mark).build().is_ok());
/// # Ok::<(), bb_king::DialectError>(())
/// ```
#[derive(Debug, Clone)]
pub struct TagDef {
    pub(crate) name: String,
    pub(crate) singleton: bool,
    pub(crate) verbatim: bool,
    pub(crate) block: bool,
    /// Text inside is code: mentions in it are reported as such and never linked.
    pub(crate) code: bool,
    /// Text inside keeps its newlines as they are.
    pub(crate) preformatted: bool,
    /// Left out of plain text when the host asks for no spoilers.
    pub(crate) spoiler: bool,
    pub(crate) args: Vec<ArgDef>,
    pub(crate) value_arg: Option<String>,
    /// An argument that may follow the single value, as in `[quote=Bob post=5]`.
    pub(crate) trailing_arg: Option<String>,
    pub(crate) on_invalid: OnInvalid,
    pub(crate) parents: Vec<String>,
    pub(crate) children: Option<Vec<String>>,
    pub(crate) container: Container,
    pub(crate) output: Output,
    pub(crate) forms: Vec<Form>,
    /// Built-in definitions may use elements that are only safe in the right parent.
    pub(crate) built_in: bool,
}

impl TagDef {
    fn new(name: impl Into<String>, singleton: bool) -> Self {
        Self {
            name: name.into().to_ascii_lowercase(),
            singleton,
            verbatim: false,
            block: false,
            code: false,
            preformatted: false,
            spoiler: false,
            args: Vec::new(),
            value_arg: None,
            trailing_arg: None,
            on_invalid: OnInvalid::ContentAlone,
            parents: Vec::new(),
            children: None,
            container: Container::None,
            output: Output::None,
            forms: Vec::new(),
            built_in: false,
        }
    }

    /// A tag with a closing tag. Its content is parsed unless [`TagDef::verbatim`] is set.
    pub fn paired(name: impl Into<String>) -> Self {
        Self::new(name, false)
    }

    /// A tag without content or a closing tag.
    pub fn singleton(name: impl Into<String>) -> Self {
        Self::new(name, true)
    }

    /// Makes this a block tag: one newline just inside each end is not content.
    #[must_use]
    pub fn block(mut self) -> Self {
        self.block = true;
        self
    }

    /// Keeps the content as typed, without parsing it.
    #[must_use]
    pub fn verbatim(mut self) -> Self {
        self.verbatim = true;
        self
    }

    /// Marks the content as code, so mentions in it are not linked.
    #[must_use]
    pub fn code(mut self) -> Self {
        self.code = true;
        self
    }

    /// Marks the content as hidden until opened, so plain text can leave it out.
    #[must_use]
    pub fn spoiler(mut self) -> Self {
        self.spoiler = true;
        self
    }

    /// Declares an optional argument, given as `[tag name=value]`.
    #[must_use]
    pub fn arg(mut self, name: impl Into<String>, ty: ArgType) -> Self {
        self.args.push(ArgDef {
            name: name.into().to_ascii_lowercase(),
            ty,
            required: false,
        });
        self
    }

    /// Declares an argument without which the tag counts as invalid.
    #[must_use]
    pub fn required_arg(mut self, name: impl Into<String>, ty: ArgType) -> Self {
        self.args.push(ArgDef {
            name: name.into().to_ascii_lowercase(),
            ty,
            required: true,
        });
        self
    }

    /// Names the declared argument that `[tag=value]` sets.
    #[must_use]
    pub fn value_arg(mut self, name: impl Into<String>) -> Self {
        self.value_arg = Some(name.into().to_ascii_lowercase());
        self
    }

    /// Says what happens when an argument is invalid. The default is
    /// [`OnInvalid::ContentAlone`].
    #[must_use]
    pub fn on_invalid(mut self, behaviour: OnInvalid) -> Self {
        self.on_invalid = behaviour;
        self
    }

    /// Allows the tag only directly inside one of these tags; elsewhere it is text.
    #[must_use]
    pub fn only_inside<S: Into<String>>(mut self, parents: impl IntoIterator<Item = S>) -> Self {
        self.parents = parents
            .into_iter()
            .map(|p| p.into().to_ascii_lowercase())
            .collect();
        self
    }

    /// Allows only these tags directly inside this one; others there are text.
    #[must_use]
    pub fn only_children<S: Into<String>>(mut self, tags: impl IntoIterator<Item = S>) -> Self {
        self.children = Some(
            tags.into_iter()
                .map(|t| t.into().to_ascii_lowercase())
                .collect(),
        );
        self
    }

    /// Sets the output to one element.
    #[must_use]
    pub fn output(mut self, element: Element) -> Self {
        self.output = Output::Elements(vec![Child::Element(element)]);
        self
    }

    /// Sets the output to whatever `render` returns, within `vocabulary`.
    #[must_use]
    pub fn callback(mut self, vocabulary: CallbackVocabulary, render: impl TagCallback) -> Self {
        self.output = Output::Callback(Callback {
            vocabulary,
            render: Arc::new(render),
        });
        self
    }

    /// Adds a form for editors: what to insert before and after a selection. `{name}` in
    /// `before` stands for the value of the argument of that name. A tag for which no form
    /// is given gets some that follow from its arguments.
    #[must_use]
    pub fn form(
        mut self,
        id: impl Into<String>,
        before: impl Into<String>,
        after: impl Into<String>,
    ) -> Self {
        self.forms.push(Form {
            id: id.into(),
            before: before.into(),
            after: after.into(),
            values: None,
        });
        self
    }

    pub(crate) fn arg_def(&self, name: &str) -> Option<&ArgDef> {
        self.args.iter().find(|a| a.name == name)
    }
}

/// Everything a dialect can put into HTML.
///
/// A host can build a sanitizer's allowlist from this. Everything the renderer emits is
/// in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Vocabulary {
    /// Element names, each with the attributes it can have.
    pub elements: BTreeMap<String, BTreeSet<String>>,
    /// Exact class names.
    pub classes: BTreeSet<String>,
    /// Class patterns: a prefix followed by `*`.
    pub class_patterns: BTreeSet<String>,
    /// What every `id` starts with.
    pub id_prefixes: BTreeSet<String>,
    /// CSS properties used in `style`.
    pub css_properties: BTreeSet<String>,
    /// URL schemes allowed in links and images. Relative URLs are always possible.
    pub url_schemes: BTreeSet<String>,
}

impl Vocabulary {
    pub(crate) fn element(&mut self, name: &str, attrs: &[&str]) {
        let entry = self.elements.entry(name.to_owned()).or_default();
        entry.extend(attrs.iter().map(|a| (*a).to_owned()));
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Settings {
    pub(crate) class_prefix: String,
    pub(crate) anchor_prefix: String,
    pub(crate) spoiler_title: String,
    pub(crate) max_depth: usize,
    pub(crate) max_image_size: u32,
    pub(crate) url_schemes: Vec<String>,
    pub(crate) link_rel: String,
    pub(crate) image_loading: Option<String>,
    pub(crate) mention_pattern: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            class_prefix: "bb-".into(),
            anchor_prefix: "anchor-".into(),
            spoiler_title: "Spoiler".into(),
            max_depth: 64,
            max_image_size: 2000,
            url_schemes: ["http", "https", "mailto"].map(String::from).to_vec(),
            link_rel: "nofollow noopener".into(),
            image_loading: Some("lazy".into()),
            mention_pattern: mention::DEFAULT_PATTERN.into(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Inner {
    pub(crate) settings: Settings,
    pub(crate) tags: Vec<TagDef>,
    pub(crate) mention: Regex,
    by_name: HashMap<String, usize>,
    vocabulary: Vocabulary,
}

/// An immutable set of tags with their settings. Clones share the same data.
#[derive(Debug, Clone)]
pub struct Dialect(pub(crate) Arc<Inner>);

impl Default for Dialect {
    /// The SMF dialect with its default settings.
    fn default() -> Self {
        Self::smf().build().expect("the built-in dialect is valid")
    }
}

impl Dialect {
    /// Starts from the built-in SMF-compatible dialect.
    #[must_use]
    pub fn smf() -> DialectBuilder {
        DialectBuilder {
            settings: Settings::default(),
            smf: true,
            base: vec![],
            without: vec![],
            tags: vec![],
        }
    }

    /// Starts from a dialect with no tags except `nobbc`, which every dialect has.
    #[must_use]
    pub fn empty() -> DialectBuilder {
        DialectBuilder {
            settings: Settings::default(),
            smf: false,
            base: vec![],
            without: vec![],
            tags: vec![],
        }
    }

    /// Starts from this dialect's tags and settings. This dialect does not change.
    #[must_use]
    pub fn extend(&self) -> DialectBuilder {
        DialectBuilder {
            settings: self.0.settings.clone(),
            smf: false,
            base: self.0.tags.clone(),
            without: vec![],
            tags: vec![],
        }
    }

    /// Whether the dialect knows a tag. Case is ignored.
    #[must_use]
    pub fn has_tag(&self, name: &str) -> bool {
        self.lookup(name).is_some()
    }

    /// Every element, attribute, class, id prefix, CSS property and URL scheme that HTML
    /// rendered with this dialect can contain.
    #[must_use]
    pub fn output_vocabulary(&self) -> &Vocabulary {
        &self.0.vocabulary
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<usize> {
        // Called for every bracket in a post, so it must not allocate.
        let mut buffer = [0; 20];
        let lower = buffer.get_mut(..name.len())?;
        lower.copy_from_slice(name.as_bytes());
        lower.make_ascii_lowercase();
        self.0
            .by_name
            .get(std::str::from_utf8(lower).ok()?)
            .copied()
    }

    pub(crate) fn tag(&self, index: usize) -> &TagDef {
        &self.0.tags[index]
    }

    pub(crate) fn settings(&self) -> &Settings {
        &self.0.settings
    }

    /// Checks that what a host wants editors to insert is read as the tag, by trying it.
    fn check_forms(&self) -> Result<(), DialectError> {
        let host = |tag: &&TagDef| !tag.built_in && !tag.forms.is_empty();
        if !self.0.tags.iter().any(|tag| host(&tag)) {
            return Ok(());
        }
        // A form may bring the parent a tag needs, or count on it being there. So each is
        // tried under the real rules and without the parents.
        let mut tags = self.0.tags.clone();
        for tag in tags.iter_mut().filter(|t| !t.built_in) {
            tag.parents.clear();
        }
        let anywhere = Self(Arc::new(Inner {
            settings: self.0.settings.clone(),
            tags,
            mention: self.0.mention.clone(),
            by_name: self.0.by_name.clone(),
            vocabulary: self.0.vocabulary.clone(),
        }));
        for tag in self.0.tags.iter().filter(host) {
            let works = |example: &String| {
                [self, &anywhere].iter().any(|dialect| {
                    let doc = parse(example, dialect);
                    !doc.has_unbalanced() && doc.nodes().any(|node| self.is_valid_use(node, tag))
                })
            };
            for form in &tag.forms {
                if let Some(example) = form.examples(tag).iter().find(|e| !works(e)) {
                    return Err(DialectError(format!(
                        "tag {:?}: what the form {:?} inserts is not read as the tag: {example:?}",
                        tag.name, form.id
                    )));
                }
            }
        }
        Ok(())
    }

    /// Whether `node` or a node in it is this tag with valid arguments.
    fn is_valid_use(&self, node: Node<'_>, tag: &TagDef) -> bool {
        let here = match &node.data().kind {
            Kind::Tag { args, .. } => {
                node.tag_name() == Some(&tag.name)
                    && args_valid(tag, args, &self.0.settings.url_schemes)
            }
            Kind::Text { .. } => false,
        };
        here || node.children().any(|child| self.is_valid_use(child, tag))
    }
}

/// Collects settings and tags, then checks them all in [`DialectBuilder::build`].
#[derive(Debug, Clone)]
pub struct DialectBuilder {
    settings: Settings,
    smf: bool,
    /// Tags of the dialect that is being extended.
    base: Vec<TagDef>,
    without: Vec<String>,
    tags: Vec<TagDef>,
}

impl DialectBuilder {
    /// Sets what every class name starts with. The default is `bb-`.
    #[must_use]
    pub fn class_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.settings.class_prefix = prefix.into();
        self
    }

    /// Sets what every anchor id starts with. The default is `anchor-`.
    #[must_use]
    pub fn anchor_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.settings.anchor_prefix = prefix.into();
        self
    }

    /// Sets the title of a spoiler that has none. The default is `Spoiler`.
    #[must_use]
    pub fn spoiler_title(mut self, title: impl Into<String>) -> Self {
        self.settings.spoiler_title = title.into();
        self
    }

    /// Sets how deep tags may nest: 1 to [`MAX_NESTING_LIMIT`], 64 by default.
    ///
    /// Rendering recurses once per level. In a release build, 64 levels of built-in tags
    /// need less than 64 KiB of stack and 256 need less than 400 KiB. With registered tags
    /// of the greatest [depth](MAX_ELEMENT_DEPTH), 256 need less than 1 MiB. Running out of
    /// stack ends the process, so do not raise the limit where threads have small stacks.
    #[must_use]
    pub fn max_depth(mut self, depth: usize) -> Self {
        self.settings.max_depth = depth;
        self
    }

    /// Sets the largest image width and height. The default is 2000.
    #[must_use]
    pub fn max_image_size(mut self, pixels: u32) -> Self {
        self.settings.max_image_size = pixels;
        self
    }

    /// Sets the URL schemes links and images may use.
    #[must_use]
    pub fn url_schemes<S: Into<String>>(mut self, schemes: impl IntoIterator<Item = S>) -> Self {
        self.settings.url_schemes = schemes
            .into_iter()
            .map(|s| s.into().to_ascii_lowercase())
            .collect();
        self
    }

    /// Sets the `rel` value of links. Empty leaves the attribute out.
    #[must_use]
    pub fn link_rel(mut self, rel: impl Into<String>) -> Self {
        self.settings.link_rel = rel.into();
        self
    }

    /// Sets the `loading` value of images (`lazy` or `eager`). `None` leaves it out.
    #[must_use]
    pub fn image_loading(mut self, loading: Option<&str>) -> Self {
        self.settings.image_loading = loading.map(String::from);
        self
    }

    /// Sets the regular expression for the name in an `@name` mention.
    #[must_use]
    pub fn mention_pattern(mut self, pattern: impl Into<String>) -> Self {
        self.settings.mention_pattern = pattern.into();
        self
    }

    /// Adds a tag. A name that is already taken is an error; leave the old tag out with
    /// [`DialectBuilder::without`] to replace it.
    #[must_use]
    pub fn tag(mut self, tag: TagDef) -> Self {
        self.tags.push(tag);
        self
    }

    /// Leaves out a tag of the dialect this builder started from. Built-in tags that can only
    /// be inside it go with it.
    #[must_use]
    pub fn without(mut self, name: impl Into<String>) -> Self {
        self.without.push(name.into().to_ascii_lowercase());
        self
    }

    /// Checks everything and builds the dialect.
    ///
    /// # Errors
    ///
    /// Returns a [`DialectError`] that names the tag or setting at fault.
    pub fn build(self) -> Result<Dialect, DialectError> {
        check_settings(&self.settings)?;
        let mention = mention::compile(&self.settings.mention_pattern)?;
        // Built-in tags depend on the settings, which may have changed since they were made.
        let fresh = smf::tags(&self.settings);
        let mut tags = if self.smf {
            fresh
        } else {
            let update = |tag: TagDef| {
                let made = fresh.iter().find(|t| tag.built_in && t.name == tag.name);
                made.cloned().unwrap_or(tag)
            };
            self.base.into_iter().map(update).collect()
        };
        for name in &self.without {
            if name != "nobbc" && !tags.iter().any(|t| t.name == *name) {
                return Err(DialectError(format!(
                    "there is no tag {name:?} to leave out"
                )));
            }
        }
        tags.retain(|t| !self.without.contains(&t.name));
        // An item without lists, for example, could only ever be text.
        loop {
            let names: BTreeSet<String> = tags.iter().map(|t| t.name.clone()).collect();
            tags.retain(|t| {
                !t.built_in || t.parents.is_empty() || t.parents.iter().any(|p| names.contains(p))
            });
            if tags.len() == names.len() {
                break;
            }
        }
        tags.extend(self.tags);
        // Part of the syntax, not of a tag set: escaping text depends on it.
        if self.without.iter().any(|name| name == "nobbc") {
            return Err(DialectError("the tag \"nobbc\" cannot be left out".into()));
        }
        if !tags.iter().any(|t| t.name == "nobbc") {
            tags.push(smf::nobbc());
        }
        if tags.iter().any(|t| t.name == "nobbc" && !t.built_in) {
            return Err(DialectError("the tag \"nobbc\" cannot be redefined".into()));
        }

        let mut by_name = HashMap::with_capacity(tags.len());
        for (index, tag) in tags.iter().enumerate() {
            check_tag(tag, &self.settings)
                .map_err(|why| DialectError(format!("tag {:?}: {why}", tag.name)))?;
            if by_name.insert(tag.name.clone(), index).is_some() {
                return Err(DialectError(format!("tag {:?} is defined twice", tag.name)));
            }
        }
        for tag in &tags {
            for part in tag.container.parts() {
                // The parser adds these where the author left them out.
                if !by_name.get(*part).is_some_and(|&i| tags[i].built_in) {
                    let why = format!("tag {:?} needs the built-in tag {part:?}", tag.name);
                    return Err(DialectError(why));
                }
            }
            let mut parents = tag.parents.iter().filter_map(|name| by_name.get(name));
            // Parsers move anything but rows and cells out of a table.
            let in_table =
                |i: &usize| matches!(tags[*i].container, Container::Table | Container::Row);
            if !tag.built_in && parents.clone().any(in_table) {
                let why = format!("tag {:?} cannot be directly inside a table", tag.name);
                return Err(DialectError(why));
            }
            if !tag.parents.is_empty() && parents.next().is_none() {
                let why = format!(
                    "tag {:?} can only be inside tags that do not exist",
                    tag.name
                );
                return Err(DialectError(why));
            }
        }
        let vocabulary = vocabulary(&tags, &self.settings);
        let dialect = Dialect(Arc::new(Inner {
            settings: self.settings,
            tags,
            mention,
            by_name,
            vocabulary,
        }));
        dialect.check_forms()?;
        Ok(dialect)
    }
}

/// Elements a host may use. Each keeps its place in the tree wherever a browser meets it
/// and holds ordinary escaped text. That leaves out `script` and `style` (raw text), and
/// also `p`, headings and table parts, which browsers close or move on their own.
const HOST_ELEMENTS: &[&str] = &[
    "a",
    "abbr",
    "article",
    "aside",
    "b",
    "bdi",
    "bdo",
    "blockquote",
    "br",
    "cite",
    "code",
    "del",
    "details",
    "dfn",
    "div",
    "em",
    "figcaption",
    "figure",
    "footer",
    "header",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "mark",
    "q",
    "s",
    "samp",
    "section",
    "small",
    "span",
    "strong",
    "sub",
    "summary",
    "sup",
    "time",
    "u",
    "var",
    "wbr",
];
pub(crate) const VOID_ELEMENTS: &[&str] = &["br", "hr", "img", "wbr"];
/// Attributes whose value is a URL.
const URL_ATTRS: &[&str] = &["href", "src", "cite"];
/// Attributes a host may use besides `data-*` and `aria-*`.
const HOST_ATTRS: &[&str] = &[
    "alt", "class", "datetime", "dir", "height", "lang", "loading", "open", "rel", "role", "style",
    "title", "width",
];

pub(crate) fn is_token(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn check_settings(settings: &Settings) -> Result<(), DialectError> {
    let fail = |why: String| Err(DialectError(why));
    if !is_token(&settings.class_prefix) || !is_token(&settings.anchor_prefix) {
        return fail("class and anchor prefixes may hold only letters, digits, - and _".into());
    }
    if settings.anchor_prefix.is_empty() {
        return fail("the anchor prefix cannot be empty: ids could then match the page's".into());
    }
    if !(1..=MAX_NESTING_LIMIT).contains(&settings.max_depth) {
        return fail(format!(
            "the nesting limit must be 1 to {MAX_NESTING_LIMIT}"
        ));
    }
    if settings.max_image_size == 0 {
        return fail("the largest image size must be at least 1".into());
    }
    for scheme in &settings.url_schemes {
        let valid = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b));
        if !valid {
            return fail(format!("{scheme:?} is not a URL scheme"));
        }
        if ["javascript", "vbscript", "data"].contains(&scheme.as_str()) {
            return fail(format!(
                "the scheme {scheme:?} can run script and is never allowed"
            ));
        }
    }
    if !settings
        .link_rel
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b' ')
    {
        return fail("the link rel may hold only words".into());
    }
    match settings.image_loading.as_deref() {
        None | Some("lazy" | "eager") => Ok(()),
        Some(other) => fail(format!(
            "image loading must be lazy or eager, not {other:?}"
        )),
    }
}

fn check_tag(tag: &TagDef, settings: &Settings) -> Result<(), String> {
    let letters =
        |s: &str| (1..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase());
    if !letters(&tag.name) {
        return Err("a name is 1 to 20 letters".into());
    }
    let mut seen = BTreeSet::new();
    for arg in &tag.args {
        let name = &arg.name;
        let first = name.trim_start_matches(|c: char| c.is_ascii_digit()) == name;
        let rest: String = name.chars().filter(|c| !c.is_ascii_digit()).collect();
        if !first || name.len() > 20 || !letters(&rest) {
            return Err(format!(
                "argument {:?}: a name is 1 to 20 letters and digits, a letter first",
                arg.name
            ));
        }
        if !seen.insert(&arg.name) {
            return Err(format!("argument {:?} is declared twice", arg.name));
        }
        match &arg.ty {
            ArgType::Integer { min, max } if min > max => {
                return Err(format!("argument {:?} has an empty range", arg.name));
            }
            ArgType::OneOf(values) if values.is_empty() => {
                return Err(format!(
                    "argument {:?} has no values to choose from",
                    arg.name
                ));
            }
            ArgType::OneOf(values) => {
                // An author's value has its outer space and line breaks removed.
                let reachable = |v: &String| *v == one_line(v) && !v.contains('\0');
                if let Some(value) = values.iter().find(|v| !reachable(v)) {
                    return Err(format!(
                        "argument {:?} can never have the value {value:?}",
                        arg.name
                    ));
                }
            }
            _ => {}
        }
    }
    if let Some(name) = &tag.value_arg
        && tag.arg_def(name).is_none()
    {
        return Err(format!("the value argument {name:?} is not declared"));
    }
    if tag.singleton && (tag.verbatim || tag.children.is_some()) {
        return Err("a singleton has no content".into());
    }
    if tag.verbatim && tag.children.is_some() {
        return Err("a verbatim tag cannot also limit its child tags".into());
    }
    for form in &tag.forms {
        for name in form.placeholders() {
            if tag.arg_def(name).is_none() {
                return Err(format!(
                    "the form {:?} uses the undeclared argument {name:?}",
                    form.id
                ));
            }
        }
    }
    match &tag.output {
        Output::None => Err("it has no output".into()),
        Output::Builtin(_) => Ok(()),
        Output::Callback(callback) => callback.vocabulary.check(),
        Output::Elements(children) => {
            children
                .iter()
                .try_for_each(|c| check_child(tag, c, settings, 1))?;
            match children.iter().map(count_content).sum::<usize>() {
                0 if !tag.singleton => Err("its output has no place for the content".into()),
                1.. if tag.singleton => Err("a singleton has no content to place".into()),
                2.. => Err("its output places the content more than once".into()),
                _ => Ok(()),
            }
        }
    }
}

fn count_content(child: &Child) -> usize {
    match child {
        Child::Content => 1,
        Child::Element(element) => element.children.iter().map(count_content).sum(),
        Child::Text(_) | Child::Arg { .. } => 0,
    }
}

/// Whether `text` is a CSS word, or a number with or without a unit, that a sanitizer writes
/// back as it is.
fn is_css_word(text: &str) -> bool {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let (number, rest) = text.split_at(digits);
    if number.is_empty() {
        let word = rest.strip_prefix('-').unwrap_or(rest);
        return word.starts_with(|c: char| c.is_ascii_alphabetic()) && is_token(word);
    }
    // Leading zeros are removed, and `1e3` is written out.
    let zeros = number.len() > 1 && number.starts_with('0');
    !zeros && rest.bytes().all(|b| b.is_ascii_alphabetic())
}

fn check_child(
    tag: &TagDef,
    child: &Child,
    settings: &Settings,
    depth: usize,
) -> Result<(), String> {
    match child {
        Child::Content | Child::Text(_) => Ok(()),
        Child::Arg { name, .. } => match tag.arg_def(name) {
            Some(_) => Ok(()),
            None => Err(format!("its output uses the undeclared argument {name:?}")),
        },
        Child::Element(_) if depth > MAX_ELEMENT_DEPTH => Err(format!(
            "its output nests more than {MAX_ELEMENT_DEPTH} elements"
        )),
        Child::Element(element) => {
            if !tag.built_in {
                check_element_name(&element.name)?;
            }
            if VOID_ELEMENTS.contains(&element.name.as_str()) && !element.children.is_empty() {
                return Err(format!("<{}> cannot have content", element.name));
            }
            let mut seen = BTreeSet::new();
            for (name, value) in &element.attrs {
                if !seen.insert(name) {
                    return Err(format!("attribute {name:?} is given twice"));
                }
                check_attr(tag, name, value, settings)?;
            }
            element
                .children
                .iter()
                .try_for_each(|c| check_child(tag, c, settings, depth + 1))
        }
    }
}

pub(crate) fn check_element_name(name: &str) -> Result<(), String> {
    if HOST_ELEMENTS.contains(&name) {
        Ok(())
    } else {
        Err(format!("the element {name:?} is not one a tag may output"))
    }
}

/// Checks that an attribute may be used at all, whatever its value.
pub(crate) fn check_attr_name(name: &str) -> Result<(), String> {
    let custom = name
        .strip_prefix("data-")
        .or_else(|| name.strip_prefix("aria-"));
    let custom = custom.is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    });
    if custom || HOST_ATTRS.contains(&name) || URL_ATTRS.contains(&name) {
        Ok(())
    } else {
        Err(format!(
            "the attribute {name:?} is not one a tag may output"
        ))
    }
}

pub(crate) fn is_url_attr(name: &str) -> bool {
    URL_ATTRS.contains(&name)
}

fn check_attr(
    tag: &TagDef,
    name: &str,
    value: &AttrValue,
    settings: &Settings,
) -> Result<(), String> {
    check_attr_name(name)?;
    let arg_type = |arg: &str| {
        let found = tag.arg_def(arg).map(|a| &a.ty);
        found.ok_or_else(|| format!("its output uses the undeclared argument {arg:?}"))
    };
    let property_ok = |property: &str| {
        let valid = property.starts_with(|c: char| c.is_ascii_lowercase())
            && property
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'-');
        if valid {
            Ok(())
        } else {
            Err(format!("{property:?} is not a CSS property"))
        }
    };
    match (name, value) {
        ("style", AttrValue::Style { property, arg }) => {
            property_ok(property)?;
            match arg_type(arg)? {
                ArgType::Color | ArgType::Size | ArgType::Font => Ok(()),
                ArgType::OneOf(values) if values.iter().all(|v| is_css_word(v)) => Ok(()),
                _ => Err(format!(
                    "the argument {arg:?} is not of a type allowed in a style"
                )),
            }
        }
        ("style", AttrValue::FixedStyle { property, value }) => {
            property_ok(property)?;
            if is_css_word(value) {
                Ok(())
            } else {
                Err(format!("{value:?} is not a CSS word"))
            }
        }
        ("style", _) => Err("a style must be one property set from an argument".into()),
        (_, AttrValue::Style { .. } | AttrValue::FixedStyle { .. }) => {
            Err(format!("the attribute {name:?} cannot hold a style"))
        }
        ("class", AttrValue::Class(class) | AttrValue::Fixed(class)) => {
            if !class.is_empty() && is_token(class) {
                Ok(())
            } else {
                Err(format!("{class:?} is not a class name"))
            }
        }
        ("class", _) => Err("a class must be fixed".into()),
        (_, AttrValue::Class(_)) => Err(format!("the attribute {name:?} cannot hold a class")),
        (_, AttrValue::Fixed(text)) if is_url_attr(name) => {
            match value::clean_url(text, &settings.url_schemes) {
                Some(cleaned) if cleaned == *text => Ok(()),
                _ => Err(format!("{text:?} is not an allowed URL")),
            }
        }
        (_, AttrValue::Fixed(text)) => {
            if text.contains(['\n', '\r', '\0']) {
                Err(format!("the attribute {name:?} holds a line break"))
            } else {
                Ok(())
            }
        }
        (_, AttrValue::Arg(arg)) => match arg_type(arg)? {
            ArgType::Url => Ok(()),
            _ if is_url_attr(name) => Err(format!("{name:?} needs an argument of the URL type")),
            _ => Ok(()),
        },
    }
}

fn vocabulary(tags: &[TagDef], settings: &Settings) -> Vocabulary {
    let mut vocab = Vocabulary {
        url_schemes: settings.url_schemes.iter().cloned().collect(),
        ..Vocabulary::default()
    };
    // Line breaks and @mentions can come from plain text, whatever the tags are.
    vocab.element("br", &[]);
    vocab.element("a", &["class", "href"]);
    vocab
        .classes
        .insert(format!("{}mention", settings.class_prefix));
    for tag in tags {
        match &tag.output {
            Output::None => {}
            Output::Elements(children) => {
                children
                    .iter()
                    .for_each(|c| child_vocabulary(&mut vocab, c, settings));
            }
            Output::Callback(callback) => {
                for (name, attrs) in &callback.vocabulary.elements {
                    let attrs: Vec<&str> = attrs.iter().map(String::as_str).collect();
                    vocab.element(name, &attrs);
                }
                vocab
                    .classes
                    .extend(callback.vocabulary.classes.iter().cloned());
            }
            Output::Builtin(builtin) => smf::vocabulary(&mut vocab, *builtin, settings),
        }
    }
    vocab
}

fn child_vocabulary(vocab: &mut Vocabulary, child: &Child, settings: &Settings) {
    let Child::Element(element) = child else {
        return;
    };
    vocab.element(&element.name, &[]);
    for (name, value) in &element.attrs {
        vocab.element(&element.name, &[name]);
        match value {
            AttrValue::Class(class) => {
                vocab
                    .classes
                    .insert(format!("{}{class}", settings.class_prefix));
            }
            AttrValue::Fixed(class) if name == "class" => {
                vocab.classes.insert(class.clone());
            }
            AttrValue::Style { property, .. } | AttrValue::FixedStyle { property, .. } => {
                vocab.css_properties.insert(property.clone());
            }
            AttrValue::Fixed(_) | AttrValue::Arg(_) => {}
        }
    }
    element
        .children
        .iter()
        .for_each(|c| child_vocabulary(vocab, c, settings));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span() -> Element {
        Element::new("span")
    }

    fn refuse(tag: TagDef, expected: &str) {
        let error = Dialect::smf()
            .tag(tag)
            .build()
            .expect_err(expected)
            .to_string();
        assert!(
            error.contains(expected),
            "{error:?} does not mention {expected:?}"
        );
    }

    #[test]
    fn extending_leaves_the_original_alone() {
        let base = Dialect::empty().tag(TagDef::paired("x").output(span().content()));
        let base = base.build().unwrap();
        let more = base
            .extend()
            .tag(TagDef::singleton("Y").output(Element::new("hr")));
        let more = more.build().unwrap();
        assert!(base.has_tag("X") && !base.has_tag("y"));
        assert!(more.has_tag("x") && more.has_tag("y"));
        let less = more.extend().without("x").build().unwrap();
        assert!(!less.has_tag("x") && more.has_tag("x"));
    }

    #[test]
    fn leaving_out_a_built_in() {
        assert!(
            !Dialect::smf()
                .without("font")
                .build()
                .unwrap()
                .has_tag("font")
        );
        assert!(Dialect::smf().without("nonsense").build().is_err());
        assert!(Dialect::smf().without("nobbc").build().is_err());
        let own = TagDef::paired("nobbc").output(span().content());
        assert!(Dialect::empty().tag(own).build().is_err());
        assert!(Dialect::empty().build().unwrap().has_tag("nobbc"));
        assert!(Dialect::smf().without("li").build().is_err());
        assert!(Dialect::smf().without("li").without("list").build().is_ok());
        let own = TagDef::paired("b").output(Element::new("b").content());
        assert!(Dialect::smf().without("b").tag(own).build().is_ok());
    }

    #[test]
    fn bad_names_and_arguments() {
        let ok = || span().content();
        refuse(TagDef::paired("h1").output(ok()), "1 to 20 letters");
        refuse(TagDef::paired("").output(ok()), "1 to 20 letters");
        refuse(TagDef::paired("B").output(ok()), "defined twice");
        refuse(TagDef::paired("x"), "no output");
        refuse(
            TagDef::paired("x").arg("a b", ArgType::Text).output(ok()),
            "1 to 20 letters",
        );
        let twice = TagDef::paired("x")
            .arg("a", ArgType::Text)
            .arg("A", ArgType::Text);
        refuse(twice.output(ok()), "declared twice");
        refuse(
            TagDef::paired("x").value_arg("v").output(ok()),
            "not declared",
        );
        let range = ArgType::Integer { min: 2, max: 1 };
        refuse(
            TagDef::paired("x").arg("a", range).output(ok()),
            "empty range",
        );
        refuse(
            TagDef::paired("x")
                .arg("a", ArgType::OneOf(vec![]))
                .output(ok()),
            "no values",
        );
    }

    #[test]
    fn bad_content_models() {
        refuse(
            TagDef::singleton("x").verbatim().output(Element::new("hr")),
            "no content",
        );
        refuse(
            TagDef::singleton("x").output(span().content()),
            "no content to place",
        );
        refuse(
            TagDef::paired("x").output(span()),
            "no place for the content",
        );
        refuse(
            TagDef::paired("x").output(span().content().content()),
            "more than once",
        );
        let both = TagDef::paired("x").verbatim().only_children(["b"]);
        refuse(both.output(span().content()), "cannot also limit");
    }

    #[test]
    fn bad_outputs() {
        let tag = |element: Element| TagDef::paired("x").arg("v", ArgType::Text).output(element);
        for element in ["script", "style", "iframe", "p", "td", "svg", "a b"] {
            refuse(
                tag(Element::new(element).content()),
                "not one a tag may output",
            );
        }
        for attr in ["onclick", "id", "srcdoc", "name", "data-", "data-a b"] {
            refuse(
                tag(span().attr(attr, AttrValue::Fixed("x".into())).content()),
                "not one a tag may output",
            );
        }
        refuse(tag(Element::new("hr").content()), "cannot have content");
        refuse(
            tag(span().attr("title", AttrValue::Arg("w".into())).content()),
            "undeclared",
        );
        let missing = Child::Arg {
            name: "w".into(),
            default: String::new(),
        };
        refuse(tag(span().child(missing).content()), "undeclared");
        refuse(
            tag(span().style("color", "v").content()),
            "not of a type allowed",
        );
        refuse(
            tag(span().style("a:b", "v").content()),
            "not a CSS property",
        );
        let fixed = |name: &str, value: &str| {
            tag(span().attr(name, AttrValue::Fixed(value.into())).content())
        };
        refuse(fixed("style", "color: red"), "must be one property");
        refuse(fixed("title", "a\nb"), "line break");
        refuse(fixed("class", "a b"), "not a class name");
        refuse(
            tag(span().attr("class", AttrValue::Arg("v".into())).content()),
            "must be fixed",
        );
        refuse(
            tag(span().attr("title", AttrValue::Class("v".into())).content()),
            "hold a class",
        );
        let link = |value| tag(Element::new("a").attr("href", value).content());
        refuse(
            link(AttrValue::Fixed("javascript:x".into())),
            "not an allowed URL",
        );
        refuse(
            link(AttrValue::Arg("v".into())),
            "needs an argument of the URL type",
        );
        refuse(tag(span().class("a").class("b").content()), "given twice");
    }

    #[test]
    fn bad_settings() {
        let smf = Dialect::smf;
        for builder in [
            smf().class_prefix("a b"),
            smf().anchor_prefix(""),
            smf().max_depth(0),
            smf().max_depth(MAX_NESTING_LIMIT + 1),
            smf().max_image_size(0),
            smf().url_schemes(["1x"]),
            smf().url_schemes(["JavaScript"]),
            smf().link_rel("a\"b"),
            smf().image_loading(Some("soon")),
            smf().mention_pattern("("),
            smf().mention_pattern("a)(b"),
        ] {
            assert!(builder.clone().build().is_err(), "{builder:?}");
        }
        assert!(
            smf()
                .link_rel("")
                .image_loading(None)
                .class_prefix("")
                .build()
                .is_ok()
        );
    }

    #[test]
    fn vocabulary_lists_exactly_what_the_tags_declare() {
        let dialect = Dialect::empty()
            .class_prefix("x-")
            .url_schemes(["https"])
            .tag(TagDef::singleton("line").output(Element::new("hr")))
            .tag(TagDef::paired("box").output(Element::new("div").class("box").content()))
            .tag(
                TagDef::paired("ink")
                    .required_arg("c", ArgType::Color)
                    .value_arg("c")
                    .output(span().style("color", "c").content()),
            )
            .build()
            .unwrap();
        let set = |items: &[&str]| {
            items
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<BTreeSet<_>>()
        };
        let expected = Vocabulary {
            elements: BTreeMap::from([
                ("a".into(), set(&["class", "href"])),
                ("br".into(), set(&[])),
                ("div".into(), set(&["class"])),
                ("hr".into(), set(&[])),
                ("span".into(), set(&["style"])),
            ]),
            classes: set(&["x-box", "x-mention"]),
            class_patterns: set(&[]),
            id_prefixes: set(&[]),
            css_properties: set(&["color"]),
            url_schemes: set(&["https"]),
        };
        assert_eq!(*dialect.output_vocabulary(), expected);
    }
}
