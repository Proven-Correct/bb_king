"""What the binding adds to the core: conversions, exceptions, tag classes."""

import json
import traceback
from collections import UserDict
from collections.abc import Callable
from typing import Any

import pytest

import bb_king
from bb_king import (
    CONTENT,
    Arg,
    ArgValue,
    Class,
    Dialect,
    Element,
    Form,
    Integer,
    OneOf,
    Style,
    Tag,
)

SPOILER = Element(
    "details",
    {"class": Class("spoiler")},
    [
        Element("summary", children=["Not safe for work"]),
        Element("div", {"class": Class("spoiler-content")}, [CONTENT]),
    ],
)


@pytest.mark.parametrize(
    "call",
    [
        lambda bad: bb_king.parse(bad),
        lambda bad: bb_king.to_html(bad),
        lambda bad: bb_king.escape(bad),
        lambda bad: bb_king.quote(bad),
        lambda bad: bb_king.quote("x", author=bad),
        lambda bad: bb_king.rewrite_quotes(bad, lambda quote: None),
        lambda bad: bb_king.testing.parse_steps(bad),
        lambda bad: Dialect.smf().find_mentions(bad),
        lambda bad: bb_king.parse("x").to_html(mention_links={"a": bad}),
        lambda bad: bb_king.parse("x", bad),
        lambda bad: Dialect.smf(tags=[bad]),
        lambda bad: Dialect.smf(class_prefix=bad),
        lambda bad: Dialect.smf(tags=[Tag("x", output=bad)]),
        lambda bad: Dialect.smf(tags=[Tag("x", output=Element("div", {"title": bad}))]),
        lambda bad: Dialect.smf(tags=[Tag("x", output=Element("div", {}, [bad]))]),
        lambda bad: Dialect.smf(tags=[Tag("x", args=[Arg("a", bad)], output=SPOILER)]),
    ],
)
def test_wrong_types(call: Callable[[Any], object]) -> None:
    with pytest.raises(TypeError):
        call(b"x")


def test_a_lone_string_is_not_a_list_of_strings() -> None:
    with pytest.raises(TypeError):
        Dialect.smf(without="b")


def test_unknown_setting() -> None:
    with pytest.raises(TypeError, match="colour"):
        Dialect.smf(colour="red")  # type: ignore[call-arg]


def test_lone_surrogates() -> None:
    doc = bb_king.parse("a\ud800b\udc00\ud83d\ude00 @bob")
    # One replacement for each, so that positions still count the same.
    assert doc.to_text() == "a\ufffdb\ufffd\ufffd\ufffd @bob"
    [found] = Dialect.smf().find_mentions("\ud800 @bob")
    assert (found.start, found.end) == (2, 6)


@pytest.mark.parametrize("before", ["", "é ", "😀😀 ", "e\u0301 ", "@al 😀 "])
def test_offsets_are_code_points(before: str) -> None:
    text = f"{before}@bob é @eve"
    found = Dialect.smf().find_mentions(text)
    assert [text[m.start : m.end] for m in found] == [f"@{m.name}" for m in found]
    assert [m.name for m in found][-2:] == ["bob", "eve"]


def test_a_panic_becomes_an_exception() -> None:
    fault = "\x01panic\x01"
    try:
        bb_king.parse(fault)
    except bb_king.InternalError:
        pass
    else:
        pytest.skip("built without the force-panic feature")
    with pytest.raises(bb_king.InternalError, match="forced"):
        bb_king.parse(fault)
    with pytest.raises(bb_king.InternalError):
        bb_king.to_html(fault)
    assert bb_king.to_html("[b]x[/b]") == "<strong>x</strong>"
    assert issubclass(bb_king.InternalError, Exception)


def test_reported_values() -> None:
    doc = bb_king.parse("[quote=A link=x]@bob[/quote][member=7]bob[/member]")
    first, second = doc.mentions
    assert (first.name, first.explicit, first.member_id) == ("bob", False, None)
    assert first.in_quote.any
    assert first.in_quote.all
    assert not first.in_code.any
    assert not first.in_link.any
    assert (second.explicit, second.member_id) == (True, 7)
    assert first != second
    assert repr(second) == 'Mention(name="bob", explicit=True, member_id=7)'
    assert doc.quotes == bb_king.parse(doc.source).quotes
    assert "depth=1" in repr(doc.quotes[0])
    assert repr(Dialect.smf().find_mentions("@a")[0]) == 'MentionMatch(name="a", start=0, end=2)'


def test_mention_links_takes_any_mapping() -> None:
    links = UserDict({"bob": "/bob"})
    assert "/bob" in bb_king.parse("@bob").to_html(mention_links=links)


def test_rewrite_quotes() -> None:
    seen = []

    def change(quote: bb_king.Quote) -> bb_king.QuoteArgs | None:
        seen.append((quote.author, quote.link, quote.date, quote.depth))
        return bb_king.QuoteArgs(quote.author, post_id=9001, link="x y", date=4)

    source = "a\r\n[quote author=Bob link=msg=5]x[/quote]"
    result = bb_king.rewrite_quotes(source, change)
    assert seen == [("Bob", "msg=5", None, 1)]
    assert result == 'a\r\n[quote author="Bob" post=9001 link="x y" date=4]x[/quote]'
    args = bb_king.QuoteArgs("a", 1, "b", 2)
    assert (args.author, args.post_id, args.link, args.date) == ("a", 1, "b", 2)
    assert args == bb_king.QuoteArgs("a", 1, "b", 2)
    with pytest.raises(TypeError):
        bb_king.rewrite_quotes(source, lambda quote: "x")  # type: ignore[arg-type,return-value]
    with pytest.raises(ZeroDivisionError):
        bb_king.rewrite_quotes(source, lambda quote: 1 // 0)  # type: ignore[arg-type,return-value]


def test_a_tag_without_a_callback() -> None:
    dialect = Dialect.smf(tags=[Tag("nsfw", block=True, spoiler=True, output=SPOILER)])
    expected = bb_king.to_html("[spoiler=Not safe for work]x[/spoiler]")
    assert bb_king.to_html("[nsfw]\nx\n[/nsfw]", dialect) == expected
    assert bb_king.parse("[nsfw]x[/nsfw]", dialect).to_text(spoilers=False) == ""
    assert not Dialect.smf().has_tag("nsfw")


def test_a_tag_with_a_callback() -> None:
    def render(args: dict[str, str]) -> Element:
        inner = Element("div", {"class": "body"}, [CONTENT])
        return Element("details", {"title": args.get("why", "?")}, ["<b>", inner])

    tag = Tag(
        "nsfw",
        block=True,
        callback=render,
        args=[Arg("why", "text")],
        value_arg="why",
        elements={"details": ["title"], "div": ["class"]},
        classes=["body"],
    )
    dialect = Dialect.smf(tags=[tag])
    html = bb_king.to_html("[nsfw=a < b][b]x[/b][/nsfw]", dialect)
    assert html == (
        '<details title="a &lt; b">&lt;b&gt;<div class="body"><strong>x</strong></div></details>'
    )
    assert "body" in dialect.output_vocabulary().classes


def test_callback_exceptions_arrive_unchanged() -> None:
    error = KeyError("gone")

    def render(args: dict[str, str]) -> Element:
        raise error

    dialect = Dialect.smf(tags=[Tag("x", callback=render)])
    with pytest.raises(KeyError) as caught:
        bb_king.to_html("a[x]b[/x]", dialect)
    assert caught.value is error
    assert "render" in [frame.name for frame in traceback.extract_tb(caught.value.__traceback__)]


@pytest.mark.parametrize("result", ["<b>", None, Element("div", {"title": Class("x")})])
def test_callbacks_must_return_elements_of_strings(result: Any) -> None:
    tag = Tag("x", callback=lambda args: result, elements={"div": ["title"]})
    with pytest.raises(TypeError):
        bb_king.to_html("[x]b[/x]", Dialect.smf(tags=[tag]))


def test_callbacks_must_stay_in_their_vocabulary() -> None:
    tag = Tag("x", callback=lambda args: Element("div", {"id": "x"}), elements={"div": ["class"]})
    with pytest.raises(bb_king.DialectError, match="id"):
        bb_king.to_html("[x]b[/x]", Dialect.smf(tags=[tag]))


def test_every_part_of_a_definition_is_used() -> None:
    tag = Tag(
        "chart",
        args=[
            Arg("kind", OneOf(["bar", "pie"]), required=True),
            Arg("n", Integer(1, 9)),
            *(Arg(ty, ty) for ty in ("color", "size", "font", "url", "text", "identifier")),
        ],
        value_arg="kind",
        on_invalid="literal",
        verbatim=True,
        code=True,
        only_inside=["quote"],
        forms=[Form("bars", "[chart kind=bar n={n}]", "[/chart]")],
        output=Element(
            "a",
            {"href": ArgValue("url"), "title": "t", "style": Style("color", "color")},
            [ArgValue("n", "none"), CONTENT],
        ),
    )
    row = Tag("dots", only_children=["dot"], output=Element("div", {}, [CONTENT]))
    dot = Tag("dot", singleton=True, output=Element("hr"))
    dialect = Dialect.smf(tags=[tag, row, dot])
    html = bb_king.to_html(
        "[quote][chart kind=bar url=/x color=red n=3][b][/chart][/quote]", dialect
    )
    assert '<a href="/x" title="t" style="color: red">3[b]</a>' in html
    assert bb_king.to_html("[chart=bar]x[/chart]", dialect) == "[chart=bar]x[/chart]"
    assert "[chart=cake]" in bb_king.to_html("[quote][chart=cake]x[/chart][/quote]", dialect)
    assert bb_king.to_html("[dots][dot][b]x[/b][/dots]", dialect) == "<div><hr>[b]x[/b]</div>"
    described = {tag["name"]: tag for tag in json.loads(dialect.describe())["tags"]}
    assert described["chart"]["forms"][0]["args"] == [
        {"name": "n", "type": "integer", "min": 1, "max": 9}
    ]


@pytest.mark.parametrize(
    "tag",
    [
        Tag("x", output=Element("script", {}, [CONTENT])),
        Tag("x", output=Element("div", {"onclick": "x"}, [CONTENT])),
        Tag("B", output=Element("div", {}, [CONTENT])),
        Tag("h1", output=Element("div", {}, [CONTENT])),
        Tag("x", output=Element("div", {"title": ArgValue("y")}, [CONTENT])),
        Tag("x", callback=lambda args: Element("div"), elements={"div": ["onclick"]}),
    ],
)
def test_invalid_definitions(tag: Tag) -> None:
    with pytest.raises(bb_king.DialectError):
        Dialect.smf(tags=[tag])


def test_definitions_that_make_no_sense() -> None:
    with pytest.raises(TypeError, match="either"):
        Dialect.smf(tags=[Tag("x")])
    with pytest.raises(ValueError, match="on_invalid"):
        Dialect.smf(tags=[Tag("x", output=SPOILER, on_invalid="explode")])  # type: ignore[arg-type]
    with pytest.raises(ValueError, match="argument type"):
        Dialect.smf(tags=[Tag("x", output=SPOILER, args=[Arg("a", "date")])])  # type: ignore[arg-type]


def test_settings_and_dialect_changes() -> None:
    dialect = Dialect.smf(
        max_depth=2,
        max_image_size=10,
        url_schemes=["https"],
        link_rel="nofollow",
        image_loading=None,
        mention_pattern="[a-z]+",
        without=["font"],
    )
    assert bb_king.to_html("[b][b][b]x[/b][/b][/b]", dialect).count("<strong>") == 2
    assert bb_king.to_html("[img width=99]/a[/img]", dialect) == '<img src="/a" alt="" width="10">'
    assert bb_king.to_html("[url=http://e.example]x[/url]", dialect) == "x"
    assert 'rel="nofollow"' in bb_king.to_html("[url=/x]x[/url]", dialect)
    assert not dialect.has_tag("font")
    assert [m.name for m in dialect.find_mentions("@Bob @bob")] == ["bob"]
    smaller = dialect.extend(without=["b"], class_prefix="z-")
    assert dialect.has_tag("b")
    assert not smaller.has_tag("b")
    assert "z-quote" in smaller.output_vocabulary().classes
    assert not Dialect.empty().has_tag("b")
    with pytest.raises(bb_king.DialectError):
        Dialect.smf(max_depth=0)


class Text(str):
    """A subclass of str, as Django's SafeString is."""

    __slots__ = ()

    def encode(self, *args: object) -> bytes:
        raise AssertionError("not to be called")


def test_subclasses_are_accepted() -> None:
    class Div(Element):
        pass

    output = Div(Text("div"), {Text("title"): Text("t")}, [Text("a"), CONTENT])
    kind: Any = Text("text")
    declared = Tag("x", args=[Arg("k", kind)], output=output)
    called = Tag("x", callback=lambda args: output, elements={"div": ["title"]})
    for tag in (declared, called):
        html = bb_king.to_html(Text("[x]b[/x]"), Dialect.smf(tags=[tag]))
        assert html == '<div title="t">ab</div>'
    assert bb_king.parse(Text("a" + chr(0xD800))).to_text() == "a" + chr(0xFFFD)


def test_foreign_classes_are_not_taken_for_ours() -> None:
    class Element:
        name, attrs, children = "div", (), ()

    with pytest.raises(TypeError):
        Dialect.smf(tags=[Tag("x", output=Element())])  # type: ignore[arg-type]


def test_deep_elements_do_not_end_the_process() -> None:
    deep = Element("b")
    for _ in range(50_000):
        deep = Element("b", {}, [deep])
    with pytest.raises(bb_king.DialectError, match="deep"):
        Dialect.smf(tags=[Tag("x", output=deep)])
    dialect = Dialect.smf(tags=[Tag("x", callback=lambda args: deep, elements={"b": []})])
    with pytest.raises(bb_king.DialectError, match="deep"):
        bb_king.to_html("[x]y[/x]", dialect)


def test_definitions_can_be_used_twice() -> None:
    inside = (name for name in ["quote"])
    tag = Tag("x", output=Element("div", {}, iter([CONTENT])), only_inside=inside)
    for _ in range(2):
        dialect = Dialect.smf(tags=[tag])
        assert bb_king.to_html("[x]a[/x]", dialect) == "[x]a[/x]"
        assert "<div>a</div>" in bb_king.to_html("[quote][x]a[/x][/quote]", dialect)


def test_results_can_be_put_in_sets() -> None:
    doc = bb_king.parse("[quote=A]@bob[/quote]")
    assert len({*doc.mentions, *bb_king.parse(doc.source).mentions}) == 1
    assert len({*doc.quotes, *doc.quotes}) == 1
    assert len({doc.mentions[0].in_quote, doc.mentions[0].in_code}) == 2
    assert len({bb_king.QuoteArgs("a"), bb_king.QuoteArgs("a")}) == 1
    assert len(set(Dialect.smf().find_mentions("@a @a"))) == 2
    # Equal documents can have different sources, so a document has no useful hash.
    with pytest.raises(TypeError):
        hash(doc)


@pytest.mark.parametrize(
    "make",
    [
        lambda: Dialect.smf(max_depth=-1),
        lambda: Dialect.smf(max_image_size=2**40),
        lambda: Dialect.smf(tags=[Tag("x", output=SPOILER, args=[Arg("n", Integer(0, 2**70))])]),
        lambda: Dialect.smf().extend(without=["nope"]),
        lambda: bb_king.quote("x", dialect=Dialect.empty()),
    ],
)
def test_dialect_faults_are_dialect_errors(make: Callable[[], object]) -> None:
    with pytest.raises(bb_king.DialectError):
        make()


def test_numbers_beyond_64_bits() -> None:
    with pytest.raises(OverflowError):
        bb_king.quote("x", post_id=2**70)
    with pytest.raises(OverflowError):
        bb_king.parse("x").to_text(max_length=-1)


def test_vocabulary() -> None:
    vocabulary = Dialect.smf(anchor_prefix="to-").output_vocabulary()
    assert vocabulary.class_patterns == {"language-*"}
    assert vocabulary.id_prefixes == {"to-"}
    assert vocabulary.url_schemes == {"http", "https", "mailto"}
    assert "color" in vocabulary.css_properties


def test_settings_of_the_wrong_type() -> None:
    with pytest.raises(TypeError):
        Dialect.smf(max_depth="deep")  # type: ignore[arg-type]
    tag = Tag("x", callback=lambda args: SPOILER, elements=["div"])  # type: ignore[arg-type]
    with pytest.raises(TypeError):
        Dialect.smf(tags=[tag])
