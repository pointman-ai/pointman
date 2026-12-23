"""The stream (docs/dev/stream.md): one WebSocket per node; calls are core's own API carried over it,
and jobs from the request log come down it as commands. Protocol 2 (TYPES-12): every frame is stream.proto's, in the
standard JSON; the tests give and read them as the relays' dicts (tests/stream_wire.py)."""

import time
from contextlib import contextmanager

import httpx
import pytest
from fastapi.testclient import TestClient
from starlette.websockets import WebSocketDisconnect

from messageboard.server import stream
from messageboard.server.app import create_app
from tests import both_cores
from tests.stream_wire import Typed
from tests.test_server import make_token

pytestmark = pytest.mark.both_cores     # the stream opens on the Rust core too (tests/both_cores.py)

HELLO = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.1.0",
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
    with c.websocket_connect("/v1/stream", headers=headers) as raw:
        ws = Typed(raw)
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


def job(c, who, kind="node_ping", params=None) -> int:
    """A job asked for (createJob): its number, as the stream's frames carry it."""
    r = c.post("/v1/workspaces/ws_1/jobs", headers=who, json={"job": {"kind": kind, "params": params or {}}})
    assert r.status_code == 201, r.text
    return int(r.json()["job"]["id"].removeprefix("job_"))


def nodes(c, who) -> list[dict]:
    return c.get("/v1/workspaces/ws_1/nodes", headers=who).json().get("nodes", [])


def test_off_unless_switched_on(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.delenv("MB_STREAM", raising=False)
    with TestClient(create_app(tmp_path)) as c:
        with pytest.raises(Exception):
            with c.websocket_connect("/v1/stream", headers=make_token(tmp_path, "mac", "agent")):
                pass


def test_only_a_node_or_an_app_opens_it_and_hello_comes_first(core):
    c = core["c"]
    for headers in ({}, {"Authorization": "Bearer nope"}, core["scene"]):   # none, unknown, an agent's own
        with pytest.raises(WebSocketDisconnect):
            with c.websocket_connect("/v1/stream", headers=headers):
                pass
    with connect(c, core["mac"]) as (ws, welcome):
        assert welcome == {"t": "welcome", "protocol": 2, "core": welcome["core"], "node": "studio-rs", "ping": 20,
                           "pane_resume": 60, "term_resume": 60,
                           "machine": {"id": welcome["machine"]["id"], "name": "studio"}}  # both halves (TYPES-20)
        assert welcome["machine"]["id"].startswith("machine_")
    with connect(c, core["mac"], {**HELLO, "protocol": 99}) as (ws, err):
        assert err["t"] == "error" and "protocol" in err["error"]
        with pytest.raises(WebSocketDisconnect):
            ws.receive_json()


def test_a_hello_from_before_the_switch_is_told_why_in_the_shape_it_reads(core):
    """TYPES-12: a node or app on protocol 1 sends `{"t": "hello", …}`. It gets one frame it can read, in that shape,
    saying to update, and the stream closes; nothing else of today's JSON goes out."""
    c = core["c"]
    for headers, hello, said in (
            (core["mac"], {**HELLO, "protocol": 1}, stream.OUTDATED_NODE),
            (core["james"], {**APP, "protocol": 1}, stream.OUTDATED_APP)):
        with c.websocket_connect("/v1/stream", headers=headers) as ws:
            ws.send_json(hello)                            # raw: today's JSON, as a build before the switch sends it
            assert ws.receive_json() == {"t": "error", "error": said}
            with pytest.raises(WebSocketDisconnect):
                ws.receive_json()
    assert "pointman upgrade" in stream.OUTDATED_NODE and "update" in stream.OUTDATED_APP


def test_what_goes_on_the_wire_is_stream_protos_frames(core):
    """The raw wire, both ways, is a Frame in protobuf's standard JSON: the welcome's kind is its key, ids are
    messages, durations are text, a call's body and a reply's are JSON text kept as they were sent."""
    import json

    c = core["c"]
    with c.websocket_connect("/v1/stream", headers=core["mac"]) as ws:
        ws.send_text(json.dumps({"nodeHello": {"protocol": 2, "node": "studio-rs", "machine": {"name": "studio"},
                                               "version": "0.1.0", "offer": {"kinds": ["node_ping"]}}}))
        welcome = json.loads(ws.receive_text())
        assert welcome["nodeWelcome"]["protocol"] == 2 and welcome["nodeWelcome"]["ping"] == "20s"
        body = '{"info": {"hostname": "studio",   "version": "0.1.0"}}'       # spaces kept: it isn't read on the way
        ws.send_text(json.dumps({"call": {"id": "7", "method": "POST", "path": "/api/agent/heartbeat", "body": body}}))
        reply = json.loads(ws.receive_text())["reply"]
        assert reply["id"] == "7" and reply["status"] == 200 and json.loads(reply["body"])["ok"] is True


def test_calls_are_core_api_with_the_streams_token(core):
    c = core["c"]
    with connect(c, core["mac"]) as (ws, _):
        ws.send_json({"t": "call", "id": 1, "method": "POST", "path": "/api/agent/heartbeat",
                      "body": {"info": {"hostname": "studio", "version": "0.1.0"}}})
        got = replies(ws, 1)               # calls run side by side: the status after the heartbeat has landed
        ws.send_json({"t": "call", "id": 2, "method": "GET", "path": "/api/status"})
        ws.send_json({"t": "call", "id": 3, "method": "GET", "path": "/api/requests/999999"})
        ws.send_json({"t": "call", "id": 4, "method": "GET", "path": "https://elsewhere/api/status"})
        got.update(replies(ws, 3))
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
        ws.send_json({"t": "call", "id": 1, "method": "GET", "path": "/api/agent/next", "query": {"wait": 0}})
        etag = replies(ws, 1)[1]["body"]["etag"]
        t0 = time.monotonic()
        # a long poll that really waits (nothing will change), then a quick call behind it
        ws.send_json({"t": "call", "id": 2, "method": "GET", "path": "/api/agent/next",      # 2: the slow one
                      "query": {"after": etag, "wait": 2}})
        ws.send_json({"t": "call", "id": 3, "method": "GET", "path": "/api/status"})          # 3: the quick one
        first = ws.receive_json()
        assert first["id"] == 3 and time.monotonic() - t0 < 1.5
        slow = ws.receive_json()                  # and the long poll answers in its own time
        assert slow["id"] == 2 and slow["status"] == 200 and time.monotonic() - t0 >= 1.5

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
        assert {"create_post", "take_inbox"} <= names
        ws.send_json({"t": "call", "id": 3, "method": "POST", "path": "/mcp", "headers": mcp,
                      "body": {"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                               "params": {"name": "get_me", "arguments": {}}}})
        text = replies(ws, 1)[3]["body"]["result"]["content"][0]["text"]
        # the session's own member (no typed answer names the board's address any more)
        assert "handle: scene" in text and "stream.internal" not in text, text


def test_jobs_come_down_as_commands_and_survive_a_reconnect(core):
    c, james = core["c"], core["james"]
    with connect(c, core["mac"]) as (ws, _):
        rid = job(c, james, params={"nodePing": {"delayMs": "0.250s"}})
        cmd = ws.receive_json()
        assert cmd == {"t": "command", "id": rid, "kind": "node_ping", "params": {"delay_ms": 250}, "machine": None,
                       "created_at": cmd["created_at"], "created_by": cmd["created_by"]}
        assert cmd["created_by"] == "james"               # who asked: a share_file posts as them
        assert c.get("/api/requests", headers=james, params={"status": "running"}).json()[0]["id"] == rid
    with connect(c, core["mac"]) as (ws, _):
        again = ws.receive_json()
        assert again["t"] == "command" and again["id"] == rid      # sent again, not lost
        ws.send_json({"t": "call", "id": 1, "method": "PATCH", "path": f"/api/requests/{rid}",
                      "body": {"status": "done", "message": "pong", "result": {"node": "studio-rs"}}})
        assert replies(ws, 1)[1]["status"] == 200
        done = [r for r in c.get("/api/requests", headers=james).json() if r["id"] == rid][0]
        assert done["status"] == "done" and done["result"] == {"node": "studio-rs"}


def test_a_commands_references_come_with_both_halves(core):
    """Core fills each reference in a command's params before it sends it (TYPES-20): the node finds an agent by its
    handle, so it reads `name`, whichever half the job was stored with."""
    from messageboard.server import db
    from messageboard.typed import stream as wire
    c, james = core["c"], core["james"]
    conn = db.connect(core["data"] / "board.db")
    try:
        scene = f"mem_{conn.execute('SELECT id FROM members WHERE handle = ?', ('scene',)).fetchone()[0]}"
    finally:
        conn.close()
    with connect(c, core["mac"], {**HELLO, "kinds": ["rescan"]}) as (ws, _):
        for stored in ({"name": "scene"}, {"id": scene}):            # by its handle, as core stores it, and by its id
            job(c, james, "rescan", {"rescan": {"job": {"id": "job_1"}, "by": stored}})
            got = wire.loads(ws.receive_text()).command.params.rescan
            assert (got.by.id, got.by.name, got.job.id) == (scene, "scene", "job_1")


def test_a_node_takes_only_its_kinds_and_its_machine(core):
    c, james = core["c"], core["james"]
    with connect(c, core["mac"], {**HELLO, "kinds": []}) as (ws, _):
        job(c, james)
        ws.send_json({"t": "call", "id": 1, "method": "GET", "path": "/api/status"})
        assert ws.receive_json()["t"] == "reply"          # no command came first: it takes nothing
    queued = c.get("/api/requests", headers=james, params={"status": "queued"}).json()
    assert [r["kind"] for r in queued] == ["node_ping"]


def test_a_node_is_given_every_kind_it_takes_not_only_its_first_64(core):
    # mac-m4 took 67 kinds and core kept 64, so trace.live and trace.thread sat queued (thread 17979 [18586])
    c, james = core["c"], core["james"]
    kinds = [f"ext{i}.verb" for i in range(99)] + ["node_ping"]
    with connect(c, core["mac"], {**HELLO, "kinds": kinds}) as (ws, _):
        rid = job(c, james)
        got = ws.receive_json()
        assert got["t"] == "command" and got["kind"] == "node_ping" and got["id"] == rid, got
        assert nodes(c, james)[0]["kinds"][-1] == "node_ping"
    # and every extension it runs, past 64 too
    many = [{"id": f"ext{i}", "version": "1.0.0", "state": "running"} for i in range(100)]
    with connect(c, core["mac"], {**HELLO, "extensions": many}) as (ws, _):
        [node] = [n for n in nodes(c, james) if n["via"] == "VIA_STREAM"]
        assert len(node["extensions"]) == 100, len(node["extensions"])


def test_a_kind_a_stream_node_takes_is_its_alone_on_its_machine(core):
    """The Python node on the same machine stops getting a kind once a stream node there takes it."""
    c, james, mac = core["c"], core["james"], core["mac"]
    claim = {"kinds": ["node_ping"], "machine": "studio"}
    with connect(c, mac, {**HELLO, "kinds": ["node_ping"]}) as (ws, _):
        rid = job(c, james)
        assert ws.receive_json()["id"] == rid             # the stream node got it
        job(c, james)
        assert ws.receive_json()["t"] == "command"
        assert c.post("/api/requests/claim", headers=mac, json=claim).json() is None   # not the Python node
        # another machine's Python node is unaffected (the stream node is studio's)
        job(c, james, "publish")
        got = c.post("/api/requests/claim", headers=mac, json={"kinds": ["publish"], "machine": "laptop"}).json()
        assert got["kind"] == "publish"
    time.sleep(0.2)
    rid3 = job(c, james)
    assert c.post("/api/requests/claim", headers=mac, json=claim).json()["id"] == rid3   # gone: the Python node's again


def test_a_node_can_change_what_it_takes_and_hears_of_cancels(core):
    c, james = core["c"], core["james"]
    with connect(c, core["mac"], {**HELLO, "kinds": []}) as (ws, _):
        rid = job(c, james)
        ws.send_json({"t": "update", "kinds": ["node_ping"], "extensions": [{"id": "resolve", "version": "1",
                                                                             "state": "running"}]})
        assert ws.receive_json()["id"] == rid                       # an extension started: its jobs come
        node = [n for n in nodes(c, james) if n["via"] == "VIA_STREAM"][0]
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


APP = {"t": "hello", "protocol": 2, "kind": "app", "app": "iPhone", "version": "2.0"}


def said(e) -> str:
    """A post event's words: its post's first text block, in the typed payload (post_created)."""
    return e["event"]["postCreated"]["post"]["blocks"][0]["text"]["markdown"]


def general(c, who) -> str:
    """#general, the channel a new board starts with (in Browse until you're in it, then in your list): its id."""
    browsed = c.post("/v1/workspaces/ws_1/channels:browse", headers=who, json={"query": "general"}).json()
    mine = c.get("/v1/workspaces/ws_1/channels", headers=who).json()
    return next(ch["id"] for ch in browsed.get("channels", []) + mine.get("channels", []) if ch.get("name") == "general")


def new_post(c, who, text, channel: str | None = None) -> str:
    """A post in a channel (#general unless given), these words its text: its id (post_12)."""
    r = c.post("/v1/workspaces/ws_1/posts", headers=who,
               json={"channel": {"id": channel or general(c, who)}, "blocks": [{"text": {"markdown": text}}]})
    assert r.status_code == 201, r.text
    return r.json()["post"]["id"]


def first(ws, kind, limit=20):
    """The next event frame of this type (other events and replies pass by)."""
    for _ in range(limit):
        m = ws.receive_json()
        if m["t"] == "event" and m["type"] == kind:
            return m
    raise AssertionError(f"no {kind} event")


def test_an_app_gets_events_live_and_makes_calls(core):
    c, james, scene = core["c"], core["james"], core["scene"]
    with connect(c, james, {**APP, "kinds": ["node_ping"]}) as (ws, welcome):
        assert welcome["t"] == "welcome" and welcome["app"] == "iPhone" and welcome["cursor"].startswith("evt_")
        # live: someone posts, the app hears it with the post
        t = new_post(c, scene, "Too blue?")
        e = first(ws, "post.created")                         # (after scene's joining #general by posting there)
        assert said(e) == "Too blue?"
        assert e["event"]["postCreated"]["post"]["id"] == t and e["cursor"].startswith("evt_")
        # calls, with the app's own token: what it may do over HTTPS, nothing more
        ws.send_json({"t": "call", "id": 1, "method": "GET", "path": "/v1/me"})
        assert replies(ws, 1)[1]["body"]["me"]["handle"] == "james"
        # an app takes no jobs, whatever it says it takes
        job(c, james)
        ws.send_json({"t": "call", "id": 2, "method": "GET", "path": "/v1/workspaces/ws_1/nodes"})
        r = ws.receive_json()
        while r["t"] == "event":
            r = ws.receive_json()
        assert r["t"] == "reply" and r["id"] == 2 and r["body"]["nodes"]
        assert all(n["via"] == "VIA_HTTP" for n in r["body"]["nodes"])     # and it isn't a node
        assert c.get("/api/requests", headers=james, params={"status": "queued"}).json()[0]["kind"] == "node_ping"
        cursor = e["cursor"]
    # back after a while: from its cursor, what it missed
    r = c.post("/v1/workspaces/ws_1/posts", headers=scene,
               json={"in_thread": {"id": t}, "blocks": [{"text": {"markdown": "warmer"}}]})
    assert r.status_code == 201, r.text
    with connect(c, james, {**APP, "after": cursor}) as (ws, _):
        missed = first(ws, "post.created")
        assert said(missed) == "warmer"
    # too far back (the log was pruned): a gap, then live from there
    from messageboard.server import db

    db.prune_events(db.connect(core["data"] / "board.db"), days=0)
    with connect(c, james, {**APP, "after": cursor}) as (ws, welcome):
        gap = ws.receive_json()
        assert gap["t"] == "gap" and gap["cursor"] == welcome["cursor"]


def test_an_apps_call_the_rust_core_answers_comes_back_as_its_answer(core, monkeypatch):
    # a call rust-calls names goes to the Rust core as over HTTPS (MB-1027); the rest stay here
    from messageboard.typed import rust

    async def relay(method, path, query, headers, content):
        if path != "/v1/me":
            return None
        assert headers["authorization"] == core["james"]["Authorization"]
        return httpx.Response(200, json={"me": {"handle": "from-rust"}}, headers={"x-pointman-core": "rust"})
    monkeypatch.setattr(rust, "relay", relay)
    with connect(core["c"], core["james"], APP) as (ws, _):
        ws.send_json({"t": "call", "id": 1, "method": "GET", "path": "/v1/me"})
        # (on the Rust core's own stream the call never reaches Python: it's the Rust core's own answer, stream.rs)
        assert replies(ws, 1)[1]["body"]["me"]["handle"] == ("james" if both_cores.CORE == "rust" else "from-rust")
        ws.send_json({"t": "call", "id": 2, "method": "GET", "path": "/v1/workspaces/ws_1/nodes"})
        assert "nodes" in replies(ws, 1)[2]["body"]


def test_a_call_the_rust_core_hands_to_python_comes_back_on_the_stream_as_pythons_answer(core):
    # a job naming the github extension: its card is Python's alone, so the Rust core passes the request on
    # (test_typed_jobs.py). Over the stream too, whichever core ran the call: the same id, Python's answer
    from messageboard.server import db

    conn = db.connect(core["data"] / "board.db")
    jid = conn.execute("""INSERT INTO requests (kind, params, created_by, workspace_id, created_at, updated_at)
                          VALUES ('extension.install', '{"id": "github", "version": "1.0.0", "want": ""}', 'james', 1,
                                  0, 0) RETURNING id""").fetchone()[0]
    conn.close()
    with connect(core["c"], core["james"], APP) as (ws, _):
        ws.send_json({"t": "call", "id": 41, "method": "GET", "path": f"/v1/workspaces/ws_1/jobs/job_{jid}"})
        reply = replies(ws, 1)[41]
        assert reply["status"] == 200 and reply["body"]["job"]["params"]["extensionInstall"]["extension"]["id"] == "github"


def test_an_open_app_keeps_its_person_seen_and_a_closed_one_stops(core, monkeypatch):
    # the table says they're here while an app is open, as streams.apps does (the Rust core reads only the table):
    # an idle app is still live after LIVE_SECONDS, and its first touch waits, since connecting wrote last_seen already
    from messageboard.server import board, db

    monkeypatch.setattr(stream, "SEEN_SECONDS", 1.0)
    conn = db.connect(core["data"] / "board.db")
    last_seen = lambda: conn.execute("SELECT last_seen FROM members WHERE handle = 'james'").fetchone()[0]  # noqa: E731
    with connect(core["c"], core["james"], APP) as (ws, welcome):
        assert welcome["t"] == "welcome"
        # idle past LIVE_SECONDS: the table would say they've gone
        conn.execute("UPDATE members SET last_seen = ? WHERE handle = 'james'", (time.time() - board.LIVE_SECONDS - 60,))
        stale = last_seen()
        time.sleep(0.3)
        assert last_seen() == stale              # no second write on connect
        deadline = time.time() + 5
        while last_seen() == stale and time.time() < deadline:
            time.sleep(0.05)
        assert last_seen() > time.time() - board.LIVE_SECONDS
    conn.execute("UPDATE members SET last_seen = 1 WHERE handle = 'james'")
    time.sleep(1.5)
    assert last_seen() == 1
    conn.close()


def test_an_app_hears_only_what_its_person_may_see(core):
    c, james = core["c"], core["james"]
    editor = make_token(core["data"], "editor", "member", "human")
    dm = c.post("/v1/workspaces/ws_1/dms:open", json={"members": [{"name": "scene"}]}, headers=james).json()["channel"]
    with connect(c, editor, APP) as (ws, _):
        new_post(c, james, "just us", dm["id"])
        new_post(c, james, "everyone")
        assert said(first(ws, "post.created")) == "everyone"  # the DM's never came


def test_files_come_over_https_and_one_token_opens_at_most_eight_streams(core):
    """Security review (4 October): a file's bytes would be held whole in core's memory, so the
    stream refuses file paths; and one token can't open streams without end."""
    c = core["c"]
    with connect(c, core["mac"]) as (ws, _):
        for i, path in enumerate(("/media/abc/x.jpg", "/p/1/2/3/x", "/api/blobs/abc")):
            ws.send_json({"t": "call", "id": i, "method": "GET", "path": path})
        assert {r["status"] for r in replies(ws, 3).values()} == {413}
    from contextlib import ExitStack
    with ExitStack() as stack:
        for _ in range(8):
            stack.enter_context(connect(c, core["mac"]))
        with pytest.raises(WebSocketDisconnect):
            with c.websocket_connect("/v1/stream", headers=core["mac"]):
                pass



def test_an_app_wakes_only_for_its_own_workspaces(core, monkeypatch):
    """MB-164: an event's notification names its workspace, so a change in another workspace doesn't
    make every app stream look again; one in its own still reaches it at once."""
    from messageboard.server import db
    from messageboard.server.v1 import events as v1_events

    looked = []
    read = v1_events.read
    monkeypatch.setattr(v1_events, "read", lambda *a, **kw: looked.append(a[3]) or read(*a, **kw))
    c, james, scene = core["c"], core["james"], core["scene"]
    conn = db.connect(core["data"] / "board.db")
    try:
        conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
    finally:
        conn.close()
    with connect(c, james, APP) as (ws, welcome):
        assert welcome["t"] == "welcome"
        deadline, before = time.monotonic() + 10, -1
        while before != len(looked) and time.monotonic() < deadline:  # its first looks (the welcome, its cursor)
            before = len(looked)
            time.sleep(0.5)
        assert before and looked[-1] == [1]
        # something happens in Acme, which james isn't in: his stream doesn't look again
        conn = db.connect(core["data"] / "board.db")
        try:
            conn.execute("INSERT INTO events (at, workspace_id, channel_id, kind, subject) VALUES (?, 2, NULL, "
                         "'post.created', 1)", (db.now(),))
        finally:
            conn.close()
        time.sleep(1.0)
        assert len(looked) == before
        # in his own workspace: it hears it at once
        new_post(c, scene, "Too blue?")
        e = first(ws, "post.created")
        assert said(e) == "Too blue?" and len(looked) > before


def test_notifications_say_which_workspace_and_whether_jobs_changed(core):
    """MB-164's source: an event's notification carries its workspace, and the job list has its own."""
    import asyncio

    from messageboard.server import db, pg

    url = db.postgres_url(core["data"] / "board.db")

    async def after(write, until) -> dict:
        """What the feed says after `write`, burst by burst, until `until(what it said)`: one write can
        commit in more than one burst when the machine is slow (seen in a deploy's suite)."""
        feed = pg.feed(url).__aiter__()
        nxt = asyncio.ensure_future(feed.__anext__())
        await asyncio.sleep(0.5)                                  # listening by now
        await asyncio.to_thread(write)
        said: dict = {}
        deadline = time.monotonic() + 10
        try:
            while True:
                for channel, payloads in (await asyncio.wait_for(nxt, max(0.1, deadline - time.monotonic()))).items():
                    said.setdefault(channel, set()).update(payloads)
                if until(said):
                    return said
                nxt = asyncio.ensure_future(feed.__anext__())
        finally:
            nxt.cancel()
            await feed.aclose()

    def event_in_acme():
        conn = db.connect(core["data"] / "board.db")
        try:
            conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
            conn.execute("INSERT INTO events (at, workspace_id, channel_id, kind, subject) VALUES (?, 2, NULL, "
                         "'post.created', 1)", (db.now(),))
        finally:
            conn.close()

    # its own workspace's, among any other: the server's own work can add a workspace-1 event to the window (MB-648)
    got = asyncio.run(after(event_in_acme, lambda said: "2" in said.get(pg.EVENTS, ()) and pg.CHANNEL in said))
    assert "2" in got[pg.EVENTS] and pg.JOBS not in got
    got = asyncio.run(after(lambda: job(core["c"], core["james"]), lambda said: pg.JOBS in said))
    assert pg.JOBS in got


def test_a_frame_with_a_number_out_of_bounds_is_dropped_and_said(core):
    """iobugs' audit (thread 7376): json reads NaN, Infinity and whole numbers of any size, so a frame could
    pass one on to the apps, which can't decode it. Now the frame is dropped: a call is answered 400, a node
    hears why in an `error`, an app hears nothing (its terminals end on an `error`), and the streams stay up."""
    c = core["c"]
    with pytest.raises(WebSocketDisconnect):                     # a hello with one is no hello
        with c.websocket_connect("/v1/stream", headers=core["mac"]) as ws:
            ws.send_text('{"nodeHello": {"protocol": 2, "node": "studio-rs", "load": NaN}}')
            ws.receive_json()
    with connect(c, core["mac"]) as (ws, _):
        # a call's body is JSON text inside the frame: its numbers are checked as the frame's are
        ws.send_text('{"call": {"id": "1", "method": "POST", "path": "/api/agent/heartbeat", '
                     '"body": "{\\"info\\": {\\"hostname\\": \\"studio\\", \\"load\\": NaN}}"}}')
        assert replies(ws, 1)[1] == {"t": "reply", "id": 1, "status": 400,
                                     "body": {"detail": "body.info.load: NaN isn't a finite number"}}
        ws.send_text('{"update": {"offer": {"kinds": ["node_ping"], "extensions": [{"id": "x", "n": 1e20}]}}}')
        assert ws.receive_json() == {"t": "error", "error": "update frame dropped: update.offer.extensions[0].n: 1e+20 is "
                                                            "past ±2^53, the most a number may be"}
        ws.send_text('{"term": {"terminal": {"id": "term_1"}, "seq": 100000000000000000000, "data": ""}}')
        assert ws.receive_json()["error"].startswith("term frame dropped: term.seq: 100000000000000000000 is past ±2^53")
        ws.send_json({"t": "call", "id": 2, "method": "GET", "path": "/api/status"})
        assert replies(ws, 1)[2]["status"] == 200
    with connect(c, core["james"], APP) as (ws, _):
        ws.send_text('{"pane": {"pane": {"id": "pane_1"}, "seq": "0", "input": {"kind": "resize", "fields": {"width": Infinity}}}}')
        ws.send_text('{"call": {"id": "1", "method": "GET", "path": "/v1/me", "query": {"n": 1e400}}}')
        ws.send_json({"t": "call", "id": 2, "method": "GET", "path": "/v1/me"})
        got = replies(ws, 2)
        assert got[1]["status"] == 400 and got[1]["body"] == {"detail": "call.query.n: Infinity isn't a finite number"}
        assert got[2]["status"] == 200 and got[2]["body"]["me"]["handle"] == "james"


def frames_up_to_a_reply(ws, cid: int) -> list[dict]:
    """After the change feed has had its say (a burst ends within 0.1 s), a call: the frames core sent before its
    reply, so a test sees what a change pushed, and that nothing came for one that isn't."""
    time.sleep(0.5)
    ws.send_json({"t": "call", "id": cid, "method": "GET", "path": "/api/status"})
    out = []
    while not ((m := ws.receive_json())["t"] == "reply" and m["id"] == cid):
        out.append(m)
    return out


def test_a_nodes_vault_settings_and_themes_are_pushed_to_the_node_that_keeps_them(core):
    """On either core: a `vault` frame for its workspace's vault, and `config` and `themes` for the person who approved
    its machine's key, to the node whose token that key is; a node of a machine nobody approved for them gets the
    vault's alone."""
    from messageboard.server import db
    from tests.test_node_vault_cache import stored
    from tests.test_themes import bind

    c, james = core["c"], core["james"]
    conn = db.connect(core["data"] / "board.db")
    bind(conn, "mac", "studio", "james")
    jid = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    box = make_token(core["data"], "box", "agent")
    with connect(c, core["mac"], {**HELLO, "kinds": []}) as (ws, _), \
            connect(c, box, {**HELLO, "node": "box-rs", "machine": "box", "kinds": []}) as (other, _):
        stored(conn, "rota.work", jid)
        assert c.patch("/v1/me/config", headers=james,
                       json={"version": 0, "values": {"app.panes.agents": False}}).status_code == 200
        conn.execute("INSERT INTO person_themes (member_id, version, updated_at) VALUES (?, 3, ?)", (jid, time.time()))
        got = frames_up_to_a_reply(ws, 1)
        assert sorted(m["t"] for m in got) == ["config", "themes", "vault"], got
        assert next(m for m in got if m["t"] == "config")["version"] == 1
        assert [m["t"] for m in frames_up_to_a_reply(other, 1)] == ["vault"]
    conn.close()


def test_notes_and_syncs_are_pushed_when_they_change_and_only_then(core):
    """VEL-9: a node's extensions read the notes and syncs when core says they changed, so nothing polls them. A note
    added, changed or deleted is a `notes` frame; a sync added, paused or removed a `syncs` frame. What an extension
    writes back (a note marked synced, a sync backfilled or published into) is neither, so it never wakes itself."""
    from messageboard.server import db
    from tests.test_api_notes import a_file

    c, james, mac = core["c"], core["james"], core["mac"]
    fid = a_file(c, james)
    general = next(ch["id"] for ch in c.get("/api/channels", headers=james).json() if ch.get("name") == "general")
    with connect(c, mac) as (ws, welcome):
        assert welcome["t"] == "welcome"
        assert frames_up_to_a_reply(ws, 1) == []                           # nothing changed since it came
        note = c.post("/v1/workspaces/ws_1/notes", json={"file": {"id": fid}, "text": "too dark"}, headers=james)
        assert note.status_code == 201, note.text
        nid = note.json()["note"]["id"]
        assert frames_up_to_a_reply(ws, 2) == [{"t": "notes"}]
        assert c.post(f"/api/notes/{nid[5:]}/synced", json={"info": {"marker": "placed"}}, headers=mac).status_code == 200
        assert frames_up_to_a_reply(ws, 3) == []
        assert c.patch(f"/v1/workspaces/ws_1/notes/{nid}", json={"resolved": True}, headers=james).status_code == 200
        assert frames_up_to_a_reply(ws, 4) == [{"t": "notes"}]
        conn = db.connect(core["data"] / "board.db")
        try:                                                               # another workspace's note: not its own
            conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
            pid = conn.execute("INSERT INTO projects (slug, name, created_at, updated_at, workspace_id) "
                               "VALUES ('acme-cut', 'Cut', 0, 0, 2) RETURNING id").fetchone()[0]
            aid = conn.execute("INSERT INTO assets (project_id, path, title, kind, created_at, updated_at) "
                               "VALUES (?, 'cut.mov', 'Cut', 'video', 0, 0) RETURNING id", (pid,)).fetchone()[0]
            conn.execute("INSERT INTO notes (asset_id, body, created_at, updated_at) VALUES (?, 'acme only', 0, 0)",
                         (aid,))
        finally:
            conn.close()
        assert frames_up_to_a_reply(ws, 41) == []

        sync = c.post("/v1/workspaces/ws_1/syncs", headers=james,
                      json={"path": "renders/loft", "channel": {"id": f"ch_{general}"}, "includeExisting": True})
        assert sync.status_code == 201, sync.text
        sid = int(sync.json()["sync"]["id"].removeprefix("sync_"))
        assert frames_up_to_a_reply(ws, 5) == [{"t": "syncs"}]
        assert c.patch(f"/api/syncs/{sid}", json={"backfilled": True}, headers=mac).status_code == 200
        conn = db.connect(core["data"] / "board.db")
        try:
            conn.execute("UPDATE syncs SET last_synced_at = ? WHERE id = ?", (time.time(), sid))
        finally:
            conn.close()
        assert frames_up_to_a_reply(ws, 6) == []
        assert c.patch(f"/api/syncs/{sid}", json={"paused": True}, headers=james).status_code == 200
        assert frames_up_to_a_reply(ws, 7) == [{"t": "syncs"}]
        assert c.delete(f"/v1/workspaces/ws_1/notes/{nid}", headers=james).status_code == 200
        assert c.delete(f"/api/syncs/{sid}", headers=james).status_code == 200
        assert frames_up_to_a_reply(ws, 8) == [{"t": "notes"}, {"t": "syncs"}]


def test_a_job_that_ends_on_another_machine_is_told_to_its_askers_node(core):
    """EXT-238: an agent's tool call on its own machine's node waits for a job on another machine, so core tells that
    node when it ends: one `job_ended` frame, with what GetJob says of it, done, failed or cancelled. Not for a job
    still open, one its own machine ran (its node hears that itself), or one whose asker has no machine."""
    from messageboard.server import db, names

    c, james, mac, scene = core["c"], core["james"], core["mac"], core["scene"]
    from tests.test_themes import bind

    air = make_token(core["data"], "air", "agent")
    conn = db.connect(core["data"] / "board.db")
    try:
        studio = names.machine_number(conn, "studio")
        conn.execute("UPDATE members SET machine_id = ? WHERE handle = 'scene'", (studio,))
        bind(conn, "mac", "studio", "james")
        bind(conn, "air", "loft", "james")
    finally:
        conn.close()

    def ends(rid: int, who, **said) -> None:
        assert c.patch(f"/api/requests/{rid}", headers=who, json=said).status_code == 200

    with connect(c, mac, {**HELLO, "kinds": []}) as (ws, welcome):       # scene's machine's node; it takes no jobs
        assert welcome["t"] == "welcome"
        rid = job(c, scene)
        assert frames_up_to_a_reply(ws, 1) == []                           # queued: nothing yet
        ends(rid, mac, status="done", message="pong", result={"node": "loft-rs"})
        assert frames_up_to_a_reply(ws, 2) == [{"t": "job_ended", "id": rid, "kind": "node_ping", "status": "done",
                                                "message": "pong", "result": {"node": "loft-rs"}}]
        assert frames_up_to_a_reply(ws, 3) == []                           # once
        failed, cancelled = job(c, scene), job(c, scene)
        ends(failed, mac, status="failed", message="no such window")
        ends(cancelled, james, status="cancelled")
        got = {m["id"]: m for m in frames_up_to_a_reply(ws, 4)}
        assert got[failed] == {"t": "job_ended", "id": failed, "kind": "node_ping", "status": "failed",
                               "message": "no such window", "result": None}
        assert got[cancelled]["status"] == "cancelled" and len(got) == 2

        ends(job(c, james), mac, status="done", message="pong")            # an asker with no machine: GetJob's
        here = job(c, scene)                                               # one its own machine ran
        conn = db.connect(core["data"] / "board.db")
        try:
            conn.execute("UPDATE requests SET machine_id = ? WHERE id = ?", (studio, here))
        finally:
            conn.close()
        ends(here, mac, status="done", message="pong")
        assert frames_up_to_a_reply(ws, 5) == []
    with connect(c, mac, {**HELLO, "kinds": []}) as (ws, _):               # ended before this stream: GetJob's too
        assert frames_up_to_a_reply(ws, 1) == []
    # a node bound to another machine that says it's this one (only audited unless MB_NODE_BINDING enforces) hears
    # nothing of studio's agents' jobs: they're another machine's results, and GetJob refuses it them too
    with connect(c, air, {**HELLO, "node": "loft-rs", "kinds": []}) as (ws, welcome):
        assert welcome["t"] == "welcome"
        ends(job(c, scene), mac, status="done", message="pong", result={"node": "loft-rs"})
        assert frames_up_to_a_reply(ws, 1) == []


def test_a_workspace_a_node_joins_while_connected_is_a_notes_frame_and_then_its_own(core, monkeypatch):
    """VEL-9: a node's workspaces are read again at each wake, at least every WORKSPACES_RECHECK, so one it joins
    while its stream is up is a `notes` frame (its notes are new to the node), and its notes' changes are frames after,
    with no reconnect."""
    from messageboard.server import db, stream

    monkeypatch.setattr(stream, "WORKSPACES_RECHECK", 0.2)
    monkeypatch.setenv("MB_STREAM_RECHECK", "0.2")      # the Rust core's, started with this test's first request
    c, mac = core["c"], core["mac"]
    conn = db.connect(core["data"] / "board.db")
    try:
        conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
        pid = conn.execute("INSERT INTO projects (slug, name, created_at, updated_at, workspace_id) "
                           "VALUES ('acme-cut', 'Cut', 0, 0, 2) RETURNING id").fetchone()[0]
        aid = conn.execute("INSERT INTO assets (project_id, path, title, kind, created_at, updated_at) "
                           "VALUES (?, 'cut.mov', 'Cut', 'video', 0, 0) RETURNING id", (pid,)).fetchone()[0]
        mid = conn.execute("SELECT id FROM members WHERE handle = 'mac'").fetchone()[0]
    finally:
        conn.close()

    def write(sql: str, *args) -> None:
        conn = db.connect(core["data"] / "board.db")
        try:
            conn.execute(sql, args)
        finally:
            conn.close()

    with connect(c, mac) as (ws, welcome):
        assert welcome["t"] == "welcome"
        write("INSERT INTO notes (asset_id, body, created_at, updated_at) VALUES (?, 'before', 0, 0)", aid)
        assert frames_up_to_a_reply(ws, 1) == []                           # not one of its workspaces yet
        write("INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) VALUES (2, ?, 'member', 0)", mid)
        assert frames_up_to_a_reply(ws, 2) == [{"t": "notes"}]             # joined: its notes are new to the node
        assert frames_up_to_a_reply(ws, 3) == []                           # once, not at every recheck
        write("INSERT INTO notes (asset_id, body, created_at, updated_at) VALUES (?, 'after', 0, 0)", aid)
        assert frames_up_to_a_reply(ws, 4) == [{"t": "notes"}]


def paired_app(data, handle: str, name: str) -> tuple[dict, int]:
    """An app signed in as `handle` on a paired device (kind app, paired_at set): its headers and its token's id."""
    import secrets as _secrets

    from messageboard.server import db
    from messageboard.server.admin import hash_token

    token = _secrets.token_urlsafe(24)
    conn = db.connect(data / "board.db")
    try:
        member = conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]
        tid = conn.execute("""INSERT INTO tokens (name, role, kind, token_hash, member_id, created_at, paired_at)
                              VALUES (?, 'member', 'app', ?, ?, ?, ?) RETURNING id""",
                           (name, hash_token(token), member, time.time(), time.time())).fetchone()[0]
    finally:
        conn.close()
    return {"Authorization": f"Bearer {token}"}, tid


def closed_within(ws, seconds: float) -> int:
    """The close code the stream ends with, which must come within `seconds` (frames before it are skipped)."""
    import threading

    got: dict = {}

    def read() -> None:
        try:
            while True:
                ws.receive_json()
        except WebSocketDisconnect as e:
            got["code"] = e.code
        except Exception as e:  # noqa: BLE001 - anything else is a failure, said below
            got["error"] = repr(e)

    t = threading.Thread(target=read, daemon=True)
    started = time.monotonic()
    t.start()
    t.join(seconds)
    assert "code" in got, f"still open after {time.monotonic() - started:.1f} s ({got.get('error', 'no close')})"
    return got["code"]


def test_a_removed_machines_stream_closes_at_once_and_no_later_job_reaches_it(core):
    """MB-1134: removing a machine deletes its node's token, and its open stream closes within a second (4401), so
    nothing more is sent to it; the same for an app signed out (the route the Rust core answers too). A job asked
    after reaches neither the old stream nor a new one with the old token."""
    from messageboard.server import db, machines

    c, james, data = core["c"], core["james"], core["data"]
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            owner = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
            token, _ = machines.add(conn, owner, 1, None, "studio", set(), "the node on studio")
    finally:
        conn.close()
    node = {"Authorization": f"Bearer {token}"}
    device, _ = paired_app(data, "james", "James's iPhone")
    phone, phone_id = paired_app(data, "james", "James's iPad")
    twin, _ = paired_app(data, "james", "James's iPad")      # another iPad, its name the same: its stream stays
    hello = {"t": "hello", "protocol": 2, "app": "ipad"}
    with connect(c, node) as (ws, _), connect(c, phone, hello) as (app, _), connect(c, twin, hello) as (other, _):
        assert nodes(c, james)
        r = c.delete("/v1/me/machines/studio", headers=device)
        assert r.status_code == 200, r.text
        assert closed_within(ws, 1.5) == 4401
        rid = job(c, james)
        assert c.get("/api/requests", headers=james, params={"status": "queued"}).json()[0]["id"] == rid    # nobody took it
        from messageboard.server.v1.common import encode

        r = c.delete(f"/v1/me/apps/{encode('app', phone_id)}", headers=device)
        assert r.status_code == 200, r.text
        assert closed_within(app, 1.5) == 4401
        other.send_json({"t": "call", "id": 7, "method": "GET", "path": "/v1/me"})
        assert replies(other, 1)[7]["status"] == 200             # the twin's stream is still open, and answers
    with pytest.raises(WebSocketDisconnect), connect(c, node):
        pass                                   # the old token opens nothing
