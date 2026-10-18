"""The board as a Claude Code channel: a session's messages pushed into it live (`pointman channel`, the Rust
CLI's, long polls GET /v1/node/channel/next for them)."""

import threading
import time

from messageboard.server import db
from tests.fake_waker import general, world  # noqa: F401 - a fixture
from tests.test_server import make_token


def poll(http, token, after=None, **params):
    params = {"session_id": "S1", "name": "message-board-56", "wait": 0, "proto": 2, **params}
    if after is not None:
        params["after"] = after
    return http.get("/api/channel/next", params=params, headers=token)


def test_a_sessions_channel_gets_its_messages_live(world):
    http, james, tmp = world["http"], world["james"], world["tmp"]
    folder = tmp / "message-board"
    folder.mkdir()
    claude = make_token(tmp / "server", "claude", "member", "agent")    # agents are MCP-only, but not here
    first = poll(http, claude, cwd=str(folder)).json()
    assert first["handle"] == "message-board-56" and first["items"] == []
    ch = general(http, james)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 status?"}, headers=james).json()
    got = poll(http, claude, first["cursor"]).json()
    assert [i["id"] for i in got["items"]] == [msg["id"]] and got["items"][0]["why"] == "mention"
    assert got["cursor"] == msg["id"]
    # only offered: still in its inbox, no 👀, until the channel says Claude Code read it
    conn = db.connect(tmp / "server" / "board.db")

    def me():
        return conn.execute("SELECT id, inbox_cursor FROM members WHERE handle = 'message-board-56'").fetchone()

    def eyes(mid):
        return conn.execute("SELECT 1 FROM reactions WHERE message_id = ? AND member_id = ? AND emoji = '👀'",
                            (mid, me()["id"])).fetchone() is not None

    assert me()["inbox_cursor"] == first["cursor"] and not eyes(msg["id"])
    # a retried poll gets the same messages again
    assert [i["id"] for i in poll(http, claude, first["cursor"]).json()["items"]] == [msg["id"]]
    assert me()["inbox_cursor"] == first["cursor"]
    # Claude Code queued it (its transcript says so): still in its inbox, in the channel's hand
    more = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 and the doors?"},
                     headers=james).json()
    got = poll(http, claude, got["cursor"], got=str(msg["id"])).json()
    assert [i["id"] for i in got["items"]] == [more["id"]]
    assert me()["inbox_cursor"] == first["cursor"] and not eyes(msg["id"])
    # and read it: taken from its inbox, with 👀 so James sees it arrived
    got = poll(http, claude, got["cursor"], read=str(msg["id"])).json()
    assert me()["inbox_cursor"] == msg["id"] and eyes(msg["id"]) and not eyes(more["id"])
    poll(http, claude, got["cursor"], read=str(more["id"]))
    # thanks, and another agent's post in its thread, don't reach it (as they don't wake agents)
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    conn.execute("INSERT INTO messages (channel_id, author_id, body, kind, thread_id, created_at) "
                 "VALUES (?, ?, 'FYI the cut uses this shot.', 'message', ?, ?)", (ch, scene, msg["id"], time.time()))
    conn.execute("INSERT INTO messages (channel_id, author_id, body, kind, thread_id, created_at) "
                 "VALUES (?, ?, 'On it.', 'message', ?, ?)", (ch, me()["id"], msg["id"], time.time()))
    http.post(f"/api/channels/{ch}/messages", json={"body": "thanks!", "thread_id": msg["id"]}, headers=james)
    quiet = poll(http, claude, got["cursor"]).json()
    assert quiet["items"] == [] and quiet["cursor"] > got["cursor"]
    # a person's post in its thread does (`thread`: a reply link to its post would be a `reply`, replies.md)
    reply = http.post(f"/api/channels/{ch}/messages", json={"body": "and the lights?", "thread_id": msg["id"]},
                      headers=james).json()
    items = poll(http, claude, quiet["cursor"]).json()["items"]
    assert [(i["id"], i["why"]) for i in items] == [(reply["id"], "thread")]
    assert "On it." in [m["body"] for m in items[0]["context"]]
    # someone else's token can't take this session's messages
    assert poll(http, james).status_code == 403
    # once the channel closes, it's woken for its posts again (waking.tick skips it only while it's attached)
    assert http.delete("/api/channel/S1", headers=claude).status_code == 200
    assert conn.execute("SELECT channel_until FROM members WHERE id = ?", (me()["id"],)).fetchone()[0] is None


def test_a_post_the_channel_never_confirms_goes_back(world):
    """A post handed to the channel stays the session's until the channel says Claude Code queued or read it:
    one never queued (the channel died, or Claude Code dropped it: channels off) goes back after OFFER_SECONDS,
    for a channel that starts again or core's waker (#board-eng [7940])."""
    from messageboard.server import board

    http, james, tmp = world["http"], world["james"], world["tmp"]
    claude = make_token(tmp / "server", "claude", "member", "agent")
    cursor = poll(http, claude).json()["cursor"]
    ch = general(http, james)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 status?"}, headers=james).json()
    assert [i["id"] for i in poll(http, claude, cursor).json()["items"]] == [msg["id"]]
    conn = db.connect(tmp / "server" / "board.db")
    mid = conn.execute("SELECT id FROM members WHERE handle = 'message-board-56'").fetchone()[0]
    assert board.channel_offered(conn, mid)[msg["id"]][1:] == (None, None)
    # the channel starts again (a new process: no `after`), still within the time: its first poll starts at
    # the inbox cursor, so the post comes again
    again = poll(http, claude).json()
    assert again["cursor"] == cursor
    assert [i["id"] for i in poll(http, claude, again["cursor"]).json()["items"]] == [msg["id"]]
    # past the time, unconfirmed: it's gone back (no longer in hand), and a late poll can't confirm it
    conn.execute("UPDATE channel_offers SET offered_at = offered_at - ? WHERE member_id = ?",
                 (board.OFFER_SECONDS + 1, mid))
    assert board.channel_offered(conn, mid) == {}
    assert board.channel_note(conn, mid, [msg["id"]], [msg["id"]], []) == []
    assert conn.execute("SELECT inbox_cursor FROM members WHERE id = ?", (mid,)).fetchone()[0] == cursor
    # taken some other way meanwhile (check_inbox, core's waker): a channel from before doesn't hand it over
    board.advance_inbox(conn, mid, msg["id"])
    assert poll(http, claude, cursor).json()["items"] == []
    conn.close()


def test_the_first_poll_starts_where_the_session_has_read_to(world):
    """What was already waiting when the channel started comes through it (it started at the newest post
    before, and a post sent while the session started was never delivered)."""
    http, james, tmp = world["http"], world["james"], world["tmp"]
    claude = make_token(tmp / "server", "claude", "member", "agent")
    ch = general(http, james)
    first = poll(http, claude).json()
    early = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 before you were up"},
                      headers=james).json()
    http.delete("/api/channel/S1", headers=claude)
    # the session starts again: what came while it was away is the first thing it gets
    start = poll(http, claude).json()
    assert start["cursor"] == first["cursor"] < early["id"] and start["items"] == []
    assert [i["id"] for i in poll(http, claude, start["cursor"]).json()["items"]] == [early["id"]]


def test_the_channel_long_polls(world):
    http, james, tmp = world["http"], world["james"], world["tmp"]
    claude = make_token(tmp / "server", "claude", "member", "agent")
    cursor = poll(http, claude).json()["cursor"]
    ch = general(http, james)
    got = {}

    def wait():
        t = time.monotonic()
        got["r"] = poll(http, claude, cursor, wait=15).json()
        got["s"] = time.monotonic() - t

    th = threading.Thread(target=wait)
    th.start()
    time.sleep(0.5)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 quick one"}, headers=james).json()
    th.join(10)
    assert got["s"] < 3 and [i["id"] for i in got["r"]["items"]] == [msg["id"]], got


def test_an_old_channel_is_refused_before_it_attaches(world):
    """A channel without protocol 2 counted a post written into the session as delivered, and lost every one
    Claude Code dropped: it's refused before it attaches, so the session's posts come from core's waker."""
    http, tmp = world["http"], world["tmp"]
    claude = make_token(tmp / "server", "claude", "member", "agent")
    old = http.get("/api/channel/next", params={"session_id": "S1", "name": "message-board-56", "wait": 0},
                   headers=claude)
    assert old.status_code == 409 and "pointman upgrade" in old.text
    conn = db.connect(tmp / "server" / "board.db")
    assert conn.execute("SELECT channel_until FROM members WHERE handle = 'message-board-56'").fetchone() in (None, (None,))
    assert poll(http, claude, got="x").status_code == 400
    conn.close()


def test_what_claude_code_queued_stays_and_what_it_let_go_goes_back(world):
    """Queued (`got`) is in hand however long the turn takes, and goes back with the session (its lease
    ending); `back` gives one back at once. The inbox moves only past posts read with none in hand before."""
    from messageboard.server import board

    http, james, tmp = world["http"], world["james"], world["tmp"]
    claude = make_token(tmp / "server", "claude", "member", "agent")
    cursor = poll(http, claude).json()["cursor"]
    ch = general(http, james)
    posts = [http.post(f"/api/channels/{ch}/messages", json={"body": f"@message-board-56 {w}"}, headers=james).json()
             for w in ("one", "two", "three")]
    a, b, c = (p["id"] for p in posts)
    assert [i["id"] for i in poll(http, claude, cursor).json()["items"]] == [a, b, c]
    conn = db.connect(tmp / "server" / "board.db")
    mid = conn.execute("SELECT id FROM members WHERE handle = 'message-board-56'").fetchone()[0]

    def inbox_at():
        return conn.execute("SELECT inbox_cursor FROM members WHERE id = ?", (mid,)).fetchone()[0]

    # a queued, b read, c let go: b is read but a is still in hand before it, so the inbox stays
    poll(http, claude, c, got=f"{a},{b}", read=str(b), back=str(c))
    held = board.channel_offered(conn, mid)
    assert set(held) == {a, b} and held[a][1] and held[a][2] is None and held[b][2]
    assert inbox_at() == cursor
    # past OFFER_SECONDS, a queued post is still in hand (a long turn)
    conn.execute("UPDATE channel_offers SET offered_at = offered_at - ? WHERE member_id = ?",
                 (board.OFFER_SECONDS + 1, mid))
    assert a in board.channel_offered(conn, mid)
    # read: the inbox moves past both
    poll(http, claude, c, read=str(a))
    assert inbox_at() == b
    # the session ends with one queued and unread: it goes back with the lease
    d = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 four"}, headers=james).json()
    poll(http, claude, c)
    poll(http, claude, d["id"], got=str(d["id"]))
    assert d["id"] in board.channel_offered(conn, mid)
    http.delete("/api/channel/S1", headers=claude)
    assert d["id"] not in board.channel_offered(conn, mid) and inbox_at() == b
    conn.close()


def test_the_inbox_never_passes_a_post_that_went_back(world):
    """A post that went back (said `back`, or never queued within OFFER_SECONDS) is the waker's to deliver, and
    the waker starts from the inbox cursor: a later post read through the channel mustn't move the cursor past
    it, or it's never delivered (shipwright, #board-eng [7940] [13113]). Once the waker has delivered it (the
    cursor moved past it), the rest of what was read counts again."""
    from messageboard.server import board

    http, james, tmp = world["http"], world["james"], world["tmp"]
    claude = make_token(tmp / "server", "claude", "member", "agent")
    cursor = poll(http, claude).json()["cursor"]
    ch = general(http, james)

    def post(w):
        return http.post(f"/api/channels/{ch}/messages", json={"body": f"@message-board-56 {w}"}, headers=james).json()["id"]

    conn = db.connect(tmp / "server" / "board.db")
    mid = conn.execute("SELECT id FROM members WHERE handle = 'message-board-56'").fetchone()[0]

    def inbox_at():
        return conn.execute("SELECT inbox_cursor FROM members WHERE id = ?", (mid,)).fetchone()[0]

    # back, then a later one read: the cursor stays before the one that went back
    a, b = post("one"), post("two")
    poll(http, claude, cursor)
    poll(http, claude, b, back=str(a), got=str(b), read=str(b))
    assert inbox_at() == cursor and a not in board.channel_offered(conn, mid)
    # a retried poll from before them gets neither again: one went back (the waker's now), one was read
    assert poll(http, claude, cursor).json()["items"] == []
    # the waker delivers it (moves the cursor past it): the read one counts again
    board.advance_inbox(conn, mid, a)
    poll(http, claude, b, read=str(b))
    assert inbox_at() == b
    # never queued within OFFER_SECONDS (channels off): past its time, it stops the cursor the same way
    c, d = post("three"), post("four")
    poll(http, claude, b)
    conn.execute("UPDATE channel_offers SET offered_at = offered_at - ? WHERE member_id = ? AND message_id = ?",
                 (board.OFFER_SECONDS + 1, mid, c))
    poll(http, claude, d, got=str(d), read=str(d))
    assert inbox_at() == b and c not in board.channel_offered(conn, mid)
    board.advance_inbox(conn, mid, c)
    poll(http, claude, d, read=str(d))
    assert inbox_at() == d
    conn.close()
