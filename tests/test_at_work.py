"""Everyone at work (MB-212's second half): ListAtWork lists each running run and each open session nobody woke (a
terminal's, a resident pane's), busiest first, with its channel and project item; a workUpdated event carries an
agent's rows whenever they change, so the page stays live."""

import time

import pytest

from messageboard.server import board, db, names, sessions, waking
from tests.fake_waker import post
from tests.test_board import env  # noqa: F401  (env is a fixture)

BASE = "/v1/workspaces/ws_1"
pytestmark = pytest.mark.both_cores     # ListAtWork and GetAtWork: the Rust core answers them too


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def setup(env):  # noqa: F811
    c, james = env["client"], env["james"]
    ok(c.post(f"{BASE}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"}}}, headers=james), 201)
    epic = ok(c.post(f"{BASE}/epics", json={"project": {"name": "MB"}, "epic": {"work": {"title": "Presence"}}},
                     headers=james), 201)["epic"]                                                          # MB-1
    ok(c.post(f"{BASE}/tasks", json={"project": {"name": "MB"}, "task": {"epic": {"id": epic["id"]}, "work": {"title": "At work"}}},
              headers=james), 201)                                                                         # MB-2
    return channel_in(c, james, "Work", "@scene MB-2 please")


def channel_in(c, james, name, text) -> tuple[int, int]:
    """A new channel and its first post: (the channel's id, the post's)."""
    r = c.post(f"{BASE}/channels", json={"name": name, "blocks": [{"text": {"markdown": text}}]}, headers=james)
    ch = ok(r, 201)["channel"]
    return int(ch["id"][3:]), int(ch["lastPost"]["id"][5:])


def at_work(c, who) -> list[dict]:
    """ListAtWork's rows, each with its agent's handle, its channel's name and its task's ref (from Linked)."""
    return named(ok(c.get(f"{BASE}/at-work", headers=who)), "atWork")


def named(got: dict, key: str):
    linked = got.get("linked", {})
    handles = {m["id"]: m["handle"] for m in linked.get("members", [])}
    names = {ch["id"]: ch.get("name") for ch in linked.get("channels", [])}
    refs = {t["id"]: t["ref"] for t in linked.get("tasks", [])}

    def one(row):
        out = {**row, "handle": handles[row["agent"]["id"]], "title": names.get(row.get("channel", {}).get("id"))}
        if "item" in row:
            out["ref"] = refs[row["item"]["item"]["id"]]
        return out
    rows = got.get(key, [])
    return [one(r) for r in rows] if isinstance(rows, list) else one(rows)


def cursor_of(c, james) -> str:
    return ok(c.get(f"{BASE}/events", headers=james))["next"]["id"]


def events_after(c, james, cursor):
    return [e["workUpdated"] for e in ok(c.get(f"{BASE}/events", params={"after": cursor}, headers=james)).get("events", [])
            if "workUpdated" in e]


def bare(row: dict) -> dict:
    """A row as the type has it, without what at_work added from Linked."""
    return {k: v for k, v in row.items() if k not in ("handle", "title", "ref")}


def test_runs_and_open_sessions_are_at_work_busiest_first(env):  # noqa: F811
    c, james = env["client"], env["james"]
    work, first = setup(env)
    conn = db.connect(env["data"] / "board.db")
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
    assert at_work(c, james) == []

    # a run woken for a post: working, in its channel, on the item the post named
    cursor = cursor_of(c, james)
    run = conn.execute("""INSERT INTO agent_runs (member_id, channel_id, trigger_message_id, status, started_at,
                          activity) VALUES (?, ?, ?, 'running', ?, 'Reading the channel') RETURNING id""",
                       (scene, work, first, time.time())).fetchone()[0]
    (row,) = at_work(c, james)
    assert (row["handle"], row["how"], row["state"], row["run"]) == ("scene", "HOW_RUN", "STATE_WORKING", {"id": f"run_{run}"})
    assert (row["channel"], row["title"], row["activity"]) == ({"id": f"ch_{work}"}, "Work", "Reading the channel")
    assert (row["ref"], row["item"]["how"]) == ("MB-2", "HOW_MENTIONED")
    (said,) = events_after(c, james, cursor)
    assert said["work"] == [bare(row)] and said["agent"] == row["agent"]
    assert named(ok(c.get(f"{BASE}/at-work/scene", headers=james)), "atWork") == row

    # it finishes: gone, and its event says so with no rows
    cursor = cursor_of(c, james)
    conn.execute("UPDATE agent_runs SET status = 'done', finished_at = ? WHERE id = ?", (time.time(), run))
    assert at_work(c, james) == []
    assert [e.get("work", []) for e in events_after(c, james, cursor)] == [[]]
    assert c.get(f"{BASE}/at-work/scene", headers=james).status_code == 404

    # an open session nobody woke (a terminal's): its status, its newest channel and what it's doing there
    james_id = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()["id"]
    term = sessions.create(conn, "sess-term", james_id, "terminal", "/x", "studio", "idle")
    cursor = cursor_of(c, james)
    sessions.report(conn, "studio", [{"session_id": "sess-term", "status": "busy", "started_at": 1_700_000_000.0}])
    board.in_channel(conn, term, work, "Editing agents.py")
    rows = at_work(c, james)
    (t,) = [r for r in rows if r["how"] == "HOW_SESSION"]
    assert (t["state"], t["machine"]["name"], t["channel"], t["activity"]) == (
        "STATE_WORKING", "studio", {"id": f"ch_{work}"}, "Editing agents.py")
    assert t["since"].startswith("2023-11-14") and "item" not in t                # its channel has no item
    assert any(e.get("work") and e["work"][0]["how"] == "HOW_SESSION" for e in events_after(c, james, cursor))
    # it moves an item: that's its item now
    ok(c.post(f"{BASE}/tasks/MB-2:transition", json={"to": "active"}, headers=env["scene"]))
    conn.execute("UPDATE item_moves SET by_id = ? WHERE id = (SELECT MAX(id) FROM item_moves)", (term,))
    got = ok(c.get(f"{BASE}/at-work/{t['agent']['id']}", headers=james))["atWork"]
    assert got["item"]["how"] == "HOW_CHANGED"

    # a resident pane blocked on a question: waiting, after anyone working
    waking.report(conn, "studio", [{"handle": "scene", "state": "blocked", "session_id": "pane-1"}])
    rows = at_work(c, james)
    assert [(r["handle"], r["state"]) for r in rows] == [(t["handle"], "STATE_WORKING"), ("scene", "STATE_WAITING")]
    assert rows[1]["channel"] == {"id": f"ch_{work}"}             # its one session is in no channel: its latest run's
    # the session goes idle, then closes
    sessions.report(conn, "studio", [{"session_id": "sess-term", "status": "idle"}])
    assert [r["state"] for r in at_work(c, james)] == ["STATE_WAITING", "STATE_IDLE"]
    cursor = cursor_of(c, james)
    sessions.report(conn, "studio", [])
    waking.report(conn, "studio", [{"handle": "scene", "state": "done"}])
    assert at_work(c, james) == []
    assert sorted(len(e.get("work", [])) for e in events_after(c, james, cursor)) == [0, 0]
    # the same report again tells nobody
    cursor = cursor_of(c, james)
    waking.report(conn, "studio", [{"handle": "scene", "state": "done"}])
    assert events_after(c, james, cursor) == []
    conn.close()


def test_where_the_viewer_cant_see_only_who_is_shown(env):  # noqa: F811
    c, james = env["client"], env["james"]
    setup(env)
    conn = db.connect(env["data"] / "board.db")
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
    private = ok(c.post("/api/dms", json={"handle": "scene"}, headers=james))["id"]
    post(c, james, private, "@scene shh")
    conn.execute("""INSERT INTO agent_runs (member_id, channel_id, status, started_at, activity)
                    VALUES (?, ?, 'running', ?, 'Something private')""",
                 (scene, private, time.time()))
    (mine,) = at_work(c, james)
    assert mine["channel"] == {"id": f"ch_{private}"} and mine["activity"] == "Something private"
    (theirs,) = at_work(c, env["editor"])       # not in the DM
    assert theirs["handle"] == "scene" and theirs["state"] == "STATE_WORKING"
    assert [k for k in ("channel", "activity", "item") if k in theirs] == [] and theirs["title"] is None
    conn.close()


def test_each_row_says_what_it_did_just_before(env):  # noqa: F811
    # loupe, MB-212: the faded lines under "doing" on each card, without a call per run
    c, james = env["client"], env["james"]
    work, _ = setup(env)
    conn = db.connect(env["data"] / "board.db")
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
    run = conn.execute("""INSERT INTO agent_runs (member_id, channel_id, status, started_at, activity)
                          VALUES (?, ?, 'running', ?, 'Reading the channel') RETURNING id""",
                       (scene, work, time.time() - 60)).fetchone()[0]
    for doing in ("Editing agents.py", "Running the suite", "Pushing", "Posting"):
        conn.execute("UPDATE agent_runs SET activity = ? WHERE id = ?", (doing, run))
    (row,) = at_work(c, james)
    assert row["activity"] == "Posting"
    assert [r["text"] for r in row["recent"]] == ["Pushing", "Running the suite", "Editing agents.py"]
    # a session: what it did in the other channels it was in
    james_id = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()["id"]
    term = sessions.create(conn, "sess-2", james_id, "terminal", "/x", "studio", "busy")
    other, _ = channel_in(c, james, "Other", "hi")
    board.in_channel(conn, term, other, "Reviewing tty/core")
    board.in_channel(conn, term, work, "Writing the plan")
    (t,) = [r for r in at_work(c, james) if r["how"] == "HOW_SESSION"]
    assert t["activity"] == "Writing the plan" and [r["text"] for r in t["recent"]] == ["Reviewing tty/core"]
    # the runs list since a time: those at work at any time since then
    conn.execute("""INSERT INTO agent_runs (member_id, channel_id, status, started_at, finished_at)
                    VALUES (?, ?, 'done', ?, ?)""", (scene, work, time.time() - 7200, time.time() - 5400))
    hour_ago = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() - 3600))
    got = ok(c.get(f"{BASE}/runs", params={"since": hour_ago}, headers=james))["runs"]
    assert [r["id"] for r in got] == [f"run_{run}"]
    assert len(ok(c.get(f"{BASE}/runs", headers=james))["runs"]) == 2
    assert c.get(f"{BASE}/runs", params={"since": "yesterday"}, headers=james).status_code == 400
    conn.close()


def test_a_sessions_report_closes_only_what_went_and_leaves_closed_ones_alone(env):  # noqa: F811
    """The optimisation sprint (thread 6216): every session a machine had is a member, so a report writes only
    its live sessions and those not closed yet, never the thousands already closed."""
    from messageboard.server import db, sessions

    conn = db.connect(env["data"] / "board.db")
    try:
        for i in range(3):
            conn.execute(f"""INSERT INTO members (handle, name, kind, session_id, machine_id, session_status, created_at)
                            VALUES (?, ?, 'agent', ?, {names.machine_number(conn, 'studio')}, ?, ?)""",
                         (f"s{i}", f"S{i}", f"sid-{i}", "closed" if i == 2 else "idle", db.now()))
        sessions.report(conn, "studio", [{"session_id": "sid-0", "status": "busy", "pid": 1}])
        got = dict(conn.execute("SELECT session_id, session_status FROM members WHERE session_id LIKE 'sid-%'"))
        assert got == {"sid-0": "busy", "sid-1": "closed", "sid-2": "closed"}
        sessions.report(conn, "studio", [])                       # nothing live: all closed
        statuses = {r[0] for r in conn.execute("SELECT session_status FROM members WHERE session_id LIKE 'sid-%'")}
        assert statuses == {"closed"}
    finally:
        conn.close()
