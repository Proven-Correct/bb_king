"""Sharing between threads, and letting other threads run during long calls."""

import threading
import time
from concurrent.futures import ThreadPoolExecutor

import bb_king


def test_one_document_rendered_from_eight_threads() -> None:
    doc = bb_king.parse("[quote=A][b]x[/b]\n@bob[/quote]" * 200)
    with ThreadPoolExecutor(8) as pool:
        results = set(pool.map(lambda _: doc.to_html(), range(64)))
    assert results == {doc.to_html()}


def test_another_thread_runs_during_a_parse() -> None:
    source = "[b]x[/b] [quote=A]y[/quote] " * 100_000
    ticks: list[float] = []
    done = threading.Event()

    def tick() -> None:
        while not done.is_set():
            ticks.append(time.perf_counter())
            time.sleep(0.0005)

    thread = threading.Thread(target=tick)
    thread.start()
    try:
        start = time.perf_counter()
        bb_king.parse(source)
        end = time.perf_counter()
    finally:
        done.set()
        thread.join()
    # Well inside the call: a tick just before or after it proves nothing.
    margin = (end - start) / 10
    assert any(start + margin < t < end - margin for t in ticks)


def test_callbacks_work_from_several_threads() -> None:
    def render(args: dict[str, str]) -> bb_king.Element:
        return bb_king.Element("div", {}, [bb_king.CONTENT])

    tag = bb_king.Tag("x", callback=render, elements={"div": []})
    dialect = bb_king.Dialect.smf(tags=[tag])
    with ThreadPoolExecutor(8) as pool:
        results = set(pool.map(lambda _: bb_king.to_html("[x]a[/x]" * 50, dialect), range(64)))
    assert results == {"<div>a</div>" * 50}
