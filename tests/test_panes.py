"""Panes (panes.py, docs/dev/panes.md; core's part MB-339): a person opens an extension's pane, core sends
its node `pane.open`, then relays `pane` and `pane_ctl` frames by id between that node and every one of the
person's apps, keeps what a blocks or board pane last showed, and keeps each person's layout."""

import json
import re
from contextlib import contextmanager

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db, panes
from messageboard.server.app import create_app
from tests.test_server import make_token
from tests.test_terminals import eventually, next_of, rows

GITHUB = {"id": "github", "version": "0.1.0", "state": "running"}
NODE = {"t": "hello", "protocol": 1, "node": "studio-rs", "machine": "studio", "version": "0.1.0",
        "kinds": ["pane.open"], "extensions": [GITHUB]}
APP = {"t": "hello", "protocol": 1, "kind": "app", "app": "iPhone", "version": "2.0"}
PR = {"url": "https://github.com/pointman-ai/pointman/pull/42"}
BODY = {"extension": "github", "open": "view", "target": PR, "context": {"thread": {"value": "thr_4815"}, "item": "MB-339"}}
BLOCKS = [{"type": "heading", "id": "h", "text": "PR 42"},           # a pane's blocks: a list (docs/dev/panes.md)
          {"type": "stat", "id": "state", "label": "State", "value": "Open"},
          {"type": "timeline", "id": "talk", "events": []}]


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        yield {"c": c, "mac": make_token(tmp_path, "mac", "agent"), "james": make_token(tmp_path, "james", "admin"),
               "editor": make_token(tmp_path, "editor", "member", "human"),
               "scene": make_token(tmp_path, "scene", "member", "agent"), "data": tmp_path}


@contextmanager
def stream(c, headers, hello):
    with c.websocket_connect("/v1/stream", headers=headers) as ws:
        ws.send_json(hello)
        assert ws.receive_json()["t"] == "welcome"
        yield ws


def opened(core, node, app, body=BODY):
    """A pane opened, taken by the node, and filled: its id."""
    r = core["c"].post("/v1/workspaces/ws_1/panes", headers=core["james"], json=body)
    assert r.status_code == 201, r.text
    pid = r.json()["pane"]["id"]["value"]
    assert next_of(node, "command")["params"]["pane"] == pid
    node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "blocks", "title": "PR 42"})
    assert next_of(app, "pane_ctl")["op"] == "opened"
    node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": BLOCKS})
    assert next_of(app, "pane")["op"] == "set"
    return pid


def test_context_carries_a_place_in_a_file():
    """EXT-16: a file link's place, or a review's line, as the panes on that machine get it."""
    path = "/Users/james/x/node/src/gc.rs"
    assert panes.clean_context({"thread": "thr_4815", "path": path, "line": 503, "end": 505, "token": "no"}) == \
        {"thread": "thr_4815", "path": path, "line": 503, "end": 505}
    assert panes.clean_context({"path": path}) == {"path": path}
    for bad, why in (({"line": 3}, "give its path"), ({"path": path, "line": 9, "end": 3}, "at least line"),
                     ({"path": path, "line": 0}, "1 to"), ({"path": path, "line": 10**8}, "1 to"),
                     ({"path": path, "line": "3"}, "a line's number"), ({"path": path, "line": True}, "a line's"),
                     ({"path": "a\nb"}, "a file's path"), ({"path": "x" * 1025}, "a file's path"), ({"path": 7}, "path")):
        with pytest.raises(panes.Refused, match=why):
            panes.clean_context(bad)


def test_a_pane_is_opened_filled_and_used_through_core(core):
    c, james = core["c"], core["james"]
    assert c.post("/v1/workspaces/ws_1/panes", headers=james, json=BODY).status_code == 409   # no node runs it
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app, stream(c, james, APP) as ipad, \
            stream(c, core["editor"], APP) as stranger:
        assert c.post("/v1/workspaces/ws_1/panes", headers=core["scene"], json=BODY).status_code == 403  # agents: MB-344
        assert c.post("/v1/workspaces/ws_1/panes", headers=james,
                      json={**BODY, "extension": "linear"}).status_code == 409             # one no node runs
        r = c.post("/v1/workspaces/ws_1/panes", headers=james, json=BODY)
        assert r.status_code == 201, r.text
        out = r.json()["pane"]
        pid = out["id"]["value"]
        assert pid.startswith("pane_") and out["state"] == "STATE_OPENING" and out["machine"] == {"value": "studio"}
        assert "snapshot" not in out
        cmd = next_of(node, "command")
        assert cmd["kind"] == "pane.open" and cmd["machine"] == "studio"
        assert cmd["params"] == {"pane": pid, "extension": "github", "open": "view", "target": PR,
                                 "context": {"thread": "thr_4815", "item": "MB-339"}, "viewer": {"person": "james"}}

        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "blocks", "title": "PR 42", "x": 1})
        want = {"t": "pane_ctl", "id": pid, "op": "opened", "format": "blocks", "title": "PR 42"}
        assert next_of(app, "pane_ctl") == want and next_of(ipad, "pane_ctl") == want      # each of his apps
        node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": BLOCKS})
        assert next_of(app, "pane")["blocks"] == BLOCKS

        # an input from any of his apps reaches the node; nobody else's does
        tap = {"t": "pane", "id": pid, "seq": 0, "op": "input", "event": {"kind": "tap", "block": "approve"}}
        stranger.send_json(tap)
        node.send_json({"t": "pane_ctl", "id": "pane_999", "op": "title", "title": "not its"})   # not held: dropped
        ipad.send_json(tap)
        assert next_of(node, "pane") == tap
        ipad.send_json(tap)                                        # the same seq again from the iPad: dropped
        app.send_json({"t": "pane", "id": pid, "seq": 1, "op": "set", "blocks": BLOCKS})   # not an app's op
        app.send_json({**tap, "event": {"kind": "tap", "block": "merge"}})   # the iPhone counts from 0 too
        merge = next_of(node, "pane")
        assert merge["seq"] == 1 and merge["event"]["block"] == "merge"   # core numbers them for the node
        # a board's own gestures pass through as they are, new cards and comments too (loupe, 5179 [6070])
        for n, event in enumerate(({"kind": "create", "fields": {"title": "New card", "state": "Todo"}},
                                   {"kind": "comment", "item": "lin_1", "body": "On it"}), start=2):
            app.send_json({"t": "pane", "id": pid, "seq": n, "op": "input", "event": event})
            got = next_of(node, "pane")
            assert got["seq"] == n and got["event"] == event
        patch = [{"op": "replace", "path": "/b/state/value", "value": "Approved"},
                 {"op": "add", "path": "/b/talk/events/-", "value": {"who": "james", "kind": "approved"}}]
        node.send_json({"t": "pane", "id": pid, "seq": 1, "op": "patch", "patch": patch})
        assert next_of(app, "pane") == {"t": "pane", "id": pid, "seq": 1, "op": "patch", "patch": patch}
        node.send_json({"t": "pane", "id": pid, "seq": 2, "op": "refused", "input": 1, "reason": "x" * 500})
        refused = next_of(app, "pane")
        assert refused["op"] == "refused" and refused["input"] == 1 and len(refused["reason"]) == 200
        app.send_json({"t": "pane_ctl", "id": pid, "op": "context", "context": {"item": "MB-340", "token": "no"}})
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "context", "context": {"item": "MB-340"}}
        ipad.send_json({"t": "pane_ctl", "id": pid, "op": "resend"})     # a patch didn't apply there: all of it again
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "resend"}

        listed = c.get("/v1/workspaces/ws_1/panes", headers=james).json()["panes"]
        assert [(p["id"]["value"], p["state"], p["format"], p["title"]) for p in listed] == \
            [(pid, "STATE_OPEN", "PANE_FORMAT_BLOCKS", "PR 42")]
        assert c.get("/v1/workspaces/ws_1/panes", headers=core["editor"]).json().get("panes", []) == []
        assert c.get(f"/v1/workspaces/ws_1/panes/{pid}", headers=core["editor"]).status_code == 404

        app.send_json({"t": "pane_ctl", "id": pid, "op": "close", "reason": "done"})
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": "done"}
        assert next_of(ipad, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "closed", "reason": "done"}
    eventually(lambda: rows(core, "SELECT 1 FROM audit WHERE action = 'pane.closed'"))
    audit = {r["action"]: json.loads(r["detail"]) for r in rows(core, "SELECT action, detail FROM audit "
                                                                      "WHERE action LIKE 'pane.%'")}
    assert audit["pane.opened"] == {"machine": "studio", "extension": "github", "pane": "view"}
    assert audit["pane.closed"]["reason"] == "done"                                   # never its content
    [req] = rows(core, "SELECT status FROM requests WHERE kind = 'pane.open'")
    [row] = rows(core, "SELECT * FROM panes")
    assert req["status"] == "done" and row["close_reason"] == "done" and row["format"] == "blocks"
    # what it last showed is kept, its patches applied
    eventually(lambda: rows(core, "SELECT content FROM pane_snapshots"))
    [snap] = rows(core, "SELECT content FROM pane_snapshots")
    kept = json.loads(snap["content"])["blocks"]
    assert kept[1]["value"] == "Approved" and kept[2]["events"] == [{"who": "james", "kind": "approved"}]


def stat(snapshot: dict):
    """BLOCKS' stat's value in a snapshot: blocks.proto's Chart, its one row."""
    return snapshot["blocks"][1]["chart"]["data"]["rows"][0][0]


@pytest.fixture
def soon(monkeypatch):
    """A node's panes wait half a second for its claim, not a minute."""
    monkeypatch.setattr(panes, "SWEEP_SECONDS", 0.05)
    monkeypatch.setattr(panes, "RESUME_SECONDS", 0.5)


def test_a_pane_draws_its_last_content_at_once_and_while_its_node_is_away(soon, core):
    c, james = core["c"], core["james"]
    with stream(c, james, APP) as app:
        with stream(c, core["mac"], NODE) as node:
            pid = opened(core, node, app)
            node.send_json({"t": "pane", "id": pid, "seq": 1, "op": "patch",
                            "patch": [{"op": "replace", "path": "/b/state/value", "value": "Merged"}]})
            next_of(app, "pane")
        closed = next_of(app, "pane_ctl")      # the node left and nothing claimed it: closed, as of when it last showed
        assert closed["op"] == "closed" and closed["reason"] == "node_gone" and closed["as_of"].endswith("Z")
    eventually(lambda: rows(core, "SELECT close_reason FROM panes") == [{"close_reason": "node_gone"}])

    def merged():
        r = rows(core, "SELECT content FROM pane_snapshots")
        return r and json.loads(r[0]["content"])["blocks"][1]["value"] == "Merged"
    eventually(merged)
    # the iPad, opened with the Mac asleep: away, with what it last showed, and no id
    away = c.post("/v1/workspaces/ws_1/panes", headers=james, json=BODY)
    assert away.status_code == 201
    out = away.json()["pane"]
    assert out["state"] == "STATE_AWAY" and "id" not in out and out["snapshot"]["format"] == "PANE_FORMAT_BLOCKS"
    assert stat(out["snapshot"]) == "Merged" and out["snapshot"]["asOf"]
    # the node back: a fresh pane, drawn at once from the snapshot while the node sends the live content
    with stream(c, core["mac"], NODE) as node:
        again = c.post("/v1/workspaces/ws_1/panes", headers=james, json={**BODY, "context": None}).json()["pane"]
        assert again["state"] == "STATE_OPENING" and stat(again["snapshot"]) == "Merged"
        assert next_of(node, "command")["params"]["pane"] == again["id"]["value"]
    # another target is another view, with nothing kept for it yet
    other = c.post("/v1/workspaces/ws_1/panes", headers=james, json={**BODY, "target": {"url": PR["url"] + "0"}})
    assert other.status_code == 409


TYPED = [{"name": "h", "text": {"markdown": "PR 42", "heading": {"level": 2}}},   # blocks.proto's, as a node on the
         {"name": "t", "list": {"items": [{"id": "1", "title": "a.py"}]}}]           # typed protocol sends them


def test_a_typed_panes_edits_are_passed_on_and_kept_all_or_none(soon, core):
    """A node on the typed protocol (TYPES-9) sends blocks.proto's blocks and panes.proto's edits: core passes them on
    as they are, and keeps the snapshot with the edits applied as the node and the apps apply them
    (typed/pane_edits.py); a list that doesn't apply leaves no snapshot until the next set."""
    c, james = core["c"], core["james"]
    with stream(c, james, APP) as app:
        with stream(c, core["mac"], NODE) as node:
            r = c.post("/v1/workspaces/ws_1/panes", headers=james, json=BODY)
            pid = r.json()["pane"]["id"]["value"]
            assert next_of(node, "command")["params"]["pane"] == pid
            node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "blocks", "title": "PR 42"})
            next_of(app, "pane_ctl")
            node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": TYPED})
            assert next_of(app, "pane")["blocks"] == TYPED
            edits = [{"replace": {"block": {"name": "h", "text": {"markdown": "PR 42 · merged"}}}},
                     {"insert": {"block": {"name": "note", "text": {"markdown": "Shipped."}}, "after": "h"}}]
            node.send_json({"t": "pane", "id": pid, "seq": 1, "op": "edit", "edits": edits})
            got = next_of(app, "pane")
            assert got["op"] == "edit" and got["edits"] == edits and got["seq"] == 1
            for bad in (["not one"], [{"remove": 7}], [], "remove h"):  # not edits: dropped, never passed on
                node.send_json({"t": "pane", "id": pid, "seq": 2, "op": "edit", "edits": bad})
            node.send_json({"t": "pane", "id": pid, "seq": 3, "op": "set",       # nor blocks that aren't blocks.proto's
                            "blocks": [{"name": "x", "text": {"markdown": 5}}]})
            node.send_json({"t": "pane", "id": pid, "seq": 4, "op": "edit", "edits": [{"remove": "note"}]})
            assert next_of(app, "pane")["seq"] == 4                 # the bad ones never came; this one did
        next_of(app, "pane_ctl")                                    # its node left: closed, its snapshot kept

    def kept():
        r = rows(core, "SELECT content FROM pane_snapshots")
        return r and json.loads(r[0]["content"])
    eventually(lambda: kept() and len(kept()["blocks"]) == 2)
    assert kept()["blocks"][0] == {"name": "h", "text": {"markdown": "PR 42 · merged"}}
    assert [b["name"] for b in kept()["blocks"]] == ["h", "t"]
    away = c.post("/v1/workspaces/ws_1/panes", headers=james,
                  json={"extension": "github", "open": "view", "target": PR})
    assert away.status_code in (200, 201), away.text
    snap = away.json()["pane"]["snapshot"]
    assert [b["name"] for b in snap["blocks"]] == ["h", "t"] and snap["blocks"][1]["list"]["items"][0]["title"] == "a.py"


def test_edits_that_dont_apply_to_core_s_snapshot_leave_none(core):
    p = panes.Live(id=1, member_id=1, machine="studio", request_id=1, key="k", opened=0, seen=0)
    relay = panes.Relay(None, None)
    p.content = {"blocks": [{"name": "a", "text": {"markdown": "A"}}]}
    assert relay._keep(p, {"op": "edit", "edits": [{"remove": "a"}, {"remove": "a"}]}) is True    # passed on
    assert p.content is None                                         # all or none: nothing kept till the next set
    assert relay._keep(p, {"op": "edit", "edits": [{"remove": "a"}]}) is False                    # none to edit
    p.content = {"blocks": [{"name": "a", "text": {"markdown": "A"}}]}
    assert relay._keep(p, {"op": "edit", "edits": [{"later": {}}]}) is True and p.content is None  # a kind it can't


def test_a_page_says_which_file_to_load(core):
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = c.post("/v1/workspaces/ws_1/panes", headers=james, json=BODY).json()["pane"]["id"]["value"]
        next_of(node, "command")
        for bad in ("../../etc/passwd", "a/../../b", "/abs", "", None):
            node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "page", "title": "x", "path": bad})
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "page", "title": "Space",
                        "path": "dist/index.html"})
        assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "opened", "format": "page",
                                            "title": "Space", "path": "dist/index.html"}


def test_a_pages_files_come_through_its_frames_to_the_app_that_asked(core):
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as mac, stream(c, james, APP) as ipad:
        pid = c.post("/v1/workspaces/ws_1/panes", headers=james, json=BODY).json()["pane"]["id"]["value"]
        next_of(node, "command")
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "page", "title": "x", "path": "index.html"})
        next_of(mac, "pane_ctl")
        next_of(ipad, "pane_ctl")
        for bad in ({"path": "../secret", "req": 1}, {"path": "a.css"}, {"path": "/etc/hosts", "req": 2}):
            mac.send_json({"t": "pane_ctl", "id": pid, "op": "get", **bad})
        mac.send_json({"t": "pane_ctl", "id": pid, "op": "get", "path": "app.css", "req": 7})
        ipad.send_json({"t": "pane_ctl", "id": pid, "op": "get", "path": "app.css", "req": 7})   # its own count
        first, second = next_of(node, "pane_ctl"), next_of(node, "pane_ctl")
        assert (first["req"], second["req"]) == (0, 1) and first["path"] == "app.css"          # core's numbers
        css = {"t": "pane", "id": pid, "op": "file", "path": "app.css", "status": 200, "type": "text/css; charset=utf-8",
               "data": "Ym9keXt9"}
        node.send_json({**css, "seq": 0, "req": 1})            # the iPad's
        node.send_json({**css, "seq": 1, "req": 0, "type": "text/html<script>"})   # a type that isn't one: dropped
        node.send_json({**css, "seq": 2, "req": 0, "part": 0, "last": False})   # the Mac's, in two parts
        node.send_json({**css, "seq": 3, "req": 0, "part": 1, "last": True})
        assert next_of(ipad, "pane")["req"] == 7
        assert next_of(mac, "pane") == {**css, "seq": 2, "req": 7, "part": 0, "last": False}
        assert next_of(mac, "pane") == {**css, "seq": 3, "req": 7, "part": 1, "last": True}
        node.send_json({**css, "seq": 4, "req": 0})            # answered already: goes nowhere
        node.send_json({"t": "pane_ctl", "id": pid, "op": "title", "title": "after"})
        assert next_of(mac, "pane", "pane_ctl")["op"] == "title"


def test_frames_that_dont_check_are_dropped(core):
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = opened(core, node, app)
        for bad in ({"t": "pane", "id": pid, "seq": 1, "op": "set"},                           # no content
                    {"t": "pane", "id": pid, "seq": 1, "op": "set", "blocks": "x"},
                    {"t": "pane", "id": pid, "seq": 1, "op": "set", "blocks": {"type": "stack"}},    # not a list
                    {"t": "pane", "id": pid, "seq": 1, "op": "patch", "patch": [{"op": "move", "path": "/b/h",
                                                                                  "from": "/b/state"}]},  # 3 ops only
                    {"t": "pane", "id": pid, "seq": 1, "op": "patch", "patch": [{"op": "replace", "path": "b"}]},
                    {"t": "pane", "id": pid, "seq": 1, "op": "input", "event": {"kind": "tap"}},  # an app's op
                    {"t": "pane", "id": pid, "seq": -1, "op": "patch", "patch": []},
                    {"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": BLOCKS},          # an old seq
                    {"t": "pane_ctl", "id": pid, "op": "opened", "format": "video"},
                    {"t": "pane_ctl", "id": pid, "op": "context", "context": {}},               # an app's op
                    {"t": "pane", "id": f"{pid}x", "seq": 5, "op": "set", "blocks": BLOCKS}):
            node.send_json(bad)
        node.send_json({"t": "pane_ctl", "id": pid, "op": "title", "title": "PR 42 · merged"})
        assert next_of(app, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "title", "title": "PR 42 · merged"}
        app.send_json({"t": "pane", "id": pid, "seq": 0, "op": "input", "event": {"kind": "hover"}})   # not an input
        app.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "blocks"})              # a node's op
        app.send_json({"t": "pane", "id": pid, "seq": 0, "op": "input", "event": {"kind": "select", "value": "files"}})
        assert next_of(node, "pane", "pane_ctl")["event"] == {"kind": "select", "value": "files"}
        # content over the limit isn't passed on, nor kept
        node.send_json({"t": "pane", "id": pid, "seq": 3, "op": "patch",
                        "patch": [{"op": "replace", "path": "/b/nowhere/value", "value": 1}]})
        assert next_of(app, "pane")["seq"] == 3               # the node checked it: passed on, the snapshot waits



def test_numbers_the_apps_cant_take_are_dropped(core):
    """iobugs' audit (thread 7376): a pane image 5e18 wide trapped in the apps' image cache, and a seq of 1e20
    in UInt64(). An image block is 1 to 4096 px a side, however it comes; NaN, Infinity and numbers past ±2^53
    never pass (the stream drops the frame, and tells the node why)."""
    c, james = core["c"], core["james"]
    image = {"type": "image", "id": "shot", "file": "asset_5", "width": 640}
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = opened(core, node, app)
        for bad in ({"t": "pane", "id": pid, "seq": 1, "op": "set", "blocks": [{**image, "width": 5e9}]},
                    {"t": "pane", "id": pid, "seq": 1, "op": "set",
                     "blocks": [{"type": "stack", "id": "s", "children": [{**image, "height": 0}]}]},
                    {"t": "pane", "id": pid, "seq": 1, "op": "set", "blocks": [{**image, "width": "640"}]},
                    {"t": "pane", "id": pid, "seq": 1, "op": "set", "blocks": [{**image, "width": True}]},
                    {"t": "pane", "id": pid, "seq": 1, "op": "patch",
                     "patch": [{"op": "add", "path": "/blocks/-", "value": {**image, "width": 4097}}]},
                    {"t": "pane", "id": pid, "seq": 1, "op": "patch",
                     "patch": [{"op": "replace", "path": "/b/shot/height", "value": 5e15}]}):
            node.send_json(bad)
        node.send_text('{"t": "pane", "id": "%s", "seq": 1, "op": "set", "blocks": [{"type": "stat", "id": "s", '
                       '"label": "Load", "value": NaN}]}' % pid)
        assert next_of(node, "error")["error"] == "pane frame dropped: blocks[0].value: NaN isn't a finite number"
        node.send_json({"t": "pane", "id": pid, "seq": 1, "op": "set", "blocks": [image]})
        assert next_of(app, "pane") == {"t": "pane", "id": pid, "seq": 1, "op": "set", "blocks": [image]}
        node.send_json({"t": "pane", "id": pid, "seq": 2, "op": "patch",
                        "patch": [{"op": "replace", "path": "/b/shot/width", "value": 4096}]})
        assert next_of(app, "pane")["seq"] == 2
        # an app's input with one doesn't reach the node; the next does
        app.send_text('{"t": "pane", "id": "%s", "seq": 0, "op": "input", "event": {"kind": "resize", "width": 1e400}}' % pid)
        app.send_json({"t": "pane", "id": pid, "seq": 1, "op": "input", "event": {"kind": "resize", "width": 390}})
        assert next_of(node, "pane")["event"] == {"kind": "resize", "width": 390}


def test_a_frames_counts_are_whole_numbers_to_2_53():
    """seq, req and part as the apps convert them exactly (iobugs, thread 7376): whole, 0 to 2^53."""
    top, pid = 2**53, "pane_1"
    patch = {"t": "pane", "id": pid, "op": "patch", "patch": [{"op": "remove", "path": "/b/x"}]}
    file = {"t": "pane", "id": pid, "seq": 1, "op": "file", "req": 1, "path": "index.html", "status": 200,
            "type": "text/html", "data": "", "part": 0, "last": True}
    assert panes.frame({**patch, "seq": top}, "node") and panes.frame(file, "node")
    for bad in ({**patch, "seq": top + 1}, {**patch, "seq": 1.0}, {**patch, "seq": -1}, {**file, "req": top + 1},
                {**file, "part": top + 1}, {**file, "status": 600}, {**file, "status": 200.0}):
        assert panes.frame(bad, "node") is None, bad
    assert panes.frame({"t": "pane_ctl", "id": pid, "op": "get", "path": "a.js", "req": top + 1}, "app") is None

def test_a_frame_for_a_pane_core_doesnt_hold_says_its_gone(core):
    """A review of the apps (868, 9 Oct): a pane closed while the app was away (or by a core restart) took
    the app's frames in silence, so it stayed on screen frozen. Now the app hears `gone` and reopens it."""
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = opened(core, node, app)
        assert c.delete(f"/v1/workspaces/ws_1/panes/{pid}", headers=james).status_code == 200
        assert next_of(app, "pane_ctl")["op"] == "closed"
        gone = {"t": "pane_ctl", "id": pid, "op": "closed", "reason": "gone"}
        app.send_json({"t": "pane_ctl", "id": pid, "op": "resend"})
        assert next_of(app, "pane", "pane_ctl") == gone
        app.send_json({"t": "pane", "id": pid, "seq": 9, "op": "input", "event": {"kind": "select", "value": "x"}})
        assert next_of(app, "pane", "pane_ctl") == gone
        app.send_json({"t": "pane_ctl", "id": "pane_999999", "op": "resend"})           # never was
        assert next_of(app, "pane", "pane_ctl") == {**gone, "id": "pane_999999"}
        mine = opened(core, node, app)
        with stream(c, core["editor"], APP) as theirs:                                     # someone else's: the same
            theirs.send_json({"t": "pane_ctl", "id": mine, "op": "resend"})
            assert next_of(theirs, "pane", "pane_ctl") == {**gone, "id": mine}
        app.send_json({"t": "pane_ctl", "id": mine, "op": "resend"})                       # still live for James
        assert next_of(node, "pane_ctl")["op"] == "resend"


def test_content_nested_too_deep_is_dropped_and_the_streams_stay_up(core):
    """A review of P2 (5179 [5294]): content nested past Python's limit raised RecursionError in core's
    receive loop, which dropped the node's whole stream (its panes, terminals and calls)."""
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = opened(core, node, app)
        deep = {"type": "stack", "id": "d", "children": []}
        for i in range(70):
            deep = {"type": "stack", "id": f"d{i}", "children": [deep]}
        node.send_json({"t": "pane", "id": pid, "seq": 1, "op": "set", "blocks": [deep]})        # over 64: dropped
        node.send_json({"t": "pane", "id": pid, "seq": 2, "op": "patch",
                        "patch": [{"op": "add", "path": "/b/h/x", "value": [deep]}]})
        node.send_text('{"t": "pane", "x": ' + "[" * 100_000 + "]" * 100_000 + "}")                # past Python's limit
        app.send_text('{"t": "pane_ctl", "x": ' + "[" * 100_000 + "]" * 100_000 + "}")
        node.send_json({"t": "pane_ctl", "id": pid, "op": "title", "title": "still here"})
        assert next_of(app, "pane", "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "title", "title": "still here"}
        app.send_json({"t": "pane_ctl", "id": pid, "op": "resend"})
        assert next_of(node, "pane_ctl")["op"] == "resend"


def test_a_patch_applies_by_block_and_by_item():
    content = {"blocks": [{"type": "heading", "id": "h", "text": "PR"},
                          {"type": "tabs", "id": "t", "tabs": [{"id": "files", "children": [
                              {"type": "list", "id": "ls", "items": []}]}]}]}
    panes.apply_patch(content, [{"op": "add", "path": "/b/ls/items/-", "value": {"id": "a"}},
                                {"op": "add", "path": "/b/ls/items/0", "value": {"id": "b"}},
                                {"op": "replace", "path": "/b/t/selected", "value": "files"}])
    tabs = content["blocks"][1]
    assert tabs["selected"] == "files" and tabs["tabs"][0]["children"][0]["items"] == [{"id": "b"}, {"id": "a"}]
    panes.apply_patch(content, [{"op": "remove", "path": "/b/ls/items/0"}])
    assert tabs["tabs"][0]["children"][0]["items"] == [{"id": "a"}]
    panes.apply_patch(content, [{"op": "add", "path": "/blocks/-", "value": {"type": "text", "id": "x"}},
                                {"op": "add", "path": "/b/h/tone", "value": "good"}])     # a field not there yet
    assert content["blocks"][-1]["id"] == "x" and content["blocks"][0]["tone"] == "good"
    board = {"board": {"items": [{"id": "lin_9f2", "state": "Todo", "category": "todo"}]}}
    panes.apply_patch(board, [{"op": "replace", "path": "/i/lin_9f2/state", "value": "In QA"},
                              {"op": "add", "path": "/board/items/-", "value": {"id": "lin_a11"}}])
    assert board["board"]["items"] == [{"id": "lin_9f2", "state": "In QA", "category": "todo"}, {"id": "lin_a11"}]
    # a block or an item by its id alone is the block or item itself (5179 [5249])
    blocks = {"blocks": [{"type": "text", "id": "a"}, {"type": "text", "id": "b"}]}
    panes.apply_patch(blocks, [{"op": "replace", "path": "/b/b", "value": {"type": "stat", "id": "b"}},
                               {"op": "add", "path": "/b/a", "value": {"type": "heading", "id": "first"}},
                               {"op": "remove", "path": "/b/a"}])
    assert blocks == {"blocks": [{"type": "heading", "id": "first"}, {"type": "stat", "id": "b"}]}
    panes.apply_patch(board, [{"op": "remove", "path": "/i/lin_a11"}])
    assert [i["id"] for i in board["board"]["items"]] == ["lin_9f2"]
    for bad in ("/b/missing/value", "/i/missing/state"):
        with pytest.raises((KeyError, IndexError, TypeError, ValueError)):
            panes.apply_patch(content if bad.startswith("/b") else board, [{"op": "replace", "path": bad, "value": 1}])


def windows(*roots, front=0):
    """A layout of one window, a tab for each root."""
    return [{"tabs": [{"title": f"Tab {i + 1}", "root": r} for i, r in enumerate(roots)], "tab": front}]


def split(axis: str, *children, **more) -> dict:
    """A split as panes.proto has it: "h" side by side, "v" one above another."""
    return {"split": {"axis": f"AXIS_{axis.upper()}", **more, "children": list(children)}}


def test_a_layout_is_one_per_person_with_a_version_and_an_event_for_their_apps(core):
    c, james, L = core["c"], core["james"], "/v1/workspaces/ws_1/layout"
    github = {"pane": {"extension": "github", "open": "view", "target": {"item": "MB-339"}}}
    terminal = {"pane": {"kind": "terminal", "terminal": {"kind": "session", "handle": "scene"}}}
    root = split("h", {"pane": {"kind": "thread", "thread": "thr_4815"}}, split("v", github, terminal), ratio=0.6)
    layout = windows(root, {"pane": {"kind": "project", "project": "MB"}}, front=1)
    assert c.get(L, headers=james).json()["layout"] == {}         # version 0, none saved; no device: the shared one
    with stream(c, james, APP) as app, stream(c, core["editor"], APP) as stranger:
        saved = c.patch(L, headers=james, json={"version": 0, "windows": layout})
        assert saved.status_code == 200, saved.text
        out, [by] = saved.json()["layout"], saved.json()["linked"]["members"]
        assert out["version"] == 1 and out["windows"] == layout and out["updatedBy"] == by["id"] and by["handle"] == "james"
        e = next_of(app, "event")
        assert e["type"] == "layout.updated" and e["data"]["layout"]["version"] == 1
        assert e["data"]["layout"]["windows"] == [{"tab": 1, "tabs": [               # the stream's frame, in its words
            {"title": "Tab 1", "root": {"split": "h", "ratio": 0.6, "children": [
                {"pane": {"kind": "thread", "thread": "thr_4815"}}, {"split": "v", "children": [github, terminal]}]}},
            {"title": "Tab 2", "root": {"pane": {"kind": "project", "project": "MB"}}}]}]
        # the iPad saved first: the iPhone's save, from version 0, is told what's there now
        stale = c.patch(L, headers=james, json={"version": 0, "windows": layout})
        assert stale.status_code == 409 and stale.json()["error"]["current"]["version"] == 1
        assert c.patch(L, headers=james, json={"version": 1, "windows": layout}).json()["layout"]["version"] == 2
        stranger.send_json({"t": "call", "id": 1, "method": "GET", "path": "/v1/me"})
        assert next_of(stranger, "reply", "event")["t"] == "reply"          # never his layout's events
    assert "version" not in c.get(L, headers=core["editor"]).json()["layout"]
    # the Mac's own tiles are core's kinds too (loupe, 5179 [5264])
    mac = windows(split("h", {"pane": {"kind": "inbox"}},
                        {"pane": {"kind": "asset", "asset": "asset_1392", "version": 2}},
                        {"pane": {"kind": "page", "url": "https://spacesheep.dev/@james/x"}},
                        {"pane": {"kind": "extensions"}},
                        {"pane": {"kind": "inbox", "list": "machines"}},
                        {"pane": {"kind": "inbox", "list": "needs_you"}},
                        {"pane": {"kind": "inbox", "list": "pinned"}},                          # MB-624
                        {"pane": {"kind": "extensions", "listing": "pointman-ai/cam"}}))
    assert c.patch(L, headers=james, json={"version": 2, "windows": mac}).status_code == 200
    page = windows({"pane": {"kind": "page", "url": "javascript:alert(1)"}})
    assert c.patch(L, headers=james, json={"version": 3, "windows": page}).status_code == 400
    # refused: by core's own checks (400), by the type's (422), or as no layout at all (400)
    for bad, status in (({"pane": {"id": "pane_3"}}, 400),                                # a pane's id, never
                        ({"pane": {"kind": "browser"}}, 400),
                        ({"pane": {"kind": "extensions", "listing": "../etc/passwd"}}, 400),   # a marketplace page, or none
                        ({"pane": {"kind": "extensions", "listing": 7}}, 400),
                        ({"pane": {"kind": "inbox", "list": "settings"}}, 400),                  # one of its lists, or none
                        ({"pane": {"kind": "inbox", "list": ["machines"]}}, 400),
                        (split("x", {"pane": {"kind": "thread"}}), 400),
                        (split("h", {"pane": {"kind": "thread"}}, ratio=2), 422),
                        (split("h", *[{"pane": {"kind": "project", "project": "MB"}}] * 9), 422),
                        ({"other": 1}, 400)):
        r = c.patch(L, headers=james, json={"version": 2, "windows": windows(bad)})
        assert r.status_code == status, (bad, r.text)
    deep = {"pane": {"kind": "thread"}}
    for _ in range(9):
        deep = split("h", deep)
    for bad, status in ((windows(deep), 400), ([], 422), (windows(root) * 9, 422), ([{"tabs": [], "tab": 0}], 422),
                        (windows(root, front=1), 400), ([{"tabs": [{"title": "x" * 101, "root": root}]}], 422),
                        ([{"tabs": [{"title": "no root"}]}], 422)):
        r = c.patch(L, headers=james, json={"version": 2, "windows": bad})
        assert r.status_code == status, (bad, r.text)


def test_pane_jobs_are_cores_own(core):
    c, james = core["c"], core["james"]
    assert c.post("/api/requests", headers=james, json={"kind": "pane.open", "params": {}}).status_code in (400, 403)
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        opened(core, node, app)
        jobs = c.get("/v1/workspaces/ws_1/jobs", headers=james).json().get("jobs", [])
        assert all(not j["kind"].startswith("pane.") for j in jobs)
    assert not rows(core, "SELECT 1 FROM events WHERE kind = 'job.updated'")


@pytest.fixture
def fast(monkeypatch):
    monkeypatch.setattr(panes, "SWEEP_SECONDS", 0.05)
    monkeypatch.setattr(panes, "IDLE_SECONDS", 1.0)
    monkeypatch.setattr(panes, "APP_GRACE_SECONDS", 0.2)


def test_idle_panes_and_ones_whose_person_left_close(fast, core):
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node:
        with stream(c, james, APP) as app:
            pid = opened(core, node, app)
            assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": "idle"}
            assert next_of(app, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "closed", "reason": "idle"}
            pid = opened(core, node, app)
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": "app gone"}
    eventually(lambda: [r["close_reason"] for r in rows(core, "SELECT close_reason FROM panes ORDER BY id")]
               == ["idle", "app gone"])


def claim(pid, **over):
    """A node's claim on a pane it still has open (pane_ctl resume)."""
    return {"id": pid, "extension": "github", "open": "view", "target": PR, "person": "james", **over}


def test_a_node_back_within_the_minute_claims_its_panes_and_carries_on(core, monkeypatch):
    """James, thread 6216: a node's stream dropping (a blip, a restart of core) mustn't lose the panes it
    shows. They wait for it; it claims them straight after its hello and sends their content afresh."""
    c, james = core["c"], core["james"]
    listed = lambda: {p["id"]["value"]: p["state"]                                                  # noqa: E731
                      for p in c.get("/v1/workspaces/ws_1/panes", headers=james).json().get("panes", [])}
    with c.websocket_connect("/v1/stream", headers=core["mac"]) as ws:     # a node holds its panes for this long
        ws.send_json(NODE)
        assert ws.receive_json()["pane_resume"] == panes.RESUME_SECONDS == 60
    with stream(c, james, APP) as app:
        with stream(c, core["mac"], NODE) as node:
            pid = opened(core, node, app)
            other = opened(core, node, app, {**BODY, "target": {"url": PR["url"] + "0"}})
            tap = {"t": "pane", "id": pid, "seq": 0, "op": "input", "event": {"kind": "tap", "block": "approve"}}
            app.send_json(tap)
            assert next_of(node, "pane")["seq"] == 0
        eventually(lambda: listed() == {pid: "STATE_AWAY", other: "STATE_AWAY"})
        app.send_json({**tap, "seq": 1})                 # its node away: held, and not answered "gone"
        with stream(c, core["mac"], NODE) as node:
            node.send_json({"t": "pane_ctl", "op": "resume", "panes": [
                claim(pid, up=0), claim("pane_999"), claim(other, person="editor"), "junk"]})
            assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "resend"}
            assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": "pane_999", "op": "close", "reason": "not held"}
            assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": other, "op": "close", "reason": "not held"}
            closed = next_of(app, "pane_ctl")            # the one it didn't claim as it is: closed, as of its last
            assert (closed["id"], closed["op"], closed["reason"]) == (other, "closed", "node_gone") and closed["as_of"]
            node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": BLOCKS})   # a replay: dropped
            node.send_json({"t": "pane", "id": pid, "seq": 1, "op": "set", "blocks": BLOCKS})   # its count goes on
            assert next_of(app, "pane") == {"t": "pane", "id": pid, "seq": 1, "op": "set", "blocks": BLOCKS}
            app.send_json({**tap, "seq": 2})
            assert next_of(node, "pane")["seq"] == 1     # the held tap never reached it; core counts on from up
            assert listed() == {pid: "STATE_OPEN"}
    eventually(lambda: rows(core, "SELECT close_reason FROM panes WHERE id = ?", (int(other[5:]),))
               == [{"close_reason": "node_gone"}])


def test_a_node_back_that_claims_nothing_lets_its_panes_close(core, monkeypatch):
    """A node from before resume says nothing after its hello: its machine's waiting panes close then, as
    they did when it left, rather than a minute later."""
    monkeypatch.setattr(panes, "CLAIM_SECONDS", 0.2)
    c, james = core["c"], core["james"]
    with stream(c, james, APP) as app:
        with stream(c, core["mac"], NODE) as node:
            pid = opened(core, node, app)
        with stream(c, core["mac"], NODE):
            closed = next_of(app, "pane_ctl")
            assert (closed["id"], closed["op"], closed["reason"]) == (pid, "closed", "node_gone")


def test_panes_left_open_by_the_last_core_wait_for_their_nodes(tmp_path, monkeypatch):
    """Core restarting (a deploy) keeps the panes its nodes still show: they claim them when they're back.
    One nobody claims closes as `core restarted`, its apps keeping what it last showed."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        mac, james = make_token(tmp_path, "mac", "agent"), make_token(tmp_path, "james", "admin")
        with stream(c, mac, NODE) as node, stream(c, james, APP) as app:
            first = {"c": c, "james": james}
            pid = opened(first, node, app)
            other = opened(first, node, app, {**BODY, "target": {"url": PR["url"] + "0"}})
            eventually(lambda: len(rows({"data": tmp_path}, "SELECT 1 FROM pane_snapshots")) == 2)
    cx = db.connect(tmp_path / "board.db")
    try:
        cx.execute("UPDATE panes SET closed_at = NULL, close_reason = NULL")   # as a core that died would leave it
    finally:
        cx.close()
    with TestClient(create_app(tmp_path)) as c:
        listed = lambda: {p["id"]["value"]: p["state"]                                              # noqa: E731
                          for p in c.get("/v1/workspaces/ws_1/panes", headers=james).json().get("panes", [])}
        eventually(lambda: listed() == {pid: "STATE_AWAY", other: "STATE_AWAY"})
        with stream(c, james, APP) as app:
            tap = {"t": "pane", "id": pid, "seq": 7, "op": "input", "event": {"kind": "tap", "block": "approve"}}
            app.send_json(tap)                           # held while its node is away, not answered "gone"
            with stream(c, mac, NODE) as node:
                node.send_json({"t": "pane_ctl", "op": "resume", "panes": [claim(pid, up=3)]})
                assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "resend"}
                closed = next_of(app, "pane_ctl")
                assert (closed["id"], closed["op"], closed["reason"]) == (other, "closed", "core restarted")
                assert closed["as_of"]                   # its snapshot, kept from before the restart
                node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": BLOCKS})
                assert next_of(app, "pane")["op"] == "set"
                app.send_json({**tap, "seq": 8})
                assert next_of(node, "pane")["seq"] == 4
                assert listed() == {pid: "STATE_OPEN"}
    eventually(lambda: rows({"data": tmp_path}, "SELECT close_reason FROM panes WHERE id = ?", (int(other[5:]),))
               == [{"close_reason": "core restarted"}])


def statements(r) -> int:
    return int(re.search(r'desc="(\d+) statements"', r.headers["server-timing"])[1])


def test_opening_a_pane_and_saving_a_layout_stay_quick(core):
    """James, thread 5179 [5199]: pane management stays smooth and fast. Opening a pane and saving a
    layout each run a few statements, whatever else there is."""
    c, james = core["c"], core["james"]
    layout = windows(split("h", {"pane": {"kind": "thread", "thread": "thr_1"}}))
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP):
        c.get("/v1/workspaces/ws_1/layout", headers=james)                    # the token's first call notes it
        first = c.post("/v1/workspaces/ws_1/panes", headers=james, json=BODY)
        next_of(node, "command")
        for _ in range(5):
            r = c.post("/v1/workspaces/ws_1/panes", headers=james, json=BODY)
            next_of(node, "command")
        assert statements(r) <= 12 and statements(r) <= statements(first) + 1
        saved = c.patch("/v1/workspaces/ws_1/layout", headers=james, json={"version": 0, "windows": layout})
        assert statements(saved) <= 10                    # 8 before Linked looked its saver up again (TYPES-15)
        assert statements(c.get("/v1/workspaces/ws_1/layout", headers=james)) <= 7       # 5 (TYPES-15)


def test_a_manifest_declares_its_panes():
    """patchbay, 5179 [5234]: `[[panes]]` passes `manifest check` (the manifest model forbids what it
    doesn't know)."""
    from messageboard.extensions.manifest import ManifestError, parse
    from tests.test_extensions import MINIMAL, SERVICE

    pane = '\n[[panes]]\nid = "view"\ntitle = "GitHub"\nformat = "blocks"\nopens = ["link", "item"]\n'
    m = parse(MINIMAL + pane + pane.replace('"view"', '"board"').replace('"blocks"', '"board"'))
    assert [(p.id, p.format, list(p.opens)) for p in m.panes] == [("view", "blocks", ["link", "item"]),
                                                                  ("board", "board", ["link", "item"])]
    # the apps see them in the extensions list, to know which pane a link opens (loupe, 5179 [5301])
    from messageboard.server.v1.extensions import extension_out
    assert [p.model_dump() for p in extension_out(m).panes] == [
        {"id": "view", "title": "GitHub", "format": "blocks", "opens": ["link", "item"], "targets": None},
        {"id": "board", "title": "GitHub", "format": "board", "opens": ["link", "item"], "targets": None}]
    for bad, why in ((MINIMAL + pane + pane, "panes id"), (SERVICE + pane, "need a process"),
                     (MINIMAL + pane.replace('"blocks"', '"canvas"'), "format"),
                     (MINIMAL + pane.replace('"view"', '"View Pane"'), "id")):
        with pytest.raises(ManifestError, match=why):
            parse(bad)


def test_an_app_says_which_panes_it_shows_and_those_it_lost_close(core, monkeypatch):
    """loupe, thread 5179 [6170]: a force-quit app is back within the grace, so its old panes would stay open.
    Its panes_held names what it shows; its token's other panes close, any just opened spared."""
    c = core["c"]
    listed = lambda: {p["id"]["value"]                                                              # noqa: E731
                      for p in c.get("/v1/workspaces/ws_1/panes", headers=core["james"]).json().get("panes", [])}
    with stream(c, core["mac"], NODE) as node, stream(c, core["james"], APP) as app:
        kept, lost = opened(core, node, app), opened(core, node, app)
        app.send_json({"t": "panes_held", "ids": []})          # both just opened: spared (their opens may cross it)
        assert listed() == {kept, lost}
        monkeypatch.setattr(panes, "HELD_GRACE", 0)
        app.send_json({"t": "panes_held", "ids": "not a list"})   # malformed: nothing happens
        app.send_json({"t": "panes_held", "ids": [kept, "pane_x"]})
        assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": lost, "op": "close", "reason": "app let go"}
        eventually(lambda: listed() == {kept})
        # another person's app can't close James's panes
        with stream(c, core["editor"], APP) as other:
            other.send_json({"t": "panes_held", "ids": []})
            eventually(lambda: listed() == {kept})


def test_each_pane_is_timed_from_its_open_to_its_first_content(core, monkeypatch):
    """Panes are meant to be fast (James, thread 5179 [5216]): otel's pointman.pane.ready, once a pane."""
    from messageboard.server import otel

    timed = []
    monkeypatch.setattr(otel, "pane_filled", lambda ext, pane, seconds: timed.append((ext, pane, seconds)))
    c = core["c"]
    with stream(c, core["mac"], NODE) as node, stream(c, core["james"], APP) as app:
        pid = opened(core, node, app)                     # opened, then its first set
        node.send_json({"t": "pane", "id": pid, "seq": 1, "op": "set", "blocks": BLOCKS})
        assert next_of(app, "pane")["seq"] == 1
    assert len(timed) == 1 and timed[0][:2] == ("github", "view") and 0 <= timed[0][2] < 30
