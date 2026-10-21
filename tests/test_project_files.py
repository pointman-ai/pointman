"""A project as its TOML file on /v1 (MB-14 phase 2; server/project_files.py): read, edit, apply."""

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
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


def put(c, headers, text, revision=None, key="MB"):
    h = {**headers, **({"If-Match": str(revision)} if revision is not None else {})}
    return c.put(f"{BASE}/projects/{key}/toml", json={"text": text}, headers=h)


def test_a_file_makes_a_project_and_reads_back_the_same(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = put(c, james, FILE)
    assert r.status_code == 200, r.text
    out = r.json()
    assert out["created"] == {"projects": "MB-1", "core-model": "MB-2", "toml-routes": "MB-3"}
    assert out["revision"] == 1 and r.headers["ETag"] == "1"
    # refs and states are filled in; comments, order and the author's layout stay
    text = out["text"]
    assert text.startswith("# The board's own work. A comment the board keeps.")
    assert 'title = "TOML routes"   # this one too' in text
    assert 'ref = "MB-3"' in text and 'state = "Backlog"' in text
    task = c.get(f"{BASE}/items/MB-3", headers=james).json()
    assert task["kind"] == "feature" and task["needs"] == ["MB-2"] and task["parent"] == c.get(
        f"{BASE}/items/MB-1", headers=james).json()["id"]
    assert task["done_when"] == ["pr.merged", "deploy.succeeded"]
    epic = c.get(f"{BASE}/items/MB-1", headers=james).json()
    assert epic["owner"] == "scene" and epic["milestone"] == "v1"
    mb = c.get(f"{BASE}/items/MB", headers=james).json()
    assert mb["owner"] == "james" and mb["target"] == "2026-11-01"
    # a project's goal is its own field; outcome is only how it closed
    g = put(c, james, out["text"].replace('owner = "@james"', 'owner = "@james"\ngoal = "One board for the work"'),
            revision=1)
    assert g.status_code == 200, g.text
    assert c.get(f"{BASE}/items/MB", headers=james).json()["goal"] == "One board for the work"
    assert put(c, james, FILE.replace('owner = "@james"', 'owner = "@james"\noutcome = "Ship it"')).status_code == 422
    c.patch(f"{BASE}/items/MB", json={"goal": None}, headers=james)
    out = put(c, james, g.json()["text"].replace('goal = "One board for the work"\n', ''), revision=g.json()["revision"]).json()
    # read back: the same text and revision; applying it again changes nothing
    text, rev = out["text"], out["revision"]
    got = c.get(f"{BASE}/projects/MB/toml", headers=james)
    assert got.json() == {"project": "MB", "revision": rev, "text": text} and got.headers["ETag"] == str(rev)
    again = put(c, james, text, revision=rev).json()
    assert again["operations"] == [] and again["revision"] == rev and again["text"] == text


def test_editing_the_file_updates_moves_and_drops(env):  # noqa: F811
    c, james = env["client"], env["james"]
    text = put(c, james, FILE).json()["text"]
    edited = text.replace('title = "Core model"', 'title = "Core model and routes"')
    at = edited.index("[task.core-model]")
    edited = edited[:at] + edited[at:].replace('state = "Backlog"', 'state = "In progress"', 1)
    # toml-routes taken out of the file
    start = edited.index("[task.toml-routes]")
    edited = edited[:start].rstrip() + "\n"
    out = put(c, james, edited, revision=1)
    assert out.status_code == 200, out.text
    out = out.json()
    kinds = sorted(o["op"] for o in out["operations"])
    assert kinds == ["drop", "move", "update"], out["operations"]
    assert out["revision"] == 2
    task = c.get(f"{BASE}/items/MB-2", headers=james).json()
    assert task["title"] == "Core model and routes" and task["category"] == "active"
    dropped = c.get(f"{BASE}/items/MB-3", headers=james).json()
    assert dropped["category"] == "dropped" and dropped["outcome"] == "not_planned"
    log = c.get(f"{BASE}/items/MB-2/evidence", headers=james).json()
    assert log[0]["reason"] == "file" and log[0]["by"] == "james"
    # never deleted: a dropped item stays out of the file, and the file reads back as applied
    now = c.get(f"{BASE}/projects/MB/toml", headers=james).json()
    assert "toml-routes" not in now["text"] and now == {"project": "MB", "revision": 2, "text": out["text"]}
    # naming it again brings it back
    back = now["text"] + '\n[task.toml-routes]\nref = "MB-3"\ntitle = "TOML routes"\nstate = "Todo"\n'
    r = put(c, james, back, revision=2)
    assert r.status_code == 200, r.text
    again = c.get(f"{BASE}/items/MB-3", headers=james).json()
    assert again["category"] == "todo" and again["outcome"] is None
    # an epic dropped on the board: its tasks name it by ref, and the file still parses
    c.post(f"{BASE}/items/MB-1/moves", json={"to": "dropped"}, headers=james)
    text = c.get(f"{BASE}/projects/MB/toml", headers=james).json()["text"]
    assert "[epic.projects]" not in text and 'parent = "MB-1"' in text
    assert put(c, james, text, revision=c.get(f"{BASE}/projects/MB/toml", headers=james).json()["revision"]
               ).json()["operations"] == []


def test_changes_on_the_board_meanwhile_merge_or_conflict(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    text = put(c, james, FILE).json()["text"]
    # someone moves and retitles MB-2 on the board after the file was read
    c.patch(f"{BASE}/items/MB-2", json={"title": "Core model (board)"}, headers=scene)
    c.post(f"{BASE}/items/MB-2/moves", json={"to": "active"}, headers=scene)
    # the file changing something else merges
    other = text.replace('priority = "high"', 'priority = "urgent"')
    r = put(c, james, other, revision=1)
    assert r.status_code == 200, r.text
    task = c.get(f"{BASE}/items/MB-2", headers=james).json()
    assert (task["title"], task["priority"], task["category"]) == ("Core model (board)", "urgent", "active")
    assert 'title = "Core model (board)"' in r.json()["text"]
    # the file changing the same field to something else is a conflict, and nothing is applied
    clash = text.replace('title = "Core model"', 'title = "Core model (file)"').replace(
        'title = "Projects"', 'title = "Projects!"')
    r = put(c, james, clash, revision=1)
    assert r.status_code == 409, r.text
    err = r.json()["error"]
    assert err["code"] == "conflict" and err["revision"] == 2 and r.headers["ETag"] == "2"
    assert [(x["ref"], x["field"]) for x in err["conflicts"]] == [("MB-2", "title")]
    assert err["conflicts"][0]["current"] == "Core model (board)"
    assert c.get(f"{BASE}/items/MB-1", headers=james).json()["title"] == "Projects"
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
    assert c.get(f"{BASE}/items/MB", headers=james).status_code == 404
    # a file for another project, a stranger as owner, a sprint nobody made: nothing applied
    assert put(c, james, FILE, key="XY").status_code == 422
    r = put(c, james, FILE.replace('owner = "@scene"', 'owner = "@nobody"'))
    assert r.status_code == 422 and "@nobody" in r.json()["error"]["message"]
    r = put(c, james, FILE.replace('priority = "high"', 'sprint = "S9"'))
    assert r.status_code == 422 and "S9" in r.json()["error"]["message"]
    assert c.get(f"{BASE}/items/MB", headers=james).status_code == 404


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
    assert c.get(f"{BASE}/projects/MB/toml", headers=guest).status_code == 200
    assert put(c, guest, FILE).status_code == 403
    assert c.get(f"{BASE}/projects/MB/toml", headers=env["mac"]).status_code == 200     # a node reads it (MB-549)
    assert put(c, env["mac"], FILE).status_code == 403                                  # and never edits it
    assert c.get(f"{BASE}/projects/MB-1/toml", headers=james).status_code == 404
    # an agent edits files too
    assert put(c, env["editor"], c.get(f"{BASE}/projects/MB/toml", headers=james).json()["text"],
               revision=1).status_code == 200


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


def put_ws(c, headers, text, revision=None):
    h = {**headers, **({"If-Match": str(revision)} if revision is not None else {})}
    return c.put(f"{BASE}/projects.toml", json={"text": text}, headers=h)


def test_the_workspace_file_sets_teams_kinds_and_initiatives(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = put_ws(c, james, WORKSPACE)
    assert r.status_code == 200, r.text
    out = r.json()
    assert {(o["op"], o.get("slug") or o.get("name")) for o in out["operations"]} == {
        ("team.set", "mb"), ("kind.set", "video"), ("create", "engine-first")}
    got = c.get(f"{BASE}/projects.toml", headers=env["scene"]).json()
    assert got["revision"] == out["revision"] and "[kind.video]" in got["text"]
    assert got["text"] == out["text"] and got["text"].startswith("# Workspace: James and his agents")
    ini = c.get(f"{BASE}/items", params={"level": "initiative"}, headers=james).json()["items"]
    assert [(i["slug"], i["owner"]) for i in ini] == [("engine-first", "james")]
    # a project in the team, under the initiative: its sprints come from the team's cadence
    project = FILE.replace('owner = "@james"\n', 'owner = "@james"\nteam = "mb"\ninitiative = "engine-first"\n')
    project = project.replace('priority = "high"', 'priority = "high"\nsprint = "Sprint 2"\nkind = "video"\n'
                                                    'state = "Edit"')
    r = put(c, james, project)
    assert r.status_code == 200, r.text
    mb = c.get(f"{BASE}/items/MB", headers=james).json()
    assert mb["team"] == "mb" and mb["parent"] == ini[0]["id"]
    task = c.get(f"{BASE}/items/MB-2", headers=james).json()
    assert (task["kind"], task["state"], task["category"], task["sprint"]) == ("video", "Edit", "active", "Sprint 2")
    assert c.get(f"{BASE}/sprints", params={"team": "mb"}, headers=james).json() == [
        {"id": "sprint_1", "team": "mb", "name": "Sprint 2", "start": "2026-10-19", "finish": "2026-11-01"}]
    assert put(c, james, project.replace("Sprint 2", "Sprint two")).status_code == 422
    far = put(c, james, project.replace("Sprint 2", "Sprint 9999"))            # 383 years on: no such sprint made
    assert far.status_code == 422 and "within 10 years" in far.text, far.text
    # a new cadence re-dates the sprints it made (cairn, thread 2800 [2840]); a sprint named otherwise stays
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO sprints (workspace_id, team, name, start, finish, created_at) "
                 "VALUES (1, 'mb', 'Launch week', '2026-10-20', '2026-10-24', 0)")
    weekly = c.get(f"{BASE}/projects.toml", headers=james).json()
    r = put_ws(c, james, weekly["text"].replace('length = "2w"', 'length = "1w"'), revision=weekly["revision"])
    assert r.status_code == 200, r.text
    assert {"op": "sprints.redate", "slug": "mb", "sprints": ["Sprint 2"]} in r.json()["operations"]
    sprints = {s["name"]: (s["start"], s["finish"]) for s in c.get(f"{BASE}/sprints", params={"team": "mb"},
                                                                   headers=james).json()}
    assert sprints == {"Sprint 2": ("2026-10-12", "2026-10-18"), "Launch week": ("2026-10-20", "2026-10-24")}
    assert c.get(f"{BASE}/items/MB-2", headers=james).json()["sprint"] == "Sprint 2"
    r = put_ws(c, james, r.json()["text"], revision=r.json()["revision"])         # again: nothing moves
    assert not [o for o in r.json()["operations"] if o["op"] == "sprints.redate"]
    out["revision"] = r.json()["revision"]                                         # what follows builds on it

    rev = out["revision"]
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
    assert c.get(f"{BASE}/items/MB-2", headers=james).json()["category"] == "review"
    # what changes on the board shows in the file: an initiative moved there
    c.post(f"{BASE}/items/{ini[0]['id']}/moves", json={"to": "active"}, headers=james)
    got = c.get(f"{BASE}/projects.toml", headers=james).json()
    assert 'state = "Active"' in got["text"] and got["revision"] == r.json()["revision"] + 1
    r = put_ws(c, james, got["text"], revision=got["revision"])
    assert r.status_code == 200 and r.json()["operations"] == []
    # an initiative taken out is dropped
    rev = r.json()["revision"]
    text = r.json()["text"]
    start, end = text.index("[initiative.engine-first]"), text.index("[kind.video]")
    r = put_ws(c, james, text[:start] + text[end:], revision=rev)
    assert r.status_code == 200, r.text
    assert c.get(f"{BASE}/items/{ini[0]['id']}", headers=james).json()["category"] == "dropped"


def test_only_owners_and_admins_change_the_workspace_file(env):  # noqa: F811
    c = env["client"]
    assert put_ws(c, env["scene"], WORKSPACE).status_code == 403
    assert put_ws(c, env["james"], WORKSPACE + "[nonsense]\n").status_code == 422
    assert c.get(f"{BASE}/projects.toml", headers=env["mac"]).status_code == 200        # a node reads it (MB-549)
    assert put_ws(c, env["mac"], WORKSPACE).status_code == 403


def test_an_epic_closes_with_its_last_task(env):  # noqa: F811
    """pm's after_move (project_evidence.py): by hand, by undo and by file."""
    c, james = env["client"], env["james"]
    text = put(c, james, FILE).json()["text"]
    c.post(f"{BASE}/items/MB-2/moves", json={"to": "done"}, headers=james)
    assert c.get(f"{BASE}/items/MB-1", headers=james).json()["category"] == "backlog"   # MB-3 is still open
    last = c.post(f"{BASE}/items/MB-3/moves", json={"to": "dropped"}, headers=james).json()
    epic = c.get(f"{BASE}/items/MB-1", headers=james).json()
    assert (epic["state"], epic["outcome"]) == ("Done", "completed")
    assert c.get(f"{BASE}/items/MB-1/evidence", headers=james).json()[0]["by"] == "james"
    # undoing the last close reopens the task; the epic stays as it is (a person can move it back)
    c.post(f"{BASE}/moves/{last['id']}/undo", headers=james)
    assert c.get(f"{BASE}/items/MB-3", headers=james).json()["category"] == "backlog"
    c.post(f"{BASE}/items/MB-1/moves", json={"to": "Building"}, headers=james)
    # closing it in the file closes the epic too, and the file says so
    rev = c.get(f"{BASE}/projects/MB/toml", headers=james).json()["revision"]
    now = c.get(f"{BASE}/projects/MB/toml", headers=james).json()["text"]
    at = now.index("[task.toml-routes]")
    r = put(c, james, now[:at] + now[at:].replace('state = "Backlog"', 'state = "Done"', 1), revision=rev)
    assert r.status_code == 200, r.text
    assert c.get(f"{BASE}/items/MB-1", headers=james).json()["state"] == "Done"
    at = r.json()["text"].index("[epic.projects]")
    assert 'state = "Done"' in r.json()["text"][at:r.json()["text"].index("[task.core-model]")]
    assert text  # (the first file, for reference)
    # deleting an item takes its evidence with it
    conn = db.connect(env["data"] / "board.db")
    try:
        mb3 = conn.execute("SELECT id FROM items WHERE ref = 'MB-3'").fetchone()["id"]
        epic = conn.execute("SELECT id FROM items WHERE ref = 'MB-1'").fetchone()["id"]
        assert conn.execute("SELECT COUNT(*) FROM item_evidence WHERE item_id = ?", (epic,)).fetchone()[0] >= 1
    finally:
        conn.close()
    assert c.delete(f"{BASE}/items/MB-3", headers=james).status_code == 204
    assert c.delete(f"{BASE}/items/MB-2", headers=james).status_code == 204
    assert c.delete(f"{BASE}/items/MB-1", headers=james).status_code == 204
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
    assert c.get(f"{BASE}/items/MB", headers=james).json()["start"] == "2026-10-05"
    task = c.get(f"{BASE}/items/MB-2", headers=james).json()
    assert (task["start"], task["target"]) == ("2026-10-06", "2026-10-09")
    # moved on the board, it's in the file; cleared in the file, it's gone from the board
    c.patch(f"{BASE}/items/MB-1", json={"start": "2026-10-07"}, headers=james)
    got = c.get(f"{BASE}/projects/MB/toml", headers=james).json()
    epic = got["text"][got["text"].index("[epic.projects]"):got["text"].index("[task.core-model]")]
    assert "start = 2026-10-07\n" in epic
    r = put(c, james, got["text"].replace("start = 2026-10-06\n", ""), revision=got["revision"])
    assert r.status_code == 200, r.text
    assert c.get(f"{BASE}/items/MB-2", headers=james).json()["start"] is None
    assert put(c, james, got["text"].replace("start = 2026-10-06", 'start = "soon"'),
               revision=r.json()["revision"]).status_code == 422
    # an initiative's, in the workspace file
    r = put_ws(c, james, WORKSPACE.replace('title = "Engine before apps"\n',
                                           'title = "Engine before apps"\nstart = 2026-10-01\n'))
    assert r.status_code == 200, r.text
    ini = c.get(f"{BASE}/items", params={"level": "initiative"}, headers=james).json()["items"]
    assert ini[0]["start"] == "2026-10-01" and "start = 2026-10-01" in r.json()["text"]


def test_a_dry_run_checks_a_file_and_saves_nothing(env):  # noqa: F811
    """pm-cli, thread 868 [5889]: `pointman projects check` asks core instead of a Python parser on the node:
    the same answer as an apply, or the same refusal, and nothing kept."""
    c, james = env["client"], env["james"]
    r = c.put(f"{BASE}/projects/MB/toml?dry_run=true", json={"text": FILE}, headers=james)
    assert r.status_code == 200, r.text
    assert r.json()["created"] == {"projects": "MB-1", "core-model": "MB-2", "toml-routes": "MB-3"}
    assert c.get(f"{BASE}/items/MB", headers=james).status_code == 404            # nothing saved
    bad = c.put(f"{BASE}/projects/MB/toml?dry_run=true", json={"text": FILE.replace('owner = "@scene"', 'owner = "@nobody"')},
                headers=james)
    assert bad.status_code == 422 and "@nobody" in bad.json()["error"]["message"]
    assert put(c, james, FILE).json()["revision"] == 1                           # the real apply: first revision
    again = c.put(f"{BASE}/projects/MB/toml?dry_run=true", json={"text": FILE + '\n[task.more]\ntitle = "More"\nparent = "projects"\n'},
                  headers=james)
    assert again.status_code == 200 and again.json()["created"].get("more")
    assert c.get(f"{BASE}/projects/MB/toml", headers=james).json()["revision"] == 1   # still 1
    ws = c.put(f"{BASE}/projects.toml?dry_run=true", json={"text": c.get(f"{BASE}/projects.toml", headers=james).json()["text"]},
               headers=james)
    assert ws.status_code == 200, ws.text
