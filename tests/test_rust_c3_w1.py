"""RankTask/RankEpic, DeleteTask/DeleteEpic, MoveTask/MoveEpic and DiscussTask/DiscussEpic on both cores (MB-1081):
two boards built the same way, and each write made on both. With MB_TEST_CORE=rust the first board's goes to the Rust
core and the second's to Python's, and their answers, the events each sent and the rows each left are checked to be
the same (times aside)."""

import difflib
import json
import re
import time
from contextlib import ExitStack

import httpx
import pytest
from fastapi.testclient import TestClient

from messageboard.server import db
from messageboard.server.app import create_app
from tests import both_cores
from tests.test_panes_per_device import app_token
from tests.test_rust_c3_reads import board, ok
from tests.test_rust_work_reads import BASE
from tests.test_server import make_token

pytestmark = pytest.mark.both_cores

# what's kept of each table, in order; times are left out (the boards are built seconds apart)
TABLES = {"items": "id", "item_moves": "id", "item_refs": "workspace_id, ref", "item_runs": "item_id, run_id",
          "item_people": "item_id, role, member_id", "item_links": "id", "mirror_items": "item_id, tool",
          "mirror_released": "tool, remote_id", "mirror_pending": "item_id, tool",
          "text_refs": "owner, owner_id, field, start", "text_refs_done": "owner, owner_id"}
# the events a write here sends (a watch's own, like needs_you.changed, come when they like)
KINDS = "(kind LIKE 'item.%' OR kind LIKE 'channel.%' OR kind LIKE 'post.%' OR kind IN ('work.updated', 'run.updated'))"


@pytest.fixture
def boards(tmp_path, monkeypatch):
    """Two boards (rust's, python's), each with James, scene, editor and the Mac's tokens, made in the same order."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_AGENT_REST", "1")
    with ExitStack() as stack:
        out = []
        for name in ("rust", "python"):
            data = tmp_path / name
            data.mkdir()
            app = create_app(data)
            client = stack.enter_context(TestClient(app))
            out.append({"client": client, "app": app, "data": data, "core": name,
                        "mac": make_token(data, "mac", "daemon", "agent"),
                        "james": make_token(data, "james", "member", "human"),
                        "scene": make_token(data, "scene", "member", "agent"),
                        "editor": make_token(data, "editor", "member", "agent")})
        yield out


def sql(env, q: str, args=()) -> list:
    conn = db.connect(env["data"] / "board.db")
    try:
        cur = conn.execute(q, args)
        return [dict(r) for r in cur.fetchall()] if cur.description else []
    finally:
        conn.close()


def built(env) -> None:
    """test_rust_c3_reads' board, then: a spare task with a remote copy, an epic with tasks and a subtask under it, a
    task in OPS taking the spare's slug, an archived project, a task with people and needs, an empty epic, a guest,
    James through an app, MB-2's own channel, and a run of scene's that's going."""
    c, james = env["client"], env["james"]
    board(env)

    def task(title, **more):
        return ok(c.post(f"{BASE}/tasks", json={"project": {"name": more.pop("project", "MB")},
                                                "task": {"work": {"title": title}, **more}}, headers=james), 201)["task"]

    def epic(title, project="MB"):
        return ok(c.post(f"{BASE}/epics", json={"project": {"name": project}, "epic": {"work": {"title": title}}},
                         headers=james), 201)["epic"]

    env["spare"] = task("Spare")                                        # MB-6
    env["umbrella"] = epic("Umbrella")                                  # MB-7
    under = task("Under", epic={"id": env["umbrella"]["id"]})           # MB-8
    task("Also under", epic={"id": env["umbrella"]["id"]})              # MB-9
    task("Subtask", parentTask={"id": under["id"]})                     # MB-10
    task("Spare", project="OPS")                                        # OPS-2: the slug "spare" there
    ok(c.post(f"{BASE}/projects", json={"project": {"key": "ARC", "work": {"title": "Old"}}}, headers=james), 201)
    env["gone"] = task("Gone", work={"title": "Gone", "doers": [{"name": "scene"}], "needs": [{"name": "MB-2"}]})   # MB-11
    env["empty"] = epic("Empty")                                        # MB-12
    ok(c.post(f"{BASE}/tasks/MB-2:discuss", headers=james))
    spare = int(env["spare"]["id"].split("_")[1])
    sql(env, "UPDATE items SET archived_at = 1 WHERE ref = 'ARC'")
    sql(env, "INSERT INTO mirror_items (item_id, tool, workspace_id, remote_id) VALUES (?, 'linear', 1, 'LIN-6')",
        (spare,))
    sql(env, "INSERT INTO mirror_pending (item_id, tool, at) VALUES (?, 'linear', 1)", (spare,))
    scene = sql(env, "SELECT id FROM members WHERE handle = 'scene'")[0]["id"]
    sql(env, "INSERT INTO agent_runs (member_id, channel_id, status, started_at) SELECT ?, MIN(id), 'running', ? "
             "FROM channels", (scene, time.time()))
    env["guest"] = make_token(env["data"], "guesty", "member", "human")
    sql(env, "UPDATE workspace_members SET role = 'guest' WHERE member_id = (SELECT id FROM members WHERE "
             "handle = 'guesty')")
    env["app"] = app_token(env["data"], "james", "Mac")


def timeless(answer):
    """An answer with its times as one word."""
    return json.loads(re.sub(r'"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z"', '"T"', json.dumps(answer)))


def state(env, since: int) -> dict:
    """The rows, without their times, and the events sent since `since`."""
    out = {}
    for table, order in TABLES.items():
        out[table] = [{k: v for k, v in r.items() if k not in ("at", "until") and not k.endswith("_at")}
                      for r in sql(env, f"SELECT * FROM {table} ORDER BY {order}")]
    out["channels"] = sql(env, "SELECT id, name, kind, item_id FROM channels ORDER BY id")
    out["audit"] = sql(env, "SELECT member_id, token_id, token_kind, action, target, detail FROM audit "
                            "WHERE action LIKE 'item.%' ORDER BY id")
    out["events"] = sql(env, f"SELECT kind, subject, channel_id, member_id FROM events WHERE id > ? AND {KINDS} "
                             "ORDER BY id", (since,))
    return out


def last_event(env) -> int:
    return sql(env, "SELECT COALESCE(MAX(id), 0) AS n FROM events")[0]["n"]


def send(env, who: str, method: str, path: str, body):
    """The request, to the board's own client (the Rust core for its calls, under rust) or, on the python board under
    rust, straight to Python's core."""
    kw = {"headers": env[who], **({"json": body} if body is not None else {})}
    if env["core"] == "python" and both_cores.CORE == "rust":
        live = both_cores.LIVE[db.postgres_url(env["data"] / "board.db")]
        return httpx.request(method, f"{live.python.url}{BASE}/{path}", **kw)
    return env["client"].request(method, f"{BASE}/{path}", **kw)


def both(boards, who: str, method: str, path: str, body=None, core: str = "rust") -> dict:
    """The write on both boards: the same status, answer, events and rows. Under rust, the first board's was answered
    by `core` (rust, or python when the Rust core hands it on)."""
    seen = []
    for env in boards:
        since = last_event(env)
        r = send(env, who, method, path, body)
        if env["core"] == "rust" and both_cores.CORE == "rust":
            assert r.headers["x-pointman-core"] == core, (path, body, r.text)
        seen.append(json.dumps({"status": r.status_code, "answer": timeless(r.json()), **state(env, since)},
                               indent=1, sort_keys=True, default=str).splitlines())
    mine, theirs = seen
    assert mine == theirs, "\n".join(difflib.unified_diff(theirs, mine, "python", "rust", lineterm=""))
    return json.loads("\n".join(mine))


def test_rank(boards):
    for env in boards:
        built(env)
    a = both(boards, "scene", "POST", "tasks/MB-6:rank", {"before": {"name": "MB-2"}})   # scene's run is at work on it
    assert a["status"] == 200 and a["item_runs"] and a["events"], a["events"]
    assert {e["kind"] for e in a["events"]} >= {"item.updated", "run.updated", "work.updated"}
    both(boards, "james", "POST", "tasks/MB-6:rank", {"after": {"name": "MB-4"}})
    both(boards, "james", "POST", "tasks/MB-6:rank", {"before": {"name": "MB-6"}})          # before itself
    both(boards, "james", "POST", "tasks/MB-6:rank", {"before": {"name": "MB-4"}, "after": {"name": "MB-2"}})
    both(boards, "james", "POST", "tasks:rank", {"task": {"name": "MB-2"}, "after": {"name": "MB-6"}})
    both(boards, "editor", "POST", "epics/MB-3:rank", {"after": {"name": "MB-7"}})
    both(boards, "james", "POST", "epics/MB-7:rank", {"before": {"id": boards[0]["empty"]["id"]}})
    for who, path, body in (
            ("james", "tasks/MB-6:rank", {}),                                     # neither: 400
            ("james", "tasks/MB-6:rank", {"before": {"name": "MB-1"}}),           # an epic: 404
            ("james", "tasks/MB-6:rank", {"after": {"id": "task_999999"}}),       # no such item: 404
            ("james", "tasks/MB-6:rank", {"before": {"id": "epic_1"}}),           # 422
            ("james", "tasks/MB-1:rank", {"before": {"name": "MB-2"}}),           # an epic as a task: 404
            ("james", "tasks/NOPE-1:rank", {"before": {"name": "MB-2"}}),
            ("guest", "tasks/MB-6:rank", {"before": {"name": "MB-2"}}),           # a guest: 403
            ("mac", "tasks/MB-6:rank", {"before": {"name": "MB-2"}})):            # a node isn't a caller: 403
        got = both(boards, who, "POST", path, body)
        assert got["status"] >= 400 and not got["events"], (path, body, got)


def test_move(boards):
    for env in boards:
        built(env)
    a = both(boards, "scene", "POST", "tasks/MB-6:move", {"to": {"name": "OPS"}})   # a new ref, slug spare-2, let go
    assert a["answer"]["task"]["work"]["slug"] == "spare-2" and a["mirror_released"] and not a["mirror_items"]
    assert [e["kind"] for e in a["events"]].count("item.moved") == 1 and a["item_runs"]
    e = both(boards, "james", "POST", "epics/MB-7:move", {"to": {"name": "OPS"}})    # with MB-8, MB-9 and MB-10
    assert [e_["kind"] for e_ in e["events"]].count("item.moved") == 4
    assert {r["ref"] for r in e["item_refs"]} >= {"MB-7", "MB-8", "MB-9", "MB-10"}
    both(boards, "james", "POST", "tasks/MB-4:move", {"to": {"name": "MB"}})         # where it is: nothing moves
    both(boards, "james", "POST", "tasks/MB-4:move", {"to": {"name": "MB"}, "epic": {"name": "MB-1"}},
         core="python")                                                                # a parent change: Python's
    both(boards, "james", "POST", "tasks/MB-4:move", {"to": {"name": "OPS"}, "epic": {"name": "MB-7"}})  # past ref
    both(boards, "james", "POST", "tasks/MB-2:move", {"to": {"name": "OPS"}, "revision": 0})          # stale: 409
    both(boards, "james", "POST", "tasks:move", {"task": {"name": "MB-2"}, "to": {"name": "OPS"}, "revision": -1})
    both(boards, "james", "POST", "epics/MB-3:move", {"to": {"name": "OPS"}})
    for who, path, body in (
            ("james", "tasks/MB-11:move", {"to": {"name": "OPS"}, "epic": {"name": "MB-1"}}),   # not in OPS: 400
            ("james", "tasks/MB-11:move", {"to": {"name": "ARC"}}),                             # archived: 400
            ("james", "tasks/MB-11:move", {"to": {"name": "NOPE"}}),                            # 404
            ("james", "tasks/MB-11:move", {"to": {"id": "project_2"}}),                         # an epic: 404
            ("james", "tasks/MB-11:move", {"to": {"name": "OPS"}, "epic": {"id": "epic_999999"}}),
            ("james", "tasks/MB-11:move", {}),                                                  # 422
            ("james", "epics/MB-11:move", {"to": {"name": "OPS"}}),                             # a task as an epic
            ("guest", "tasks/MB-11:move", {"to": {"name": "OPS"}})):
        got = both(boards, who, "POST", path, body)
        assert got["status"] >= 400 and not got["events"], (path, body, got)


def test_delete(boards):
    for env in boards:
        built(env)
    for who in ("scene", "editor", "guest", "mac"):                                   # not an owner's app: 403
        assert both(boards, who, "DELETE", "tasks/MB-11")["status"] == 403
    gone = both(boards, "app", "DELETE", "tasks/MB-11")                                # its people and needs go too
    assert gone["status"] == 200 and gone["answer"] == {} and gone["audit"][-1]["action"] == "item.delete"
    assert both(boards, "app", "DELETE", "tasks/MB-11")["status"] == 404
    assert both(boards, "app", "DELETE", "epics/MB-7")["status"] == 400                # items under it
    assert both(boards, "app", "DELETE", "epics/MB-2")["status"] == 404                # a task as an epic
    both(boards, "app", "DELETE", "epics/MB-12")
    both(boards, "app", "DELETE", "tasks/MB-2")                                       # its channel stays, no item's
    both(boards, "james", "DELETE", "tasks:delete", {"task": {"name": "MB-6"}})        # James's CLI is an app


def test_discuss(boards):
    for env in boards:
        built(env)
    for who in ("james", "scene", "guest"):
        both(boards, who, "POST", "tasks/MB-2:discuss")                                # its channel: only read
    both(boards, "guest", "POST", "tasks/MB-4:discuss", core="python")                 # a guest can't make one: 403
    made = both(boards, "scene", "POST", "tasks/MB-4:discuss", core="python")          # made, its first post: Python's
    assert made["answer"]["task"]["work"]["channel"]
    both(boards, "james", "POST", "tasks/MB-4:discuss")
    both(boards, "james", "POST", "epics/MB-1:discuss", core="python")
    both(boards, "james", "POST", "epics/MB-1:discuss")
    both(boards, "james", "POST", "epics/MB-2:discuss")                                # a task as an epic: 404
    both(boards, "james", "POST", "tasks:discuss", {"task": {"id": "task_999999"}})
