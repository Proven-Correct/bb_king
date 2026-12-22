"""The package as installed: its names and the example in the contract."""

import json

import bb_king


def test_every_public_name_exists() -> None:
    for name in bb_king.__all__:
        assert getattr(bb_king, name) is not None


def test_render_version_is_a_positive_integer() -> None:
    assert isinstance(bb_king.RENDER_VERSION, int)
    assert bb_king.RENDER_VERSION > 0


def test_contract_example() -> None:
    """The whole interface in one example."""
    source, body = "[quote=Bob post=3]hi @alice[/quote][b]yes[/b]", "[b]x[/b]"
    dialect = bb_king.Dialect.smf(
        class_prefix="agora-", anchor_prefix="anchor-", spoiler_title="Spoiler"
    )
    doc = bb_king.parse(source, dialect)
    assert [m.name for m in doc.mentions] == ["alice"]
    assert [(q.author, q.post_id) for q in doc.quotes] == [("Bob", 3)]
    assert doc.tags_used == {"b", "quote"}
    assert doc.has_unbalanced is False
    html = doc.to_html(mention_links={"alice": "/forum/profile/alice/"})
    assert '<a href="/forum/profile/alice/" class="agora-mention">@alice</a>' in html
    assert doc.to_text(spoilers=False, quotes=False, max_length=200) == "yes"
    assert bb_king.escape("plain") == "plain"
    quoted = bb_king.quote(body, author="Bob", post_id=5)
    assert quoted == '[quote author="Bob" post=5][b]x[/b][/quote]'
    assert bb_king.parse(doc.to_bbcode(), dialect) == doc
    assert bb_king.rewrite_quotes(source, lambda quote: None, dialect) == source
    assert [m.name for m in dialect.find_mentions("hi @bob")] == ["bob"]
    assert bb_king.testing.parse_steps(source, dialect) > 0
    assert json.loads(dialect.describe())["version"] == 1
    assert "blockquote" in dialect.output_vocabulary().elements
