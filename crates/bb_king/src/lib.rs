//! BBCode to defanged HTML and plain text.
//!
//! Source text is parsed once into an immutable tree, and every output is
//! produced from that tree. This file is the crate root: it declares the modules
//! and re-exports the public interface.
#![forbid(unsafe_code)]

mod callback;
mod describe;
mod dialect;
mod html;
mod inspect;
mod lex;
mod mention;
mod parse;
mod smf;
pub mod testing;
mod text;
mod tree;
mod value;
mod write;

pub use callback::{CallbackVocabulary, Rendered, RenderedChild, TagCallback};
pub use dialect::{
    AttrValue, Child, Dialect, DialectBuilder, DialectError, Element, MAX_ELEMENT_DEPTH,
    MAX_NESTING_LIMIT, OnInvalid, TagDef, Vocabulary,
};
pub use html::{HtmlOptions, RenderError};
pub use inspect::{Inside, Mention, Quote};
pub use mention::MentionMatch;
pub use parse::parse;
pub use text::TextOptions;
pub use tree::{Document, Node};
pub use value::ArgType;
pub use write::{QuoteFields, escape, quote, rewrite_quotes, try_rewrite_quotes};

/// Changes in every release whose built-in HTML output differs from the last.
///
/// Hosts that store rendered HTML keep this number beside it and render again
/// when it changes.
pub const RENDER_VERSION: u32 = 1;

/// Runs the Rust example of the README.
#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
struct Readme;
