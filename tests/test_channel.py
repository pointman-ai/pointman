"""The board as a Claude Code channel: a session's messages pushed into it live (`pointman channel`, the Rust
CLI's, long polls GET /v1/node/channel/next for them)."""

import threading
import time

from messageboard.server import db
from tests.fake_waker import general, world  # noqa: F401 - a fixture
from tests.test_server import make_token


def poll(http, token, after=None, **params):
    params = {"session_id": "S1", "name": "message-board-56", "wait": 0, **params}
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
    # only offered: still in its inbox, no 👀, until the channel says it wrote it into the session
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
    # the next mention comes in on the channel too, and that poll (from past the first) confirms the first:
    # taken from its inbox, with 👀 so James sees it arrived
    more = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 and the doors?"},
                     headers=james).json()
    got = poll(http, claude, got["cursor"]).json()
    assert [i["id"] for i in got["items"]] == [more["id"]]
    assert me()["inbox_cursor"] == msg["id"] and eyes(msg["id"]) and not eyes(more["id"])
    # thanks, and another agent's post in its thread, don't reach it (as they don't wake agents)
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    conn.execute("INSERT INTO messages (channel_id, author_id, body, kind, thread_id, created_at) "
                 "VALUES (?, ?, 'FYI the cut uses this shot.', 'message', ?, ?)", (ch, scene, msg["id"], time.time()))
    conn.execute("INSERT INTO messages (channel_id, author_id, body, kind, thread_id, created_at) "
                 "VALUES (?, ?, 'On it.', 'message', ?, ?)", (ch, me()["id"], msg["id"], time.time()))
    http.post(f"/api/channels/{ch}/messages", json={"body": "thanks!", "thread_id": msg["id"]}, headers=james)
    quiet = poll(http, claude, got["cursor"]).json()
    assert quiet["items"] == [] and quiet["cursor"] > got["cursor"]
    # a person's reply in its thread does
    reply = http.post(f"/api/channels/{ch}/messages", json={"body": "and the lights?", "thread_id": msg["id"]},
                      headers=james).json()
    items = poll(http, claude, quiet["cursor"]).json()["items"]
    assert [(i["id"], i["why"]) for i in items] == [(reply["id"], "reply")]
    assert "On it." in [m["body"] for m in items[0]["context"]]
    # someone else's token can't take this session's messages
    assert poll(http, james).status_code == 403
    # once the channel closes, it's woken for its posts again (waking.tick skips it only while it's attached)
    assert http.delete("/api/channel/S1", headers=claude).status_code == 200
    assert conn.execute("SELECT channel_until FROM members WHERE id = ?", (me()["id"],)).fetchone()[0] is None


def test_a_post_the_channel_never_confirms_goes_back(world):
    """A post handed to the channel stays the session's until the channel's next poll says it wrote it into
    Claude Code: one never confirmed (the channel died, or Claude Code dropped the line before it read
    it) goes back after OFFER_SECONDS, for a channel that starts again or core's waker (#board-eng [7940])."""
    from messageboard.server import board

    http, james, tmp = world["http"], world["james"], world["tmp"]
    claude = make_token(tmp / "server", "claude", "member", "agent")
    cursor = poll(http, claude).json()["cursor"]
    ch = general(http, james)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 status?"}, headers=james).json()
    assert [i["id"] for i in poll(http, claude, cursor).json()["items"]] == [msg["id"]]
    conn = db.connect(tmp / "server" / "board.db")
    mid = conn.execute("SELECT id FROM members WHERE handle = 'message-board-56'").fetchone()[0]
    assert board.channel_offered(conn, mid)[msg["id"]][1] is None
    # the channel starts again (a new process: no `after`), still within the time: its first poll starts at
    # the inbox cursor, so the post comes again
    again = poll(http, claude).json()
    assert again["cursor"] == cursor
    assert [i["id"] for i in poll(http, claude, again["cursor"]).json()["items"]] == [msg["id"]]
    # past the time, unconfirmed: it's gone back (no longer in hand), and a late poll can't confirm it
    conn.execute("UPDATE channel_offers SET offered_at = offered_at - ? WHERE member_id = ?",
                 (board.OFFER_SECONDS + 1, mid))
    assert board.channel_offered(conn, mid) == {}
    assert board.channel_confirm(conn, mid, msg["id"]) == []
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
