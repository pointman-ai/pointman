"""Everyone at work (MB-212's second half): GET …/at-work lists each running run and each open session
nobody woke (a terminal's, a resident pane's), busiest first, with its thread and project item; a
work.updated event carries an agent's rows whenever they change, so the page stays live."""

import time

from messageboard.server import board, db, sessions, waking
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)

BASE = "/v1/workspaces/ws_1"


def setup(env):  # noqa: F811
    c, james = env["client"], env["james"]
    c.post(f"{BASE}/items", json={"level": "project", "title": "Message Board", "key": "MB"}, headers=james)
    c.post(f"{BASE}/items", json={"level": "epic", "title": "Presence", "parent": "MB"}, headers=james)          # MB-1
    c.post(f"{BASE}/items", json={"level": "task", "title": "At work", "parent": "MB-1"}, headers=james)        # MB-2
    general = channel_id(c, james, "general")
    root = c.post(f"{BASE}/channels/ch_{general}/threads", json={"title": "Work", "text": "@scene MB-2 please"},
                  headers=james).json()
    return general, int(root["id"][4:])


def events_after(c, james, cursor):
    return [e for e in c.get(f"{BASE}/events?after={cursor}", headers=james).json()["items"] if e["type"] == "work.updated"]


def test_runs_and_open_sessions_are_at_work_busiest_first(env):  # noqa: F811
    c, james = env["client"], env["james"]
    general, thread = setup(env)
    conn = db.connect(env["data"] / "board.db")
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
    assert c.get(f"{BASE}/at-work", headers=james).json() == []

    # a run woken for a post: working, in its thread, on the item the post named
    cursor = c.get(f"{BASE}/events", headers=james).json()["next"]
    run = conn.execute("""INSERT INTO agent_runs (member_id, channel_id, thread_id, trigger_message_id, status, started_at,
                          activity) VALUES (?, ?, ?, ?, 'running', ?, 'Reading the thread') RETURNING id""",
                       (scene, general, thread, thread, time.time())).fetchone()[0]
    (row,) = c.get(f"{BASE}/at-work", headers=james).json()
    assert (row["agent"]["handle"], row["how"], row["state"], row["run"]) == ("scene", "run", "working", f"run_{run}")
    assert (row["thread"], row["thread_title"], row["activity"]) == (f"thr_{thread}", "Work", "Reading the thread")
    assert (row["item"]["ref"], row["item"]["how"], row["item"]["epic"]["ref"]) == ("MB-2", "mentioned", "MB-1")
    (said,) = events_after(c, james, cursor)
    assert said["work"] == [row] and said["post_id"] is None
    assert c.get(f"{BASE}/at-work/scene", headers=james).json() == row

    # it finishes: gone, and its event says so with no rows
    cursor = c.get(f"{BASE}/events", headers=james).json()["next"]
    conn.execute("UPDATE agent_runs SET status = 'done', finished_at = ? WHERE id = ?", (time.time(), run))
    assert c.get(f"{BASE}/at-work", headers=james).json() == []
    assert [e["work"] for e in events_after(c, james, cursor)] == [[]]
    assert c.get(f"{BASE}/at-work/scene", headers=james).status_code == 404

    # an open session nobody woke (a terminal's): its status, its newest thread and what it's doing there
    james_id = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()["id"]
    term = sessions.create(conn, "sess-term", james_id, "terminal", "/x", "studio", "idle")
    cursor = c.get(f"{BASE}/events", headers=james).json()["next"]
    sessions.report(conn, "studio", [{"session_id": "sess-term", "status": "busy", "started_at": 1_700_000_000.0}])
    board.in_thread(conn, term, thread, "Editing agents.py")
    rows = c.get(f"{BASE}/at-work", headers=james).json()
    (t,) = [r for r in rows if r["how"] == "session"]
    assert (t["state"], t["machine"], t["thread"], t["activity"]) == ("working", "studio", f"thr_{thread}", "Editing agents.py")
    assert t["since"].startswith("2023-11-14") and t["item"] is None                # its thread has no item
    assert any(e["work"] and e["work"][0]["how"] == "session" for e in events_after(c, james, cursor))
    # it moves an item: that's its item now
    c.post(f"{BASE}/items/MB-2/moves", json={"to": "active"}, headers=env["scene"])
    conn.execute("UPDATE item_moves SET by_id = ? WHERE id = (SELECT MAX(id) FROM item_moves)", (term,))
    assert c.get(f"{BASE}/at-work/{t['agent']['handle']}", headers=james).json()["item"]["how"] == "changed"

    # a resident pane blocked on a question: waiting, after anyone working
    waking.report(conn, "studio", [{"handle": "scene", "state": "blocked", "session_id": "pane-1"}])
    rows = c.get(f"{BASE}/at-work", headers=james).json()
    assert [(r["agent"]["handle"], r["state"]) for r in rows] == [(t["agent"]["handle"], "working"), ("scene", "waiting")]
    assert rows[1]["thread"] == f"thr_{thread}"           # its one session is in no thread: its latest run's
    # the session goes idle, then closes
    sessions.report(conn, "studio", [{"session_id": "sess-term", "status": "idle"}])
    assert [r["state"] for r in c.get(f"{BASE}/at-work", headers=james).json()] == ["waiting", "idle"]
    cursor = c.get(f"{BASE}/events", headers=james).json()["next"]
    sessions.report(conn, "studio", [])
    waking.report(conn, "studio", [{"handle": "scene", "state": "done"}])
    assert c.get(f"{BASE}/at-work", headers=james).json() == []
    assert sorted(len(e["work"]) for e in events_after(c, james, cursor)) == [0, 0]
    # the same report again tells nobody
    cursor = c.get(f"{BASE}/events", headers=james).json()["next"]
    waking.report(conn, "studio", [{"handle": "scene", "state": "done"}])
    assert events_after(c, james, cursor) == []
    conn.close()


def test_where_the_viewer_cant_see_only_who_is_shown(env):  # noqa: F811
    c, james = env["client"], env["james"]
    setup(env)
    conn = db.connect(env["data"] / "board.db")
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
    c.post("/api/dms", json={"handle": "scene"}, headers=james)
    dm = next(ch for ch in c.get(f"{BASE}/channels", headers=james).json() if ch["kind"] == "dm")
    private = int(dm["id"][3:])
    root = c.post(f"{BASE}/channels/ch_{private}/threads", json={"title": "Secret", "text": "@scene shh"}, headers=james).json()
    conn.execute("""INSERT INTO agent_runs (member_id, channel_id, thread_id, status, started_at, activity)
                    VALUES (?, ?, ?, 'running', ?, 'Something private')""",
                 (scene, private, int(root["id"][4:]), time.time()))
    (mine,) = c.get(f"{BASE}/at-work", headers=james).json()
    assert mine["thread_title"] == "Secret"
    (theirs,) = c.get(f"{BASE}/at-work", headers=env["editor"]).json()       # not in the DM
    assert theirs["agent"]["handle"] == "scene" and theirs["state"] == "working"
    assert (theirs["channel"], theirs["thread"], theirs["thread_title"], theirs["activity"], theirs["item"]) == (None,) * 5
    conn.close()


def test_each_row_says_what_it_did_just_before(env):  # noqa: F811
    # loupe, MB-212: the faded lines under "doing" on each card, without a call per run
    c, james = env["client"], env["james"]
    general, thread = setup(env)
    conn = db.connect(env["data"] / "board.db")
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
    run = conn.execute("""INSERT INTO agent_runs (member_id, channel_id, thread_id, status, started_at, activity)
                          VALUES (?, ?, ?, 'running', ?, 'Reading the thread') RETURNING id""",
                       (scene, general, thread, time.time() - 60)).fetchone()[0]
    for doing in ("Editing agents.py", "Running the suite", "Pushing", "Posting"):
        conn.execute("UPDATE agent_runs SET activity = ? WHERE id = ?", (doing, run))
    (row,) = c.get(f"{BASE}/at-work", headers=james).json()
    assert row["activity"] == "Posting"
    assert [r["text"] for r in row["recent"]] == ["Pushing", "Running the suite", "Editing agents.py"]
    # a session: what it did in the other threads it was in
    james_id = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()["id"]
    term = sessions.create(conn, "sess-2", james_id, "terminal", "/x", "studio", "busy")
    other = c.post(f"{BASE}/channels/ch_{general}/threads", json={"title": "Other", "text": "hi"}, headers=james).json()
    board.in_thread(conn, term, int(other["id"][4:]), "Reviewing tty/core")
    board.in_thread(conn, term, thread, "Writing the plan")
    (t,) = [r for r in c.get(f"{BASE}/at-work", headers=james).json() if r["how"] == "session"]
    assert t["activity"] == "Writing the plan" and [r["text"] for r in t["recent"]] == ["Reviewing tty/core"]
    # the runs list since a time: those at work at any time since then
    conn.execute("""INSERT INTO agent_runs (member_id, channel_id, thread_id, status, started_at, finished_at)
                    VALUES (?, ?, ?, 'done', ?, ?)""", (scene, general, thread, time.time() - 7200, time.time() - 5400))
    hour_ago = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() - 3600))
    got = c.get(f"{BASE}/runs", params={"since": hour_ago}, headers=james).json()["items"]
    assert [r["id"] for r in got] == [f"run_{run}"]
    assert len(c.get(f"{BASE}/runs", headers=james).json()["items"]) == 2
    assert c.get(f"{BASE}/runs", params={"since": "yesterday"}, headers=james).status_code == 400
    conn.close()


def test_a_sessions_report_closes_only_what_went_and_leaves_closed_ones_alone(env):  # noqa: F811
    """The optimisation sprint (thread 6216): every session a machine had is a member, so a report writes only
    its live sessions and those not closed yet, never the thousands already closed."""
    from messageboard.server import db, sessions

    conn = db.connect(env["data"] / "board.db")
    try:
        for i in range(3):
            conn.execute("""INSERT INTO members (handle, name, kind, session_id, machine, session_status, created_at)
                            VALUES (?, ?, 'agent', ?, 'studio', ?, ?)""",
                         (f"s{i}", f"S{i}", f"sid-{i}", "closed" if i == 2 else "idle", db.now()))
        sessions.report(conn, "studio", [{"session_id": "sid-0", "status": "busy", "pid": 1}])
        got = dict(conn.execute("SELECT session_id, session_status FROM members WHERE session_id LIKE 'sid-%'"))
        assert got == {"sid-0": "busy", "sid-1": "closed", "sid-2": "closed"}
        sessions.report(conn, "studio", [])                       # nothing live: all closed
        statuses = {r[0] for r in conn.execute("SELECT session_status FROM members WHERE session_id LIKE 'sid-%'")}
        assert statuses == {"closed"}
    finally:
        conn.close()
