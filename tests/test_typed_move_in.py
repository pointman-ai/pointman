"""Every /v1 post moves into block rows at the switch (TYPES-13, docs/dev/types.md; blockrows.move_in, move_all): a post
of each kind made through /v1, moved in and read back through /next, keeps its words, files and blocks, and block_dict
of each block is what /v1 had. A decision, question, permission request, secret request or /spawn card is drawn from
its record when read, its id its row's through a change of state; it's core's, so a change may move it, never make,
change or delete one (shipwright, 5918 [19928])."""

from google.protobuf import json_format

from messageboard.server import board, db, decisions, spawning
from messageboard.typed import blockrows
from messageboard.typed.blocks import block_dict
from pointman.v1 import blocks_pb2
from tests.test_board import call, channel_id, env  # noqa: F401  (env: a fixture)
from tests.test_charts import loss_spec
from tests.test_ext_commands import claim_and_finish, installed, tally  # noqa: F401  (tally: a fixture)
from tests.test_ext_commands import thread as tally_thread
from tests.test_terminals import OPTIONS, core  # noqa: F401  (core: a fixture)
from tests.test_terminals import ask as question
from tests.test_typed_conversations import ok
from tests.test_typed_permissions import ask as permission
from tests.test_v1 import png, upload

NEXT = "/next/v1/workspaces/ws_1"
V1 = "/v1/workspaces/ws_1"


def connect(data):
    return db.connect(data / "board.db")


def move(data, *posts, dry_run=False):
    """move_in on each post, as the switch runs it: what it moved (None: skipped)."""
    conn = connect(data)
    try:
        with db.transaction(conn):
            return [blockrows.move_in(conn, int(p.split("_")[1]), dry_run) for p in posts]
    finally:
        conn.close()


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
        out.append(b["id"]["value"])
        out.extend(k["id"]["value"] for k in b.get("layout", {}).get("stack", {}).get("children", []))
    return out


def as_today(data, post) -> list[dict]:
    """A /next post's blocks as today's block dicts."""
    who = handles(data)
    return [block_dict(json_format.ParseDict(b, blocks_pb2.Block()), who) for b in post["blocks"]]


def got(c, who, post) -> dict:
    return ok(c.get(f"{NEXT}/posts/{post}", headers=who))["post"]


def v1(c, who, post) -> dict:
    return ok(c.get(f"{V1}/posts/{post}", headers=who))["post"]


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


def a_file(c, who, color) -> dict:
    up = upload(c, who, png(color))
    return ok(c.post(f"{V1}/files", headers=who, json={
        "name": "loft.png", "renditions": [{"sha256": up["sha256"], "name": "loft.png"}]}), 201)


def test_words_files_display_blocks_and_charts_move_in_unchanged(env):  # noqa: F811
    c, james, data = env["client"], env["james"], env["data"]
    general = channel_id(c, james, "general")
    thr = ok(c.post(f"{V1}/channels/ch_{general}/threads", headers=james, json={"title": "Moving in", "text": "Hi"}),
             201)["id"]
    f, g = a_file(c, james, (200, 40, 40)), a_file(c, james, (40, 200, 40))

    def post(body, who=james):
        return ok(c.post(f"{V1}/threads/{thr}/posts", headers=who, json=body), 201)["id"]

    words = post({"text": "Plain words for @scene, about MB-1."})
    both = post({"text": "Two files", "files": [f["id"], g["id"]]})
    conn = connect(data)   # one of them pinned to its version, as a shared file's is
    conn.execute("UPDATE message_attachments SET version_id = ? WHERE message_id = ? AND position = 1",
                 (int(g["latest"]["id"].split("_")[1]), int(both.split("_")[1])))
    conn.close()
    alone = post({"files": [f["id"]]})
    blocks = post({"text": "Release 52 is live.", "blocks": display("asset_" + f["id"].split("_")[1])})
    conn = connect(data)   # a chart post as core made one before the switch: kind chart, its spec in meta
    with db.transaction(conn):
        board.post_chart(conn, general, _member(data, "scene"), loss_spec(), text="Loss so far",
                         thread_id=int(thr.split("_")[1]))
    conn.close()
    chart = ok(c.get(f"{V1}/threads/{thr}/posts", headers=james))["items"][-1]["id"]
    posts = [words, both, alone, blocks, chart]
    before = {p: v1(c, james, p) for p in posts}
    assert before[chart]["kind"] == "chart"

    # a dry run writes nothing; the move does, once
    assert [m.shape for m in move(data, *posts, dry_run=True)] == [
        "words", "words + files", "files", "words + display blocks", "words + chart"]
    assert all(rows(data, p) == [] for p in posts)
    moved = dict(zip(posts, move(data, *posts)))
    assert move(data, *posts) == [None] * len(posts)          # a post that has rows is skipped
    assert moved[blocks].kept_whole == [("blocks[9]", "image", "an image by its link")]
    assert [m.words_differ for m in moved.values()] == [False, False, False, True, False]   # its text block's words

    for p in posts:
        old, new = before[p], got(c, james, p)
        assert sorted(int(i.split("_")[1]) for i in ids(new)) == rows(data, p)   # each block a row, with its id
        assert got(c, james, p) == new                                          # the same on every read
        assert v1(c, james, p) == old                                           # /v1 reads it as before
        shown, files = ((new["blocks"][:-1], [new["blocks"][-1]["files"]["files"]]) if old["files"] else
                        (new["blocks"], []))
        today = as_today(data, {"blocks": shown})
        # its words first, then its blocks, then its files
        if old["text"]:
            assert today[0] == {"type": "text", "markdown": old["text"]}
            today = today[1:]
        if old["kind"] == "chart":
            assert today == [{"type": "chart", "spec": old["chart"]}]
        else:
            assert today == (old["blocks"] or [])
        assert files == ([[{"file": {"value": x["id"]}, **({"version": {"value": x["version"]}} if p == both and
                                                             x["id"] == g["id"] else {})} for x in old["files"]]]
                         if old["files"] else [])
    assert [x["version"] for x in before[both]["files"]][1] == g["latest"]["id"]
    custom = got(c, james, blocks)["blocks"][10]["custom"]
    assert custom["type"] == "image" and custom["value"]["value"]["file"] == "https://example.com/loft.png"
    # what its words name is found in its text block, which the move kept
    activity = ok(c.get(f"{NEXT}/posts/{words}", headers=james))["activity"]
    assert {r["written"] for r in activity["refs"]} >= {"@scene"}
    assert all(r["block"] == got(c, james, words)["blocks"][0]["id"] for r in activity["refs"])


def test_a_decision_and_a_secret_request_are_drawn_from_their_records(env):  # noqa: F811
    c, james, scene, data = env["client"], env["james"], env["scene"], env["data"]
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Which way", "body": "@scene pick a way"}, headers=james).json()["id"]
    # a decision as core kept one before the switch: the post's words, its record in meta (no rows)
    asked = ok(c.post(f"{V1}/threads/thr_{root}/posts", headers=scene, json={"text": "@james which way?"}), 201)["id"]
    conn = connect(data)
    with db.transaction(conn):
        decisions.attach(conn, int(asked.split("_")[1]), ["Left", "Right"], 1)
    conn.close()
    text, err = call(c, scene, "ask_secret", secret="GRAFANA_API_KEY", why="to read the dashboards", thread=root)
    assert not err, text
    decision, secret = (p["id"] for p in ok(c.get(f"{V1}/threads/thr_{root}/posts", headers=james))["items"][-2:])
    before = {p: v1(c, james, p) for p in (decision, secret)}
    assert [m.shape for m in move(data, decision, secret)] == ["words + decision", "words + secret request"]

    post = got(c, james, decision)
    assert len(rows(data, decision)) == 2 and [b.get("text", {}).get("markdown") for b in post["blocks"]] == [
        before[decision]["text"], None]
    ask = post["blocks"][1]["ask"]
    scene_id, james_id = (f"mem_{n}" for n in (_member(data, "scene"), _member(data, "james")))
    assert ask == {"state": "STATE_OPEN", "asker": {"value": scene_id}, "decides": [{"value": james_id}],
                   "choice": {"options": ["Left", "Right"], "pick": 1}}
    block = post["blocks"][1]["id"]
    conn = connect(data)
    row = conn.execute("SELECT body FROM post_blocks WHERE id = ?", (int(block["value"].split("_")[1]),)).fetchone()
    assert row[0] == '{"ask":{"choice":{}}}'             # its row keeps which record it follows, not its state
    conn.close()
    # its state changes through its record, and the block follows it, keeping its id
    ok(c.post(f"{V1}/posts/{decision}/answer", headers=james, json={"choice": 2}))
    after = got(c, james, decision)
    assert after["blocks"][1]["id"] == block and after["blocks"][1]["ask"]["state"] == "STATE_ANSWERED"
    answer = after["blocks"][1]["ask"]["answer"]
    assert answer["by"] == {"value": james_id} and answer["choice"] == 2 and answer["post"]["value"].startswith("post_")
    assert answer["how"] == "HOW_ANSWER"
    linked = ok(c.get(f"{NEXT}/posts/{decision}", headers=james))["linked"]
    assert {m["id"]["value"] for m in linked["members"]} >= {scene_id, james_id}

    card = got(c, james, secret)["blocks"]
    assert card[0]["text"]["markdown"] == before[secret]["text"]
    assert card[1]["ask"] == {"state": "STATE_OPEN", "asker": {"value": scene_id},
                              "secret": {"name": "GRAFANA_API_KEY", "why": "to read the dashboards"}}

    # a drawn block is core's: moved, never made, changed or deleted
    url = f"{NEXT}/posts/{decision}"
    r = c.patch(f"{url}/blocks/{block['value']}", headers=scene,
                json={"block": {"id": block, "ask": {"choice": {"options": ["Up", "Down"]}}}})
    assert r.status_code == 422 and "DecisionService" in r.text
    r = c.delete(f"{url}/blocks/{block['value']}", headers=scene)
    assert r.status_code == 422 and "DecisionService" in r.text
    r = c.post(f"{url}/blocks", headers=scene, json={"block": {"ask": {"choice": {"options": ["A", "B"]}}}})
    assert r.status_code == 422 and "DecisionService" in r.text
    r = c.patch(url, headers=scene, json={"blocks": [after["blocks"][0]]})
    assert r.status_code == 422 and "stays" in r.text
    moved = ok(c.post(f"{url}/blocks/{block['value']}:move", headers=scene, json={}))["post"]
    assert ids(moved) == [block["value"], after["blocks"][0]["id"]["value"]]
    assert moved["blocks"][0] == after["blocks"][1]
    # sent back as it reads, or as its row keeps it, it stays
    words = {"id": after["blocks"][0]["id"], "text": {"markdown": "@james which way, now?"}}
    again = ok(c.patch(url, headers=scene, json={"blocks": [moved["blocks"][0], words]}))["post"]
    assert again["blocks"][0] == after["blocks"][1] and v1(c, james, decision)["text"] == "@james which way, now?"
    again = ok(c.patch(url, headers=scene, json={"blocks": [{"id": block, "ask": {"choice": {}}}, words]}))["post"]
    assert again["blocks"][0] == after["blocks"][1]
    assert v1(c, james, decision)["decision"] == before[decision]["decision"] | {
        "status": "answered", "answer": v1(c, james, decision)["decision"]["answer"]}


def _member(data, handle) -> int:
    conn = connect(data)
    try:
        return conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]
    finally:
        conn.close()


def test_an_extensions_answer_moves_in_as_its_families(tally):  # noqa: F811
    c, james, data = tally["client"], tally["iphone"], tally["data"]
    installed(tally)
    thr = tally_thread(tally)
    answer = c.post(f"{V1}/threads/{thr}/posts", json={"text": "/tally bump 3"}, headers=james).json()["id"]
    claim_and_finish(tally, "tally.bump", status="done", result={"text": "Counted 3.", "blocks": [
        {"type": "text", "markdown": "**3** counted"}, {"type": "chart", "spec": loss_spec()},
        {"type": "actions", "buttons": [{"title": "Again", "command": "tally.bump", "params": {"by": 1}}]}]})
    running = c.post(f"{V1}/threads/{thr}/posts", json={"text": "/tally usage"}, headers=james).json()["id"]
    plain = c.post(f"{V1}/threads/{thr}/posts", json={"text": "/tally bump 1"}, headers=james).json()["id"]
    claim_and_finish(tally, "tally.bump", status="done", result={"blocks": [{"type": "text", "markdown": "Just this"}]})
    before = {p: v1(c, james, p) for p in (answer, running, plain)}
    assert before[running]["extension"]["status"] == "running" and before[plain]["text"] == "Just this"
    moved = dict(zip((answer, running, plain), move(data, answer, running, plain)))
    assert [m.shape for m in moved.values()] == ["words + extension answer", "words + extension answer",
                                                 "extension answer"]
    assert moved[answer].kept_whole == [("blocks[2]", "actions", "an extension's buttons run its commands, which "
                                                                  "no family holds (Input's buttons are a panel's)")]
    # its words (what agents read) first where its text blocks don't say them, then each block as /v1 had it, then
    # how its command is going, drawn from its record
    shown = got(c, james, answer)["blocks"]
    assert as_today(data, {"blocks": shown[:-1]}) == [{"type": "text", "markdown": "Counted 3."},
                                                      *before[answer]["blocks"]]
    assert [b.WhichOneof("family") for b in blockrows.as_blocks(shown)] == [
        "text", "text", "chart", "custom", "extension_answer"]
    assert shown[-1]["extensionAnswer"]["state"] == "STATE_DONE" and shown[-1]["extensionAnswer"]["name"] == "Tally"
    assert as_today(data, {"blocks": got(c, james, running)["blocks"][:-1]}) == [
        {"type": "text", "markdown": before[running]["text"]}]
    assert got(c, james, running)["blocks"][-1]["extensionAnswer"]["state"] == "STATE_RUNNING"
    assert as_today(data, {"blocks": got(c, james, plain)["blocks"][:-1]}) == before[plain]["blocks"]   # its words
    # a tap runs it again: the answer follows its job, keeping its id
    ok(c.post(f"{V1}/posts/{answer}/actions/0", headers=james))
    tapped = got(c, james, answer)["blocks"][-1]
    assert tapped["id"] == shown[-1]["id"] and tapped["extensionAnswer"]["state"] == "STATE_RUNNING"
    assert tapped["extensionAnswer"]["tapped"] == "Again" and tapped["extensionAnswer"]["tappedBy"] == {
        "value": f"mem_{_member(data, 'james')}"}


def test_question_permission_and_spawn_cards_are_their_drawn_block_alone(core):  # noqa: F811
    c, james, mac, data = core["c"], core["james"], core["mac"], core["data"]
    made = question(core, kind="question", text="Which bucket?", options=OPTIONS).json()
    asked = permission(core).json()["permission"]
    ok(c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [   # studio's node checks in
        {"session_id": "S1", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]}))
    spawned = c.post(f"{V1}/threads/{core['thread']}/posts", headers=james,
                     json={"text": "/spawn thumbs claude studio"})
    assert spawned.status_code == 201, spawned.text
    spawn = spawned.json()["id"]
    perm = next(p["id"] for p in ok(c.get(f"{V1}/threads/{core['thread']}/posts", headers=james))["items"]
                if p["permission"] and p["permission"]["id"] == asked["id"]["value"])
    before = {p: v1(c, james, p) for p in (made["post"], perm, spawn)}
    assert before[spawn]["kind"] == "spawn" and before[spawn]["spawn"]["status"] == "spawning"
    assert [m.shape for m in move(data, made["post"], perm, spawn)] == ["question", "permission", "spawn"]
    scene = f"mem_{_member(data, 'scene')}"

    q = got(c, james, made["post"])
    assert len(q["blocks"]) == 1 and len(rows(data, made["post"])) == 1
    assert q["blocks"][0]["ask"] == {"state": "STATE_OPEN", "asker": {"value": scene}, "question": {
        "text": "Which bucket?", "options": OPTIONS, "id": {"value": made["id"]}, "kind": "KIND_QUESTION",
        "machine": {"value": "studio"}, "pane": "w1:p2"}}
    p = got(c, james, perm)
    assert p["blocks"][0]["ask"] == {"state": "STATE_OPEN", "asker": {"value": scene}, "permission": {
        "rule": asked["rule"], "list": "permissions.allow", "machine": {"value": "studio"},
        "why": "the Mac's key stops asking", "id": asked["id"], "file": "~/.claude/settings.json"}}
    s = got(c, james, spawn)
    assert s["blocks"][0]["spawn"] == {"agent": {"value": f"mem_{_member(data, 'thumbs')}"}, "client": "claude",
                                       "label": "Claude Code", "machine": {"value": "studio"},
                                       "folder": before[spawn]["spawn"]["dir"], "state": "STATE_SPAWNING"}
    assert all(v1(c, james, x) == before[x] for x in before)     # /v1 reads them as before: the words are the body

    # each follows its record, keeping its id
    ok(c.patch(f"/v1/node/questions/{made['id']}", headers=mac, json={"state": "gone"}))
    ok(c.post(f"{NEXT}/permissions/{asked['id']['value']}:decline", headers=james))
    conn = connect(data)
    with db.transaction(conn):
        spawning.update_card(conn, int(spawn.split("_")[1]), status="ready", label="Claude Code")
    conn.close()
    for post, was, state in ((made["post"], q, "STATE_GONE"), (perm, p, "STATE_DECLINED"), (spawn, s, "STATE_READY")):
        now = got(c, james, post)
        family = "spawn" if post == spawn else "ask"
        assert now["blocks"][0]["id"] == was["blocks"][0]["id"] and now["blocks"][0][family]["state"] == state
    assert got(c, james, perm)["blocks"][0]["ask"]["answer"] == {"by": {"value": f"mem_{_member(data, 'james')}"}}
    assert v1(c, james, spawn)["text"].startswith("✅ **thumbs** is ready")      # its words follow its card
    # a card's post with no words of its own keeps its card's words as its body through a change
    block = got(c, james, made["post"])["blocks"][0]["id"]["value"]
    ok(c.post(f"{NEXT}/posts/{made['post']}/blocks/{block}:move", headers=core["scene"], json={}))
    assert v1(c, james, made["post"])["text"] == before[made["post"]]["text"]
    r = c.post(f"{NEXT}/posts/{made['post']}/blocks", headers=core["scene"], json={"block": {"spawn": {}}})
    assert r.status_code == 422 and "core's" in r.text


def test_move_all_counts_then_moves_every_post_in_batches(env):  # noqa: F811
    c, james, scene, data = env["client"], env["james"], env["scene"], env["data"]
    general = channel_id(c, james, "general")
    thr = ok(c.post(f"{V1}/channels/ch_{general}/threads", headers=james, json={"title": "All", "text": "First"}),
             201)["id"]
    web = {"type": "image", "id": "web", "file": "https://x.dev/a.png"}
    for body in ({"text": "Second"}, {"text": "Third", "blocks": [web]}):
        ok(c.post(f"{V1}/threads/{thr}/posts", headers=james, json=body), 201)
    gone = ok(c.post(f"{V1}/threads/{thr}/posts", headers=james, json={"text": "Gone"}), 201)["id"]
    assert c.delete(f"{V1}/posts/{gone}", headers=james).status_code == 204
    made = ok(c.post(f"{NEXT}/posts", headers=scene, json={"thread": {"value": thr}, "blocks": [
        {"text": {"markdown": "Made here"}}]}), 201)["post"]["id"]["value"]
    conn = connect(data)
    try:
        total = conn.execute("SELECT COUNT(*) FROM messages").fetchone()[0]
        dry = blockrows.move_all(conn, batch=2)
        assert conn.execute("SELECT COUNT(*) FROM post_blocks WHERE message_id <> ?",
                            (int(made.split("_")[1]),)).fetchone()[0] == 0     # a dry run writes nothing
        assert dry["posts"] == total and dry["skipped"] == {"deleted": 1, "has rows": 1} and dry["failed"] == []
        assert dry["moved"] == total - 2 and dry["shapes"]["words + display blocks"] == 1
        assert dry["kept_whole"] == [{"post": f"post_{_last_with(conn, 'Third')}", "where": "blocks[0]",
                                      "type": "image", "why": "an image by its link"}]
        assert dry["families"]["custom"] == 1 and dry["kinds"]["message"] == dry["moved"] - dry["kinds"]["spawn"] \
            - sum(n for k, n in dry["kinds"].items() if k not in ("message", "spawn"))
        done = blockrows.move_all(conn, dry_run=False, batch=2)
        assert {k: v for k, v in done.items()} == dry
        again = blockrows.move_all(conn, dry_run=False, batch=2)
        assert again["moved"] == 0 and again["skipped"] == {"deleted": 1, "has rows": total - 1}
    finally:
        conn.close()
    third = ok(c.get(f"{V1}/threads/{thr}/posts", headers=james))["items"][2]
    assert as_today(data, got(c, james, third["id"])) == [{"type": "text", "markdown": "Third"}, *third["blocks"]]


def _last_with(conn, body) -> int:
    return conn.execute("SELECT MAX(id) FROM messages WHERE body = ?", (body,)).fetchone()[0]


def test_a_spawn_waiting_on_setup_and_a_tool_asking_to_run():
    """What the apps need to draw and answer a card, from /v1's record: a spawn's client as it reads and whether it
    waits on its setup; a pane's question, its kind, machine and pane."""
    from messageboard.server.v1.models import QuestionOut, SpawnOut

    s = blockrows.spawn_pb(SpawnOut(handle="thumbs", type="codex", label="Codex CLI", machine="studio", status="setup",
                                    note="Waiting for @james to approve its setup: node 22"), {"thumbs": 9})
    assert (s.state, s.label, s.agent.value, s.note) == (blocks_pb2.Spawn.STATE_SETUP, "Codex CLI", "mem_9",
                                                        "Waiting for @james to approve its setup: node 22")
    q = blockrows.question_ask(QuestionOut(id="q_4", text="Run rm?", kind="permission", options=OPTIONS,
                                           state="answered", answered_by="james", answer="3",
                                           answered_at="2026-10-24T09:00:00Z", machine="studio", pane="w1:p2"),
                               blocks_pb2.Ask().asker, {"james": 2})
    assert q.question.kind == blocks_pb2.Ask.Question.KIND_PERMISSION and q.question.id.value == "q_4"
    assert (q.answer.choice, q.answer.text, q.answer.by.value) == (3, "No", "mem_2")
