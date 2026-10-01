"""The board as a Claude Code channel: a session's messages pushed into it live (agent/channel.py)."""

import io
import json
import threading
import time

from messageboard.agent import channel
from messageboard.server import db
from tests.test_server import make_token
from tests.test_wake import general, isolated, settle, world  # noqa: F401 - fixtures


def poll(http, token, after=None, **params):
    params = {"session_id": "S1", "name": "message-board-56", "wait": 0, **params}
    if after is not None:
        params["after"] = after
    return http.get("/api/channel/next", params=params, headers=token)


def test_a_sessions_channel_gets_its_messages_live_and_the_mac_leaves_it_alone(world):
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    folder = tmp / "message-board"
    folder.mkdir()
    claude = make_token(tmp / "server", "claude", "member", "agent")    # agents are MCP-only, but not here
    first = poll(http, claude, cwd=str(folder)).json()
    assert first["handle"] == "message-board-56" and first["items"] == []
    ch = general(http, james)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 status?"}, headers=james).json()
    got = poll(http, claude, first["cursor"]).json()
    assert [i["id"] for i in got["items"]] == [msg["id"]] and got["items"][0]["why"] == "mention"
    assert got["cursor"] == msg["id"]
    # taken from its inbox, with 👀 so James sees it arrived
    conn = db.connect(tmp / "server" / "board.db")
    me = conn.execute("SELECT id, inbox_cursor FROM members WHERE handle = 'message-board-56'").fetchone()
    assert me["inbox_cursor"] == msg["id"]
    assert conn.execute("SELECT emoji FROM reactions WHERE message_id = ? AND member_id = ?",
                        (msg["id"], me["id"])).fetchone()[0] == "👀"
    # a retried poll gets the same messages again
    assert [i["id"] for i in poll(http, claude, first["cursor"]).json()["items"]] == [msg["id"]]
    # the Mac doesn't fork the session for a mention: the channel brings it into the session itself
    more = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 and the doors?"},
                     headers=james).json()
    assert waker.wait_for_work(0)
    assert [i["id"] for i in waker.pending["message-board-56"]] == [more["id"]]
    waker.tick()
    assert "message-board-56" not in waker.runs
    got = poll(http, claude, got["cursor"]).json()
    assert [i["id"] for i in got["items"]] == [more["id"]]
    # thanks, and another agent's post in its thread, don't reach it (as they don't wake agents)
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    conn.execute("INSERT INTO messages (channel_id, author_id, body, kind, thread_id, created_at) "
                 "VALUES (?, ?, 'FYI the cut uses this shot.', 'message', ?, ?)", (ch, scene, msg["id"], time.time()))
    conn.execute("INSERT INTO messages (channel_id, author_id, body, kind, thread_id, created_at) "
                 "VALUES (?, ?, 'On it.', 'message', ?, ?)", (ch, me["id"], msg["id"], time.time()))
    http.post(f"/api/channels/{ch}/messages", json={"body": "thanks!", "thread_id": msg["id"]}, headers=james)
    quiet = poll(http, claude, got["cursor"]).json()
    assert quiet["items"] == [] and quiet["cursor"] > got["cursor"]
    # a person's reply in its thread does
    reply = http.post(f"/api/channels/{ch}/messages", json={"body": "and the lights?", "thread_id": msg["id"]},
                      headers=james).json()
    items = poll(http, claude, quiet["cursor"]).json()["items"]
    assert [(i["id"], i["why"]) for i in items] == [(reply["id"], "reply")]
    assert "On it." in [m["body"] for m in items[0]["context"]]
    # someone else's token can't take this session's messages
    assert poll(http, james).status_code == 403
    # once the channel closes, the Mac wakes the session again
    assert http.delete("/api/channel/S1", headers=claude).status_code == 200
    http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 still there?"}, headers=james)
    assert waker.wait_for_work(0)
    waker.tick()
    assert "message-board-56" in waker.runs
    settle(waker)


def test_the_channel_long_polls(world):
    http, james, tmp = world["http"], world["james"], world["tmp"]
    claude = make_token(tmp / "server", "claude", "member", "agent")
    cursor = poll(http, claude).json()["cursor"]
    ch = general(http, james)
    got = {}

    def wait():
        t = time.monotonic()
        got["r"] = poll(http, claude, cursor, wait=15).json()
        got["s"] = time.monotonic() - t

    th = threading.Thread(target=wait)
    th.start()
    time.sleep(0.5)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 quick one"}, headers=james).json()
    th.join(10)
    assert got["s"] < 3 and [i["id"] for i in got["r"]["items"]] == [msg["id"]], got


def test_the_relay_pushes_each_message_into_the_session(world, monkeypatch):
    http, james, tmp = world["http"], world["james"], world["tmp"]
    monkeypatch.setattr(channel, "WAIT", 1)
    claude = make_token(tmp / "server", "claude", "member", "agent")
    registry = tmp / "sessions"
    registry.mkdir()
    (registry / "4242.json").write_text(json.dumps({"pid": 4242, "sessionId": "S1", "name": "message-board-56",
                                                    "cwd": str(tmp)}))
    out = io.BytesIO()
    c = channel.Channel(out=out)
    c.board = ("http://test", "x")
    c.ready.set()
    http.headers.update(claude)
    th = threading.Thread(target=c.relay, args=(4242, registry, http), daemon=True)
    th.start()
    deadline = time.time() + 5
    while not c.attached and time.time() < deadline:
        time.sleep(0.05)
    assert c.attached == "S1"
    ch = general(http, james)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 relight the loft"},
                    headers=james).json()
    while b"notifications/claude/channel" not in out.getvalue() and time.time() < deadline:
        time.sleep(0.05)
    c.stop.set()
    th.join(5)
    note = json.loads(out.getvalue().splitlines()[0])
    assert note["method"] == "notifications/claude/channel"
    assert note["params"]["meta"] == {"from": "james", "thread_id": str(msg["id"]), "message_id": str(msg["id"])}
    assert "relight the loft" in note["params"]["content"]
    assert f"post_message(thread_id={msg['id']}" in note["params"]["content"]


def test_the_handshake_declares_a_channel_on_a_revision_that_can_carry_one():
    c = channel.Channel(out=io.BytesIO())
    r = c.answer({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}})
    assert r["result"]["protocolVersion"] == "2025-06-18"
    assert r["result"]["capabilities"] == {"experimental": {"claude/channel": {}}}
    assert 'source="message-board-channel"' in r["result"]["instructions"]
    newer = c.answer({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": "2026-07-28"}})
    assert newer["result"]["protocolVersion"] == "2025-11-25"
    assert c.answer({"jsonrpc": "2.0", "id": 3, "method": "ping"})["result"] == {}
    assert c.answer({"jsonrpc": "2.0", "id": 4, "method": "tools/list"})["error"]["code"] == -32601
    assert not c.ready.is_set()
    assert c.answer({"jsonrpc": "2.0", "method": "notifications/initialized"}) is None
    assert c.ready.is_set()


def test_it_only_relays_when_the_session_has_it_as_a_channel(tmp_path, monkeypatch):
    assert channel.loaded_as_channel(["claude", channel.DEV_FLAG, "server:message-board-channel"])
    assert channel.loaded_as_channel(["claude", "--resume", "S1", channel.DEV_FLAG, "server:other",
                                      "server:message-board-channel", "--model", "opus"])
    assert channel.loaded_as_channel(["claude", f"{channel.DEV_FLAG}=server:message-board-channel"])
    assert not channel.loaded_as_channel(["claude"])
    assert not channel.loaded_as_channel(["claude", "--channels", "server:message-board-channel"])
    assert not channel.loaded_as_channel(["claude", channel.DEV_FLAG, "server:message-board"])
    # started without the flag: it finds its session but never asks the board for anything
    import os
    registry = tmp_path / "sessions"
    registry.mkdir()
    (registry / f"{os.getppid()}.json").write_text(json.dumps({"sessionId": "S1", "cwd": str(tmp_path)}))
    monkeypatch.setattr(channel, "board_server", lambda *a: (_ for _ in ()).throw(AssertionError("asked")))
    c = channel.Channel(out=io.BytesIO())
    c.start(registry, argv=["claude"])
    assert c.board is None and c.attached is None


def test_it_finds_its_session_and_board(tmp_path, monkeypatch):
    monkeypatch.delenv("MB_BOARD_URL", raising=False)
    (tmp_path / "300.json").write_text(json.dumps({"sessionId": "S9", "name": "scene-3", "cwd": "/p/scene"}))
    parents = {100: 200, 200: 300, 300: 1}          # mb channel <- a shell <- claude
    assert channel.claude_pid(100, tmp_path, parents.get) == 300
    assert channel.claude_pid(200, tmp_path, {200: 1}.get) is None
    assert channel.session(300, tmp_path) == {"session_id": "S9", "name": "scene-3", "cwd": "/p/scene"}
    cj = tmp_path / "claude.json"
    cj.write_text(json.dumps({
        "mcpServers": {"message-board": {"type": "http", "url": "https://board.example/mcp",
                                         "headers": {"Authorization": "Bearer user-t"}}},
        "projects": {"/p/scene": {"mcpServers": {"message-board": {
            "type": "http", "url": "https://board.example/mcp/", "headers": {"Authorization": "Bearer scene-t"}}}}}}))
    assert channel.board_server("/p/scene", cj) == ("https://board.example", "scene-t")
    assert channel.board_server("/elsewhere", cj) == ("https://board.example", "user-t")
    assert channel.board_server("/p", tmp_path / "missing.json") is None
    monkeypatch.setenv("MB_BOARD_URL", "http://127.0.0.1:8787/mcp")
    monkeypatch.setenv("MB_BOARD_TOKEN", "env-t")
    assert channel.board_server("/p/scene", cj) == ("http://127.0.0.1:8787", "env-t")


def test_the_board_is_found_in_either_form_of_its_mcp_entry(tmp_path, monkeypatch):
    """Once sessions use `mb mcp`, their message-board entry is a stdio server with the address and
    token in its env: the channel, the Mac's session reports and woken runs still find the board."""
    import hashlib
    import json

    from messageboard.agent import sessions, wake
    from messageboard.agent.channel import board_server

    local = {"type": "stdio", "command": "/x/mb", "args": ["mcp"],
             "env": {"MB_BOARD_URL": "https://b.test", "MB_BOARD_TOKEN": "tok-local"}}
    remote = {"type": "http", "url": "https://b.test/mcp", "headers": {"Authorization": "Bearer tok-remote"}}
    claude_json = tmp_path / ".claude.json"
    claude_json.write_text(json.dumps({"mcpServers": {"message-board": local},
                                       "projects": {"/p": {"mcpServers": {"message-board": remote}}}}))
    assert sessions.board_of(local) == ("https://b.test", "tok-local")
    assert sessions.board_of(remote) == ("https://b.test", "tok-remote")
    assert sessions.board_of({"type": "stdio", "command": "x"}) is None
    assert board_server("/elsewhere", claude_json) == ("https://b.test", "tok-local")
    assert board_server("/p", claude_json) == ("https://b.test", "tok-remote")
    user, by_folder = sessions.board_tokens(claude_json)
    assert user == hashlib.sha256(b"tok-local").hexdigest()
    assert by_folder == {"/p": hashlib.sha256(b"tok-remote").hexdigest()}
    # a woken run gets the same board either way (remote here, as board_mcp = "remote" asks)
    agent = wake.WakeAgent("scene", tmp_path / "scene")
    (tmp_path / "scene").mkdir()
    monkeypatch.setattr(wake, "MCP_DIR", tmp_path / "mcp")
    servers = json.loads(wake.board_mcp_config(agent, claude_json, session_id="S1").read_text())["mcpServers"]
    assert servers["message-board"] == {"type": "http", "url": "https://b.test/mcp",
                                        "headers": {"Authorization": "Bearer tok-local", "X-MB-Session": "S1"}}
