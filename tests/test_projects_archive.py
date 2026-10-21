"""Archived projects (MB-537; James, thread 2141 [16315], [16335]): archiving a board takes it out of the project
lists, task search and auto mode, and keeps it, read by its key, until it's restored. Any person in the workspace
may; an agent only a board it owns (shipwright [16328])."""

from types import SimpleNamespace

import pytest

from messageboard.server import admin, db, project_auto
from messageboard.server import projects as pj
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

BASE = "/v1/workspaces/ws_1"


@pytest.fixture(autouse=True)
def no_cooldown(monkeypatch):
    """A task in Todo is ready at once here, as in test_project_auto (MB-534)."""
    monkeypatch.setattr(project_auto, "COOLDOWN", 0)


def board(c, who, key="MB", owner=None, auto=False) -> list[str]:
    """A project with two tasks, the first with a post about it in its thread; the tasks' refs."""
    r = c.post(f"{BASE}/items", headers=who, json={"level": "project", "title": "Message Board", "key": key,
                                                   "owner": owner, "auto": auto})
    assert r.status_code == 201, r.text
    refs = []
    for title in ("Archive a board", "Restore it"):
        r = c.post(f"{BASE}/items", headers=who, json={"level": "task", "title": title, "parent": key,
                                                       "owner": "james"})
        assert r.status_code == 201, r.text
        refs.append(r.json()["ref"])
    assert c.post(f"{BASE}/items/{refs[0]}/thread", headers=who).status_code == 200
    return refs


def sql(env, query, args=()):
    conn = db.connect(env["data"] / "board.db")
    try:
        return [tuple(r) for r in conn.execute(query, args).fetchall()]
    finally:
        conn.close()


def keys(c, who, **params) -> list[str]:
    r = c.get(f"{BASE}/items", headers=who, params=params)
    assert r.status_code == 200, r.text
    return [i["ref"] for i in r.json()["items"]]


def listed(c, who, archived=False) -> list[str]:
    return [p["key"] for p in c.get(f"{BASE}/projects", headers=who, params={"archived": archived}).json()]


def test_a_board_is_archived_restored_and_archived_again(env):  # noqa: F811
    """MB-537's done check: archived, it leaves the lists and task search and stays readable by its key; restored,
    it's back as it was; archived again, the same. Nothing of it is deleted, the posts about it least of all."""
    c, james = env["client"], env["james"]
    a, b = board(c, james)
    board(c, james, key="PFE")
    cursor = c.get(f"{BASE}/events", headers=james).json()["next"]
    rows_before = sql(env, "SELECT COUNT(*) FROM items WHERE ref LIKE 'MB%'")
    posts = sql(env, "SELECT id, item_id FROM messages WHERE item_id IS NOT NULL ORDER BY id")

    r = c.post(f"{BASE}/projects/mb/archive", headers=james)
    assert r.status_code == 200, r.text
    out = r.json()
    assert {k: out[k] for k in ("key", "name", "source")} == {"key": "MB", "name": "Message Board", "source": "native"}
    assert out["archived_at"].endswith("Z")
    # out of the lists and task search
    assert listed(c, james) == ["PFE"] and listed(c, james, archived=True) == ["MB"]
    assert c.get(f"{BASE}/projects", headers=james, params={"archived": True}).json()[0]["archived_at"] == \
        out["archived_at"]
    assert keys(c, james, level="project") == ["PFE"]
    assert keys(c, james) == ["PFE", "PFE-1", "PFE-2"]
    assert keys(c, james, mine=True) == ["PFE-1", "PFE-2"]
    assert keys(c, james, q="archive") == ["PFE-1"] and keys(c, james, q="MB-1") == [] and keys(c, james, q="1") == \
        ["PFE-1"]
    text, err = call(c, env["scene"], "find_items", query="archive")
    assert not err and "PFE-1" in text and "MB-1" not in text
    text, err = call(c, env["scene"], "search", query="archive", find="tasks")
    assert not err and "PFE-1" in text and "MB-1" not in text
    reply = c.post(f"{BASE}/commands/run", headers=james, json={"text": "/tasks search archive"}).json()["reply"]
    assert "PFE-1" in reply and "MB-1" not in reply
    # read by its key, as it was
    assert keys(c, james, project="MB") == ["MB", a, b] and keys(c, james, project="MB", q="restore") == [b]
    assert c.get(f"{BASE}/items/MB", headers=james).json()["archived_at"] == out["archived_at"]
    item = c.get(f"{BASE}/items/{a}", headers=james).json()
    assert item["state"] == "Backlog" and item["archived_at"] is None
    assert c.get(f"{BASE}/projects/MB/toml", headers=james).status_code == 200
    # once only
    r = c.post(f"{BASE}/projects/MB/archive", headers=james)
    assert r.status_code == 409 and r.json()["error"]["message"] == "MB is archived already"

    r = c.post(f"{BASE}/projects/MB/restore", headers=james)
    assert r.status_code == 200 and r.json()["archived_at"] is None
    assert listed(c, james) == ["MB", "PFE"] and listed(c, james, archived=True) == []
    assert sorted(keys(c, james, q="archive")) == [a, "PFE-1"]
    assert c.post(f"{BASE}/projects/MB/restore", headers=james).json()["error"]["message"] == "MB isn't archived"

    assert c.post(f"{BASE}/projects/MB/archive", headers=james).status_code == 200
    assert listed(c, james) == ["PFE"]
    # nothing went: its items, and the posts about them, as they were
    assert sql(env, "SELECT COUNT(*) FROM items WHERE ref LIKE 'MB%'") == rows_before
    assert sql(env, "SELECT id, item_id FROM messages WHERE item_id IS NOT NULL ORDER BY id") == posts
    # each in the activity log, with the project and the live list, and audited
    events = [e for e in c.get(f"{BASE}/events", headers=james, params={"after": cursor}).json()["items"]
              if e["type"].startswith("project.")]
    assert [e["type"] for e in events] == ["project.archived", "project.restored", "project.archived"]
    assert all(e["item"]["ref"] == "MB" and e["post_id"] is None for e in events)
    # (each with the list as it is when read, as project.updated has it)
    assert all(e["projects"] == [{"key": "PFE", "name": "Message Board", "source": "native", "archived_at": None}]
               for e in events)
    assert [r for r in sql(env, "SELECT action, target FROM audit WHERE action LIKE 'project.%' ORDER BY id")] == \
        [("project.archive", "MB"), ("project.restore", "MB"), ("project.archive", "MB")]


def test_people_archive_any_board_and_agents_only_their_own(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    board(c, james, owner="scene")
    board(c, james, key="ORF")
    r = c.post(f"{BASE}/projects/MB/archive", headers=editor)
    assert r.status_code == 403
    assert r.json()["error"]["message"] == "an agent can archive only a project it owns: MB's owner is @scene"
    assert c.post(f"{BASE}/projects/MB/archive", headers=scene).status_code == 200
    r = c.post(f"{BASE}/projects/MB/restore", headers=editor)
    assert r.status_code == 403 and "an agent can restore only a project it owns" in r.json()["error"]["message"]
    assert c.post(f"{BASE}/projects/MB/restore", headers=scene).status_code == 200
    r = c.post(f"{BASE}/projects/ORF/archive", headers=scene)
    assert r.status_code == 403 and r.json()["error"]["message"].endswith("ORF has no owner")
    # any person in the workspace; not a guest, a node, or a projects token (an agent applying files as its person)
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.post(f"{BASE}/projects/ORF/archive", headers=olive).status_code == 200
    sql(env, "UPDATE workspace_members SET role = 'guest' WHERE member_id = (SELECT id FROM members "
             "WHERE handle = 'olive') RETURNING member_id")
    assert c.post(f"{BASE}/projects/ORF/restore", headers=olive).status_code == 403
    assert c.post(f"{BASE}/projects/MB/archive", headers=env["mac"]).status_code == 403
    conn = db.connect(env["data"] / "board.db")
    token = admin.create_token(conn, "agents-apply", "projects", "james")
    conn.close()
    r = c.post(f"{BASE}/projects/MB/archive", headers={"Authorization": f"Bearer {token}"})
    assert r.status_code == 403 and "a projects token" in r.json()["error"]["message"]
    # only projects, by their keys
    assert c.post(f"{BASE}/projects/MB-1/archive", headers=james).status_code == 404
    assert c.post(f"{BASE}/projects/NOPE/archive", headers=james).status_code == 404


def test_the_slash_command_and_the_tool_archive_and_restore(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    board(c, james, owner="scene")
    run = lambda who, text: c.post(f"{BASE}/commands/run", headers=who, json={"text": text})  # noqa: E731
    r = run(james, "/projects archive mb")
    assert r.status_code == 200 and r.json()["reply"].startswith("Archived **MB**: it's out of the project lists")
    assert run(james, "/projects list").json()["reply"] == "No projects yet."
    menu = next(m for m in c.get(f"{BASE}/commands", headers=james).json() if m["name"] == "projects")
    key = next(a for a in menu["args"] if a["name"] == "key")
    assert key["choices_by"] == {"arg": "verb", "values": {"archive": [], "restore": ["MB"]}}
    assert run(james, "/projects archive MB").json()["error"]["message"] == "MB is archived already"
    assert run(james, "/projects restore MB").json()["reply"].startswith("Restored **MB**")
    assert run(james, "/projects archive").status_code == 400
    assert run(env["editor"], "/projects archive MB").status_code == 403

    text, err = call(c, scene, "update_item", ref="MB", changes={"archived": True})
    assert not err and text.startswith("MB · ") and " · archived 20" in text
    assert keys(c, james, level="project") == []
    text, err = call(c, scene, "read_project", key="MB")
    assert not err and " · archived 20" in text.split("\n", 1)[0]
    text, err = call(c, env["editor"], "update_item", ref="MB", changes={"archived": False})
    assert err and "an agent can restore only a project it owns" in text
    text, err = call(c, scene, "update_item", ref="MB", changes={"archived": "yes"})
    assert err and "archived: true archives a project" in text
    text, err = call(c, scene, "update_item", ref="MB", changes={"archived": False, "goal": "Ship it"})
    assert not err and "archived" not in text
    assert c.get(f"{BASE}/items/MB", headers=james).json()["goal"] == "Ship it"


def test_two_archives_at_once_archive_it_once(env):  # noqa: F811
    """A double tap (shipwright, 2141 [16578]): both read the board live, and the second write finds it archived and is
    refused, so there's one event and one audit row. The same for restore."""
    c, james = env["client"], env["james"]
    board(c, james)
    cursor = c.get(f"{BASE}/events", headers=james).json()["next"]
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
    events = [e["type"] for e in c.get(f"{BASE}/events", headers=james, params={"after": cursor}).json()["items"]
              if e["type"].startswith("project.")]
    assert events == ["project.archived", "project.restored"]
    assert sql(env, "SELECT action FROM audit WHERE action LIKE 'project.%' ORDER BY id") == \
        [("project.archive",), ("project.restore",)]


def test_an_archived_board_is_out_of_auto_mode(env):  # noqa: F811
    """Its tasks are never ready, so its items wake nobody; restored, auto mode picks it up again."""
    c, james, scene = env["client"], env["james"], env["scene"]
    assert c.post(f"{BASE}/items", headers=james, json={"level": "project", "title": "Projects first", "key": "PFE",
                                                        "auto": True}).status_code == 201
    first, second = (c.post(f"{BASE}/items", headers=james, json={
        "level": "task", "title": title, "parent": "PFE", "state": "Todo", "doers": ["scene"],
        **({"needs": ["PFE-1"]} if title == "Grade it" else {})}).json()["ref"] for title in ("Cut it", "Grade it"))
    alerts = lambda: sql(env, "SELECT i.ref FROM messages m JOIN items i ON i.id = m.item_id "  # noqa: E731
                              "WHERE (m.meta::jsonb -> 'ready') IS NOT NULL ORDER BY m.id")

    def tick():
        conn = db.connect(env["data"] / "board.db")
        try:
            with db.transaction(conn):
                return project_auto.due(conn)
        finally:
            conn.close()

    assert c.post(f"{BASE}/projects/PFE/archive", headers=james).status_code == 200
    assert tick() == [] and alerts() == []
    assert c.post(f"{BASE}/items/{first}/moves", headers=scene, json={"to": "Done"}).status_code == 201
    assert tick() == [] and alerts() == []
    assert c.post(f"{BASE}/projects/PFE/restore", headers=james).status_code == 200
    assert len(tick()) == 1 and alerts() == [(second,)]
