"""A look moves a quiet agent's place past what can't wake it any more (waking.settled, waking.catch_up). An agent with
nothing new kept the place of its last wake for good, and every look read every post since the oldest such place
(MB-1125: from post 0, 100k posts, up to 1 s a look)."""

import time

from messageboard.server import board, db, waking
from tests.test_core_wakes import core, general, node  # noqa: F401  (core is a fixture)
from tests.test_wake_events import said, warm, woken


def place(conn, handle) -> int:
    return conn.execute("SELECT w.last_id FROM core_wakes w JOIN members m ON m.id = w.member_id WHERE m.handle = ?",
                        (handle,)).fetchone()[0]


def chatter(conn, ch, n, age) -> list[int]:
    """n posts in `ch` by a member the agent doesn't hear, `age` seconds old."""
    me = board.member_by_handle(conn, "mac")["id"]
    ids = [board.post(conn, ch, me, f"chatter {i}") for i in range(n)]
    conn.execute("UPDATE messages SET created_at = created_at - ? WHERE id = ANY(?)", (age, ids))
    return ids


def look(conn) -> int:
    """One look's reads, then its catch-up, as app.py's core_wakes does them."""
    through = waking.settled(conn)
    after = dict(conn.execute(waking.FROM).fetchall())
    pending = board.pending_wakes(conn, only={"scene"}, after=after)
    return waking.catch_up(conn, [h for h in ["scene"] if not pending.get(h)], through)


def quiet_channel(c, james) -> int:
    made = c.post("/v1/workspaces/ws_1/channels", headers=james, json={"name": "elsewhere"}).json()
    return int(made["channel"]["id"].removeprefix("ch_"))


def test_a_quiet_agents_place_moves_past_settled_posts(core):
    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        conn = db.connect(core["data"] / "board.db")
        try:
            conn.execute("UPDATE core_wakes SET last_id = 0")       # as a quiet agent's was: its first look's place
            old = chatter(conn, quiet_channel(c, james), waking.CATCH_UP_BEHIND + 50, age=120)
            fresh = chatter(conn, quiet_channel(c, james), 3, age=0)
            look(conn)
            assert place(conn, "scene") == old[-1]       # past every settled post, not the last minute's
            assert place(conn, "scene") < fresh[0]
            assert look(conn) == 0                       # nothing more: no write a look
        finally:
            conn.close()
        t = time.monotonic()
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "@scene after the catch-up"})
        assert "after the catch-up" in said(woken(core, ws)) and time.monotonic() - t < 2


def test_an_agent_with_posts_waiting_keeps_its_place(core):
    """A post that's for it, older than a minute (held by the loop guard, a call, a move): its place stays before it."""
    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    conn = db.connect(core["data"] / "board.db")
    try:
        conn.execute("INSERT INTO core_wakes (member_id, last_id) SELECT id, 0 FROM members WHERE handle = 'scene' "
                     "ON CONFLICT (member_id) DO UPDATE SET last_id = 0")
        mention = board.post(conn, ch, board.member_by_handle(conn, "james")["id"], "@scene the waiting one")
        conn.execute("UPDATE messages SET created_at = created_at - 600 WHERE id = ?", (mention,))
        chatter(conn, quiet_channel(c, james), waking.CATCH_UP_BEHIND + 50, age=120)
        assert look(conn) == 0
        assert place(conn, "scene") < mention
    finally:
        conn.close()


def test_posts_given_back_keep_the_agents_place(core):
    """A refused wake gave posts back (give_back): run_ended puts its place before them, so it stays."""
    c, james = core["c"], core["james"]
    conn = db.connect(core["data"] / "board.db")
    try:
        conn.execute("INSERT INTO core_wakes (member_id, last_id, given_back) SELECT id, 5, 3 FROM members "
                     "WHERE handle = 'scene' ON CONFLICT (member_id) DO UPDATE SET last_id = 5, given_back = 3")
        chatter(conn, quiet_channel(c, james), waking.CATCH_UP_BEHIND + 50, age=120)
        through = waking.settled(conn)
        assert waking.catch_up(conn, ["scene"], through) == 0 and place(conn, "scene") == 5
    finally:
        conn.close()


def test_a_post_its_router_may_still_answer_isnt_passed():
    """settled() is a minute back: past routing.LIMIT, the wait for a post's router."""
    from messageboard.server import routing

    assert waking.SETTLED_AFTER > routing.LIMIT * 3
