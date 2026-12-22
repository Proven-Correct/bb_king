"""Plain classes for defining tags. They hold values; the compiled module checks them.

The compiled module reads these by class and attribute name (``python/src/tags.rs``), so a
change here needs one there.
"""

from __future__ import annotations

from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass, field
from typing import Final, Literal


def _keep(value: object, *names: str) -> None:
    """Turns iterables into tuples, so that a definition can be used more than once.

    A lone string stays, so that the compiled module can refuse it where several are meant.
    """
    for name in names:
        given = getattr(value, name)
        if given is not None and not isinstance(given, str | tuple):
            object.__setattr__(value, name, tuple(given))


@dataclass(frozen=True, slots=True)
class Integer:
    """An argument that is a whole number from ``min`` to ``max``."""

    min: int
    max: int


@dataclass(frozen=True, slots=True)
class OneOf:
    """An argument that is one of a fixed set."""

    values: Iterable[str]

    def __post_init__(self) -> None:
        _keep(self, "values")


ArgType = Integer | OneOf | Literal["color", "size", "font", "url", "text", "identifier"]


@dataclass(frozen=True, slots=True)
class Arg:
    """An argument of a tag. Its value reaches the output only if its type accepts it."""

    name: str
    type: ArgType
    required: bool = False


@dataclass(frozen=True, slots=True)
class Class:
    """A class name that gets the dialect's prefix."""

    name: str


@dataclass(frozen=True, slots=True)
class ArgValue:
    """The value of an argument, as an attribute or as text.

    An attribute is left out when the argument is absent; as text, ``default`` is used.
    """

    name: str
    default: str = ""


@dataclass(frozen=True, slots=True)
class Style:
    """One CSS property set from an argument, for the ``style`` attribute."""

    property: str
    arg: str


@dataclass(frozen=True, slots=True)
class Content:
    """Marks where the content of the tag goes. Use ``CONTENT``."""


CONTENT: Final = Content()


@dataclass(frozen=True, slots=True)
class Element:
    """An output element. Strings in it are always escaped.

    What a callback returns may only hold strings, elements and ``CONTENT``.
    """

    name: str
    attrs: Mapping[str, str | Class | ArgValue | Style] = field(default_factory=dict)
    children: Iterable[str | Element | Content | ArgValue] = ()

    def __post_init__(self) -> None:
        _keep(self, "children")


@dataclass(frozen=True, slots=True)
class Form:
    """What an editor inserts around a selection. ``{name}`` stands for an argument."""

    id: str
    before: str
    after: str


@dataclass(frozen=True, slots=True, kw_only=True)
class Tag:
    """The definition of a tag. It needs an ``output`` or a ``callback``.

    A callback gets the valid arguments and returns an ``Element``. The elements it may use,
    each with its attributes, go in ``elements``, and its class names in ``classes``.

    A dialect keeps its callbacks as long as it lives, in a way that Python's garbage
    collector cannot see. A callback that refers to its own dialect is never freed.
    """

    name: str = field(kw_only=False)
    output: Element | None = None
    callback: Callable[[dict[str, str]], Element] | None = None
    elements: Mapping[str, Iterable[str]] = field(default_factory=dict)
    classes: Iterable[str] = ()
    args: Iterable[Arg] = ()
    value_arg: str | None = None
    singleton: bool = False
    block: bool = False
    verbatim: bool = False
    code: bool = False
    spoiler: bool = False
    on_invalid: Literal["content", "literal"] = "content"
    only_inside: Iterable[str] = ()
    only_children: Iterable[str] | None = None
    forms: Iterable[Form] = ()

    def __post_init__(self) -> None:
        _keep(self, "classes", "args", "only_inside", "only_children", "forms")
        if isinstance(self.elements, Mapping):
            elements = {k: v if isinstance(v, str) else tuple(v) for k, v in self.elements.items()}
            object.__setattr__(self, "elements", elements)
