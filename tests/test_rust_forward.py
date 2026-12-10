"""Agents' tool calls the Rust core answers (MB-1026, typed/rust.py): a tool whose call rust-calls names goes to the Rust
core as the agent its call was placed on, in a signed X-MB-As, and nobody else can claim one."""

import hashlib
import hmac

import httpx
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


def test_an_agents_call_whose_path_httpx_would_rewrite_runs_here(tmp_path, monkeypatch):
    import anyio
    calls = tmp_path / "rust-calls"
    calls.write_text('"~^GET /v1/workspaces/[^/]+/jobs/[^/]+$" yes\n')
    monkeypatch.setenv("MB_RUST_CALLS", str(calls))
    monkeypatch.setenv("MB_RUST_URL", "http://rust")
    monkeypatch.setattr(rust, "_client", httpx.AsyncClient(base_url="http://rust", transport=httpx.MockTransport(
        lambda r: pytest.fail(f"sent {r.url}"))))
    from pointman.v1 import jobs_service_pb2 as jobs
    req = jobs.GetJobRequest(workspace={"id": "ws_1"}, job={"id": ".."})
    door = {"http": "GET", "path": "/v1/workspaces/{workspace.id}/jobs/{job.id}", "mcp": "get_job"}
    assert anyio.run(rust.send, None, {"authorization": "Bearer t"}, door, req, jobs.GetJobResponse, 7) is None


def test_a_reads_query_is_an_apps():
    from pointman.v1 import jobs_service_pb2 as jobs
    door = {"path": "/v1/workspaces/{workspace.id}/jobs"}
    req = jobs.ListJobsRequest(workspace={"id": "ws_1"}, open=True, state="STATE_CANCELLED", kind="resolve_render",
                               page={"after": "c2", "limit": 5})
    assert rust.query(door, req) == "open=true&state=STATE_CANCELLED&kind=resolve_render&after=c2&limit=5"
    assert rust.query(door, jobs.ListJobsRequest(workspace={"id": "ws_1"})) == ""   # (the path holds the workspace)
    get = jobs.GetJobRequest(workspace={"id": "ws_1"}, job={"id": "job_7"})
    assert rust.query({"path": "/v1/workspaces/{workspace.id}/jobs/{job.id}"}, get) == ""
    from pointman.v1 import today_service_pb2 as today
    days = today.ListTodosRequest(tz="Asia/Singapore", day={"year": 2026, "month": 12, "day": 2})
    assert rust.query({"path": "/v1/me/todos"}, days) == "tz=Asia%2FSingapore&day=2026-12-02"


def test_every_rust_calls_line_is_read_by_the_board_and_push_sh():
    # one plain method per line: the deploy refuses anything else, and the board's forward (rust.LINE) skips it
    from pathlib import Path
    lines = (Path(__file__).parent.parent / "deploy/caddy/rust-calls").read_text().splitlines()
    bad = [n for n in lines if n.strip() and not n.startswith("#") and not rust.LINE.match(n.strip())]
    assert not bad, bad


def placed(env) -> dict:  # noqa: F811
    """A run's session (@scene-cut) on its parent's token, @scene's: the headers its tool calls come with."""
    c, james = env["client"], env["james"]
    machine(env, "studio")
    conn = db.connect(env["data"] / "board.db")
    try:
        parent = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        sessions.create(conn, "R1", parent, "scene-cut", "/Users/j/cut", "studio", "busy")
    finally:
        conn.close()
    ch = new_channel(c, james, "Cut", "@scene-cut cut it")["id"]
    open_run(env["data"], "scene-cut", num(channel_posts(c, james, ch)[0]["id"]), "R1")
    return {**env["scene"], "X-MB-Session": "R1"}


def renders(env) -> int:  # noqa: F811
    conn = db.connect(env["data"] / "board.db")
    try:
        return conn.execute("SELECT COUNT(*) FROM requests WHERE kind = 'resolve_render'").fetchone()[0]
    finally:
        conn.close()


def test_an_agents_job_is_its_own_on_either_core(env, tmp_path, monkeypatch):  # noqa: F811
    """A run's session on its parent's token (@scene's): the job is the run's agent's, whichever core makes it. With
    the Rust core, it makes an extension command's job, and hands a built-in kind's back (409), which this core makes."""
    c, james = env["client"], env["james"]
    run = placed(env)
    sent = []
    if both_cores.CORE == "rust":
        c.get("/v1/workspaces/ws_1/jobs", headers=james)    # (starts the Rust core)
        (core,) = both_cores.LIVE.values()
        calls = tmp_path / "rust-calls"
        calls.write_text('"~^POST /v1/workspaces/[^/]+/jobs$" yes\n"~^POST /v1/workspaces/[^/]+/jobs/[^/]+:cancel$" yes\n'
                         '"~^POST /v1/workspaces/[^/]+/health:(fix|check)$" yes\n'
                         '"~^GET /v1/workspaces/[^/]+/jobs(/[^/:]+)?$" yes\n')
        monkeypatch.setenv("MB_RUST_URL", core.base)
        monkeypatch.setenv("MB_RUST_CALLS", str(calls))
        monkeypatch.setattr(rust, "_client", None)
        send = rust.send

        async def spied(*a, **k):
            sent.append(out := await send(*a, **k))
            return out
        monkeypatch.setattr(rust, "send", spied)

    text, err = call(c, run, "create_job", kind="resolve_render", params={"extension": {"timeline": "Cut 2"}})
    assert not err, text
    assert "scene-cut" in line(text, "requested_by"), text
    text, err = call(c, run, "cancel_job", job=line(text, "id"))          # its own job: the run's agent cancels it
    assert not err and line(text, "state") == "cancelled", text
    text, err = call(c, run, "check_health", machine="studio")             # a health.check job, the run's agent's
    assert not err and "studio" in text, text
    text, err = call(c, run, "list_jobs", kind="resolve_render", state="cancelled", limit=5)   # a read: its query signed
    assert not err and "Cut 2" in text, text
    text, err = call(c, run, "get_job", job=line(text, "id"))
    assert not err and line(text, "state") == "cancelled", text
    text, err = call(c, run, "create_job", kind="node_ping", params={"node_ping": {"delay_ms": "1.500s"}},
                     machine="studio")
    assert not err, text
    assert "scene-cut" in line(text, "requested_by"), text
    if both_cores.CORE == "rust":
        assert len(sent) == 6 and None not in sent[:5] and sent[5] is None, sent   # (Rust's 5 times, then handed back)


@pytest.mark.parametrize("fails, made", [
    (httpx.ConnectError("refused"), 1),                    # it never got the call: this core makes it, once
    (httpx.ConnectTimeout("frozen"), 1),                   # nor here: nothing left the board
    (httpx.ReadTimeout("slow"), 0),                        # it may have made it: the tool's error, never a second
    (httpx.RemoteProtocolError("cut"), 0),
    (httpx.Response(500, json={"error": {"code": "internal", "message": "it broke"}}), 0),
    (httpx.Response(409, json={"error": {"code": "to_python", "message": "not here"}}), 1),  # it did nothing, says so
])
def test_a_create_is_never_made_twice(env, tmp_path, monkeypatch, caplog, fails, made):  # noqa: F811
    """Only a call the Rust core never got (or says it did nothing with: 409) runs here too (rule 5). Either way the
    board logs one line saying which (MB-1029), and never the signed header."""
    run = placed(env)
    calls = tmp_path / "rust-calls"
    calls.write_text('"~^POST /v1/workspaces/[^/]+/jobs$" yes\n')
    monkeypatch.setenv("MB_RUST_URL", "http://board-rs.test")
    monkeypatch.setenv("MB_RUST_CALLS", str(calls))
    asked = []

    def answer(request: httpx.Request) -> httpx.Response:
        asked.append(request.headers["x-mb-as"])
        if isinstance(fails, Exception):
            raise fails
        return fails
    monkeypatch.setattr(rust, "_client", httpx.AsyncClient(base_url="http://board-rs.test",
                                                           transport=httpx.MockTransport(answer)))
    text, err = call(env["client"], run, "create_job", kind="resolve_render", params={"extension": {"timeline": "A"}})
    assert len(asked) == 1 and renders(env) == made, text
    assert err == (made == 0), text
    said = [r.getMessage() for r in caplog.records if r.name == rust.__name__]
    assert len(said) == 1 and ("ran in Python" if made else "tool error") in said[0], said
    assert said[0].startswith("rust core: POST /v1/workspaces/") and asked[0].split(".")[-1] not in said[0], said
    if made:
        assert "scene-cut" in line(text, "requested_by"), text
    elif isinstance(fails, httpx.Response):
        assert "it broke" in text, text
    else:
        assert "may have done it" in text, text


def test_only_the_board_claims_an_agent(env):  # noqa: F811
    """X-MB-As isn't Python's to serve: one sent to Python's routes is refused, never read as the token's member.
    (The Rust core's refusals of a bad one are auth.rs's tests.)"""
    c, scene = env["client"], env["scene"]
    r = c.post("/v1/workspaces/ws_1/jobs", headers={**scene, "X-MB-As": "1.1.00"},
               json={"job": {"kind": "node_ping", "machine": {"name": "studio"}}})
    assert r.status_code in (401, 403) and "X-MB-As" in r.text, r.text


@pytest.mark.parametrize("method, fails, ran_here, status", [
    ("GET", None, False, 200),                              # named: the Rust core's answer
    ("POST", httpx.ConnectError("refused"), True, None),    # never sent: this core runs it
    ("GET", httpx.ReadTimeout("slow"), True, None),         # a read that failed on the way: this core runs it
    ("POST", httpx.ReadTimeout("slow"), False, 502),        # a write cut off: never run twice
])
def test_a_stream_call_goes_to_the_rust_core_as_over_https(tmp_path, monkeypatch, method, fails, ran_here, status):
    import anyio
    calls = tmp_path / "rust-calls"
    calls.write_text(f'"~^{method} /v1/me$" yes\n')
    monkeypatch.setenv("MB_RUST_CALLS", str(calls))
    monkeypatch.setenv("MB_RUST_URL", "http://rust")
    seen = []

    def answer(request):
        seen.append(request)
        if fails is not None:
            raise fails
        return httpx.Response(200, json={"me": {"handle": "james"}}, headers={"x-pointman-core": "rust"})
    monkeypatch.setattr(rust, "_client", httpx.AsyncClient(base_url="http://rust", transport=httpx.MockTransport(answer)))
    got = anyio.run(rust.relay, method, "/v1/me", {"n": 1}, {"authorization": "Bearer t", "x-mb-as": "forged"}, None)
    assert (got is None) == ran_here and (got is None or got.status_code == status)
    assert seen[0].headers["authorization"] == "Bearer t" and "x-mb-as" not in seen[0].headers   # its own token only
    assert seen[0].url.query == b"n=1"
    # a path rust-calls names as text, but that httpx would send as another (`..`, `.` filling a free segment): never sent
    calls.write_text(f'"~^{method} /v1/workspaces/[^/]+/runs/[^/]+/events$" yes\n')
    import os
    os.utime(calls, (2, 2))
    for odd in ("/v1/workspaces/../runs/../events", "/v1/workspaces/./runs/r1/events"):
        assert rust.routed(method, odd)
        assert anyio.run(rust.relay, method, odd, None, {}, None) is None and len(seen) == 1, odd
    calls.write_text("")                                    # not named: never sent
    os.utime(calls, (1, 1))
    assert anyio.run(rust.relay, method, "/v1/me", None, {}, None) is None and len(seen) == 1


def test_a_signed_launch_with_a_part_only_python_answers_runs_no_part_here(env, tmp_path, monkeypatch):  # noqa: F811
    """An agent's launch (signed, X-MB-As) asking for any part the Rust core doesn't answer is handed back (409) before
    any part runs: as few statements with three of the Rust core's own parts asked too as without them."""
    if both_cores.CORE != "rust":
        pytest.skip("the Rust core's hand-back")
    from messageboard.typed import launch
    from pointman.v1.launch_pb2 import Launch
    from pointman.v1.launch_service_pb2 import GetLaunchRequest
    c, run = env["client"], placed(env)
    c.get("/v1/workspaces/ws_1/launch", headers=env["james"])     # (starts the Rust core)
    (core,) = both_cores.LIVE.values()
    parts = {Launch.Part.Name(p)[5:].lower(): name for p, (name, _) in launch.calls(GetLaunchRequest()).items()}
    if not (python := [p for p, name in parts.items() if p != "themes" and f"pointman.v1.{name}" not in core.calls]):
        pytest.skip("every part is the Rust core's")
    calls = tmp_path / "rust-calls"
    calls.write_text('"~^GET /v1/workspaces/[^/]+/launch$" yes\n')
    monkeypatch.setenv("MB_RUST_URL", core.base)
    monkeypatch.setenv("MB_RUST_CALLS", str(calls))
    answers = []

    async def heard(r: httpx.Response):
        answers.append((r.status_code, r.headers["server-timing"].split('desc="')[1].split(" ")[0]))
    monkeypatch.setattr(rust, "_client", httpx.AsyncClient(base_url=core.base, event_hooks={"response": [heard]}))
    for only in ([python[0]], [python[0]], ["me", "members", "channels", python[0]]):   # (the first signs the token in)
        text, err = call(c, run, "get_launch", only=only)
        assert not err, text
    assert [s for s, _ in answers] == [409] * 3 and answers[1][1] == answers[2][1], answers
