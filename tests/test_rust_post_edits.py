"""A post's edits on the Rust core (MB-1080 C1-e): UpdatePost and BlockService's CreateBlock, UpdateBlock, DeleteBlock
and MoveBlock, made by Rust on one post and by Python on its twin, give the same answer and leave the same rows (its
words, mentions, references, files, audit and each block's row, a kept block keeping its id); and what Rust isn't sure
of goes to Python, which answers or refuses it in its own words."""

import httpx
import pytest

from messageboard.server import db
from tests import both_cores
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_rust_attention import W, board
from tests.test_rust_post_create import plain, rows
from tests.test_rust_post_display import block_rows

pytestmark = pytest.mark.both_cores

STACK = {"layout": {"stack": {"horizontal": True, "children": [
    {"text": {"markdown": "left"}}, {"code": {"source": {"text": "x = 1", "language": "python"}}}]}}}
POST = [{"text": {"markdown": "Status, @scene"}}, STACK, {"text": {"markdown": "the end"}}]


def q(env, sql: str, *args) -> list[tuple]:
    conn = db.connect(env["data"] / "board.db")
    try:
        return [tuple(r) for r in conn.execute(sql, args)]
    finally:
        conn.close()


def make(env, ch: str, blocks=POST) -> tuple[str, list[str]]:
    """A post of `blocks` james makes through Python (the test's own core when it's Python's), and its blocks' ids in
    the order they were made."""
    body = {"channel": {"id": ch}, "blocks": blocks}
    if both_cores.CORE == "rust":
        r = httpx.post(f"{base(env)}{W}/posts", headers=env["james"], json=body)
    else:
        r = env["client"].post(f"{W}/posts", headers=env["james"], json=body)
    assert r.status_code == 201, r.text
    mid = r.json()["post"]["id"]
    return mid, [f"block_{n}" for (n,) in q(env, "SELECT id FROM post_blocks WHERE message_id = ? ORDER BY id",
                                            int(mid[5:]))]


def state(env, mid: str) -> dict:
    """What an edit leaves: the post's rows, its blocks in the order made, its audit, and whether it's marked edited."""
    n = int(mid[5:])
    return {**rows(env, n), "blocks": block_rows(env, n),
            "audit": q(env, "SELECT action, detail FROM audit WHERE target = ? ORDER BY id", mid),
            "edited": q(env, "SELECT edited_at IS NOT NULL FROM messages WHERE id = ?", n)}


def base(env) -> str:
    (live,) = both_cores.LIVE.values()
    return live.python.url


def twin(env, ch: str, edit, blocks=POST) -> dict:
    """`edit(post, ids) -> (method, path after the post, body)` made by the test's core on one post (Rust, under rust)
    and, under rust, by Python on its twin: the same answer and the same rows. The answer."""
    c, who = env["client"], env["james"]
    if both_cores.CORE != "rust":
        mid, ids = make(env, ch, blocks)
        method, path, body = edit(mid, ids)
        r = c.request(method, f"{W}/posts/{mid}{path}", headers=who, json=body)
        assert r.status_code in (200, 201), r.text
        return r.json()
    (mine, mine_ids), (theirs, their_ids) = make(env, ch, blocks), make(env, ch, blocks)
    method, path, body = edit(mine, mine_ids)
    r = c.request(method, f"{W}/posts/{mine}{path}", headers=who, json=body)
    assert r.status_code in (200, 201), r.text
    assert r.headers["x-pointman-core"] == "rust", r.text
    method, path, body = edit(theirs, their_ids)
    py = httpx.request(method, f"{base(env)}{W}/posts/{theirs}{path}", headers=who, json=body)
    assert py.status_code == r.status_code, py.text
    assert plain(r.json(), mine) == plain(py.json(), theirs), body
    assert state(env, mine) == state(env, theirs), body
    return r.json()


def test_update_post_on_both_cores(env):  # noqa: F811
    ch = board(env)["channel"]
    # the first block kept by its id with new words and a new mention, the stack kept whole, the end dropped, a new
    # code block
    twin(env, ch, lambda p, ids: ("PATCH", "", {"blocks": [
        {"id": ids[0], "text": {"markdown": "Status now, @editor and @scene"}},
        {"id": ids[1], "layout": {"stack": {"horizontal": True, "children": [
            {"id": ids[2], "text": {"markdown": "left"}}, {"id": ids[3], "code": {"source": {"text": "x = 2"}}}]}}},
        {"code": {"source": {"text": "done()", "language": "python"}}}]}))
    # the same words again: no audit row, still edited
    twin(env, ch, lambda p, ids: ("PATCH", "", {"blocks": [{"text": {"markdown": "Status, @scene"}}]}))


def test_one_block_at_a_time_on_both_cores(env):  # noqa: F811
    ch = board(env)["channel"]
    new = {"text": {"markdown": "added for @editor"}}
    for edit in (
        lambda p, ids: ("POST", "/blocks", {"block": new}),                               # first in the post
        lambda p, ids: ("POST", "/blocks", {"after": {"id": ids[2]}, "block": new}),      # inside the stack
        lambda p, ids: ("PATCH", f"/blocks/{ids[0]}", {"block": {"text": {"markdown": "new words"}}}),
        lambda p, ids: ("PATCH", f"/blocks/{ids[1]}", {"block": {"layout": {"stack": {}}}}),  # keeps its children
        lambda p, ids: ("PATCH", f"/blocks/{ids[1]}", {"block": {"text": {"markdown": "no longer a stack"}}}),
        lambda p, ids: ("DELETE", f"/blocks/{ids[3]}", None),
        lambda p, ids: ("DELETE", f"/blocks/{ids[1]}", None),                              # with its children
        lambda p, ids: ("POST", f"/blocks/{ids[2]}:move", {"after": {"id": ids[4]}}),      # out of the stack
        lambda p, ids: ("POST", f"/blocks/{ids[4]}:move", {}),                             # first
        lambda p, ids: ("POST", f"/blocks/{ids[3]}:move", {}),                             # first in the stack
    ):
        twin(env, ch, edit)


def test_what_rust_leaves_to_python_on_both_cores(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = board(env)["channel"]
    mid, ids = make(env, ch)
    one, one_ids = make(env, ch, [{"text": {"markdown": "alone"}}])
    chart, chart_ids = make(env, ch, [{"text": {"markdown": "a table"}}, {"chart": {
        "type": "TYPE_TABLE", "title": "T", "data": {"columns": ["a"], "rows": [["1"]], "rowIds": ["r1"]}}}])
    other, other_ids = make(env, ch, [{"text": {"markdown": "another"}}])
    for who, method, path, body, want in (
        (scene, "PATCH", f"{mid}/blocks/{ids[0]}", {"block": {"text": {"markdown": "mine now"}}}, 403),
        (james, "PATCH", f"{mid}/blocks/block_999999", {"block": {"text": {"markdown": "x"}}}, 404),
        (james, "DELETE", f"{one}/blocks/{one_ids[0]}", None, 422),
        (james, "POST", f"{mid}/blocks/{ids[1]}:move", {"after": {"id": ids[2]}}, 422),
        (james, "POST", f"{mid}/blocks", {"block": {"ask": {"choice": {"options": ["A", "B"]}}}}, 422),
        (james, "PATCH", f"{chart}/blocks/{chart_ids[0]}", {"block": {"text": {"markdown": "the table"}}}, 200),
        (james, "PATCH", mid, {"blocks": [{"id": other_ids[0], "text": {"markdown": "stolen"}}]}, 422),
        (james, "POST", f"{mid}/blocks", {"block": {"id": ids[0], "text": {"markdown": "x"}}}, 422),
        # its links replaced, and a node's field set by a person (EXT-231)
        (james, "PATCH", other, {"blocks": [{"text": {"markdown": "see"}}], "links": ["https://example.com/a"]}, 200),
        (james, "PATCH", other, {"blocks": [{"text": {"markdown": "x"}}], "asExtension": {"id": "spacesheep"}}, 403),
    ):
        r = c.request(method, f"{W}/posts/{path}", headers=who, json=body)
        assert r.status_code == want, (path, body, r.text)
        if both_cores.CORE == "rust":
            assert r.headers["x-pointman-core"] == "python", (path, body, r.text)
