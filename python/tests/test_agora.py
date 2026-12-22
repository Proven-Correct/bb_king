"""The BBCode scenarios of Agora's content-rendering specification, for the part that this
library does. Agora sanitizes last, so what is checked here is what nh3 returns.
"""

import re

import pytest
from test_properties import DIALECT, sanitize

import bb_king

LINKS = {"alice": "/forum/profile/alice/", "bob": "/forum/profile/bob/"}


def render(source: str) -> str:
    html = bb_king.parse(source, DIALECT).to_html(mention_links=LINKS)
    clean = sanitize(html)
    assert sanitize(clean) == clean
    return clean


@pytest.mark.parametrize(
    ("source", "html"),
    [
        (
            '[quote author="Bob Smith"]hi[/quote]',
            '<blockquote class="agora-quote" data-author="Bob Smith">'
            "<cite>Bob Smith</cite>hi</blockquote>",
        ),
        (
            "[list type=decimal][*]a[*]b[/list]",
            '<ol type="1"><li>a</li><li>b</li></ol>',
        ),
        ("[center]x[/center]", '<div style="text-align:center">x</div>'),
        ("[size=12]x[/size]", '<span style="font-size:12pt">x</span>'),
        (
            "[list][*][code]x[*]y[/code][/list]",
            "<ul><li><pre><code>x[*]y</code></pre></li></ul>",
        ),
        (
            "[quote]a\nb[/quote]",
            '<blockquote class="agora-quote">a<br>\nb</blockquote>',
        ),
        ("[code]a\nb\nc[/code]", "<pre><code>a\nb\nc</code></pre>"),
        ("[foo]a[/foo] [b]bold", "[foo]a[/foo] [b]bold"),
        ("a\0b", "a" + chr(0xFFFD) + "b"),
        ("@alice", '<a href="/forum/profile/alice/" class="agora-mention">@alice</a>'),
        ("@nobody @ALICE", "@nobody @ALICE"),
    ],
)
def test_exact_output(source: str, html: str) -> None:
    assert render(source) == html


@pytest.mark.parametrize("scheme", ["javascript", "data"])
def test_script_urls(scheme: str) -> None:
    html = render(f"[url={scheme}:x]a[/url][img]{scheme}:x[/img][url]{scheme}:x[/url]")
    assert "href" not in html
    assert "src" not in html


def test_anchor_names_cannot_equal_ids_of_the_page() -> None:
    html = render("[anchor]notes[/anchor][url=#notes]jump[/url][anchor]post-12[/anchor]")
    ids = re.findall(r'id="([^"]*)"', html)
    assert "post-12" not in ids
    assert f'href="#{ids[0]}"' in html


def test_nesting_beyond_the_limit() -> None:
    html = render("[b]" * 100 + "x" + "[/b]" * 100)
    assert html.count("<strong>") == 64
    assert html.count("[b]") == 36


def test_mention_shaped_text_in_an_attribute() -> None:
    source = "[quote=a > @bob <img src=q onerror=x>]hi[/quote]"
    html = render(source)
    assert "<img" not in html
    assert "<a" not in html
    assert bb_king.parse(source, DIALECT).mentions == ()


def test_mentions() -> None:
    def names(source: str) -> list[str]:
        mentions = bb_king.parse(source, DIALECT).mentions
        return [mention.name for mention in mentions if not mention.in_code.all]

    assert names("mail@host") == []
    assert names("[code]@property[/code]") == []
    assert names("@alice, @alice and @alice") == ["alice"]
    assert names("ask @alice or bob@example.com, not @x_y-z") == ["alice", "x_y-z"]
    assert render("[code]@alice[/code]") == "<pre><code>@alice</code></pre>"
    assert render("[url=/x]@alice[/url]").count("<a ") == 1


def test_quoted_post_ids() -> None:
    def ids(source: str) -> list[int | None]:
        return [quote.post_id for quote in bb_king.parse(source, DIALECT).quotes]

    assert ids("[quote=bob post=5]x[/quote]") == [5]
    assert ids('data-post-id="5"') == []
    assert ids("[quote author=Bob link=msg=77 date=1700000000]x[/quote]") == [None]


def test_generated_quotes() -> None:
    author = 'a]b "c"'
    [quote] = bb_king.parse(bb_king.quote("hello", author=author), DIALECT).quotes
    assert quote.author == author
    html = render(bb_king.quote("[/quote] and more", author="bob") + "typed after")
    assert html.endswith("[/quote] and more</blockquote>typed after")
    source = bb_king.quote("[list][*]a[/list] [quote]", author="bob", date=1700000000)
    assert "<ul><li>a</li></ul> [quote]</blockquote>note" in render(source + "note")


def test_plain_text() -> None:
    doc = bb_king.parse("intro [spoiler]secret[/spoiler] end", DIALECT)
    text = doc.to_text(spoilers=False)
    assert "intro" in text
    assert "end" in text
    assert "secret" not in text
