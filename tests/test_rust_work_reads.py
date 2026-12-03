"""ListRuns, ListChannels and ListTasks on both cores: with MB_TEST_CORE=rust each answer the Rust core gives is
checked against Python's for the same request (the test's app, served for the Rust core), byte for byte as JSON."""

import difflib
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
        mine, theirs = [json.dumps([r.status_code, ms(r.json())], indent=1, sort_keys=True).splitlines()
                        for r in (got, py)]
        assert mine == theirs, "\n".join(difflib.unified_diff(theirs, mine, "python", "rust", lineterm=""))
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
        page = same(c, who, "runs", limit=2)
        same(c, who, "runs", limit=2, after=page["page"]["next"], since=hour_ago)
        same(c, who, "runs", channel=f"ch_{work}", agent="scene")
        same(c, who, "runs", channel=f"ch_{private}")
        same(c, who, "runs", agent=f"mem_{ids['editor']}", limit=0)
        same(c, who, "runs", agent="mem_999999", after="run_x")
        same(c, who, "runs", after="job_1", limit=500)
        same(c, who, "runs", agent="nobody")
        same(c, who, "runs", channel="chan_1")
    hidden = same(c, james, "runs", agent="editor")["runs"]
    assert [("channel" in r, "activity" in r) for r in hidden] == [(True, False), (False, False)]
    conn.close()


def test_channels_as_each_caller_sees_them(env):  # noqa: F811
    c, james, scene, editor, mac = env["client"], env["james"], env["scene"], env["editor"], env["mac"]
    work, _ = setup(env)                           # MB-2 named in its first post
    other, _ = channel_in(c, james, "Other", "hello @scene")
    quiet, _ = channel_in(c, james, "Quiet", "nothing here")
    c.post(f"/api/channels/{other}/messages", json={"body": "and again @scene"}, headers=james)
    c.post(f"/api/channels/{work}/messages", json={"body": "on it"}, headers=scene)
    dm = c.post("/api/dms", json={"handle": "editor"}, headers=scene).json()["id"]
    c.post(f"/api/channels/{dm}/messages", json={"body": "@editor between us"}, headers=scene)
    c.post("/api/dms", json={"handle": "james"}, headers=scene)     # a DM with no posts isn't listed
    conn = db.connect(env["data"] / "board.db")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("james", "scene")}
    task = conn.execute("SELECT id FROM items WHERE ref = 'MB-2'").fetchone()[0]
    conn.execute("UPDATE channels SET item_id = ?, topic = 'the work' WHERE id = ?", (task, quiet))
    conn.execute("UPDATE channels SET archived_at = ?, archived_by = ? WHERE id = ?",
                 (time.time(), ids["james"], other))
    conn.execute("UPDATE channel_members SET left_at = ? WHERE channel_id = ? AND member_id = ?",
                 (time.time(), quiet, ids["james"]))
    grp = conn.execute("INSERT INTO groups (workspace_id, member_id, name, rank) VALUES (1, ?, 'Mine', 'a') "
                       "RETURNING id", (ids["james"],)).fetchone()[0]
    conn.execute("INSERT INTO group_channels (member_id, channel_id, group_id, rank) VALUES (?, ?, ?, 'a')",
                 (ids["james"], work, grp))
    for path, paused in (("old", 0), ("renders", 1)):
        conn.execute("INSERT INTO syncs (path, channel_id, created_at, paused) VALUES (?, ?, ?, ?)",
                     (path, work, time.time(), paused))
    for who in (james, scene, editor, mac):
        same(c, who, "channels")
        same(c, who, "channels", kind="KIND_DM")
        same(c, who, "channels", kind="KIND_CHANNEL", archived="true")
        page = same(c, who, "channels", limit=1)
        if "page" in page:
            same(c, who, "channels", limit=1, after=page["page"]["next"])
        for item in ("MB-2", f"task_{task}", "MB", "MB-1", "MB-99", "task_999999"):
            same(c, who, "channels", item=item)
        same(c, who, "channels", item="MB-2", archived="true")
        same(c, who, "channels", group=f"grp_{grp}")
        same(c, who, "channels", group="grp_9999999999999999999")
        same(c, who, "channels", limit=0)
        same(c, who, "channels", after="cur_x")
        same(c, who, "channels", after="9")
    mine = same(c, james, "channels")["channels"]
    assert [ch["id"] for ch in mine] == [f"ch_{work}"]
    assert mine[0]["sync"] == {"id": mine[0]["sync"]["id"], "path": "renders", "paused": True}
    conn.close()
