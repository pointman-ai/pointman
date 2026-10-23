"""An app's first screen in one answer (v1/launch.py; thread 7376, spec 4): each part as its own route
answers it, `only` and `since`, a part that fails, and that it stays quick as the board grows."""

import time
from datetime import datetime, timezone

from messageboard.server import db
from messageboard.server.v1 import people
from tests.fake_waker import open_run
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_panes import statements

BASE = "/v1/workspaces/ws_1"


def iso(t: float) -> str:
    return datetime.fromtimestamp(t, timezone.utc).isoformat().replace("+00:00", "Z")


def general(c, headers) -> str:
    return next(ch["id"] for ch in c.get(f"{BASE}/channels", headers=headers).json() if ch["name"] == "general")


def seeded(env) -> dict:
    """A thread that mentions james, a decision for him, a run going on and a task done."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = c.post(f"{BASE}/channels/{general(c, james)}/threads", json={"title": "Relight", "text": "go @scene"},
               headers=james).json()
    asked = c.post(f"{BASE}/threads/{t['id']}/posts", json={"text": "@james which model?"}, headers=scene).json()
    conn = db.connect(env["data"] / "board.db")
    from messageboard.server import decisions
    decisions.attach(conn, int(asked["id"][5:]), ["SDXL", "FLUX"], 2)
    run = open_run(env["data"], "scene", int(t["id"][4:]), "s1")
    c.post(f"{BASE}/items", json={"level": "project", "title": "Message Board", "key": "MB"}, headers=james)
    task = c.post(f"{BASE}/items", json={"level": "task", "title": "Launch", "parent": "MB"}, headers=james).json()
    return {"thread": t, "asked": asked, "run": run, "task": task, "conn": conn}


def without(d: dict, *keys) -> dict:
    return {k: v for k, v in d.items() if k not in keys}


def test_each_part_is_its_own_routes_answer(env):
    c, james = env["client"], env["james"]
    s = seeded(env)
    before = c.get(f"{BASE}/events", headers=james).json()["next"]
    r = c.get(f"{BASE}/launch", headers=james)
    assert r.status_code == 200, r.text
    out = r.json()
    assert out["errors"] == {}
    # the newest event when it was read (core's own, like needs_you.changed, can follow at any moment)
    after = c.get(f"{BASE}/events", headers=james).json()["next"]
    assert int(before[4:]) <= int(out["cursor"][4:]) <= int(after[4:])
    same = {"me": "/v1/me", "agents": f"{BASE}/agents", "channels": f"{BASE}/channels",
            "needs_you": f"{BASE}/needs-you", "nodes": f"{BASE}/nodes", "machine_keys": f"{BASE}/machines",
            "config": "/v1/me/config", "layout": f"{BASE}/layout", "docs": f"{BASE}/docs",
            "extensions": f"{BASE}/extensions", "projects": f"{BASE}/projects",
            "runs": f"{BASE}/runs?active=true&limit=100", "inbox": f"{BASE}/inbox?limit=100"}
    for part, route in same.items():
        assert out[part] == c.get(route, headers=james).json(), part
    # (who was seen last moves with each request)
    assert [without(m, "last_seen_at") for m in out["members"]] == \
        [without(m, "last_seen_at") for m in c.get(f"{BASE}/members", headers=james).json()]
    assert without(out["status"], "time") == without(c.get(f"{BASE}/status", headers=james).json(), "time")
    assert out["themes"] == {"version": c.get("/v1/me/themes", headers=james).json()["version"]}
    assert out["closed"] is None                          # (only with `since`)
    # what each part holds, so a part answering empty can't pass
    assert out["me"]["handle"] == "james" and {m["handle"] for m in out["members"]} >= {"james", "scene"}
    assert out["needs_you"][0]["post"]["id"] == s["asked"]["id"]
    assert out["inbox"]["items"][0]["post"]["id"] == s["asked"]["id"]
    assert [x["id"] for x in out["runs"]["items"]] == [f"run_{s['run']}"]
    assert "general" in {ch["name"] for ch in out["channels"]} and out["projects"][0]["key"] == "MB"


def test_only_some_parts(env):
    c, james = env["client"], env["james"]
    seeded(env)
    out = c.get(f"{BASE}/launch", params={"only": "me, channels"}, headers=james).json()
    assert out["me"]["handle"] == "james" and out["channels"] and out["cursor"].startswith("evt_")
    assert all(v is None for k, v in out.items() if k not in ("me", "channels", "cursor", "errors"))
    r = c.get(f"{BASE}/launch", params={"only": "me,everything"}, headers=james)
    assert r.status_code == 400 and "everything?" in r.json()["error"]["message"]
    assert c.get(f"{BASE}/launch", params={"since": "yesterday"}, headers=james).status_code == 400


def test_since_sets_runs_inbox_and_closed(env):
    """iolaunch, [7500]: Today keeps runs and results since the app's midnight, and the tasks closed since."""
    c, james, scene = env["client"], env["james"], env["scene"]
    s = seeded(env)
    conn, t = s["conn"], s["thread"]
    midnight = time.time() - 3600
    # a run that finished before midnight, one after, and one still going (seeded)
    old, done = (open_run(env["data"], "scene", int(t["id"][4:])) for _ in range(2))
    conn.execute("UPDATE agent_runs SET status = 'done', started_at = ?, finished_at = ? WHERE id = ?",
                 (midnight - 600, midnight - 300, old))
    conn.execute("UPDATE agent_runs SET status = 'done', started_at = ?, finished_at = ? WHERE id = ?",
                 (midnight - 600, midnight + 60, done))
    # a post for james from before midnight and one after
    before = c.post(f"{BASE}/threads/{t['id']}/posts", json={"text": "@james last night"}, headers=scene).json()
    conn.execute("UPDATE messages SET created_at = ? WHERE id = ?", (midnight - 60, int(before["id"][5:])))
    after = c.post(f"{BASE}/threads/{t['id']}/posts", json={"text": "@james this morning"}, headers=scene).json()
    # tasks done before and after midnight, one dropped after it, one still open (seeded)
    tasks = [c.post(f"{BASE}/items", json={"level": "task", "title": f"Task {n}", "parent": "MB"},
                    headers=james).json() for n in range(3)]
    for task, category, at in zip(tasks, ("done", "done", "dropped"), (midnight - 60, midnight + 60, midnight + 90)):
        conn.execute("UPDATE items SET category = ?, closed_at = ? WHERE id = ?", (category, at, int(task["id"][5:])))

    out = c.get(f"{BASE}/launch", params={"since": iso(midnight)}, headers=james).json()
    assert out["errors"] == {}
    assert {x["id"] for x in out["runs"]["items"]} == {f"run_{s['run']}", f"run_{done}"}
    assert out["runs"] == c.get(f"{BASE}/runs", params={"since": iso(midnight), "limit": 100}, headers=james).json()
    inbox = [x["post"]["id"] for x in out["inbox"]["items"]]
    assert after["id"] in inbox and s["asked"]["id"] in inbox and before["id"] not in inbox
    assert out["inbox"] == c.get(f"{BASE}/inbox", params={"since": iso(midnight), "limit": 200}, headers=james).json()
    assert [x["id"] for x in out["closed"]["items"]] == [tasks[1]["id"]]
    assert out["closed"] == c.get(f"{BASE}/items", params={"level": "task", "category": "done", "limit": 500,
                                                           "closed_since": iso(midnight)}, headers=james).json()


def test_a_part_that_fails_is_null_and_named(env, monkeypatch):
    c, james = env["client"], env["james"]
    seeded(env)

    def broken(*_):
        raise RuntimeError("the disk is on fire")

    monkeypatch.setattr(people, "status", broken)
    out = c.get(f"{BASE}/launch", headers=james).json()
    assert out["status"] is None and out["errors"] == {"status": "couldn't be read (RuntimeError)"}
    assert out["me"]["handle"] == "james" and out["channels"] and out["nodes"] is not None
    # an agent's token: what only a person's app reads is refused, and the rest comes
    agent = c.get(f"{BASE}/launch", headers=env["scene"]).json()
    assert set(agent["errors"]) == {"status", "machine_keys", "config", "themes", "layout"}
    assert agent["errors"]["config"] == "this needs an app signed in as a person"
    assert agent["me"]["handle"] == "scene" and agent["channels"]
    # a node's token reads as its machine's member, an agent (MB-549)
    node = c.get(f"{BASE}/launch", headers=env["mac"]).json()
    assert set(node["errors"]) == {"status", "machine_keys", "config", "themes", "layout"}
    assert node["me"]["handle"] == "mac" and node["channels"]


def test_it_stays_quick_as_the_board_grows(env):
    """The whole first screen in a few dozen statements, and no more for a bigger board: no part reads
    a row at a time."""
    c, james, scene = env["client"], env["james"], env["scene"]
    conn = seeded(env)["conn"]
    since = {"since": iso(time.time() - 3600)}

    def grow(n):
        """n more channels, each with a thread for scene, three replies for james, a run and a task done."""
        from messageboard.server import decisions
        for _ in range(n):
            k = conn.execute("SELECT COUNT(*) FROM channels").fetchone()[0]
            ch = c.post(f"{BASE}/channels", json={"name": f"room-{k}"}, headers=james).json()["id"]
            t = c.post(f"{BASE}/channels/{ch}/threads", json={"title": f"Topic {k}", "text": "@scene look"},
                       headers=james).json()
            for _ in range(3):
                asked = c.post(f"{BASE}/threads/{t['id']}/posts", json={"text": "@james which?"}, headers=scene).json()
            decisions.attach(conn, int(asked["id"][5:]), ["A", "B"], 1)
            open_run(env["data"], "scene", int(t["id"][4:]))
            task = c.post(f"{BASE}/items", json={"level": "task", "title": f"Task {k}", "parent": "MB"},
                          headers=james).json()
            conn.execute("UPDATE items SET category = 'done', closed_at = ? WHERE id = ?",
                         (time.time(), int(task["id"][5:])))

    grow(1)                                            # one of everything, so no part is empty
    c.get(f"{BASE}/launch", params=since, headers=james)                   # (the token's first call notes it)
    small = statements(c.get(f"{BASE}/launch", params=since, headers=james))
    grow(6)
    r = c.get(f"{BASE}/launch", params=since, headers=james)
    out = r.json()
    assert out["errors"] == {} and len(out["channels"]) >= 8 and len(out["closed"]["items"]) == 7
    assert len(out["needs_you"]) >= 8 and len(out["runs"]["items"]) == 8
    big = statements(r)
    assert big <= small, (small, big)
    # 100, and 2 for its posts' references (MB-613) and 2 for whether you pinned them (MB-624): a fixed cost, however
    # many posts
    assert big <= 104, big
