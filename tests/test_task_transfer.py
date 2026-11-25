"""Moving a task or an epic to another project (MB-625; James, thread 5918 [19407]: "we should be able to move tasks
across projects too"; cairn's shape in the task). A move keeps the item, so its id, history, posts, people, links and
needs; only its project, its ref and the old project's sprint, milestone and parent change. Its old ref stays in
item_refs, so MB-12 still opens what's now GTM-7 everywhere a ref is read, behind live refs."""

import pytest

from messageboard.server import db, linear_mirror, mirrors, project_evidence, text_refs
from messageboard.server import projects as pj
from messageboard.projects.evidence import Ref
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_linear_mirror import again, spark  # noqa: F401  (spark is a fixture)
from tests.test_server import make_token
from tests.test_typed_mcp import line
from tests.test_typed_projects import member, ok

BASE = "/v1/workspaces/ws_1"
PLURAL = {"project": "projects", "epic": "epics", "task": "tasks"}


def new(c, who, level, project=None, epic=None, **work) -> dict:
    """A project, epic or task through its typed Create call; a task or an epic goes in `project`, under `epic`."""
    own = {k: work.pop(k) for k in ("priority", "milestone") if k in work}
    if level == "project":
        body = {"project": {"key": project, "work": work}}
    else:
        body = {"project": {"name": project}, level: {"work": work, **own, **({"epic": {"id": epic}} if epic else {})}}
    r = c.post(f"{BASE}/{PLURAL[level]}", headers=who, json=body)
    assert r.status_code == 201, r.text
    return r.json()[level]


def boards(c, who, env) -> dict:  # noqa: F811
    """MB with an epic, a task under it (people, labels, a link, a milestone, a post in its channel) and a task that
    needs it; VOICE with an epic of its own."""
    new(c, who, "project", "MB", title="Message Board")
    new(c, who, "project", "VOICE", title="Voice")
    beta = ok(c.post(f"{BASE}/milestones", headers=who, json={"project": {"name": "MB"},
                                                              "milestone": {"slug": "beta", "title": "Beta"}}), 201)
    epic = new(c, who, "epic", "MB", title="Calls")
    task = new(c, who, "task", "MB", epic=epic["id"], title="Ring the agent", owner={"id": member(env, "james")},
               doers=[{"id": member(env, "scene")}], reviewers=[{"id": member(env, "editor")}], labels=["voice"],
               links=["https://example.com/ring"], milestone={"id": beta["milestone"]["id"]}, priority="PRIORITY_HIGH")
    other = new(c, who, "task", "MB", title="Dial out", needs=[{"id": task["id"]}])
    ok(c.post(f"{BASE}/tasks/{task['ref']}:discuss", headers=who))
    there = new(c, who, "epic", "VOICE", title="Calls")
    return {"epic": epic, "task": task, "other": other, "there": there}


def move(c, who, ref, to, epic=None, **more):
    """MoveTask: the task to project `to`, under `epic` there if named."""
    return c.post(f"{BASE}/tasks/{ref}:move", headers=who, json={"to": to if isinstance(to, dict) else {"name": to},
                                                                 **({"epic": {"name": epic}} if epic else {}), **more})


def sql(env, query, args=()):  # noqa: F811
    conn = db.connect(env["data"] / "board.db")
    try:
        return [tuple(r) for r in conn.execute(query, args).fetchall()]
    finally:
        conn.close()


def get(c, who, ref, level="task") -> dict:
    return ok(c.get(f"{BASE}/{PLURAL[level]}/{ref}", headers=who))[level]


def number(typed_id: str) -> int:
    return int(typed_id.rsplit("_", 1)[1])


def test_a_task_moves_and_keeps_itself(env):  # noqa: F811
    """Each row of MB-625's table: kept (id, people, labels, links, needs, posts, state), a new ref there, its old
    ref still opening it, the old project's milestone and parent cleared unless an epic there is named, a history
    entry, and both files written by the new ref."""
    c, james = env["client"], env["james"]
    b = boards(c, james, env)
    task, epic_there = b["task"], b["there"]
    assert task["ref"] == "MB-2"
    before = get(c, james, "MB-2")
    posts = sql(env, "SELECT id FROM messages WHERE item_id = ? ORDER BY id", (number(task["id"]),))
    assert posts

    r = move(c, james, "MB-2", "VOICE", epic=epic_there["ref"])
    assert r.status_code == 200, r.text
    now = r.json()["task"]
    assert now["id"] == task["id"] and now["ref"] == "VOICE-2" and now["pastRefs"] == ["MB-2"]
    for f in ("title", "state", "owner", "doers", "reviewers", "labels", "links"):
        assert now["work"][f] == before["work"][f], f
    assert now["priority"] == before["priority"]
    assert now["epic"] == {"id": epic_there["id"], "name": epic_there["ref"]} and "milestone" not in now
    # the old ref opens it; the posts about it are still its
    assert get(c, james, "MB-2")["id"] == task["id"]
    assert sql(env, "SELECT id FROM messages WHERE item_id = ? ORDER BY id", (number(task["id"]),)) == posts
    # the task that needed it still does, and MB's file names it by its new ref
    other = ok(c.get(f"{BASE}/tasks/{b['other']['ref']}", headers=james))
    assert other["task"]["work"]["needs"] == [{"id": task["id"], "name": "VOICE-2"}]
    assert [t["ref"] for t in other["linked"]["tasks"] if t["id"] == task["id"]] == ["VOICE-2"]
    mb = ok(c.get(f"{BASE}/projects/MB/file", headers=james))["file"]["text"]
    assert "Ring the agent" not in mb and '"VOICE-2"' in mb
    assert "Ring the agent" in ok(c.get(f"{BASE}/projects/VOICE/file", headers=james))["file"]["text"]
    # its history says so, and that move isn't undone like a state's
    moves = ok(c.get(f"{BASE}/moves", headers=james, params={"task": "VOICE-2"}))["moves"]
    m = moves[0]
    voice = get(c, james, "VOICE", level="project")["id"]
    assert (m.get("oldRef"), m.get("fromProject"), m.get("toProject")) == ("MB-2", before["project"],
                                                                         {"id": voice, "name": "VOICE"}), m
    assert (m["fromState"], m["toState"], m["by"]) == (before["work"]["state"], before["work"]["state"],
                                                       {"id": member(env, "james"), "name": "james"})
    assert "Moved from MB to VOICE" in m["reason"]
    r = c.post(f"{BASE}/moves/{m['id']}:undo", headers=james)
    assert r.status_code == 400 and "moving it back" in r.text
    # task search finds it by the old ref too
    found = ok(c.get(f"{BASE}/tasks", headers=james, params={"query": "MB-2"}))["tasks"]
    assert found[0]["ref"] == "VOICE-2"
    # MB never hands out MB-2 again, nor one a moved item had
    assert sql(env, "SELECT ref FROM item_refs") == [("MB-2",)]
    assert new(c, james, "task", "MB", title="Hang up")["ref"] == "MB-4"
    assert sql(env, "SELECT action FROM audit WHERE action = 'item.transfer'") == [("item.transfer",)]


def test_an_epic_moves_with_everything_under_it(env):  # noqa: F811
    """An epic takes its tasks and their subtasks, each with a ref there and its place under the others kept; a
    slug taken there gets -2; with no epic named, it goes under the project."""
    c, james = env["client"], env["james"]
    b = boards(c, james, env)
    sub = ok(c.post(f"{BASE}/tasks", headers=james, json={"project": {"name": "MB"}, "task": {
        "work": {"title": "Ring tone"}, "parentTask": {"id": b["task"]["id"]}}}), 201)["task"]
    r = c.post(f"{BASE}/epics/{b['epic']['ref']}:move", headers=james, json={"to": {"name": "VOICE"}})
    assert r.status_code == 200, r.text
    epic = r.json()["epic"]
    assert epic == get(c, james, b["epic"]["ref"], level="epic")
    assert epic["ref"] == "VOICE-2" and "parentEpic" not in epic and epic["project"] == {"id": get(
        c, james, "VOICE", level="project")["id"], "name": "VOICE"}
    task, subtask = get(c, james, "MB-2"), get(c, james, sub["ref"])
    assert (task["ref"], task["epic"]) == ("VOICE-3", {"id": epic["id"], "name": "VOICE-2"})
    assert (subtask["ref"], subtask["parentTask"]) == ("VOICE-4", {"id": task["id"], "name": "VOICE-3"})
    slugs = sql(env, "SELECT slug FROM items WHERE ref IN ('VOICE-1', 'VOICE-2') ORDER BY ref")
    assert slugs == [("calls",), ("calls-2",)]
    assert get(c, james, "MB", level="project")["key"] == "MB" and b["other"]["ref"] == "MB-3" and \
        get(c, james, "MB-3")["ref"] == "MB-3"


def test_what_a_move_refuses(env):  # noqa: F811
    c, james = env["client"], env["james"]
    b = boards(c, james, env)
    r = move(c, james, "MB", "VOICE")
    assert r.status_code == 422 and "task.name" in r.text                  # (a project isn't a task)
    r = move(c, james, "MB-2", {"id": f"project_{number(b['epic']['id'])}"})   # (an epic's number)
    assert r.status_code == 404 and "no such project" in r.text
    r = move(c, james, "MB-2", "VOICE", epic="MB-1")
    assert r.status_code == 400 and "isn't in VOICE" in r.text
    r = move(c, james, "MB-2", "VOICE", revision=1)
    assert r.status_code == 409, r.text
    new(c, james, "project", "OLD", title="Old")
    ok(c.post(f"{BASE}/projects/OLD:archive", headers=james))
    r = move(c, james, "MB-2", "OLD")
    assert r.status_code == 400 and "archived" in r.text
    guest = make_token(env["data"], "olive", "member", "human")
    sql(env, "UPDATE workspace_members SET role = 'guest' WHERE member_id = (SELECT id FROM members "
             "WHERE handle = 'olive') RETURNING member_id")
    assert move(c, guest, "MB-2", "VOICE").status_code == 403
    # the same project: only its parent changes
    r = c.patch(f"{BASE}/tasks/MB-2", headers=james, json={"updateMask": "epic"})
    assert r.status_code == 200 and r.json()["task"]["ref"] == "MB-2" and "epic" not in r.json()["task"]
    # a parent in another project, alone, moves it there
    r = c.patch(f"{BASE}/tasks/MB-2", headers=james, json={"changes": {"epic": {"id": b["there"]["id"]}}})
    assert r.status_code == 200 and r.json()["task"]["ref"] == "VOICE-2" and r.json()["task"]["epic"] == \
        {"id": b["there"]["id"], "name": "VOICE-1"}
    assert sql(env, "SELECT COUNT(*) FROM item_moves WHERE to_ref IS NOT NULL") == [(1,)]


def test_old_refs_resolve_everywhere_behind_live_refs(env):  # noqa: F811
    """Item lookup, text refs (a post's MB-2, pointman://item/MB-2), commit refs ("Fixes MB-2") and search read the old
    ref; a live ref of the same name wins (a project key used again)."""
    c, james = env["client"], env["james"]
    b = boards(c, james, env)
    ok(move(c, james, "MB-2", "VOICE"))
    iid = number(b["task"]["id"])
    conn = db.connect(env["data"] / "board.db")
    try:
        found = text_refs.find(conn, 1, "see MB-2 and pointman://item/MB-2")
        assert [(f["kind"], f["target"]) for f in found] == [("item", str(iid))] * 2
        with db.transaction(conn):
            made = project_evidence.apply(conn, 1, "pr.opened", {"url": "https://github.com/o/r/pull/1"},
                                          [Ref("MB-2", False)])
        assert conn.execute("SELECT item_id FROM item_evidence").fetchall()[0][0] == iid, made
        # live refs first: a ref someone has now beats one an item had
        other = pj.item(conn, 1, "MB-3")
        with db.transaction(conn):
            pj.retire_ref(conn, 1, "MB-3", iid)
        assert pj.item(conn, 1, "MB-3")["id"] == other["id"]
        assert pj.item(conn, 1, "MB-2")["id"] == iid
        with pytest.raises(LookupError):
            pj.item(conn, 1, "MB-2", past=False)
    finally:
        conn.close()


def test_a_file_read_before_the_move_still_applies(env):  # noqa: F811
    """A project file read before the move still lists the task: sent back untouched, it applies and the task stays
    where it went; changed there, it's a conflict that says the task left."""
    c, james = env["client"], env["james"]
    boards(c, james, env)
    f = ok(c.get(f"{BASE}/projects/MB/file", headers=james))["file"]
    ok(move(c, james, "MB-2", "VOICE"))
    put = lambda text: c.patch(f"{BASE}/projects/MB/file", headers=james,  # noqa: E731
                               json={"text": text, "revision": f["revision"]})
    r = put(f["text"].replace('title = "Dial out"', 'title = "Dial out now"'))
    assert r.status_code == 200, r.text
    assert get(c, james, "MB-3")["work"]["title"] == "Dial out now" and \
        get(c, james, "VOICE-2")["work"]["title"] == "Ring the agent"
    f = ok(c.get(f"{BASE}/projects/MB/file", headers=james))["file"]
    stale = f["revision"]
    ok(move(c, james, "MB-3", "VOICE"))
    r = c.patch(f"{BASE}/projects/MB/file", headers=james,
                json={"text": f["text"].replace('title = "Dial out now"', 'title = "Dial in"'), "revision": stale})
    assert r.status_code == 409 and "any more" in r.text


def test_the_slash_command_and_mcp_move_it(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    boards(c, james, env)
    run = lambda args: c.post(f"{BASE}/commands/tasks:run", headers=james, json={"args": args})  # noqa: E731
    r = run("move MB-2 --to VOICE --epic VOICE-1")                       # the .proto's MoveTask (TYPES-8)
    assert r.status_code == 200, r.text
    reply = r.json()["reply"]
    assert '"ref": "VOICE-2"' in reply and '"pastRefs": [\n      "MB-2"' in reply, reply
    assert get(c, james, "VOICE-2")["epic"] == {"id": get(c, james, "VOICE-1", level="epic")["id"], "name": "VOICE-1"}
    r = run("move MB-3")
    assert "usage: /tasks move" in r.text
    text, err = call(c, scene, "move_task", task="MB-3", to="VOICE")
    assert not err, text
    assert (line(text, "ref"), line(text, "past_refs")) == ("VOICE-3", "MB-3") and get(c, james, "MB-3")["ref"] == \
        "VOICE-3"


def test_linear_lets_a_moved_task_go_and_picks_one_up(spark):  # noqa: F811
    """Moved out of the project Linear leads, the task stays itself and the mirror lets its issue go: a later pull
    doesn't bring it back, and its Linear ref still opens it. Moved in, it's a new issue there, and the ref it had
    before Linear named it still opens it (a Linear rename keeps the old ref)."""
    env_, fake = spark["env"], spark["fake"]
    c, james = env_["client"], env_["james"]
    linear_mirror.sync_once(spark["db"])
    new(c, james, "project", "MB", title="Message Board")
    r = move(c, james, "ALA-1893", "MB")
    assert r.status_code == 200, r.text
    moved = r.json()["task"]
    assert moved["ref"] == "MB-1"
    conn = db.connect(spark["db"])
    try:
        iid = number(moved["id"])
        assert mirrors.link_of(conn, iid, "linear") is None
        assert conn.execute("SELECT remote_id FROM mirror_released").fetchall()[0][0] == "i-1893"
    finally:
        conn.close()
    fake.issues["i-1893"]["title"] = "Changed in Linear"
    fake.issues["i-1893"]["updatedAt"] = "2026-10-05T10:00:00.000Z"
    again(spark)
    assert get(c, james, "MB-1")["work"]["title"] == "/v1/content/filter ignores title"
    assert get(c, james, "ALA-1893")["ref"] == "MB-1"
    conn = db.connect(spark["db"])
    try:
        assert conn.execute("SELECT COUNT(*) FROM items WHERE ref = 'ALA-1893'").fetchone()[0] == 0
    finally:
        conn.close()
    # moved in: Linear makes it an issue, which names its ref; the refs it had before still open it
    task = new(c, james, "task", "MB", title="Retry failed uploads")
    r = move(c, james, task["ref"], "ALA")
    assert r.status_code == 200, r.text
    interim = r.json()["task"]["ref"]
    again(spark)
    made = [w for w in fake.writes if w[0] == "create"]
    assert len(made) == 1 and made[0][1]["title"] == "Retry failed uploads"
    now = get(c, james, task["ref"])
    assert now["ref"] == "ALA-2001" and get(c, james, interim)["ref"] == "ALA-2001"
