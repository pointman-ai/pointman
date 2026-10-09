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


def test_a_sessions_channel_gets_its_messages_live_and_the_mac_leaves_it_alone(world):
    http, james, mac, tmp = world["http"], world["james"], world["mac"], world["tmp"]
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
    # taken from its inbox, with 👀 so James sees it arrived
    conn = db.connect(tmp / "server" / "board.db")
    me = conn.execute("SELECT id, inbox_cursor FROM members WHERE handle = 'message-board-56'").fetchone()
    assert me["inbox_cursor"] == msg["id"]
    assert conn.execute("SELECT emoji FROM reactions WHERE message_id = ? AND member_id = ?",
                        (msg["id"], me["id"])).fetchone()[0] == "👀"
    # a retried poll gets the same messages again
    assert [i["id"] for i in poll(http, claude, first["cursor"]).json()["items"]] == [msg["id"]]
    # its machine isn't asked to fork the session for a mention: the channel brings it into the session itself
    more = http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 and the doors?"},
                     headers=james).json()
    woken = http.get("/v1/node/wake/next", params={"wait": 0}, headers=mac).json()
    assert [i["id"] for i in woken["pending"]["message-board-56"]] == [more["id"]]
    assert "message-board-56" not in woken["sessions"]
    got = poll(http, claude, got["cursor"]).json()
    assert [i["id"] for i in got["items"]] == [more["id"]]
    # thanks, and another agent's post in its thread, don't reach it (as they don't wake agents)
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    conn.execute("INSERT INTO messages (channel_id, author_id, body, kind, thread_id, created_at) "
                 "VALUES (?, ?, 'FYI the cut uses this shot.', 'message', ?, ?)", (ch, scene, msg["id"], time.time()))
    conn.execute("INSERT INTO messages (channel_id, author_id, body, kind, thread_id, created_at) "
                 "VALUES (?, ?, 'On it.', 'message', ?, ?)", (ch, me["id"], msg["id"], time.time()))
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
    # once the channel closes, its machine wakes the session again
    assert http.delete("/api/channel/S1", headers=claude).status_code == 200
    http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 still there?"}, headers=james)
    woken = http.get("/v1/node/wake/next", params={"wait": 0}, headers=mac).json()
    assert woken["sessions"]["message-board-56"]["session_id"] == "S1"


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
