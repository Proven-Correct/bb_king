"""The golden files of the Rust suite, run through the binding."""

import json
from pathlib import Path
from typing import Any

import pytest

import bb_king

GOLDEN = Path(__file__).parents[2] / "crates/bb_king/tests/golden"


def text(value: str | list[tuple[str, int]]) -> str:
    """A string, or a list of (text, count) pairs for very repetitive ones."""
    return value if isinstance(value, str) else "".join(part * n for part, n in value)


def cases() -> list[Any]:
    found = []
    for name in ("agora", "smf"):
        for case in json.loads((GOLDEN / f"{name}.json").read_text()):
            found.append(pytest.param(case, id=f"{name}/{case['id']}"))
    return found


@pytest.mark.parametrize("case", cases())
def test_golden(case: dict[str, Any]) -> None:
    dialect = bb_king.Dialect.smf(class_prefix="agora-")
    source, links = text(case["source"]), case.get("mention_links")
    html = bb_king.parse(source, dialect).to_html(mention_links=links)
    assert html == text(case["html"])
    assert bb_king.to_html(source, dialect, mention_links=links) == html


def test_the_files_are_the_ones_rust_reads() -> None:
    lock = json.loads((GOLDEN / "render.lock.json").read_text())
    assert lock["render_version"] == bb_king.RENDER_VERSION
    assert set(lock["html"]) == {param.id for param in cases()}
