"""Agents' tool calls the Rust core answers (MB-1026, typed/rust.py): a tool whose call rust-calls names goes to the Rust
core as the agent its call was placed on, in a signed X-MB-As, and nobody else can claim one."""

import hashlib
import hmac

import pytest

from messageboard.server import db, sessions
from messageboard.typed import rust
from tests import both_cores
from tests.fake_waker import open_run
from tests.test_board import call, channel_posts, env, line, new_channel, num  # noqa: F401  (a fixture)
from tests.test_v1 import machine_ref as machine

pytestmark = pytest.mark.both_cores


def test_signs_as_the_rust_core_does():
    # crates/pointman-core/src/auth.rs `signs_as_python_does` has the same vector
    key = hmac.new(b"secret", b"derive:x-mb-as/v1", hashlib.sha256).digest()
    assert key.hex() == "6fd8c3513c3d4e36e45ff5248f49a23b4ae2f8f362c20c2d295d86aa2f28478c"
    assert rust.signature(key, "mbt_token", 7, "POST", "/v1/workspaces/ws_1/jobs", b"{}", 1700000000) == \
        "7.1700000000.4e9d697856c2274b6b23d4894f43e9d420836e713dddf3c8196eb30a77b79e11"


def test_the_calls_it_sends_are_rust_calls_own(tmp_path, monkeypatch):
    calls = tmp_path / "rust-calls"
    calls.write_text('# a comment\n"~^POST /v1/workspaces/[^/]+/jobs$" yes\n')
    monkeypatch.setenv("MB_RUST_CALLS", str(calls))
    assert rust.routed("POST", "/v1/workspaces/ws_1/jobs")
    assert not rust.routed("POST", "/v1/workspaces/ws_1/jobs/job_3:cancel")
    assert not rust.routed("GET", "/v1/workspaces/ws_1/jobs")
    calls.write_text("")                                  # taken off: read again
    import os
    os.utime(calls, (1, 1))
    assert not rust.routed("POST", "/v1/workspaces/ws_1/jobs")
    monkeypatch.delenv("MB_RUST_CALLS")
    assert not rust.routed("POST", "/v1/workspaces/ws_1/jobs")


def test_an_agents_job_is_its_own_on_either_core(env, tmp_path, monkeypatch):  # noqa: F811
    """A run's session on its parent's token (@scene's): the job is the run's agent's, whichever core makes it. With
    the Rust core, it makes an extension command's job, and hands a built-in kind's back (409), which this core makes."""
    c, james, scene = env["client"], env["james"], env["scene"]
    machine(env, "studio")
    conn = db.connect(env["data"] / "board.db")
    try:
        parent = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        sessions.create(conn, "R1", parent, "scene-cut", "/Users/j/cut", "studio", "busy")
    finally:
        conn.close()
    ch = new_channel(c, james, "Cut", "@scene-cut cut it")["id"]
    open_run(env["data"], "scene-cut", num(channel_posts(c, james, ch)[0]["id"]), "R1")
    sent = []
    if both_cores.CORE == "rust":
        c.get("/v1/workspaces/ws_1/jobs", headers=james)    # (starts the Rust core)
        (core,) = both_cores.LIVE.values()
        calls = tmp_path / "rust-calls"
        calls.write_text('"~^POST /v1/workspaces/[^/]+/jobs$" yes\n')
        monkeypatch.setenv("MB_RUST_URL", core.base)
        monkeypatch.setenv("MB_RUST_CALLS", str(calls))
        monkeypatch.setattr(rust, "_client", None)
        send = rust.send

        async def spied(*a, **k):
            sent.append(out := await send(*a, **k))
            return out
        monkeypatch.setattr(rust, "send", spied)

    run = {**scene, "X-MB-Session": "R1"}
    text, err = call(c, run, "create_job", kind="resolve_render", params={"extension": {"timeline": "Cut 2"}})
    assert not err, text
    assert "scene-cut" in line(text, "requested_by"), text
    text, err = call(c, run, "create_job", kind="node_ping", params={"node_ping": {"delay_ms": "1.500s"}},
                     machine="studio")
    assert not err, text
    assert "scene-cut" in line(text, "requested_by"), text
    if both_cores.CORE == "rust":
        assert len(sent) == 2 and sent[0] is not None and sent[1] is None, sent   # (Rust's, then handed back)


def test_only_the_board_claims_an_agent(env):  # noqa: F811
    """X-MB-As isn't Python's to serve: one sent to Python's routes is refused, never read as the token's member.
    (The Rust core's refusals of a bad one are auth.rs's tests.)"""
    c, scene = env["client"], env["scene"]
    r = c.post("/v1/workspaces/ws_1/jobs", headers={**scene, "X-MB-As": "1.1.00"},
               json={"job": {"kind": "node_ping", "machine": {"name": "studio"}}})
    assert r.status_code in (401, 403) and "X-MB-As" in r.text, r.text
