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

BASE = "/v1/workspaces/ws_1"


def new(c, who, **fields) -> dict:
    r = c.post(f"{BASE}/items", headers=who, json=fields)
    assert r.status_code == 201, r.text
    return r.json()


def boards(c, who) -> dict:
    """MB with an epic, a task under it (people, labels, a link, a milestone, a post in its thread) and a task that
    needs it; VOICE with an epic of its own."""
    new(c, who, level="project", title="Message Board", key="MB")
    new(c, who, level="project", title="Voice", key="VOICE")
    assert c.post(f"{BASE}/milestones", headers=who, json={"project": "MB", "slug": "beta", "title": "Beta"}
                  ).status_code == 201
    epic = new(c, who, level="epic", title="Calls", parent="MB")
    task = new(c, who, level="task", title="Ring the agent", parent=epic["ref"], owner="james", doers=["scene"],
               reviewers=["editor"], labels=["voice"], links=["https://example.com/ring"], milestone="beta",
               priority="high")
    other = new(c, who, level="task", title="Dial out", parent="MB", needs=[task["ref"]])
    assert c.post(f"{BASE}/items/{task['ref']}/thread", headers=who).status_code == 200
    there = new(c, who, level="epic", title="Calls", parent="VOICE")
    return {"epic": epic, "task": task, "other": other, "there": there}


def sql(env, query, args=()):  # noqa: F811
    conn = db.connect(env["data"] / "board.db")
    try:
        return [tuple(r) for r in conn.execute(query, args).fetchall()]
    finally:
        conn.close()


def get(c, who, ref) -> dict:
    r = c.get(f"{BASE}/items/{ref}", headers=who)
    assert r.status_code == 200, r.text
    return r.json()


def test_a_task_moves_and_keeps_itself(env):  # noqa: F811
    """Each row of MB-625's table: kept (id, people, labels, links, needs, posts, state), a new ref there, its old
    ref still opening it, the old project's milestone and parent cleared unless an epic there is named, a history
    entry, and both files written by the new ref."""
    c, james = env["client"], env["james"]
    b = boards(c, james)
    task, epic_there = b["task"], b["there"]
    assert task["ref"] == "MB-2"
    before = get(c, james, "MB-2")
    posts = sql(env, "SELECT id FROM messages WHERE item_id = ? ORDER BY id", (int(task["id"][5:]),))
    assert posts

    r = c.patch(f"{BASE}/items/MB-2", headers=james, json={"project": "VOICE", "parent": epic_there["ref"]})
    assert r.status_code == 200, r.text
    now = r.json()
    assert now["id"] == task["id"] and now["ref"] == "VOICE-2"
    for f in ("title", "state", "owner", "doers", "reviewers", "labels", "links", "priority"):
        assert now[f] == before[f], f
    assert now["parent"] == epic_there["id"] and now.get("milestone") is None
    # the old ref opens it; the posts about it are still its
    assert get(c, james, "MB-2")["id"] == task["id"]
    assert sql(env, "SELECT id FROM messages WHERE item_id = ? ORDER BY id", (int(task["id"][5:]),)) == posts
    # the task that needed it still does, and MB's file names it by its new ref
    assert get(c, james, b["other"]["ref"])["needs"] == ["VOICE-2"]
    mb = c.get(f"{BASE}/projects/MB/toml", headers=james).json()["text"]
    assert "Ring the agent" not in mb and '"VOICE-2"' in mb
    assert "Ring the agent" in c.get(f"{BASE}/projects/VOICE/toml", headers=james).json()["text"]
    # its history says so, and that move isn't undone like a state's
    moves = c.get(f"{BASE}/items/VOICE-2/evidence", headers=james).json()
    m = moves[0]
    assert (m["from_ref"], m["to_ref"], m["from_state"], m["to_state"], m["by"]) == (
        "MB-2", "VOICE-2", before["state"], before["state"], "james")
    assert "Moved from MB to VOICE" in m["reason"]
    r = c.post(f"{BASE}/moves/{m['id']}/undo", headers=james)
    assert r.status_code == 400 and "moving it back" in r.text
    # task search finds it by the old ref too
    found = c.get(f"{BASE}/items", headers=james, params={"q": "MB-2"}).json()["items"]
    assert found[0]["ref"] == "VOICE-2"
    # MB never hands out MB-2 again, nor one a moved item had
    assert sql(env, "SELECT ref FROM item_refs") == [("MB-2",)]
    assert new(c, james, level="task", title="Hang up", parent="MB")["ref"] == "MB-4"
    assert sql(env, "SELECT action FROM audit WHERE action = 'item.transfer'") == [("item.transfer",)]


def test_an_epic_moves_with_everything_under_it(env):  # noqa: F811
    """An epic takes its tasks and their subtasks, each with a ref there and its place under the others kept; a
    slug taken there gets -2; with no epic named, it goes under the project."""
    c, james = env["client"], env["james"]
    b = boards(c, james)
    sub = new(c, james, level="task", title="Ring tone", parent=b["task"]["ref"])
    r = c.patch(f"{BASE}/items/{b['epic']['ref']}", headers=james, json={"project": "voice"})
    assert r.status_code == 200, r.text
    epic = r.json()
    assert epic["ref"] == "VOICE-2" and epic["parent"] == get(c, james, "VOICE")["id"]
    task, subtask = get(c, james, "MB-2"), get(c, james, sub["ref"])
    assert (task["ref"], task["parent"]) == ("VOICE-3", epic["id"])
    assert (subtask["ref"], subtask["parent"]) == ("VOICE-4", task["id"])
    slugs = sql(env, "SELECT slug FROM items WHERE ref IN ('VOICE-1', 'VOICE-2') ORDER BY ref")
    assert slugs == [("calls",), ("calls-2",)]
    assert get(c, james, "MB")["ref"] == "MB" and b["other"]["ref"] == "MB-3" and get(c, james, "MB-3")["ref"] == "MB-3"


def test_what_a_move_refuses(env):  # noqa: F811
    c, james = env["client"], env["james"]
    b = boards(c, james)
    patch = lambda ref, body, headers=james: c.patch(f"{BASE}/items/{ref}", headers=headers, json=body)  # noqa: E731
    r = patch("MB", {"project": "VOICE"})
    assert r.status_code == 400 and "only a task or an epic" in r.text
    r = patch("MB-2", {"project": "MB-1"})
    assert r.status_code == 400 and "isn't a project" in r.text
    r = patch("MB-2", {"project": "VOICE", "parent": "MB-1"})
    assert r.status_code == 400 and "isn't in VOICE" in r.text
    r = patch("MB-2", {"project": "VOICE"}, headers={**james, "If-Match": '"1"'})
    assert r.status_code == 409
    new(c, james, level="project", title="Old", key="OLD")
    assert c.post(f"{BASE}/projects/OLD/archive", headers=james).status_code == 200
    r = patch("MB-2", {"project": "OLD"})
    assert r.status_code == 400 and "archived" in r.text
    guest = make_token(env["data"], "olive", "member", "human")
    sql(env, "UPDATE workspace_members SET role = 'guest' WHERE member_id = (SELECT id FROM members "
             "WHERE handle = 'olive') RETURNING member_id")
    r = c.patch(f"{BASE}/items/MB-2", headers=guest, json={"project": "VOICE"})
    assert r.status_code == 403
    # the same project: only its parent changes
    r = patch("MB-2", {"project": "MB", "parent": "MB"})
    assert r.status_code == 200 and r.json()["ref"] == "MB-2" and r.json()["parent"] == get(c, james, "MB")["id"]
    # a parent in another project, alone, moves it there
    r = patch("MB-2", {"parent": b["there"]["ref"]})
    assert r.status_code == 200 and r.json()["ref"] == "VOICE-2" and r.json()["parent"] == b["there"]["id"]
    assert sql(env, "SELECT COUNT(*) FROM item_moves WHERE to_ref IS NOT NULL") == [(1,)]


def test_old_refs_resolve_everywhere_behind_live_refs(env):  # noqa: F811
    """Item lookup, text refs (a post's MB-2, pointman://item/MB-2), commit refs ("Fixes MB-2") and search read the old
    ref; a live ref of the same name wins (a project key used again)."""
    c, james = env["client"], env["james"]
    b = boards(c, james)
    assert c.patch(f"{BASE}/items/MB-2", headers=james, json={"project": "VOICE"}).status_code == 200
    iid = int(b["task"]["id"][5:])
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
    boards(c, james)
    f = c.get(f"{BASE}/projects/MB/toml", headers=james).json()
    assert c.patch(f"{BASE}/items/MB-2", headers=james, json={"project": "VOICE"}).status_code == 200
    put = lambda text: c.put(f"{BASE}/projects/MB/toml", headers={**james, "If-Match": str(f["revision"])},  # noqa: E731
                             json={"text": text})
    r = put(f["text"].replace('title = "Dial out"', 'title = "Dial out now"'))
    assert r.status_code == 200, r.text
    assert get(c, james, "MB-3")["title"] == "Dial out now" and get(c, james, "VOICE-2")["title"] == "Ring the agent"
    f = c.get(f"{BASE}/projects/MB/toml", headers=james).json()
    stale = f["revision"]
    assert c.patch(f"{BASE}/items/MB-3", headers=james, json={"project": "VOICE"}).status_code == 200
    r = c.put(f"{BASE}/projects/MB/toml", headers={**james, "If-Match": str(stale)},
              json={"text": f["text"].replace('title = "Dial out now"', 'title = "Dial in"')})
    assert r.status_code == 409 and "any more" in r.text


def test_the_slash_command_and_mcp_move_it(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    boards(c, james)
    run = lambda text: c.post(f"{BASE}/commands/run", headers=james, json={"text": text})  # noqa: E731
    r = run("/tasks move MB-2 voice --epic VOICE-1")
    assert r.status_code == 200, r.text
    assert "it's **VOICE-2** now" in r.json()["reply"] and "MB-2 still opens it" in r.json()["reply"]
    assert get(c, james, "VOICE-2")["parent"] == get(c, james, "VOICE-1")["id"]
    r = run("/tasks move MB-3")
    assert "usage: /tasks move" in r.text
    text, err = call(c, scene, "update_item", ref="MB-3", changes={"project": "VOICE"})
    assert not err, text
    assert "VOICE-3" in text and get(c, james, "MB-3")["ref"] == "VOICE-3"


def test_linear_lets_a_moved_task_go_and_picks_one_up(spark):  # noqa: F811
    """Moved out of the project Linear leads, the task stays itself and the mirror lets its issue go: a later pull
    doesn't bring it back, and its Linear ref still opens it. Moved in, it's a new issue there, and the ref it had
    before Linear named it still opens it (a Linear rename keeps the old ref)."""
    env_, fake = spark["env"], spark["fake"]
    c, james = env_["client"], env_["james"]
    linear_mirror.sync_once(spark["db"])
    new(c, james, level="project", title="Message Board", key="MB")
    r = c.patch(f"{BASE}/items/ALA-1893", headers=james, json={"project": "MB"})
    assert r.status_code == 200, r.text
    moved = r.json()
    assert moved["ref"] == "MB-1"
    conn = db.connect(spark["db"])
    try:
        iid = int(moved["id"][5:])
        assert mirrors.link_of(conn, iid, "linear") is None
        assert conn.execute("SELECT remote_id FROM mirror_released").fetchall()[0][0] == "i-1893"
    finally:
        conn.close()
    fake.issues["i-1893"]["title"] = "Changed in Linear"
    fake.issues["i-1893"]["updatedAt"] = "2026-10-05T10:00:00.000Z"
    again(spark)
    assert get(c, james, "MB-1")["title"] == "/v1/content/filter ignores title"
    assert get(c, james, "ALA-1893")["ref"] == "MB-1"
    conn = db.connect(spark["db"])
    try:
        assert conn.execute("SELECT COUNT(*) FROM items WHERE ref = 'ALA-1893'").fetchone()[0] == 0
    finally:
        conn.close()
    # moved in: Linear makes it an issue, which names its ref; the refs it had before still open it
    task = new(c, james, level="task", title="Retry failed uploads", parent="MB")
    r = c.patch(f"{BASE}/items/{task['ref']}", headers=james, json={"project": "ALA"})
    assert r.status_code == 200, r.text
    interim = r.json()["ref"]
    again(spark)
    made = [w for w in fake.writes if w[0] == "create"]
    assert len(made) == 1 and made[0][1]["title"] == "Retry failed uploads"
    now = get(c, james, task["ref"])
    assert now["ref"] == "ALA-2001" and get(c, james, interim)["ref"] == "ALA-2001"
