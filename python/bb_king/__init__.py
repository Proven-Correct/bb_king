"""BBCode to defanged HTML and plain text.

This is the public face of the package. The work is done in the compiled module
``_native``; import names from here, not from there.
"""

from bb_king import testing
from bb_king._native import (
    RENDER_VERSION,
    Dialect,
    DialectError,
    Document,
    Inside,
    InternalError,
    Mention,
    MentionMatch,
    Quote,
    QuoteArgs,
    Vocabulary,
    escape,
    parse,
    quote,
    rewrite_quotes,
    to_html,
)
from bb_king._tags import (
    CONTENT,
    Arg,
    ArgValue,
    Class,
    Content,
    Element,
    Form,
    Integer,
    OneOf,
    Style,
    Tag,
)

__all__ = [
    "CONTENT",
    "RENDER_VERSION",
    "Arg",
    "ArgValue",
    "Class",
    "Content",
    "Dialect",
    "DialectError",
    "Document",
    "Element",
    "Form",
    "Inside",
    "Integer",
    "InternalError",
    "Mention",
    "MentionMatch",
    "OneOf",
    "Quote",
    "QuoteArgs",
    "Style",
    "Tag",
    "Vocabulary",
    "escape",
    "parse",
    "quote",
    "rewrite_quotes",
    "testing",
    "to_html",
]
