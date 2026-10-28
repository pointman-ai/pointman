"""Projects' calls from projects_service.proto (TYPES-5, docs/dev/types.md): tasks, epics, projects and initiatives,
each its own resource over /v1's one items table, with their moves, sprints, milestones and files. Through /next:
protobuf's standard JSON, ids for what an item links with the summaries pills draw beside it, refs and keys accepted
wherever an id is, and only each call's callers let through."""

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (a fixture)

NEXT = "/v1/workspaces/ws_1"


def ok(r, status=200):
    assert r.status_code == status, r.text
    return r.json()


def member(env, handle) -> str:  # noqa: F811
    conn = db.connect(env["data"] / "board.db")
    try:
        return f"mem_{conn.execute('SELECT id FROM members WHERE handle = ?', (handle,)).fetchone()['id']}"
    finally:
        conn.close()


def project(c, who, key="MB", **more) -> dict:
    return ok(c.post(f"{NEXT}/projects", headers=who,
                     json={"project": {"key": key, "work": {"title": "Message Board"}, **more}}), 201)["project"]


def test_a_task_through_the_typed_routes(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    mb = project(c, james, goal="One board for people and agents")
    assert mb["key"] == "MB" and mb["id"].startswith("project_") and mb["goal"].startswith("One board")
    epic = ok(c.post(f"{NEXT}/epics", headers=scene, json={"project": {"name": "MB"},
                                                            "epic": {"work": {"title": "Typed API"}}}), 201)["epic"]
    assert epic["ref"] == "MB-1" and epic["project"] == {"id": mb["id"], "name": "MB"}
    james_id, scene_id = member(env, "james"), member(env, "scene")
    made = ok(c.post(f"{NEXT}/tasks", headers=scene, json={
        "project": {"name": "MB"}, "task": {
            "epic": {"id": epic["id"]}, "priority": "PRIORITY_HIGH", "estimate": 3,
            "work": {"title": "Type projects", "body": "Every call, MB-1 too.", "owner": {"id": james_id},
                     "doers": [{"id": scene_id}], "labels": ["types"], "target": {"year": 2026, "month": 10,
                                                                                    "day": 30},
                     "hill": "HILL_UPHILL", "x": {"linear": {"id": "ALA-1"}}}}}), 201)
    task = made["task"]
    assert task["ref"] == "MB-2" and task["id"].startswith("task_") and task["epic"] == {"id": epic["id"], "name": "MB-1"}
    assert task["project"] == {"id": mb["id"], "name": "MB"} and task["priority"] == "PRIORITY_HIGH" and task["estimate"] == 3
    work = task["work"]
    assert work["owner"] == {"id": james_id, "name": "james"} and work["doers"] == [{"id": scene_id, "name": "scene"}]
    assert work["state"] == {"kind": "task", "name": "Backlog", "category": "CATEGORY_BACKLOG"}
    assert work["target"] == {"year": 2026, "month": 10, "day": 30} and work["hill"] == "HILL_UPHILL"
    assert work["x"] == {"linear": {"id": "ALA-1"}} and work["createdAt"].endswith("Z")
    assert work["bodyRefs"][0]["written"] == "MB-1" and work["bodyRefs"][0]["object"] == {"epic": {"id": epic["id"], "name": "MB-1"}}
    linked = made["linked"]
    assert {m["handle"] for m in linked["members"]} == {"james", "scene"}
    assert {e["ref"] for e in linked["epics"]} == {"MB-1"} and {p["key"] for p in linked["projects"]} == {"MB"}
    # the same task read back by its id or ref
    tid = task["id"]
    assert ok(c.get(f"{NEXT}/tasks/{tid}", headers=james))["task"] == task
    assert ok(c.get(f"{NEXT}/tasks/MB-2", headers=james))["task"] == task
    # another level's item isn't a task
    assert c.get(f"{NEXT}/tasks/MB-1", headers=james).status_code == 404
    assert c.get(f"{NEXT}/epics/{epic['id']}", headers=james).status_code == 200
    # listed by project, by member (owner or doer), by words
    assert [t["ref"] for t in ok(c.get(f"{NEXT}/tasks", headers=james, params={"project": "MB"}))["tasks"]] == ["MB-2"]
    assert [t["ref"] for t in ok(c.get(f"{NEXT}/tasks", headers=james, params={"member": "@scene"}))["tasks"]] == \
        ["MB-2"]
    assert ok(c.get(f"{NEXT}/tasks", headers=james, params={"member": "editor"})) .get("tasks", []) == []
    assert [t["ref"] for t in ok(c.get(f"{NEXT}/tasks", headers=james, params={"query": "type proj"}))["tasks"]] == \
        ["MB-2"]
    assert [t["ref"] for t in ok(c.get(f"{NEXT}/tasks", headers=james, params={"epic": "MB-1"}))["tasks"]] == ["MB-2"]
    # changed: the fields given, lists by adding and taking away, a mask to clear one
    up = ok(c.patch(f"{NEXT}/tasks/MB-2", headers=scene, json={
        "changes": {"work": {"title": "Type projects, all of it"}}, "labelsAdd": ["core"],
        "reviewersAdd": [{"name": "james"}], "doersRemove": [{"id": scene_id}]}))["task"]
    assert up["work"]["title"] == "Type projects, all of it" and up["work"]["labels"] == ["types", "core"]
    assert up["work"]["reviewers"] == [{"id": james_id, "name": "james"}] and "doers" not in up["work"]
    assert up["priority"] == "PRIORITY_HIGH"   # (not given: kept)
    up = ok(c.patch(f"{NEXT}/tasks/MB-2", headers=scene, json={"updateMask": "priority,work.target"}))["task"]
    assert "priority" not in up and "target" not in up["work"]
    # a stale revision changes nothing
    r = c.patch(f"{NEXT}/tasks/MB-2", headers=scene, json={"changes": {"work": {"title": "x"}}, "revision": 1})
    assert r.status_code == 409, r.text
    # its state by a transition, with why and what shows it; the move is undone by its id
    tr = ok(c.post(f"{NEXT}/tasks/MB-2:transition", headers=scene, json={
        "to": "active", "reason": "starting", "evidence": "https://github.com/pointman-ai/pointman/pull/1"}))
    assert tr["task"]["work"]["state"]["category"] == "CATEGORY_ACTIVE"
    move = tr["move"]
    assert move["item"] == {"id": task["id"], "name": "MB-2"} and move["toState"]["name"] == "In progress"
    assert move["fromState"] == {"kind": "task", "name": "Backlog", "category": "CATEGORY_BACKLOG"}
    assert move["by"] == {"id": scene_id, "name": "scene"} and move["evidence"].endswith("/pull/1")
    moves = ok(c.get(f"{NEXT}/moves", headers=james, params={"task": "MB-2"}))["moves"]
    assert [m["id"] for m in moves] == [move["id"]]
    back = ok(c.post(f"{NEXT}/moves/{move['id']}:undo", headers=james))["move"]
    assert back["undoOf"] == {"id": move["id"]} and back["toState"]["name"] == "Backlog"
    # ranked, and its own thread
    second = ok(c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"},
                                                             "task": {"work": {"title": "Second"}}}), 201)["task"]
    ok(c.post(f"{NEXT}/tasks/{second['ref']}:rank", headers=scene, json={"before": {"name": "MB-2"}}))
    order = [t["ref"] for t in ok(c.get(f"{NEXT}/tasks", headers=james, params={"project": "MB"}))["tasks"]]
    assert order.index(second["ref"]) < order.index("MB-2")
    talk = ok(c.post(f"{NEXT}/tasks/MB-2:discuss", headers=scene))
    thread = talk["task"]["work"]["thread"]
    assert thread["id"].startswith("thr_") and talk["linked"]["threads"][0]["id"] == thread["id"]
    # deleting is a person's, an owner's or admin's: not an agent's, nor a member's
    assert c.delete(f"{NEXT}/tasks/MB-2", headers=scene).status_code == 403
    ok(c.delete(f"{NEXT}/tasks/MB-2", headers=james))
    assert c.get(f"{NEXT}/tasks/MB-2", headers=james).status_code == 404


def test_epics_projects_and_initiatives_have_the_same_calls(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    init = ok(c.post(f"{NEXT}/initiatives", headers=james, json={"initiative": {"work": {"title": "Typed"},
                                                                                 "goal": "One schema"}}), 201)
    iid = init["initiative"]["id"]
    assert iid.startswith("init_") and init["initiative"]["goal"] == "One schema"
    mb = project(c, james, initiative={"id": iid}, team="core")
    assert mb["initiative"] == {"id": iid, "name": "typed"} and mb["team"] == "core"
    assert ok(c.get(f"{NEXT}/initiatives/{iid}", headers=james))["initiative"]["projects"] == [{"id": mb["id"], "name": "MB"}]
    one = ok(c.post(f"{NEXT}/epics", headers=scene, json={"project": {"name": "MB"},
                                                           "epic": {"work": {"title": "One"}}}), 201)["epic"]
    for bad, status in (("epic_0", 422), ("epic_999", 404)):
        r = c.post(f"{NEXT}/epics", headers=scene, json={
            "project": {"name": "MB"}, "epic": {"work": {"title": "Two"}, "parentEpic": {"id": bad}}})
        assert r.status_code == status, r.text
    two = ok(c.post(f"{NEXT}/epics", headers=scene, json={
        "project": {"name": "MB"}, "epic": {"work": {"title": "Two"}, "parentEpic": {"id": one["id"]}}}), 201)["epic"]
    assert two["parentEpic"] == {"id": one["id"], "name": "MB-1"}
    assert [e["ref"] for e in ok(c.get(f"{NEXT}/epics", headers=james, params={"parentEpic": "MB-1"}))["epics"]] == \
        [two["ref"]]
    ok(c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {"work": {"title": "T"},
                                                                                     "epic": {"id": two["id"]}}}), 201)
    epic = ok(c.get(f"{NEXT}/epics/MB-1", headers=james))["epic"]
    assert epic["progress"] == {"backlog": 1}   # (the tasks under it, however deep)
    assert [e["ref"] for e in ok(c.get(f"{NEXT}/epics", headers=james, params={"project": "MB"}))["epics"]] == \
        ["MB-1", two["ref"]]
    e = ok(c.patch(f"{NEXT}/epics/MB-1", headers=scene, json={"changes": {"work": {"held": "waiting on core"}}}))
    assert e["epic"]["work"]["held"] == "waiting on core" and "ATTENTION_HELD" in e["epic"]["work"]["attention"]
    assert ok(c.post(f"{NEXT}/epics/MB-1:transition", headers=scene, json={"to": "done"}))["epic"]["work"][
        "outcome"] == "OUTCOME_COMPLETED"
    # projects: changed, moved, archived out of the list and restored into it, by key or id
    p = ok(c.patch(f"{NEXT}/projects/MB", headers=scene, json={"changes": {"goal": "Typed", "auto": True}}))["project"]
    assert p["goal"] == "Typed" and p["auto"] is True
    assert c.patch(f"{NEXT}/projects/MB", headers=scene, json={"changes": {"key": "XB"}}).status_code == 400
    assert [x["key"] for x in ok(c.get(f"{NEXT}/projects", headers=james))["projects"]] == ["MB"]
    ok(c.post(f"{NEXT}/projects/{mb['id']}:archive", headers=james))
    assert ok(c.get(f"{NEXT}/projects", headers=james)).get("projects", []) == []
    archived = ok(c.get(f"{NEXT}/projects", headers=james, params={"archived": "true"}))["projects"]
    assert [x["key"] for x in archived] == ["MB"] and archived[0]["archivedAt"].endswith("Z")
    ok(c.post(f"{NEXT}/projects/MB:restore", headers=james))
    assert "archivedAt" not in ok(c.get(f"{NEXT}/projects/MB", headers=james))["project"]
    # initiatives list, rank and discuss as the others do
    assert [i["id"] for i in ok(c.get(f"{NEXT}/initiatives", headers=james))["initiatives"]] == [iid]
    assert ok(c.post(f"{NEXT}/initiatives/{iid}:discuss", headers=scene))["initiative"]["work"]["thread"]
    assert ok(c.post(f"{NEXT}/projects/MB:transition", headers=scene, json={"to": "active"}))["move"]["item"] == \
        {"id": mb["id"], "name": "MB"}
    # an extension's project: made with its source, by anyone who makes projects; deleting takes it off the panes
    ala = ok(c.post(f"{NEXT}/projects", headers=james, json={"project": {
        "key": "ALA", "work": {"title": "Linear's"}, "lead": {"id": member(env, "james")},
        "source": {"extension": {"id": "linear"}, "target": {"team": "ALA"}}}}), 201)["project"]
    assert ala["source"] == {"extension": {"id": "linear"}, "open": "board", "target": {"team": "ALA"}}
    assert ala["lead"] == {"id": member(env, "james"), "name": "james"}
    r = c.post(f"{NEXT}/projects", headers=scene, json={"project": {"key": "LIN", "work": {"title": "x"},
                                                                     "source": {"extension": {"id": "linear"}}}})
    assert r.status_code == 201, r.text           # an agent connects one as it makes a native one (MB-655)
    assert c.delete(f"{NEXT}/projects/LIN", headers=scene).status_code == 403     # deleting stays owners' and admins'
    ok(c.delete(f"{NEXT}/projects/LIN", headers=james))
    ok(c.delete(f"{NEXT}/projects/ALA", headers=james))
    assert c.get(f"{NEXT}/projects/ALA", headers=james).status_code == 404
    r = c.delete(f"{NEXT}/initiatives/{iid}", headers=james)
    assert r.status_code == 400 and "items under it" in r.text   # (MB is still under it)


def test_sprints_milestones_and_their_tasks(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    sprint = ok(c.post(f"{NEXT}/sprints", headers=scene, json={"sprint": {
        "team": "core", "name": "Sprint 1", "start": {"year": 2026, "month": 10, "day": 19},
        "finish": {"year": 2026, "month": 10, "day": 30}}}), 201)["sprint"]
    assert sprint["id"].startswith("sprint_") and sprint["team"] == "core"
    assert ok(c.get(f"{NEXT}/sprints", headers=james, params={"team": "core"}))["sprints"] == [sprint]
    ms = ok(c.post(f"{NEXT}/milestones", headers=scene, json={"project": {"name": "MB"}, "milestone": {
        "slug": "beta", "title": "Beta", "target": {"year": 2026, "month": 11, "day": 1}}}), 201)
    milestone = ms["milestone"]
    assert milestone["id"].startswith("ms_") and milestone["slug"] == "beta"
    assert ms["linked"]["projects"][0]["key"] == "MB" and milestone["project"] == {"id": ms["linked"]["projects"][0]["id"], "name": "MB"}
    assert ok(c.get(f"{NEXT}/milestones", headers=james, params={"project": "MB"}))["milestones"] == [milestone]
    task = ok(c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {
        "work": {"title": "Ship it"}, "sprint": {"id": sprint["id"]}, "milestone": {"id": milestone["id"]}}}), 201)["task"]
    assert task["sprint"] == {"id": sprint["id"]} and task["milestone"] == {"id": milestone["id"]}
    assert ok(c.get(f"{NEXT}/tasks/{task['ref']}", headers=james))["task"]["sprint"] == {"id": sprint["id"]}
    assert [t["ref"] for t in ok(c.get(f"{NEXT}/tasks", headers=james, params={"sprint": sprint["id"]}))[
        "tasks"]] == [task["ref"]]
    assert [t["ref"] for t in ok(c.get(f"{NEXT}/tasks", headers=james, params={
        "milestone": milestone["id"]}))["tasks"]] == [task["ref"]]
    # a sprint whose dates are backwards, a milestone without its slug
    r = c.post(f"{NEXT}/sprints", headers=scene, json={"sprint": {
        "team": "core", "name": "Sprint 2", "start": {"year": 2026, "month": 10, "day": 30},
        "finish": {"year": 2026, "month": 10, "day": 19}}})
    assert r.status_code == 400, r.text
    r = c.post(f"{NEXT}/milestones", headers=scene, json={"project": {"name": "MB"}, "milestone": {"title": "x"}})
    assert r.status_code == 422 and "slug" in r.text


def test_files_through_the_typed_routes(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    text = '[project]\nkey = "MB"\ntitle = "Message Board"\n\n[task.core-model]\ntitle = "Core model"\n'
    r = c.patch(f"{NEXT}/projects/MB/file", headers=scene, json={"text": text, "dryRun": True})
    checked = ok(r)
    assert "saved" not in checked and {"op": "OP_CREATE", "ref": "MB", "level": "LEVEL_PROJECT"} in \
        checked["changes"]
    assert c.get(f"{NEXT}/projects/MB", headers=james).status_code == 404   # (a dry run saves nothing)
    applied = ok(c.patch(f"{NEXT}/projects/MB/file", headers=scene, json={"text": text}))
    assert applied["saved"] is True and applied["created"] == {"core-model": "MB-1"}
    assert 'ref = "MB-1"' in applied["file"]["text"] and applied["file"]["key"] == "MB"
    made = next(ch for ch in applied["changes"] if ch.get("slug") == "core-model")
    assert made["op"] == "OP_CREATE" and made["fields"]["title"] == "Core model"
    got = ok(c.get(f"{NEXT}/projects/MB/file", headers=james))["file"]
    assert got["revision"] == applied["file"]["revision"] and got["text"] == applied["file"]["text"]
    mb = ok(c.get(f"{NEXT}/projects/MB", headers=james))["project"]["id"]
    assert ok(c.get(f"{NEXT}/projects/{mb}/file", headers=james))["file"] == got
    # an edit from a stale revision of a field changed since is a conflict; mistakes are refused with their line
    r = c.patch(f"{NEXT}/projects/MB/file", headers=scene, json={"text": text + "[task.x\n"})
    assert r.status_code == 422 and r.json()["error"]["problems"][0]["line"] == 7, r.text
    # the workspace's file: owners and admins change it
    team = '[team.core]\ntitle = "Core"\nmembers = ["@james"]\n'
    assert c.patch(f"{NEXT}/workspaceFile", headers=scene, json={"text": team}).status_code == 403
    done = ok(c.patch(f"{NEXT}/workspaceFile", headers=james, json={"text": team}))
    assert done["saved"] is True and {"op": "OP_TEAM_SET", "slug": "core"} in done["changes"]
    ws = ok(c.get(f"{NEXT}/workspaceFile", headers=scene))["file"]   # (anyone reads it)
    assert "[team.core]" in ws["text"] and ws["revision"] == done["file"]["revision"]


def test_what_the_typed_project_routes_refuse(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    # malformed refs and ids, unknown fields, out-of-range numbers
    assert c.get(f"{NEXT}/tasks/mb-12", headers=james).status_code == 422
    assert c.get(f"{NEXT}/tasks/task_x", headers=james).status_code == 422
    r = c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {"work": {"title": "x"}},
                                                    "parent": "MB"})
    assert r.status_code == 400 and "parent" in r.text
    r = c.post(f"{NEXT}/tasks", headers=scene, json={"task": {"work": {"title": "x"}}})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "project"
    r = c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {"work": {"title": "x"},
                                                                                     "estimate": 5000}})
    assert r.status_code == 422 and "estimate" in r.text
    assert c.get(f"{NEXT}/tasks", headers=james, params={"limit": 0}).status_code == 422
    assert c.get(f"{NEXT}/tasks", headers=james, params={"query": "x" * 201}).status_code == 422
    assert c.get(f"{NEXT}/moves", headers=james).status_code == 422   # (whose moves: one of them)
    # a project that isn't there, a task under another project's epic
    assert c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "NOPE"}, "task": {"work": {
        "title": "x"}}}).status_code == 404
    project(c, james, key="GTM")
    ok(c.post(f"{NEXT}/epics", headers=scene, json={"project": {"name": "GTM"}, "epic": {"work": {"title": "e"}}}),
       201)
    r = c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {
        "work": {"title": "x"}, "epic": {"id": "epic_" + ok(c.get(f"{NEXT}/epics/GTM-1", headers=james))[
            "epic"]["id"].split("_")[1]}}})
    assert r.status_code == 400 and "another project" in r.text
    # an id names its level's item: a task's needs naming an epic, a project's own item as an epic (typesmcp, [20645])
    epic = ok(c.post(f"{NEXT}/epics", headers=scene, json={"project": {"name": "MB"}, "epic": {"work": {"title": "m"}}}),
              201)["epic"]["id"].split("_")[1]
    r = c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {
        "work": {"title": "x", "needs": [{"id": f"task_{epic}"}]}}})
    assert r.status_code == 404 and "no such task" in r.text
    pid = ok(c.get(f"{NEXT}/projects/MB", headers=james))["project"]["id"].split("_")[1]
    r = c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {
        "work": {"title": "x"}, "epic": {"id": f"epic_{pid}"}}})
    assert r.status_code == 404 and "no such epic" in r.text
    ok(c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {
        "work": {"title": "x", "needs": [{"id": f"epic_{epic}"}]}, "epic": {"id": f"epic_{epic}"}}}), 201)
    # a date that's no day on the calendar is a 422 naming it, never a project file that can't be written
    r = c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {
        "work": {"title": "x", "target": {"year": 2026, "month": 13, "day": 1}}}})
    assert r.status_code == 422 and "target: 2026-13-01 is no day" in r.text, r.text
    assert c.get(f"{NEXT}/projects/MB/file", headers=james).status_code == 200
    # a node changes nothing; a guest reads but doesn't write
    assert c.post(f"{NEXT}/tasks", headers=env["mac"], json={"project": {"name": "MB"}, "task": {
        "work": {"title": "x"}}}).status_code == 403
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = (SELECT id FROM members "
                     "WHERE handle = 'editor')")
    finally:
        conn.close()
    assert c.get(f"{NEXT}/projects/MB", headers=env["editor"]).status_code == 200
    assert c.post(f"{NEXT}/tasks", headers=env["editor"], json={"project": {"name": "MB"}, "task": {
        "work": {"title": "x"}}}).status_code == 403


def test_the_openapi_has_projects_calls(env):  # noqa: F811
    d = env["client"].get("/v1/openapi.json").json()
    assert {"/v1/workspaces/{workspace.id}/tasks/{task.id}:transition",
            "/v1/workspaces/{workspace.id}/moves/{move.id}:undo",
            "/v1/workspaces/{workspace.id}/projects/{project.id}/file",
            "/v1/workspaces/{workspace.id}/workspaceFile"} <= \
        set(d["paths"])
    task = d["components"]["schemas"]["Task"]["properties"]
    assert task["parentTask"]["allOf"][0] == {"$ref": "#/components/schemas/TaskRef"}


def test_a_task_moves_to_another_project(env):  # noqa: F811
    """MoveTask is /v1's item PATCH with `project` (MB-625): the same id, a ref there, the old one still opening it."""
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    project(c, james, key="GTM")
    task = ok(c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"},
                                                           "task": {"work": {"title": "Moves"}}}), 201)["task"]
    epic = ok(c.post(f"{NEXT}/epics", headers=scene, json={"project": {"name": "GTM"},
                                                           "epic": {"work": {"title": "Launch"}}}), 201)["epic"]
    r = c.post(f"{NEXT}/tasks/{task['ref']}:move", headers=scene, json={"to": {"name": "GTM"}, "epic": {"name": "GTM-1"}})
    moved = ok(r)["task"]
    assert moved["id"] == task["id"] and moved["ref"].startswith("GTM-") and moved["pastRefs"] == ["MB-1"]
    assert moved["epic"] == {"id": epic["id"], "name": "GTM-1"} and moved["project"] == {
        "id": ok(c.get(f"{NEXT}/projects/GTM", headers=james))["project"]["id"], "name": "GTM"}
    assert ok(c.get(f"{NEXT}/tasks/MB-1", headers=james))["task"]["id"] == task["id"]
    # its move says where it came from and went (v1people, thread 20439 [20820])
    mb, gtm = ({"id": ok(c.get(f"{NEXT}/projects/{k}", headers=james))["project"]["id"], "name": k}
               for k in ("MB", "GTM"))
    move = next(m for m in ok(c.get(f"{NEXT}/moves", headers=james, params={"task": moved["ref"]}))["moves"]
                if m.get("oldRef"))
    assert (move["oldRef"], move["fromProject"], move["toProject"]) == ("MB-1", mb, gtm)
    # a move with the revision it was read at: a stale one is refused, and nothing moves
    r = c.post(f"{NEXT}/tasks/{moved['ref']}:move", headers=scene,
               json={"to": {"name": "MB"}, "revision": task["work"]["revision"]})
    assert r.status_code == 409, r.text
    assert ok(c.get(f"{NEXT}/tasks/{moved['ref']}", headers=james))["task"]["project"] == gtm
    # an epic moves with every task under it (MoveEpic)
    held = ok(c.post(f"{NEXT}/epics", headers=scene, json={"project": {"name": "MB"},
                                                           "epic": {"work": {"title": "Held"}}}), 201)["epic"]
    under = ok(c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {
        "work": {"title": "Under it"}, "epic": {"id": held["id"]}}}), 201)["task"]
    went = ok(c.post(f"{NEXT}/epics/{held['ref']}:move", headers=scene, json={"to": {"name": "GTM"}}))["epic"]
    assert went["id"] == held["id"] and went["ref"].startswith("GTM-") and went["project"] == gtm
    assert ok(c.get(f"{NEXT}/tasks/{under['id']}", headers=james))["task"]["project"] == gtm


def test_linked_names_only_who_the_reader_may_see(env):  # noqa: F811
    """Linked follows convert.linked's one rule (shipwright, 5918 [19789], [19809]): a member of the workspace, or one
    taken out of it who wrote a post the reader can see, keeps their summary; an outsider an id names gets none."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    project(c, james)
    task = ok(c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {
        "work": {"title": "Linked", "reviewers": [{"id": member(env, "editor")}]}}}), 201)["task"]
    general = next(ch for ch in ok(c.get(f"{NEXT}/channels", headers=james))["channels"] if ch.get("name") == "general")
    ok(c.post(f"{NEXT}/threads", headers=editor, json={"channel": {"id": general["id"]}, "title": "Hi",
                                                       "blocks": [{"text": {"markdown": "Hello"}}]}), 201)
    conn = db.connect(env["data"] / "board.db")
    try:   # editor is taken out of the workspace; an outsider is made a doer behind /v1's back
        gone = number(member(env, "editor"))
        conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (gone,))
        stray = conn.execute("INSERT INTO members (handle, name, kind, created_at) VALUES ('stray', 'Stray', 'agent', 0) "
                             "RETURNING id").fetchone()[0]
        conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (stray,))
        conn.execute("INSERT INTO item_people (item_id, member_id, role) VALUES (?, ?, 'doer')",
                     (number(task["id"]), stray))
    finally:
        conn.close()
    got = ok(c.get(f"{NEXT}/tasks/{task['ref']}", headers=james))
    work = got["task"]["work"]
    # (a Ref names only whom Linked may: editor wrote a post here, stray nothing)
    assert work["doers"] == [{"id": f"mem_{stray}"}] and work["reviewers"] == [{"id": f"mem_{gone}", "name": "editor"}]
    handles = {m["handle"] for m in got["linked"]["members"]}
    assert "editor" in handles and "stray" not in handles


def number(value: str) -> int:
    return int(value.rsplit("_", 1)[1])
