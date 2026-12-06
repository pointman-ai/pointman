"""CreatePost's display blocks on the Rust core (MB-1080 C1-d): a post of headings, stats, meters, rings, tables, lists,
code, diffs, images, timelines, empties and stacks, written by Rust, is the same post Python writes, row for row (each
block's family, body, parent, slot and place) and as each core answers it; and what Rust isn't sure of goes to Python
before anything is written, which answers or refuses it in its own words."""

import json

import httpx
import pytest

from messageboard.server import db
from tests import both_cores
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_rust_attention import W, board
from tests.test_rust_post_create import plain, to_python
from tests.test_typed_post_blocks import a_file

pytestmark = pytest.mark.both_cores


def block_rows(env, mid: int) -> list[tuple]:
    """A post's block rows in the order they were made, each parent as the place of its row in that order."""
    conn = db.connect(env["data"] / "board.db")
    try:
        got = [tuple(r) for r in conn.execute("SELECT id, parent_id, slot, position, family, body FROM post_blocks "
                                              "WHERE message_id = ? ORDER BY id", (mid,))]
    finally:
        conn.close()
    at = {r[0]: i for i, r in enumerate(got)}
    return [(at.get(parent), slot, position, family, body) for _, parent, slot, position, family, body in got]


def twin(env, body: dict) -> list[tuple]:
    """The post made by the test's core (Rust's, under rust) and, under rust, by Python too: the same answer and the
    same block rows. Its rows."""
    who = env["james"]
    r = env["client"].post(f"{W}/posts", headers=who, json=body)
    assert r.status_code == 201, r.text
    mine = r.json()["post"]["id"]
    if both_cores.CORE == "rust":
        assert r.headers["x-pointman-core"] == "rust", r.text
        (live,) = both_cores.LIVE.values()
        py = httpx.post(f"{live.python.url}{W}/posts", headers=who, json=body)
        assert py.status_code == 201, py.text
        theirs = py.json()["post"]["id"]
        assert plain(r.json(), mine) == plain(py.json(), theirs), body
        assert block_rows(env, int(mine[5:])) == block_rows(env, int(theirs[5:])), body
    return block_rows(env, int(mine[5:]))


WORDS = {"text": {"markdown": "What the blocks show."}}
FAMILIES = {
    "heading": {"text": {"markdown": "Release 18", "heading": {"level": 2, "subtitle": "out today"}}},
    "heading, the app's level": {"name": "top", "text": {"markdown": "Checks", "heading": {}}},
    "stat": {"chart": {"type": "TYPE_STAT", "title": "Tests", "data": {"columns": ["value", "delta"],
                                                                      "rows": [[1584, "+12"]]},
                       "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_QUANTITATIVE"}}, "tone": "TONE_GOOD"}},
    "meter": {"chart": {"type": "TYPE_STAT", "title": "Disk", "data": {"columns": ["value", "note"],
                                                                      "rows": [[42.5, "of 100 GB"]]},
                        "options": {"max": 100}, "tone": "TONE_WARN"}},
    "ring": {"chart": {"type": "TYPE_STAT", "title": "Done", "data": {"columns": ["value", "detail"],
                                                                     "rows": [["3 of 4", "tasks"]]},
                       "options": {"ring": True, "fill": 0.75, "max": 4}, "link": "https://example.com/r"}},
    "table": {"chart": {"type": "TYPE_TABLE", "title": "Checks", "description": "CI",
                        "data": {"columns": ["Check", "Result", "Ms"],
                                 "rows": [["iOS", "pass", 12.5], ["Mac", None, True], ["ünï", "✓"]],
                                 "rowIds": ["ios", "mac", "u"]}}},
    "list": {"list": {"style": "STYLE_CARDS", "limit": 2, "items": [
        {"id": "a", "title": "MB-12", "subtitle": "In review", "badge": "3", "tone": "TONE_INFO",
         "at": "2026-12-06T12:00:00.250Z", "link": "https://example.com/a", "icon": "doc", "context": "#eng",
         "note": "quiet"},
        {"id": "b", "title": "MB-13"}]}},
    "list of rows": {"list": {"items": [{"id": "a", "title": "one"}]}},
    "code": {"code": {"source": {"text": "print(1)\n", "language": "python", "path": "a.py", "firstLine": 3,
                                 "fromLine": 4, "toLine": 5}}},
    "diff": {"code": {"diff": {"files": [{"path": "a.py", "status": "modified", "patch": "@@ -1 +1 @@\n-a\n+b",
                                          "additions": 1, "deletions": 0, "previousPath": "b.py"}]}}},
    "timeline": {"list": {"style": "STYLE_TIMELINE", "items": [
        {"id": "e1", "at": "2026-12-06T12:00:00Z", "badge": "deploy", "markdown": "**live**"}, {"id": "e2"}]}},
    "empty": {"empty": {"title": "Nothing yet", "note": "check back"}},
    "empty, untitled": {"empty": {}},
    "stack": {"layout": {"stack": {"horizontal": True, "gap": 8, "children": [
        {"chart": {"type": "TYPE_STAT", "title": "A", "data": {"columns": ["value"], "rows": [[1]]}}},
        {"layout": {"stack": {"children": [{"text": {"markdown": "inside"}}, {"empty": {"title": "x"}}]}}},
        {"text": {"markdown": "Beside", "heading": {"level": 3}}}]}}},
}


def test_display_families_on_both_cores(env):  # noqa: F811
    ch = {"channel": {"id": board(env)["channel"]}}
    for name, block in FAMILIES.items():
        rows = twin(env, {**ch, "blocks": [WORDS, block]})
        assert len(rows) >= 2, name
    # all of them in one post, words last, then a nested stack's words alone
    rows = twin(env, {**ch, "blocks": [*FAMILIES.values(), WORDS]})
    assert [r[3] for r in rows if r[0] is None][:3] == ["text", "text", "chart"]
    nested = [r for r in rows if r[0] is not None]
    assert [(r[1], r[2], r[3]) for r in nested][:3] == [("", 0, "chart"), ("", 1, "layout"), ("", 0, "text")]
    twin(env, {**ch, "blocks": [{"layout": {"stack": {"children": [{"text": {"markdown": "only words"}}]}}}]})


def test_images_and_files_on_both_cores(env):  # noqa: F811
    c, james = env["client"], env["james"]
    ch = {"channel": {"id": board(env)["channel"]}}
    f = a_file(c, james)
    ver = f["latest"]["id"]
    image = {"name": "shot", "files": {"files": [{"file": {"id": f["id"]}, "version": {"id": ver}, "alt": "The loft",
                                                  "width": 640, "height": 480.5}]}}
    rows = twin(env, {**ch, "blocks": [WORDS, image]})
    assert json.loads(rows[1][4])["name"] == "shot"
    # an image inside a stack, the same file again on its own: attached once
    twin(env, {**ch, "blocks": [{"layout": {"stack": {"children": [WORDS, image]}}},
                                {"files": {"files": [{"file": {"id": f["id"]}, "version": {"id": ver}}]}}]})


def test_what_rust_leaves_to_python_on_both_cores(env):  # noqa: F811
    ch = {"channel": {"id": board(env)["channel"]}}
    ask = {"ask": {"choice": {"options": ["A", "B"], "pick": 1}}}
    stat = FAMILIES["stat"]["chart"]
    deep = WORDS
    for _ in range(8):
        deep = {"layout": {"stack": {"children": [deep]}}}
    big = {"chart": {"type": "TYPE_TABLE", "data": {"columns": ["a"], "rows": [["x" * 1000]] * 50,
                                                    "rowIds": [f"r{i}" for i in range(50)]}}}
    for why, blocks in {
        "a chart's spec": [WORDS, {"chart": {"type": "TYPE_BAR", "title": "Runs", "data": {
            "columns": ["day", "runs"], "rows": [["Mon", 12]]}, "encoding": {"x": {"field": "day"}}}}],
        "a palette": [WORDS, {"chart": {**stat, "palette": "PALETTE_CATEGORICAL"}}],
        "a custom block": [WORDS, {"custom": {"type": "resolve.timeline"}}],
        "a spawn card": [WORDS, {"spawn": {}}],
        "an extension's answer": [WORDS, {"extensionAnswer": {}}],
        "a block's id": [WORDS, {"id": "block_1", "empty": {}}],
        "the same name twice": [WORDS, {"name": "a", "empty": {}}, {"name": "a", "empty": {}}],
        "a name Python gives": [WORDS, {"name": "_1", "empty": {}}],
        "two decisions": [WORDS, ask, ask],
        "a question": [WORDS, {"ask": {"question": {"text": "ok?"}}}],
        "a command with blocks": [{"text": {"markdown": "/spawn x claude"}}, {"empty": {}}],
        "no words beside a block": [{"empty": {"title": "alone"}}],
        "tabs": [WORDS, {"layout": {"tabs": {"tabs": [{"id": "t", "title": "T"}]}}}],
        "a form": [WORDS, {"input": {"form": {"submit": "Go"}}}],
        "a tap": [WORDS, {"list": {"tap": True, "items": []}}],
        "more": [WORDS, {"list": {"more": True, "items": []}}],
        "a swipe": [WORDS, {"list": {"items": [{"id": "a", "title": "t", "swipe": [{"id": "s", "title": "S"}]}]}}],
        "a member named": [WORDS, {"list": {"items": [{"id": "a", "title": "t", "who": {"name": "james"}}]}}],
        "a row without its id": [WORDS, {"chart": {"type": "TYPE_TABLE", "data": {"columns": ["a"], "rows": [[1]]}}}],
        "a stat with two rows": [WORDS, {"chart": {**stat, "data": {"columns": ["value"], "rows": [[1], [2]]}}}],
        "a meter of text": [WORDS, {"chart": {"type": "TYPE_STAT", "title": "D", "data": {
            "columns": ["value"], "rows": [["x"]]}, "options": {"max": 4}}}],
        "a heading's level 4": [WORDS, {"text": {"markdown": "x", "heading": {"level": 4}}}],
        "lines without a start": [WORDS, {"code": {"source": {"text": "x", "toLine": 3}}}],
        "nested deep": [deep],
        "near 64 KB": [WORDS, big],
        "an image too wide": [WORDS, {"files": {"files": [{"file": {"id": "file_999999"}, "width": 5000}]}}],
    }.items():
        r = to_python(env, env["james"], {**ch, "blocks": blocks})
        assert r.status_code < 500, (why, r.text)
    # a number past 2^53: the request's own check refuses it, alike on both cores
    body = {**ch, "blocks": [WORDS, {"chart": {"type": "TYPE_TABLE", "data": {
        "columns": ["a"], "rows": [[1e300]], "rowIds": ["r"]}}}]}
    r = env["client"].post(f"{W}/posts", headers=env["james"], json=body)
    assert r.status_code == 400, r.text
    if both_cores.CORE == "rust":
        (live,) = both_cores.LIVE.values()
        py = httpx.post(f"{live.python.url}{W}/posts", headers=env["james"], json=body)
        assert (py.status_code, py.json()) == (r.status_code, r.json())
