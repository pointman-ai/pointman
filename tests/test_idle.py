"""What /v1/health says to the provisioner of a sleeping core (idle.py; thread 9927): how long core has been idle,
the streams open, and when it next has something to do by itself. Only to a request that didn't come through Caddy."""

import time

from fastapi.testclient import TestClient

from messageboard.server import board, db, idle, thread_status
from messageboard.server.app import create_app
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_stream import HELLO, connect


def test_asked_directly_it_says_how_idle_it_is(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    app = create_app(tmp_path)
    with TestClient(app) as c:
        app.state.ctx.busy.last = time.monotonic() - 90          # nothing since 90 s ago
        r = c.get("/v1/health").json()
        assert r["ok"] and r["streams"] == 0 and r["next_due"] is None
        assert 89 <= r["idle_seconds"] < 100
        c.get("/v1/health")
        assert c.get("/v1/health").json()["idle_seconds"] >= 89      # the provisioner's own look isn't a request
        c.get("/api/health")
        assert c.get("/v1/health").json()["idle_seconds"] < 5        # anyone else's is


def test_through_caddy_it_says_only_that_it_is_up(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    with TestClient(create_app(tmp_path)) as c:
        r = c.get("/v1/health", headers={"X-Forwarded-For": "203.0.113.9"}).json()
        assert set(r) == {"ok", "version"}


def test_a_connected_stream_is_counted_and_keeps_it_busy(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    app = create_app(tmp_path)
    with TestClient(app) as c:
        with connect(c, make_token(tmp_path, "mac", "agent")):
            app.state.ctx.busy.last = time.monotonic() - 3600
            r = c.get("/v1/health").json()
            assert r["streams"] == 1 and r["idle_seconds"] == 0      # open: never idle, whatever the clock says
        assert c.get("/v1/health").json()["streams"] == 0
        assert c.get("/v1/health").json()["idle_seconds"] < 5        # (its end was the last thing)


def test_next_due_is_the_earliest_of_what_core_does_by_itself(env):
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    now = db.now()
    assert idle.next_due(conn, now) is None
    ids = dict(conn.execute("SELECT handle, id FROM members").fetchall())
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Loft", "body": "@scene relight the loft"}, headers=james).json()["id"]
    channel = board.message(conn, root)["channel_id"]
    # an agent promised a report in 45 min
    mid = board.post(conn, channel, ids["scene"], "on it", thread_id=root)
    thread_status.promise(conn, mid, expect="45m", waiting_on=None)
    assert abs(idle.next_due(conn, now) - (now + 45 * 60)) < 5
    # a GitHub watch due in 10 min, and a spawn card expiring in 20
    conn.execute("""INSERT INTO github_watches (repo, number, thread_id, member_id, created_at, due_at)
                    VALUES ('a/b', 1, ?, ?, ?, ?)""", (root, ids["scene"], now, now + 600))
    conn.execute("""INSERT INTO spawn_folders (workspace_id, channel_id, message_id, thread, asked_by, machine, folder,
                    handle, spawn, deadline, created_at, updated_at) VALUES (1, ?, ?, ?, ?, 'studio', '/x', 'scene', '{}',
                    ?, ?, ?)""", (channel, mid, root, ids["scene"], now + 1200, now, now))
    assert abs(idle.next_due(conn, now) - (now + 600)) < 5
    conn.execute("UPDATE github_watches SET done_at = ?", (now,))
    assert abs(idle.next_due(conn, now) - (now + 1200)) < 5
    # what's already past isn't due again; a reminder already sent isn't either
    assert abs(idle.next_due(conn, now + 1300) - (now + 45 * 60)) < 5
    meta = db.loads(board.message(conn, mid)["meta"], {})
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps({**meta, "reminded_at": now}), mid))
    assert idle.next_due(conn, now + 1300) is None
    conn.close()
