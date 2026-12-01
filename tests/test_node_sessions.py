"""Agents live in the node (MB-418, #pm-agents thread 8162): with MB_NODE_SESSIONS_ONLY, core takes the Claude Code
sessions a node started (its agents' resident sessions and runs) and no others, and names none automatically. A
session elsewhere is moved in with `pointman agents move`: registered with its session id, resumed by the node in
a terminal of its own and reported as resident, it's its agent over the stream and on its channel. Off, core is
as it was."""

import hashlib
import threading
import time
from contextlib import contextmanager

import pytest
from fastapi.testclient import TestClient

from messageboard.server import agent_moves, board, db, mcp_tools, names, sessions
from messageboard.server.admin import hash_token
from messageboard.server.app import create_app
from tests.fake_waker import open_run
from tests.test_board import call, channel_id, mcp
from tests.test_server import make_token
from tests.stream_wire import opened
from tests.test_typed_mcp import line

LINE = ("This session wasn't started by a Pointman node, so the board doesn't take it: end it, then "
        "run `pointman agents move {}` on its machine to bring it in.")
HELLO = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.1.0", "kinds": [],
         "harnesses": [{"id": "claude", "version": "", "how": "cask"}]}


W = "/v1/workspaces/ws_1"
MACHINES = ("studio", "mini", "nixos")
STUDIO_M, MINI_M, NIXOS_M = {}, {}, {}           # each test's: {id, name} as an answer names it (made)


def made(conn) -> None:
    """The machines these tests name, as core has heard of them (TYPES-19's machines), so a request can name each
    (TYPES-20); STUDIO_M, MINI_M and NIXOS_M hold this board's."""
    with db.transaction(conn):
        for ref, name in zip((STUDIO_M, MINI_M, NIXOS_M), MACHINES):
            ref.clear()
            ref.update(id=f"machine_{names.machine_number(conn, name)}", name=name)


def register(c, headers, handle, **body):
    """RegisterAgent: the agent where it runs (machine, folder, and the rest as the request has them)."""
    return c.post(f"{W}/agents/{handle}:register", headers=headers, json=body)


def requester(got: dict) -> str:
    """Who asked for a job, by handle (from Linked)."""
    handles = {m["id"]: m["handle"] for m in got.get("linked", {}).get("members", [])}
    return handles[got["job"]["requestedBy"]["id"]]


def audited(c, headers) -> list[dict]:
    """The workspace's audit, newest first."""
    return c.get(f"{W}/auditEvents", headers=headers, params={"limit": 200}).json()["auditEvents"]


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.delenv("MB_NODE_SESSIONS_ONLY", raising=False)
    monkeypatch.setattr(mcp_tools, "REPORT_WAIT", 0.3)
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "agent")
        james = make_token(tmp_path, "james", "member", "human")
        claude = make_token(tmp_path, "claude", "member", "agent")      # a shared token, as the user-scope one is
        scene = make_token(tmp_path, "scene", "member", "agent")        # an agent with a token of its own
        conn = db.connect(tmp_path / "board.db")
        made(conn)
        yield {"c": c, "data": tmp_path, "conn": conn, "mac": mac, "james": james, "claude": claude, "scene": scene,
               "claude_id": member_id(conn, "claude")}
        conn.close()


def member_id(conn, handle):
    return conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]


def members(conn):
    return conn.execute("SELECT COUNT(*) FROM members").fetchone()[0]


def token(headers):
    return headers["Authorization"].split()[1]


def claude_code(c, headers, tool="get_me", tool_use_id="toolu_1", **args):
    """A Claude Code call: its tool-use id in _meta."""
    out = mcp(c, headers, "tools/call", {"name": tool, "arguments": args,
                                         "_meta": {"claudecode/toolUseId": tool_use_id}})["result"]
    return "\n".join(x.get("text", "") for x in out["content"]), out.get("isError", False)


def named_session(conn, parent_id, session_id="S-spark", name="nvim-5", handle="spark-triage") -> int:
    """A session outside the node on a shared token that chose its name (as spark-triage did in James's own
    terminal), from before the switch."""
    mid = sessions.create(conn, session_id, parent_id, name, "/Users/j/spark", "studio", "idle")
    if handle:
        board.rename(conn, mid, handle)
    return mid


@contextmanager
def node(c, headers, hello=HELLO):
    with opened(c, headers) as ws:
        ws.send_json(hello)
        assert ws.receive_json()["t"] == "welcome"
        yield ws


def over(ws, cid, method, path, body, headers=None) -> dict:
    """A call over the node's stream, and its reply."""
    ws.send_json({"t": "call", "id": cid, "method": method, "path": path, "body": body, **({"headers": headers}
                                                                                         if headers else {})})
    while True:
        m = ws.receive_json()
        if m["t"] == "reply" and m["id"] == cid:
            return m


def test_a_claude_code_session_no_node_started_is_refused(core, monkeypatch):
    c, conn, claude, mac = core["c"], core["conn"], core["claude"], core["mac"]
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)       # a machine there to ask, were it asked
    out = named_session(conn, core["claude_id"], "S-out", "acta-23", handle=None)   # named automatically, before
    monkeypatch.setenv("MB_NODE_SESSIONS_ONLY", "1")
    before = members(conn)

    # a session that doesn't say which it is (outside the node, nothing sets X-MB-Session): not looked up
    text, err = claude_code(c, claude)
    assert err and LINE.format("<name>") in text
    # one that does, with a member: under its handle; reading too, and vouched for by a node or not
    text, err = claude_code(c, {**claude, "X-MB-Session": "S-out"}, "list_channels")
    assert err and LINE.format("acta-23") in text
    text, err = claude_code(c, {**claude, "X-MB-Session": "S-out", "X-MB-Node": token(mac)}, "create_channel",
                            name="Hi", blocks=["hello"])
    assert err and LINE.format("acta-23") in text
    assert not conn.execute("SELECT COUNT(*) FROM messages WHERE author_id = ?", (out,)).fetchone()[0]
    assert conn.execute("SELECT COUNT(*) FROM session_lookups").fetchone()[0] == 0     # no lookup
    assert members(conn) == before                                                    # no member made

    # what isn't Claude Code (Codex, scripts) is its token's member, as before
    text, err = call(c, claude, "get_me")
    assert not err and line(text, "handle") == "claude"
    # a person's own token speaks as them, wherever
    text, err = claude_code(c, core["james"])
    assert not err and line(text, "handle") == "james"
    # a run core started (its node runs it): its agent, as before
    general = channel_id(c, core["james"], "general")
    post = c.post(f"/api/channels/{general}/messages", headers=core["james"], json={"body": "@scene hi"}).json()
    open_run(core["data"], "scene", post["id"], "R1")
    text, err = claude_code(c, {**core["scene"], "X-MB-Session": "R1"})
    assert not err and line(text, "handle") == "scene", text

    # off: as before, it's looked up (no machine online now, so a call that speaks for someone waits for one)
    monkeypatch.setenv("MB_NODE_SESSIONS_ONLY", "0")
    conn.execute("UPDATE agents SET last_seen = 0")
    text, err = claude_code(c, claude)   # get_me: whose session it is, so not @claude's answer
    assert err and "no machine's agent is online" in text and "pointman agents move" not in text
    text, err = claude_code(c, claude, "get_channel", channel=f"ch_{general}")   # a read about no one: answered
    assert not err and line(text, "name") == "general", text


def test_a_session_just_moved_in_is_taken_once_its_node_reports_it(core, monkeypatch):
    """`pointman agents move` resumes the session, which can call the board before its node's next resident
    report: the call waits briefly (REPORT_WAIT) for it."""
    c, conn, claude, mac = core["c"], core["conn"], core["claude"], core["mac"]
    monkeypatch.setattr(mcp_tools, "REPORT_WAIT", 8)
    monkeypatch.setenv("MB_NODE_SESSIONS_ONLY", "1")
    named_session(conn, core["claude_id"])
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S-spark", "name": "nvim-5", "cwd": "/Users/j/spark", "status": "idle",
         "token_hash": hash_token(token(claude))}]})
    report = {"machine": "studio", "sessions": [{"handle": "spark-triage", "state": "idle", "session_id": "S-spark"}]}
    later = threading.Timer(0.5, lambda: c.post("/api/agent/resident", headers=mac, json=report))
    later.start()
    started = time.monotonic()
    text, err = claude_code(c, {**claude, "X-MB-Session": "S-spark", "X-MB-Node": token(mac)})
    later.join()
    assert not err and line(text, "handle") == "spark-triage", text
    assert 0.4 < time.monotonic() - started < 8


def test_no_session_is_named_automatically(core, monkeypatch):
    c, conn, claude, mac, cid = core["c"], core["conn"], core["claude"], core["mac"], core["claude_id"]
    old = named_session(conn, cid, "S-old", "notes-4f", handle=None)
    monkeypatch.setenv("MB_NODE_SESSIONS_ONLY", "1")
    before = members(conn)
    # the machine reports a session on the board's token: no member for it (it was made one, before)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S-new", "name": "acta-23", "cwd": "/Users/j/x", "status": "idle",
         "token_hash": hash_token(token(claude))}]})
    assert members(conn) == before
    assert conn.execute("SELECT status FROM machine_sessions WHERE session_id = 'S-new'").fetchone()[0] == "idle"
    # a lookup's answer, or a channel: none made either; a session's member from before is still itself
    assert sessions.member_for(conn, "S-new", cid, "studio") is None
    assert sessions.attach(conn, "S-new", cid, "acta-23", "/Users/j/x", time.time() + 60) is None
    assert members(conn) == before
    assert sessions.member_for(conn, "S-old", cid, "studio") == old
    assert sessions.attach(conn, "S-old", cid, "notes-4f", "/Users/j/notes", time.time() + 60) == old

    # off: the report makes it a member, as before
    monkeypatch.setenv("MB_NODE_SESSIONS_ONLY", "")
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S-new", "name": "acta-23", "cwd": "/Users/j/x", "status": "idle",
         "token_hash": hash_token(token(claude))}]})
    assert conn.execute("SELECT handle FROM members WHERE session_id = 'S-new'").fetchone()[0] == "acta-23"


def test_the_channel_refuses_a_session_no_node_started(core, monkeypatch):
    c, conn, claude, scene = core["c"], core["conn"], core["claude"], core["scene"]
    named_session(conn, core["claude_id"], "S-out", "acta-23", handle=None)
    monkeypatch.setenv("MB_NODE_SESSIONS_ONLY", "1")
    before = members(conn)
    r = c.get("/api/channel/next", headers=claude, params={"session_id": "S-out", "name": "acta-23", "wait": 0, "proto": 2})
    assert r.status_code == 403 and r.json()["detail"] == LINE.format("acta-23")
    # the node's alias (the channel's), with /v1's errors
    r = c.get("/v1/node/channel/next", headers=claude, params={"session_id": "S-none", "name": "x", "wait": 0, "proto": 2})
    assert r.status_code == 403 and r.json()["error"]["message"] == LINE.format("<name>")
    assert members(conn) == before
    assert conn.execute("SELECT COUNT(*) FROM members WHERE channel_until IS NOT NULL").fetchone()[0] == 0

    # an agent's run's session (core started it): its channel is taken, as the agent
    general = channel_id(c, core["james"], "general")
    post = c.post(f"/api/channels/{general}/messages", headers=core["james"], json={"body": "@scene hi"}).json()
    open_run(core["data"], "scene", post["id"], "R1")
    r = c.get("/v1/node/channel/next", headers=scene, params={"session_id": "R1", "name": "board @scene", "wait": 0, "proto": 2})
    assert r.status_code == 200 and r.json()["handle"] == "scene"

    # off: as before, a session of its own
    monkeypatch.setenv("MB_NODE_SESSIONS_ONLY", "off")
    r = c.get("/v1/node/channel/next", headers=claude, params={"session_id": "S-none", "name": "scratch", "wait": 0, "proto": 2})
    assert r.status_code == 200 and r.json()["handle"] == "scratch"


def test_a_registration_with_a_session_checks_it_and_keeps_it(core):
    """`move` registers the agent as the person with the session it's moving in: refused when the name is another
    session's (the wrong pane), else kept as the agent's one session, which core's wakes resume."""
    c, conn, james = core["c"], core["conn"], core["james"]
    mid = named_session(conn, core["claude_id"])
    body = {"machine": STUDIO_M, "folder": "/Users/j/spark", "harness": {"id": "claude"}, "resident": True}
    r = register(c, james, "spark-triage", **body, sessionId="S-other")
    assert r.status_code == 409 and r.json()["error"]["message"] == "@spark-triage is session S-spark, not S-other"
    assert conn.execute("SELECT COUNT(*) FROM agent_settings WHERE member_id = ?", (mid,)).fetchone()[0] == 0
    assert conn.execute("SELECT COUNT(*) FROM agent_sessions").fetchone()[0] == 0

    r = register(c, james, "spark-triage", **body, sessionId="S-spark")
    assert r.status_code == 200, r.text
    a = r.json()["agent"]
    assert (a["handle"], a["machine"], a["folder"], a["harness"], a["resident"]) == \
        ("spark-triage", STUDIO_M, "/Users/j/spark", {"id": "claude"}, True)
    assert conn.execute("""SELECT s.session_id FROM agent_sessions s JOIN members m ON m.id = s.member_id
                           WHERE m.handle = 'spark-triage'""").fetchone()[0] == "S-spark"
    detail = conn.execute("SELECT detail FROM audit WHERE action = 'agent.settings' ORDER BY id DESC LIMIT 1"
                          ).fetchone()[0]
    assert "S-spark" in detail

    # an agent with a token of its own is no session's member: its session is kept
    r = register(c, james, "scene", **{**body, "folder": "/Users/j/scene"}, sessionId="S-scene")
    assert r.status_code == 200, r.text
    assert conn.execute("""SELECT s.session_id FROM agent_sessions s JOIN members m ON m.id = s.member_id
                           WHERE m.handle = 'scene'""").fetchone()[0] == "S-scene"
    # with none, as before
    assert register(c, james, "spark-triage", **body).status_code == 200


@pytest.mark.parametrize("only", ["0", "1"])
def test_a_resident_session_is_its_agents_with_no_run(core, monkeypatch, only):
    """A session its node reports as an agent's resident session is that agent's, on the agent's token or its
    parent's, with no run and nothing kept for it: `move` resumes one with no run, and a session's id changes on
    /clear. Its calls, its lookups and its channel are the agent's, never a member of its own; another token's
    calls aren't."""
    monkeypatch.setenv("MB_NODE_SESSIONS_ONLY", only)
    c, conn, claude, mac, cid = core["c"], core["conn"], core["claude"], core["mac"], core["claude_id"]
    movetest = make_token(core["data"], "movetest", "member", "agent")
    move_id = member_id(conn, "movetest")
    spark = named_session(conn, cid)                                       # its member is session S-spark
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    # the node's reports: the user-scope token's hash for both, as its machine's Claude config has it
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": sid, "name": "board", "cwd": "/Users/j/x", "status": "idle",
         "token_hash": hash_token(token(claude))} for sid in ("S-move", "S-spark2")]})
    c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": [
        {"handle": "movetest", "state": "idle", "session_id": "S-move"},
        {"handle": "spark-triage", "state": "idle", "session_id": "S-spark2"}]})       # (after a /clear)
    before = members(conn)

    for headers, sid, want in ((movetest, "S-move", "movetest"), (claude, "S-spark2", "spark-triage")):
        text, err = claude_code(c, {**headers, "X-MB-Session": sid, "X-MB-Node": token(mac)}, "create_channel",
                                name=f"From {want}", blocks=["hi"])
        assert not err, text
        assert conn.execute("SELECT m.handle FROM messages p JOIN members m ON m.id = p.author_id "
                            "ORDER BY p.id DESC LIMIT 1").fetchone()[0] == want
        assert sessions.member_for(conn, sid, member_id(conn, "claude" if want == "spark-triage" else want),
                                   "studio") == member_id(conn, want)
        got = c.get("/v1/node/channel/next", headers=headers, params={"session_id": sid, "name": "board", "wait": 0, "proto": 2})
        assert got.status_code == 200 and got.json()["handle"] == want, got.text
        assert conn.execute("SELECT channel_until FROM members WHERE handle = ?", (want,)).fetchone()[0] > time.time()
        assert c.delete(f"/v1/node/channel/{sid}", headers=headers).status_code == 200
        assert conn.execute("SELECT channel_until FROM members WHERE handle = ?", (want,)).fetchone()[0] is None
    assert members(conn) == before                                  # nobody new, @movetest's token isn't shared
    assert conn.execute("SELECT COUNT(*) FROM members WHERE parent_id = ?", (move_id,)).fetchone()[0] == 0
    assert conn.execute("SELECT COUNT(*) FROM session_lookups").fetchone()[0] == 0
    assert spark == member_id(conn, "spark-triage")

    # another token's call with that session isn't the agent's
    text, err = claude_code(c, {**core["scene"], "X-MB-Session": "S-move", "X-MB-Node": token(mac)})
    assert not err and line(text, "handle") == "scene", text
    assert sessions.member_for(conn, "S-move", member_id(conn, "scene"), "studio") != move_id
    assert sessions.resident_member(conn, "S-move", member_id(conn, "scene")) is None


MOVED = {"spark-triage": "S-spark",     # a session's member on the shared token
         "movetest": "S-move"}           # an agent with a token of its own


@pytest.mark.parametrize("only", ["0", "1"])
@pytest.mark.parametrize("who", list(MOVED))
def test_a_moved_session_is_its_agent_over_the_stream_and_on_its_channel(core, monkeypatch, only, who):
    """The path `move` takes, end to end: the agent is registered with its session as the person; the node resumes
    that session in a terminal of its own (MB_TOKEN the agent's token, else the shared user-scope one; MB_SESSION
    its id) and reports it; then its channel attaches to the agent, not a member of its own, and its calls through
    the node's relay are the agent's. For spark-triage (a session's member on the shared token) and an agent with
    a token of its own, with the switch on and off."""
    monkeypatch.setenv("MB_NODE_SESSIONS_ONLY", only)
    c, conn, claude, mac, james = core["c"], core["conn"], core["claude"], core["mac"], core["james"]
    sid = MOVED[who]
    if who == "spark-triage":
        mid = named_session(conn, core["claude_id"])
        headers = claude
    else:
        headers = make_token(core["data"], who, "member", "agent")
        mid = member_id(conn, who)
    general = channel_id(c, james, "general")
    board.post(conn, int(general), mid, "triaged")

    r = register(c, james, who, machine=STUDIO_M, folder="/Users/j/spark", harness={"id": "claude"},
                 resident=True, sessionId=sid)
    assert r.status_code == 200, r.text
    before = members(conn)
    relay = {"Authorization": headers["Authorization"], "X-MB-Session": sid,
             "Accept": "application/json, text/event-stream", "Content-Type": "application/json",
             "MCP-Protocol-Version": "2025-06-18"}

    def tool(ws, cid, which, **args):
        r = over(ws, cid, "POST", "/mcp", {"jsonrpc": "2.0", "id": cid, "method": "tools/call", "params": {
            "name": which, "arguments": args, "_meta": {"claudecode/toolUseId": f"toolu_{cid}"}}}, relay)
        assert r["status"] == 200, r
        out = r["body"]["result"]
        return "\n".join(x.get("text", "") for x in out["content"]), out.get("isError", False)

    with node(c, mac) as ws:
        # the node's reports: its machine's sessions (with the user-scope token's hash, as its Claude config has
        # it), and the session it resumed as the agent's resident one
        assert over(ws, 1, "POST", "/v1/node/agent/sessions", {"machine": "studio", "sessions": [
            {"session_id": sid, "name": "nvim-5", "cwd": "/Users/j/spark", "status": "idle",
             "token_hash": hash_token(token(claude))}]})["status"] == 200
        assert over(ws, 2, "POST", "/v1/node/agent/resident", {"machine": "studio", "sessions": [
            {"handle": who, "state": "idle", "session_id": sid}]})["status"] == 200
        # its channel (pointman-agent-channel, on the same token) starts with it
        got = c.get("/v1/node/channel/next", headers=headers, params={"session_id": sid, "name": "nvim-5", "wait": 0, "proto": 2})
        assert got.status_code == 200 and got.json()["handle"] == who, got.text
        text, err = tool(ws, 3, "get_me")
        assert not err and line(text, "handle") == who, text
        text, err = tool(ws, 4, "create_channel", name="Moved", blocks=["in the node now"])
        assert not err, text
    ch = int(line(text, "id").removeprefix("ch_"))
    assert conn.execute("""SELECT m.handle FROM messages p JOIN members m ON m.id = p.author_id WHERE p.channel_id = ?
                           ORDER BY p.id LIMIT 1""", (ch,)).fetchone()[0] == who
    assert conn.execute("SELECT channel_until FROM members WHERE id = ?", (mid,)).fetchone()[0] > time.time()
    assert members(conn) == before                               # no member of its own, nor any other
    assert conn.execute("SELECT COUNT(*) FROM session_lookups").fetchone()[0] == 0     # never looked up


@pytest.mark.parametrize("registered_with_session", [True, False])
def test_a_moved_agent_put_away_before_any_post_resumes_its_own_conversation(tmp_path, monkeypatch,
                                                                            registered_with_session):
    """Core resumes a closed resident agent's one session (agent_sessions). A moved one has no run, so it's kept
    from the registration's session_id, else from its node's resident report: put away idle before any post, its
    next wake resumes that conversation, not a new one. A report from another machine doesn't change it."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setenv("MB_CORE_WAKES", "1")
    hello = {**HELLO, "kinds": ["agent.wake", "agent.prompt", "agent.stop"]}
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "agent")
        james = make_token(tmp_path, "james", "member", "human")
        make_token(tmp_path, "movetest", "member", "agent")
        conn = db.connect(tmp_path / "board.db")
        made(conn)
        body = {"machine": STUDIO_M, "folder": "/Users/j/movetest", "harness": {"id": "claude"}, "resident": True}
        if registered_with_session:
            body["sessionId"] = "S-move"
        assert register(c, james, "movetest", **body).status_code == 200
        kept = lambda: [tuple(r) for r in conn.execute("""SELECT m.handle, s.session_id FROM agent_sessions s
                                                          JOIN members m ON m.id = s.member_id""")]  # noqa: E731
        assert kept() == ([("movetest", "S-move")] if registered_with_session else [])
        general = channel_id(c, james, "general")
        with opened(c, mac) as ws:
            ws.send_json(hello)
            assert ws.receive_json()["t"] == "welcome"
            # the node resumed it and reports it open, then puts it away idle, before anyone posts for it
            c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": [
                {"handle": "movetest", "state": "idle", "session_id": "S-move"}]})
            assert kept() == [("movetest", "S-move")]
            c.post("/api/agent/resident", headers=mac, json={"machine": "laptop", "sessions": [
                {"handle": "movetest", "state": "idle", "session_id": "S-elsewhere"}]})
            assert kept() == [("movetest", "S-move")]            # not its machine
            c.post("/api/agent/resident", headers=mac, json={"machine": "laptop", "sessions": []})
            c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": []})
            c.post(f"/api/channels/{general}/messages", headers=james, json={"body": "warming up"})
            time.sleep(0.3)
            c.post(f"/api/channels/{general}/messages", headers=james, json={"body": "@movetest still there?"})
            deadline = time.time() + 5
            while time.time() < deadline:
                m = ws.receive_json()
                if m["t"] == "command":
                    break
            assert m["t"] == "command" and m["kind"] == "agent.wake", m
            assert m["params"]["handle"] == "movetest"
            assert m["params"]["session"] == {"id": "S-move", "how": "resume"}
        conn.close()


def channel_in_flight(core):
    """@scene's own session (a run of it) with its channel open: (its member id, the cursor its poll waits after,
    and a function that waits until the next poll has attached)."""
    c, conn, james, scene = core["c"], core["conn"], core["james"], core["scene"]
    general = channel_id(c, james, "general")
    post = c.post(f"/api/channels/{general}/messages", headers=james, json={"body": "@scene hi"}).json()
    open_run(core["data"], "scene", post["id"], "R1", taken_through=post["id"])     # as a wake takes what it's given
    start = c.get("/api/channel/next", headers=scene, params={"session_id": "R1", "wait": 0, "proto": 2}).json()
    scene_id = member_id(conn, "scene")
    conn.execute("UPDATE members SET channel_until = NULL WHERE id = ?", (scene_id,))

    def attached():
        deadline = time.monotonic() + 5
        while not sessions.attached(conn, scene_id):
            assert time.monotonic() < deadline, "the poll never attached"
            time.sleep(0.05)
    return scene_id, start["cursor"], attached


def not_taken(core, scene_id, post_id):
    """Still in its inbox (the cursor short of it, no 👀 from it), where the waker finds it."""
    conn = core["conn"]
    assert (conn.execute("SELECT inbox_cursor FROM members WHERE id = ?", (scene_id,)).fetchone()[0] or 0) < post_id
    assert conn.execute("SELECT COUNT(*) FROM reactions WHERE message_id = ? AND member_id = ?",
                        (post_id, scene_id)).fetchone()[0] == 0
    assert post_id in [r["id"] for r, _ in board.inbox(conn, scene_id, since=post_id - 1, limit=50)]


def test_a_channels_poll_takes_nothing_once_its_channel_has_closed(core):
    """The poll in flight when a session exits took the next post, which then went nowhere: a resident session put
    away lost the first post after it (nodemove, thread 8162 [8196]). Once its channel's closed, the poll stops
    and the post stays in the agent's inbox for the waker."""
    c, james, scene = core["c"], core["james"], core["scene"]
    scene_id, cursor, attached = channel_in_flight(core)
    got = {}
    poll = threading.Thread(target=lambda: got.update(r=c.get("/api/channel/next", headers=scene, params={
        "session_id": "R1", "after": cursor, "wait": 10, "proto": 2})))
    started = time.monotonic()
    poll.start()
    attached()
    assert c.delete("/api/channel/R1", headers=scene).status_code == 200
    general = channel_id(c, james, "general")
    dm = c.post(f"/api/channels/{general}/messages", headers=james, json={"body": "@scene still there?"}).json()
    poll.join(timeout=15)
    assert got["r"].status_code == 200 and got["r"].json()["items"] == [], got["r"].text
    assert time.monotonic() - started < 8                 # it stopped at the post, not at the end of its wait
    not_taken(core, scene_id, dm["id"])


def test_a_channels_poll_takes_nothing_once_its_client_has_gone(core):
    """The same when the client's gone but the channel never said so (killed with its session): the poll sees the
    disconnect before it takes anything."""
    import json

    import anyio

    c, james, scene = core["c"], core["james"], core["scene"]
    scene_id, cursor, attached = channel_in_flight(core)
    holder = {}                                # the client's going, made on the app's loop

    async def poll():
        holder["gone"] = gone_event = anyio.Event()
        first, sent = [True], []

        async def receive():
            if first[0]:
                first[0] = False
                return {"type": "http.request", "body": b"", "more_body": False}
            if not gone_event.is_set():     # (is_disconnected looks without waiting: no await once it's gone)
                await gone_event.wait()
            return {"type": "http.disconnect"}

        async def send(message):
            sent.append(message)

        await c.app({"type": "http", "asgi": {"version": "3.0"}, "http_version": "1.1", "method": "GET",
                     "scheme": "http", "path": "/api/channel/next", "raw_path": b"/api/channel/next", "root_path": "",
                     "query_string": f"session_id=R1&after={cursor}&wait=10&proto=2".encode(),
                     "headers": [(b"host", b"testserver"), (b"authorization", scene["Authorization"].encode())],
                     "client": ("testclient", 50000), "server": ("testserver", 80),
                     "state": dict(getattr(c, "app_state", {}))}, receive, send)
        return sent

    started = time.monotonic()
    done = c.portal.start_task_soon(poll)
    attached()
    c.portal.call(holder["gone"].set)                       # the session's process is gone, its channel with it
    general = channel_id(c, james, "general")
    dm = c.post(f"/api/channels/{general}/messages", headers=james, json={"body": "@scene still there?"}).json()
    sent = done.result(timeout=15)
    body = json.loads(b"".join(m.get("body", b"") for m in sent if m["type"] == "http.response.body"))
    assert body["items"] == [], body
    assert time.monotonic() - started < 8
    not_taken(core, scene_id, dm["id"])


def test_an_agents_session_says_which_conversation_it_is_and_where(core):
    """`pointman agents move <name>` asks core which conversation the agent is (GET …/agents/{handle}/session):
    a session's member's own, else the one core keeps for it, else its newest run's; its folder and machine from
    the registry, else the member, else where that session's machine reports it; and whether it's open now. Each
    is null when core doesn't know it; 404 only for a handle that isn't an agent of the workspace."""
    c, conn, james, mac, cid = core["c"], core["conn"], core["james"], core["mac"], core["claude_id"]
    url = W + "/agents/{}/session"
    asked = lambda handle: c.get(url.format(handle), headers=james)    # noqa: E731

    def session(handle) -> dict:
        """GetAgentSession's session, as the CLI reads it: its agent's handle, and each part or None."""
        r = asked(handle)
        assert r.status_code == 200, r.text
        got = r.json()["session"]
        (agent,) = r.json()["linked"]["members"]
        assert agent["id"] == got["agent"]["id"]
        return {"handle": agent["handle"], "session_id": got.get("sessionId"), "folder": got.get("folder"),
                "machine": got.get("machine", {}).get("name"), "open": got.get("open")}

    # owners and admins, through an app
    olive = make_token(core["data"], "olive", "member", "human")
    for who in (core["scene"], mac, olive):
        assert c.get(url.format("scene"), headers=who).status_code == 403
    assert asked("nobody").status_code == 404
    assert asked("james").status_code == 404                         # a person, not an agent

    # an agent core knows nothing of yet: just its handle
    assert session("scene") == {"handle": "scene", "session_id": None, "folder": None, "machine": None, "open": None}
    # spark-triage: a session's member (not registered) is its own session, in its own folder, closed now
    named_session(conn, cid)
    assert session("spark-triage") == {"handle": "spark-triage", "session_id": "S-spark",
                                       "folder": "/Users/j/spark", "machine": "studio", "open": False}
    # open while its machine reports it open; the registry's folder and machine first, once registered
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S-spark", "name": "nvim-5", "cwd": "/Users/j/spark", "status": "busy"}]})
    assert session("spark-triage")["open"] is True
    assert register(c, james, "spark-triage", machine=MINI_M, folder="~/spark").status_code == 200
    got = session("spark-triage")
    assert (got["session_id"], got["folder"], got["machine"], got["open"]) == ("S-spark", "~/spark", "mini", True)

    # an agent with a token of its own: its newest run's session, else the one core keeps for it
    general = channel_id(c, james, "general")
    for n, sid in enumerate(("R-old", "R-new")):
        post = c.post(f"/api/channels/{general}/messages", headers=james, json={"body": f"@scene {n}"}).json()
        open_run(core["data"], "scene", post["id"], sid)
    assert session("scene")["session_id"] == "R-new"
    conn.execute("""INSERT INTO agent_sessions (member_id, session_id, created_at)
                    SELECT id, 'S-kept', 0 FROM members WHERE handle = 'scene'""")
    # where it runs, as its machine reports that session; open as its node's resident session too
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S-kept", "name": "scene", "cwd": "/Users/j/scene", "status": "closed"}]})
    assert session("scene") == {"handle": "scene", "session_id": "S-kept", "folder": "/Users/j/scene",
                                "machine": "studio", "open": False}
    c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": [
        {"handle": "scene", "state": "idle", "session_id": "S-kept"}]})
    assert session("scene")["open"] is True


MOVER = {**HELLO, "kinds": ["agents.move"]}       # a node that moves agents in for core (#board-eng [9487])


def command(ws) -> dict:
    """The next job core gives the node."""
    while (m := ws.receive_json())["t"] != "command":
        pass
    return m


def test_a_move_from_another_machine_is_a_job_for_its_node(core):
    """`pointman agents move` on any machine (#board-eng [9487]): core makes an `agents.move` job for the machine that
    runs the agent (the one named, else the one core knows for its session), with its session, folder and settings,
    and that machine's node moves it in and registers it with the job. Refused when core knows no machine, or no
    node there takes `agents.move`; the CLI follows the job, which isn't hidden."""
    c, conn, james, mac, cid = core["c"], core["conn"], core["james"], core["mac"], core["claude_id"]
    url = W + "/agents/{}:move"
    move = lambda handle, **body: c.post(url.format(handle), headers=james, json=body)    # noqa: E731
    said = lambda r: r.json()["error"]["message"]                                         # noqa: E731

    # owners and admins, through an app
    olive = make_token(core["data"], "olive", "member", "human")
    for who in (core["scene"], mac, olive):
        assert c.post(url.format("scene"), headers=who, json={}).status_code == 403
    assert move("nobody").status_code == 404
    assert move("james").status_code == 404                          # a person, not an agent
    # core knows no machine for scene: name one
    r = move("scene")
    assert r.status_code == 409 and said(r) == "core doesn't know which machine runs @scene: name it with --from"
    # spark-triage's session is on studio, whose node isn't connected, or is older and doesn't take agents.move
    named_session(conn, cid)
    gone = "studio's node isn't connected, or doesn't take agents.move: update it (`pointman upgrade` there)"
    r = move("spark-triage")
    assert r.status_code == 409 and said(r) == gone
    with node(c, mac):
        assert said(move("spark-triage")) == gone
    with node(c, mac, MOVER) as ws:
        assert said(move("spark-triage", fromMachine=NIXOS_M)).startswith("nixos's node isn't connected")
        r = move("spark-triage")
        assert r.status_code == 200, r.text
        job = r.json()["job"]
        assert (job["kind"], job["machine"], requester(r.json())) == ("agents.move", STUDIO_M, "james")
        # core's session and folder for it, and the defaults for the settings of one that isn't registered
        spark = {"id": f"mem_{member_id(conn, 'spark-triage')}", "name": "spark-triage"}     # both halves
        assert job["params"] == {"agentsMove": {"agent": spark, "sessionId": "S-spark",
                                                "folder": "/Users/j/spark", "dryRun": False, "mcp": "TOOLS_BOARD"}}
        jid = int(job["id"].split("_")[1])
        cmd = command(ws)
        assert (cmd["id"], cmd["kind"], cmd["params"]["handle"]) == (jid, "agents.move", "spark-triage")
        # the CLI follows it: the node on the stream took it
        got = c.get(f"{W}/jobs/{job['id']}", headers=james).json()["job"]
        assert (got["kind"], got["state"]) == ("agents.move", "STATE_RUNNING")
        taker = next(n for n in c.get(f"{W}/nodes", headers=james).json()["nodes"] if n["id"] == got["takenBy"]["id"])
        assert taker["machine"] == STUDIO_M and taker["via"] == "VIA_STREAM"
        # the node moved it in (in the folder it found) and registers it with the job, as james
        r = c.put("/v1/node/agents/spark-triage/registration", headers=mac,
                  json={"job": jid, "machine": "studio", "folder": "~/spark", "harness": "claude", "resident": True,
                        "session_id": "S-spark"})
        assert r.status_code == 200, r.text
        assert (r.json()["machine"], r.json()["folder"], r.json()["resident"], r.json()["updated_by"]) == \
            ("studio", "~/spark", True, "james")
    audit = audited(c, james)
    assert [a["action"] for a in audit[:2]] == ["agent.settings", "agent.move"]
    assert audit[0]["detail"]["job"] == jid and audit[1]["detail"] == {"handle": "spark-triage", "machine": "studio",
                                                                       "job": jid, "dry_run": False}

    # scene, registered on mini with its settings, moved from the machine named; `signed` passes unchanged
    assert register(c, james, "scene", machine=MINI_M, folder="~/scene", model="opus").status_code == 200
    assert c.patch(f"{W}/agents/scene", headers=james,
                   json={"changes": {"permissions": ["Bash(ls:*)"]}}).status_code == 200
    assert c.post(f"{W}/agents/scene/extensions:grant", headers=james, json={"name": "claude.ai Linear"}).status_code == 200
    signed = {"device": "1A2B-3C4D-5E6F-7A8B", "payload": '{"op":"agents.move"}', "signature": "c2ln"}
    with node(c, mac, MOVER):
        r = move("scene", fromMachine=STUDIO_M, dryRun=True, signed=signed)
    assert r.status_code == 200, r.text
    params = r.json()["job"]["params"]["agentsMove"]
    assert r.json()["job"]["machine"] == STUDIO_M and params["dryRun"] is True and params["signed"] == signed
    assert (params["folder"], params["model"], params["mcp"], params["mcpServers"], params["permissions"]) == \
        ("~/scene", "opus", "TOOLS_BOARD", ["claude.ai Linear"], ["Bash(ls:*)"])
    # only this route makes one: not a member's job
    r = c.post(f"{W}/jobs", headers=james, json={"job": {"kind": "agents.move", "machine": STUDIO_M,
                                                        "params": {"agentsMove": {"agent": {"name": "scene"}}}}})
    assert r.status_code == 400


def test_a_node_registers_only_the_agent_its_move_job_names(core):
    """PUT /v1/node/agents/{handle}/registration with an `agents.move` job: only the job's handle, in whatever
    folder the node found (it checks its own allowlist), never a dry run's, only while this node is doing it, and
    only an owner's or admin's job. Its session is checked as any registration's is."""
    c, conn, mac, cid = core["c"], core["conn"], core["mac"], core["claude_id"]
    named_session(conn, cid)
    make_token(core["data"], "olive", "member", "human")
    james_id, olive_id = member_id(conn, "james"), member_id(conn, "olive")

    def job(by: int, status: str = "running", handle: str = "spark-triage", dry_run: bool = False) -> int:
        t = time.time()
        return conn.execute(f"""INSERT INTO requests (kind, params, status, created_by, claimed_by, member_id, machine_id,
                               workspace_id, created_at, updated_at)
                               VALUES ('agents.move', ?, ?, 'x', 'mac', ?, {names.machine_number(conn, 'studio')}, 1, ?, ?) RETURNING id""",
                            (db.dumps({"handle": handle, "session_id": "S-spark", "folder": "/Users/j/spark",
                                       "dry_run": dry_run}), status, by, t, t)).fetchone()[0]

    def put(handle: str, j: int, **over):
        body = {"job": j, "machine": "studio", "folder": "~/agents/spark", "resident": True, "session_id": "S-spark",
                **over}
        return c.put(f"/v1/node/agents/{handle}/registration", json=body, headers=mac)

    mine = job(james_id)
    r = put("scene", mine)                                                # not the handle it moves
    assert r.status_code == 403 and r.json()["error"]["message"] == f"job {mine} moves @spark-triage, not @scene"
    assert put("spark-triage", job(james_id, dry_run=True)).status_code == 403      # a dry run registers nothing
    assert put("spark-triage", job(james_id, status="queued")).status_code == 403   # not one it's doing
    assert put("spark-triage", job(olive_id)).status_code == 403                    # olive isn't an owner or admin
    assert put("spark-triage", mine, session_id="S-other").status_code == 409       # another session's member
    r = put("spark-triage", mine)
    assert r.status_code == 200, r.text
    assert (r.json()["folder"], r.json()["updated_by"]) == ("~/agents/spark", "james")


NIXOS = {**HELLO, "node": "nixos-rs", "machine": "nixos", "kinds": ["agents.move"]}
NIXOS_KEY = "bml4b3Mtc2VhbGluZy1rZXktMzItYnl0ZXMtbG9uZyE="    # 32 bytes, base64: what secrets are sealed to


def approved_key(conn, machine="nixos", key=NIXOS_KEY):
    conn.execute("""INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key)
                    VALUES (?, ?, ?, 0, ?)""", (names.machine_number(conn, machine), key, machine, key))


def jobs(conn) -> list[dict]:
    return [{**dict(r), "params": db.loads(r["params"], {}), "result": db.loads(r["result"])}
            for r in conn.execute("SELECT *, (SELECT name FROM machines WHERE id = requests.machine_id) AS machine FROM requests WHERE kind = 'agents.move' ORDER BY id")]


# where studio's node offers a sealed conversation: its iroh endpoint (node/src/moveoffer.rs)
OFFER = {"iroh": "5e" * 32, "relay": "https://euc1-1.relay.n0.iroh.link./", "addrs": ["192.168.1.20:41641"]}


def finish(c, headers, job_id: int, status: str = "done", **result):
    r = c.patch(f"/api/requests/{job_id}", headers=headers, json={"status": status, **({"result": result}
                                                                                        if result else {})})
    assert r.status_code == 200, r.text


def test_a_move_to_another_machine_is_two_jobs_one_after_the_other(core):
    """`pointman agents move spark-triage --node nixos` (#board-eng [9510], [9519]): job 1 for studio's node, with
    nixos's key, ends the session and offers the conversation sealed to it over iroh; once it's done, in the same
    transaction, job 2 for nixos's node, with that offer, fetches it from studio's, takes it in and registers the
    agent there. Job 1's result names job 2 (`next`); job 1 never registers; core wakes the agent nowhere until
    both are over."""
    from messageboard.server import agent_moves
    c, conn, james, mac, cid = core["c"], core["conn"], core["james"], core["mac"], core["claude_id"]
    nixos = make_token(core["data"], "nixos", "agent")
    named_session(conn, cid)
    url = f"{W}/agents/spark-triage:move"
    said = lambda r: (r.status_code, r.json()["error"]["message"])     # noqa: E731
    nixos_ = {"toMachine": NIXOS_M}

    with node(c, mac, MOVER) as studio:
        # nixos's node isn't there; then it is, but nixos has no approved key to seal to
        assert said(c.post(url, headers=james, json=nixos_)) == (409, (
            "nixos's node isn't connected, or doesn't take agents.move: update it (`pointman upgrade` there)"))
        with node(c, nixos, NIXOS):
            assert said(c.post(url, headers=james, json=nixos_)) == (409, (
                "nixos has no approved key to seal the conversation to: approve it (`pointman machine approve "
                "nixos`)"))
        # a folder is for another machine's: on its own, an agent stays in its folder
        assert c.post(url, headers=james, json={"folder": "~/spark"}).status_code == 400
        approved_key(conn)
        with node(c, nixos, NIXOS) as there:
            r = c.post(url, headers=james, json={**nixos_, "folder": "~/spark"})
            assert r.status_code == 200, r.text
            one = r.json()["job"]
            j1 = int(one["id"].split("_")[1])
            assert (one["machine"], requester(r.json())) == (STUDIO_M, "james")
            spark = {"id": f"mem_{member_id(conn, 'spark-triage')}", "name": "spark-triage"}
            assert one["params"] == {"agentsMove": {
                "agent": spark, "sessionId": "S-spark", "folder": "/Users/j/spark", "dryRun": False,
                "mcp": "TOOLS_BOARD", "to": NIXOS_M, "toKey": NIXOS_KEY, "toFolder": "~/spark"}}
            assert command(studio)["id"] == j1
            assert agent_moves.moving(conn) == {"spark-triage"}         # no wakes from here on
            # job 1 never registers: nixos's node does, with job 2
            r = c.put("/v1/node/agents/spark-triage/registration", headers=mac,
                      json={"job": j1, "machine": "studio", "folder": "/Users/j/spark"})
            assert r.status_code == 403 and "sends @spark-triage on to nixos" in r.json()["error"]["message"]

            # studio's node ends it and offers the conversation, sealed, over iroh (core never has it); job 1
            # done makes job 2 at once
            sealed = b"age-encryption.org/v1 ... the conversation, sealed to nixos"
            sha = hashlib.sha256(sealed).hexdigest()
            finish(c, mac, j1, sealed=sha, size=len(sealed), offer=OFFER, folder="/Users/j/spark", home="/Users/j",
                   session_id="S-spark")
            first, second = jobs(conn)
            assert first["status"] == "done" and first["result"]["next"] == f"job_{second['id']}"
            assert first["result"]["sealed"] == sha                    # what the node said is kept
            assert (second["machine"], second["created_by"], second["member_id"], second["status"]) == \
                ("nixos", "james", first["member_id"], "queued")
            p = second["params"]
            assert p["conversation"] == {"sha256": sha, "size": len(sealed), **OFFER}
            assert {k: v for k, v in p.items() if k != "conversation"} == {
                "handle": "spark-triage", "session_id": "S-spark", "folder": "~/spark", "dry_run": False,
                "model": None, "mcp": "board", "mcp_servers": [], "mcp_records": [], "permissions": [],
                "signed": None, "from": "studio", "from_folder": "/Users/j/spark", "from_home": "/Users/j"}
            # the CLI follows both
            got = c.get(f"{W}/jobs/{one['id']}", headers=james).json()["job"]
            assert got["result"]["agentsMove"]["next"] == {"id": f"job_{second['id']}"}
            assert c.get(f"{W}/jobs/job_{second['id']}", headers=james).json()["job"]["machine"] == NIXOS_M
            assert command(there)["id"] == second["id"]
            assert agent_moves.moving(conn) == {"spark-triage"}         # still none while job 2 runs

            r = c.put("/v1/node/agents/spark-triage/registration", headers=nixos,
                      json={"job": second["id"], "machine": "nixos", "folder": "/home/j/spark", "resident": True,
                            "session_id": "S-spark"})
            assert r.status_code == 200, r.text
            assert (r.json()["machine"], r.json()["folder"], r.json()["updated_by"]) == ("nixos", "/home/j/spark",
                                                                                       "james")
            finish(c, nixos, second["id"])
            assert agent_moves.moving(conn) == set()
    audit = audited(c, james)
    move = next(a for a in audit if a["action"] == "agent.move")
    assert move["detail"] == {"handle": "spark-triage", "machine": "studio", "to": "nixos", "job": j1,
                              "dry_run": False}


def test_no_second_job_unless_the_first_sent_the_conversation(core):
    """Job 1 failed, or done without a sealed conversation it offers: no job 2, and the agent stays where it was
    (the second is failed, saying why). A dry run chains with no conversation: nixos's node says what it would do."""
    from messageboard.server import agent_moves
    c, conn, james, mac, cid = core["c"], core["conn"], core["james"], core["mac"], core["claude_id"]
    nixos = make_token(core["data"], "nixos", "agent")
    named_session(conn, cid)
    approved_key(conn)
    url = f"{W}/agents/spark-triage:move"

    def move(**body) -> int:
        with node(c, mac, MOVER), node(c, nixos, NIXOS):
            r = c.post(url, headers=james, json={"toMachine": NIXOS_M, **body})
        assert r.status_code == 200, r.text
        return int(r.json()["job"]["id"].split("_")[1])

    failed = move()
    c.patch(f"/api/requests/{failed}", headers=mac, json={"status": "running"})
    finish(c, mac, failed, "failed")
    nothing = move()
    finish(c, mac, nothing, folder="/Users/j/spark")                    # done, but sent nothing
    missing = move()
    finish(c, mac, missing, sealed="ab" * 32, size=9, folder="/Users/j/spark")  # not offered
    sizeless = move()
    finish(c, mac, sizeless, sealed="ab" * 32, offer=OFFER, folder="/Users/j/spark")
    stranger = move()
    finish(c, mac, stranger, sealed="ab" * 32, size=9, offer={**OFFER, "iroh": "not an id"})
    assert [(j["id"], j["status"], j["result"] and j["result"].get("next")) for j in jobs(conn)] == \
        [(j, "failed", None) for j in (failed, nothing, missing, sizeless, stranger)]
    said = {j["id"]: j["message"] for j in jobs(conn)}
    assert said[nothing] == ("@spark-triage not moved to nixos: its result has no sealed conversation (sealed: its "
                             "sha256)")
    not_offered = (f"@spark-triage not moved to nixos: the sealed conversation {'ab' * 6}… isn't offered (offer: its "
                   "node's iroh ID, relay, addrs)")
    assert said[missing] == said[stranger] == not_offered
    assert said[sizeless] == "@spark-triage not moved to nixos: its result doesn't say the sealed conversation's size"
    assert agent_moves.moving(conn) == set()

    dry = move(dryRun=True)
    finish(c, mac, dry, folder="/Users/j/spark", home="/Users/j")
    second = jobs(conn)[-1]
    assert (second["machine"], second["params"]["dry_run"], second["params"]["conversation"],
            second["params"]["from_home"]) == ("nixos", True, None, "/Users/j")
    assert jobs(conn)[-2]["result"]["next"] == f"job_{second['id']}"


@pytest.mark.both_cores     # CancelJob: the Rust core passes a move's job 2 to Python (agent_moves.ended)
def test_a_failed_second_job_resumes_the_agent_where_it_was(core):
    """Job 2 fails or is cancelled (James, #board-eng [9753]: a failed move leaves the agent running where it was):
    core queues job 3 for the machine it came from, a move within that machine, which resumes it in its node from
    its own copy of the conversation (its node ended it for job 1). Once per job 2; never after a dry run."""
    c, conn, james, mac, cid = core["c"], core["conn"], core["james"], core["mac"], core["claude_id"]
    nixos = make_token(core["data"], "nixos", "agent")
    named_session(conn, cid)
    approved_key(conn)

    def second_job(dry_run: bool = False) -> int:
        with node(c, mac, MOVER), node(c, nixos, NIXOS) as there:
            r = c.post(f"{W}/agents/spark-triage:move", headers=james,
                       json={"toMachine": NIXOS_M, "dryRun": dry_run})
            assert r.status_code == 200, r.text
            sealed = f"the conversation {dry_run}".encode()
            sha = hashlib.sha256(sealed).hexdigest()
            finish(c, mac, int(r.json()["job"]["id"].split("_")[1]), sealed=sha, size=len(sealed), offer=OFFER,
                   folder="/Users/j/spark", home="/Users/j", session_id="S-spark")
            return command(there)["id"]

    j2 = second_job()
    c.patch(f"/api/requests/{j2}", headers=nixos, json={"status": "running"})
    finish(c, nixos, j2, "failed")
    back = jobs(conn)[-1]
    assert (back["machine"], back["status"], back["created_by"]) == ("studio", "queued", "james")
    p = back["params"]
    assert (p["handle"], p["session_id"], p["folder"], p["back_from"], p["dry_run"]) == \
        ("spark-triage", "S-spark", "/Users/j/spark", j2, False)
    assert "to" not in p and "conversation" not in p                   # a move within studio
    finish(c, nixos, j2, "failed")                                      # told again: no second job 3
    job = conn.execute("SELECT *, (SELECT name FROM machines WHERE id = requests.machine_id) AS machine FROM requests WHERE id = ?", (j2,)).fetchone()
    agent_moves._back(conn, job, db.loads(job["params"], {}))           # nor when it's asked for again
    assert len([j for j in jobs(conn) if j["params"].get("back_from") == j2]) == 1

    j2 = second_job()                                                   # cancelled from the apps: the same
    r = c.post(f"{W}/jobs/job_{j2}:cancel", headers=james)
    assert r.status_code == 200 and r.headers["x-pointman-core"] == "python"    # Python's, whichever core it came to
    assert jobs(conn)[-1]["params"].get("back_from") == j2
    assert jobs(conn)[-1]["params"]["mcp_records"] == []                # the workspace's servers, sealed there

    j2 = second_job(dry_run=True)                                       # a dry run moved nothing: none
    finish(c, nixos, j2, "failed")
    assert jobs(conn)[-1]["id"] == j2


@pytest.mark.both_cores
def test_an_agent_with_its_own_token_gets_a_fresh_one_there(core):
    """scene has a token of its own: nixos's node takes a fresh one while job 2 runs (once), and scene's old
    tokens are revoked only once job 2 is done with scene registered there. If job 2 fails, is cancelled or ends
    without registering it, the fresh one goes and the old ones stay."""
    c, conn, james, mac = core["c"], core["conn"], core["james"], core["mac"]
    nixos = make_token(core["data"], "nixos", "agent")
    approved_key(conn)
    scene_id = member_id(conn, "scene")
    tokens = lambda: [r[0] for r in conn.execute(                                      # noqa: E731
        "SELECT name FROM tokens WHERE member_id = ? ORDER BY id", (scene_id,))]
    old = tokens()
    assert old

    def second_job(dry_run: bool = False) -> int:
        """scene moved from studio to nixos: job 1 done, and job 2 taken by nixos's node."""
        with node(c, mac, MOVER), node(c, nixos, NIXOS) as there:
            r = c.post(f"{W}/agents/scene:move", headers=james,
                       json={"fromMachine": STUDIO_M, "toMachine": NIXOS_M, "dryRun": dry_run})
            assert r.status_code == 200, r.text
            sealed = f"scene's conversation {dry_run}".encode()
            sha = hashlib.sha256(sealed).hexdigest()
            finish(c, mac, int(r.json()["job"]["id"].split("_")[1]), sealed=sha, size=len(sealed), offer=OFFER,
                   folder="/Users/j/scene", home="/Users/j")
            return command(there)["id"]

    def token(job_id, handle="scene", who=nixos):
        return c.get(f"/v1/node/agents/{handle}/token", params={"job": job_id}, headers=who)

    j2 = second_job()
    assert token(j2, who=mac).status_code == 403                       # not the node doing it
    assert token(j2, handle="spark-triage").status_code == 403          # not the agent it moves
    assert token(j2, who=james).status_code == 403                      # an app's token
    j1 = jobs(conn)[0]["id"]
    assert token(j1, who=mac).status_code == 403                        # job 1 takes none
    r = token(j2)
    assert r.status_code == 200, r.text
    fresh = r.json()["token"]
    assert c.get("/v1/me", headers={"Authorization": f"Bearer {fresh}"}).json()["me"]["handle"] == "scene"
    assert token(j2).status_code == 409                                 # once
    assert tokens() == [*old, f"move-scene-{j2}"]                       # the old ones still work meanwhile
    assert c.put("/v1/node/agents/scene/registration", headers=nixos,
                 json={"job": j2, "machine": "nixos", "folder": "/home/j/scene"}).status_code == 200
    finish(c, nixos, j2)
    assert tokens() == [f"move-scene-{j2}"]                             # done: only the fresh one is left

    # a move whose job 2 fails: the fresh token goes, and the one scene has stays
    j2 = second_job()
    assert token(j2).status_code == 200
    finish(c, nixos, j2, "failed")
    assert tokens() == [f"move-scene-{jobs(conn)[1]['id']}"]
    # done without registering it there (back on studio first): the same
    assert register(c, james, "scene", machine=STUDIO_M, folder="~/scene").status_code == 200
    j2 = second_job()
    assert token(j2).status_code == 200
    finish(c, nixos, j2)
    assert tokens() == [f"move-scene-{jobs(conn)[1]['id']}"]
    # cancelled from the apps: the same
    j2 = second_job()
    assert token(j2).status_code == 200
    assert c.post(f"{W}/jobs/job_{j2}:cancel", headers=james).status_code == 200
    assert tokens() == [f"move-scene-{jobs(conn)[1]['id']}"]
    # a dry run takes none
    assert token(second_job(dry_run=True)).status_code == 403
