"""Every post made before the switch moves into block rows at it (TYPES-12, TYPES-13, docs/dev/types.md;
typed/movein.py): a post of each kind, put back as core kept it before the switch (no rows, its display blocks in
messages.meta), moves in to the very blocks a post made now has, read back through the typed calls, and its meta's display blocks
go. A decision, question, permission request, secret request, /spawn card or extension answer is drawn from its record
when read, its id its row's through a change of state; it's core's, so a change may move it, never make, change or
delete one (shipwright, 5918 [19928]). The move-in is a deploy step that refuses to run while core is up."""

import time

from fastapi.testclient import TestClient
from google.protobuf import json_format

from messageboard.server import board, db, decisions, names, secret_requests, spawning
from messageboard.server.app import create_app
from messageboard.typed import blockrows, movein
from messageboard.typed.blocks import block_dict, block_pb
from pointman.v1 import blocks_pb2
from tests.test_board import env  # noqa: F401  (env: a fixture)
from tests.test_charts import loss_spec
from tests.test_ext_commands import claim_and_finish, installed, tally  # noqa: F401  (tally: a fixture)
from tests.test_terminals import OPTIONS, core  # noqa: F401  (core: a fixture)
from tests.test_terminals import ask as question
from tests.test_typed_conversations import new_thread, ok
from tests.test_typed_permissions import ask as permission
from tests.test_server import make_token
from tests.test_typed_post_blocks import a_file

NEXT = "/v1/workspaces/ws_1"


def connect(data):
    return db.connect(data / "board.db")


def move(data, *posts, dry_run=False):
    """move_in on each post, as the switch runs it: what it moved (None: skipped)."""
    conn = connect(data)
    try:
        with db.transaction(conn):
            return [movein.move_in(conn, int(p.split("_")[1]), dry_run) for p in posts]
    finally:
        conn.close()


def before_the_switch(data, *posts) -> None:
    """Posts as core kept them before the switch: no block rows, and their display blocks in meta (blocks with
    blocks_version 2; an extension's answer's as version 1, its first chart as `chart` too; a chart post's `chart`)."""
    conn = connect(data)
    try:
        with db.transaction(conn):
            for post in posts:
                mid = int(post.split("_")[1])
                r = conn.execute("SELECT id, kind, body, meta FROM messages WHERE id = ?", (mid,)).fetchone()
                shown = blockrows.shown_today(conn, [r])[mid]
                meta = db.loads(r["meta"], {}) or {}
                chart = next((d["spec"] for d in shown if d.get("type") == "chart"), None)
                if meta.get("extension"):
                    meta |= {"blocks": shown, "blocks_version": 1, **({"chart": chart} if chart else {})}
                elif r["kind"] == "chart":
                    meta["chart"] = chart
                elif shown:
                    meta |= {"blocks": shown, "blocks_version": 2}
                conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), mid))
                conn.execute("DELETE FROM post_blocks WHERE message_id = ?", (mid,))
    finally:
        conn.close()


def displayed(data, post) -> set[str]:
    """Which of meta's display keys a post has."""
    conn = connect(data)
    try:
        meta = conn.execute("SELECT meta FROM messages WHERE id = ?", (int(post.split("_")[1]),)).fetchone()[0]
        return set(db.loads(meta, {}) or {}) & set(movein.DISPLAY)
    finally:
        conn.close()


def unnamed(blocks) -> list[dict]:
    """Blocks without their ids (a moved-in post's rows are new), as the API has them."""
    def strip(b):
        b = {k: v for k, v in b.items() if k != "id"}
        if "layout" in b and "stack" in b["layout"]:
            b["layout"] = {"stack": {**b["layout"]["stack"],
                                     "children": [strip(k) for k in b["layout"]["stack"].get("children", [])]}}
        return b
    return [strip(b) for b in blocks]


def made_then_moved(c, who, data, *posts) -> dict:
    """Each post's blocks now, then as it was before the switch, then moved in: what moved, by post, after checking
    the move gave back the same blocks, each a row, and dropped meta's display blocks."""
    now = {p: got(c, who, p) for p in posts}
    before_the_switch(data, *posts)
    return made_then_moved_again(c, who, data, now, *posts)


def made_then_moved_again(c, who, data, now: dict, *posts) -> dict:
    """made_then_moved's move and checks, for posts already put back as before the switch, `now` their blocks."""
    assert all(rows(data, p) == [] for p in posts)
    moved = dict(zip(posts, move(data, *posts)))
    assert move(data, *posts) == [None] * len(posts)          # a post that has rows is skipped
    for p in posts:
        after = got(c, who, p)
        assert unnamed(after["blocks"]) == unnamed(now[p]["blocks"]), p
        assert sorted(int(i.split("_")[1]) for i in ids(after)) == rows(data, p)   # each block a row, with its id
        assert displayed(data, p) == set()
    return moved


def rows(data, post) -> list[int]:
    conn = connect(data)
    try:
        return [r[0] for r in conn.execute("SELECT id FROM post_blocks WHERE message_id = ? ORDER BY id",
                                           (int(post.split("_")[1]),))]
    finally:
        conn.close()


def handles(data) -> dict[str, str]:
    """Every member's handle by its MemberId, as block_dict maps them back."""
    conn = connect(data)
    try:
        return {f"mem_{r['id']}": r["handle"] for r in conn.execute("SELECT id, handle FROM members")}
    finally:
        conn.close()


def ids(post) -> list[str]:
    out = []
    for b in post["blocks"]:
        out.append(b["id"])
        out.extend(k["id"] for k in b.get("layout", {}).get("stack", {}).get("children", []))
    return out


def as_today(data, post) -> list[dict]:
    """A /next post's blocks as today's block dicts."""
    who = handles(data)
    return [block_dict(json_format.ParseDict(b, blocks_pb2.Block()), who) for b in post["blocks"]]


def got(c, who, post) -> dict:
    return ok(c.get(f"{NEXT}/posts/{post}", headers=who))["post"]


def kept(data, post) -> dict:
    """A post as core keeps it: its words (body), what made it (kind) and its records (meta)."""
    conn = connect(data)
    try:
        r = conn.execute("SELECT body, kind, meta FROM messages WHERE id = ?", (int(post.split("_")[1]),)).fetchone()
        return {"text": r["body"], "kind": r["kind"], "meta": db.loads(r["meta"], {}) or {}}
    finally:
        conn.close()


def by_core(data, thr, handle, text, chart=None, **more) -> str:
    """A post core makes in a thread, as its own writers make one: board.post, or with `chart` board.chart_post."""
    conn = connect(data)
    try:
        root = int(thr.split("_")[1])
        channel = conn.execute("SELECT channel_id FROM messages WHERE id = ?", (root,)).fetchone()[0]
        who = conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]
        with db.transaction(conn):
            if chart is not None:
                return f"post_{board.chart_post(conn, channel, who, chart, text='Loss so far', thread_id=root)[0]}"
            return f"post_{board.post(conn, channel, who, text, thread_id=root, **more)}"
    finally:
        conn.close()


def typed_post(c, who, thr, *blocks) -> dict:
    """A post through the typed CreatePost: blocks as their JSON, a plain string as a text block."""
    blocks = [{"text": {"markdown": b}} if isinstance(b, str) else b for b in blocks]
    return ok(c.post(f"{NEXT}/posts", headers=who, json={"thread": {"id": thr}, "blocks": blocks}), 201)["post"]


def listed(c, who, thr) -> list[str]:
    return [p["id"] for p in ok(c.get(f"{NEXT}/posts", headers=who, params={"thread": thr}))["posts"]]


def display(asset: str) -> list[dict]:
    """A /v1 post's display blocks, one of each kind, and one its family can't hold (an image by its link)."""
    return [
        {"type": "heading", "id": "h", "text": "Release 52", "level": 2, "subtitle": "24 Oct"},
        {"type": "stack", "id": "s", "axis": "h", "children": [
            {"type": "stat", "id": "t", "label": "Tests", "value": "1584/0", "tone": "good"},
            {"type": "meter", "id": "m", "label": "5 hours", "value": 3.2, "max": 5, "note": "resets 14:00"},
            {"type": "ring", "id": "r", "value": 2, "of": 3, "fill": 0.5, "title": "Needs you"}]},
        {"type": "table", "id": "tab", "columns": ["Check", "Result"],
         "rows": [{"id": "r1", "cells": ["iOS", "pass"]}]},
        {"type": "list", "id": "l", "style": "cards", "items": [
            {"id": "i1", "title": "The render", "avatar": "scene", "badge": "new", "tone": "info"}]},
        {"type": "timeline", "id": "tl", "events": [
            {"id": "e1", "at": "2026-10-24T09:00:00Z", "who": "james", "markdown": "Shipped"}]},
        {"type": "code", "id": "c", "text": "print(1)", "language": "python", "path": "a.py", "lines": [1, 1]},
        {"type": "diff", "id": "d", "files": [{"path": "a.py", "status": "modified", "additions": 1,
                                               "patch": "@@ -0,0 +1 @@\n+print(1)"}]},
        {"type": "chart", "id": "ch", "spec": loss_spec()},
        {"type": "image", "id": "img", "file": asset, "alt": "The loft"},
        {"type": "image", "id": "web", "file": "https://example.com/loft.png", "alt": "On the web"},
        {"type": "empty", "id": "e", "title": "No failures", "note": "since Monday"},
        {"type": "text", "id": "w", "markdown": "And a note under it."},
    ]





def test_words_files_display_blocks_and_charts_move_in_unchanged(env):  # noqa: F811
    c, james, data = env["client"], env["james"], env["data"]
    thr = new_thread(c, james, "Moving in", "Hi")["id"]
    f, g = a_file(c, james, (200, 40, 40)), a_file(c, james, (40, 200, 40))
    fid, gid, gver = f["id"], g["id"], g["latest"]["id"]
    words = typed_post(c, james, thr, "Plain words for @scene, about MB-1.")["id"]
    both = typed_post(c, james, thr, "Two files", {"files": {"files": [                         # one pinned
        {"file": {"id": fid}}, {"file": {"id": gid}, "version": {"id": gver}}]}})["id"]
    alone = typed_post(c, james, thr, {"files": {"files": [{"file": {"id": fid}}]}})["id"]
    blocks = by_core(data, thr, "james", "Release 52 is live.", blocks=display("asset_" + fid.split("_")[1]))
    chart = by_core(data, thr, "scene", None, chart=loss_spec())   # kind chart, its chart a block row
    assert kept(data, chart)["kind"] == "chart"
    posts = [words, both, alone, blocks, chart]
    now = {p: got(c, james, p) for p in posts}

    # a dry run writes nothing; the move does, once, and gives back what a post made now has
    before_the_switch(data, *posts)
    assert displayed(data, blocks) == {"blocks", "blocks_version"} and displayed(data, chart) == {"chart"}
    assert [m.shape for m in move(data, *posts, dry_run=True)] == [
        "words", "words + files", "files", "words + display blocks", "words + chart"]
    assert all(rows(data, p) == [] for p in posts) and displayed(data, chart) == {"chart"}
    moved = made_then_moved_again(c, james, data, now, *posts)
    assert moved[blocks].kept_whole == [("blocks[9]", "image", "an image by its link")]
    assert [m.words_differ for m in moved.values()] == [False, False, False, True, False]   # its text block's words
    pinned = got(c, james, both)["blocks"][1]["files"]["files"]
    assert pinned == [{"file": {"id": fid}}, {"file": {"id": gid}, "version": {"id": gver}}]
    custom = got(c, james, blocks)["blocks"][10]["custom"]
    assert custom["type"] == "image" and custom["value"]["value"]["file"] == "https://example.com/loft.png"
    # what its words name is found in its text block, which the move kept
    activity = ok(c.get(f"{NEXT}/posts/{words}", headers=james))["activity"]
    assert {r["written"] for r in activity["refs"]} >= {"@scene"}
    assert all(r["block"] == {"id": got(c, james, words)["blocks"][0]["id"]} for r in activity["refs"])


def test_a_decision_and_a_secret_request_are_drawn_from_their_records(env):  # noqa: F811
    c, james, scene, data = env["client"], env["james"], env["scene"], env["data"]
    thr = new_thread(c, james, "Which way", "@scene pick a way")["id"]
    # a decision as core makes one: the post's words, its record in meta, its Ask a row (decisions.attach)
    decision = by_core(data, thr, "scene", "@james which way?")
    conn = connect(data)
    try:
        with db.transaction(conn):
            decisions.attach(conn, int(decision.split("_")[1]), ["Left", "Right"], 1)
            asked = secret_requests.request(conn, _member(data, "scene"), "GRAFANA_API_KEY", "to read the dashboards",
                                            int(thr.split("_")[1]))
            secret = f"post_{asked}"
    finally:
        conn.close()
    before = {p: kept(data, p) for p in (decision, secret)}
    moved = made_then_moved(c, james, data, decision, secret)
    assert [m.shape for m in moved.values()] == ["words + decision", "words + secret request"]

    post = got(c, james, decision)
    assert len(rows(data, decision)) == 2 and [b.get("text", {}).get("markdown") for b in post["blocks"]] == [
        before[decision]["text"], None]
    ask = post["blocks"][1]["ask"]
    scene_id, james_id = (f"mem_{n}" for n in (_member(data, "scene"), _member(data, "james")))
    assert ask == {"state": "STATE_OPEN", "asker": {"id": scene_id, "name": "scene"}, "decides": [{"id": james_id, "name": "james"}],
                   "choice": {"options": ["Left", "Right"], "pick": 1}}
    block = post["blocks"][1]["id"]
    conn = connect(data)
    row = conn.execute("SELECT body FROM post_blocks WHERE id = ?", (int(block.split("_")[1]),)).fetchone()
    assert row[0] == '{"ask":{"choice":{}}}'             # its row keeps which record it follows, not its state
    conn.close()
    # its state changes through its record, and the block follows it, keeping its id
    ok(c.post(f"{NEXT}/decisions/{decision}:answer", headers=james, json={"choice": 2}))
    after = got(c, james, decision)
    assert after["blocks"][1]["id"] == block and after["blocks"][1]["ask"]["state"] == "STATE_ANSWERED"
    answer = after["blocks"][1]["ask"]["answer"]
    assert answer["by"] == {"id": james_id, "name": "james"} and answer["choice"] == 2 and answer["post"]["id"].startswith("post_")
    assert answer["how"] == "HOW_ANSWER"
    linked = ok(c.get(f"{NEXT}/posts/{decision}", headers=james))["linked"]
    assert {m["id"] for m in linked["members"]} >= {scene_id, james_id}

    card = got(c, james, secret)["blocks"]
    assert card[0]["text"]["markdown"] == before[secret]["text"]
    assert card[1]["ask"] == {"state": "STATE_OPEN", "asker": {"id": scene_id, "name": "scene"},
                              "secret": {"name": "GRAFANA_API_KEY", "why": "to read the dashboards"}}

    # a drawn block is core's: moved, never made, changed or deleted
    url = f"{NEXT}/posts/{decision}"
    r = c.patch(f"{url}/blocks/{block}", headers=scene,
                json={"block": {"id": block, "ask": {"choice": {"options": ["Up", "Down"]}}}})
    assert r.status_code == 422 and "DecisionService" in r.text
    r = c.delete(f"{url}/blocks/{block}", headers=scene)
    assert r.status_code == 422 and "DecisionService" in r.text
    r = c.post(f"{url}/blocks", headers=scene, json={"block": {"ask": {"choice": {"options": ["A", "B"]}}}})
    assert r.status_code == 422 and "DecisionService" in r.text
    r = c.patch(url, headers=scene, json={"blocks": [after["blocks"][0]]})
    assert r.status_code == 422 and "stays" in r.text
    moved = ok(c.post(f"{url}/blocks/{block}:move", headers=scene, json={}))["post"]
    assert ids(moved) == [block, after["blocks"][0]["id"]]
    assert moved["blocks"][0] == after["blocks"][1]
    # sent back as it reads, or as its row keeps it, it stays
    words = {"id": after["blocks"][0]["id"], "text": {"markdown": "@james which way, now?"}}
    again = ok(c.patch(url, headers=scene, json={"blocks": [moved["blocks"][0], words]}))["post"]
    assert again["blocks"][0] == after["blocks"][1] and kept(data, decision)["text"] == "@james which way, now?"
    again = ok(c.patch(url, headers=scene, json={"blocks": [{"id": block, "ask": {"choice": {}}}, words]}))["post"]
    assert again["blocks"][0] == after["blocks"][1]
    now = kept(data, decision)["meta"]["decision"]
    assert now == before[decision]["meta"]["decision"] | {"status": "answered", "answer": now["answer"]}


def _member(data, handle) -> int:
    conn = connect(data)
    try:
        return conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]
    finally:
        conn.close()


def _machine(data, name) -> dict:
    """A machine as an answer names it: its id and its name (TYPES-19's machines table)."""
    conn = connect(data)
    try:
        return {"id": f"machine_{names.machine_number(conn, name, make=False)}", "name": name}
    finally:
        conn.close()


def test_an_extensions_answer_moves_in_as_its_families(tally):  # noqa: F811
    c, james, data = tally["client"], tally["iphone"], tally["data"]
    installed(tally)
    thr = new_thread(c, james, "Counts", "hi")["id"]
    answer = typed_post(c, james, thr, "/tally bump 3")["id"]   # the command's post, the extension's answer
    claim_and_finish(tally, "tally.bump", status="done", result={"text": "Counted 3.", "blocks": [
        {"type": "text", "markdown": "**3** counted"}, {"type": "chart", "spec": loss_spec()},
        {"type": "actions", "buttons": [{"title": "Again", "command": "tally.bump", "params": {"by": 1}}]}]})
    running = typed_post(c, james, thr, "/tally usage")["id"]
    plain = typed_post(c, james, thr, "/tally bump 1")["id"]
    claim_and_finish(tally, "tally.bump", status="done", result={"blocks": [{"type": "text", "markdown": "Just this"}]})
    before = {p: kept(data, p) for p in (answer, running, plain)}
    assert before[running]["meta"]["extension"]["status"] == "running" and before[plain]["text"] == "Just this"
    moved = made_then_moved(c, james, data, answer, running, plain)
    # (plain's answer was its words alone, so before the switch it's kept as those)
    assert [m.shape for m in moved.values()] == ["words + extension answer"] * 3
    assert moved[answer].kept_whole == [("blocks[2]", "actions", "an extension's buttons run its commands, which "
                                                                  "no family holds (Input's buttons are a panel's)")]
    # its words (what agents read) first where its text blocks don't say them, then each block as /v1 had it, then
    # how its command is going, drawn from its record
    shown = got(c, james, answer)["blocks"]
    today = as_today(data, {"blocks": shown[:-1]})
    assert [d["type"] for d in today] == ["text", "text", "chart", "actions"]
    assert today[:2] == [{"type": "text", "markdown": "Counted 3."}, {"type": "text", "markdown": "**3** counted"}]
    assert today[2]["spec"]["title"] == "Loss by step"
    assert today[3] == {"type": "actions", "buttons": [{"title": "Again", "command": "tally.bump", "params": {"by": 1}}]}
    assert [b.WhichOneof("family") for b in blockrows.as_blocks(shown)] == [
        "text", "text", "chart", "custom", "extension_answer"]
    assert shown[-1]["extensionAnswer"]["state"] == "STATE_DONE" and shown[-1]["extensionAnswer"]["name"] == "Tally"
    assert as_today(data, {"blocks": got(c, james, running)["blocks"][:-1]}) == [
        {"type": "text", "markdown": before[running]["text"]}]
    assert got(c, james, running)["blocks"][-1]["extensionAnswer"]["state"] == "STATE_RUNNING"
    assert as_today(data, {"blocks": got(c, james, plain)["blocks"][:-1]}) == [
        {"type": "text", "markdown": "Just this"}]
    # a tap runs it again: the answer follows its job, keeping its id
    ok(c.post(f"{NEXT}/posts/{answer}/actions/0:tap", headers=james))
    tapped = got(c, james, answer)["blocks"][-1]
    assert tapped["id"] == shown[-1]["id"] and tapped["extensionAnswer"]["state"] == "STATE_RUNNING"
    assert tapped["extensionAnswer"]["tapped"] == "Again" and tapped["extensionAnswer"]["tappedBy"] == {
        "id": f"mem_{_member(data, 'james')}", "name": "james"}


def test_question_permission_and_spawn_cards_are_their_drawn_block_alone(core):  # noqa: F811
    c, james, mac, data = core["c"], core["james"], core["mac"], core["data"]
    made = question(core, kind="question", text="Which bucket?", options=OPTIONS).json()
    asked = permission(core).json()["permission"]
    ok(c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [   # studio's node checks in
        {"session_id": "S1", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]}))
    spawn = typed_post(c, james, core["thread"], "/spawn thumbs claude studio")["id"]   # its card
    conn = connect(data)
    try:
        perm = "post_{}".format(conn.execute("SELECT message_id FROM permission_requests WHERE id = ?",
                                             (int(asked["id"].split("_")[1]),)).fetchone()[0])
    finally:
        conn.close()
    before = {p: kept(data, p) for p in (made["post"], perm, spawn)}
    assert before[spawn]["kind"] == "spawn" and before[spawn]["meta"]["spawn"]["status"] == "spawning"
    moved = made_then_moved(c, james, data, made["post"], perm, spawn)
    assert [m.shape for m in moved.values()] == ["question", "permission", "spawn"]
    scene = f"mem_{_member(data, 'scene')}"

    q = got(c, james, made["post"])
    assert len(q["blocks"]) == 1 and len(rows(data, made["post"])) == 1
    assert q["blocks"][0]["ask"] == {"state": "STATE_OPEN", "asker": {"id": scene, "name": "scene"}, "question": {
        "text": "Which bucket?", "options": OPTIONS, "id": made["id"], "kind": "KIND_QUESTION",
        "machine": _machine(data, "studio"), "pane": "w1:p2"}}
    p = got(c, james, perm)
    assert p["blocks"][0]["ask"] == {"state": "STATE_OPEN", "asker": {"id": scene, "name": "scene"}, "permission": {
        "rule": asked["rule"], "list": "permissions.allow", "machine": _machine(data, "studio"),
        "why": "the Mac's key stops asking", "id": asked["id"], "file": "~/.claude/settings.json"}}
    s = got(c, james, spawn)
    assert s["blocks"][0]["spawn"] == {"agent": {"id": f"mem_{_member(data, 'thumbs')}", "name": "thumbs"}, "client": "claude",
                                       "label": "Claude Code", "machine": _machine(data, "studio"),
                                       "folder": before[spawn]["meta"]["spawn"]["dir"], "state": "STATE_SPAWNING"}
    assert all(kept(data, x) == before[x] for x in before)       # kept as before: the words are the body

    # each follows its record, keeping its id
    ok(c.patch(f"/v1/node/questions/{made['id']}", headers=mac, json={"state": "gone"}))
    ok(c.post(f"{NEXT}/permissions/{asked['id']}:decline", headers=james))
    conn = connect(data)
    with db.transaction(conn):
        spawning.update_card(conn, int(spawn.split("_")[1]), status="ready", label="Claude Code")
    conn.close()
    for post, was, state in ((made["post"], q, "STATE_GONE"), (perm, p, "STATE_DECLINED"), (spawn, s, "STATE_READY")):
        now = got(c, james, post)
        family = "spawn" if post == spawn else "ask"
        assert now["blocks"][0]["id"] == was["blocks"][0]["id"] and now["blocks"][0][family]["state"] == state
    assert got(c, james, perm)["blocks"][0]["ask"]["answer"] == {"by": {"id": f"mem_{_member(data, 'james')}", "name": "james"}}
    assert kept(data, spawn)["text"].startswith("✅ **thumbs** is ready")         # its words follow its card
    # a card's post with no words of its own keeps its card's words as its body through a change
    block = got(c, james, made["post"])["blocks"][0]["id"]
    ok(c.post(f"{NEXT}/posts/{made['post']}/blocks/{block}:move", headers=core["scene"], json={}))
    assert kept(data, made["post"])["text"] == before[made["post"]]["text"]
    r = c.post(f"{NEXT}/posts/{made['post']}/blocks", headers=core["scene"], json={"block": {"spawn": {}}})
    assert r.status_code == 422 and "core's" in r.text


def test_move_all_counts_then_moves_every_post_in_batches(env):  # noqa: F811
    c, james, scene, data = env["client"], env["james"], env["scene"], env["data"]
    thr = new_thread(c, james, "All", "First")["id"]
    web = {"type": "image", "id": "web", "file": "https://x.dev/a.png"}
    typed_post(c, james, thr, "Second")
    third = by_core(data, thr, "james", "Third", blocks=[web])
    gone = typed_post(c, james, thr, "Gone")["id"]
    ok(c.delete(f"{NEXT}/posts/{gone}", headers=james))
    made = typed_post(c, scene, thr, "Made here")["id"]
    conn = connect(data)
    try:
        old = [f"post_{r[0]}" for r in conn.execute("SELECT id FROM messages WHERE deleted = 0 AND id <> ?",
                                                     (int(made.split("_")[1]),))]
        total = conn.execute("SELECT COUNT(*) FROM messages").fetchone()[0]
    finally:
        conn.close()
    before_the_switch(data, *old)            # every post but one made through /next, as core kept them before
    conn = connect(data)
    try:
        dry = movein.move_all(conn, batch=2)
        assert conn.execute("SELECT COUNT(*) FROM post_blocks WHERE message_id <> ?",
                            (int(made.split("_")[1]),)).fetchone()[0] == 0     # a dry run writes nothing
        assert dry["posts"] == total and dry["skipped"] == {"deleted": 1, "has rows": 1} and dry["failed"] == []
        assert dry["moved"] == total - 2 and dry["shapes"]["words + display blocks"] == 1
        assert dry["kept_whole"] == [{"post": f"post_{_last_with(conn, 'Third')}", "where": "blocks[0]",
                                      "type": "image", "why": "an image by its link"}]
        assert dry["families"]["custom"] == 1 and dry["meta_dropped"] == 1
        assert sum(dry["kinds"].values()) == dry["moved"]
        done = movein.move_all(conn, dry_run=False, batch=2)
        assert {k: v for k, v in done.items()} == dry
        again = movein.move_all(conn, dry_run=False, batch=2)
        assert again["moved"] == again["meta_dropped"] == 0
        assert again["skipped"] == {"deleted": 1, "has rows": total - 1}
    finally:
        conn.close()
    assert as_today(data, got(c, james, third)) == [{"type": "text", "markdown": "Third"}, web]
    assert displayed(data, third) == set()


def _last_with(conn, body) -> int:
    return conn.execute("SELECT MAX(id) FROM messages WHERE body = ?", (body,)).fetchone()[0]


def test_a_spawn_waiting_on_setup_and_a_tool_asking_to_run():
    """What the apps need to draw and answer a card, from /v1's record: a spawn's client as it reads and whether it
    waits on its setup; a pane's question, its kind, machine and pane."""
    from messageboard.server.v1.models import QuestionOut, SpawnOut

    s = blockrows.spawn_pb(SpawnOut(handle="thumbs", type="codex", label="Codex CLI", machine="studio", status="setup",
                                    note="Waiting for @james to approve its setup: node 22"), {"thumbs": 9})
    assert (s.state, s.label, s.agent.id, s.note) == (blocks_pb2.Spawn.STATE_SETUP, "Codex CLI", "mem_9",
                                                        "Waiting for @james to approve its setup: node 22")
    q = blockrows.question_ask(QuestionOut(id="q_4", text="Run rm?", kind="permission", options=OPTIONS,
                                           state="answered", answered_by="james", answer="3",
                                           answered_at="2026-10-24T09:00:00Z", machine="studio", pane="w1:p2"),
                               blocks_pb2.Ask().asker, {"james": 2})
    assert q.question.kind == blocks_pb2.Ask.Question.KIND_PERMISSION and q.question.id == "q_4"
    assert (q.answer.choice, q.answer.text, q.answer.by.id) == (3, "No", "mem_2")


def test_the_move_in_runs_with_core_stopped_and_can_run_again(tmp_path, monkeypatch, capsys):
    """The deploy step (python -m messageboard.typed.movein): refused while core is up, as its change feed's LISTEN
    says it is; with core stopped, a dry run that counts and writes nothing, the move, and a rerun that moves none."""
    monkeypatch.setenv("MB_STORAGE", "local")
    url = db.postgres_url(tmp_path / "board.db")
    table = {"type": "table", "id": "t", "columns": ["a"], "rows": [{"id": "r", "cells": ["1"]}]}
    with TestClient(create_app(tmp_path)) as c:
        james = make_token(tmp_path, "james", "member", "human")
        thr = new_thread(c, james, "Old", "Old words")["id"]
        typed_post(c, james, thr, "Counts", json_format.MessageToDict(block_pb(table)))
        assert movein.main(["--db", url, "--dry-run"]) == 1
        assert "core is up (it's listening to the change feed" in capsys.readouterr().err
    conn = connect(tmp_path)
    try:
        old = [f"post_{r[0]}" for r in conn.execute("SELECT id FROM messages WHERE deleted = 0 ORDER BY id")]
        for _ in range(50):                  # core's feed connection closes as it stops
            if not movein.listening(conn):
                break
            time.sleep(0.1)
        assert movein.listening(conn) == []
    finally:
        conn.close()
    before_the_switch(tmp_path, *old)
    n = len(old)
    assert movein.main(["--db", url, "--dry-run"]) == 0
    out = capsys.readouterr().out
    assert out.startswith(f"Would move {n} of {n} posts; 0 failed; 1 posts' meta display blocks to drop."), out
    assert all(rows(tmp_path, p) == [] for p in old) and displayed(tmp_path, old[-1]) == {"blocks", "blocks_version"}
    report = tmp_path / "report.json"
    assert movein.main(["--db", url, "--json", str(report)]) == 0
    assert capsys.readouterr().out.startswith(f"Moved {n} of {n} posts; 0 failed; 1 posts' meta display blocks dropped.")
    assert '"meta_dropped": 1' in report.read_text()
    assert all(rows(tmp_path, p) for p in old) and displayed(tmp_path, old[-1]) == set()
    assert movein.main(["--db", url]) == 0
    out = capsys.readouterr().out
    assert out.startswith(f"Moved 0 of {n} posts; 0 failed; 0 posts' meta display blocks dropped.") and \
        f"skipped, has rows: {n}" in out


def test_a_database_from_before_the_switch_gets_its_schema_first(tmp_path, monkeypatch, capsys):
    """Production before the switch has no post_blocks: the move brings it to this version's schema first, as core's
    start does, and then moves every post; a dry run, which writes nothing, says it can't."""
    monkeypatch.setenv("MB_STORAGE", "local")
    url = db.postgres_url(tmp_path / "board.db")
    table = {"type": "table", "id": "t", "columns": ["a"], "rows": [{"id": "r", "cells": ["1"]}]}
    with TestClient(create_app(tmp_path)) as c:
        james = make_token(tmp_path, "james", "member", "human")
        thr = new_thread(c, james, "Old", "Old words")["id"]
        typed_post(c, james, thr, "Counts", json_format.MessageToDict(block_pb(table)))
    conn = connect(tmp_path)
    try:
        old = [f"post_{r[0]}" for r in conn.execute("SELECT id FROM messages WHERE deleted = 0 ORDER BY id")]
        for _ in range(50):                  # core's feed connection closes as it stops
            if not movein.listening(conn):
                break
            time.sleep(0.1)
    finally:
        conn.close()
    before_the_switch(tmp_path, *old)
    conn = connect(tmp_path)
    try:
        conn.execute("DROP TABLE post_blocks CASCADE")
    finally:
        conn.close()
    assert movein.main(["--db", url, "--dry-run"]) == 1
    assert "from before the switch (it has no post_blocks)" in capsys.readouterr().err
    assert movein.main(["--db", url]) == 0
    n = len(old)
    assert capsys.readouterr().out.startswith(f"Moved {n} of {n} posts; 0 failed; 1 posts' meta display blocks dropped.")
    assert all(rows(tmp_path, p) for p in old) and displayed(tmp_path, old[-1]) == set()
