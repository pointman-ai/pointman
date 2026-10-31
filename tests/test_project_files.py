"""A project as its TOML file on /v1 (MB-14 phase 2; server/project_files.py): read, edit, apply."""

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_typed_projects import member, ok
from tests.test_v1 import app_token

BASE = "/v1/workspaces/ws_1"

FILE = """\
# The board's own work. A comment the board keeps.
[project]
key = "MB"
title = "Message Board"
owner = "@james"
target = 2026-11-01

[milestone.v1]
title = "API v1"
target = 2026-10-20

[epic.projects]
title = "Projects"
owner = "@scene"
milestone = "v1"

[task.core-model]
title = "Core model"
parent = "projects"
doers = ["@scene"]
priority = "high"

[task.toml-routes]
title = "TOML routes"   # this one too
parent = "projects"
needs = ["core-model"]
kind = "feature"
"""


def put(c, headers, text, revision=None, key="MB", dry_run=False):
    """UpdateProjectFile: the file, from the revision read (unset: the file wins)."""
    return c.patch(f"{BASE}/projects/{key}/file", headers=headers, json={
        "text": text, **({"revision": revision} if revision is not None else {}), **({"dryRun": True} if dry_run else {})})


def read(c, headers, key="MB") -> dict:
    """GetProjectFile's file: {key, revision, text}."""
    return ok(c.get(f"{BASE}/projects/{key}/file", headers=headers))["file"]


def get_task(c, headers, ref) -> dict:
    return ok(c.get(f"{BASE}/tasks/{ref}", headers=headers))["task"]


def get_epic(c, headers, ref) -> dict:
    return ok(c.get(f"{BASE}/epics/{ref}", headers=headers))["epic"]


def get_project(c, headers, key="MB") -> dict:
    return ok(c.get(f"{BASE}/projects/{key}", headers=headers))["project"]


def day(text: str) -> dict:
    """2026-11-01 as a google.type.Date's JSON."""
    y, m, d = (int(x) for x in text.split("-"))
    return {"year": y, "month": m, "day": d}


def ymd(d: dict) -> str:
    return f"{d['year']:04d}-{d['month']:02d}-{d['day']:02d}"


def test_a_file_makes_a_project_and_reads_back_the_same(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = put(c, james, FILE)
    assert r.status_code == 200, r.text
    out = r.json()
    assert out["created"] == {"projects": "MB-1", "core-model": "MB-2", "toml-routes": "MB-3"}
    assert out["file"]["revision"] == 1 and out["saved"] is True
    # refs and states are filled in; comments, order and the author's layout stay
    text = out["file"]["text"]
    assert text.startswith("# The board's own work. A comment the board keeps.")
    assert 'title = "TOML routes"   # this one too' in text
    assert 'ref = "MB-3"' in text and 'state = "Backlog"' in text
    task = get_task(c, james, "MB-3")
    assert task["work"]["kind"] == "feature" and task["work"]["needs"] == [{"id": get_task(c, james, "MB-2")["id"], "name": "MB-2"}]
    assert task["epic"] == {"id": get_epic(c, james, "MB-1")["id"], "name": "MB-1"}
    assert task["work"]["doneWhen"] == ["pr.merged", "deploy.succeeded"]
    epic = get_epic(c, james, "MB-1")
    v1 = ok(c.get(f"{BASE}/milestones", headers=james, params={"project": "MB"}))["milestones"]
    assert epic["work"]["owner"] == {"id": member(env, "scene"), "name": "scene"} and [m["slug"] for m in v1] == ["v1"]
    assert epic["milestone"] == {"id": v1[0]["id"]}
    mb = get_project(c, james)
    assert mb["work"]["owner"] == {"id": member(env, "james"), "name": "james"} and mb["work"]["target"] == day("2026-11-01")
    # a project's goal is its own field; outcome is only how it closed
    g = put(c, james, text.replace('owner = "@james"', 'owner = "@james"\ngoal = "One board for the work"'),
            revision=1)
    assert g.status_code == 200, g.text
    assert get_project(c, james)["goal"] == "One board for the work"
    assert put(c, james, FILE.replace('owner = "@james"', 'owner = "@james"\noutcome = "Ship it"')).status_code == 422
    ok(c.patch(f"{BASE}/projects/MB", json={"updateMask": "goal"}, headers=james))
    g = g.json()["file"]
    out = put(c, james, g["text"].replace('goal = "One board for the work"\n', ''), revision=g["revision"]).json()
    # read back: the same text and revision; applying it again changes nothing
    text, rev = out["file"]["text"], out["file"]["revision"]
    assert read(c, james) == {"key": "MB", "revision": rev, "text": text}
    again = put(c, james, text, revision=rev).json()
    assert "changes" not in again and again["file"] == {"key": "MB", "revision": rev, "text": text}


def test_editing_the_file_updates_moves_and_drops(env):  # noqa: F811
    c, james = env["client"], env["james"]
    text = put(c, james, FILE).json()["file"]["text"]
    edited = text.replace('title = "Core model"', 'title = "Core model and routes"')
    at = edited.index("[task.core-model]")
    edited = edited[:at] + edited[at:].replace('state = "Backlog"', 'state = "In progress"', 1)
    # toml-routes taken out of the file
    start = edited.index("[task.toml-routes]")
    edited = edited[:start].rstrip() + "\n"
    out = put(c, james, edited, revision=1)
    assert out.status_code == 200, out.text
    out = out.json()
    kinds = sorted(o["op"] for o in out["changes"])
    assert kinds == ["OP_DROP", "OP_MOVE", "OP_UPDATE"], out["changes"]
    assert out["file"]["revision"] == 2
    task = get_task(c, james, "MB-2")
    assert task["work"]["title"] == "Core model and routes" and task["work"]["state"]["category"] == "CATEGORY_ACTIVE"
    dropped = get_task(c, james, "MB-3")["work"]
    assert dropped["state"]["category"] == "CATEGORY_DROPPED" and dropped["outcome"] == "OUTCOME_NOT_PLANNED"
    log = ok(c.get(f"{BASE}/moves", headers=james, params={"task": "MB-2"}))["moves"]
    assert log[0]["reason"] == "file" and log[0]["by"] == {"id": member(env, "james"), "name": "james"}
    # never deleted: a dropped item stays out of the file, and the file reads back as applied
    now = read(c, james)
    assert "toml-routes" not in now["text"] and now == {"key": "MB", "revision": 2, "text": out["file"]["text"]}
    # naming it again brings it back
    back = now["text"] + '\n[task.toml-routes]\nref = "MB-3"\ntitle = "TOML routes"\nstate = "Todo"\n'
    r = put(c, james, back, revision=2)
    assert r.status_code == 200, r.text
    again = get_task(c, james, "MB-3")["work"]
    assert again["state"]["category"] == "CATEGORY_TODO" and "outcome" not in again
    # an epic dropped on the board: its tasks name it by ref, and the file still parses
    ok(c.post(f"{BASE}/epics/MB-1:transition", json={"to": "dropped"}, headers=james))
    now = read(c, james)
    assert "[epic.projects]" not in now["text"] and 'parent = "MB-1"' in now["text"]
    assert "changes" not in put(c, james, now["text"], revision=now["revision"]).json()


def test_changes_on_the_board_meanwhile_merge_or_conflict(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    text = put(c, james, FILE).json()["file"]["text"]
    # someone moves and retitles MB-2 on the board after the file was read
    ok(c.patch(f"{BASE}/tasks/MB-2", json={"changes": {"work": {"title": "Core model (board)"}}}, headers=scene))
    ok(c.post(f"{BASE}/tasks/MB-2:transition", json={"to": "active"}, headers=scene))
    # the file changing something else merges
    other = text.replace('priority = "high"', 'priority = "urgent"')
    r = put(c, james, other, revision=1)
    assert r.status_code == 200, r.text
    task = get_task(c, james, "MB-2")
    assert (task["work"]["title"], task["priority"], task["work"]["state"]["category"]) == (
        "Core model (board)", "PRIORITY_URGENT", "CATEGORY_ACTIVE")
    assert 'title = "Core model (board)"' in r.json()["file"]["text"]
    # the file changing the same field to something else is a conflict, and nothing is applied
    clash = text.replace('title = "Core model"', 'title = "Core model (file)"').replace(
        'title = "Projects"', 'title = "Projects!"')
    r = put(c, james, clash, revision=1)
    assert r.status_code == 409, r.text
    err = r.json()["error"]
    assert err["code"] == "conflict" and err["revision"] == 2
    assert [(x["ref"], x["field"]) for x in err["conflicts"]] == [("MB-2", "title")]
    assert err["conflicts"][0]["current"] == "Core model (board)"
    assert get_epic(c, james, "MB-1")["work"]["title"] == "Projects"
    # an unknown revision is a conflict too: read the file again
    assert put(c, james, text, revision=99).status_code == 409


def test_a_file_with_mistakes_is_refused_whole(env):  # noqa: F811
    c, james = env["client"], env["james"]
    bad = FILE.replace('priority = "high"', 'priority = "high"\ncolour = "red"').replace(
        'needs = ["core-model"]', 'needs = ["nothing"]')
    r = put(c, james, bad)
    assert r.status_code == 422
    err = r.json()["error"]
    assert err["code"] == "invalid_request"
    assert [(p["line"], "colour" in p["message"] or "nothing" in p["message"]) for p in err["problems"]] == [
        (22, True), (27, True)], err["problems"]
    assert c.get(f"{BASE}/projects/MB", headers=james).status_code == 404
    # a file for another project, a stranger as owner, a sprint nobody made: nothing applied
    assert put(c, james, FILE, key="XY").status_code == 422
    r = put(c, james, FILE.replace('owner = "@scene"', 'owner = "@nobody"'))
    assert r.status_code == 422 and "@nobody" in r.json()["error"]["message"]
    r = put(c, james, FILE.replace('priority = "high"', 'sprint = "S9"'))
    assert r.status_code == 422 and "S9" in r.json()["error"]["message"]
    assert c.get(f"{BASE}/projects/MB", headers=james).status_code == 404


def test_who_reads_and_writes_project_files(env):  # noqa: F811
    c, james = env["client"], env["james"]
    put(c, james, FILE)
    conn = db.connect(env["data"] / "board.db")
    try:
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = ?", (scene,))
    finally:
        conn.close()
    guest = app_token(env["data"], "scene", "x")
    assert c.get(f"{BASE}/projects/MB/file", headers=guest).status_code == 200
    assert put(c, guest, FILE).status_code == 403
    assert c.get(f"{BASE}/projects/MB/file", headers=env["mac"]).status_code == 200     # a node reads it (MB-549)
    assert put(c, env["mac"], FILE).status_code == 403                                  # and never edits it
    assert c.get(f"{BASE}/projects/MB-1/file", headers=james).status_code == 422          # (a task's ref isn't a key)
    # an agent edits files too
    assert put(c, env["editor"], read(c, james)["text"], revision=1).status_code == 200


WORKSPACE = """\
# Workspace: James and his agents
[team.mb]
title = "Message Board"
members = ["@james", "@scene"]
sprints = { length = "2w", first = 2026-10-05, name = "Sprint {n}" }

[initiative.engine-first]
title = "Engine before apps"
owner = "@james"

[kind.video]
level = "task"
states = [
  { name = "Script", category = "todo" },
  { name = "Edit", category = "active" },
  { name = "Published", category = "done" },
]
"""


def put_ws(c, headers, text, revision=None, dry_run=False):
    """UpdateWorkspaceFile, as put is for a project's."""
    return c.patch(f"{BASE}/workspaceFile", headers=headers, json={
        "text": text, **({"revision": revision} if revision is not None else {}), **({"dryRun": True} if dry_run else {})})


def read_ws(c, headers) -> dict:
    return ok(c.get(f"{BASE}/workspaceFile", headers=headers))["file"]


def initiatives(c, headers) -> list[dict]:
    return ok(c.get(f"{BASE}/initiatives", headers=headers)).get("initiatives", [])


def sprints(c, headers, team) -> list[dict]:
    return ok(c.get(f"{BASE}/sprints", params={"team": team}, headers=headers)).get("sprints", [])


def test_the_workspace_file_sets_teams_kinds_and_initiatives(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = put_ws(c, james, WORKSPACE)
    assert r.status_code == 200, r.text
    out = r.json()
    assert {(o["op"], o.get("slug") or o.get("name")) for o in out["changes"]} == {
        ("OP_TEAM_SET", "mb"), ("OP_KIND_SET", "video"), ("OP_CREATE", "engine-first")}
    got = read_ws(c, env["scene"])
    assert got["revision"] == out["file"]["revision"] and "[kind.video]" in got["text"]
    assert got["text"] == out["file"]["text"] and got["text"].startswith("# Workspace: James and his agents")
    ini = initiatives(c, james)
    assert [(i["work"]["slug"], i["work"]["owner"]) for i in ini] == [("engine-first", {"id": member(env, "james"), "name": "james"})]
    iid = ini[0]["id"]
    # a project in the team, under the initiative: its sprints come from the team's cadence
    project = FILE.replace('owner = "@james"\n', 'owner = "@james"\nteam = "mb"\ninitiative = "engine-first"\n')
    project = project.replace('priority = "high"', 'priority = "high"\nsprint = "Sprint 2"\nkind = "video"\n'
                                                    'state = "Edit"')
    r = put(c, james, project)
    assert r.status_code == 200, r.text
    mb = get_project(c, james)
    assert mb["team"] == "mb" and mb["initiative"] == {"id": ini[0]["id"], "name": "engine-first"}
    task = get_task(c, james, "MB-2")
    assert sprints(c, james, "mb") == [{"id": "sprint_1", "team": "mb", "name": "Sprint 2",
                                        "start": day("2026-10-19"), "finish": day("2026-11-01")}]
    assert (task["work"]["kind"], task["work"]["state"], task["sprint"]) == (
        "video", {"kind": "video", "name": "Edit", "category": "CATEGORY_ACTIVE"}, {"id": "sprint_1"})
    assert put(c, james, project.replace("Sprint 2", "Sprint two")).status_code == 422
    far = put(c, james, project.replace("Sprint 2", "Sprint 9999"))            # 383 years on: no such sprint made
    assert far.status_code == 422 and "within 10 years" in far.text, far.text
    # a new cadence re-dates the sprints it made (cairn, thread 2800 [2840]); a sprint named otherwise stays
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO sprints (workspace_id, team, name, start, finish, created_at) "
                 "VALUES (1, 'mb', 'Launch week', '2026-10-20', '2026-10-24', 0)")
    weekly = read_ws(c, james)
    r = put_ws(c, james, weekly["text"].replace('length = "2w"', 'length = "1w"'), revision=weekly["revision"])
    assert r.status_code == 200, r.text
    assert {"op": "OP_SPRINTS_REDATE", "slug": "mb", "sprints": ["Sprint 2"]} in r.json()["changes"]
    dates = {s["name"]: (ymd(s["start"]), ymd(s["finish"])) for s in sprints(c, james, "mb")}
    assert dates == {"Sprint 2": ("2026-10-12", "2026-10-18"), "Launch week": ("2026-10-20", "2026-10-24")}
    assert get_task(c, james, "MB-2")["sprint"] == {"id": "sprint_1"}
    r = put_ws(c, james, r.json()["file"]["text"], revision=r.json()["file"]["revision"])   # again: nothing moves
    assert not [o for o in r.json().get("changes", []) if o["op"] == "OP_SPRINTS_REDATE"]
    out["file"]["revision"] = r.json()["file"]["revision"]                         # what follows builds on it

    rev = out["file"]["revision"]
    # a kind can't lose a state an item is in, or go while items use it
    r = put_ws(c, james, WORKSPACE.replace('  { name = "Edit", category = "active" },\n', ''), revision=rev)
    assert r.status_code == 422 and "Edit" in r.json()["error"]["message"]
    no_video = WORKSPACE[:WORKSPACE.index("[kind.video]")]
    r = put_ws(c, james, no_video, revision=rev)
    assert r.status_code == 422 and "still used" in r.json()["error"]["message"]
    # a state that moves category takes its items with it
    r = put_ws(c, james, WORKSPACE.replace('{ name = "Edit", category = "active" }',
                                           '{ name = "Edit", category = "review" }'), revision=rev)
    assert r.status_code == 200, r.text
    assert get_task(c, james, "MB-2")["work"]["state"]["category"] == "CATEGORY_REVIEW"
    # what changes on the board shows in the file: an initiative moved there
    ok(c.post(f"{BASE}/initiatives/{iid}:transition", json={"to": "active"}, headers=james))
    got = read_ws(c, james)
    assert 'state = "Active"' in got["text"] and got["revision"] == r.json()["file"]["revision"] + 1
    r = put_ws(c, james, got["text"], revision=got["revision"])
    assert r.status_code == 200 and "changes" not in r.json()
    # an initiative taken out is dropped
    rev = r.json()["file"]["revision"]
    text = r.json()["file"]["text"]
    start, end = text.index("[initiative.engine-first]"), text.index("[kind.video]")
    r = put_ws(c, james, text[:start] + text[end:], revision=rev)
    assert r.status_code == 200, r.text
    assert ok(c.get(f"{BASE}/initiatives/{iid}", headers=james))["initiative"]["work"]["state"]["category"] == \
        "CATEGORY_DROPPED"


def test_only_owners_and_admins_change_the_workspace_file(env):  # noqa: F811
    c = env["client"]
    assert put_ws(c, env["scene"], WORKSPACE).status_code == 403
    assert put_ws(c, env["james"], WORKSPACE + "[nonsense]\n").status_code == 422
    assert c.get(f"{BASE}/workspaceFile", headers=env["mac"]).status_code == 200        # a node reads it (MB-549)
    assert put_ws(c, env["mac"], WORKSPACE).status_code == 403


def test_an_epic_closes_with_its_last_task(env):  # noqa: F811
    """pm's after_move (project_evidence.py): by hand, by undo and by file."""
    c, james = env["client"], env["james"]
    text = put(c, james, FILE).json()["file"]["text"]
    ok(c.post(f"{BASE}/tasks/MB-2:transition", json={"to": "done"}, headers=james))
    assert get_epic(c, james, "MB-1")["work"]["state"]["category"] == "CATEGORY_BACKLOG"   # MB-3 is still open
    last = ok(c.post(f"{BASE}/tasks/MB-3:transition", json={"to": "dropped"}, headers=james))["move"]
    epic = get_epic(c, james, "MB-1")["work"]
    assert (epic["state"]["name"], epic["outcome"]) == ("Done", "OUTCOME_COMPLETED")
    assert ok(c.get(f"{BASE}/moves", headers=james, params={"epic": "MB-1"}))["moves"][0]["by"] == \
        {"id": member(env, "james"), "name": "james"}
    # undoing the last close reopens the task; the epic stays as it is (a person can move it back)
    ok(c.post(f"{BASE}/moves/{last['id']}:undo", headers=james))
    assert get_task(c, james, "MB-3")["work"]["state"]["category"] == "CATEGORY_BACKLOG"
    ok(c.post(f"{BASE}/epics/MB-1:transition", json={"to": "Building"}, headers=james))
    # closing it in the file closes the epic too, and the file says so
    now = read(c, james)
    rev, now = now["revision"], now["text"]
    at = now.index("[task.toml-routes]")
    r = put(c, james, now[:at] + now[at:].replace('state = "Backlog"', 'state = "Done"', 1), revision=rev)
    assert r.status_code == 200, r.text
    assert get_epic(c, james, "MB-1")["work"]["state"]["name"] == "Done"
    applied = r.json()["file"]["text"]
    at = applied.index("[epic.projects]")
    assert 'state = "Done"' in applied[at:applied.index("[task.core-model]")]
    assert text  # (the first file, for reference)
    # deleting an item takes its evidence with it
    conn = db.connect(env["data"] / "board.db")
    try:
        mb3 = conn.execute("SELECT id FROM items WHERE ref = 'MB-3'").fetchone()["id"]
        epic = conn.execute("SELECT id FROM items WHERE ref = 'MB-1'").fetchone()["id"]
        assert conn.execute("SELECT COUNT(*) FROM item_evidence WHERE item_id = ?", (epic,)).fetchone()[0] >= 1
    finally:
        conn.close()
    ok(c.delete(f"{BASE}/tasks/MB-3", headers=james))
    ok(c.delete(f"{BASE}/tasks/MB-2", headers=james))
    ok(c.delete(f"{BASE}/epics/MB-1", headers=james))
    conn = db.connect(env["data"] / "board.db")
    try:
        assert conn.execute("SELECT COUNT(*) FROM item_evidence WHERE item_id IN (?, ?)", (mb3, epic)).fetchone()[0] == 0
    finally:
        conn.close()


def test_start_dates_go_through_the_files(env):  # noqa: F811
    """MB-79: `start`, a Gantt bar's planned left end, on projects, epics, tasks and initiatives, in the
    files and on /v1 alike."""
    c, james = env["client"], env["james"]
    text = FILE.replace("target = 2026-11-01", "start = 2026-10-05\ntarget = 2026-11-01")
    text = text.replace('priority = "high"', 'priority = "high"\nstart = 2026-10-06\ntarget = 2026-10-09')
    r = put(c, james, text)
    assert r.status_code == 200, r.text
    assert get_project(c, james)["work"]["start"] == day("2026-10-05")
    task = get_task(c, james, "MB-2")["work"]
    assert (task["start"], task["target"]) == (day("2026-10-06"), day("2026-10-09"))
    # moved on the board, it's in the file; cleared in the file, it's gone from the board
    ok(c.patch(f"{BASE}/epics/MB-1", json={"changes": {"work": {"start": day("2026-10-07")}}}, headers=james))
    got = read(c, james)
    epic = got["text"][got["text"].index("[epic.projects]"):got["text"].index("[task.core-model]")]
    assert "start = 2026-10-07\n" in epic
    r = put(c, james, got["text"].replace("start = 2026-10-06\n", ""), revision=got["revision"])
    assert r.status_code == 200, r.text
    assert "start" not in get_task(c, james, "MB-2")["work"]
    assert put(c, james, got["text"].replace("start = 2026-10-06", 'start = "soon"'),
               revision=r.json()["file"]["revision"]).status_code == 422
    # an initiative's, in the workspace file
    r = put_ws(c, james, WORKSPACE.replace('title = "Engine before apps"\n',
                                           'title = "Engine before apps"\nstart = 2026-10-01\n'))
    assert r.status_code == 200, r.text
    ini = initiatives(c, james)
    assert ini[0]["work"]["start"] == day("2026-10-01") and "start = 2026-10-01" in r.json()["file"]["text"]


def test_a_dry_run_checks_a_file_and_saves_nothing(env):  # noqa: F811
    """pm-cli, thread 868 [5889]: `pointman projects check` asks core instead of a Python parser on the node:
    the same answer as an apply, or the same refusal, and nothing kept."""
    c, james = env["client"], env["james"]
    r = put(c, james, FILE, dry_run=True)
    assert r.status_code == 200, r.text
    assert r.json()["created"] == {"projects": "MB-1", "core-model": "MB-2", "toml-routes": "MB-3"}
    assert "saved" not in r.json()                                                # (false: a dry run)
    assert c.get(f"{BASE}/projects/MB", headers=james).status_code == 404        # nothing saved
    bad = put(c, james, FILE.replace('owner = "@scene"', 'owner = "@nobody"'), dry_run=True)
    assert bad.status_code == 422 and "@nobody" in bad.json()["error"]["message"]
    assert put(c, james, FILE).json()["file"]["revision"] == 1                   # the real apply: first revision
    again = put(c, james, FILE + '\n[task.more]\ntitle = "More"\nparent = "projects"\n', dry_run=True)
    assert again.status_code == 200 and again.json()["created"].get("more")
    assert read(c, james)["revision"] == 1                                        # still 1
    ws = put_ws(c, james, read_ws(c, james)["text"], dry_run=True)
    assert ws.status_code == 200, ws.text
