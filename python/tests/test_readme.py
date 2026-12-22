"""The README is right: its Python examples run and its table of tags is what comes out."""

import re
from pathlib import Path

import pytest

import bb_king

README = (Path(__file__).parents[2] / "README.md").read_text()
EXAMPLES = re.findall(r"^```python\n(.*?)^```", README, re.DOTALL | re.MULTILINE)
ROWS = re.findall(r"^\| `(\[.*?)` \| `(.*)` \|$", README, re.MULTILINE)


@pytest.mark.parametrize("code", EXAMPLES)
def test_example(code: str) -> None:
    exec(compile(code, "README.md", "exec"), {})


@pytest.mark.parametrize(("source", "html"), ROWS)
def test_documented_tag(source: str, html: str) -> None:
    dialect = bb_king.Dialect.smf(class_prefix="agora-")
    assert bb_king.to_html(source, dialect) == html


def test_every_tag_is_documented() -> None:
    dialect = bb_king.Dialect.smf()
    documented = {name for source, _ in ROWS for name in bb_king.parse(source).tags_used}
    names = {name for name in re.findall(r'"name":"([a-z]+)","tags', dialect.describe())}
    described = {tag for tag in re.findall(r"\[([a-z]+)[\]= ]", dialect.describe())}
    assert described | names <= documented
    assert len(EXAMPLES) == 3
