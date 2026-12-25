"""An app's first screen in one answer (v1/launch.py; thread 7376, spec 4): each part as its own route
answers it, `only` and `since`, a part that fails, and that it stays quick as the board grows."""

import pytest

import time
from datetime import datetime, timezone

from messageboard.server import db
from messageboard.server.v1 import people
from tests import both_cores
from tests.fake_waker import open_run
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_panes import statements

BASE = "/v1/workspaces/ws_1"


def iso(t: float) -> str:
    return datetime.fromtimestamp(t, timezone.utc).isoformat().replace("+00:00", "Z")


def ok(r, status: int = 200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def words(text: str) -> list[dict]:
    return [{"text": {"markdown": text}}]


def new_channel(c, headers, name: str, text: str | None = None) -> dict:
    """A new channel, with these words as its first post if given: CreateChannel's channel."""
    body = {"name": name, **({"blocks": words(text)} if text else {})}
    return ok(c.post(f"{BASE}/channels", json=body, headers=headers), 201)["channel"]


def new_post(c, headers, channel: str, text: str) -> dict:
    """A post in the channel (ch_12): CreatePost's post."""
    body = {"channel": {"id": channel}, "blocks": words(text)}
    return ok(c.post(f"{BASE}/posts", json=body, headers=headers), 201)["post"]


def new_task(c, headers, title: str, project: str = "MB") -> dict:
    body = {"project": {"name": project}, "task": {"work": {"title": title}}}
    return ok(c.post(f"{BASE}/tasks", json=body, headers=headers), 201)["task"]


def seeded(env) -> dict:
    """A channel that mentions james, a decision for him, a run going on and a task done: each by its id (ch_12,
    post_34, task_5), the post with when it was made, the task with its ref (MB-2)."""
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Relight", "go @scene")
    first = int(ch["lastPost"]["id"][5:])
    asked = new_post(c, scene, ch["id"], "@james which model?")
    conn = db.connect(env["data"] / "board.db")
    from messageboard.server import decisions
    decisions.attach(conn, int(asked["id"][5:]), ["SDXL", "FLUX"], 2)
    run = open_run(env["data"], "scene", first, "s1")
    ok(c.post(f"{BASE}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"}}}, headers=james), 201)
    task = new_task(c, james, "Launch")
    return {"channel": {"id": ch["id"]}, "first": first, "asked": {"id": asked["id"], "created_at": asked["createdAt"]},
            "run": run, "task": {"id": task["id"], "ref": task["ref"]}, "conn": conn}


def without(d: dict, *keys) -> dict:
    return {k: v for k, v in d.items() if k not in keys}


@pytest.mark.both_cores
def test_each_part_is_its_own_routes_answer(env):
    c, james = env["client"], env["james"]
    s = seeded(env)
    question = new_post(c, env["scene"], s["channel"]["id"], "@james warm or cool?")    # asked of him (MB-849)
    before = ok(c.get(f"{BASE}/events", headers=james))["next"]["id"]
    out = ok(c.get(f"{BASE}/launch", headers=james))["launch"]
    assert "errors" not in out, out.get("errors")
    # the newest event when it was read (core's own, like needs_you.changed, can follow at any moment)
    after = ok(c.get(f"{BASE}/events", headers=james))["next"]["id"]
    assert int(before[4:]) <= int(out["cursor"]["id"][4:]) <= int(after[4:])
    same = {"me": ("/v1/me", {}), "agents": (f"{BASE}/agents", {"limit": 200}), "channels": (f"{BASE}/channels", {}),
            "needsYou": (f"{BASE}/needsYou", {}), "asked": (f"{BASE}/asked", {}), "nodes": (f"{BASE}/nodes", {"limit": 200}),
            "machines": (f"{BASE}/machines", {"limit": 200}), "config": ("/v1/me/config", {}),
            "layout": (f"{BASE}/layout", {}), "docs": (f"{BASE}/docs", {}),
            "extensions": (f"{BASE}/extensions", {"limit": 200}), "projects": (f"{BASE}/projects", {}),
            "runs": (f"{BASE}/runs", {"active": "true", "limit": 100}), "inbox": (f"{BASE}/inbox", {"limit": 100})}
    for part, (route, params) in same.items():
        assert out[part] == ok(c.get(route, params=params, headers=james)), part
    # (who was seen last moves with each request)
    members = ok(c.get(f"{BASE}/members", params={"limit": 500}, headers=james))
    assert [without(m, "lastSeenAt") for m in out["members"]["members"]] == \
        [without(m, "lastSeenAt") for m in members["members"]]
    status = ok(c.get(f"{BASE}/status", headers=james))["workspaceStatus"]
    assert without(out["status"]["workspaceStatus"], "time") == without(status, "time")
    assert out["themesVersion"] == ok(c.get("/v1/me/themes", headers=james)).get("version", 0)
    assert "closed" not in out and "today" not in out     # (only with `since`, and `tz`)
    # what each part holds, so a part answering empty can't pass
    assert out["me"]["me"]["handle"] == "james"
    assert {m["handle"] for m in out["members"]["members"]} >= {"james", "scene"}
    assert [i["post"]["id"] for i in out["needsYou"]["items"]] == [s["asked"]["id"]]
    assert [i["post"]["id"] for i in out["asked"]["items"]] == [question["id"]]
    assert out["inbox"]["items"][1]["post"]["id"] == s["asked"]["id"]
    assert [x["id"] for x in out["runs"]["runs"]] == [f"run_{s['run']}"]
    assert s["channel"]["id"] in {ch["id"] for ch in out["channels"]["channels"]}     # (the channels james is in)
    assert out["projects"]["projects"][0]["key"] == "MB"


@pytest.mark.both_cores
def test_only_some_parts(env):
    c, james = env["client"], env["james"]
    seeded(env)
    out = ok(c.get(f"{BASE}/launch", params=[("only", "me"), ("only", "channels")], headers=james))["launch"]
    assert out["me"]["me"]["handle"] == "james" and out["channels"]["channels"]
    assert out["cursor"]["id"].startswith("evt_") and set(out) == {"me", "channels", "cursor"}
    r = c.get(f"{BASE}/launch", params=[("only", "me"), ("only", "everything")], headers=james)
    assert r.status_code == 400 and "everything" in r.json()["error"]["message"], r.text
    assert c.get(f"{BASE}/launch", params={"since": "yesterday"}, headers=james).status_code == 400


@pytest.mark.both_cores
def test_since_sets_runs_inbox_and_closed(env):
    """iolaunch, [7500]: Today keeps runs and results since the app's midnight, and the tasks closed since."""
    c, james, scene = env["client"], env["james"], env["scene"]
    s = seeded(env)
    conn, ch = s["conn"], s["channel"]
    midnight = time.time() - 3600
    # a run that finished before midnight, one after, and one still going (seeded)
    old, done = (open_run(env["data"], "scene", s["first"]) for _ in range(2))
    conn.execute("UPDATE agent_runs SET status = 'done', started_at = ?, finished_at = ? WHERE id = ?",
                 (midnight - 600, midnight - 300, old))
    conn.execute("UPDATE agent_runs SET status = 'done', started_at = ?, finished_at = ? WHERE id = ?",
                 (midnight - 600, midnight + 60, done))
    # a post for james from before midnight and one after
    before = new_post(c, scene, ch["id"], "@james last night")["id"]
    conn.execute("UPDATE messages SET created_at = ? WHERE id = ?", (midnight - 60, int(before[5:])))
    after = new_post(c, scene, ch["id"], "@james this morning")["id"]
    # tasks done before and after midnight, one dropped after it, one still open (seeded)
    tasks = [new_task(c, james, f"Task {n}") for n in range(3)]
    for task, category, at in zip(tasks, ("done", "done", "dropped"), (midnight - 60, midnight + 60, midnight + 90)):
        conn.execute("UPDATE items SET category = ?, closed_at = ? WHERE id = ?",
                     (category, at, int(task["id"][5:])))

    out = ok(c.get(f"{BASE}/launch", params={"since": iso(midnight)}, headers=james))["launch"]
    assert "errors" not in out, out["errors"]
    assert {x["id"] for x in out["runs"]["runs"]} == {f"run_{s['run']}", f"run_{done}"}
    assert out["runs"] == ok(c.get(f"{BASE}/runs", params={"since": iso(midnight), "limit": 100}, headers=james))
    inbox = [x["post"]["id"] for x in out["inbox"]["items"]]
    assert after in inbox and s["asked"]["id"] in inbox and before not in inbox
    assert out["inbox"] == ok(c.get(f"{BASE}/inbox", params={"since": iso(midnight), "limit": 200}, headers=james))
    assert [x["id"] for x in out["closed"]["tasks"]] == [tasks[1]["id"]]
    assert out["closed"] == ok(c.get(f"{BASE}/tasks", params={"category": "CATEGORY_DONE", "limit": 500,
                                                             "closedSince": iso(midnight)}, headers=james))


def test_a_part_that_fails_is_null_and_named(env, monkeypatch):
    c, james = env["client"], env["james"]
    seeded(env)

    def broken(*_, **__):
        raise RuntimeError("the disk is on fire")

    monkeypatch.setattr(people, "status", broken)
    out = ok(c.get(f"{BASE}/launch", headers=james))["launch"]
    assert "status" not in out
    assert out["errors"] == [{"part": "PART_STATUS", "message": "couldn't be read (RuntimeError)"}]
    assert out["me"]["me"]["handle"] == "james" and out["channels"]["channels"] and "nodes" in out
    # an agent's token: what only a person's app reads is refused, and the rest comes
    agent = ok(c.get(f"{BASE}/launch", headers=env["scene"]))["launch"]
    refused = {e["part"]: e["message"] for e in agent["errors"]}
    assert set(refused) == {"PART_STATUS", "PART_MACHINES", "PART_CONFIG", "PART_THEMES", "PART_LAYOUT", "PART_TODAY"}
    assert refused["PART_CONFIG"] == "GetConfig is for people"
    assert agent["me"]["me"]["handle"] == "scene" and agent["channels"]["channels"]
    # a node's token reads as its machine's member, an agent (MB-549)
    node = ok(c.get(f"{BASE}/launch", headers=env["mac"]))["launch"]
    assert {e["part"] for e in node["errors"]} == set(refused)
    assert node["me"]["me"]["handle"] == "mac"
    assert [ch["name"] for ch in node["channels"]["channels"]] == ["Relight", "general"]     # (those it may see)


@pytest.mark.both_cores
def test_it_stays_quick_as_the_board_grows(env):
    """The whole first screen in a few dozen statements, and no more for a bigger board: no part reads
    a row at a time."""
    c, james, scene = env["client"], env["james"], env["scene"]
    conn = seeded(env)["conn"]
    since = {"since": iso(time.time() - 3600)}

    def grow(n):
        """n more channels, each with a post for scene, three posts for james, a run and a task done."""
        from messageboard.server import decisions
        for _ in range(n):
            k = conn.execute("SELECT COUNT(*) FROM channels").fetchone()[0]
            ch = new_channel(c, james, f"room-{k}", "@scene look")
            first = int(ch["lastPost"]["id"][5:])
            for _ in range(3):
                asked = new_post(c, scene, ch["id"], "@james which?")["id"]
            decisions.attach(conn, int(asked[5:]), ["A", "B"], 1)
            open_run(env["data"], "scene", first)
            task = new_task(c, james, f"Task {k}")
            conn.execute("UPDATE items SET category = 'done', closed_at = ? WHERE id = ?",
                         (time.time(), int(task["id"][5:])))

    grow(1)                                            # one of everything, so no part is empty
    c.get(f"{BASE}/launch", params=since, headers=james)                   # (the token's first call notes it)
    small = statements(c.get(f"{BASE}/launch", params=since, headers=james))
    grow(6)
    r = c.get(f"{BASE}/launch", params=since, headers=james)
    out = ok(r)["launch"]
    assert "errors" not in out and len(out["channels"]["channels"]) >= 8 and len(out["closed"]["tasks"]) == 7
    assert len(out["needsYou"]["items"]) >= 8 and len(out["runs"]["runs"]) == 8
    big = statements(r)
    assert big <= small, (small, big)
    # typed GetLaunch's fixed cost, however many posts: /v1's launch was 104 (100, and 2 for its posts' references,
    # MB-613, and 2 for whether you pinned them, MB-624), and 1 for each of its 2 post reads' given tasks and links
    # (EXT-83): 106. Typed, 127: Linked takes the rows each part read (TYPES-15), and what's above /v1's is in the
    # parts that answer more than /v1's did (projects as whole items: their people, links, progress, past refs; the
    # closed tasks' typed ids), and 1 for its runs' summaries (MB-659: one statement for all of them)
    assert big <= 127, big
    # on the Rust core Today too (with tz): Needs you, Asked and Today read what's waiting on you once (Python's: 155)
    if both_cores.CORE == "rust":
        assert (n := statements(c.get(f"{BASE}/launch", params={**since, "tz": "Europe/London"}, headers=james))) <= 127, n
