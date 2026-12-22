//! Building a dialect from the plain Python classes in `python/bb_king/_tags.py`.
//!
//! Those classes only hold values. They are read here by attribute name, and the core
//! does all checking, so that Rust and Python hosts get the same errors.

use std::collections::BTreeMap;
use std::error::Error;

use bb_king::{
    ArgType, AttrValue, CallbackVocabulary, Child, DialectBuilder, Element, MAX_ELEMENT_DEPTH,
    OnInvalid, Rendered, RenderedChild, TagCallback, TagDef,
};
use pyo3::exceptions::{PyOverflowError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyMapping, PyString, PyType};

use crate::convert::Text;
use crate::{DialectError, dialect_error};

type Object<'py> = Bound<'py, PyAny>;

pub(crate) fn build(
    mut builder: DialectBuilder,
    tags: Option<&Object<'_>>,
    without: Option<&Object<'_>>,
    settings: Option<&Bound<'_, PyDict>>,
) -> PyResult<bb_king::Dialect> {
    for (key, value) in settings.into_iter().flatten() {
        let key: String = key.extract()?;
        let text = || Ok::<_, PyErr>(value.extract::<Text>()?.0);
        builder = match key.as_str() {
            "class_prefix" => builder.class_prefix(text()?),
            "anchor_prefix" => builder.anchor_prefix(text()?),
            "spoiler_title" => builder.spoiler_title(text()?),
            "max_depth" => builder.max_depth(number(&value, &key)?),
            "max_image_size" => builder.max_image_size(number(&value, &key)?),
            "url_schemes" => builder.url_schemes(texts(&value)?),
            "link_rel" => builder.link_rel(text()?),
            "image_loading" => {
                let loading: Option<Text> = value.extract()?;
                builder.image_loading(loading.as_ref().map(|t| t.0.as_str()))
            }
            "mention_pattern" => builder.mention_pattern(text()?),
            _ => {
                let why = format!("{key:?} is not a dialect setting");
                return Err(PyTypeError::new_err(why));
            }
        };
    }
    if let Some(without) = without {
        for name in texts(without)? {
            builder = builder.without(name);
        }
    }
    if let Some(tags) = tags {
        for tag in tags.try_iter()? {
            builder = builder.tag(tag_def(&tag?)?);
        }
    }
    builder.build().map_err(|e| dialect_error(&e))
}

/// An iterable of strings. A lone string is refused: its letters are never meant.
fn texts(value: &Object<'_>) -> PyResult<Vec<String>> {
    if value.is_instance_of::<PyString>() {
        return Err(PyTypeError::new_err("expected several strings, not one"));
    }
    value
        .try_iter()?
        .map(|item| Ok(item?.extract::<Text>()?.0))
        .collect()
}

/// A number that is part of a dialect. One that does not fit is a fault in the dialect.
fn number<'a, 'py, T>(value: &'a Object<'py>, name: &str) -> PyResult<T>
where
    T: FromPyObject<'a, 'py, Error = PyErr>,
{
    value.extract().map_err(|error: PyErr| {
        if error.is_instance_of::<PyOverflowError>(value.py()) {
            DialectError::new_err(format!("{name}: {value} is out of range"))
        } else {
            error
        }
    })
}

/// Stops reading elements before the recursion can use up the stack. That would end the
/// process, and an element can even contain itself.
fn check_depth(depth: usize) -> PyResult<()> {
    if depth > MAX_ELEMENT_DEPTH {
        let why = format!("an Element nests more than {MAX_ELEMENT_DEPTH} deep");
        return Err(DialectError::new_err(why));
    }
    Ok(())
}

fn text(value: &Object<'_>, name: &str) -> PyResult<String> {
    Ok(value.getattr(name)?.extract::<Text>()?.0)
}

/// The name of the class of a value from `_tags.py`.
///
/// Subclasses count as their base, and a `str` of any kind is `"str"`. Other classes have
/// no name here, whatever they are called.
fn kind(value: &Object<'_>) -> PyResult<String> {
    if value.is_instance_of::<PyString>() {
        return Ok("str".to_owned());
    }
    for class in value.get_type().mro().iter() {
        let class = class.cast_into::<PyType>()?;
        if class.module()? == "bb_king._tags" {
            return Ok(class.name()?.to_string());
        }
    }
    Ok(String::new())
}

fn unexpected<T>(value: &Object<'_>, wanted: &str) -> PyResult<T> {
    let why = format!("expected {wanted}, not {}", value.get_type().name()?);
    Err(PyTypeError::new_err(why))
}

fn tag_def(tag: &Object<'_>) -> PyResult<TagDef> {
    if kind(tag)? != "Tag" {
        return unexpected(tag, "a Tag");
    }
    let flag = |name: &str| tag.getattr(name)?.extract::<bool>();
    let name = text(tag, "name")?;
    let mut def = if flag("singleton")? {
        TagDef::singleton(name)
    } else {
        TagDef::paired(name)
    };
    if flag("block")? {
        def = def.block();
    }
    if flag("verbatim")? {
        def = def.verbatim();
    }
    if flag("code")? {
        def = def.code();
    }
    if flag("spoiler")? {
        def = def.spoiler();
    }
    for arg in tag.getattr("args")?.try_iter()? {
        let arg = arg?;
        let (name, ty) = (text(&arg, "name")?, arg_type(&arg.getattr("type")?)?);
        let required: bool = arg.getattr("required")?.extract()?;
        def = if required {
            def.required_arg(name, ty)
        } else {
            def.arg(name, ty)
        };
    }
    if let Some(name) = tag.getattr("value_arg")?.extract::<Option<Text>>()? {
        def = def.value_arg(name.0);
    }
    def = match text(tag, "on_invalid")?.as_str() {
        "content" => def.on_invalid(OnInvalid::ContentAlone),
        "literal" => def.on_invalid(OnInvalid::Literal),
        other => {
            let why = format!("on_invalid is \"content\" or \"literal\", not {other:?}");
            return Err(PyValueError::new_err(why));
        }
    };
    def = def.only_inside(texts(&tag.getattr("only_inside")?)?);
    let only_children = tag.getattr("only_children")?;
    if !only_children.is_none() {
        def = def.only_children(texts(&only_children)?);
    }
    for form in tag.getattr("forms")?.try_iter()? {
        let form = form?;
        def = def.form(
            text(&form, "id")?,
            text(&form, "before")?,
            text(&form, "after")?,
        );
    }
    let (output, callback) = (tag.getattr("output")?, tag.getattr("callback")?);
    match (output.is_none(), callback.is_none()) {
        (false, true) => Ok(def.output(element(&output, 1)?)),
        (true, false) => {
            let mut vocabulary = CallbackVocabulary::new();
            for item in tag
                .getattr("elements")?
                .cast::<PyMapping>()?
                .items()?
                .iter()
            {
                let (name, attrs): (Text, Object<'_>) = item.extract()?;
                vocabulary = vocabulary.element(name.0, texts(&attrs)?);
            }
            for class in texts(&tag.getattr("classes")?)? {
                vocabulary = vocabulary.class(class);
            }
            Ok(def.callback(vocabulary, PythonCallback(callback.unbind())))
        }
        _ => Err(PyTypeError::new_err(
            "a Tag needs either an output or a callback",
        )),
    }
}

fn arg_type(value: &Object<'_>) -> PyResult<ArgType> {
    match kind(value)?.as_str() {
        "Integer" => Ok(ArgType::Integer {
            min: number(&value.getattr("min")?, "min")?,
            max: number(&value.getattr("max")?, "max")?,
        }),
        "OneOf" => Ok(ArgType::OneOf(texts(&value.getattr("values")?)?)),
        "str" => match value.extract::<Text>()?.0.as_str() {
            "color" => Ok(ArgType::Color),
            "size" => Ok(ArgType::Size),
            "font" => Ok(ArgType::Font),
            "url" => Ok(ArgType::Url),
            "text" => Ok(ArgType::Text),
            "identifier" => Ok(ArgType::Identifier),
            other => Err(PyValueError::new_err(format!(
                "{other:?} is not an argument type"
            ))),
        },
        _ => unexpected(value, "an argument type"),
    }
}

/// Reads the output of a tag, where values may refer to arguments.
fn element(value: &Object<'_>, depth: usize) -> PyResult<Element> {
    check_depth(depth)?;
    if kind(value)? != "Element" {
        return unexpected(value, "an Element");
    }
    let mut out = Element::new(text(value, "name")?);
    for item in value.getattr("attrs")?.cast::<PyMapping>()?.items()?.iter() {
        let (name, attr): (Text, Object<'_>) = item.extract()?;
        let attr = match kind(&attr)?.as_str() {
            "str" => AttrValue::Fixed(attr.extract::<Text>()?.0),
            "Class" => AttrValue::Class(text(&attr, "name")?),
            "ArgValue" => AttrValue::Arg(text(&attr, "name")?),
            "Style" => AttrValue::Style {
                property: text(&attr, "property")?,
                arg: text(&attr, "arg")?,
            },
            _ => return unexpected(&attr, "an attribute value"),
        };
        out = out.attr(name.0, attr);
    }
    for child in value.getattr("children")?.try_iter()? {
        let child = child?;
        out = out.child(match kind(&child)?.as_str() {
            "str" => Child::Text(child.extract::<Text>()?.0),
            "Content" => Child::Content,
            "ArgValue" => Child::Arg {
                name: text(&child, "name")?,
                default: text(&child, "default")?,
            },
            _ => Child::Element(element(&child, depth + 1)?),
        });
    }
    Ok(out)
}

struct PythonCallback(Py<PyAny>);

impl TagCallback for PythonCallback {
    fn render(
        &self,
        args: &BTreeMap<String, String>,
    ) -> Result<Rendered, Box<dyn Error + Send + Sync>> {
        // The exception travels through the core as it is; `render_error` unpacks it.
        Python::attach(|py| rendered(&self.0.bind(py).call1((args.clone(),))?, 1))
            .map_err(Into::into)
    }
}

/// Reads what a callback returned. Only strings are values here: the arguments are known.
fn rendered(value: &Object<'_>, depth: usize) -> PyResult<Rendered> {
    check_depth(depth)?;
    if kind(value)? != "Element" {
        return unexpected(value, "an Element");
    }
    let mut out = Rendered::new(text(value, "name")?);
    for item in value.getattr("attrs")?.cast::<PyMapping>()?.items()?.iter() {
        let (name, attr): (Text, Text) = item.extract()?;
        out = out.attr(name.0, attr.0);
    }
    for child in value.getattr("children")?.try_iter()? {
        let child = child?;
        out = out.child(match kind(&child)?.as_str() {
            "str" => RenderedChild::Text(child.extract::<Text>()?.0),
            "Content" => RenderedChild::Content,
            _ => RenderedChild::Element(rendered(&child, depth + 1)?),
        });
    }
    Ok(out)
}
