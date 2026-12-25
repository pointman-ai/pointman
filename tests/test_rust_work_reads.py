"""ListRuns, ListChannels and ListTasks on both cores: with MB_TEST_CORE=rust each answer the Rust core gives is
checked against Python's for the same request (the test's app, served for the Rust core), byte for byte as JSON."""

import difflib
import json
import re
import time
from datetime import datetime

import httpx
import pytest

from messageboard.server import db
from tests import both_cores
from tests.test_at_work import channel_in, setup
from tests.test_board import env  # noqa: F401  (env is a fixture)

BASE = "/v1/workspaces/ws_1"
pytestmark = pytest.mark.both_cores


def ms(answer: dict) -> dict:
    """Times as whole milliseconds, their digits past the third cut, as lib.rs `stamp` and `stamp_ns` cut them: Python
    writes a time kept as a float with its float noise (rust-core.md). Rounding the noise (`…848999999`) gave 849
    where Rust writes 848."""
    def at(m) -> str:
        whole = int(datetime.fromisoformat(m[1] + "+00:00").timestamp())
        return f'"{whole * 1000 + int((m[2] or ".")[1:4].ljust(3, "0"))} ms"'
    return json.loads(re.sub(r'"(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(\.\d+)?Z"', at, json.dumps(answer)))


def same(c, who, path: str, core: str = "rust", **params) -> dict:
    """The answer, and under rust the same as Python's (status and JSON) for the same request, from `core`. Core
    writes some events a moment after a post, on its own (Needs you's refresh after each post: a today.updated, which is
    Today's `version`), and one that lands between the two reads made them differ by its id alone (MB-1089, evt_91
    against evt_93): both are read again, up to 5 times, and must then be the same."""
    for _ in range(5):
        got = c.get(f"{BASE}/{path}", params=params, headers=who)
        if both_cores.CORE != "rust":
            return got.json()
        live = both_cores.LIVE[db.postgres_url(c.app.state.data_dir / "board.db")]   # (LIVE may keep another test's
        assert got.headers["x-pointman-core"] == core, (path, params)                # cores: test_both_cores.py)
        py = httpx.get(f"{live.python.url}{BASE}/{path}", params=params, headers=who)
        mine, theirs = [json.dumps([r.status_code, ms(r.json())], indent=1, sort_keys=True).splitlines()
                        for r in (got, py)]
        if mine == theirs:
            return got.json()
        time.sleep(0.3)
    assert mine == theirs, "\n".join(difflib.unified_diff(theirs, mine, "python", "rust", lineterm=""))
    return got.json()


def test_runs_as_each_caller_sees_them(env):  # noqa: F811
    c, james, scene, editor, mac = env["client"], env["james"], env["scene"], env["editor"], env["mac"]
    work, first = setup(env)
    other, _ = channel_in(c, james, "Other", "hello")
    private = c.post("/api/dms", json={"handle": "editor"}, headers=scene).json()["id"]
    c.post(f"/api/channels/{private}/messages", json={"body": "@editor MB-2 between us"}, headers=scene)
    conn = db.connect(env["data"] / "board.db")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("scene", "editor")}
    now = time.time()
    for member, ch, status, started, finished, more in (
            ("scene", work, "running", now - 60, None, {"trigger_message_id": first, "activity": "Reading"}),
            ("scene", other, "done", now - 7200, now - 5400, {"summary": "Did it", "steps": 12, "cost_usd": 0.25}),
            ("editor", private, "cancelling", now - 30, None, {"activity": "Something private", "error": "x"}),
            ("editor", other, "failed", now - 600, now - 300, {"error": "boom"}),
            ("scene", work, "cancelled", now - 100, now - 90, {})):
        cols = ", ".join(["member_id", "channel_id", "status", "started_at", "finished_at", *more])
        conn.execute(f"INSERT INTO agent_runs ({cols}) VALUES ({', '.join('?' * (5 + len(more)))})",
                     (ids[member], ch, status, started, finished, *more.values()))
    hour_ago = time.strftime("%Y-%m-%dT%H:%M:%S.123456789Z", time.gmtime(now - 3600))
    for who in (james, scene, editor, mac):
        assert len(same(c, who, "runs")["runs"]) in (4, 5)
        same(c, who, "runs", active="true")
        same(c, who, "runs", since=hour_ago)
        page = same(c, who, "runs", limit=2)
        same(c, who, "runs", limit=2, after=page["page"]["next"], since=hour_ago)
        same(c, who, "runs", channel=f"ch_{work}", agent="scene")
        same(c, who, "runs", channel=f"ch_{private}")
        same(c, who, "runs", agent=f"mem_{ids['editor']}", limit=0)
        same(c, who, "runs", agent="mem_999999", after="run_x")
        same(c, who, "runs", after="job_1", limit=500)
        same(c, who, "runs", agent="nobody")
        same(c, who, "runs", channel="chan_1")
    hidden = same(c, james, "runs", agent="editor")["runs"]
    assert [("channel" in r, "activity" in r) for r in hidden] == [(True, False), (False, False)]
    conn.close()


def test_channels_as_each_caller_sees_them(env):  # noqa: F811
    c, james, scene, editor, mac = env["client"], env["james"], env["scene"], env["editor"], env["mac"]
    work, _ = setup(env)                           # MB-2 named in its first post
    other, _ = channel_in(c, james, "Other", "hello @scene")
    quiet, _ = channel_in(c, james, "Quiet", "nothing here")
    c.post(f"/api/channels/{other}/messages", json={"body": "and again @scene"}, headers=james)
    c.post(f"/api/channels/{work}/messages", json={"body": "on it"}, headers=scene)
    dm = c.post("/api/dms", json={"handle": "editor"}, headers=scene).json()["id"]
    c.post(f"/api/channels/{dm}/messages", json={"body": "@editor between us"}, headers=scene)
    c.post("/api/dms", json={"handle": "james"}, headers=scene)     # a DM with no posts isn't listed
    conn = db.connect(env["data"] / "board.db")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("james", "scene")}
    task = conn.execute("SELECT id FROM items WHERE ref = 'MB-2'").fetchone()[0]
    conn.execute("UPDATE channels SET item_id = ?, topic = 'the work' WHERE id = ?", (task, quiet))
    conn.execute("UPDATE channels SET archived_at = ?, archived_by = ? WHERE id = ?",
                 (time.time(), ids["james"], other))
    conn.execute("UPDATE channel_members SET left_at = ? WHERE channel_id = ? AND member_id = ?",
                 (time.time(), quiet, ids["james"]))
    grp = conn.execute("INSERT INTO groups (workspace_id, member_id, name, rank) VALUES (1, ?, 'Mine', 'a') "
                       "RETURNING id", (ids["james"],)).fetchone()[0]
    conn.execute("INSERT INTO group_channels (member_id, channel_id, group_id, rank) VALUES (?, ?, ?, 'a')",
                 (ids["james"], work, grp))
    for path, paused in (("old", 0), ("renders", 1)):
        conn.execute("INSERT INTO syncs (path, channel_id, created_at, paused) VALUES (?, ?, ?, ?)",
                     (path, work, time.time(), paused))
    for who in (james, scene, editor, mac):
        same(c, who, "channels")
        same(c, who, "channels", kind="KIND_DM")
        same(c, who, "channels", kind="KIND_CHANNEL", archived="true")
        page = same(c, who, "channels", limit=1)
        if "page" in page:
            same(c, who, "channels", limit=1, after=page["page"]["next"])
        for item in ("MB-2", f"task_{task}", "MB", "MB-1", "MB-99", "task_999999"):
            same(c, who, "channels", item=item)
        same(c, who, "channels", item="MB-2", archived="true")
        same(c, who, "channels", group=f"grp_{grp}")
        same(c, who, "channels", group="grp_9999999999999999999")
        same(c, who, "channels", limit=0)
        same(c, who, "channels", after="cur_x")
        same(c, who, "channels", after="9")
    mine = same(c, james, "channels")["channels"]
    assert [ch["id"] for ch in mine] == [f"ch_{work}"]
    assert mine[0]["sync"] == {"id": mine[0]["sync"]["id"], "path": "renders", "paused": True}
    conn.close()


def test_a_machines_own_member_lists_the_channels_it_may_see(env):  # noqa: F811
    """It posts without joining, so `pointman channels list` was empty on a fresh board (MB-1129)."""
    c, james, scene, editor, mac = env["client"], env["james"], env["scene"], env["editor"], env["mac"]
    listed = lambda who, **params: [ch.get("name") for ch in same(c, who, "channels", **params).get("channels", [])]  # noqa: E731
    before = listed(editor)
    assert listed(mac) == ["general"]
    other, _ = channel_in(c, james, "Other", "hello")
    dm = c.post("/api/dms", json={"handle": "scene"}, headers=james).json()["id"]
    c.post(f"/api/channels/{dm}/messages", json={"body": "between us"}, headers=james)
    assert listed(mac) == ["Other", "general"]          # no one else's DM
    assert listed(mac, kind="KIND_DM") == [] and listed(mac, archived="true") == []
    assert listed(editor) == before and "Other" not in before       # an agent's: still those it's in
    assert "Other" in listed(james) and "Other" not in listed(scene)


def test_tasks_as_each_caller_sees_them(env):  # noqa: F811
    c, james, scene, editor, mac = env["client"], env["james"], env["scene"], env["editor"], env["mac"]
    setup(env)                                     # MB, epic MB-1, task MB-2 under it
    new = lambda project, task: c.post(f"{BASE}/tasks", json={"project": {"name": project}, "task": task},  # noqa: E731
                                       headers=james).json()["task"]["id"]
    ok = c.post(f"{BASE}/projects", json={"project": {"key": "OPS", "work": {"title": "Ops"}}}, headers=james)
    assert ok.status_code == 201, ok.text
    sub = new("MB", {"parentTask": {"name": "MB-2"}, "work": {"title": "A subtask", "body": "See MB-2 and @scene"}})
    done = new("MB", {"work": {"title": "Shipped at work", "labels": ["ship"]}, "priority": "PRIORITY_HIGH",
                      "estimate": 2.5})
    new("OPS", {"work": {"title": "Ops at work"}})
    conn = db.connect(env["data"] / "board.db")
    n = lambda tid: int(tid.split("_")[1])  # noqa: E731
    scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    sprint = conn.execute("INSERT INTO sprints (workspace_id, team, name, start, finish, created_at) VALUES "
                          "(1, 'core', 'S1', '2026-12-01', '2026-12-14', 0) RETURNING id").fetchone()[0]
    project = conn.execute("SELECT id FROM items WHERE ref = 'MB'").fetchone()[0]
    ms = conn.execute("INSERT INTO milestones (workspace_id, project_id, slug, title, created_at) VALUES "
                      "(1, ?, 'beta', 'Beta', 0) RETURNING id", (project,)).fetchone()[0]
    conn.execute("UPDATE items SET sprint_id = ?, milestone_id = ?, kind = 'bug' WHERE id = ?", (sprint, ms, n(sub)))
    conn.execute("UPDATE items SET category = 'done', state = 'Done', closed_at = ? WHERE id = ?",
                 (time.time() - 60, n(done)))
    conn.execute("INSERT INTO item_people (item_id, member_id, role) VALUES (?, ?, 'doer')", (n(sub), scene_id))
    conn.execute("UPDATE items SET owner_id = ? WHERE id = ?", (scene_id, n(done)))  # owner of one, doer of another
    conn.execute("INSERT INTO item_links (item_id, kind, target_id, created_at) VALUES (?, 'duplicates', ?, 0), "
                 "(?, 'needs', ?, 0)", (n(done), n(sub), n(sub), n(done)))
    conn.execute("INSERT INTO item_refs (workspace_id, ref, item_id, until) VALUES (1, 'OLD-7', ?, 0)", (n(sub),))
    hour_ago = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() - 3600))
    epic = conn.execute("SELECT id FROM items WHERE ref = 'MB-1'").fetchone()[0]
    for who in (james, scene, editor, mac):
        same(c, who, "tasks")
        same(c, who, "tasks", closed="true")
        same(c, who, "tasks", category="CATEGORY_DONE", closed_since=hour_ago, limit=500)
        page = same(c, who, "tasks", closed="true", limit=2)
        same(c, who, "tasks", closed="true", limit=2, after=page["page"]["next"])
        for after in ("item_999999", "OLD-7", "MB-2"):
            same(c, who, "tasks", after=after)
        for project in ("MB", f"project_{project}", "OPS", "NOPE", "MB-2"):
            same(c, who, "tasks", project=project)
        for e in ("MB-1", f"epic_{epic}", "MB-2", "MB-77"):
            same(c, who, "tasks", epic=e)
        same(c, who, "tasks", parent_task="MB-2")
        same(c, who, "tasks", parent_task="MB-1")
        for member in ("scene", "james", f"mem_{scene_id}", "nobody", "mem_999999"):
            same(c, who, "tasks", member=member, closed="true")
        page = same(c, who, "tasks", member="scene", closed="true", limit=1)  # owner and doer runs, merged, paged
        if "page" in page:
            same(c, who, "tasks", member="scene", closed="true", limit=1, after=page["page"]["next"])
        for s in (f"sprint_{sprint}", "sprint_999"):
            same(c, who, "tasks", sprint=s)
        for m in (f"ms_{ms}", "ms_999"):
            same(c, who, "tasks", milestone=m)
        same(c, who, "tasks", kind="bug")
        same(c, who, "tasks", ready="true")
        for q in ("MB-2", "2", "at work", "", "old-7", "50%_"):
            same(c, who, "tasks", query=q, closed="true")
        same(c, who, "tasks", query="at work", member="scene")
        same(c, who, "tasks", "python", query="Ünïcode")
        same(c, who, "tasks", limit=0)
    got = same(c, james, "tasks", closed="true", query="subtask")["tasks"]
    assert [(t["parentTask"], t["pastRefs"], t["sprint"]) for t in got] == [
        ({"id": f"task_{n(sub) - 2}", "name": "MB-2"}, ["OLD-7"], {"id": f"sprint_{sprint}"})]
    conn.close()


def test_milestone_and_sprint_cards_in_each_case(env):  # noqa: F811
    """A task's milestone and sprint cards in Linked, in more than one case each: a milestone with no days, one due
    today with its deadline ahead, one long past; a sprint that ended, one going on, one not started."""
    c, james, scene = env["client"], env["james"], env["scene"]
    setup(env)
    conn = db.connect(env["data"] / "board.db")
    project = conn.execute("SELECT id FROM items WHERE ref = 'MB'").fetchone()[0]
    def day(days: int) -> str:
        return time.strftime("%Y-%m-%d", time.gmtime(time.time() + days * 86400))

    milestones = [conn.execute("INSERT INTO milestones (workspace_id, project_id, slug, title, target, deadline, "
                               "created_at) VALUES (1, ?, ?, ?, ?, ?, 0) RETURNING id",
                               (project, slug, slug.title(), target, deadline)).fetchone()[0]
                  for slug, target, deadline in (("empty", None, None), ("due", day(0), day(7)),
                                                 ("past", "2025-01-06", ""))]
    sprints = [conn.execute("INSERT INTO sprints (workspace_id, team, name, start, finish, created_at) VALUES "
                            "(1, 'core', ?, ?, ?, 0) RETURNING id", (name, start, finish)).fetchone()[0]
               for name, start, finish in (("Ended", "2025-01-06", "2025-01-19"), ("Now", day(-3), day(10)),
                                           ("Next", day(30), day(44)))]
    for i, (m, s) in enumerate(zip(milestones, sprints)):
        tid = c.post(f"{BASE}/tasks", json={"project": {"name": "MB"}, "task": {"work": {"title": f"Planned {i}"}}},
                     headers=james).json()["task"]["id"]
        conn.execute("UPDATE items SET milestone_id = ?, sprint_id = ? WHERE id = ?", (m, s, int(tid.split("_")[1])))
    for who in (james, scene):
        linked = same(c, who, "tasks")["linked"]
        for m in milestones:
            same(c, who, "tasks", milestone=f"ms_{m}")
        for s in sprints:
            same(c, who, "tasks", sprint=f"sprint_{s}")
    assert {m["title"]: ("target" in m, "deadline" in m) for m in linked["milestones"]} == {
        "Empty": (False, False), "Due": (True, True), "Past": (True, False)}
    assert [s["name"] for s in linked["sprints"]] == ["Ended", "Now", "Next"]
    conn.close()


def test_task_bodies_naming_runs_jobs_calls_and_workflows(env):  # noqa: F811
    """A task's body naming a run, a call, a workflow, a workflow run, a job or a machine: Rust resolves each as a
    post's words do (MB-1064), present or missing, open or done, rather than handing the list to Python."""
    c, james, scene = env["client"], env["james"], env["scene"]
    setup(env)
    conn = db.connect(env["data"] / "board.db")
    try:
        with db.transaction(conn):
            ch = conn.execute("SELECT id FROM channels WHERE kind = 'channel' AND workspace_id = 1 ORDER BY id").fetchone()[0]
            scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
            runs = [conn.execute("INSERT INTO agent_runs (member_id, channel_id, status, started_at) VALUES (?, ?, ?, 1) "
                                 "RETURNING id", (scene_id, ch, st)).fetchone()[0] for st in ("running", "done")]
            flow = conn.execute("INSERT INTO workflows (workspace_id, name, text, enabled, revision, created_at, "
                                "updated_at) VALUES (1, 'ci', 'name = \"CI\"', 0, 1, 1, 1) RETURNING id").fetchone()[0]
            flowruns = [conn.execute("INSERT INTO workflow_runs (workflow_id, revision, event, state, started_at, "
                                     "updated_at) VALUES (?, 1, '{}', ?, 1, 1) RETURNING id", (flow, st)).fetchone()[0]
                        for st in ("running", "failed")]
            james_id = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
            mc = conn.execute("INSERT INTO machines (name, created_at) VALUES ('studio', 0) ON CONFLICT (name) DO "
                              "UPDATE SET name = excluded.name RETURNING id").fetchone()[0]
            term = conn.execute("INSERT INTO terminals (workspace_id, member_id, machine_id, kind, folder, opened_at) "
                                "VALUES (1, ?, ?, 'shell', '~/web', 1) RETURNING id", (james_id, mc)).fetchone()[0]
    finally:
        conn.close()
    body = (f"run_{runs[0]} run_{runs[1]} run_99 call_99 flow_{flow} flow_99 "
            + " ".join(f"flowrun_{r}" for r in flowruns) + f" flowrun_99 job_99 pointman://machine/nope term_{term}")
    got = c.post(f"{BASE}/tasks", json={"project": {"name": "MB"}, "task": {"work": {"title": "Refs", "body": body}}},
                 headers=james)
    assert got.status_code == 201, got.text
    for who in (scene, james):     # a terminal: its owner's, no one else's
        tasks = same(c, who, "tasks", query="Refs")["tasks"]
    refs = {r["written"]: r["state"] for t in tasks for r in t["work"].get("bodyRefs", [])}
    assert refs[f"run_{runs[0]}"] == "STATE_OPEN" and refs[f"run_{runs[1]}"] == "STATE_DONE", refs
    assert refs[f"flowrun_{flowruns[1]}"] == "STATE_DONE" and "flowrun_99" not in refs, refs
    labels = {r["written"]: r.get("label") for t in tasks for r in t["work"].get("bodyRefs", [])}
    assert refs[f"term_{term}"] == "STATE_OPEN" and labels[f"term_{term}"] == "~/web on studio", refs
    # no card for these, only refkinds' words; a file with no trigger node doesn't parse: its row's name
    assert labels[f"run_{runs[0]}"] == "@scene's run" and labels[f"flowrun_{flowruns[0]}"] == f"ci · run {flowruns[0]}"
    assert labels.get("run_99") is None and not any("object" in r for t in tasks for r in t["work"].get("bodyRefs", [])
                                                if r["written"].startswith(("run_", "flow")))
