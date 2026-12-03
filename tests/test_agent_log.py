"""Agents over time (agent_log.py, MB-54; James, thread 649 [2270]): every new agent, however it
arrives, is logged, charted by day, and the events behind a day can be listed."""

import time
from datetime import datetime

import pytest

from messageboard.server import admin, db, sessions
from tests.fake_waker import channel, post
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_typed_projects import ok

pytestmark = pytest.mark.both_cores     # the Rust core answers some of these calls (tests/both_cores.py)

BASE = "/v1/workspaces/ws_1"


def today() -> str:
    return time.strftime("%Y-%m-%d", time.gmtime())


def events(c, who, kind="agents", start=None, end=None):
    """ListTelemetryEvents for the days given (today unless said)."""
    return c.get(f"{BASE}/telemetry/events", params={"events": kind, "fromDay": start or today(),
                                                     "toDay": end or today()}, headers=who)


def agents_panel(c, who, days) -> dict:
    return next(p for p in ok(c.get(f"{BASE}/telemetry", params={"days": days}, headers=who))["telemetry"]["panels"]
                if p["panel"] == "agents")


def test_agents_arriving_are_logged_and_charted(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    conn = db.connect(env["data"] / "board.db")
    try:
        # a session registering itself under an automatic name, and one added with mb member add
        scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        sessions.create(conn, "abcd1234-0000", scene_id, "message-board-ab", "/Users/j/Documents/message-board",
                        "studio", "open")
        with db.transaction(conn):
            admin.upsert_member(conn, "thumbs", kind="agent", description="thumbnails")
        # a rename
        mid = conn.execute("SELECT id FROM members WHERE handle = 'message-board-ab'").fetchone()[0]
        with db.transaction(conn):
            from messageboard.server import board
            board.rename(conn, mid, "tidy")
    finally:
        conn.close()
    # a /spawn (once a Mac has checked in, to run it)
    c.post("/api/agent/sessions", headers=env["mac"], json={"machine": "studio", "sessions": [
        {"session_id": "s-1", "name": "work", "cwd": "/Users/j/Documents/message-board", "status": "open"}]})
    ch = channel(env["data"], "help", "james", "hi")
    post(c, james, ch, "/spawn helper claude")

    got = ok(events(c, james))["telemetryEvents"]
    seen = {(e["what"], e["agent"]) for e in got}
    assert {("WHAT_JOINED", "tidy"), ("WHAT_JOINED", "thumbs"), ("WHAT_RENAMED", "tidy"),
            ("WHAT_SPAWNED", "helper")} <= seen, seen
    session = next(e for e in got if e["what"] == "WHAT_JOINED" and e.get("how") == "session")
    assert (session["by"], session["machine"]["name"], session["folder"]) == ("scene", "studio",
                                                                     "/Users/j/Documents/message-board")
    spawned = next(e for e in got if e["what"] == "WHAT_SPAWNED")
    assert spawned["by"] == "james" and spawned["channel"] == {"id": f"ch_{ch}"} and spawned["how"] == "/spawn"
    renamed = next(e for e in got if e["what"] == "WHAT_RENAMED")
    assert renamed["old"] == "message-board-ab"
    # by time, not text: a whole second prints without its fraction (…34Z sorts above …34.004Z as text)
    assert got == sorted(got, key=lambda e: datetime.fromisoformat(e["at"]), reverse=True)

    # the panel: new agents and agents at work, by day, and it says what's behind a point
    panel = agents_panel(c, james, 7)
    assert panel["drill"] == "agents"                                     # (by day)
    rows = panel["chart"]["data"]["rows"]
    new_today = next(r for r in rows if r[1] == "new" and str(r[0]).startswith(today()))
    assert new_today[2] >= 4
    # nonsense is refused
    assert events(c, james, kind="nope").status_code == 400
    assert events(c, james, start="2026-01-01", end="2026-12-31").status_code == 400


def test_the_day_view_charts_by_the_hour(env):  # noqa: F811
    """James, thread 649 [2350]: the day view showed nothing, a line through one point."""
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    try:
        scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        sessions.create(conn, "beef0000-1111", scene_id, "helper-x", "/tmp/x", "studio", "open")
    finally:
        conn.close()
    spec = agents_panel(c, james, 1)["chart"]
    assert spec["type"] == "TYPE_BAR" and spec["data"]["columns"][0] == "time"
    assert all("T" in str(r[0]) and ":00:00" in str(r[0]) for r in spec["data"]["rows"])      # on the hour
    assert any(r[1] == "new" and r[2] >= 1 for r in spec["data"]["rows"])
    assert agents_panel(c, james, 7)["chart"]["data"]["columns"][0] == "day"
