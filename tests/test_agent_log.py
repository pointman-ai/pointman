"""Agents over time (agent_log.py, MB-54; James, thread 649 [2270]): every new agent, however it
arrives, is logged, charted by day, and the events behind a day can be listed."""

import time

from messageboard.server import admin, db, sessions
from tests.test_board import call, env  # noqa: F401  (env is a fixture)


def today() -> str:
    return time.strftime("%Y-%m-%d", time.gmtime())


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
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "help", "text": "hi"},
               headers=james).json()
    r = c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": "/spawn helper claude"}, headers=james)
    assert r.status_code in (200, 201), r.text

    events = c.get("/v1/workspaces/ws_1/telemetry/events",
                   params={"events": "agents", "from": today(), "to": today()}, headers=james).json()
    got = {(e["what"], e["agent"]) for e in events}
    assert {("joined", "tidy"), ("joined", "thumbs"), ("renamed", "tidy"), ("spawned", "helper")} <= got, got
    session = next(e for e in events if e["what"] == "joined" and e["how"] == "session")
    assert (session["by"], session["machine"], session["folder"]) == ("scene", "studio",
                                                                     "/Users/j/Documents/message-board")
    spawned = next(e for e in events if e["what"] == "spawned")
    assert spawned["by"] == "james" and spawned["thread"] == t["id"] and spawned["how"] == "/spawn"
    renamed = next(e for e in events if e["what"] == "renamed")
    assert renamed["old"] == "message-board-ab"
    assert events == sorted(events, key=lambda e: e["at"], reverse=True)

    # the panel: new agents and agents at work, by day, and it says what's behind a point
    board = c.get("/v1/workspaces/ws_1/telemetry", params={"days": 7}, headers=james).json()
    panel = next(p for p in board["panels"] if p["panel"] == "agents")
    assert panel["drill"] == {"events": "agents", "by": "day"}
    rows = panel["spec"]["data"]["rows"]
    new_today = next(r for r in rows if r[1] == "new" and str(r[0]).startswith(today()))
    assert new_today[2] >= 4
    # nonsense is refused
    assert c.get("/v1/workspaces/ws_1/telemetry/events", params={"events": "nope", "from": today(), "to": today()},
                 headers=james).status_code == 400
    assert c.get("/v1/workspaces/ws_1/telemetry/events", params={"events": "agents", "from": "2026-01-01",
                                                               "to": "2026-12-31"}, headers=james).status_code == 400


def test_the_day_view_charts_by_the_hour(env):  # noqa: F811
    """James, thread 649 [2350]: the day view showed nothing, a line through one point."""
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    try:
        scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        sessions.create(conn, "beef0000-1111", scene_id, "helper-x", "/tmp/x", "studio", "open")
    finally:
        conn.close()
    board = c.get("/v1/workspaces/ws_1/telemetry", params={"days": 1}, headers=james).json()
    panel = next(p for p in board["panels"] if p["panel"] == "agents")
    spec = panel["spec"]
    assert spec["type"] == "bar" and spec["data"]["columns"][0] == "time"
    assert all("T" in str(r[0]) and ":00:00" in str(r[0]) for r in spec["data"]["rows"])      # on the hour
    assert any(r[1] == "new" and r[2] >= 1 for r in spec["data"]["rows"])
    week = next(p for p in c.get("/v1/workspaces/ws_1/telemetry", params={"days": 7}, headers=james).json()["panels"]
                if p["panel"] == "agents")
    assert week["spec"]["data"]["columns"][0] == "day"
