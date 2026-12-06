"""GetTask, ListEpics, GetEpic and ListMoves on both cores (MB-1081): with MB_TEST_CORE=rust each answer the Rust core
gives is checked against Python's for the same request (status and JSON), for each kind of caller."""

import time

import pytest

from messageboard.server import db
from tests.test_at_work import setup
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_rust_work_reads import BASE, same

pytestmark = pytest.mark.both_cores


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def board(env) -> dict:
    """MB (epic MB-1, task MB-2 under it), a sub-epic MB-3 and its task MB-4, OPS, a task moved from MB to OPS,
    and moves of every shape on MB-2."""
    c, james = env["client"], env["james"]
    setup(env)
    ok(c.post(f"{BASE}/projects", json={"project": {"key": "OPS", "work": {"title": "Ops"}}}, headers=james), 201)
    sub = ok(c.post(f"{BASE}/epics", json={"project": {"name": "MB"}, "epic": {
        "parentEpic": {"name": "MB-1"}, "work": {"title": "Sub epic", "body": "Under MB-1, see @scene"},
        "priority": "PRIORITY_HIGH", "estimate": 3}}, headers=james), 201)["epic"]
    ok(c.post(f"{BASE}/tasks", json={"project": {"name": "MB"}, "task": {"epic": {"id": sub["id"]},
                                                                         "work": {"title": "Deep"}}}, headers=james), 201)
    moving = ok(c.post(f"{BASE}/tasks", json={"project": {"name": "MB"}, "task": {"work": {"title": "Moving"}}},
                       headers=james), 201)["task"]
    ok(c.post(f"{BASE}/tasks/{moving['ref']}:move", json={"to": {"name": "OPS"}}, headers=james))
    ok(c.post(f"{BASE}/epics/MB-1:transition", headers=james, json={"to": "active"}))
    tr = ok(c.post(f"{BASE}/tasks/MB-2:transition", headers=env["scene"], json={
        "to": "active", "reason": "starting", "evidence": "https://github.com/pointman-ai/pointman/pull/1"}))
    ok(c.post(f"{BASE}/moves/{tr['move']['id']}:undo", headers=james))
    conn = db.connect(env["data"] / "board.db")
    task = conn.execute("SELECT id FROM items WHERE ref = 'MB-2'").fetchone()[0]
    conn.execute("INSERT INTO item_moves (workspace_id, item_id, from_state, to_state, from_category, to_category, "
                 "reason, evidence, at) VALUES (1, ?, 'Backlog', 'Done', 'backlog', 'done', NULL, ?, ?)",
                 (task, db.dumps({"url": "https://github.com/a/b/pull/2", "event": "pr.merged", "sha": "abc",
                                  "n": 2, "deep": {"x": [1, 2.5]}}), time.time()))
    return {"moving": moving, "sub": sub}


def test_tasks_and_epics_one_by_one(env):  # noqa: F811
    c = env["client"]
    b = board(env)
    for who in (env["james"], env["scene"], env["editor"], env["mac"]):
        for path in ("tasks/MB-2", "tasks/mb-2", "tasks/MB-4", f"tasks/{b['moving']['id']}",
                     f"tasks/{b['moving']['ref']}", "tasks/MB-5", "tasks/MB-1", "tasks/task_999999", "tasks/NOPE-1",
                     "epics/MB-1", f"epics/{b['sub']['id']}", "epics/MB-2", "epics/epic_999999"):
            same(c, who, path)
        same(c, who, "tasks:get", task="MB-2")
        same(c, who, "tasks:get")                                  # no task: 422


def test_epics_listed(env):  # noqa: F811
    c = env["client"]
    board(env)
    for who in (env["james"], env["scene"], env["editor"], env["mac"]):
        same(c, who, "epics")
        same(c, who, "epics", closed="true")
        same(c, who, "epics", project="MB")
        same(c, who, "epics", project="OPS")
        same(c, who, "epics", parent_epic="MB-1")
        same(c, who, "epics", parent_epic="MB-2")                  # a task: not there
        same(c, who, "epics", category="CATEGORY_ACTIVE")
        same(c, who, "epics", query="sub")
        same(c, who, "epics", member="james", closed="true")
        page = same(c, who, "epics", limit=1)
        same(c, who, "epics", limit=1, after=page["page"]["next"])
        same(c, who, "epics", limit=0)


def test_moves(env):  # noqa: F811
    c = env["client"]
    b = board(env)
    for who in (env["james"], env["scene"], env["editor"], env["mac"]):
        got = same(c, who, "moves", task="MB-2") if who != env["mac"] else got   # (a node isn't a caller: 403)
        if who == env["mac"]:
            same(c, who, "moves", task="MB-2")
        same(c, who, "moves", epic="MB-1")
        same(c, who, "moves", task=b["moving"]["ref"])
        same(c, who, "moves", task="MB-1")                         # an epic: not there
        same(c, who, "moves", project="MB")
        same(c, who, "moves", task="task_999999")
        same(c, who, "moves")                                      # no item: 422
    assert [m.get("event") for m in got["moves"]][:1] == ["pr.merged"] and got["moves"][0]["detail"]["n"] == 2
