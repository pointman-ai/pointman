"""The stream (docs/dev/stream.md): one WebSocket per node; calls are core's own API carried over it,
and jobs from the request log come down it as commands."""

import time
from contextlib import contextmanager

import pytest
from fastapi.testclient import TestClient
from starlette.websockets import WebSocketDisconnect

from messageboard.server.app import create_app
from tests.test_server import make_token

HELLO = {"t": "hello", "protocol": 1, "node": "studio-rs", "machine": "studio", "version": "0.1.0",
         "kinds": ["node_ping"]}


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        yield {"c": c, "mac": make_token(tmp_path, "mac", "agent"), "james": make_token(tmp_path, "james", "admin"),
               "scene": make_token(tmp_path, "scene", "member", "agent"), "data": tmp_path}


@contextmanager
def connect(c, headers, hello=HELLO):
    with c.websocket_connect("/v1/stream", headers=headers) as ws:
        ws.send_json(hello)
        yield ws, ws.receive_json()


def replies(ws, n):
    """The next n replies, by call id (they can come in any order)."""
    out = {}
    while len(out) < n:
        m = ws.receive_json()
        if m["t"] == "reply":
            out[m["id"]] = m
    return out


def test_off_unless_switched_on(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.delenv("MB_STREAM", raising=False)
    with TestClient(create_app(tmp_path)) as c:
        with pytest.raises(Exception):
            with c.websocket_connect("/v1/stream", headers=make_token(tmp_path, "mac", "agent")):
                pass


def test_only_a_node_token_opens_it_and_hello_comes_first(core):
    c = core["c"]
    for headers in ({}, {"Authorization": "Bearer nope"}, core["scene"], core["james"]):   # none, unknown, an agent's, a person's
        with pytest.raises(WebSocketDisconnect):
            with c.websocket_connect("/v1/stream", headers=headers):
                pass
    with connect(c, core["mac"]) as (ws, welcome):
        assert welcome == {"t": "welcome", "protocol": 1, "core": welcome["core"], "node": "studio-rs", "ping": 20}
    with connect(c, core["mac"], {**HELLO, "protocol": 99}) as (ws, err):
        assert err["t"] == "error" and "protocol" in err["error"]
        with pytest.raises(WebSocketDisconnect):
            ws.receive_json()


def test_calls_are_core_api_with_the_streams_token(core):
    c = core["c"]
    with connect(c, core["mac"]) as (ws, _):
        ws.send_json({"t": "call", "id": 1, "method": "POST", "path": "/api/agent/heartbeat",
                      "body": {"info": {"hostname": "studio", "version": "0.1.0"}}})
        ws.send_json({"t": "call", "id": 2, "method": "GET", "path": "/api/status"})
        ws.send_json({"t": "call", "id": 3, "method": "GET", "path": "/api/requests/999999"})
        ws.send_json({"t": "call", "id": 4, "method": "GET", "path": "https://elsewhere/api/status"})
        got = replies(ws, 4)
        assert got[1]["status"] == 200
        assert got[2]["status"] == 200 and got[2]["body"]["agents"][0]["name"] == "mac"   # the heartbeat landed
        assert got[3]["status"] in (404, 405)
        assert got[4]["status"] == 400
        # another member's token in a call is that member's call, as over HTTPS
        ws.send_json({"t": "call", "id": 5, "method": "GET", "path": "/api/status",
                      "headers": {"Authorization": core["scene"]["Authorization"]}})
        assert replies(ws, 1)[5]["status"] == 403          # an agent's token can't use the REST API


def test_a_slow_call_holds_up_nothing(core):
    c = core["c"]
    with connect(c, core["mac"]) as (ws, _):
        t0 = time.monotonic()
        ws.send_json({"t": "call", "id": "slow", "method": "GET", "path": "/api/agent/next",
                      "query": {"after": "x", "wait": 3}})
        ws.send_json({"t": "call", "id": "slow2", "method": "GET", "path": "/api/agent/next",
                      "query": {"wait": 3}})
        ws.send_json({"t": "call", "id": "quick", "method": "GET", "path": "/api/status"})
        first = ws.receive_json()
        assert first["id"] in ("quick", "slow") and time.monotonic() - t0 < 2.5


def test_tool_calls_reach_mcp_as_the_sessions_own(core):
    c = core["c"]
    with connect(c, core["mac"]) as (ws, _):
        mcp = {"authorization": core["scene"]["Authorization"], "accept": "application/json, text/event-stream"}
        ws.send_json({"t": "call", "id": 1, "method": "POST", "path": "/mcp", "headers": mcp,
                      "body": {"jsonrpc": "2.0", "id": 1, "method": "initialize",
                               "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                                          "clientInfo": {"name": "test", "version": "0"}}}})
        ws.send_json({"t": "call", "id": 2, "method": "POST", "path": "/mcp", "headers": mcp,
                      "body": {"jsonrpc": "2.0", "id": 2, "method": "tools/list"}})
        got = replies(ws, 2)
        assert got[1]["status"] == 200 and got[1]["body"]["result"]["serverInfo"]
        names = {t["name"] for t in got[2]["body"]["result"]["tools"]}
        assert {"post_message", "check_inbox"} <= names
        ws.send_json({"t": "call", "id": 3, "method": "POST", "path": "/mcp", "headers": mcp,
                      "body": {"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                               "params": {"name": "whoami", "arguments": {}}}})
        text = replies(ws, 1)[3]["body"]["result"]["content"][0]["text"]
        assert "stream.internal" not in text and "testserver" in text   # the address the node used


def test_jobs_come_down_as_commands_and_survive_a_reconnect(core):
    c, james = core["c"], core["james"]
    with connect(c, core["mac"]) as (ws, _):
        rid = c.post("/api/requests", headers=james, json={"kind": "node_ping", "params": {"n": 1}}).json()["id"]
        cmd = ws.receive_json()
        assert cmd == {"t": "command", "id": rid, "kind": "node_ping", "params": {"n": 1}, "machine": None,
                       "created_at": cmd["created_at"]}
        assert c.get("/api/requests", headers=james, params={"status": "running"}).json()[0]["id"] == rid
    with connect(c, core["mac"]) as (ws, _):
        again = ws.receive_json()
        assert again["t"] == "command" and again["id"] == rid      # sent again, not lost
        ws.send_json({"t": "call", "id": 1, "method": "PATCH", "path": f"/api/requests/{rid}",
                      "body": {"status": "done", "message": "pong", "result": {"node": "studio-rs"}}})
        assert replies(ws, 1)[1]["status"] == 200
        done = [r for r in c.get("/api/requests", headers=james).json() if r["id"] == rid][0]
        assert done["status"] == "done" and done["result"] == {"node": "studio-rs"}


def test_a_node_takes_only_its_kinds_and_its_machine(core):
    c, james = core["c"], core["james"]
    with connect(c, core["mac"], {**HELLO, "kinds": []}) as (ws, _):
        c.post("/api/requests", headers=james, json={"kind": "node_ping", "params": {}})
        ws.send_json({"t": "call", "id": 1, "method": "GET", "path": "/api/status"})
        assert ws.receive_json()["t"] == "reply"          # no command came first: it takes nothing
    queued = c.get("/api/requests", headers=james, params={"status": "queued"}).json()
    assert [r["kind"] for r in queued] == ["node_ping"]


def test_nodes_lists_both_kinds(core):
    c, james = core["c"], core["james"]
    c.post("/api/agent/heartbeat", headers=core["mac"], json={"info": {"hostname": "studio", "version": "0.1.0"}})
    with connect(c, core["mac"]) as (ws, _):
        nodes = c.get("/api/nodes", headers=james).json()
        by = {n["via"]: n for n in nodes}
        assert by["stream"]["node"] == "studio-rs" and by["stream"]["kinds"] == ["node_ping"] and by["stream"]["online"]
        assert by["http"]["machine"] == "studio" and by["http"]["kinds"] is None and by["http"]["online"]
    time.sleep(0.2)
    assert [n["via"] for n in c.get("/api/nodes", headers=james).json()] == ["http"]


def test_a_kind_a_stream_node_takes_is_its_alone_on_its_machine(core):
    """The Python node on the same machine stops getting a kind once a stream node there takes it."""
    c, james, mac = core["c"], core["james"], core["mac"]
    claim = {"kinds": ["node_ping"], "machine": "studio"}
    with connect(c, mac, {**HELLO, "kinds": ["node_ping"]}) as (ws, _):
        rid = c.post("/api/requests", headers=james, json={"kind": "node_ping", "params": {}}).json()["id"]
        assert ws.receive_json()["id"] == rid             # the stream node got it
        c.post("/api/requests", headers=james, json={"kind": "node_ping", "params": {}})
        assert ws.receive_json()["t"] == "command"
        assert c.post("/api/requests/claim", headers=mac, json=claim).json() is None   # not the Python node
        # another machine's Python node is unaffected (the stream node is studio's)
        c.post("/api/requests", headers=james, json={"kind": "publish", "params": {}})
        got = c.post("/api/requests/claim", headers=mac, json={"kinds": ["publish"], "machine": "laptop"}).json()
        assert got["kind"] == "publish"
    time.sleep(0.2)
    rid3 = c.post("/api/requests", headers=james, json={"kind": "node_ping", "params": {}}).json()["id"]
    assert c.post("/api/requests/claim", headers=mac, json=claim).json()["id"] == rid3   # gone: the Python node's again


def test_a_node_can_change_what_it_takes_and_hears_of_cancels(core):
    c, james = core["c"], core["james"]
    with connect(c, core["mac"], {**HELLO, "kinds": []}) as (ws, _):
        rid = c.post("/api/requests", headers=james, json={"kind": "node_ping", "params": {}}).json()["id"]
        ws.send_json({"t": "update", "kinds": ["node_ping"], "extensions": [{"id": "resolve", "version": "1",
                                                                             "state": "running"}]})
        assert ws.receive_json()["id"] == rid                       # an extension started: its jobs come
        node = [n for n in c.get("/api/nodes", headers=james).json() if n["via"] == "stream"][0]
        assert node["extensions"] == [{"id": "resolve", "version": "1", "state": "running"}]
        c.patch(f"/api/requests/{rid}", headers=james, json={"status": "cancelled"})
        assert ws.receive_json() == {"t": "cancel", "id": rid}      # the phone cancelled it: stop


def test_a_machine_whose_node_is_on_the_stream_is_there_to_reseal(core):
    """The Python node says it's online with heartbeats; a node on the stream instead counts while it
    takes reseals, so a secret only it holds can still go to another machine."""
    from messageboard.server import db, vault

    conn = db.connect(core["data"] / "board.db")
    assert not vault.online(conn, "studio")
    with connect(core["c"], core["mac"], {**HELLO, "kinds": ["secret_reseal"]}) as (ws, _):
        assert vault.online(conn, "studio") and not vault.online(conn, "laptop")
    time.sleep(0.2)
    assert not vault.online(conn, "studio")
