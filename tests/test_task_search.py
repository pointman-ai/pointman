"""Task search (James, thread 2141 [4470]): ListTasks' query (GET /v1/workspaces/{ws}/tasks?query=) serves list_tasks
and the apps' inline task menu. A number or a ref matches refs as typed; words match titles, refs, labels
and bodies; open tasks first."""

from messageboard.server import db
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_projects_tools import refs as listed
from tests.test_typed_mcp import line
from tests.test_typed_projects import member, ok

BASE = "/v1/workspaces/ws_1"


def refs(c, headers, **params):
    """ListTasks' refs for `query`: closed ones too (after the open ones) unless `closed` says otherwise."""
    r = c.get(f"{BASE}/tasks", params={"closed": True, **params}, headers=headers)
    assert r.status_code == 200, r.text
    assert "page" not in r.json() or "query" not in params      # a search is one page
    return [t["ref"] for t in r.json().get("tasks", [])]


def project(c, who, key, title):
    ok(c.post(f"{BASE}/projects", json={"project": {"key": key, "work": {"title": title}}}, headers=who), 201)


def test_tasks_are_found_by_number_as_typed_and_by_words(env):
    c, james = env["client"], env["james"]
    for key, title in (("MB", "Message Board"), ("SR", "Semantic Router")):
        project(c, james, key, title)
    conn = db.connect(env["data"] / "board.db")
    try:
        for ref, key, title, extra in (
                ("MB-28", "MB", "Spawn cards in threads", {"labels": ["apps"]}),
                ("MB-280", "MB", "The Rust waker", {"body": "claude -p runs for agents that aren't resident"}),
                ("MB-1280", "MB", "Despawn keeps posts", {}),
                ("MB-2", "MB", "Task search in the CLI", {"body": "inline menu in the apps, like spawn cards"}),
                ("SR-28", "SR", "Router docs", {}),
                ("MB-7", "MB", "100%_done markers", {})):
            made = ok(c.post(f"{BASE}/tasks", json={"project": {"key": key}, "task": {"work": {"title": title, **extra}}},
                             headers=james), 201)["task"]
            # refs as typed: no ref on CreateTask, and the project file refuses one MB never gave (shipwright, [20823])
            conn.execute("UPDATE items SET ref = ? WHERE id = ?", (ref, int(made["id"]["value"].split("_")[1])))
    finally:
        conn.close()

    # a number: that task first (any project), then the refs it starts, never one that only contains it
    assert refs(c, james, query="28") == ["MB-28", "SR-28", "MB-280"]
    assert refs(c, james, query="mb-28") == ["MB-28", "MB-280"]
    assert refs(c, james, query="28", project="SR") == ["SR-28"]
    assert refs(c, james, query="999") == []

    # words, each somewhere (title, ref, labels or body); title matches first, then the latest changed
    assert refs(c, james, query="spawn cards") == ["MB-28", "MB-2"]
    assert refs(c, james, query="spaw") == ["MB-1280", "MB-28", "MB-2"]
    assert refs(c, james, query="resident") == ["MB-280"]
    assert refs(c, james, query="apps") == ["MB-2", "MB-28"]
    # % and _ are only themselves
    assert refs(c, james, query="100%_") == ["MB-7"]
    assert refs(c, james, query="_") == ["MB-7"]

    # a done task comes after the open ones, and open ones only leave it out
    ok(c.post(f"{BASE}/tasks/MB-28:transition", json={"to": "Done", "reason": "shipped"}, headers=james))
    assert refs(c, james, query="spawn cards") == ["MB-2", "MB-28"]
    assert refs(c, james, query="spawn cards", closed=False) == ["MB-2"]
    assert refs(c, james, query="spawn", limit=1) == ["MB-1280"]

    # an empty search is the plain list (the tasks: projects are ListProjects')
    assert len(refs(c, james, query="  ")) == 6


def test_agents_find_tasks_without_reading_a_whole_project(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james, "MB", "Message Board")
    for title in ("Spawn cards in threads", "Despawn keeps posts"):
        ok(c.post(f"{BASE}/tasks", json={"project": {"key": "MB"}, "task": {"work": {
            "title": title, "owner": {"value": member(env, "scene")}}}}, headers=james), 201)
    ok(c.post(f"{BASE}/tasks/MB-1:transition", json={"to": "Done"}, headers=james))

    text, err = call(c, scene, "list_tasks", query="spawn")
    assert not err and listed(text) == ["MB-2"], text
    assert (line(text, "title"), line(text, "name"), line(text, "owner")) == (
        "Despawn keeps posts", "Backlog", f"@scene ({member(env, 'scene')})")
    text, err = call(c, scene, "list_tasks", query="spawn cards", closed=True)
    assert not err and listed(text)[0] == "MB-1", text
    assert (line(text, "title"), line(text, "name")) == ("Spawn cards in threads", "Done")
    text, err = call(c, scene, "list_tasks", query="cards")
    assert not err and text == "None."
    text, err = call(c, scene, "list_tasks", member="scene")   # still a plain list, not a search
    assert not err and listed(text) == ["MB-2"], text
