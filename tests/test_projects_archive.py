"""Archived projects (MB-537; James, thread 2141 [16315], [16335]): archiving a board takes it out of the project
lists, task search and auto mode, and keeps it, read by its key, until it's restored. Any person in the workspace
may; an agent only a board it owns (shipwright [16328])."""

from types import SimpleNamespace

import pytest

from messageboard.server import admin, db, project_auto
from messageboard.server import projects as pj
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_typed_events import cursor, since
from tests.test_typed_mcp import line
from tests.test_typed_projects import member, ok

BASE = "/v1/workspaces/ws_1"


@pytest.fixture(autouse=True)
def no_cooldown(monkeypatch):
    """A task in Todo is ready at once here, as in test_project_auto (MB-534)."""
    monkeypatch.setattr(project_auto, "COOLDOWN", 0)


def board(c, who, env, key="MB", owner=None, auto=False) -> list[str]:  # noqa: F811
    """A project with two tasks, the first with a post about it in its thread; the tasks' refs."""
    r = c.post(f"{BASE}/projects", headers=who, json={"project": {
        "key": key, "auto": auto, "work": {"title": "Message Board",
                                          **({"owner": {"value": member(env, owner)}} if owner else {})}}})
    assert r.status_code == 201, r.text
    refs = []
    for title in ("Archive a board", "Restore it"):
        r = c.post(f"{BASE}/tasks", headers=who, json={"project": {"key": key}, "task": {
            "work": {"title": title, "owner": {"value": member(env, "james")}}}})
        assert r.status_code == 201, r.text
        refs.append(r.json()["task"]["ref"])
    ok(c.post(f"{BASE}/tasks/{refs[0]}:discuss", headers=who))
    return refs


def sql(env, query, args=()):
    conn = db.connect(env["data"] / "board.db")
    try:
        return [tuple(r) for r in conn.execute(query, args).fetchall()]
    finally:
        conn.close()


def tasks(c, who, **params) -> list[str]:
    """ListTasks' refs, open ones."""
    return [t["ref"] for t in ok(c.get(f"{BASE}/tasks", headers=who, params=params)).get("tasks", [])]


def listed(c, who, archived=False) -> list[str]:
    return [p["key"] for p in ok(c.get(f"{BASE}/projects", headers=who,
                                       params={"archived": archived})).get("projects", [])]


def project_events(c, who, after) -> list[dict]:
    """The project.archived and project.restored events since `after`: each its kind and the event."""
    return [(k, e) for e in since(c, who, after).get("events", []) for k in ("projectArchived", "projectRestored")
            if k in e]


def test_a_board_is_archived_restored_and_archived_again(env):  # noqa: F811
    """MB-537's done check: archived, it leaves the lists and task search and stays readable by its key; restored,
    it's back as it was; archived again, the same. Nothing of it is deleted, the posts about it least of all."""
    c, james = env["client"], env["james"]
    a, b = board(c, james, env)
    board(c, james, env, key="PFE")
    after = cursor(c, james)
    rows_before = sql(env, "SELECT COUNT(*) FROM items WHERE ref LIKE 'MB%'")
    posts = sql(env, "SELECT id, item_id FROM messages WHERE item_id IS NOT NULL ORDER BY id")

    r = c.post(f"{BASE}/projects/MB:archive", headers=james)
    assert r.status_code == 200, r.text
    out = r.json()["project"]
    assert (out["key"], out["work"]["title"], "source" in out) == ("MB", "Message Board", False)   # (core's own)
    assert out["archivedAt"].endswith("Z")
    # out of the lists and task search
    assert listed(c, james) == ["PFE"] and listed(c, james, archived=True) == ["MB"]
    assert ok(c.get(f"{BASE}/projects", headers=james, params={"archived": True}))["projects"][0]["archivedAt"] == \
        out["archivedAt"]
    assert tasks(c, james) == ["PFE-1", "PFE-2"]
    assert tasks(c, james, member="@james") == ["PFE-1", "PFE-2"]
    assert tasks(c, james, query="archive") == ["PFE-1"] and tasks(c, james, query="MB-1") == [] and \
        tasks(c, james, query="1") == ["PFE-1"]
    text, err = call(c, env["scene"], "list_tasks", query="archive")
    assert not err and "PFE-1" in text and "MB-1" not in text
    text, err = call(c, env["scene"], "search_threads", query="archive", kinds=["item"])
    assert not err and "PFE-1" in text and "MB-1" not in text
    reply = ok(c.post(f"{BASE}/commands/tasks:run", headers=james, json={"args": "list --query archive"}))["reply"]
    assert "PFE-1" in reply and "MB-1" not in reply
    # read by its key, as it was
    assert tasks(c, james, project="MB") == [a, b] and tasks(c, james, project="MB", query="restore") == [b]
    assert ok(c.get(f"{BASE}/projects/MB", headers=james))["project"]["archivedAt"] == out["archivedAt"]
    item = ok(c.get(f"{BASE}/tasks/{a}", headers=james))["task"]
    assert item["work"]["state"]["name"] == "Backlog"
    assert c.get(f"{BASE}/projects/MB/file", headers=james).status_code == 200
    # once only
    r = c.post(f"{BASE}/projects/MB:archive", headers=james)
    assert r.status_code == 409 and r.json()["error"]["message"] == "MB is archived already"

    r = c.post(f"{BASE}/projects/MB:restore", headers=james)
    assert r.status_code == 200 and "archivedAt" not in r.json()["project"]
    assert listed(c, james) == ["MB", "PFE"] and listed(c, james, archived=True) == []
    assert sorted(tasks(c, james, query="archive")) == [a, "PFE-1"]
    assert c.post(f"{BASE}/projects/MB:restore", headers=james).json()["error"]["message"] == "MB isn't archived"

    assert c.post(f"{BASE}/projects/MB:archive", headers=james).status_code == 200
    assert listed(c, james) == ["PFE"]
    # nothing went: its items, and the posts about them, as they were
    assert sql(env, "SELECT COUNT(*) FROM items WHERE ref LIKE 'MB%'") == rows_before
    assert sql(env, "SELECT id, item_id FROM messages WHERE item_id IS NOT NULL ORDER BY id") == posts
    # each in the activity log, with the project and the live list, and audited
    events = project_events(c, james, after)
    assert [k for k, _ in events] == ["projectArchived", "projectRestored", "projectArchived"]
    assert all(e[k]["project"]["key"] == "MB" and "thread" not in e for k, e in events)
    # (each with the list as it is when read, as project.updated has it)
    assert all([(p["key"], p["work"]["title"], "source" in p, "archivedAt" in p) for p in e[k]["projects"]] ==
               [("PFE", "Message Board", False, False)] for k, e in events)
    assert [r for r in sql(env, "SELECT action, target FROM audit WHERE action LIKE 'project.%' ORDER BY id")] == \
        [("project.archive", "MB"), ("project.restore", "MB"), ("project.archive", "MB")]


def test_people_archive_any_board_and_agents_only_their_own(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    board(c, james, env, owner="scene")
    board(c, james, env, key="ORF")
    r = c.post(f"{BASE}/projects/MB:archive", headers=editor)
    assert r.status_code == 403
    assert r.json()["error"]["message"] == "an agent can archive only a project it owns: MB's owner is @scene"
    assert c.post(f"{BASE}/projects/MB:archive", headers=scene).status_code == 200
    r = c.post(f"{BASE}/projects/MB:restore", headers=editor)
    assert r.status_code == 403 and "an agent can restore only a project it owns" in r.json()["error"]["message"]
    assert c.post(f"{BASE}/projects/MB:restore", headers=scene).status_code == 200
    r = c.post(f"{BASE}/projects/ORF:archive", headers=scene)
    assert r.status_code == 403 and r.json()["error"]["message"].endswith("ORF has no owner")
    # any person in the workspace; not a guest, a node, or a projects token (an agent applying files as its person)
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.post(f"{BASE}/projects/ORF:archive", headers=olive).status_code == 200
    sql(env, "UPDATE workspace_members SET role = 'guest' WHERE member_id = (SELECT id FROM members "
             "WHERE handle = 'olive') RETURNING member_id")
    assert c.post(f"{BASE}/projects/ORF:restore", headers=olive).status_code == 403
    assert c.post(f"{BASE}/projects/MB:archive", headers=env["mac"]).status_code == 403
    conn = db.connect(env["data"] / "board.db")
    token = admin.create_token(conn, "agents-apply", "projects", "james")
    conn.close()
    r = c.post(f"{BASE}/projects/MB:archive", headers={"Authorization": f"Bearer {token}"})
    assert r.status_code == 403 and "a projects token" in r.json()["error"]["message"]
    # only projects, by their keys
    assert c.post(f"{BASE}/projects/MB-1:archive", headers=james).status_code == 422     # (a task's ref isn't a key)
    assert c.post(f"{BASE}/projects/NOPE:archive", headers=james).status_code == 404


def test_the_slash_command_and_the_tool_archive_and_restore(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    board(c, james, env, owner="scene")
    run = lambda who, text: c.post(f"{BASE}/commands/projects:run", headers=who,  # noqa: E731
                                   json={"args": text.removeprefix("/projects").strip()})
    r = run(james, "/projects archive MB")                 # the .proto's ArchiveProject (TYPES-8)
    assert r.status_code == 200 and '"archivedAt"' in r.json()["reply"], r.text
    assert '"key": "MB"' not in run(james, "/projects list").json()["reply"]
    assert '"key": "MB"' in run(james, "/projects list --archived").json()["reply"]
    assert run(james, "/projects archive MB").json()["error"]["message"] == "MB is archived already"
    r = run(james, "/projects restore MB")
    assert r.status_code == 200 and '"archivedAt"' not in r.json()["reply"], r.text
    assert run(james, "/projects archive").status_code == 400
    assert run(env["editor"], "/projects archive MB").status_code == 403

    text, err = call(c, scene, "archive_project", project="MB")
    assert not err and line(text, "key") == "MB" and line(text, "archived_at").startswith("20"), text
    assert listed(c, james) == []
    text, err = call(c, scene, "get_project", project="MB")
    assert not err and line(text, "archived_at").startswith("20"), text
    assert not call(c, scene, "get_project_file", project="MB")[1]    # still read by its key
    text, err = call(c, env["editor"], "restore_project", project="MB")
    assert err and "an agent can restore only a project it owns" in text
    text, err = call(c, scene, "restore_project", project="MB")
    assert not err and "archived_at" not in text, text
    text, err = call(c, scene, "update_project", project="MB", goal="Ship it")
    assert not err and line(text, "goal") == "Ship it"
    assert ok(c.get(f"{BASE}/projects/MB", headers=james))["project"]["goal"] == "Ship it"


def test_two_archives_at_once_archive_it_once(env):  # noqa: F811
    """A double tap (shipwright, 2141 [16578]): both read the board live, and the second write finds it archived and is
    refused, so there's one event and one audit row. The same for restore."""
    c, james = env["client"], env["james"]
    board(c, james, env)
    after = cursor(c, james)
    conn = db.connect(env["data"] / "board.db")
    try:
        me = SimpleNamespace(member_id=conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0])
        for change, refused in ((pj.archive, "MB is archived already"), (pj.restore, "MB isn't archived")):
            seen = pj.item(conn, 1, "MB")              # as each tap read it, before either wrote
            with db.transaction(conn):
                change(conn, seen, me)
            with pytest.raises(pj.ProjectError, match=refused), db.transaction(conn):
                change(conn, seen, me)
    finally:
        conn.close()
    events = [k for k, _ in project_events(c, james, after)]
    assert events == ["projectArchived", "projectRestored"]
    assert sql(env, "SELECT action FROM audit WHERE action LIKE 'project.%' ORDER BY id") == \
        [("project.archive",), ("project.restore",)]


def test_an_archived_board_is_out_of_auto_mode(env):  # noqa: F811
    """Its tasks are never ready, so its items wake nobody; restored, auto mode picks it up again."""
    c, james, scene = env["client"], env["james"], env["scene"]
    ok(c.post(f"{BASE}/projects", headers=james, json={"project": {"key": "PFE", "work": {"title": "Projects first"},
                                                                   "auto": True}}), 201)
    made = []
    for title in ("Cut it", "Grade it"):
        made.append(ok(c.post(f"{BASE}/tasks", headers=james, json={
            "project": {"key": "PFE"}, "state": "Todo", "task": {"work": {
                "title": title, "doers": [{"value": member(env, "scene")}],
                **({"needs": [{"task": made[0]["id"]}]} if title == "Grade it" else {})}}}), 201)["task"])
    first, second = (t["ref"] for t in made)
    alerts = lambda: sql(env, "SELECT i.ref FROM messages m JOIN items i ON i.id = m.item_id "  # noqa: E731
                              "WHERE (m.meta::jsonb -> 'ready') IS NOT NULL ORDER BY m.id")

    def tick():
        conn = db.connect(env["data"] / "board.db")
        try:
            with db.transaction(conn):
                return project_auto.due(conn)
        finally:
            conn.close()

    assert c.post(f"{BASE}/projects/PFE:archive", headers=james).status_code == 200
    assert tick() == [] and alerts() == []
    assert c.post(f"{BASE}/tasks/{first}:transition", headers=scene, json={"to": "Done"}).status_code == 200
    assert tick() == [] and alerts() == []
    assert c.post(f"{BASE}/projects/PFE:restore", headers=james).status_code == 200
    assert len(tick()) == 1 and alerts() == [(second,)]
