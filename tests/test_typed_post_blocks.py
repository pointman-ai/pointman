"""A post's blocks kept as rows (TYPES-13, TYPES-12, docs/dev/types.md): every post keeps each block with core's id,
through edits and moves, and its body is its words; it holds what post_blocks.check takes, checked by that same check;
a post core makes is its rows as it's made."""

import hashlib

from google.protobuf import json_format

from messageboard.server import db
from messageboard.typed import blockrows
from messageboard.typed.blocks import block_pb
from messageboard.typed.posts import placed
from pointman.v1 import blocks_pb2, conversations_pb2, ids_pb2, text_pb2
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_typed_conversations import general, ok
from tests.test_charts import loss_spec
from tests.test_v1 import app_token, png

NEXT = "/v1/workspaces/ws_1"


def today(d: dict) -> dict:
    """One of today's blocks as the Block a request sends."""
    return json_format.MessageToDict(block_pb(d))


def words(markdown: str) -> dict:
    return {"text": {"markdown": markdown}}


STATS = {"layout": {"stack": {"horizontal": True, "children": [
    today({"type": "stat", "id": "tests", "label": "Tests", "value": "1584/0", "tone": "good"}),
    today({"type": "stat", "id": "nodes", "label": "Nodes", "value": "2"})]}}}
TABLE = today({"type": "table", "id": "checks", "columns": ["Check", "Result"], "rows": [{"id": "r1", "cells": ["iOS", "pass"]}]})


def thread(c, who) -> str:
    return ok(c.post(f"{NEXT}/threads", headers=who, json={"channel": {"value": general(c, who)}, "title": "Blocks"}),
              201)["thread"]["id"]["value"]


def create(c, who, thr, *blocks, status=201):
    r = c.post(f"{NEXT}/posts", headers=who, json={"thread": {"value": thr}, "blocks": list(blocks)})
    assert r.status_code == status, r.text
    return r.json()["post"] if status == 201 else r


def ids(post) -> list[str]:
    out = []
    for b in post["blocks"]:
        out.append(b["id"]["value"])
        out.extend(k["id"]["value"] for k in b.get("layout", {}).get("stack", {}).get("children", []))
    return out


def number(post) -> int:
    return int((post["id"]["value"] if isinstance(post, dict) else post).split("_")[1])


def stored(env, post) -> tuple[str, list[str]]:
    """A post's body (its words, as search, notifications and agents read them) and whom it mentions."""
    conn = db.connect(env["data"] / "board.db")
    try:
        body = conn.execute("SELECT body FROM messages WHERE id = ?", (number(post),)).fetchone()[0]
        return body, [r[0] for r in conn.execute("SELECT m.handle FROM mentions x JOIN members m ON m.id = x.member_id "
                                                 "WHERE x.message_id = ? ORDER BY m.handle", (number(post),))]
    finally:
        conn.close()


def attached(env, post) -> list[tuple[str, str | None]]:
    """A post's attachments, as core keeps them: each file and its pinned version."""
    conn = db.connect(env["data"] / "board.db")
    try:
        return [(f"file_{r[0]}", f"ver_{r[1]}" if r[1] else None) for r in conn.execute(
            "SELECT asset_id, version_id FROM message_attachments WHERE message_id = ? ORDER BY position",
            (number(post),))]
    finally:
        conn.close()


def a_file(c, who, color=(200, 40, 40)) -> dict:
    """A file made through the typed calls: its upload, its bytes (their own plain path), then the file."""
    data = png(color)
    sha = hashlib.sha256(data).hexdigest()
    up = ok(c.post(f"{NEXT}/uploads", headers=who, json={"sha256": sha, "size": str(len(data)), "mime": "image/png"}),
            201)["upload"]
    if not up.get("done"):
        r = c.put(f"{NEXT}/uploads/{up['id']['value']}", params={"offset": 0}, content=data, headers=who)
        assert r.status_code == 200, r.text
    return ok(c.post(f"{NEXT}/files", headers=who, json={
        "name": "loft.png", "renditions": [{"sha256": sha, "name": "loft.png"}]}), 201)["file"]


def rows(env, post) -> list[int]:
    conn = db.connect(env["data"] / "board.db")
    try:
        return [r[0] for r in conn.execute("SELECT id FROM post_blocks WHERE message_id = ? ORDER BY id",
                                           (int(post["id"]["value"].split("_")[1]),))]
    finally:
        conn.close()


def test_a_post_keeps_its_blocks(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr = thread(c, james)
    post = create(c, scene, thr, words("Release 52 is live, @james."), STATS, TABLE, words("Both nodes too."))
    # each block, a stack's children too, has core's own id, from the table's sequence
    assert len(set(ids(post))) == 6 and all(i.startswith("block_") for i in ids(post))
    assert sorted(int(i.split("_")[1]) for i in ids(post)) == rows(env, post)
    stack = post["blocks"][1]["layout"]["stack"]
    assert stack["horizontal"] and [k["name"] for k in stack["children"]] == ["tests", "nodes"]
    assert post["blocks"][2]["chart"] == TABLE["chart"] and post["blocks"][3]["text"] == {"markdown": "Both nodes too."}
    # its body is its words, which search, notifications, mentions and agents read
    assert stored(env, post) == ("Release 52 is live, @james.\n\nBoth nodes too.", ["james"])
    assert ok(c.get(f"{NEXT}/posts/{post['id']['value']}", headers=james))["post"] == post
    listed = ok(c.get(f"{NEXT}/posts", headers=james, params={"thread": thr}))["posts"]
    assert post in listed
    # a person deletes it, and its rows go with it
    ok(c.delete(f"{NEXT}/posts/{post['id']['value']}", headers=james))
    assert rows(env, post) == []


def test_what_a_post_holds_is_what_v1_takes(env):  # noqa: F811
    c, james = env["client"], env["james"]
    thr = thread(c, james)
    before = ok(c.get(f"{NEXT}/posts", headers=james, params={"thread": thr}))["posts"]   # (the thread's own)
    say = words("What I found")
    for block, why in [
        ({"input": {"actions": {"buttons": [{"id": "go", "title": "Go"}]}}}, "can't have buttons"),
        ({"layout": {"tabs": {"tabs": [{"id": "a", "title": "A", "children": [say]}]}}}, "can't have tabs"),
        ({"ask": {"state": "STATE_OPEN"}}, "a decision is an Ask with a choice"),
        ({"spawn": {"agent": {"value": "mem_2"}}}, "core's"),
        ({}, "one of its families"),
    ]:
        r = create(c, james, thr, say, block, status=422)
        assert why in r.text, (block, r.text)
    assert "needs words too" in create(c, james, thr, TABLE, status=422).text
    assert "at least 1 item" in create(c, james, thr, status=422).text   # (protovalidate)
    r = create(c, james, thr, {"id": {"value": "block_1"}, **say}, status=422)
    assert "isn't one of this post's blocks" in r.text
    # nothing was posted by a refusal
    assert ok(c.get(f"{NEXT}/posts", headers=james, params={"thread": thr}))["posts"] == before


def test_changing_blocks_keeps_their_ids(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr = thread(c, james)
    post = create(c, scene, thr, words("First words."), STATS, TABLE)
    pid = post["id"]["value"]
    first, stack, table = (b["id"]["value"] for b in post["blocks"])
    tests, nodes = (k["id"]["value"] for k in post["blocks"][1]["layout"]["stack"]["children"])
    # UpdatePost: replaced whole; a block given with its id keeps it, one without is new, one left out goes
    blocks = post["blocks"][:2]
    blocks[0] = {"id": {"value": first}, **words("New words, @james.")}
    got = ok(c.patch(f"{NEXT}/posts/{pid}", headers=scene, json={"blocks": blocks + [words("Added.")]}))["post"]
    assert ids(got)[:4] == [first, stack, tests, nodes] and ids(got)[4] not in ids(post) and table not in ids(got)
    assert got["editedAt"] and int(table.split("_")[1]) not in rows(env, got)
    assert stored(env, got) == ("New words, @james.\n\nAdded.", ["james"])
    added = ids(got)[4]
    # one at a time: create after another, update, move, delete
    got = ok(c.post(f"{NEXT}/posts/{pid}/blocks", headers=scene, json={"after": {"value": stack}, "block": TABLE}), 201)["post"]
    new_table = got["blocks"][2]["id"]["value"]
    assert ids(got) == [first, stack, tests, nodes, new_table, added]
    changed = {"id": {"value": tests}, **today({"type": "stat", "id": "tests", "label": "Tests", "value": "1590/0"})}
    got = ok(c.patch(f"{NEXT}/posts/{pid}/blocks/{tests}", headers=scene, json={"block": changed}))["post"]
    assert got["blocks"][1]["layout"]["stack"]["children"][0]["chart"] == changed["chart"] and tests in ids(got)
    # a stack sent with no children keeps its own (its axis changes alone)
    got = ok(c.patch(f"{NEXT}/posts/{pid}/blocks/{stack}", headers=scene,
                     json={"block": {"id": {"value": stack}, "layout": {"stack": {}}}}))["post"]
    assert ids(got) == [first, stack, tests, nodes, new_table, added]
    assert "horizontal" not in got["blocks"][1]["layout"]["stack"]
    got = ok(c.post(f"{NEXT}/posts/{pid}/blocks/{added}:move", headers=scene, json={}))["post"]
    assert ids(got) == [added, first, stack, tests, nodes, new_table]   # unset `after`: first among its siblings
    got = ok(c.post(f"{NEXT}/posts/{pid}/blocks/{new_table}:move", headers=scene,
                    json={"after": {"value": tests}}))["post"]
    assert [k["id"]["value"] for k in got["blocks"][2]["layout"]["stack"]["children"]] == [tests, new_table, nodes]
    r = c.post(f"{NEXT}/posts/{pid}/blocks/{stack}:move", headers=scene, json={"after": {"value": nodes}})
    assert r.status_code == 422 and "inside itself" in r.text
    got = ok(c.delete(f"{NEXT}/posts/{pid}/blocks/{stack}", headers=scene))["post"]
    assert ids(got) == [added, first] and len(rows(env, got)) == 2   # its children went with it
    ok(c.delete(f"{NEXT}/posts/{pid}/blocks/{added}", headers=scene))
    r = c.delete(f"{NEXT}/posts/{pid}/blocks/{first}", headers=scene)
    assert r.status_code == 422 and "delete the post instead" in r.text
    # only its author changes it, only here, and only with its own blocks' ids
    r = c.patch(f"{NEXT}/posts/{pid}", headers=james, json={"blocks": [words("Mine now")]})
    assert r.status_code == 403
    other = create(c, scene, thr, words("Another"))
    r = c.patch(f"{NEXT}/posts/{pid}", headers=scene, json={"blocks": [other["blocks"][0]]})
    assert r.status_code == 422 and "isn't one of this post's blocks" in r.text
    assert c.delete(f"{NEXT}/posts/{pid}/blocks/block_999999", headers=scene).status_code == 404


def test_files_blocks_attach_as_v1_does(env):  # noqa: F811
    c, james = env["client"], env["james"]
    thr = thread(c, james)
    f = a_file(c, james)
    fid, ver = f["id"]["value"], f["latest"]["id"]["value"]
    pinned = {"files": {"files": [{"file": {"value": fid}, "version": {"value": ver}, "alt": "Loft"}]}}
    post = create(c, james, thr, words("The loft"), pinned)
    assert post["blocks"][1]["files"] == pinned["files"]
    assert attached(env, post) == [(fid, ver)]                                   # attached as /v1 attached it
    alone = create(c, james, thr, {"files": {"files": [{"file": {"value": fid}}]}})   # files alone need no words
    assert stored(env, alone)[0] == "" and attached(env, alone) == [(fid, None)]
    r = create(c, james, thr, words("x"), {"files": {"files": [{"file": {"value": "file_999999"}}]}}, status=404)
    assert "file" in r.text
    r = create(c, james, thr, words("x"), {"files": {"files": [{"file": {"value": fid}, "version": {"value": "ver_999999"}}]}},
               status=422)
    assert "not one of" in r.text
    for side in ({"width": 5e9}, {"width": 640, "height": 0}):   # an image 1 to 4096 a side: blocks.proto's rule
        r = create(c, james, thr, words("x"), {"files": {"files": [{"file": {"value": fid}, **side}]}}, status=422)
        assert "greater than or equal to 1 and less than or equal to 4096" in r.text
    # dropping the files block takes the file off the post
    got = ok(c.patch(f"{NEXT}/posts/{post['id']['value']}", headers=james, json={"blocks": [post["blocks"][0]]}))["post"]
    assert len(got["blocks"]) == 1 and attached(env, post) == []


def test_every_post_is_its_rows_from_the_start(env):  # noqa: F811
    """From the switch (TYPES-12) no post waits to move in: one core makes (board.post) is its rows as it's made, its
    words, display blocks and files each a row with core's id, changed through its blocks at once."""
    from messageboard.server import board

    c, james = env["client"], env["james"]
    thr = thread(c, james)
    f = a_file(c, james)
    conn = db.connect(env["data"] / "board.db")
    try:
        me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
        root = number(thr.replace("thr", "post"))
        channel = conn.execute("SELECT channel_id FROM messages WHERE id = ?", (root,)).fetchone()[0]
        with db.transaction(conn):
            look = board.post(conn, channel, me, "Look", thread_id=root, attachments=[(number(f), None)])
            counts = board.post(conn, channel, me, "Counts", thread_id=root, blocks=[
                {"type": "table", "id": "t", "columns": ["a"], "rows": [{"id": "r", "cells": ["1"]}]}])
    finally:
        conn.close()
    seen = ok(c.get(f"{NEXT}/posts/post_{look}", headers=james))["post"]
    assert sorted(int(i.split("_")[1]) for i in ids(seen)) == rows(env, seen) and len(ids(seen)) == 2
    assert seen["blocks"][0]["text"] == {"markdown": "Look"}
    assert seen["blocks"][1]["files"]["files"] == [{"file": f["id"]}]
    first = seen["blocks"][0]["id"]["value"]
    got = ok(c.patch(f"{NEXT}/posts/post_{look}/blocks/{first}", headers=james,
                     json={"block": {"id": {"value": first}, **words("Look again")}}))["post"]
    assert ids(got) == ids(seen) and got["blocks"][0]["text"]["markdown"] == "Look again"
    assert got["blocks"][1]["files"] == seen["blocks"][1]["files"]
    # display blocks too, and none of it in the post's meta
    got = ok(c.post(f"{NEXT}/posts/post_{counts}/blocks", headers=james, json={"block": words("More")}), 201)["post"]
    families = [next(k for k in b if k not in ("id", "name")) for b in got["blocks"]]
    assert families == ["text", "text", "chart"] and got["blocks"][2]["name"] == "t"   # a new block goes first
    conn = db.connect(env["data"] / "board.db")
    try:
        meta = conn.execute("SELECT meta FROM messages WHERE id = ?", (counts,)).fetchone()[0]
    finally:
        conn.close()
    assert not any(k in (db.loads(meta, {}) or {}) for k in ("blocks", "blocks_version", "chart"))


def test_what_words_name_is_placed_in_its_block():
    """Core finds what a post's words name in its body, its word blocks' words with a blank line between; each is
    given back in its own text block, counted from that block's start, in UTF-16 as TextRef counts."""
    post = conversations_pb2.Post(blocks=[
        blocks_pb2.Block(id=ids_pb2.BlockId(value="block_1"), text=blocks_pb2.Text(markdown="Hi 👋 @james")),
        blocks_pb2.Block(id=ids_pb2.BlockId(value="block_2"), layout=blocks_pb2.Layout(stack=blocks_pb2.Layout.Stack(
            children=[blocks_pb2.Block(id=ids_pb2.BlockId(value="block_3"), text=blocks_pb2.Text(markdown="See MB-12"))])))])
    body = blockrows.words(post.blocks)
    assert body == "Hi 👋 @james\n\nSee MB-12"
    at = len(body[:body.index("MB-12")].encode("utf-16-le")) // 2
    activity = conversations_pb2.PostActivity(refs=[text_pb2.TextRef(start=6, end=12, written="@james"),
                                                    text_pb2.TextRef(start=at, end=at + 5, written="MB-12")])
    placed(post, activity)
    assert [(r.block.value, r.start, r.end) for r in activity.refs] == [("block_1", 6, 12), ("block_3", 4, 9)]


def test_a_change_reads_the_post_inside_its_write(env, monkeypatch):  # noqa: F811
    """Two changes at once can't lose one: each reads the post's blocks inside the write transaction that saves them,
    and those run one at a time (cairn, 5918 [19877])."""
    c, scene, james = env["client"], env["scene"], env["james"]
    post = create(c, scene, thread(c, james), words("Words"))
    seen = []
    real = blockrows.current

    def watched(x, post):
        seen.append(x.c._tx is not None)
        return real(x, post)

    monkeypatch.setattr(blockrows, "current", watched)
    ok(c.post(f"{NEXT}/posts/{post['id']['value']}/blocks", headers=scene, json={"block": words("More")}), 201)
    ok(c.patch(f"{NEXT}/posts/{post['id']['value']}", headers=scene, json={"blocks": [words("Whole")]}))
    assert seen == [True, True]


def test_a_rename_reaches_a_posts_text_blocks(env):  # noqa: F811
    """@old in a post becomes @new when its author renames, in its text blocks as in its body (typesmovein, [20069])."""
    from messageboard.server import board

    c, james = env["client"], env["james"]
    post = create(c, james, thread(c, james), words("Over to @scene."), STATS, words("Thanks, @scene"))
    conn = db.connect(env["data"] / "board.db")
    try:
        board.rename(conn, conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0], "cutter")
    finally:
        conn.close()
    got = ok(c.get(f"{NEXT}/posts/{post['id']['value']}", headers=james))["post"]
    assert [b["text"]["markdown"] for b in got["blocks"] if "text" in b] == ["Over to @cutter.", "Thanks, @cutter"]
    assert stored(env, post)[0] == "Over to @cutter.\n\nThanks, @cutter"


def edited(env, post) -> tuple:
    """A post's edited and updated times, as core keeps them."""
    conn = db.connect(env["data"] / "board.db")
    try:
        return tuple(conn.execute("SELECT edited_at, updated_at FROM messages WHERE id = ?",
                                  (int(post["id"]["value"].split("_")[1]),)).fetchone())
    finally:
        conn.close()


def test_a_chart_that_doesnt_check_says_where_and_one_redrawn_isnt_an_edit(env):  # noqa: F811
    """A chart's own check failing is a 422 saying where and why, as post_blocks says it; a change to a chart block
    alone redraws it without marking the post edited (no notice), as board.update_chart's; any other change is an
    edit (shipwright, thread 20439 [20641])."""
    c, james, scene = env["client"], env["james"], env["scene"]
    thr = thread(c, james)
    chart = today({"type": "chart", "id": "loss", "spec": loss_spec()})
    wrong = json_format.MessageToDict(block_pb({"type": "chart", "id": "loss", "spec": loss_spec()}))
    wrong["chart"]["encoding"]["x"]["field"] = "stp"
    r = create(c, scene, thr, words("Loss so far"), wrong, status=422)
    message = r.json()["error"]["message"]
    assert message.startswith("blocks[1].spec") and "CHART_" in message and "stp" in message, message
    post = create(c, scene, thr, words("Loss so far"), chart)
    pid, block = post["id"]["value"], post["blocks"][1]["id"]["value"]
    was = edited(env, post)
    more = json_format.MessageToDict(block_pb({"type": "chart", "id": "loss",
                                               "spec": loss_spec([[0, 2.31, "a"], [100, 1.87, "a"], [200, 1.5, "a"]])}))
    got = ok(c.patch(f"{NEXT}/posts/{pid}/blocks/{block}", headers=scene,
                     json={"block": {"id": {"value": block}, **more}}))["post"]
    assert got["blocks"][1]["chart"]["data"]["rows"][-1] == [200, 1.5, "a"] and "editedAt" not in got
    assert edited(env, post)[0] is None and edited(env, post)[1] != was[1]    # redrawn: open apps reload it
    got = ok(c.patch(f"{NEXT}/posts/{pid}/blocks/{got['blocks'][0]['id']['value']}", headers=scene,
                     json={"block": {"id": got["blocks"][0]["id"], **words("Loss, redrawn")}}))["post"]
    assert got["editedAt"]                                                   # its words: an edit


def test_a_command_with_other_blocks_is_refused(env):  # noqa: F811
    """A post whose words are a /command runs as those words alone, so blocks beside it would be lost: refused, as
    the board's posting tool refused them before the switch (typesmcp, thread 20439 [20640])."""
    c, james = env["client"], env["james"]
    thr = thread(c, james)
    r = create(c, james, thr, words("/pin https://example.com"), TABLE, status=422)
    assert "a /command runs as its words alone" in r.json()["error"]["message"]
    r = create(c, james, thr, words("/pin https://example.com"), words("and this"), status=422)
    assert "a /command runs as its words alone" in r.json()["error"]["message"]


def test_a_deleted_file_leaves_the_posts_files_blocks(env):  # noqa: F811
    c, james = env["client"], env["james"]
    app = app_token(env["data"], "james", "iphone")
    thr = thread(c, james)
    made = [a_file(c, james, color) for color in ((10, 10, 10), (240, 240, 240))]
    post = create(c, james, thr, words("Two frames"), {"files": {"files": [{"file": f["id"]} for f in made]}})
    assert c.delete(f"{NEXT}/files/{made[0]['id']['value']}", headers=app).status_code == 200
    got = ok(c.get(f"{NEXT}/posts/{post['id']['value']}", headers=james))["post"]
    assert got["blocks"][1]["files"]["files"] == [{"file": made[1]["id"]}]           # the other stays
    assert c.delete(f"{NEXT}/files/{made[1]['id']['value']}", headers=app).status_code == 200
    got = ok(c.get(f"{NEXT}/posts/{post['id']['value']}", headers=james))["post"]
    assert [b["text"]["markdown"] for b in got["blocks"]] == ["Two frames"]           # a files block left with none goes
