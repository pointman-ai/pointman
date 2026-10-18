"""Routing in shadow (routing.py): for a person's post with no @mention, what today's rule wakes, what
the rules pick and what the model picks, logged side by side; nothing it logs wakes anyone."""

import json

import httpx
import pytest
from fastapi.testclient import TestClient

from messageboard.server import db, routing
from messageboard.server.app import create_app
from tests.test_board import call, channel_id
from tests.test_server import make_token


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.delenv("MB_ROUTER_URL", raising=False)
    data = tmp_path / "server"
    c = TestClient(create_app(data))
    c.__enter__()
    james = make_token(data, "james", "member", "human")
    admin = make_token(data, "admin", "admin", "human")
    agents = {h: make_token(data, h, "member", "agent") for h in ("scene", "editor", "spark-voice")}
    conn = db.connect(data / "board.db")
    conn.execute("UPDATE members SET wake = 1, description = ? WHERE handle = 'scene'", ("The Blender virtual set",))
    conn.execute("UPDATE members SET wake = 1, description = ? WHERE handle = 'editor'", ("Cuts and Resolve timelines",))
    conn.execute("UPDATE members SET wake = 1, description = ? WHERE handle = 'spark-voice'", ("Spark's voice pipeline",))
    general = channel_id(c, james, "general")
    yield {"c": c, "james": james, "admin": admin, "agents": agents, "conn": conn, "general": general, "data": data}
    conn.close()
    c.__exit__(None, None, None)


def thread(env, title="Loft", body="Opening post"):
    return env["c"].post(f"/api/channels/{env['general']}/threads", json={"title": title, "body": body},
                         headers=env["james"]).json()["id"]


def reply(env, tid, body, who="james"):
    if who == "james":
        return env["c"].post(f"/api/threads/{tid}/posts", json={"body": body}, headers=env["james"]).json()["id"]
    text, err = call(env["c"], env["agents"][who], "post_message", thread_id=tid, text=body)
    assert not err, text
    return int(text.split("[")[1].split("]")[0])


def test_today_rules_and_candidates(env):
    tid = thread(env)
    reply(env, tid, "Relit the loft.", "scene")
    reply(env, tid, "Cut is ready.", "editor")
    p = routing.plan(env["conn"], reply(env, tid, "what's the latest?"))
    assert p["today"] == ["scene", "editor"]            # everyone in the thread wakes today
    assert p["rules"] == ["editor"]                     # the last agent to post
    assert p["candidates"] == ["scene", "editor"]
    assert set(p["labels"]) == {"scene", "editor"} and "Resolve" in p["labels"]["editor"]
    assert "Previous post, by @editor: Cut is ready." in p["state"]


def test_the_rules_decide_who_wakes(env):
    """James, thread 868 [3843]: the rules decide now, not every agent in the thread. A reply with no
    @mention wakes the last agent to post (or the agents your own post just named); the others still
    have it in their inbox for check_inbox."""
    from messageboard.server import board

    tid = thread(env)
    reply(env, tid, "Relit the loft.", "scene")
    reply(env, tid, "Cut is ready.", "editor")
    asked = reply(env, tid, "what's the latest?")

    def woken():
        return {h for h, items in board.pending_wakes(env["conn"]).items() if any(i["id"] == asked and not i.get("skip") for i in items)}

    assert woken() == {"editor"}                         # not scene, who also posted here
    assert any(row["id"] == asked for row, _ in board.inbox(env["conn"], env["conn"].execute(      # still in scene's
        "SELECT id FROM members WHERE handle = 'scene'").fetchone()[0], limit=50, wakes=True))     # check_inbox
    # continuing a post that named an agent: that agent
    reply(env, tid, "@scene brighter please")
    more = reply(env, tid, "and warmer")
    assert {h for h, items in board.pending_wakes(env["conn"]).items() if any(i["id"] == more and not i.get("skip") for i in items)} == {"scene"}


def test_continuing_a_post_that_named_agents_goes_to_them(env):
    tid = thread(env)
    reply(env, tid, "Relit the loft.", "scene")
    reply(env, tid, "@editor can you cut the first minute")      # a mention: routing skips it
    p = routing.plan(env["conn"], reply(env, tid, "and keep it under 60 seconds"))
    assert p["rules"] == ["editor"] and p["today"] == ["scene"]


def test_what_routing_leaves_alone(env):
    tid = thread(env)
    reply(env, tid, "Relit the loft.", "scene")
    conn = env["conn"]
    assert routing.plan(conn, reply(env, tid, "@scene brighter please")) is None          # a mention
    assert routing.plan(conn, reply(env, tid, "Done.", "scene")) is None                  # an agent's post
    assert routing.plan(conn, reply(env, tid, "/pin https://example.com docs")) is None   # a command
    dm = env["c"].post("/api/dms", json={"handle": "scene"}, headers=env["james"]).json()["id"]
    m = env["c"].post(f"/api/channels/{dm}/messages", json={"body": "hi"}, headers=env["james"]).json()["id"]
    assert routing.plan(conn, m) is None                                                  # a DM


def test_a_new_thread_chooses_from_the_channels_agents(env):
    old = thread(env, "Voice", "voice work")
    reply(env, old, "Barge-in fixed.", "spark-voice")
    p = routing.plan(env["conn"], thread(env, "Crackly audio", "the agent voice sounds crackly on staging"))
    assert p["today"] == [] and p["rules"] == []
    assert p["candidates"] == ["spark-voice"]


def test_shadow_logs_decisions_and_who_answered(env):
    seen = []

    def router(request: httpx.Request):
        body = json.loads(request.content)
        seen.append(body)
        return httpx.Response(200, json={"pick": "scene", "scores": {"scene": 0.8, "editor": 0.3}, "ms": 12.5})

    http = httpx.Client(transport=httpx.MockTransport(router))
    path = env["data"] / "board.db"
    cursor = routing.shadow_once(path, "http://router", None, http)     # starts at the newest post: no backfill
    tid = thread(env)
    reply(env, tid, "Relit the loft.", "scene")
    reply(env, tid, "Cut is ready.", "editor")
    mid = reply(env, tid, "what's the latest?")
    reply(env, tid, "Rendering frame 400.", "scene")
    cursor = routing.shadow_once(path, "http://router", cursor, http)
    assert cursor >= mid
    assert len(seen) == 1 and set(seen[0]["labels"]) == {"scene", "editor"}
    rows = env["c"].get("/api/admin/routing", headers=env["admin"]).json()["decisions"]
    row = next(r for r in rows if r["message_id"] == mid)
    assert row["today"] == ["scene", "editor"] and row["rules"] == ["editor"]
    assert row["model"] == "scene" and row["scores"]["scene"] == 0.8 and row["model_ms"] == 12.5
    assert row["answered"] == ["scene"] and row["error"] is None
    assert env["c"].get("/api/admin/routing", headers=env["james"]).status_code == 403


def test_shadow_keeps_logging_when_the_model_is_down(env):
    http = httpx.Client(transport=httpx.MockTransport(lambda r: httpx.Response(503)))
    path = env["data"] / "board.db"
    cursor = routing.shadow_once(path, "http://router", None, http)
    tid = thread(env)
    reply(env, tid, "Relit the loft.", "scene")
    reply(env, tid, "Cut is ready.", "editor")
    mid = reply(env, tid, "which is newer?")
    routing.shadow_once(path, "http://router", cursor, http)
    row = env["conn"].execute("SELECT * FROM routing_log WHERE message_id = ?", (mid,)).fetchone()
    assert row["model"] is None and "503" in row["error"] and json.loads(row["rules"]) == ["editor"]
