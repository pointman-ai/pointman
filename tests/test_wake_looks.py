"""Core's wake look (app.py core_wakes) looks again at once for what can wake an agent (a post, a mention, a DM's
members, a router's answer, the job list) and at most every OTHER_EVERY for any other commit (MB-1125: it looked
after every commit, back to back, and was most of Postgres's CPU). Each thing that wakes an agent today wakes it
within a look's time, never after the next post or the 30 s clock."""

import threading
import time

from messageboard.server import app as core_app
from messageboard.server import board, db, thread_status
from tests.test_core_wakes import core, general, node, thread  # noqa: F401  (core is a fixture)
from tests.test_wake_events import online, said, warm, woken, done

SOON = 1.5      # a look at once: the change feed's burst window, the look itself, a test machine's slack


def at_once(core, ws, started: float, within: float = SOON) -> dict:
    wake = woken(core, ws)
    took = time.monotonic() - started
    assert took < within, f"woken after {took:.2f} s"
    return wake


def test_a_mention_wakes_at_once(core):
    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        t = time.monotonic()
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "@scene relight the loft"})
        assert "relight the loft" in said(at_once(core, ws, t))


def test_a_dm_wakes_at_once(core):
    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        dm = c.post("/api/dms", headers=james, json={"handle": "scene"}).json()["id"]
        t = time.monotonic()
        c.post(f"/api/channels/{dm}/messages", headers=james, json={"body": "a word in private"})
        assert "a word in private" in said(at_once(core, ws, t))


def test_a_reply_to_its_post_wakes_at_once(core):
    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        conn = db.connect(core["data"] / "board.db")
        try:
            mine = board.post(conn, ch, board.member_by_handle(conn, "scene")["id"], "the loft is lit")
        finally:
            conn.close()
        time.sleep(0.3)
        t = time.monotonic()
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warmer, please", "in_thread": mine})
        assert "warmer, please" in said(at_once(core, ws, t))


def test_an_expect_reminder_wakes_at_once(core):
    """The `expect` timer's reminder is @board's post in its DM with the agent (thread_status.remind): a post."""
    from tests.test_thread_status import age

    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        conn = db.connect(core["data"] / "board.db")
        try:
            mid = board.post(conn, ch, board.member_by_handle(conn, "scene")["id"], "On it, about 1h.")
            thread_status.promise(conn, mid, expect="1h", waiting_on=None)
            age(conn, mid, 75 * 60)
            t = time.monotonic()
            assert thread_status.remind(conn), "no reminder made"
        finally:
            conn.close()
        assert "within 1h" in said(at_once(core, ws, t))


def test_a_jobs_result_wakes_at_once(core):
    """A job an agent asked for ends: its result is posted for the agent (`job`), and that's a post."""
    from tests.test_board import call
    from tests.test_server import publish, upload
    from tests.test_wake_events import job_id

    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    ch = general(c, james)
    online(c, mac)
    with node(c, mac) as ws:
        warm(c, james, ch)
        text, err = call(c, scene, "create_job", kind="blender.render",
                         params={"extension": {"file": "pointman://asset/5"}}, channel=f"ch_{ch}")
        assert not err, text
        rid = job_id(text)
        assert c.post("/api/requests/claim", json={"kinds": ["blender.render"], "machine": "studio"},
                      headers=mac).json()["id"] == rid
        sha = upload(c, mac, b"the loft, rendered")
        t = time.monotonic()
        publish(c, mac, "blender/loft/loft.mp4", [{"role": "video", "sha256": sha, "name": "loft.mp4"}],
                kind="video", post={"request_id": rid}, by="scene", caption="Rendered 10 frames")
        assert f"job {rid} (blender.render) done" in said(at_once(core, ws, t))


def test_a_node_coming_back_wakes_its_agent_for_what_waited(core):
    """No node took its wakes while the post came: once one is back on the stream, the post wakes it. A node's
    hello isn't a post, so it's a look within OTHER_EVERY (and its heartbeat's commit)."""
    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
    c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "@scene while you were away"})
    time.sleep(0.5)
    with node(c, mac) as ws:
        t = time.monotonic()
        online(c, mac)
        wake = at_once(core, ws, t, within=core_app.OTHER_EVERY + SOON)
        assert "while you were away" in said(wake)


def test_a_needs_names_only_people_so_an_agent_is_woken_by_its_mention(core):
    """`needs` asks people: it refuses an agent, and isn't a wake reason (board.inbox). The post's @mention wakes the
    agent, at once."""
    from tests.test_board import call

    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        text, err = call(c, james, "create_post", channel=f"ch_{ch}", blocks=["@scene approve the loft"],
                         needs=["scene"])
        assert err and "needs is people" in text
        t = time.monotonic()
        text, err = call(c, james, "create_post", channel=f"ch_{ch}", blocks=["@scene approve the loft"])
        assert not err, text
        assert "approve the loft" in said(at_once(core, ws, t))


def test_other_commits_look_at_most_every_other_every(core):
    """A stream of commits that aren't posts (heartbeats here; runs' events, offers on the server) made a look each,
    back to back. Now at most one per OTHER_EVERY, and a post still looks at once."""
    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    ctx = c.app.state.ctx
    stop = threading.Event()

    def writes():
        conn = db.connect(core["data"] / "board.db")
        try:
            while not stop.is_set():
                with db.transaction(conn):
                    conn.execute("UPDATE members SET session_seen = ? WHERE handle = 'mac'", (time.time(),))
                time.sleep(0.02)
        finally:
            conn.close()

    with node(c, mac) as ws:
        warm(c, james, ch)
        writer = threading.Thread(target=writes, daemon=True)
        writer.start()
        try:
            time.sleep(0.5)
            before, t0 = ctx.wake_looks, time.monotonic()
            time.sleep(6)
            looks, spent = ctx.wake_looks - before, time.monotonic() - t0
            t = time.monotonic()
            c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "@scene in the middle of it"})
            assert "in the middle of it" in said(at_once(core, ws, t))
        finally:
            stop.set()
            writer.join()
    print(f"looks in {spent:.1f} s of other commits: {looks}")
    assert looks <= spent / core_app.OTHER_EVERY + 2, looks
