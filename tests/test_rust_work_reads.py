"""ListRuns, ListChannels and ListTasks on both cores: with MB_TEST_CORE=rust each answer the Rust core gives is
checked against Python's for the same request (the test's app, served for the Rust core), byte for byte as JSON."""

import json
import re
import time
from datetime import datetime

import httpx
import pytest

from messageboard.server import db
from tests import both_cores
from tests.test_at_work import channel_in, setup
from tests.test_board import env  # noqa: F401  (env is a fixture)

BASE = "/v1/workspaces/ws_1"
pytestmark = pytest.mark.both_cores


def ms(answer: dict) -> dict:
    """Times as whole milliseconds, as lib.rs `stamp` cuts them: Python writes a time kept as a float with its float
    noise (rust-core.md)."""
    def at(m) -> str:
        whole = datetime.fromisoformat(m[1] + "+00:00").timestamp()
        return f'"{round((whole + float("0" + (m[2] or ""))) * 1e6) // 1000} ms"'
    return json.loads(re.sub(r'"(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(\.\d+)?Z"', at, json.dumps(answer)))


def same(c, who, path: str, **params) -> dict:
    """The answer, and under rust the same as Python's (status and JSON) for the same request."""
    got = c.get(f"{BASE}/{path}", params=params, headers=who)
    for core in both_cores.LIVE.values():
        assert got.headers["x-pointman-core"] == "rust", path
        py = httpx.get(f"{core.python.url}{BASE}/{path}", params=params, headers=who)
        assert (got.status_code, ms(got.json())) == (py.status_code, ms(py.json())), (path, params)
    return got.json()


def test_runs_as_each_caller_sees_them(env):  # noqa: F811
    c, james, scene, editor, mac = env["client"], env["james"], env["scene"], env["editor"], env["mac"]
    work, first = setup(env)
    other, _ = channel_in(c, james, "Other", "hello")
    private = c.post("/api/dms", json={"handle": "editor"}, headers=scene).json()["id"]
    c.post(f"/api/channels/{private}/messages", json={"body": "@editor MB-2 between us"}, headers=scene)
    conn = db.connect(env["data"] / "board.db")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("scene", "editor")}
    now = time.time()
    for member, ch, status, started, finished, more in (
            ("scene", work, "running", now - 60, None, {"trigger_message_id": first, "activity": "Reading"}),
            ("scene", other, "done", now - 7200, now - 5400, {"summary": "Did it", "steps": 12, "cost_usd": 0.25}),
            ("editor", private, "cancelling", now - 30, None, {"activity": "Something private", "error": "x"}),
            ("editor", other, "failed", now - 600, now - 300, {"error": "boom"}),
            ("scene", work, "cancelled", now - 100, now - 90, {})):
        cols = ", ".join(["member_id", "channel_id", "status", "started_at", "finished_at", *more])
        conn.execute(f"INSERT INTO agent_runs ({cols}) VALUES ({', '.join('?' * (5 + len(more)))})",
                     (ids[member], ch, status, started, finished, *more.values()))
    hour_ago = time.strftime("%Y-%m-%dT%H:%M:%S.123456789Z", time.gmtime(now - 3600))
    for who in (james, scene, editor, mac):
        assert len(same(c, who, "runs")["runs"]) in (4, 5)
        same(c, who, "runs", active="true")
        same(c, who, "runs", since=hour_ago)
        page = same(c, who, "runs", **{"limit": 2})
        same(c, who, "runs", **{"limit": 2, "after": page["page"]["next"], "since": hour_ago})
        same(c, who, "runs", **{"channel": f"ch_{work}", "agent": "scene"})
        same(c, who, "runs", **{"channel": f"ch_{private}"})
        same(c, who, "runs", **{"agent": f"mem_{ids['editor']}", "limit": 0})
        same(c, who, "runs", **{"agent": "mem_999999", "after": "run_x"})
        same(c, who, "runs", **{"after": "job_1", "limit": 500})
        same(c, who, "runs", **{"channel": "chan_1"})
    hidden = same(c, james, "runs", **{"agent": "editor"})["runs"]
    assert [("channel" in r, "activity" in r) for r in hidden] == [(True, False), (False, False)]
    conn.close()
