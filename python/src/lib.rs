//! The `bb_king._native` extension module. The public package is
//! `python/bb_king/__init__.py`, which re-exports from here.
//!
//! This layer converts types, lets other Python threads run while the core works, and
//! turns panics into exceptions. All behaviour is in the core crate.

mod convert;
mod tags;

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;

use bb_king::{HtmlOptions, QuoteFields, RenderError, TextOptions};
use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyFrozenSet, PyMapping, PyTuple};

use convert::Text;

create_exception!(
    bb_king,
    DialectError,
    PyException,
    "A dialect is invalid, or a callback used something its tag does not declare."
);
create_exception!(
    bb_king,
    InternalError,
    PyException,
    "A fault in the library itself."
);

/// Runs core code without the GIL. A panic becomes `InternalError`.
fn run<T: Send>(py: Python<'_>, work: impl FnOnce() -> T + Send) -> PyResult<T> {
    // The core has no shared mutable state that a panic could leave half changed.
    py.detach(|| catch_unwind(AssertUnwindSafe(work)))
        .map_err(|panic| {
            let text = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied());
            InternalError::new_err(text.unwrap_or("unknown fault").to_owned())
        })
}

fn dialect_error(error: &bb_king::DialectError) -> PyErr {
    DialectError::new_err(error.to_string())
}

/// Turns a rendering error into the exception to raise. One that a callback raised comes
/// back as the same object.
fn render_error(error: RenderError) -> PyErr {
    match error {
        RenderError::Undeclared(error) => dialect_error(&error),
        RenderError::Callback(error) => match error.downcast::<PyErr>() {
            Ok(raised) => *raised,
            Err(other) => InternalError::new_err(other.to_string()),
        },
        other => InternalError::new_err(other.to_string()),
    }
}

/// A set of tags with their settings. It never changes.
#[pyclass(frozen, module = "bb_king")]
struct Dialect(bb_king::Dialect);

impl Dialect {
    /// The dialect given, or the default one.
    fn or_default(dialect: Option<&Bound<'_, Self>>) -> bb_king::Dialect {
        static DEFAULT: OnceLock<bb_king::Dialect> = OnceLock::new();
        match dialect {
            Some(dialect) => dialect.get().0.clone(),
            None => DEFAULT.get_or_init(bb_king::Dialect::default).clone(),
        }
    }
}

#[pymethods]
impl Dialect {
    /// The built-in SMF-compatible dialect.
    #[staticmethod]
    #[pyo3(signature = (*, tags = None, without = None, **settings))]
    fn smf(
        tags: Option<&Bound<'_, PyAny>>,
        without: Option<&Bound<'_, PyAny>>,
        settings: Option<&Bound<'_, pyo3::types::PyDict>>,
    ) -> PyResult<Self> {
        tags::build(bb_king::Dialect::smf(), tags, without, settings).map(Self)
    }

    /// A dialect with no tags except `nobbc`.
    #[staticmethod]
    #[pyo3(signature = (*, tags = None, **settings))]
    fn empty(
        tags: Option<&Bound<'_, PyAny>>,
        settings: Option<&Bound<'_, pyo3::types::PyDict>>,
    ) -> PyResult<Self> {
        tags::build(bb_king::Dialect::empty(), tags, None, settings).map(Self)
    }

    /// A new dialect that starts from this one.
    #[pyo3(signature = (*, tags = None, without = None, **settings))]
    fn extend(
        &self,
        tags: Option<&Bound<'_, PyAny>>,
        without: Option<&Bound<'_, PyAny>>,
        settings: Option<&Bound<'_, pyo3::types::PyDict>>,
    ) -> PyResult<Self> {
        tags::build(self.0.extend(), tags, without, settings).map(Self)
    }

    /// Whether the dialect knows a tag. Case is ignored.
    fn has_tag(&self, name: Text) -> bool {
        self.0.has_tag(&name.0)
    }

    /// Every mention in a plain string, by the rule parsing uses.
    fn find_mentions(&self, py: Python<'_>, text: Text) -> PyResult<Vec<MentionMatch>> {
        run(py, || {
            let mut chars = 0;
            let mut bytes = 0;
            let found = self.0.find_mentions(&text.0).into_iter();
            // Python counts code points; the core counts bytes.
            let convert = |found: bb_king::MentionMatch<'_>| {
                chars += text.0[bytes..found.range.start].chars().count();
                let start = chars;
                chars += text.0[found.range.clone()].chars().count();
                bytes = found.range.end;
                MentionMatch {
                    name: found.name.to_owned(),
                    start,
                    end: chars,
                }
            };
            found.map(convert).collect()
        })
    }

    /// A description of the dialect for editors, as JSON.
    fn describe(&self) -> String {
        self.0.describe()
    }

    /// Everything that HTML rendered with this dialect can contain.
    fn output_vocabulary(&self) -> Vocabulary {
        Vocabulary(self.0.output_vocabulary().clone())
    }
}

/// What a dialect can put into HTML.
#[pyclass(frozen, module = "bb_king")]
struct Vocabulary(bb_king::Vocabulary);

#[pymethods]
impl Vocabulary {
    /// Element names, each with the attributes it can have.
    #[getter]
    fn elements<'py>(&self, py: Python<'py>) -> PyResult<HashMap<&str, Bound<'py, PyFrozenSet>>> {
        let elements = self.0.elements.iter();
        elements
            .map(|(name, attrs)| Ok((name.as_str(), PyFrozenSet::new(py, attrs)?)))
            .collect()
    }

    /// Exact class names.
    #[getter]
    fn classes<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyFrozenSet>> {
        PyFrozenSet::new(py, &self.0.classes)
    }

    /// Class patterns: a prefix followed by `*`.
    #[getter]
    fn class_patterns<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyFrozenSet>> {
        PyFrozenSet::new(py, &self.0.class_patterns)
    }

    /// What every `id` starts with.
    #[getter]
    fn id_prefixes<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyFrozenSet>> {
        PyFrozenSet::new(py, &self.0.id_prefixes)
    }

    /// CSS properties used in `style`.
    #[getter]
    fn css_properties<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyFrozenSet>> {
        PyFrozenSet::new(py, &self.0.css_properties)
    }

    /// URL schemes of links and images. Relative URLs are always possible.
    #[getter]
    fn url_schemes<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyFrozenSet>> {
        PyFrozenSet::new(py, &self.0.url_schemes)
    }
}

/// A mention in a plain string: `text[start:end]` is `@name`.
#[pyclass(frozen, eq, hash, get_all, module = "bb_king")]
#[derive(PartialEq, Eq, Hash)]
struct MentionMatch {
    name: String,
    start: usize,
    end: usize,
}

#[pymethods]
impl MentionMatch {
    fn __repr__(&self) -> String {
        format!(
            "MentionMatch(name={:?}, start={}, end={})",
            self.name, self.start, self.end
        )
    }
}

/// Whether some or all occurrences of a mention are inside a kind of tag.
#[pyclass(frozen, eq, hash, get_all, module = "bb_king")]
#[derive(Clone, PartialEq, Eq, Hash)]
struct Inside {
    any: bool,
    all: bool,
}

impl From<bb_king::Inside> for Inside {
    fn from(inside: bb_king::Inside) -> Self {
        Self {
            any: inside.any,
            all: inside.all,
        }
    }
}

/// A name mentioned in a document.
#[pyclass(frozen, eq, hash, get_all, module = "bb_king")]
#[derive(PartialEq, Eq, Hash)]
struct Mention {
    name: String,
    explicit: bool,
    member_id: Option<i64>,
    in_code: Inside,
    in_link: Inside,
    in_quote: Inside,
}

#[pymethods]
impl Mention {
    fn __repr__(&self) -> String {
        let id = self.member_id.map_or("None".into(), |id| id.to_string());
        let explicit = if self.explicit { "True" } else { "False" };
        format!(
            "Mention(name={:?}, explicit={explicit}, member_id={id})",
            self.name
        )
    }
}

/// A quote in a document.
#[pyclass(frozen, eq, hash, get_all, module = "bb_king")]
#[derive(PartialEq, Eq, Hash)]
struct Quote {
    author: Option<String>,
    post_id: Option<i64>,
    link: Option<String>,
    date: Option<i64>,
    depth: usize,
}

#[pymethods]
impl Quote {
    fn __repr__(&self) -> String {
        format!(
            "Quote(author={:?}, post_id={:?}, depth={})",
            self.author, self.post_id, self.depth
        )
    }
}

impl From<bb_king::Quote> for Quote {
    fn from(quote: bb_king::Quote) -> Self {
        Self {
            author: quote.author,
            post_id: quote.post_id,
            link: quote.link,
            date: quote.date,
            depth: quote.depth,
        }
    }
}

/// The arguments to give a quote in `rewrite_quotes`.
#[pyclass(frozen, eq, hash, module = "bb_king")]
#[derive(PartialEq, Eq, Hash)]
struct QuoteArgs(QuoteFields);

#[pymethods]
impl QuoteArgs {
    #[new]
    #[pyo3(signature = (author = None, post_id = None, link = None, date = None))]
    fn new(
        author: Option<Text>,
        post_id: Option<i64>,
        link: Option<Text>,
        date: Option<i64>,
    ) -> Self {
        let (author, link) = (author.map(|t| t.0), link.map(|t| t.0));
        Self(QuoteFields {
            author,
            post_id,
            link,
            date,
        })
    }

    #[getter]
    fn author(&self) -> Option<&str> {
        self.0.author.as_deref()
    }

    #[getter]
    fn post_id(&self) -> Option<i64> {
        self.0.post_id
    }

    #[getter]
    fn link(&self) -> Option<&str> {
        self.0.link.as_deref()
    }

    #[getter]
    fn date(&self) -> Option<i64> {
        self.0.date
    }
}

/// A parsed document. It never changes. Two are equal when their trees are.
#[pyclass(frozen, eq, module = "bb_king")]
#[derive(PartialEq)]
struct Document(bb_king::Document);

#[pymethods]
impl Document {
    /// The names mentioned, in order of first appearance.
    #[getter]
    fn mentions<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        let mentions = run(py, || self.0.mentions())?;
        let convert = |m: bb_king::Mention| Mention {
            name: m.name,
            explicit: m.explicit,
            member_id: m.member_id,
            in_code: m.in_code.into(),
            in_link: m.in_link.into(),
            in_quote: m.in_quote.into(),
        };
        PyTuple::new(py, mentions.into_iter().map(convert).collect::<Vec<_>>())
    }

    /// The quotes, in the order they open.
    #[getter]
    fn quotes<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        let quotes = run(py, || self.0.quotes())?;
        PyTuple::new(py, quotes.into_iter().map(Quote::from).collect::<Vec<_>>())
    }

    /// The names of the tags that were recognised, with `*` for the item marker.
    #[getter]
    fn tags_used<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyFrozenSet>> {
        PyFrozenSet::new(py, self.0.tags_used())
    }

    /// Whether any tag fell back to text.
    #[getter]
    fn has_unbalanced(&self) -> bool {
        self.0.has_unbalanced()
    }

    /// The text this document was parsed from.
    #[getter]
    fn source(&self) -> &str {
        self.0.source()
    }

    /// The document as HTML.
    #[pyo3(signature = (*, mention_links = None))]
    fn to_html(
        &self,
        py: Python<'_>,
        mention_links: Option<&Bound<'_, PyMapping>>,
    ) -> PyResult<String> {
        let options = HtmlOptions {
            mention_links: convert::links(mention_links)?,
        };
        run(py, || self.0.to_html(&options))?.map_err(render_error)
    }

    /// The readable text, without markup and not escaped.
    #[pyo3(signature = (*, spoilers = true, quotes = true, image_placeholder = None, max_length = None))]
    fn to_text(
        &self,
        py: Python<'_>,
        spoilers: bool,
        quotes: bool,
        image_placeholder: Option<Text>,
        max_length: Option<usize>,
    ) -> PyResult<String> {
        let image_placeholder = image_placeholder.map_or_else(String::new, |t| t.0);
        let options = TextOptions {
            spoilers,
            quotes,
            image_placeholder,
            max_length,
        };
        run(py, || self.0.to_text(&options))
    }

    /// The document as BBCode in canonical form.
    fn to_bbcode(&self, py: Python<'_>) -> PyResult<String> {
        run(py, || self.0.to_bbcode())
    }
}

fn parse_text(source: &str, dialect: &bb_king::Dialect) -> bb_king::Document {
    #[cfg(feature = "force-panic")]
    assert!(source != "\u{1}panic\u{1}", "forced");
    bb_king::parse(source, dialect)
}

/// Parses BBCode. Malformed markup is never an error; it becomes text.
#[pyfunction]
#[pyo3(signature = (source, dialect = None))]
fn parse(py: Python<'_>, source: Text, dialect: Option<&Bound<'_, Dialect>>) -> PyResult<Document> {
    let dialect = Dialect::or_default(dialect);
    run(py, || parse_text(&source.0, &dialect)).map(Document)
}

/// Parses BBCode and renders it to HTML.
#[pyfunction]
#[pyo3(signature = (source, dialect = None, *, mention_links = None))]
fn to_html(
    py: Python<'_>,
    source: Text,
    dialect: Option<&Bound<'_, Dialect>>,
    mention_links: Option<&Bound<'_, PyMapping>>,
) -> PyResult<String> {
    let dialect = Dialect::or_default(dialect);
    let options = HtmlOptions {
        mention_links: convert::links(mention_links)?,
    };
    run(py, || parse_text(&source.0, &dialect).to_html(&options))?.map_err(render_error)
}

/// BBCode that parses to exactly this text, with no tags.
#[pyfunction]
fn escape(py: Python<'_>, text: Text) -> PyResult<String> {
    run(py, || bb_king::escape(&text.0))
}

/// The body in a quote, closed where it should be whatever the body holds.
#[pyfunction]
#[pyo3(signature = (body, author = None, post_id = None, date = None, dialect = None))]
fn quote(
    py: Python<'_>,
    body: Text,
    author: Option<Text>,
    post_id: Option<i64>,
    date: Option<i64>,
    dialect: Option<&Bound<'_, Dialect>>,
) -> PyResult<String> {
    let dialect = Dialect::or_default(dialect);
    let fields = QuoteFields {
        author: author.map(|t| t.0),
        post_id,
        date,
        link: None,
    };
    run(py, || bb_king::quote(&body.0, &fields, &dialect))?.map_err(|e| dialect_error(&e))
}

/// Calls `function` with each quote and gives the quote the arguments it returns.
#[pyfunction]
#[pyo3(signature = (source, function, dialect = None))]
fn rewrite_quotes(
    py: Python<'_>,
    source: Text,
    function: Py<PyAny>,
    dialect: Option<&Bound<'_, Dialect>>,
) -> PyResult<String> {
    let dialect = Dialect::or_default(dialect);
    let change = |quote: &bb_king::Quote| {
        Python::attach(|py| {
            let result = function.bind(py).call1((Quote::from(quote.clone()),))?;
            if result.is_none() {
                return Ok(None);
            }
            match result.cast::<QuoteArgs>() {
                Ok(args) => Ok(Some(args.get().0.clone())),
                Err(_) => Err(PyTypeError::new_err(
                    "the function must return QuoteArgs or None",
                )),
            }
        })
    };
    run(py, || {
        bb_king::try_rewrite_quotes(&source.0, &dialect, change)
    })?
}

/// The number of steps parsing takes. It depends only on the arguments.
#[pyfunction]
#[pyo3(signature = (source, dialect = None))]
fn parse_steps(
    py: Python<'_>,
    source: Text,
    dialect: Option<&Bound<'_, Dialect>>,
) -> PyResult<usize> {
    let dialect = Dialect::or_default(dialect);
    run(py, || bb_king::testing::parse_steps(&source.0, &dialect))
}

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    module.add("RENDER_VERSION", bb_king::RENDER_VERSION)?;
    module.add("DialectError", py.get_type::<DialectError>())?;
    module.add("InternalError", py.get_type::<InternalError>())?;
    module.add_class::<Dialect>()?;
    module.add_class::<Document>()?;
    module.add_class::<Inside>()?;
    module.add_class::<Mention>()?;
    module.add_class::<MentionMatch>()?;
    module.add_class::<Quote>()?;
    module.add_class::<QuoteArgs>()?;
    module.add_class::<Vocabulary>()?;
    module.add_function(wrap_pyfunction!(escape, module)?)?;
    module.add_function(wrap_pyfunction!(parse, module)?)?;
    module.add_function(wrap_pyfunction!(parse_steps, module)?)?;
    module.add_function(wrap_pyfunction!(quote, module)?)?;
    module.add_function(wrap_pyfunction!(rewrite_quotes, module)?)?;
    module.add_function(wrap_pyfunction!(to_html, module)?)
}
