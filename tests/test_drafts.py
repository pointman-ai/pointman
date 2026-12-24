"""Posts agents are writing, relayed as they grow (MB-1206, docs/dev/stream.md "Drafts"): what core takes from a node,
who gets it, and the swap for the post by id."""

import json
import threading
import time

import pytest

from messageboard.server import drafts
from tests.test_stream import HELLO, connect
from tests.test_traces import bind, core, made, run, sql  # noqa: F401  (core: a fixture)
from tests.test_video_panes import APP

NODE = {**HELLO, "kinds": []}


def words(rid, *parts, call="toolu_1", **where):
    return {"t": "draft", "run": rid, "call": call, "op": "words",
            "parts": [p if isinstance(p, dict) else {"text": p} for p in parts], **where}


def end(rid, call="toolu_1"):
    return {"t": "draft", "run": rid, "call": call, "op": "end"}


def settle(ws, n=[100]) -> list[dict]:  # noqa: B006
    """A call's reply, and what came before it."""
    n[0] += 1
    ws.send_json({"t": "call", "id": n[0], "method": "GET", "path": "/v1/me", "query": {}, "headers": {}, "body": None})
    got = []
    while (m := ws.receive_json())["t"] != "reply" or m["id"] != n[0]:
        got.append(m)
    return got


def quiet(ws, seconds=0.4) -> list[dict]:
    """The draft frames that come within a while: long enough for a frame core takes to have gone through."""
    time.sleep(seconds)
    return [m for m in settle(ws) if m["t"] == "draft"]


def draft(ws) -> dict:
    while (m := ws.receive_json())["t"] != "draft":
        pass
    return m


def hold(ws, channels=(), threads=()):
    ws.send_json({"t": "drafts_held", "channels": [f"ch_{c}" for c in channels], "threads": [f"post_{t}" for t in threads]})


def held(ws, **places):
    """What it shows, taken by core before anything after it (nothing is being written there yet)."""
    hold(ws, **places)
    settle(ws)


def post(ws, core, text, call="toolu_1", **where):
    """create_post through the node, as Claude Code calls it: its tool-use id in _meta."""
    ws.send_json({"t": "call", "id": 7, "method": "POST", "path": "/mcp",
                  "headers": {"authorization": core["scene"]["Authorization"], "accept": "application/json, text/event-stream"},
                  "body": {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                           "params": {"name": "create_post", "arguments": {"blocks": [text], "request_id": call, **where},
                                      "_meta": {"claudecode/toolUseId": call}}}})
    while (m := ws.receive_json())["t"] != "reply":
        pass
    return m["body"]["result"]


def reply_to(core, post_id) -> int:
    r = core["c"].post("/v1/workspaces/ws_1/posts", headers=core["james"],
                       json={"inThread": {"id": f"post_{post_id}"}, "blocks": [{"text": {"markdown": "and?"}}]})
    assert r.status_code == 201, r.text
    return int(r.json()["post"]["id"].removeprefix("post_"))


def test_a_draft_goes_to_who_shows_its_thread_and_is_saved_nowhere(core):
    rid, a, root = run(core, status="running"), core["a"], core["a_post"]
    reply = reply_to(core, root)
    posts = sql(core, "SELECT COUNT(*) AS n FROM messages")
    with connect(core["c"], core["mac"], NODE) as (node, _), connect(core["c"], core["james"], APP) as (app, _), \
            connect(core["c"], core["rose"], APP) as (other, _):
        held(app, threads=[root])
        held(other, channels=[a])                       # the channel itself: a reply isn't in it
        node.send_json(words(rid, "Two runs", {"other": "chart"}, "Next", in_thread=f"post_{reply}",
                             author={"id": "mem_1", "handle": "james"}))
        got = draft(app)
        me = sql(core, "SELECT id FROM members WHERE handle = 'scene'")[0]["id"]
        assert got == {"t": "draft", "run": rid, "call": "toolu_1", "op": "words", "channel": f"ch_{a}",
                       "in_thread": f"post_{root}",                                     # the thread's first post
                       "author": {"id": f"mem_{me}", "handle": "scene"},                # the run's, not the frame's
                       "parts": [{"text": "Two runs"}, {"other": "chart"}, {"text": "Next"}]}
        assert quiet(other) == []
        hold(other, threads=[root])                     # shown now: what's written so far, at once
        assert draft(other)["parts"] == got["parts"]
        node.send_json(end(rid))
        assert draft(app) == {"t": "draft", "run": rid, "call": "toolu_1", "op": "end"}
        node.send_json(words(rid, "late", in_thread=f"post_{root}"))
        assert quiet(app) == []                         # over: a late frame doesn't open it again
    assert sql(core, "SELECT COUNT(*) AS n FROM messages") == posts
    assert sql(core, "SELECT COUNT(*) AS n FROM events e WHERE strpos(e::text, 'Two runs') > 0")[0]["n"] == 0


@pytest.mark.parametrize("n", range(5))
def test_the_end_names_the_post_and_comes_before_its_event(core, n):
    rid, root = run(core, status="running"), core["a_post"]
    with connect(core["c"], core["mac"], NODE) as (node, _), connect(core["c"], core["james"], APP) as (app, _):
        held(app, threads=[root])
        node.send_json(words(rid, "Done", in_thread=f"post_{root}"))
        draft(app)
        assert not post(node, core, "Done.", in_thread=f"post_{root}").get("isError")
        node.send_json(end(rid))
        seen = []
        while not (seen and seen[-1]["t"] == "event" and seen[-1]["type"] == "post.created"):
            m = app.receive_json()
            if m["t"] in ("draft", "event"):
                seen.append(m)
        new = seen[-1]["event"]["postCreated"]["post"]["id"]
        assert [m for m in seen if m["t"] == "draft"] == [
            {"t": "draft", "run": rid, "call": "toolu_1", "op": "end", "post": new}]
        assert quiet(app) == []                         # the node's own end says nothing more


def test_a_post_made_before_its_first_words_were_checked_shows_once(core, monkeypatch):
    """A short post: its call can be answered while its first frame is still being checked. Nothing opens after it."""
    rid, root, asked, go = run(core, status="running"), core["a_post"], threading.Event(), threading.Event()
    check = drafts.Relay.check

    def slow(self, *a):
        got = check(self, *a)
        asked.set()
        assert go.wait(10)
        return got

    monkeypatch.setattr(drafts.Relay, "check", slow)
    with connect(core["c"], core["mac"], NODE) as (node, _), connect(core["c"], core["james"], APP) as (app, _):
        held(app, threads=[root])
        node.send_json(words(rid, "Done", in_thread=f"post_{root}"))
        assert asked.wait(10)
        assert not post(node, core, "Done.", in_thread=f"post_{root}").get("isError")
        while (m := app.receive_json()).get("type") != "post.created":
            assert m["t"] != "draft"
        go.set()
        assert quiet(app, 0.8) == []
        node.send_json(words(rid, "Done.", in_thread=f"post_{root}"))      # nor does the node's next one
        assert quiet(app) == []


def test_a_refused_post_ends_its_draft_with_none(core):
    rid, root = run(core, status="running"), core["a_post"]
    with connect(core["c"], core["mac"], NODE) as (node, _), connect(core["c"], core["james"], APP) as (app, _):
        held(app, threads=[root])
        node.send_json(words(rid, "Done", in_thread=f"post_{root}"))
        draft(app)
        assert post(node, core, "Done.", in_thread=f"post_{root}", reply_to="post_999999")["isError"]
        node.send_json(end(rid))
        assert draft(app) == {"t": "draft", "run": rid, "call": "toolu_1", "op": "end"}


def test_core_trusts_nothing_a_node_says(core):
    c, root = core["c"], core["a_post"]
    rid = run(core, status="running")
    done, elsewhere = run(core, rid=9001, status="done"), run(core, rid=9002, machine="nixos", status="running")
    dm = sql(core, "INSERT INTO channels (workspace_id, name, kind, created_at) VALUES (1, '', 'dm', 0) RETURNING id")[0]["id"]
    sql(core, "INSERT INTO channel_members (channel_id, member_id, joined_at) SELECT ?, id, 0 FROM members WHERE handle = 'james'", (dm,))
    with connect(c, core["mac"], NODE) as (node, _), connect(c, core["james"], APP) as (app, _):
        held(app, channels=[core["a"], dm], threads=[root])
        at = {"in_thread": f"post_{root}"}
        for bad in (words(done, "x", **at), words(elsewhere, "x", **at), words("run_77777", "x", **at),
                    words(rid, "x"), words(rid, "x", channel=f"ch_{dm}"), words(rid, "x", in_thread="post_999999"),
                    words(rid, "x", channel="@james"), words(rid, "é" * drafts.MAX_TEXT, **at),
                    words(rid, *["x"] * 101, **at), words(rid, "x", call="", **at)):
            node.send_json(bad)
        assert quiet(app, 0.8) == []
        node.send_json(words(rid, "fine", **at))
        assert draft(app)["parts"] == [{"text": "fine"}]
        # an app that says it's a node's draft gets nowhere either
        app.send_json(words(rid, "from an app", call="toolu_2", **at))
        assert quiet(app) == []


def test_a_viewers_access_is_read_at_each_send(core):
    rid = run(core, status="running")
    dm = sql(core, "INSERT INTO channels (workspace_id, name, kind, created_at) VALUES (1, '', 'dm', 0) RETURNING id")[0]["id"]
    for who in ("james", "scene"):
        sql(core, "INSERT INTO channel_members (channel_id, member_id, joined_at) SELECT ?, id, 0 FROM members WHERE handle = ?", (dm, who))
    with connect(core["c"], core["mac"], NODE) as (node, _), connect(core["c"], core["james"], APP) as (app, _), \
            connect(core["c"], core["rose"], APP) as (rose, _):
        held(app, channels=[dm])
        held(rose, channels=[dm])                       # not in it
        node.send_json(words(rid, "one", channel=f"ch_{dm}"))
        assert draft(app)["parts"] == [{"text": "one"}] and quiet(rose) == []
        sql(core, "DELETE FROM channel_members WHERE channel_id = ? AND member_id = (SELECT id FROM members WHERE handle = 'james')",
            (dm,))
        node.send_json(words(rid, "one two", channel=f"ch_{dm}"))
        assert draft(app) == {"t": "draft", "run": rid, "call": "toolu_1", "op": "end"}     # no words, no place


def test_a_draft_ends_when_its_node_goes_or_falls_silent_and_two_are_apart(core, monkeypatch):
    rid, root, at = run(core, status="running"), core["a_post"], {"in_thread": f"post_{core['a_post']}"}
    monkeypatch.setattr(drafts, "SILENT", 0.3)
    monkeypatch.setattr(drafts, "SWEEP", 0.1)
    with connect(core["c"], core["james"], APP) as (app, _):
        held(app, threads=[root])
        with connect(core["c"], core["mac"], NODE) as (node, _):
            node.send_json(words(rid, "one", **at))
            draft(app)
            assert draft(app)["op"] == "end"            # silent
            node.send_json(words(rid, "one two", **at))
            assert draft(app)["parts"] == [{"text": "one two"}]     # only slow: it goes on
            monkeypatch.setattr(drafts, "SILENT", 30)
            node.send_json(words(rid, "another", call="toolu_2", channel=f"ch_{core['a']}"))
            quiet(app)                                  # both are open by now
            hold(app, channels=[core["a"]], threads=[root])
            assert {draft(app)["call"], draft(app)["call"]} == {"toolu_1", "toolu_2"}
        assert {(m["call"], m["op"]) for m in (draft(app), draft(app))} == {("toolu_1", "end"), ("toolu_2", "end")}


def test_an_app_is_sent_the_newest_and_can_name_fifty(core):
    """A slow app gets fewer frames, never a queue of old ones; the last is always the whole of it."""
    rid, root = run(core, status="running"), core["a_post"]
    with connect(core["c"], core["mac"], NODE) as (node, _), connect(core["c"], core["james"], APP) as (app, _):
        app.ws.send_text(json.dumps({"draftsHeld": {"threads": [{"id": f"post_{900000 + i}"} for i in range(50)] +
                                                    [{"id": f"post_{root}"}]}}))
        node.send_json(words(rid, "x", in_thread=f"post_{root}"))
        assert quiet(app) == []                         # the 51st isn't held
        hold(app, threads=[root])
        draft(app)
        for i in range(200):
            node.send_json(words(rid, "w " * i, in_thread=f"post_{root}"))
        got = [draft(app)]
        while got[-1]["parts"] != [{"text": "w " * 199}]:
            got.append(draft(app))
        assert len(got) < 200
