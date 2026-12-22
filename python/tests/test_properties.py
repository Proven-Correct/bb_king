"""Properties over generated sources, and the contract with nh3.

A host is meant to run nh3 over the HTML with an allowlist built from the dialect's
vocabulary. nh3 must then keep everything. It may spell characters differently (it writes
a quotation mark in text as it is), so what is compared is the parsed content.
"""

import json
import re
from html.parser import HTMLParser

import nh3
import pytest
from hypothesis import given, settings
from hypothesis import strategies as st
from test_golden import GOLDEN, text

import bb_king

DIALECT = bb_king.Dialect.smf(class_prefix="agora-")
VOCABULARY = DIALECT.output_vocabulary()

PARTS = [
    "a", " ", "\n", "\r\n", "\0", "<", ">", "&", '"', "'", "\\", "é", "@bob", "[", "]", "=", "[/",
    "[b]", "[/b]", "[i]", "[/i]", "[url]", "[url=/x]", "[url=#t]", "[/url]", "[email]", "[/email]",
    "[img]", "[/img]", "http://e.example/?a=1&b", "[quote]", "[quote=Bob post=4]",
    '[quote author="', '[quote author="a]"]',
    "[/quote]", "[code]", "[code=c++]", "[/code]", "[nobbc]", "[/nobbc]",
    "[list]", "[list=a]", "[/list]", "[*]", "[li]", "[/li]", "[table]", "[/table]", "[tr]", "[/tr]",
    "[td]", "[/td]", "[center]", "[/center]", "[spoiler=T]", "[/spoiler]", "[anchor]", "[/anchor]",
    "[member]", "[/member]", "[pre]", "[/pre]", "[tt]", "[/tt]", "[me=Al]", "[/me]", "[abbr=x]",
    "[/abbr]", "[hr]", "[br]", "[glow=red]", "[/glow]", "[size=3]", "[size=010px]",
    "[/size]", "[color=red]",
    "[/color]", "[font=a b]", "[/font]", "[foo]",
]  # fmt: skip
PAIRS = [
    (part, f"[/{part[1:-1].split('=')[0].split()[0]}]")
    for part in PARTS
    if len(part) > 2 and part[0] == "[" and part[1].isalpha() and part[-1] == "]"
]
sources = st.recursive(
    st.lists(st.sampled_from(PARTS) | st.text(max_size=5), max_size=12).map("".join),
    lambda inner: st.lists(
        st.tuples(st.sampled_from(PAIRS), inner).map(lambda t: t[0][0] + t[1] + t[0][1]),
        max_size=4,
    ).map("".join),
    max_leaves=12,
)


class Content(HTMLParser):
    """Lists the tags, attributes and text of an HTML fragment, with entities decoded.

    Browsers ignore a newline right after ``<pre>``, so the library writes one more there.
    nh3 reads that correctly but does not write it again: with ``as_written`` false, the
    text is taken as nh3 understood it.
    """

    def __init__(self, html: str, *, as_written: bool = True) -> None:
        super().__init__(convert_charrefs=True)
        self.as_written = as_written
        self.found: list[object] = []
        self.feed(html)
        self.close()

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        # nh3 spaces the parts of a style differently.
        pairs = [
            (k, re.sub(r"\s*([:,])\s*", r"\1", v or "") if k == "style" else v) for k, v in attrs
        ]
        self.found.append(("start", tag, sorted(pairs, key=str)))

    def handle_endtag(self, tag: str) -> None:
        self.found.append(("end", tag))

    def handle_data(self, data: str) -> None:
        if self.as_written and self.found and self.found[-1] == ("start", "pre", []):
            data = data.removeprefix("\n")
        if not data:
            return
        if self.found and isinstance(self.found[-1], str):
            self.found[-1] += data
        else:
            self.found.append(data)


def sanitize(html: str, *, leave_out: str | None = None) -> str:
    elements = {
        name: set(attrs) for name, attrs in VOCABULARY.elements.items() if name != leave_out
    }
    return nh3.clean(
        html,
        tags=set(elements),
        attributes=elements,
        url_schemes=set(VOCABULARY.url_schemes),
        filter_style_properties=set(VOCABULARY.css_properties),
        link_rel=None,
    )


def check_nh3(html: str) -> None:
    assert Content(sanitize(html), as_written=False).found == Content(html).found


@pytest.mark.parametrize("name", ["agora", "smf"])
def test_nh3_keeps_the_golden_output(name: str) -> None:
    for case in json.loads((GOLDEN / f"{name}.json").read_text()):
        check_nh3(text(case["html"]))


def test_the_nh3_check_notices_a_missing_element() -> None:
    html = bb_king.to_html("[quote]x[/quote]", DIALECT)
    assert Content(sanitize(html, leave_out="blockquote")).found != Content(html).found


@settings(max_examples=1000, deadline=None)
@given(sources)
def test_nh3_keeps_generated_output(source: str) -> None:
    check_nh3(bb_king.to_html(source, DIALECT, mention_links={"bob": "/u/bob/"}))


@settings(max_examples=500, deadline=None)
@given(sources)
def test_round_trips(source: str) -> None:
    doc = bb_king.parse(source)
    assert bb_king.parse(doc.to_bbcode()) == doc
    assert doc.to_html() == bb_king.to_html(source)
    assert bb_king.rewrite_quotes(source, lambda quote: None) == source
    escaped = bb_king.parse(bb_king.escape(source))
    assert escaped.tags_used <= {"nobbc"}
    normal = source.replace("\r\n", "\n").replace("\r", "\n").replace("\0", "\ufffd")
    assert bb_king.to_html(bb_king.escape(source), bb_king.Dialect.empty()).count("<br>") == (
        normal.count("\n")
    )
    assert bb_king.testing.parse_steps(source) <= 12 * len(source.encode()) + 12


@settings(max_examples=500, deadline=None)
@given(sources, st.none() | st.text(min_size=1), st.none() | st.integers(0, 2**63 - 1))
def test_quotes_hold(body: str, author: str | None, post_id: int | None) -> None:
    [first, *rest] = bb_king.parse(bb_king.quote(body, author, post_id) + "[b]after[/b]").quotes
    assert all(quote.depth > 1 for quote in rest)
    if author is not None:
        author = author.replace("\r\n", "\n").replace("\r", "\n").replace("\0", "\ufffd")
    assert (first.author, first.post_id, first.depth) == (author, post_id, 1)
