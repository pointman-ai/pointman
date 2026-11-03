"""Blocks in posts (James, thread 649 [16405]; post_blocks.py): an agent's post carries display blocks v2 under its
text, checked whole and refused saying where and why, kept as its block rows (TYPES-12); /next's posts and events and
get_thread carry them; and a reply to one post goes in that post's side thread when it says side, from an agent
(create_post) as from people."""

import json

from google.protobuf import json_format

from messageboard.server import db, wake_prompts
from messageboard.typed import blockrows
from messageboard.typed.blocks import block_pb
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_replies import W, first, n, plain as plain_id, say, start
from tests.test_typed_mcp import line

REPORT = [
    {"type": "heading", "id": "h", "text": "Release 18", "level": 2, "subtitle": "core + nodes"},
    {"type": "stack", "id": "row", "axis": "h", "children": [
        {"type": "stat", "id": "pass", "label": "Passed", "value": 1584, "tone": "good"},
        {"type": "stat", "id": "fail", "label": "Failed", "value": 0, "delta": "-2", "tone": "good"},
        {"type": "stat", "id": "time", "label": "Suite", "value": "11 min"},
    ]},
    {"type": "table", "id": "checks", "columns": ["Check", {"id": "ms", "title": "Time", "align": "trailing"}],
     "rows": [{"id": "r1", "cells": ["iOS", 812]}, {"id": "r2", "Check": "Mac", "ms": 640.5}]},
    {"type": "chart", "id": "c", "spec": {"type": "bar", "title": "Minutes by suite",
                                          "data": {"columns": ["suite", "min"], "rows": [["core", 11], ["node", 6]]},
                                          "encoding": {"x": {"field": "suite", "type": "nominal"},
                                                       "y": {"field": "min", "type": "quantitative"}}}},
]
EVERY = REPORT + [
    {"type": "text", "id": "t", "markdown": "**Shipped.**"},
    {"type": "meter", "id": "m", "label": "5 hours", "value": 0.62, "max": 1, "tone": "warn", "note": "resets 14:00"},
    {"type": "ring", "id": "ring", "value": 3, "of": 5, "fill": 0.6, "title": "Nodes", "detail": "2 away", "tone": "info"},
    {"type": "list", "id": "l", "style": "cards", "limit": 2, "tap": False, "items": [
        {"id": "a", "title": "PR 42", "subtitle": "ready", "badge": 3, "link": "https://github.com/o/r/pull/42",
         "tone": "good", "swipe": []}]},
    {"type": "code", "id": "code", "text": "print(1)", "language": "python", "path": "a.py", "lines": [1, 1], "start": 1},
    {"type": "diff", "id": "d", "files": [{"path": "a.py", "status": "modified", "additions": 1, "deletions": 0,
                                           "patch": "@@ -1 +1 @@\n-x\n+y"}], "lines": [1, 2]},
    {"type": "image", "id": "img", "file": "https://example.com/a.png", "alt": "a frame", "width": 640},
    {"type": "timeline", "id": "tl", "events": [{"id": "e1", "at": "2026-10-21T03:00:00Z", "who": "loupe",
                                                 "kind": "review", "markdown": "approved"}]},
    {"type": "empty", "id": "e", "title": "Nothing yet", "note": "the nightly runs at 02:00"},
]


def shown(env, post: str) -> list[dict]:
    """A post's display blocks, as its rows keep them, in today's shape (blockrows.shown_today)."""
    conn = db.connect(env["data"] / "board.db")
    try:
        r = conn.execute("SELECT id, body FROM messages WHERE id = ?", (int(post.split("_")[1]),)).fetchone()
        return blockrows.shown_today(conn, [r])[r["id"]]
    finally:
        conn.close()


def meta_of(env, mid: int) -> dict:
    conn = db.connect(env["data"] / "board.db")
    try:
        return db.loads(conn.execute("SELECT meta FROM messages WHERE id = ?", (mid,)).fetchone()[0], {}) or {}
    finally:
        conn.close()


def post(c, env, thr, text="Release 18 is out", **kw):
    """A reply with today's display blocks, as `pointman post --blocks` sends them: the node's route, their one way in
    since the switch (TYPES-12: typed calls take Blocks, test_typed_post_blocks has those)."""
    ch = channel_id(c, env["mac"], "general")
    return c.post(f"/v1/node/channels/{ch}/messages", json={"body": text, "thread_id": n(thr), **kw},
                  headers=env["mac"])


def refused(c, env, thr, blocks, text="x") -> str:
    r = post(c, env, thr, text, blocks=blocks)
    assert r.status_code == 400, r.text
    assert r.json()["error"]["code"] == "invalid_request"
    return r.json()["error"]["message"]


def test_a_post_carries_every_display_block(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    r = post(c, env, t["id"], blocks=EVERY)
    assert r.status_code == 200, r.text
    p = r.json()
    assert p["body"] == "Release 18 is out" and p["kind"] == "message"
    drawn = shown(env, f"post_{p['id']}")                         # its rows have the rest, each under its own id
    assert [b["id"] for b in drawn] == [b["id"] for b in EVERY]
    assert drawn[1]["children"][0] == EVERY[1]["children"][0] and drawn[2] == EVERY[2]
    chart = drawn[3]["spec"]
    assert chart["title"] == "Minutes by suite" and chart["spec_version"] == "1.0"  # filled in, as board.chart_post's
    assert not set(meta_of(env, p["id"])) & {"blocks", "blocks_version", "chart"}   # none of it in meta
    # a thread can start with them too
    ch = channel_id(c, env["mac"], "general")
    r = c.post(f"/v1/node/channels/{ch}/messages", json={"title": "Nightly", "body": "All green",
                                                          "blocks": REPORT[:2]}, headers=env["mac"])
    assert r.status_code == 200, r.text
    assert [b["id"] for b in shown(env, f"post_{r.json()['id']}")] == ["h", "row"]
    # a post without them is its words alone
    plain = say(c, scene, t["id"], "no blocks")
    assert shown(env, plain["id"]) == []


def test_events_carry_them(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    begin = c.get(f"{W}/events", headers=james).json()["next"]["id"]
    p = post(c, env, t["id"], blocks=REPORT).json()
    events = c.get(f"{W}/events", params={"after": begin}, headers=james).json()["events"]
    created = next(e["postCreated"]["post"] for e in events
                   if "postCreated" in e and e["postCreated"]["post"]["id"] == f"post_{p['id']}")
    assert [b.get("name") for b in created["blocks"]] == [None, "h", "row", "checks", "c"]   # words, then blocks
    assert created["blocks"][1]["text"]["heading"]["level"] == 2


def test_a_block_that_doesnt_check_refuses_the_post_saying_where_and_why(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    thr = t["id"]
    stat = {"type": "stat", "id": "s", "label": "Tests", "value": 3}
    assert refused(c, env, thr, [{**stat, "value": [3]}]) == "blocks[0].value: must be text or a number"
    assert refused(c, env, thr, [{"type": "stat", "id": "s", "value": 3}]).startswith("blocks[0].label: missing")
    assert refused(c, env, thr, [{**stat, "lable": "x"}]).startswith("blocks[0].lable: a stat block has no lable")
    assert "tone" in refused(c, env, thr, [{**stat, "tone": "green"}])
    assert refused(c, env, thr, [{"type": "stat", "label": "x", "value": 1}]).startswith("blocks[0].id: missing")
    assert "is another block's id too" in refused(c, env, thr, [
        {"type": "stack", "id": "s", "children": [stat]}])                                # ids across the tree
    assert refused(c, env, thr, [{"type": "stack", "id": "row", "children": [{**stat, "value": None}]}]) \
        .startswith("blocks[0].children[0].value: missing")
    assert "no 'gauge' block" in refused(c, env, thr, [{"type": "gauge", "id": "g"}])
    # nothing that takes input: no extension answers a post (loupe, [16416])
    assert refused(c, env, thr, [{"type": "actions", "id": "a", "buttons": [{"id": "b", "title": "Go"}]}]) == \
        "blocks[0]: a post's blocks can't have buttons: ask a decision (an Ask block with a choice) instead"
    for kind in ("tabs", "checklist", "form", "credential", "review", "waterfall"):
        assert "a post's blocks can't" in refused(c, env, thr, [{"type": kind, "id": "x"}])
    assert "open the review with /review" in refused(c, env, thr, [{"type": "review", "id": "rv"}])   # a pane's
    assert "Open the trace with /trace" in refused(c, env, thr, [{"type": "waterfall", "id": "tr"}])   # EXT-54
    assert "nothing answers a tap" in refused(c, env, thr, [
        {"type": "table", "id": "t", "columns": ["a"], "rows": [], "tap": True}])
    assert refused(c, env, thr, [{"type": "list", "id": "l", "items": [
        {"id": "a", "title": "x", "swipe": [{"id": "s", "title": "Done"}]}]}]).startswith("blocks[0].items[0].swipe")
    # tables: rows by cells or by column, ids unique
    table = {"type": "table", "id": "t", "columns": ["a", "b"]}
    assert "not a column" in refused(c, env, thr, [{**table, "rows": [{"id": "r", "c": 1}]}])
    assert "3 cells for 2 columns" in refused(c, env, thr, [{**table, "rows": [{"id": "r", "cells": [1, 2, 3]}]}])
    assert "two rows with the id 'r'" in refused(c, env, thr, [{**table, "rows": [{"id": "r"}, {"id": "r"}]}])
    # a chart's spec as board.chart_post's, with its path
    bad = json.loads(json.dumps(REPORT[3]))
    bad["spec"]["encoding"]["x"]["field"] = "suit"
    why = refused(c, env, thr, [bad])
    assert why.startswith("blocks[0].spec") and "suit" in why
    assert "1 to 4096" in refused(c, env, thr, [{"type": "image", "id": "i", "file": "https://x/a.png", "width": 5e9}])
    assert "an https:// link" in refused(c, env, thr, [{"type": "image", "id": "i", "file": "http://x/a.png"}])
    # the text stays: it's the summary
    r = post(c, env, thr, " ", blocks=[stat])
    assert r.status_code == 400 and "needs text" in r.json()["error"]["message"], r.text
    # 64 KB at most
    big = [{"type": "text", "id": f"t{i}", "markdown": "x" * 1000} for i in range(70)]
    assert "over the 65,536" in refused(c, env, thr, big)
    # nothing was posted
    posts = c.get(f"{W}/posts", params={"thread": plain_id(thr)}, headers=james).json()["posts"]
    assert len(posts) == 1                                                     # the thread's own "Too blue?"


def test_an_image_is_a_file_in_the_posts_workspace(env):
    c, data, james, scene = env["client"], env["data"], env["james"], env["scene"]
    conn = db.connect(data / "board.db")
    conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (9002, 'acme', 'Acme', 0)")
    for pid, ws in ((9001, 1), (9002, 9002)):
        conn.execute("INSERT INTO projects (id, slug, name, created_at, updated_at, workspace_id) "
                     "VALUES (?, ?, ?, 0, 0, ?)", (pid, f"p{pid}", f"P{pid}", ws))
        conn.execute("INSERT INTO assets (id, project_id, path, title, kind, created_at, updated_at) "
                     "VALUES (?, ?, 'a.png', 'a', 'image', 0, 0)", (pid, pid))
    conn.close()
    t = start(c, james)
    r = post(c, env, t["id"], blocks=[{"type": "image", "id": "i", "file": "asset_9001", "alt": "frame"}])
    assert r.status_code == 200, r.text
    # another workspace's file is as good as none: no id reaches across the wall
    assert refused(c, env, t["id"], [{"type": "image", "id": "i", "file": "asset_9002"}]) == \
        "blocks[0].file: no asset_9002 here"


def typed(block: dict) -> dict:
    """One of today's blocks as create_post takes it: the Block, in protobuf's JSON."""
    return json_format.MessageToDict(block_pb(block))


def test_mcp_create_post_with_blocks(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    text, err = call(c, scene, "create_post", thread=plain_id(t["id"]), blocks=["Release 18: all green", *map(typed, REPORT)])
    assert not err, text
    pid = line(text, "id")
    # the answer has each block, after the words: the heading, the stack of three stats, the table, the chart
    said = [ln.split("] ", 1)[1] for ln in text.splitlines() if ln.startswith("  - [block_")]
    assert said[:2] == ["Release 18: all green", "## Release 18"] and len(said) == 5, text
    assert said[2].startswith("layout: ") and said[2].count('"type":"TYPE_STAT"') == 3
    assert said[3].startswith("custom: ") and '"type":"table"' in said[3] and said[4].startswith('chart: {"type":"TYPE_BAR"')
    # get_thread and get_post have them whole
    text, _ = call(c, james, "get_thread", thread=plain_id(t["id"]), include_posts=True)
    assert "## Release 18" in text and '"title":"Passed"' in text and '"rows":[[1584]]' in text
    text, _ = call(c, james, "get_post", post=pid)
    assert "## Release 18" in text and '"title":"Passed"' in text and '"rows":[[1584]]' in text
    # refused, it says where and why, and nothing's posted
    before = c.get(f"{W}/posts", params={"thread": plain_id(t["id"])}, headers=james).json()["posts"]
    bad = {"chart": {"type": "TYPE_STAT", "title": "x", "data": {"columns": ["value"], "rows": [[{"n": 1}]]}}}
    text, err = call(c, scene, "create_post", thread=plain_id(t["id"]), blocks=["x", bad])
    assert err and text.endswith("blocks[1].value: must be text or a number"), text
    text, err = call(c, scene, "create_post", thread=plain_id(t["id"]), blocks=["x", {"input": {"actions": {}}}])
    assert err and "a post's blocks can't have buttons" in text, text
    text, err = call(c, scene, "create_post", thread=plain_id(t["id"]), blocks=["/pin https://example.com", typed(REPORT[0])])
    assert err and "a /command runs as its words alone" in text, text          # (typesmovein/switch e0104ae4)
    assert c.get(f"{W}/posts", params={"thread": plain_id(t["id"])}, headers=james).json()["posts"] == before
    # a new thread with them
    text, err = call(c, scene, "create_thread", channel="#general", title="Nightly", blocks=["green", typed(REPORT[0])])
    assert not err, text
    text, _ = call(c, james, "get_post", post=line(text, "id").replace("thr_", "post_"))
    assert "] green\n" in text and "] ## Release 18" in text


def test_pointman_post_sends_blocks_through_the_nodes_route(env):
    """`pointman post --blocks FILE` posts to /v1/node/channels/{id}/messages (node/tests/cli.rs has its side)."""
    c, mac = env["client"], env["mac"]
    ch = channel_id(c, mac, "general")
    r = c.post(f"/v1/node/channels/{ch}/messages", json={"body": "Backups OK", "blocks": REPORT[:2]}, headers=mac)
    assert r.status_code == 200, r.text
    assert [b["id"] for b in shown(env, f"post_{r.json()['id']}")] == ["h", "row"]
    assert not set(meta_of(env, r.json()["id"])) & {"blocks", "blocks_version"}
    r = c.post(f"/v1/node/channels/{ch}/messages", json={"body": "x", "blocks": [{"type": "nope", "id": "n"}]},
               headers=mac)
    assert r.status_code == 400 and r.json()["error"]["message"].startswith("blocks[0].type: no 'nope' block"), r.text


def test_an_agents_reply_to_one_post_goes_in_its_side_thread(env):
    """James, thread 649 [16405]: agents never used side threads. reply_to with side puts an agent's answer in that
    post's side thread (the wake line gives both), reply_to alone quotes it in the thread, and also_in_thread shows
    it in both: create_post says where, as people's apps do (TYPES-12, typesmcp [20616])."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james)
    q = say(c, james, t["id"], "@scene is the loft too blue?")

    def post(words, **where) -> str:
        text, err = call(c, scene, "create_post", thread=plain_id(t["id"]), blocks=[words], **where)
        assert not err, text
        return text

    text = post("a little: warming it", reply_to=n(q["id"]), side=True)
    assert line(text, "side_of") == plain_id(q["id"]) and line(text, "reply_to") == plain_id(q["id"])
    text = post("in the thread", reply_to=n(q["id"]))
    assert line(text, "reply_to") == plain_id(q["id"]) and "side_of" not in text
    text = post("for everyone", reply_to=n(q["id"]), side=True, also_in_thread=True)
    assert line(text, "side_of") == plain_id(q["id"]) and line(text, "also_in_thread") == "true"
    text = post("plain")
    assert "side_of" not in text and "reply_to" not in text
    # a person's reply through the API stays where it says: in the thread unless side or side_of
    p = say(c, james, t["id"], "thanks", reply_to=q["id"])
    assert "sideOf" not in p and p["replyTo"] == {"id": q["id"]}


def test_the_wake_prompt_steers_to_blocks_and_threads():
    base = {"author": "james", "channel_id": 2800, "name": "UI/UX", "body": "@scene numbers?", "why": "mention"}
    lines = wake_prompts.prompt_v4("scene", [{**base, "id": 12}])
    assert '→ reply with create_post(in_thread="post_12", blocks=["…"]): it goes in this post\'s thread ' \
        '(channel="ch_2800" instead: in the channel, for news all of it needs)' in lines
    assert "the first line is the answer (the result or decision, what you need), then numbers, status and " \
        "comparisons in create_post's blocks (at most 4 stats, the rest in one table), plain words." in lines
    assert "Answering one post (its question, a review note, one of its items) goes in that post's thread: " \
        "in_thread=<its id>." in lines
    # a reply in a thread: in that thread, by its own id
    assert '→ reply with create_post(in_thread="post_14", blocks=["…"]): it goes in [12]\'s thread' in \
        wake_prompts.prompt_v4("scene", [{**base, "id": 14, "in_thread": 12}])
    # a DM's post and a job's result: the channel
    for item in ({**base, "id": 12, "dm": True, "name": "", "why": "dm"},
                 {**base, "id": 12, "why": "job", "job": {"id": 3, "kind": "blender.render"}}):
        lines = wake_prompts.prompt_v4("scene", [item])
        assert '    → reply with create_post(channel="ch_2800", blocks=["…"])' in lines
    # @board's wake-timer reminder, a DM: the update goes where the promise is (MB-796): the channel itself for one
    # made there, its thread for one made in a thread
    reminder = {**base, "author": "board", "id": 40, "channel_id": 30210, "dm": True, "name": "", "why": "dm",
                "reminder": {"channel": 2800, "post": 12, "in_thread": None}}
    assert ('    → post your update in channel 2800, not this DM: create_post(channel="ch_2800", reply_to="post_12", '
            'blocks=["…"]), where your promise [12] is') in wake_prompts.prompt_v4("scene", [reminder])
    in_thread = {**reminder, "reminder": {"channel": 2800, "post": 12, "in_thread": 9}}
    assert ('    → post your update in channel 2800, not this DM: create_post(in_thread="post_12", blocks=["…"]), '
            'where your promise [12] is') in wake_prompts.prompt_v4("scene", [in_thread])


def test_wake_headings_name_the_channel_by_name_and_id():
    """docs/dev/flatter-board.md, "Agents' tools and wake headings": no group, since groups are each person's own."""
    base = {"author": "airlane", "channel_id": 28894, "name": "Plannning", "body": "x", "why": "mention"}
    assert wake_prompts.heading({**base, "id": 33052, "in_thread": 31069}) == \
        "[33052] mention from @airlane in “Plannning” (channel 28894) › thread of [31069]"
    assert wake_prompts.heading({**base, "id": 33052}) == "[33052] mention from @airlane in “Plannning” (channel 28894)"
    dm = {**base, "author": "james", "channel_id": 30210, "name": "", "dm": True}
    assert wake_prompts.heading({**dm, "id": 33060, "why": "dm"}) == "[33060] DM from @james (channel 30210)"
    assert wake_prompts.heading({**dm, "id": 33061, "why": "thread", "in_thread": 33060}) == \
        "[33061] thread from @james in a DM (channel 30210) › thread of [33060]"
    job = {**base, "id": 33070, "why": "job", "job": {"id": 9, "kind": "release.push"}}
    assert wake_prompts.heading(job) == \
        "[33070] job 9 (release.push) done: its result, posted as you in “Plannning” (channel 28894)"
    lines = wake_prompts.prompt_v4("scene", [{**base, "id": 33052, "in_thread": 31069,
                                              "context": [{"id": 31069, "author": "james", "body": "the plan"}]}])
    assert "    thread so far:\n      @james: the plan" in lines
    assert "a forum: channels hold posts; a post's replies are its thread" in lines
