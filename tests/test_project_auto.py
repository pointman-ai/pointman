"""Projects drive agents (MB-526, MB-528; James, thread 14876 [14886]): a project's auto mode tells a task's agent
it's ready once its blockers are done and the agent has nothing else in progress there, and posts say which task
they're about (create_post's task, /v1's `item`, `pointman post --task`), listed on the task."""

import re
import threading
import time

import pytest

from messageboard.projects import Ref
from messageboard.server import db, project_auto, project_evidence
from messageboard.server import projects as pj
from messageboard.server.project_evidence import apply
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_core_wakes import general, node, queue  # noqa: F401
from tests.test_core_wakes import core  # noqa: F401  (a fixture)
from tests.test_projects_tools import project_file
from tests.test_server import make_token
from tests.test_typed_mcp import line
from tests.test_typed_projects import ok
from tests.test_wake_events import done, said, wakes, warm, woken

BASE = "/v1/workspaces/ws_1"


@pytest.fixture(autouse=True)
def no_cooldown(monkeypatch):
    """A task in Todo is ready at once here; the cooldown's own tests set it back (MB-534)."""
    monkeypatch.setattr(project_auto, "COOLDOWN", 0)


def project(c, who, key="PFE", auto=True) -> dict:
    r = c.post(f"{BASE}/projects", headers=who, json={"project": {"key": key, "work": {"title": "Projects first"},
                                                                  "auto": auto}})
    assert r.status_code == 201, r.text
    return r.json()["project"]


def mid(c, who, handle) -> dict:
    """A member's Ref, by handle (GetMember): its id and its name, as a request may send it and an answer gives it."""
    r = c.get(f"{BASE}/members/@{handle}", headers=who)
    assert r.status_code == 200, r.text
    return {"id": r.json()["member"]["id"], "name": handle}


def item_id(c, who, ref) -> dict:
    """What a need names: a task's or an epic's ItemRef, by its ref."""
    r = c.get(f"{BASE}/tasks/{ref}", headers=who)
    if r.status_code == 404:
        return {"id": ok(c.get(f"{BASE}/epics/{ref}", headers=who))["epic"]["id"]}
    return {"id": ok(r)["task"]["id"]}


def task(c, who, title, key="PFE", state="Todo", parent=None, milestone=None, priority=None, start=None,
         **work) -> str:
    """A task, in Todo unless `state` says otherwise: Todo is what auto mode announces (MB-534). People by handle,
    needs and the epic it's under (`parent`) by ref, its milestone by slug, as the tests name them."""
    for people in ("doers", "reviewers"):
        if people in work:
            work[people] = [mid(c, who, h) for h in work[people]]
    if "owner" in work:
        work["owner"] = mid(c, who, work["owner"])
    if "needs" in work:
        work["needs"] = [item_id(c, who, ref) for ref in work["needs"]]
    if start:
        y, m, d = (int(x) for x in start.split("-"))
        work["start"] = {"year": y, "month": m, "day": d}
    own = {}
    if parent:
        own["epic"] = {"id": ok(c.get(f"{BASE}/epics/{parent}", headers=who))["epic"]["id"]}
    if milestone:
        own["milestone"] = next({"id": m["id"]} for m in ok(c.get(f"{BASE}/milestones", headers=who, params={
            "project": key}))["milestones"] if m["slug"] == milestone)
    if priority:
        own["priority"] = f"PRIORITY_{priority.upper()}"
    r = c.post(f"{BASE}/tasks", headers=who, json={"project": {"name": key}, "state": state,
                                                   "task": {"work": {"title": title, **work}, **own}})
    assert r.status_code == 201, r.text
    return r.json()["task"]["ref"]


def epic(c, who, title, key="PFE", owner=None) -> str:
    return ok(c.post(f"{BASE}/epics", headers=who, json={"project": {"name": key}, "epic": {"work": {
        "title": title, **({"owner": mid(c, who, owner)} if owner else {})}}}), 201)["epic"]["ref"]


def move(c, who, ref, to):
    """The item's transition: a project's by its key, else a task's, else an epic's."""
    if "-" not in ref:
        r = c.post(f"{BASE}/projects/{ref}:transition", headers=who, json={"to": to})
    else:
        r = c.post(f"{BASE}/tasks/{ref}:transition", headers=who, json={"to": to})
        if r.status_code == 404:
            r = c.post(f"{BASE}/epics/{ref}:transition", headers=who, json={"to": to})
    assert r.status_code == 200, r.text


def auto(c, who, on: bool, key="PFE"):
    """UpdateProject's auto: off is cleared by its mask (false isn't a field given)."""
    return c.patch(f"{BASE}/projects/{key}", headers=who,
                   json={"changes": {"auto": True}} if on else {"updateMask": "auto"})


def get(c, who, ref, level="task") -> dict:
    return ok(c.get(f"{BASE}/{level}s/{ref}", headers=who))[level]


def sql(data, query, args=()):
    conn = db.connect(data / "board.db")
    try:
        return conn.execute(query, args).fetchall()
    finally:
        conn.close()


def alerts(env) -> list[tuple[str, list[str], str, str]]:
    """Auto mode's posts, oldest first: (the item, whom it mentions, its author, its words)."""
    rows = sql(env["data"], """SELECT m.id, i.ref, a.handle, m.body FROM messages m JOIN items i ON i.id = m.item_id
                               JOIN members a ON a.id = m.author_id WHERE (m.meta::jsonb -> 'ready') IS NOT NULL
                               ORDER BY m.id""")
    return [(r["ref"], [h for (h,) in sql(env["data"], """SELECT b.handle FROM mentions x JOIN members b
                                                            ON b.id = x.member_id WHERE x.message_id = ?
                                                            ORDER BY b.handle""", (r["id"],))],
             r["handle"], r["body"]) for r in rows]


def said_ready(ref, closed, start="In progress", finish="Done when it's finished") -> str:
    return (f"**{ref}** is ready: {closed}. Move it to {start}, pass task=\"{ref}\" on your posts about it, and "
            f"move it to {finish}.")


def test_a_three_task_chain_runs_by_itself_in_auto_mode(env):
    """A → Done tells B's agent, in B's own channel, as @board; B → Done tells C's. Each is about its task. A new
    channel starts with the alert as its first post, so the @handles in B's body wake nobody."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    assert project(c, james)["auto"] is True
    a = task(c, james, "Cut the intro", doers=["scene"])
    b = task(c, james, "Grade it", doers=["scene"], needs=[a], body="To the look @editor picked")
    cc = task(c, james, "Export it", doers=["editor"], needs=[b], reviewers=["james"])
    move(c, scene, a, "In progress")
    assert alerts(env) == []
    move(c, scene, a, "Done")
    assert alerts(env) == [(b, ["scene"], "board", f"@scene {said_ready(b, f'{a} is done')}")]
    item = get(c, james, b)
    listed = ok(c.get(f"{BASE}/posts", headers=james, params={"channel": item["work"]["channel"]["id"]}))
    posts = listed["posts"]
    assert len(posts) == 1 and posts[0]["author"] == mid(c, james, "board")
    assert [r["object"] for r in listed["activity"][0]["refs"] if r["written"] == "@scene"] == [
        {"member": mid(c, james, "scene")}]
    assert posts[0]["item"] == {"task": {"id": item["id"], "name": b}} and [t for t in listed["linked"]["tasks"] if t["ref"] == b] == [
        {"id": item["id"], "ref": b, "title": "Grade it", "state": {"kind": "task", "name": "Todo",
                                                                     "category": "CATEGORY_TODO"}}]
    text, _ = call(c, scene, "take_inbox")
    assert f"**{b}** is ready" in text

    move(c, scene, b, "In progress")
    move(c, scene, b, "Done")
    # C has a reviewer: its agent is told to move it to In review
    reviewed = said_ready(cc, f"{b} is done", finish="In review when it's finished (it has reviewers)")
    assert alerts(env)[1:] == [(cc, ["editor"], "board", f"@editor {reviewed}")]
    assert "is ready" in call(c, editor, "take_inbox")[0]


def test_a_commit_that_fixes_the_blocker_tells_the_next_tasks_agent(env):
    """Evidence closes most tasks ("Fixes PFE-1" in a merged PR): that's a move like any other. So is the epic it
    finishes, which can be a need itself."""
    c, james = env["client"], env["james"]
    project(c, james)
    core = epic(c, james, "Core")
    a = task(c, james, "The fix", kind="bug", doers=["editor"], parent=core)
    b = task(c, james, "Needs the fix", doers=["scene"], needs=[a])
    after = task(c, james, "Needs the epic", doers=["editor"], needs=[core])
    conn = db.connect(env["data"] / "board.db")
    try:
        with db.transaction(conn):
            moved = apply(conn, 1, "pr.merged", {"url": "https://github.com/x/y/pull/9"}, [Ref(a, True)])
    finally:
        conn.close()
    assert [m["to"] for m in moved] == ["Done", "Done"]          # the bug, then its epic
    assert [(r, w) for r, w, _, _ in alerts(env)] == [(b, ["scene"]), (after, ["editor"])]


def test_it_waits_while_its_agent_has_something_in_progress(env):
    """Busy with D, scene isn't told B is ready until D moves on; then the oldest ready first, one at a time."""
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    d = task(c, james, "Something else", doers=["scene"])
    a = task(c, james, "Blocker", doers=["editor"], state="Backlog")        # (not announced itself)
    b1 = task(c, james, "First ready", doers=["scene"], needs=[a])
    z = task(c, james, "Another blocker", doers=["editor"], state="Backlog")
    b2 = task(c, james, "Second ready", owner="scene", needs=[z])        # no doers: its owner hears
    move(c, scene, d, "In progress")
    move(c, james, a, "Done")
    time.sleep(0.01)
    move(c, james, z, "Done")
    assert alerts(env) == []                         # scene's busy with D
    assert sql(env["data"], "SELECT COUNT(*) FROM items WHERE ready_at IS NOT NULL")[0][0] == 2
    move(c, scene, d, "In review")                   # out of active: free
    assert [(r, w) for r, w, _, _ in alerts(env)] == [(b1, ["scene"])]
    move(c, scene, b1, "In progress")
    move(c, scene, b1, "Done")
    assert [(r, w) for r, w, _, _ in alerts(env)] == [(b1, ["scene"]), (b2, ["scene"])]


def test_an_active_project_or_epic_it_owns_doesnt_keep_it_busy(env):
    """Only tasks in progress keep an agent busy. The project is in itself (project_id is its own id), and the
    live check's owner of the Active project never heard (shipwright, thread 14876 [15045]); an epic it owns
    that's Building is the same."""
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    ok(c.patch(f"{BASE}/projects/PFE", headers=james, json={"changes": {"work": {"owner": mid(c, james, "scene")}}}))
    move(c, james, "PFE", "Active")
    core = epic(c, james, "Core", owner="scene")
    move(c, james, core, "Building")
    holder = task(c, james, "Holder", owner="scene", parent=core)
    a = task(c, james, "Step 1", owner="scene", parent=core)
    b = task(c, james, "Step 2", owner="scene", parent=core, needs=[a])
    move(c, scene, holder, "In progress")
    move(c, scene, a, "Done")
    assert alerts(env) == []                         # the holder's in progress
    move(c, scene, holder, "Done")
    assert [(x, w) for x, w, _, _ in alerts(env)] == [(b, ["scene"])]


def test_each_item_is_announced_once(env):
    """A blocker reopened and closed again, or more moves while its agent is free, say nothing new."""
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    a = task(c, james, "Blocker", doers=["editor"], state="Backlog")
    b = task(c, james, "Ready", doers=["scene"], needs=[a])
    other = task(c, james, "Unrelated", doers=["scene"], state="Backlog")
    move(c, james, a, "Done")
    move(c, james, a, "In progress")                 # reopened (to Todo, it'd be ready itself: MB-534)
    move(c, james, a, "Done")
    move(c, scene, other, "Todo")
    move(c, scene, other, "Done")
    assert [r for r, _, _, _ in alerts(env)] == [b]


def test_a_blocker_reopened_while_its_agent_was_busy_still_tells_it(env):
    """B closes while D's agent is busy, so D waits; B reopens; the agent frees up (D isn't ready then); B closes
    again: the agent hears now, once (shipwright, thread 14876 [14989])."""
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    busy = task(c, james, "Busy with it", doers=["scene"])
    b = task(c, james, "Blocker", doers=["james"])
    d = task(c, james, "Waits on it", doers=["scene"], needs=[b])
    move(c, scene, busy, "In progress")
    move(c, james, b, "Done")
    move(c, james, b, "Todo")
    move(c, scene, busy, "Done")
    assert alerts(env) == []
    move(c, james, b, "Done")
    assert [(x, w) for x, w, _, _ in alerts(env)] == [(d, ["scene"])]
    move(c, james, b, "Todo")
    move(c, james, b, "Done")
    assert [(x, w) for x, w, _, _ in alerts(env)] == [(d, ["scene"])]


def test_held_items_and_dropped_blockers(env):
    """A held item isn't ready, so nobody's told; a dropped blocker counts as closed, as a done one does."""
    c, james = env["client"], env["james"]
    project(c, james)
    a = task(c, james, "Blocker", doers=["editor"], state="Backlog")
    held = task(c, james, "Paused on purpose", doers=["scene"], needs=[a], held="waiting on the sponsor")
    two = task(c, james, "Two blockers", doers=["scene"], needs=[a, held])
    x = task(c, james, "Dropped one", doers=["editor"], state="Backlog")
    y = task(c, james, "Waits on the dropped", doers=["scene"], needs=[x])
    move(c, james, a, "Done")
    assert alerts(env) == []                         # held isn't ready; two still needs held
    assert sql(env["data"], "SELECT ready_at FROM items WHERE ref = ?", (held,))[0][0] is None
    move(c, james, x, "Canceled")
    assert [(r, t) for r, _, _, t in alerts(env)] == [(y, f"@scene {said_ready(y, f'{x} is canceled')}")]
    assert two not in [r for r, _, _, _ in alerts(env)]


def test_people_are_never_alerted(env):
    """Agents only: a person's task becomes ready as before, and nobody posts."""
    c, james = env["client"], env["james"]
    project(c, james)
    a = task(c, james, "Blocker", doers=["editor"])
    task(c, james, "James's own", doers=["james"], needs=[a])
    task(c, james, "James owns it", owner="james", needs=[a])
    mixed = task(c, james, "With an agent", doers=["james", "scene"], needs=[a])
    move(c, james, a, "Done")
    assert [(r, w) for r, w, _, _ in alerts(env)] == [(mixed, ["scene"])]


def test_auto_off_changes_nothing(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    assert "auto" not in project(c, james, auto=False)                 # (false: left out)
    a = task(c, james, "Blocker", doers=["scene"])
    b = task(c, james, "Next", doers=["scene"], needs=[a])
    move(c, scene, a, "In progress")
    move(c, scene, a, "Done")
    assert alerts(env) == []
    assert sql(env["data"], "SELECT COUNT(*) FROM items WHERE ready_at IS NOT NULL")[0][0] == 0
    assert get(c, james, b)["work"]["ready"] is True                             # (as it was before)


def test_switching_auto_on_tells_what_is_ready_already(env):
    """James switches it on in a project half done (cairn, thread 14876 [14986]): each free agent hears about its
    oldest ready task (by when its last need closed), a busy one waits, and switching off and on says nothing
    twice. A task in Backlog isn't announced, needs or none (MB-534)."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    project(c, james, auto=False)
    a1 = task(c, james, "Closed first", doers=["james"])
    a2 = task(c, james, "Closed second", doers=["james"])
    later = task(c, james, "Ready second", doers=["scene"], needs=[a2])          # ranks first, ready later
    first = task(c, james, "Ready first", doers=["scene"], needs=[a1])
    task(c, james, "Still blocked", doers=["scene"], needs=[task(c, james, "Open", doers=["james"])])
    task(c, james, "Held", doers=["scene"], needs=[a1], held="not yet")
    task(c, james, "No needs, in Backlog", doers=["scene"], state="Backlog")
    busy = task(c, james, "Busy with it", doers=["editor"])
    waits = task(c, james, "Editor's", doers=["editor"], needs=[a1])
    move(c, james, a1, "Done")
    time.sleep(0.01)
    move(c, james, a2, "Done")
    move(c, editor, busy, "In progress")
    assert alerts(env) == []
    r = auto(c, james, True)
    assert r.status_code == 200, r.text
    assert [(x, w) for x, w, _, _ in alerts(env)] == [(first, ["scene"])]
    ok(auto(c, james, False))
    ok(auto(c, james, True))
    assert [(x, w) for x, w, _, _ in alerts(env)] == [(first, ["scene"])]
    move(c, editor, busy, "Done")                    # free now: its own ready task
    move(c, scene, first, "In progress")
    move(c, scene, first, "Done")                    # and scene's next
    assert [(x, w) for x, w, _, _ in alerts(env)] == [(first, ["scene"]), (waits, ["editor"]), (later, ["scene"])]

    # a file that turns it on does the same
    project(c, james, key="SR", auto=False)
    blocker = task(c, james, "Blocker", key="SR", doers=["james"])
    ready = task(c, james, "Ready", key="SR", doers=["scene"], needs=[blocker])
    move(c, james, blocker, "Done")
    text, revision = project_file(call(c, scene, "get_project_file", project="SR")[0])
    text, err = call(c, scene, "update_project_file", project="SR", revision=revision,
                     text=text.replace('title = "Projects first"', 'title = "Projects first"\nauto = true'))
    assert not err, text
    assert alerts(env)[-1][:2] == (ready, ["scene"])


def test_two_blockers_closing_at_once_still_tell_its_agent(env, monkeypatch):
    """Each closes in its own transaction at the same moment (cairn, thread 14876 [14986]). If both checked before
    either committed, each would find the other blocker open and nobody would hear. They can't: a write transaction
    holds the board's one writer lock (and the event log's), so the second checks once the first has committed.
    Here each waits for the other after its move and after its check, which only a transaction running alongside
    can meet: without those locks both would check together and the alert would be lost."""
    c, james = env["client"], env["james"]
    project(c, james)
    real = project_auto.after_move
    meet = threading.Barrier(2, timeout=1)

    def together():
        try:
            meet.wait()
        except threading.BrokenBarrierError:
            pass                                     # the other is waiting for this one to commit

    def side_by_side(conn, it):
        together()                                   # both moved
        out = real(conn, it)
        together()                                   # both checked
        return out

    monkeypatch.setattr(project_auto, "after_move", side_by_side)
    a1 = task(c, james, "Blocker one", doers=["editor"])
    a2 = task(c, james, "Blocker two", doers=["james"])
    b = task(c, james, "Waits on both", doers=["scene"], needs=[a1, a2])
    start = threading.Barrier(2)
    failed = []

    def close(ref):
        conn = db.connect(env["data"] / "board.db")
        try:
            start.wait(5)
            with db.transaction(conn):
                it = pj.item(conn, 1, ref)
                pj.move(conn, it, "Done", None)
                project_evidence.after_move(conn, pj.item(conn, 1, it["id"]))
        except Exception as e:           # noqa: BLE001 - said below
            failed.append(e)
        finally:
            conn.close()

    threads = [threading.Thread(target=close, args=(ref,)) for ref in (a1, a2)]
    for t in threads:
        t.start()
    for t in threads:
        t.join(30)
    assert not failed, failed
    assert [(x, w) for x, w, _, _ in alerts(env)] == [(b, ["scene"])]


def test_auto_mode_is_set_on_the_project_in_the_api_and_its_file(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james, auto=False)
    t = task(c, james, "A task")
    r = c.patch(f"{BASE}/tasks/{t}", headers=james, json={"changes": {"auto": True}})   # (a task has no auto)
    assert r.status_code == 400 and '"auto"' in r.json()["error"]["message"]
    assert c.post(f"{BASE}/tasks", headers=james, json={"project": {"name": "PFE"}, "task": {
        "work": {"title": "x"}, "auto": True}}).status_code == 400
    assert ok(auto(c, james, True))["project"]["auto"] is True
    text, err = call(c, scene, "get_project_file", project="PFE")
    assert not err, text
    toml, revision = project_file(text)
    assert "\nauto = true\n" in toml
    text, err = call(c, scene, "update_project_file", project="PFE", text=toml.replace("auto = true", "auto = false"),
                     revision=revision)
    assert not err and "auto = true" not in project_file(text)[0], text
    assert "auto" not in get(c, james, "PFE", "project")
    toml, revision = project_file(call(c, scene, "get_project_file", project="PFE")[0])
    text, err = call(c, scene, "update_project_file", project="PFE", revision=revision,
                     text=toml.replace('title = "Projects first"', 'title = "Projects first"\nauto = true'))
    assert not err and get(c, james, "PFE", "project")["auto"] is True
    text, err = call(c, scene, "update_project_file", project="PFE",
                     text=project_file(text)[0].replace("auto = true", 'auto = "yes"'))
    assert err and "auto should be true or false" in text


def test_an_unknown_task_id_is_refused(env):
    """A ref that's nowhere, or another workspace's item, is refused in a sentence on every surface; nothing's
    posted."""
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'bravo', 'Bravo', 0)")
        theirs = conn.execute("""INSERT INTO items (workspace_id, level, kind, ref, title, state, category, rank,
                                                    created_at, updated_at)
                                 VALUES (2, 'task', 'task', 'ZZ-1', 'Theirs', 'Todo', 'todo', 'a', 0, 0)
                                 RETURNING id""").fetchone()[0]
    finally:
        conn.close()
    general_id = channel_id(c, james, "general")
    before = sql(env["data"], "SELECT COUNT(*) FROM messages")[0][0]
    # a ref none here has is a 404 (TYPES-20); `task` is a ref, `task_id` an id, each refused when it's the other
    for given, want in (({"task": "PFE-999"}, "task: no task PFE-999"), ({"task": "ZZ-1"}, "task: no task ZZ-1"),
                        ({"task_id": f"task_{theirs}"}, f"no task item_{theirs} in this workspace: give a ref like "
                                                        "MB-12 (list_tasks(query=…) finds one by its words or number)"),
                        ({"task": f"task_{theirs}"}, "a name is never shaped like an id"),
                        ({"task": str(theirs)}, "task.name: does not match"),
                        ({"task": theirs}, "Input should be a valid string")):
        text, err = call(c, scene, "create_post", channel=f"ch_{general_id}", blocks=["hi"], **given)
        assert err and want in text, (given, text)
    r = c.post(f"{BASE}/posts", headers=james, json={"channel": {"id": f"ch_{general_id}"},
                                                     "blocks": [{"text": {"markdown": "x"}}], "task": {"name": "ZZ-1"}})
    assert r.status_code == 404 and r.json()["error"]["message"] == "task: no task ZZ-1", r.text
    r = c.post(f"/v1/node/channels/{general_id}/messages", headers=mac, json={"body": "x", "item": "PFE-999"})
    assert r.status_code == 400 and "no task PFE-999 in this workspace" in r.text
    assert sql(env["data"], "SELECT COUNT(*) FROM messages")[0][0] == before


def test_a_post_in_an_items_channel_links_itself_and_the_task_lists_its_posts(env):
    """task on create_post, /v1's task and `pointman post --task` link a post; one in the item's own channel is linked
    without it. The item lists them (elsewhere: outside its own channel) and counts those, and a DM's post carries it
    without being listed."""
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    project(c, james, auto=False)
    t = task(c, james, "Grade it", doers=["scene"])
    tid = get(c, james, t)["id"]
    own = ok(c.post(f"{BASE}/tasks/{t}:discuss", headers=james))["task"]["work"]["channel"]["id"]
    reply = ok(c.post(f"{BASE}/posts", headers=james, json={"channel": {"id": own}, "blocks": [
        {"text": {"markdown": "how's the grade?"}}]}), 201)
    assert reply["post"]["item"] == {"task": {"id": tid, "name": t}}
    assert [x["state"]["category"] for x in reply["linked"]["tasks"] if x["id"] == tid] == ["CATEGORY_TODO"]
    assert ok(c.get(f"{BASE}/channels/{own}", headers=james))["channel"]["item"] == {"task": {"id": tid, "name": t}}
    text, err = call(c, scene, "create_post", channel=own, blocks=["halfway"])
    assert not err, text

    # elsewhere: a post with its task in another channel, a reply with its task, the CLI's --task (by ref, id or
    # number)
    text, err = call(c, scene, "create_channel", name="Grading notes")
    assert not err, text
    notes = line(text, "id")
    text, err = call(c, scene, "create_post", channel=notes, blocks=["LUT picked"], task=t)
    assert not err, text
    root = line(text, "id")
    post = lambda words, **more: c.post(f"{BASE}/posts", headers=james, json={  # noqa: E731
        "inThread": {"id": root}, "blocks": [{"text": {"markdown": words}}], **more})
    assert post("nice", task={"name": t.lower()}).status_code == 422     # (a ref is capitals, by design: [20823])
    reply2 = ok(post("nice", task={"name": t}), 201)
    assert reply2["post"]["item"] == {"task": {"id": tid, "name": t}}
    plain = ok(post("not about it"), 201)["post"]
    assert "item" not in plain                       # (only the item's own channel links by default)
    n = int(tid.split("_")[1])
    cli = c.post(f"/v1/node/channels/{notes.removeprefix('ch_')}/messages", headers=mac,
                 json={"body": "render done", "in_thread": int(root.removeprefix("post_")), "item": f"item_{n}"}).json()
    assert cli["item"]["ref"] == t
    text, err = call(c, scene, "create_post", channel="@james", blocks=["about the grade"], task=t)
    assert not err, text
    dm = int(line(text, "id").removeprefix("post_"))
    assert sql(env["data"], "SELECT item_id FROM messages WHERE id = ?", (dm,))[0][0] == n

    item = get(c, james, t)
    assert item["work"]["postCount"] == 3            # the post in Grading notes, its reply, the CLI's; not the DM's
    words = lambda p: "".join(b["text"]["markdown"] for b in p["blocks"] if "text" in b)  # noqa: E731
    every = ok(c.get(f"{BASE}/posts", headers=james, params={"task": t}))
    assert [words(p) for p in every["posts"]] == [
        "render done", "nice", "LUT picked", "halfway", "how's the grade?", "Talk about " + t + " here."]
    assert [x["name"] for x in every["linked"]["channels"] if x["id"] == every["posts"][0]["channel"]["id"]] == \
        ["Grading notes"] and not every.get("page", {}).get("next")
    elsewhere = ok(c.get(f"{BASE}/posts", headers=james, params={"task": t, "elsewhere": True, "limit": 2}))
    assert [words(p) for p in elsewhere["posts"]] == ["render done", "nice"] and elsewhere["page"]["next"]
    rest = ok(c.get(f"{BASE}/posts", headers=james, params={"task": t, "elsewhere": True, "limit": 2,
                                                            "after": elsewhere["page"]["next"]}))
    assert [words(p) for p in rest["posts"]] == ["LUT picked"] and not rest.get("page", {}).get("next")

    # agents see it: the task on posts outside its own channel, and the count on the task
    text, err = call(c, scene, "get_channel", channel=notes, include_posts=True)
    assert not err, text
    # (each post by its first block's words: `- [block_N] words`)
    by_words = lambda text: {p.split("\n      - [", 1)[1].split("] ", 1)[1].split("\n", 1)[0]: p  # noqa: E731
                             for p in text.split("\n  - id: post_")[1:]}
    assert f"item: {t} “Grade it”" in by_words(text)["LUT picked"], text
    text, err = call(c, scene, "list_posts", in_thread=root)      # (its replies, in its thread)
    assert not err, text
    replies = by_words(text)
    assert f"item: {t} “Grade it”" in replies["nice"] and "item: " not in replies["not about it"], text
    assert line(call(c, scene, "list_tasks", query=t)[0], "post_count") == "3"
    assert line(call(c, scene, "get_task", task=t)[0], "post_count") == "3"
    toml, revision = project_file(call(c, scene, "get_project_file", project="PFE")[0])
    text, err = call(c, scene, "update_project_file", project="PFE", text=toml, revision=revision)  # sent back whole
    assert not err and project_file(text)[0] == toml, text


def test_the_alert_wakes_its_agent_and_the_loop_guard_doesnt_count_it(core):
    """With its hour's runs from agents' posts used up, scene still hears its task is ready: a chain of tasks
    isn't agents waking each other, and each item says it once."""
    c, mac, james = core["c"], core["mac"], core["james"]
    core["agents"][0]["max_runs_per_hour"] = 1
    editor = make_token(core["data"], "editor", "admin", "agent")
    ch = general(c, james)
    project(c, james)
    a = task(c, james, "Blocker", doers=["editor"])
    b = task(c, james, "Ready", doers=["scene"], needs=[a])
    with node(c, mac) as ws:
        warm(c, james, ch)
        root = c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "the look"}).json()["id"]
        c.post(f"/api/channels/{ch}/messages", headers=editor, json={"body": "@scene relight it", "in_thread": root})
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)       # its one run this hour from agents' posts
        done(c, mac, wake)
        text, err = call(c, editor, "transition_task", task=a, to="Done")         # an agent's move
        assert not err, text
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake" and f"**{b}** is ready" in said(wake), queue(core, wake)
        assert len(wakes(core)) == 2


def milestone(c, who, slug, target, key="PFE"):
    y, m, d = (int(x) for x in target.split("-"))
    r = c.post(f"{BASE}/milestones", headers=who, json={"project": {"name": key}, "milestone": {
        "slug": slug, "title": slug, "target": {"year": y, "month": m, "day": d}}})
    assert r.status_code == 201, r.text


def test_the_next_ready_task_goes_by_priority_milestone_and_start(env, monkeypatch):
    """MB-532 (cairn, thread 14876 [15137]): week-4 polish ready first doesn't jump ahead of this week's work. An
    agent hears about its ready tasks by priority, then milestone, then its own date; one starting later waits for
    its day, when the hourly look (due) tells it."""
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    milestone(c, james, "week-1", "2026-10-24")
    milestone(c, james, "week-4", "2026-11-14")
    d = task(c, james, "Something else", doers=["scene"])
    a = task(c, james, "Blocker", doers=["editor"], state="Backlog")
    z = task(c, james, "Another blocker", doers=["editor"], state="Backlog")
    late = task(c, james, "Week-4 polish", doers=["scene"], needs=[a], milestone="week-4")
    soon = task(c, james, "This week's", doers=["scene"], needs=[z], milestone="week-1", priority="high")
    later = task(c, james, "Not yet", doers=["scene"], needs=[a], priority="urgent", start="2099-01-01")
    move(c, scene, d, "In progress")
    move(c, james, a, "Done")                        # late and later are ready first
    time.sleep(0.01)
    move(c, james, z, "Done")
    assert alerts(env) == []                         # scene's busy with D
    move(c, scene, d, "Done")
    assert [r for r, *_ in alerts(env)] == [soon]    # high, week 1: ahead of late, ready sooner
    move(c, scene, soon, "In progress")
    move(c, scene, soon, "Done")
    assert [r for r, *_ in alerts(env)] == [soon, late]     # later's start is in 2099: not yet, urgent or not
    move(c, scene, late, "In progress")
    move(c, scene, late, "Done")
    conn = db.connect(env["data"] / "board.db")
    try:
        with db.transaction(conn):
            assert project_auto.due(conn) == []      # still not its day
        monkeypatch.setattr(project_auto, "today", lambda: "2099-01-01")
        with db.transaction(conn):
            assert len(project_auto.due(conn)) == 1
        with db.transaction(conn):
            assert project_auto.due(conn) == []      # said once
    finally:
        conn.close()
    assert [r for r, *_ in alerts(env)] == [soon, late, later]


def test_an_owner_whose_task_has_a_doer_isnt_busy_on_it(env):
    """MB-532: who's busy goes by who hears (doers, else owner). editor owns X that scene is doing, so X in
    progress doesn't hold back editor's own ready task; it does hold back scene's."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    project(c, james)
    x = task(c, james, "Owned, done by another", owner="editor", doers=["scene"])
    a = task(c, james, "Blocker", doers=["editor"], state="Backlog")
    mine = task(c, james, "Editor's next", doers=["editor"], needs=[a])
    theirs = task(c, james, "Scene's next", doers=["scene"], needs=[a])
    move(c, scene, x, "In progress")
    move(c, editor, a, "Done")
    assert [(r, w) for r, w, _, _ in alerts(env)] == [(mine, ["editor"])]    # scene's busy with X
    move(c, scene, x, "Done")
    assert [(r, w) for r, w, _, _ in alerts(env)] == [(mine, ["editor"]), (theirs, ["scene"])]


def age(env, ref, seconds):
    """Its time in Todo, `seconds` longer, as if they'd passed (the cooldown's tests)."""
    conn = db.connect(env["data"] / "board.db")
    try:
        with db.transaction(conn):
            conn.execute("UPDATE items SET todo_at = todo_at - ? WHERE ref = ?", (seconds, ref))
    finally:
        conn.close()


def tick(env) -> list[int]:
    """Core's clock: what's newly ready, cooldowns ended or starts come, is announced (project_auto.due)."""
    conn = db.connect(env["data"] / "board.db")
    try:
        with db.transaction(conn):
            return project_auto.due(conn)
    finally:
        conn.close()


def test_a_todo_task_with_no_needs_is_announced_after_its_cooldown(env, monkeypatch):
    """MB-534 (James, thread 14876 [15152]): Todo means ready, needs or none, five minutes after it lands there;
    Backlog never is, however long it sits."""
    monkeypatch.setattr(project_auto, "COOLDOWN", 300)
    c, james = env["client"], env["james"]
    project(c, james)
    t = task(c, james, "Fresh, waits on nothing", doers=["scene"])
    kept = task(c, james, "Still being written", doers=["editor"], state="Backlog")
    assert tick(env) == [] and alerts(env) == []     # not cooled down yet
    age(env, t, 299)
    assert tick(env) == []
    age(env, t, 2)
    age(env, kept, 3600)
    assert len(tick(env)) == 1
    assert alerts(env) == [(t, ["scene"], "board", f"@scene {said_ready(t, '')}".replace("ready: .", "ready."))]
    assert tick(env) == []                           # said once


def test_backlog_to_todo_starts_the_cooldown(env, monkeypatch):
    monkeypatch.setattr(project_auto, "COOLDOWN", 300)
    c, james = env["client"], env["james"]
    project(c, james)
    t = task(c, james, "Written in Backlog", doers=["scene"], state="Backlog")
    age(env, t, 3600)                                # (no todo_at yet: never in Todo)
    assert tick(env) == []
    move(c, james, t, "Todo")
    assert tick(env) == []
    age(env, t, 301)
    assert [r for r, *_ in alerts(env)] == [] and len(tick(env)) == 1
    assert [r for r, *_ in alerts(env)] == [t]


def test_a_change_to_its_needs_or_assignees_in_the_cooldown_makes_it_wait(env, monkeypatch):
    """A blocker added in the cooldown: not ready. Who it's for changed in it: the five minutes start again."""
    monkeypatch.setattr(project_auto, "COOLDOWN", 300)
    c, james = env["client"], env["james"]
    project(c, james)
    blocker = task(c, james, "Turns out it needs this", doers=["editor"], state="Backlog")
    t = task(c, james, "Ready, or so it seemed", doers=["scene"])
    age(env, t, 200)
    ok(c.patch(f"{BASE}/tasks/{t}", headers=james, json={"changes": {"work": {"needs": [item_id(c, james, blocker)]}}}))
    age(env, t, 3600)
    assert tick(env) == []                           # its need is open
    u = task(c, james, "Someone else's after all", doers=["scene"])
    age(env, u, 200)
    ok(c.patch(f"{BASE}/tasks/{u}", headers=james, json={"changes": {"work": {"doers": [mid(c, james, "editor")]}}}))
    age(env, u, 200)                                 # 400 s in Todo, 200 since the change
    assert tick(env) == []
    age(env, u, 101)
    assert len(tick(env)) == 1 and [(r, w) for r, w, *_ in alerts(env)] == [(u, ["editor"])]


def test_a_cooled_down_todo_task_is_announced_when_its_blocker_closes(env, monkeypatch):
    monkeypatch.setattr(project_auto, "COOLDOWN", 300)
    c, james = env["client"], env["james"]
    project(c, james)
    blocker = task(c, james, "Blocker", doers=["editor"], state="Backlog")
    t = task(c, james, "Waits on it", doers=["scene"], needs=[blocker])
    age(env, t, 301)
    move(c, james, blocker, "Done")                  # at once, from the move: no clock needed
    assert [r for r, *_ in alerts(env)] == [t]


def test_switching_auto_on_announces_the_cooled_down_todo_tasks(env, monkeypatch):
    monkeypatch.setattr(project_auto, "COOLDOWN", 300)
    c, james = env["client"], env["james"]
    project(c, james, auto=False)
    t = task(c, james, "Been in Todo a while", doers=["scene"])
    fresh = task(c, james, "Just put in Todo", doers=["editor"])
    task(c, james, "In Backlog", doers=["editor"], state="Backlog")
    age(env, t, 3600)
    ok(auto(c, james, True))
    assert [r for r, *_ in alerts(env)] == [t]
    age(env, fresh, 301)
    tick(env)
    assert [r for r, *_ in alerts(env)] == [t, fresh]
