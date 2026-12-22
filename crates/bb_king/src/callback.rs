//! Tags rendered by host code.
//!
//! A callback returns structure, never markup, and may only use names that its tag
//! declared. So the dialect's vocabulary stays complete and escaping stays in the library.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::sync::Arc;

use crate::dialect::{
    DialectError, MAX_ELEMENT_DEPTH, VOID_ELEMENTS, check_attr_name, check_element_name, is_token,
};

/// Host code that renders a tag. Closures of the same shape implement it.
///
/// ```
/// use bb_king::{ArgType, CallbackVocabulary, Dialect, Rendered, TagDef, parse};
/// use std::collections::BTreeMap;
///
/// let vocabulary = CallbackVocabulary::new().element("span", ["title"]);
/// let tag = TagDef::paired("hint").arg("text", ArgType::Text).value_arg("text").callback(
///     vocabulary,
///     |args: &BTreeMap<String, String>| {
///         let title = args.get("text").map_or("no hint", String::as_str);
///         Ok(Rendered::new("span").attr("title", title).content())
///     },
/// );
/// let dialect = Dialect::smf().tag(tag).build()?;
/// let html = parse("[hint=a < b]x[/hint]", &dialect).to_html(&Default::default())?;
/// assert_eq!(html, "<span title=\"a &lt; b\">x</span>");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait TagCallback: Send + Sync + 'static {
    /// Returns the element to write. `args` holds the arguments that were given, after
    /// their types accepted them.
    ///
    /// # Errors
    ///
    /// An error stops the rendering and is passed on to the caller unchanged.
    fn render(
        &self,
        args: &BTreeMap<String, String>,
    ) -> Result<Rendered, Box<dyn Error + Send + Sync>>;
}

impl<F> TagCallback for F
where
    F: Fn(&BTreeMap<String, String>) -> Result<Rendered, Box<dyn Error + Send + Sync>>
        + Send
        + Sync
        + 'static,
{
    fn render(
        &self,
        args: &BTreeMap<String, String>,
    ) -> Result<Rendered, Box<dyn Error + Send + Sync>> {
        self(args)
    }
}

/// An element returned by a callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub(crate) name: String,
    pub(crate) attrs: Vec<(String, String)>,
    pub(crate) children: Vec<RenderedChild>,
}

/// Something inside a [`Rendered`] element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderedChild {
    /// The content of the tag. It can be placed once.
    Content,
    /// Text. It is escaped.
    Text(String),
    /// Another element.
    Element(Rendered),
}

impl Rendered {
    /// An element with no attributes and no children.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            attrs: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Adds an attribute. A URL the dialect refuses leaves the attribute out.
    #[must_use]
    pub fn attr(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.attrs.push((name.into(), value.into()));
        self
    }

    /// Adds a child.
    #[must_use]
    pub fn child(mut self, child: RenderedChild) -> Self {
        self.children.push(child);
        self
    }

    /// Places the tag's content here.
    #[must_use]
    pub fn content(self) -> Self {
        self.child(RenderedChild::Content)
    }

    /// Adds text.
    #[must_use]
    pub fn text(self, text: impl Into<String>) -> Self {
        self.child(RenderedChild::Text(text.into()))
    }
}

/// The names a callback may use. They become part of the dialect's vocabulary.
#[derive(Debug, Clone, Default)]
pub struct CallbackVocabulary {
    pub(crate) elements: BTreeMap<String, Vec<String>>,
    pub(crate) classes: Vec<String>,
}

impl CallbackVocabulary {
    /// Allows nothing yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Allows an element with these attributes. `style` is never allowed.
    #[must_use]
    pub fn element<S: Into<String>>(
        mut self,
        name: impl Into<String>,
        attrs: impl IntoIterator<Item = S>,
    ) -> Self {
        self.elements
            .entry(name.into())
            .or_default()
            .extend(attrs.into_iter().map(Into::into));
        self
    }

    /// Allows a class name, exactly as written: the dialect's prefix is not added.
    #[must_use]
    pub fn class(mut self, name: impl Into<String>) -> Self {
        self.classes.push(name.into());
        self
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        for (name, attrs) in &self.elements {
            check_element_name(name)?;
            for attr in attrs {
                check_attr_name(attr)?;
                if attr == "style" {
                    return Err("a callback cannot write styles".into());
                }
            }
        }
        match self.classes.iter().find(|c| c.is_empty() || !is_token(c)) {
            Some(class) => Err(format!("{class:?} is not a class name")),
            None => Ok(()),
        }
    }

    /// Checks a whole element before any of it is written.
    pub(crate) fn allows(&self, element: &Rendered) -> Result<(), DialectError> {
        let mut contents = 0;
        self.allows_element(element, &mut contents, 1)
            .map_err(DialectError)?;
        if contents > 1 {
            // Nested tags would double the output at every level.
            return Err(DialectError(
                "a callback placed the content more than once".into(),
            ));
        }
        Ok(())
    }

    fn allows_element(
        &self,
        element: &Rendered,
        contents: &mut usize,
        depth: usize,
    ) -> Result<(), String> {
        if depth > MAX_ELEMENT_DEPTH {
            return Err(format!(
                "a callback nested more than {MAX_ELEMENT_DEPTH} elements"
            ));
        }
        let name = &element.name;
        let allowed = self.elements.get(name);
        let allowed = allowed.ok_or_else(|| format!("a callback used the undeclared <{name}>"))?;
        for (i, (attr, value)) in element.attrs.iter().enumerate() {
            if !allowed.contains(attr) {
                return Err(format!(
                    "a callback used the undeclared attribute {attr:?} on <{name}>"
                ));
            }
            if element.attrs[..i].iter().any(|(other, _)| other == attr) {
                return Err(format!("a callback gave the attribute {attr:?} twice"));
            }
            if attr == "class" && !self.classes.contains(value) {
                return Err(format!("a callback used the undeclared class {value:?}"));
            }
        }
        if VOID_ELEMENTS.contains(&name.as_str()) && !element.children.is_empty() {
            return Err(format!("a callback put content in <{name}>"));
        }
        for child in &element.children {
            match child {
                RenderedChild::Content => *contents += 1,
                RenderedChild::Text(_) => {}
                RenderedChild::Element(element) => {
                    self.allows_element(element, contents, depth + 1)?
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct Callback {
    pub(crate) vocabulary: CallbackVocabulary,
    pub(crate) render: Arc<dyn TagCallback>,
}

impl fmt::Debug for Callback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Callback")
            .field("vocabulary", &self.vocabulary)
            .finish_non_exhaustive()
    }
}
