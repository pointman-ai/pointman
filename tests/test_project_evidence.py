"""Evidence moving items in core (docs/dev/projects.md section 4; server/project_evidence.py): each
delivery counts once, only closing evidence finishes an item, and an epic closes with its last task."""

from messageboard.projects import Ref
from messageboard.server import db
from messageboard.server.project_evidence import after_move, apply
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_typed_projects import ok

BASE = "/v1/workspaces/ws_1"
PLURAL = {"project": "projects", "epic": "epics", "task": "tasks"}


def make(c, james, level, key="MB", epic=None, **work):
    """A project, an epic in MB, or a task in MB under `epic` (its ref), through their typed Create calls."""
    if level == "project":
        body = {"project": {"key": key, "work": work}}
    else:
        under = {"epic": {"id": ok(c.get(f"{BASE}/epics/{epic}", headers=james))["epic"]["id"]}} if epic else {}
        body = {"project": {"name": key}, level: {"work": work, **under}}
    return ok(c.post(f"{BASE}/{PLURAL[level]}", json=body, headers=james), 201)[level]


def state(c, james, ref, level="task"):
    return ok(c.get(f"{BASE}/{PLURAL[level]}/{ref}", headers=james))[level]["work"]["state"]["name"]


def close(c, james, ref, to, level="task"):
    """Transition{Task,Epic}: the item to state `to`."""
    return ok(c.post(f"{BASE}/{PLURAL[level]}/{ref}:transition", json={"to": to}, headers=james))


def test_evidence_moves_items_once_and_closes_the_epic(env):
    c, james = env["client"], env["james"]
    make(c, james, "project", title="Message Board")
    make(c, james, "epic", title="Projects")                                        # MB-1
    make(c, james, "task", epic="MB-1", kind="bug", title="Label sync")             # MB-2
    make(c, james, "task", epic="MB-1", kind="feature", title="Projects page")      # MB-3
    make(c, james, "task", epic="MB-1", kind="bug", title="Docs typo")              # MB-4
    conn = db.connect(env["data"] / "board.db")

    def run(event, detail, *refs):
        with db.transaction(conn):
            return apply(conn, 1, event, detail, list(refs))

    # a branch for MB-2 starts its work; the same delivery again does nothing
    moved = run("branch.created", {"branch": "pm/mb-2-label-sync"}, Ref("MB-2", False))
    assert [(m["ref"], m["from"], m["to"]) for m in moved] == [("MB-2", "Backlog", "In progress")]
    assert run("branch.created", {"branch": "pm/mb-2-label-sync"}, Ref("MB-2", False)) == []
    # unknown refs are skipped
    assert run("pr.opened", {"url": "u1"}, Ref("MB-99", True), Ref("ALA-7", True)) == []

    # a bug closes on its merged PR
    moved = run("pr.merged", {"url": "https://github.com/x/y/pull/1"}, Ref("MB-2", True))
    assert [(m["ref"], m["to"]) for m in moved] == [("MB-2", "Done")]
    ev = ok(c.get(f"{BASE}/moves", params={"task": "MB-2"}, headers=james))["moves"]
    assert any(m["toState"]["name"] == "Done" and "pull/1" in (m.get("reason") or "") for m in ev)

    # "Part of MB-4": a merged PR that only names it doesn't finish it
    run("pr.opened", {"url": "https://github.com/x/y/pull/2"}, Ref("MB-4", False))
    assert run("pr.merged", {"url": "https://github.com/x/y/pull/2"}, Ref("MB-4", False)) == []
    assert state(c, james, "MB-4") == "In progress"
    # and that non-closing pr.merged doesn't count later either: a closing one does
    assert [m["to"] for m in run("pr.merged", {"url": "https://github.com/x/y/pull/3"}, Ref("MB-4", True))] == ["Done"]

    # a feature needs its deploy too; when it lands, the epic's last task is done and the epic with it
    run("pr.opened", {"url": "https://github.com/x/y/pull/4"}, Ref("MB-3", True))
    assert run("pr.merged", {"url": "https://github.com/x/y/pull/4"}, Ref("MB-3", True)) == []
    assert state(c, james, "MB-1", "epic") == "Shaping"
    moved = run("deploy.succeeded", {"sha": "abc123"}, Ref("MB-3", True))
    assert [(m["ref"], m["to"]) for m in moved] == [("MB-3", "Done"), ("MB-1", "Done")]


def test_a_move_by_hand_closes_the_epic_too(env):
    c, james = env["client"], env["james"]
    make(c, james, "project", title="Message Board")
    make(c, james, "epic", title="Projects")
    make(c, james, "task", epic="MB-1", title="Only task")
    close(c, james, "MB-2", "done")
    # the moves route calls after_move: the epic closed with its only task, once
    assert state(c, james, "MB-1", "epic") == "Done"
    conn = db.connect(env["data"] / "board.db")
    with db.transaction(conn):
        from messageboard.server import projects as pj
        assert after_move(conn, pj.item(conn, 1, "MB-2")) == []
    # held items stay put
    make(c, james, "task", title="Held one", held="waiting on James")
    with db.transaction(conn):
        assert apply(conn, 1, "branch.created", {"branch": "x"}, [Ref("MB-3", False)]) == []


def test_a_task_closed_again_closes_its_reopened_epic_again(env):
    c, james = env["client"], env["james"]
    make(c, james, "project", title="Message Board")
    make(c, james, "epic", title="Projects")
    make(c, james, "task", epic="MB-1", title="Only task")
    conn = db.connect(env["data"] / "board.db")
    from messageboard.server import projects as pj

    def close_task_and_tell_the_epic():
        close(c, james, "MB-2", "done")
        with db.transaction(conn):
            return [(m["ref"], m["to"]) for m in after_move(conn, pj.item(conn, 1, "MB-2"))]

    assert close_task_and_tell_the_epic() in ([("MB-1", "Done")], [])   # [] once the route calls after_move itself
    assert state(c, james, "MB-1", "epic") == "Done"
    close(c, james, "MB-1", "Building", "epic")
    close(c, james, "MB-2", "In progress")
    close_task_and_tell_the_epic()
    assert state(c, james, "MB-1", "epic") == "Done"


def test_linear_led_projects_keep_their_epics_open(env):
    """Linear decides when a Spark epic closes (patchbay, thread 2065 [2158]; Spark keeps epics open, [1586])."""
    from messageboard.server.project_evidence import leading_tool

    c, james = env["client"], env["james"]
    r = c.patch(f"{BASE}/projects/ALA/file", headers=james, json={
        "text": '[project]\nkey = "ALA"\ntitle = "Spark"\n[project.linear]\nmode = "lead"\nproject = "Spark"\n'
                '[epic.rinse]\ntitle = "[EPIC] Settings Page Cleanup"\n'
                '[task.filter]\ntitle = "Content filter"\nparent = "rinse"\n'})
    assert r.status_code in (200, 201), r.text
    close(c, james, "ALA-2", "done")
    assert state(c, james, "ALA-1", "epic") != "Done"                      # left to Linear
    conn = db.connect(env["data"] / "board.db")
    from messageboard.server import projects as pj
    assert leading_tool(conn, pj.item(conn, 1, "ALA-1")) == "linear"
    make(c, james, "project", title="Message Board")
    assert leading_tool(conn, pj.item(conn, 1, "MB")) is None
