//! Conversions from Python values that PyO3 does not do as this library needs them.

use std::collections::HashMap;

use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyMapping, PyString};

/// A `str`. Lone surrogates, which Rust strings cannot hold, are read as U+FFFD, one for
/// one, so that positions stay the same.
pub(crate) struct Text(pub(crate) String);

impl<'a, 'py> FromPyObject<'a, 'py> for Text {
    type Error = PyErr;

    fn extract(value: Borrowed<'a, 'py, PyAny>) -> PyResult<Self> {
        let text = value.cast::<PyString>()?;
        if let Ok(text) = text.to_str() {
            return Ok(Self(text.to_owned()));
        }
        // The method of `str` itself: a subclass may have its own.
        let encode = value.py().get_type::<PyString>().getattr("encode")?;
        let encoded = encode.call1((text, "utf-32-le", "surrogatepass"))?;
        let (units, _) = encoded.cast::<PyBytes>()?.as_bytes().as_chunks::<4>();
        let chars = units.iter().map(|unit| {
            let code = u32::from_le_bytes(*unit);
            char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER)
        });
        Ok(Self(chars.collect()))
    }
}

/// Reads any mapping from `str` to `str`.
pub(crate) fn links(links: Option<&Bound<'_, PyMapping>>) -> PyResult<HashMap<String, String>> {
    let Some(links) = links else {
        return Ok(HashMap::new());
    };
    let mut out = HashMap::new();
    for item in links.items()?.iter() {
        let (name, url): (Text, Text) = item.extract()?;
        out.insert(name.0, url.0);
    }
    Ok(out)
}
