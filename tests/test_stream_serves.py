"""X-MB-Stream-Serves (MB-1075): the Rust core in front of /v1/stream says, in a header signed under
derive("x-mb-stream-serves/v1"), which kinds it sends a stream itself, and this core skips those pushes for that
stream alone. No header (Caddy's way straight here, Rust down) is a plain stream; one that doesn't check is refused."""

import hashlib
import hmac
import time
from pathlib import Path

import pytest
from starlette.websockets import WebSocketDisconnect

from messageboard.server import db
from tests.test_api_notes import a_file
from tests.test_node_vault_cache import stored
from tests.test_panes import BODY, NODE, core, stream  # noqa: F401  (core: a fixture)
from tests.test_stream import APP, HELLO, first, frames_up_to_a_reply, job, new_post
from tests.test_themes import bind


def marked(core, who, kinds, kind="node", at=None, key=None, sent=None) -> dict:  # noqa: F811
    """`who`'s headers with X-MB-Stream-Serves as board-rs signs it: `kinds` at `at` (now), for a `kind` token."""
    token = core[who]["Authorization"].split(" ", 1)[1]
    at = str(int(time.time()) if at is None else at)
    key = key or core["c"].app.state.ctx.derive("x-mb-stream-serves/v1")
    said = "\n".join(("x-mb-stream/v1", hashlib.sha256(token.encode()).hexdigest(), kind, kinds, at))
    mac = hmac.new(key, said.encode(), hashlib.sha256).hexdigest()
    return {**core[who], "X-MB-Stream-Serves": f"{kinds if sent is None else sent}.{at}.{mac}"}


def test_a_header_that_doesnt_check_is_refused_and_none_is_a_plain_stream(core):  # noqa: F811
    c = core["c"]
    as_key = c.app.state.ctx.derive("x-mb-as/v1")
    for headers in (marked(core, "mac", "jobs", key=as_key),                 # X-MB-As's key: not this one's
                    marked(core, "mac", "jobs", key=b"forged"),              # a client's own (Caddy drops it too)
                    marked(core, "mac", "jobs", at=int(time.time()) - 60),   # over 30 s old
                    marked(core, "mac", "jobs", at=int(time.time()) + 60),
                    marked(core, "mac", "jobs", kind="app"),                 # signed for another kind of token
                    marked(core, "mac", "pushes", sent="jobs,pushes"),       # its kinds changed
                    {**core["mac"], "X-MB-Stream-Serves": "jobs"},
                    {**core["mac"], "X-MB-Stream-Serves": b"jobs.\xb2.00"}):         # not ASCII: refused, not a 500
        with pytest.raises(WebSocketDisconnect):
            with stream(c, headers, HELLO):
                pass
    for headers in (core["mac"], marked(core, "mac", ""), marked(core, "mac", "later,terms")):  # a kind it doesn't know
        with stream(c, headers, HELLO):
            pass
    assert "request_header -X-MB-Stream-Serves" in (Path(__file__).parent.parent / "deploy/caddy/Caddyfile").read_text()


def test_jobs_rust_serves_are_neither_claimed_nor_sent_again_but_panes_are(core):  # noqa: F811
    c, james = core["c"], core["james"]
    hello = {**NODE, "kinds": ["node_ping", "pane.open"]}
    with stream(c, core["mac"], hello) as ws:
        held = job(c, james)
        assert ws.receive_json()["id"] == held
    with stream(c, marked(core, "mac", "jobs"), hello) as ws:
        queued = job(c, james)
        assert c.post("/v1/workspaces/ws_1/panes", headers=james, json=BODY).status_code == 201
        assert [(m["t"], m["kind"]) for m in frames_up_to_a_reply(ws, 1)] == [("command", "pane.open")]
        assert c.get("/api/requests", headers=james, params={"status": "queued"}).json()[0]["id"] == queued
    with stream(c, core["mac"], hello) as ws:                 # unmarked again: the one it held, then the queued one
        assert [ws.receive_json()["id"] for _ in range(2)] == [held, queued]


def test_pushes_rust_serves_go_only_to_the_stream_it_doesnt(core):  # noqa: F811
    c, james = core["c"], core["james"]
    conn = db.connect(core["data"] / "board.db")
    bind(conn, "mac", "studio", "james")                      # its config frames: the person who approved studio's
    jid = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    fid = a_file(c, james)
    hello = {**HELLO, "kinds": []}
    with stream(c, core["mac"], hello) as plain, stream(c, marked(core, "mac", "pushes"), hello) as rusts:
        assert c.post("/v1/workspaces/ws_1/notes", json={"file": {"id": fid}, "text": "too dark"},
                      headers=james).status_code == 201
        stored(conn, "rota.work", jid)
        assert c.patch("/v1/me/config", headers=james,
                       json={"version": 0, "values": {"app.panes.agents": False}}).status_code == 200
        time.sleep(0.5)
        assert sorted(m["t"] for m in frames_up_to_a_reply(plain, 1)) == ["config", "notes", "vault"]
        assert frames_up_to_a_reply(rusts, 2) == []


def test_events_rust_serves_go_only_to_the_app_it_doesnt(core):  # noqa: F811
    c, james = core["c"], core["james"]
    with stream(c, james, APP) as plain, stream(c, marked(core, "james", "events", kind="app"), APP) as rusts:
        new_post(c, core["scene"], "Too blue?")
        assert first(plain, "post.created")
        assert [m["t"] for m in frames_up_to_a_reply(rusts, 1)] == []
