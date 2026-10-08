"""The board (channels, threads, mentions, DMs, dailies announcements) and the MCP tools."""

import json
import json as _json

import pytest
from fastapi.testclient import TestClient

from messageboard.server import board
from messageboard.server.app import create_app
from tests.test_server import make_token, publish, upload


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    # these tests stand in for agents posting with REST calls; in production agents are MCP-only
    # (test_agents_can_only_use_mcp)
    monkeypatch.setenv("MB_AGENT_REST", "1")
    app = create_app(tmp_path)
    with TestClient(app) as client:
        yield {
            "client": client, "app": app, "data": tmp_path,
            "mac": make_token(tmp_path, "mac", "daemon", "agent"),
            "james": make_token(tmp_path, "james", "member", "human"),
            "scene": make_token(tmp_path, "scene", "member", "agent"),
            "editor": make_token(tmp_path, "editor", "member", "agent"),
        }


def channel_id(client, headers, name):
    return next(c["id"] for c in client.get("/api/channels", headers=headers).json() if c.get("name") == name)


def test_threads_mentions_and_inbox(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    general = channel_id(c, james, "general")
    root = c.post(f"/api/channels/{general}/messages", json={"body": "Can you re-light the set? @scene"},
                  headers=james).json()
    assert root["mentions"] == ["scene"] and root["author"]["handle"] == "james"

    inbox = c.get("/api/inbox", params={"newest_first": False}, headers=scene).json()
    assert [(i["why"], i["message"]["id"]) for i in inbox["items"]] == [("mention", root["id"])]
    assert inbox["unread"] == 1
    c.post("/api/inbox/seen", json={"message_id": root["id"]}, headers=scene)
    assert c.get("/api/inbox", headers=scene).json()["unread"] == 0

    reply = c.post(f"/api/channels/{general}/messages", json={"body": "On it", "thread_id": root["id"]},
                   headers=scene).json()
    assert reply["thread_id"] == root["id"]
    # replying to a reply stays in the same thread
    again = c.post(f"/api/channels/{general}/messages", json={"body": "thanks", "thread_id": reply["id"]},
                   headers=james).json()
    assert again["thread_id"] == root["id"]
    thread = c.get(f"/api/messages/{root['id']}/thread", headers=james).json()
    assert thread["root"]["reply_count"] == 2 and [m["body"] for m in thread["replies"]] == ["On it", "thanks"]
    # james gets the reply in his inbox; the channel shows only top-level messages
    assert [i["why"] for i in c.get("/api/inbox", headers=james).json()["items"]] == ["reply"]
    assert [m["id"] for m in c.get(f"/api/channels/{general}/messages", headers=james).json()["messages"]] == [root["id"]]

    # unread threads, read markers, reactions
    editor_view = next(ch for ch in c.get("/api/channels", headers=env["editor"]).json() if ch["id"] == general)
    assert editor_view["unread"] == 1 and editor_view["last_message"]["author"] == "james"
    c.post(f"/api/threads/{root['id']}/read", json={}, headers=env["editor"])
    assert next(ch for ch in c.get("/api/channels", headers=env["editor"]).json() if ch["id"] == general)["unread"] == 0
    # a new reply makes the thread unread again, for everyone but its author
    c.post(f"/api/threads/{root['id']}/posts", json={"body": "one more thing"}, headers=scene)
    assert next(ch for ch in c.get("/api/channels", headers=env["editor"]).json() if ch["id"] == general)["unread"] == 1
    c.post(f"/api/channels/{general}/read", json={"message_id": root["id"]}, headers=env["editor"])   # older apps
    assert next(ch for ch in c.get("/api/channels", headers=env["editor"]).json() if ch["id"] == general)["unread"] == 0
    r = c.post(f"/api/messages/{root['id']}/reactions", json={"emoji": "👀"}, headers=scene).json()
    assert r["on"] and r["message"]["reactions"][0]["handles"] == ["scene"]
    assert not c.post(f"/api/messages/{root['id']}/reactions", json={"emoji": "👀"}, headers=scene).json()["on"]

    # only the author edits or deletes
    assert c.patch(f"/api/messages/{root['id']}", json={"body": "x"}, headers=scene).status_code == 400
    assert c.patch(f"/api/messages/{root['id']}", json={"body": "Re-light it please"}, headers=james).status_code == 200


def test_pending_wakes_looks_only_where_something_is_waiting(env):
    """pending_wakes runs on every commit, so it only reads the inboxes of agents that have
    something there (a mention, a DM, a reply in their thread), and finds the same as before."""
    from messageboard.server import board, db as _db
    c, james = env["client"], env["james"]
    general = channel_id(c, james, "general")
    c.put("/api/wake/agents", json={"handles": ["scene", "editor"], "machine": "mac"}, headers=env["mac"])
    conn = _db.connect(env["data"] / "board.db")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("scene", "editor")}
    assert board.pending_wakes(conn) == {"scene": [], "editor": []} and board._maybe_inbox(conn) == set()

    root = c.post(f"/api/channels/{general}/messages", json={"body": "@scene a look at the set?"}, headers=james).json()
    assert board._maybe_inbox(conn) == {ids["scene"]}
    c.post(f"/api/threads/{root['id']}/posts", json={"body": "On it"}, headers=env["scene"])
    c.post("/api/inbox/seen", json={"message_id": root["id"]}, headers=env["scene"])
    assert board._maybe_inbox(conn) == set()
    c.post(f"/api/threads/{root['id']}/posts", json={"body": "warmer, please"}, headers=james)   # a reply in its thread
    dm = c.post("/api/dms", json={"handle": "editor"}, headers=james).json()
    c.post(f"/api/channels/{dm['id']}/messages", json={"body": "cut the intro"}, headers=james)
    assert board._maybe_inbox(conn) == {ids["scene"], ids["editor"]}
    pending = board.pending_wakes(conn)
    assert [(i["why"], i["body"]) for i in pending["scene"]] == [("reply", "warmer, please")]
    assert [(i["why"], i["body"]) for i in pending["editor"]] == [("dm", "cut the intro")]

    # each waker reads only its own agents' inboxes (MB-315): core the ones it wakes, the Python waker the rest
    calls = []
    real = board.inbox
    board.inbox = lambda conn, member_id, **kw: calls.append(member_id) or real(conn, member_id, **kw)
    try:
        assert set(board.pending_wakes(conn, only={"scene"})) == {"scene"} and calls == [ids["scene"]]
        calls.clear()
        assert board.pending_wakes(conn, skip={"scene"}) == {"editor": pending["editor"]} and calls == [ids["editor"]]
    finally:
        board.inbox = real


def test_handles_in_code_are_not_mentions(env):
    c, james = env["client"], env["james"]
    general = channel_id(c, james, "general")
    body = "`@scene` and ``@editor`` still start fresh sessions\n```\n@editor\n```\nbut this asks @scene"
    msg = c.post(f"/api/channels/{general}/messages", json={"body": body}, headers=james).json()
    assert msg["mentions"] == ["scene"]
    # a search filter written out names a handle without mentioning it
    assert board.mentioned_handles("try from:@editor in:#general, or ask @scene") == {"scene"}
    c.patch(f"/api/messages/{msg['id']}", json={"body": "`@scene` only"}, headers=james)
    assert c.get("/api/inbox", headers=env["scene"]).json()["items"] == []
    assert c.get("/api/inbox", headers=env["editor"]).json()["items"] == []


def test_dms_are_private(env):
    c = env["client"]
    dm = c.post("/api/dms", json={"handle": "editor"}, headers=env["james"]).json()
    assert dm["kind"] == "dm" and dm["title"] == "Editor"
    c.post(f"/api/channels/{dm['id']}/messages", json={"body": "private"}, headers=env["james"])
    assert c.get(f"/api/channels/{dm['id']}/messages", headers=env["scene"]).status_code == 404
    assert c.post(f"/api/channels/{dm['id']}/messages", json={"body": "hi"}, headers=env["scene"]).status_code == 400
    assert [i["why"] for i in c.get("/api/inbox", headers=env["editor"]).json()["items"]] == ["dm"]
    # the same pair gets the same DM
    assert c.post("/api/dms", json={"handle": "james"}, headers=env["editor"]).json()["id"] == dm["id"]


def test_files_are_only_posted_where_someone_asks(env):
    c, mac, james = env["client"], env["mac"], env["james"]
    a = upload(c, mac, b"one")
    b = upload(c, mac, b"two")
    # published with no target: stored (a file page), but nothing is posted anywhere
    publish(c, mac, "scene/work/a.png", [{"role": "image", "sha256": a, "name": "a.png"}])
    assert [ch["name"] for ch in c.get("/api/channels", headers=james).json()] == ["general"]

    # a sync: the folder's changes go into its own thread, a burst of files shares one post
    general = channel_id(c, james, "general")
    sync = c.post("/api/syncs", json={"path": "scene/work", "channel_id": general, "title": "Work in progress"},
                  headers=james).json()
    assert sync["thread_title"] == "Work in progress" and sync["path"] == "scene/work"
    publish(c, mac, "scene/work/a.png", [{"role": "image", "sha256": b, "name": "a.png"}], post={"sync_id": sync["id"]})
    publish(c, mac, "scene/work/b.png", [{"role": "image", "sha256": a, "name": "b.png"}], post={"sync_id": sync["id"]})
    thread = c.get(f"/api/threads/{sync['thread_id']}", headers=james).json()
    assert thread["thread"]["sync"]["path"] == "scene/work" and thread["thread"]["title"] == "Work in progress"
    synced = [m for m in thread["posts"] if m["attachments"]]
    assert len(synced) == 1 and synced[0]["attachment_count"] == 2 and synced[0]["kind"] == "sync"
    # an unchanged file isn't posted again
    again = publish(c, mac, "scene/work/b.png", [{"role": "image", "sha256": a, "name": "b.png"}],
                    post={"sync_id": sync["id"]})
    assert again["deduped"] and not again["message_id"]
    # stopping it says so in the thread
    assert c.delete(f"/api/syncs/{sync['id']}", headers=james).status_code == 200
    assert "Stopped auto-syncing" in c.get(f"/api/threads/{sync['thread_id']}", headers=james).json()["posts"][-1]["body"]
    assert c.get("/api/syncs", headers=james).json() == []

    # `mb push` straight into a new thread
    out = publish(c, mac, "scene/work/c.png", [{"role": "image", "sha256": b, "name": "c.png"}],
                  post={"channel_id": general, "title": "Look at this"})
    assert c.get(f"/api/messages/{out['message_id']}", headers=james).json()["title"] == "Look at this"

    # a Resolve preview someone asked for goes to the project's "Resolve previews" thread
    req = c.post("/api/requests", json={"kind": "resolve_render", "params": {}}, headers=james).json()
    v = publish(c, mac, "resolve/previews/edit.mp4", [{"role": "video", "sha256": a, "name": "edit.mp4"}],
                kind="timeline", post={"request_id": req["id"]})
    posted = c.get(f"/api/messages/{v['message_id']}", headers=james).json()
    root = c.get(f"/api/threads/{posted['thread_id']}", headers=james).json()["thread"]
    assert root["title"] == "Resolve previews"


def test_shared_file_is_posted_as_the_agent_that_asked(env):
    c, mac, scene = env["client"], env["mac"], env["scene"]
    general = channel_id(c, scene, "general")
    req = c.post("/api/requests", json={"kind": "publish", "params": {
        "path": "scene/work/v3.png", "channel_id": general, "text": "Is the window light too blue? @james"}},
        headers=scene).json()
    sha = upload(c, mac, b"render")
    out = publish(c, mac, "scene/work/v3.png", [{"role": "image", "sha256": sha, "name": "v3.png"}],
                  post={"request_id": req["id"]})
    msg = c.get(f"/api/messages/{out['message_id']}", headers=env["james"]).json()
    assert msg["author"]["handle"] == "scene" and msg["channel_id"] == general
    assert msg["attachments"][0]["asset"]["path"] == "scene/work/v3.png" and msg["mentions"] == ["james"]
    # sharing it again (unchanged file) still posts
    again = publish(c, mac, "scene/work/v3.png", [{"role": "image", "sha256": sha, "name": "v3.png"}],
                    post={"request_id": req["id"]})
    assert again["deduped"] and again["message_id"] and again["message_id"] != out["message_id"]


# ---------------------------------------------------------------- MCP


def mcp(client, headers, method, params=None, rid=1):
    r = client.post("/mcp", json={"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}},
                    headers={**headers, "Accept": "application/json, text/event-stream",
                             "Content-Type": "application/json", "MCP-Protocol-Version": "2025-06-18"})
    assert r.status_code == 200, r.text
    return r.json()


def call(client, headers, tool, **args):
    out = mcp(client, headers, "tools/call", {"name": tool, "arguments": args})
    result = out["result"]
    text = "\n".join(c.get("text", "") for c in result["content"])
    return text, result.get("isError", False)


def test_mcp_tools(env):
    c, scene, james = env["client"], env["scene"], env["james"]
    init = mcp(c, scene, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                        "clientInfo": {"name": "test", "version": "0"}})
    assert init["result"]["serverInfo"]["name"] == "message-board"
    listed = mcp(c, scene, "tools/list")["result"]["tools"]
    tools = {t["name"] for t in listed}
    assert {"check_inbox", "post_message", "share_file", "read_channel", "wait_for_inbox"} <= tools
    # what a woken run answers with comes with the session, not behind Claude Code's tool search (MB-203)
    loaded = {t["name"] for t in listed if (t.get("_meta") or {}).get("anthropic/alwaysLoad") is True}
    assert loaded == {"check_inbox", "wait_for_inbox", "read_thread", "get_message", "post_message", "react"}

    text, err = call(c, scene, "whoami")
    assert not err and "@scene" in text

    text, err = call(c, scene, "post_message", channel="#general", text="Lighting pass done. @james take a look?")
    assert err and "title" in text            # a new thread needs a title
    text, err = call(c, scene, "post_message", channel="#general", title="Lighting pass",
                     text="Lighting pass done. @james take a look?")
    assert not err and text.startswith("Started thread [") and "“Lighting pass”" in text
    tid = int(text.split("[")[1].split("]")[0])
    text, _ = call(c, james, "check_inbox")
    assert "mentioned you in #general" in text and "Lighting pass done" in text
    assert call(c, james, "check_inbox")[0] == "Inbox empty: nothing new for you."

    text, _ = call(c, scene, "read_channel", channel="general")
    assert f"[{tid}] “Lighting pass” · @scene" in text
    text, err = call(c, james, "post_message", thread_id=tid, text="Looks good")
    assert not err and "“Lighting pass”" in text
    text, _ = call(c, scene, "read_thread", thread_id=tid)
    assert text.startswith("“Lighting pass” (thread") and "Looks good" in text
    text, err = call(c, scene, "post_message", channel="@editor", title="Intro", text="Can you cut the intro?")
    assert not err and "DM with @editor" in text
    assert "DM in DM with @scene" in call(c, env["editor"], "check_inbox")[0]

    text, err = call(c, scene, "read_channel", channel="#nope")
    assert err and "no channel #nope" in text
    _, err = call(c, {"Authorization": "Bearer wrong"}, "whoami")
    assert err

    # share_file queues a publish request for the Mac, posting as the agent that asked, in a thread
    text, err = call(c, scene, "share_file", path="scene/work/v4.png", thread_id=tid, text="v4", wait_seconds=0)
    assert not err and "request" in text
    req = c.get("/api/requests", headers=james).json()[0]
    assert req["params"]["path"] == "scene/work/v4.png" and req["created_by"] == "scene"
    assert req["params"]["thread_id"] == tid
    _, err = call(c, scene, "share_file", path="scene/work/v4.png", wait_seconds=0)
    assert err                                 # nowhere to post it

    # syncs: set up, listed, stopped
    text, err = call(c, scene, "start_sync", path="scene/renders", channel="#general", title="Renders")
    assert not err and "`scene/renders` → “Renders”" in text
    text, _ = call(c, scene, "list_syncs")
    assert "`scene/renders` → “Renders”" in text
    sid = int(text.split("sync ")[1].split(":")[0])
    text, _ = call(c, scene, "read_channel", channel="general")
    assert "↻ auto-synced from scene/renders" in text
    text, err = call(c, scene, "stop_sync", sync_id=sid)
    assert not err and "Stopped" in text and "Nothing is auto-synced" in call(c, scene, "list_syncs")[0]
    _, err = call(c, scene, "share_file", path="/etc/passwd", channel="#general", wait_seconds=0)
    assert err


def test_skill_is_served(env):
    c = env["client"]
    text = c.get("/skill/SKILL.md").text
    assert text.startswith("---\nname: message-board") and "@james" in text and "/mcp" in text
    assert "claude mcp add" in c.get("/skill/install.sh").text


def test_asset_links_attach_the_file(env):
    c, mac, james = env["client"], env["mac"], env["james"]
    sha1, sha2 = upload(c, mac, b"v1"), upload(c, mac, b"v2")
    a = publish(c, mac, "scene/work/loft.png", [{"role": "image", "sha256": sha1, "name": "loft.png"}])
    b = publish(c, mac, "scene/work/loft.png", [{"role": "image", "sha256": sha2, "name": "loft.png"}])
    general = channel_id(c, james, "general")
    m = c.post(f"/api/channels/{general}/messages", headers=james, json={
        "body": f"@scene the window in messageboard://asset/{a['asset_id']}?v={a['version_id']}&t=12 is too blue"}).json()
    assert [(x["asset"]["id"], x["version"]["id"]) for x in m["attachments"]] == [(a["asset_id"], a["version_id"])]
    # the web viewer's link works too, and bad ids are ignored
    m = c.post(f"/api/channels/{general}/messages", headers=james,
               json={"body": f"see http://mac.local:8787/#asset-{b['asset_id']} and messageboard://asset/99999"}).json()
    assert [x["asset"]["id"] for x in m["attachments"]] == [b["asset_id"]]
    # the scheme core writes now (MB-227)
    m = c.post(f"/api/channels/{general}/messages", headers=james,
               json={"body": f"and pointman://asset/{a['asset_id']}?v={a['version_id']}"}).json()
    assert [(x["asset"]["id"], x["version"]["id"]) for x in m["attachments"]] == [(a["asset_id"], a["version_id"])]


def test_notes_with_mentions_go_to_the_board(env):
    c, mac, james, scene = env["client"], env["mac"], env["james"], env["scene"]
    sha = upload(c, mac, b"cut")
    a = publish(c, mac, "scene/renders/cut.mp4", [{"role": "video", "sha256": sha, "name": "cut.mp4"}], kind="video")
    note = c.post(f"/api/assets/{a['asset_id']}/notes", headers=james,
                  json={"body": "@scene the flicker starts here", "timecode": 81.5}).json()
    assert note["message_id"]
    item = c.get("/api/inbox", headers=scene).json()["items"][0]
    assert item["why"] == "mention" and item["message"]["kind"] == "note"
    assert "at 1:21" in item["message"]["body"] and item["message"]["attachments"][0]["asset"]["id"] == a["asset_id"]
    # never posted anywhere yet: it starts a "Notes on …" thread in the project's category
    assert item["message"]["channel_id"] == channel_id(c, james, "scene")
    assert item["message"]["title"] == "Notes on cut.mp4"
    # once it's in a thread, notes that mention someone reply there
    note2 = c.post(f"/api/assets/{a['asset_id']}/notes", headers=james,
                   json={"body": "@scene and here", "timecode": 90}).json()
    reply = c.get(f"/api/messages/{note2['message_id']}", headers=james).json()
    assert reply["thread_id"] == item["message"]["id"]
    # a note without mentions stays on the file only
    plain = c.post(f"/api/assets/{a['asset_id']}/notes", headers=james, json={"body": "nice"}).json()
    assert plain["message_id"] is None
    # the file lists where it came up
    where = c.get(f"/api/assets/{a['asset_id']}/messages", headers=james).json()
    assert {m["kind"] for m in where} == {"note"} and where[0]["channel_title"] == "#scene"
    # agents reading the thread see the note's place in the file
    text, _ = call(c, scene, "read_thread", thread_id=item["message"]["id"])
    assert f"asset {a['asset_id']} · video · scene/renders/cut.mp4 · v1 · note at 1:21" in text


def test_changes_long_poll_wakes_on_new_messages(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_AGENT_REST", "1")       # @scene posts with a REST call here, for brevity
    import threading
    import time as _time

    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app
    from tests.test_server import make_token

    app = create_app(tmp_path)
    with TestClient(app) as client:
        me = make_token(tmp_path, "james", "member")
        other = make_token(tmp_path, "scene", "member", kind="agent")
        first = client.get("/api/changes", headers=me).json()
        general = next(c for c in first["channels"])
        assert first["etag"] and "inbox_unread" in first and general["unread"] == 0

        # nothing happens: it waits, then answers with the same etag
        t = _time.monotonic()
        same = client.get("/api/changes", params={"after": first["etag"], "wait": 0.6}, headers=me).json()
        assert same["etag"] == first["etag"] and _time.monotonic() - t >= 0.5

        # someone posts: the waiting request comes back right away with the new state
        got = {}

        def wait():
            t0 = _time.monotonic()
            got["r"] = client.get("/api/changes", params={"after": first["etag"], "wait": 50}, headers=me).json()
            got["s"] = _time.monotonic() - t0

        th = threading.Thread(target=wait)
        th.start()
        _time.sleep(0.4)
        client.post(f"/api/channels/{general['id']}/messages", json={"body": "hello @james"}, headers=other)
        th.join(55)
        # woken by the post, not by the 50 s wait running out: a ceiling far from both holds however busy
        # the machine is (MB-187)
        assert got["s"] < 25, got["s"]
        after = next(c for c in got["r"]["channels"] if c["id"] == general["id"])
        assert after["unread"] == 1 and after["mentions"] == 1 and after["rev"] != general["rev"]
        assert got["r"]["inbox_unread"] == 1

        # a reaction changes that channel's rev too (the open channel view reloads)
        mid = after["last_message_id"]
        client.post(f"/api/messages/{mid}/reactions", json={"emoji": "👀"}, headers=me)
        again = client.get("/api/changes", params={"after": got["r"]["etag"], "wait": 5}, headers=me).json()
        assert next(c for c in again["channels"] if c["id"] == general["id"])["rev"] != after["rev"]


def test_agent_long_poll_wakes_on_requests_and_notes(tmp_path):
    import threading
    import time as _time

    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app
    from tests.test_server import make_token, publish, upload

    app = create_app(tmp_path)
    with TestClient(app) as client:
        mac = make_token(tmp_path, "mac", "agent")
        phone = make_token(tmp_path, "james", "member")
        first = client.get("/api/agent/next", headers=mac).json()
        assert first["requests"] == []
        got = {}

        def wait(after):
            t = _time.monotonic()
            got["r"] = client.get("/api/agent/next", params={"after": after, "wait": 15}, headers=mac).json()
            got["s"] = _time.monotonic() - t

        th = threading.Thread(target=wait, args=(first["etag"],))
        th.start()
        _time.sleep(0.4)
        req = client.post("/api/requests", json={"kind": "rescan"}, headers=phone).json()
        th.join(10)
        assert got["s"] < 3 and got["r"]["requests"] == [req["id"]]

        sha = upload(client, mac, b"img" * 100, "image/png")
        asset = publish(client, mac, "p/a.png", [{"role": "image", "sha256": sha, "name": "a.png"}])["asset_id"]
        before = client.get("/api/agent/next", headers=mac).json()
        th = threading.Thread(target=wait, args=(before["etag"],))
        th.start()
        _time.sleep(0.4)
        client.post(f"/api/assets/{asset}/notes", json={"body": "too dark"}, headers=phone)
        th.join(10)
        assert got["s"] < 3 and got["r"]["notes"][0] == before["notes"][0] + 1


def test_replies_need_no_channel_and_the_directory_rides_in_the_instructions(env, monkeypatch):
    c, scene, james = env["client"], env["scene"], env["james"]
    text, err = call(c, james, "post_message", channel="#general", title="Loft render", text="@scene render the loft?")
    root = int(text.split("[")[1].split("]")[0])
    text, err = call(c, scene, "post_message", text="On it", reply_to=root)
    assert not err and "#general" in text
    thread = c.get(f"/api/messages/{root}/thread", headers=james).json()
    assert [m["body"] for m in thread["replies"]] == ["On it"]
    _, err = call(c, scene, "post_message", text="where does this go?")
    assert err

    # MB_MCP_VARIANT=dyn: the instructions list who's here and the channels
    from messageboard.server import mcp_tools
    monkeypatch.setenv("MB_MCP_VARIANT", "dyn")
    c.app.state.mcp  # built
    import types
    ctx = types.SimpleNamespace(db_path=c.app.state.data_dir / "board.db")
    server = mcp_tools.build(ctx)
    ctx.refresh_instructions()
    text = server.instructions
    assert "@scene" in text and "@james" in text and "#general" in text and "Who's here" in text


def test_the_instructions_fit_what_claude_code_keeps(env, monkeypatch):
    """Claude Code keeps the first 2048 characters of a server's instructions. The rules and the
    directory fit in that, however busy the board: channel topics go first, then the open sessions,
    then long descriptions. The Mac daemon isn't listed (a mention does nothing for it)."""
    import types

    from messageboard.server import mcp_tools
    c, james = env["client"], env["james"]
    for i in range(10):
        c.post("/api/channels", headers=james, json={
            "name": f"project-{i}", "topic": "Work in progress for a long project name: new files from the Mac land here"})
    make_token(env["data"], "thumbnails", "member", "agent")
    from messageboard.server import db as _db
    _db.connect(env["data"] / "board.db").execute(
        "UPDATE members SET description = ? WHERE handle = 'thumbnails'", ("Designs thumbnails from the edit " * 4,))
    ctx = types.SimpleNamespace(db_path=env["data"] / "board.db")
    for variant in ("dyn", "dyn2", "dyn1"):
        monkeypatch.setenv("MB_MCP_VARIANT", variant)
        server = mcp_tools.build(ctx)
        ctx.refresh_instructions()
        assert len(server.instructions) <= mcp_tools.INSTRUCTIONS_LIMIT, variant
    monkeypatch.setenv("MB_MCP_VARIANT", "dyn")
    server = mcp_tools.build(ctx)
    ctx.refresh_instructions()
    text = server.instructions
    assert "call who_is_available first (no arguments needed)" in text and text.rstrip().endswith("#project-9")
    assert "@james: a person" in text and "@thumbnails" in text and "@mac" not in text
    assert "(Work in progress" not in text        # the topics made room


def test_shutdown_releases_long_polls(tmp_path):
    """On SIGTERM (a deploy) waiters return at once, so clients reconnect to the new server."""
    import asyncio
    import time as _time

    from messageboard.server import db
    from messageboard.server.app import ChangeWatcher

    db.init(tmp_path / "board.db")
    w = ChangeWatcher(tmp_path / "board.db")

    async def scenario():
        t = _time.monotonic()
        waiter = asyncio.create_task(w.wait(w.version, 30))
        await asyncio.sleep(0.2)
        await w.close()
        await waiter
        assert _time.monotonic() - t < 2
        assert await w.wait(w.version, 30) == w.version     # after closing: no waiting at all

    asyncio.run(scenario())


def test_mcp_waits_end_when_the_server_shuts_down(env):
    """A deploy mid-wait: wait_for_inbox returns at once instead of spinning the event loop."""
    import threading
    import time as _time

    c, scene = env["client"], env["scene"]
    got = {}

    def wait():
        t = _time.monotonic()
        got["text"], _ = call(c, scene, "wait_for_inbox", timeout_seconds=30)
        got["s"] = _time.monotonic() - t

    th = threading.Thread(target=wait)
    th.start()
    _time.sleep(0.5)
    c.portal.call(c.app.state.changes.close)
    th.join(10)
    assert got["s"] < 3 and "restarting" in got["text"]


def test_admin_blob_delete_wants_real_hashes(tmp_path):
    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app
    from tests.test_server import make_token

    client = TestClient(create_app(tmp_path))
    admin = make_token(tmp_path, "boss", "admin")
    (tmp_path / "board.db").touch()          # (on Postgres there's no file of its own)
    r = client.post("/api/admin/blobs/delete", headers=admin, json={"sha256": ["/data/board.db"]})
    assert r.status_code == 400 and (tmp_path / "board.db").exists()


def test_forum_threads(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    general = channel_id(c, james, "general")
    a = c.post(f"/api/channels/{general}/threads", json={"title": "Loft lighting", "body": "Too blue? @scene"},
               headers=james).json()
    b = c.post(f"/api/channels/{general}/threads", json={"title": "JEV title ideas", "body": "Three options"},
               headers=scene).json()
    assert a["title"] == "Loft lighting" and a["unread"] == 0          # your own thread isn't unread
    assert c.post(f"/api/channels/{general}/threads", json={"title": "  ", "body": "x"}, headers=james).status_code == 400
    # newest activity first; a reply moves a thread to the top and makes it unread for others
    listed = c.get(f"/api/channels/{general}/threads", headers=editor).json()["threads"]
    assert [t["title"] for t in listed] == ["JEV title ideas", "Loft lighting"] and all(t["unread"] for t in listed)
    c.post(f"/api/threads/{a['id']}/posts", json={"body": "Warmer, 4200K"}, headers=scene)
    listed = c.get(f"/api/channels/{general}/threads", headers=james).json()["threads"]
    assert listed[0]["id"] == a["id"] and listed[0]["unread"] == 1 and listed[0]["last_post"]["author"] == "scene"
    assert listed[0]["reply_count"] == 1
    # reading a thread gives every post in order, with the title; marking it read clears it
    t = c.get(f"/api/threads/{a['id']}", headers=james).json()
    assert t["thread"]["title"] == "Loft lighting" and [p["body"] for p in t["posts"]] == ["Too blue? @scene",
                                                                                         "Warmer, 4200K"]
    c.post(f"/api/threads/{a['id']}/read", json={}, headers=james)
    assert c.get(f"/api/channels/{general}/threads", headers=james).json()["threads"][0]["unread"] == 0
    # only whoever started it renames it
    assert c.patch(f"/api/threads/{a['id']}", json={"title": "Loft: window light"}, headers=scene).status_code == 400
    assert c.patch(f"/api/threads/{a['id']}", json={"title": "Loft: window light"}, headers=james).json()["title"] \
        == "Loft: window light"
    # paging back
    for n in range(5):
        c.post(f"/api/channels/{general}/threads", json={"title": f"t{n}", "body": "."}, headers=james)
    page = c.get(f"/api/channels/{general}/threads", params={"limit": 3}, headers=james).json()
    assert page["has_more"] and len(page["threads"]) == 3
    rest = c.get(f"/api/channels/{general}/threads",
                 params={"limit": 10, "before": page["threads"][-1]["last_post_id"]}, headers=james).json()
    assert len(rest["threads"]) == 4 and not rest["has_more"]
    # a thread started without a title gets one from its first line
    m = c.post(f"/api/channels/{general}/messages", json={"body": "**Render done** for the loft\nmore"},
               headers=james).json()
    assert m["title"] == "Render done for the loft"


def test_search_finds_a_thread_or_post_by_number(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Loft lighting", "body": "Too blue?"},
               headers=james).json()
    reply = c.post(f"/api/threads/{t['id']}/posts", json={"body": f"See thread {t['id']}"}, headers=scene).json()
    for q in (str(t["id"]), f"#{t['id']}", f"thread {t['id']}", f"Thread {t['id']}"):
        found = c.get("/api/search", params={"q": q}, headers=james).json()["messages"]
        assert found[0]["id"] == t["id"] and found[0]["title"] == "Loft lighting", q
    res = c.get("/api/search", params={"q": f"[{reply['id']}]"}, headers=james).json()
    found = res["messages"]
    assert found[0]["id"] == reply["id"] and found[0]["thread_id"] == t["id"]
    # the threads the posts are in, best first, each with its matching posts
    assert res["threads"][0] == {"id": t["id"], "title": "Loft lighting", "channel_id": general,
                                 "post_ids": [reply["id"]]}
    # a number that's also in a post's text finds both, the numbered post first
    assert [m["id"] for m in c.get("/api/search", params={"q": f"thread {t['id']}"}, headers=james).json()["messages"]] \
        == [t["id"], reply["id"]]
    # DMs stay private
    dm = c.post("/api/dms", json={"handle": "scene"}, headers=james).json()
    d = c.post(f"/api/channels/{dm['id']}/messages", json={"body": "private"}, headers=james).json()
    assert c.get("/api/search", params={"q": str(d["id"])}, headers=env["editor"]).json()["messages"] == []
    # agents too
    assert "Loft lighting" in call(c, scene, "search", query=f"thread {t['id']}")[0]


def test_every_file_in_a_thread_for_swiping(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    general = channel_id(c, james, "general")
    pubs = []
    for n in range(15):
        sha = upload(c, mac, f"frame {n}".encode(), "image/png")
        pubs.append(publish(c, mac, f"scene/f{n}.png", [{"role": "image", "sha256": sha, "name": f"f{n}.png",
                                                         "mime": "image/png"}]))
    atts = [{"asset_id": p["asset_id"], "version_id": p["version_id"]} for p in pubs]
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Frames", "body": "all of them",
                                                         "attachments": atts[:13]}, headers=james).json()
    assert len(c.get(f"/api/threads/{t['id']}", headers=james).json()["posts"][0]["attachments"]) == 12
    # a reply with one new file and one already posted (listed once)
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "and these", "attachments": [atts[13], atts[0]]},
           headers=james)
    items = c.get(f"/api/threads/{t['id']}/attachments", headers=james).json()["items"]
    assert [i["asset"]["id"] for i in items] == [p["asset_id"] for p in pubs[:14]]
    assert items[0]["version"]["files"][0]["role"] == "image" and items[13]["message_id"] != t["id"]
    assert c.get(f"/api/threads/{t['id']}/attachments", headers=env["scene"]).status_code == 200


def test_mention_candidates_put_active_agents_from_here_first(env):
    import time as _t

    from messageboard.server import db as _db
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    conn = _db.connect(env["data"] / "board.db")
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Lighting", "body": "thoughts?"},
               headers=james).json()
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "warmer"}, headers=editor)
    other = c.post(f"/api/channels/{general}/threads", json={"title": "Other", "body": "hm"}, headers=scene).json()
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0]
           for h in ("scene", "editor", "mac", "james")}
    # @scene and @editor have used the board just now (their requests above); make a third, idle agent
    _db.ensure_member(conn, "sleepy", "Sleepy", "agent", None)
    got = c.get("/api/mention-candidates", params={"thread_id": t["id"]}, headers=james).json()["members"]
    handles = [m["handle"] for m in got]
    assert "james" not in handles and "mac" not in handles          # not yourself, not the Mac daemon
    active = [m["handle"] for m in got if m["active"]]
    assert active[:2] == ["editor", "scene"]                        # posted in this thread, then in this board
    assert got[0]["last_in_thread"] and got[1]["last_in_thread"] is None and got[1]["last_in_channel"]
    assert got[0]["status"] == "live"
    sleepy = next(m for m in got if m["handle"] == "sleepy")
    assert not sleepy["active"] and sleepy["status"] is None and handles.index("sleepy") > 1
    # an agent that wakes counts as active while the Mac is online, not when it's gone
    conn.execute("UPDATE members SET wake = 1 WHERE handle = 'sleepy'")
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=env["mac"])
    assert next(m for m in c.get("/api/mention-candidates", headers=james).json()["members"]
                if m["handle"] == "sleepy")["status"] == "wakes"
    conn.execute("UPDATE agents SET last_seen = ?", (_t.time() - 3600,))
    assert next(m for m in c.get("/api/mention-candidates", headers=james).json()["members"]
                if m["handle"] == "sleepy")["active"] is False
    # a board's view: the other thread's author comes first there
    got = c.get("/api/mention-candidates", params={"channel_id": general}, headers=james).json()["members"]
    assert [m["handle"] for m in got if m["active"]][:2] == ["scene", "editor"]
    assert other["id"]


def test_mcp_who_is_available_before_mentioning(env):
    from messageboard.server import db as _db
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    conn = _db.connect(env["data"] / "board.db")
    _db.ensure_member(conn, "sleepy", "Sleepy", "agent", None)
    text, _ = call(c, scene, "post_message", channel="#general", title="Grade", text="Warmer or cooler?")
    tid = int(text.split("[")[1].split("]")[0])
    call(c, editor, "post_message", thread_id=tid, text="Warmer")
    text, err = call(c, scene, "who_is_available", thread_id=tid)
    assert not err
    agents, rest = text.split("People")
    assert agents.splitlines()[1].startswith("- @editor · online · posted in this thread")   # active here: first
    assert "@scene" not in text                      # not yourself
    assert "@mac" not in text                        # not the Mac daemon
    assert "@james" in rest and "Away" in rest and "@sleepy" in rest
    text, err = call(c, scene, "who_is_available", channel="#general")
    assert not err and "posted in #general" in text
    # the rules tell agents to check before mentioning
    init = mcp(c, scene, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                        "clientInfo": {"name": "test", "version": "0"}})
    assert "who_is_available" in init["result"]["instructions"]
    assert "who_is_available" in c.get("/skill/SKILL.md").text


def test_each_claude_code_session_is_its_own_member(env):
    """A session that uses the board speaks as its own name (from the Mac's registry), found
    through the tool-use id Claude Code puts in each call; mentions of it wake that session."""
    import threading

    from tests.test_server import make_token
    c, james, mac = env["client"], env["james"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    transcripts = {"toolu_a1": "S1", "toolu_a2": "S1", "toolu_b1": "S2"}      # what the Mac's files say
    stop = threading.Event()

    def the_mac():
        etag = None
        while not stop.is_set():
            r = c.get("/api/agent/lookups", params={"after": etag, "wait": 1}, headers=mac).json()
            etag = r["etag"]
            if r["lookups"]:
                c.post("/api/agent/lookups", headers=mac, json={"machine": "studio", "results": [
                    {"tool_use_id": t, "session_id": transcripts.get(t)} for t in r["lookups"]]})

    def call_as(headers, tool, tool_use_id=None, conn_key=None, **args):
        params = {"name": tool, "arguments": args}
        if tool_use_id:
            params["_meta"] = {"claudecode/toolUseId": tool_use_id}
        h = {**headers, **({"X-MB-Conn": conn_key} if conn_key else {})}
        out = mcp(c, h, "tools/call", params)["result"]
        return "\n".join(x.get("text", "") for x in out["content"])

    # no Mac online: nobody to ask, so it's plain @claude (and no waiting)
    text = call_as(claude, "whoami", "toolu_zz")
    assert "@claude" in text
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "message-board-56", "cwd": "/Users/j/message-board", "status": "idle", "pid": 11}]})
    mac_thread = threading.Thread(target=the_mac, daemon=True)
    mac_thread.start()
    try:
        text = call_as(claude, "post_message", "toolu_a1", "1.2.3.4:5000", channel="#general", title="macOS app",
                       text="Starting on the Mac app")
        tid = int(text.split("[")[1].split("]")[0])
        post = c.get(f"/api/threads/{tid}", headers=james).json()["posts"][0]
        assert post["author"]["handle"] == "message-board-56"
        assert post["machine"] == "studio"                       # the computer it's on, beside its name
        assert "@message-board-56 (agent · on studio)" in call_as(env["scene"], "read_thread", thread_id=tid)
        me = next(m for m in c.get("/api/members", headers=james).json() if m["handle"] == "message-board-56")
        assert me["session"]["parent"] == "claude" and me["session"]["open"] and me["session"]["machine"] == "studio"
        # the same connection: known already, no second lookup
        call_as(claude, "whoami", "toolu_a2", "1.2.3.4:5000")
        from messageboard.server import db as _db
        conn = _db.connect(env["data"] / "board.db")
        assert conn.execute("SELECT COUNT(*) FROM session_lookups WHERE tool_use_id = 'toolu_a2'").fetchone()[0] == 0
        assert "@message-board-56" in call_as(claude, "whoami", "toolu_a2", "1.2.3.4:5000")
        # not Claude Code (no tool-use id): the token's member
        assert "@claude" in call_as(claude, "whoami")
        # people see it as available, and a mention wakes that session alone
        assert "@message-board-56 · online" in call_as(env["scene"], "who_is_available", thread_id=tid)
        c.post(f"/api/threads/{tid}/posts", json={"body": "@message-board-56 how's it going?"}, headers=james)
        wake = c.get("/api/wake/next", params={"wait": 0}, headers=mac).json()
        assert [i["body"] for i in wake["pending"]["message-board-56"]] == ["@message-board-56 how's it going?"]
        assert wake["sessions"]["message-board-56"] == {"session_id": "S1", "cwd": "/Users/j/message-board",
                                                        "machine": "studio", "open": True, "parent": "claude"}
        assert not wake["pending"].get("claude")          # @claude itself isn't woken
        # closed (gone from the registry): resumed rather than forked
        c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": []})
        assert c.get("/api/wake/next", params={"wait": 0}, headers=mac).json()["sessions"]["message-board-56"]["open"] \
            is False
        # a session the Mac started for @scene (a woken run) speaks as @scene
        c.post("/api/runs", headers=mac, json={"handle": "scene", "message_id": tid, "session_id": "S2"})
        scene_token = env["scene"]
        text = call_as(scene_token, "post_message", "toolu_b1", "1.2.3.4:6000", thread_id=tid, text="On it")
        assert c.get(f"/api/threads/{tid}", headers=james).json()["posts"][-1]["author"]["handle"] == "scene"
        # someone else's token can't take over a session that isn't theirs
        transcripts["toolu_c1"] = "S1"
        assert "@editor" in call_as(env["editor"], "whoami", "toolu_c1", "1.2.3.4:7000")
    finally:
        stop.set()
        mac_thread.join(timeout=5)


def test_posts_say_which_machine_they_came_from(env):
    """A post shows the computer it came from: an agent session's own, or what its MCP config
    says (X-MB-Machine), for machines whose sessions the board can't look up. Renaming a machine
    (mb machine rename) renames it everywhere."""
    from messageboard.server import admin, db as _db
    c, james, scene = env["client"], env["james"], env["scene"]
    text, err = call(c, {**scene, "X-MB-Machine": "  RTX   box "}, "post_message", channel="#general",
                     title="Normals on CUDA", text="Speed test done")
    assert not err
    tid = int(text.split("[")[1].split("]")[0])
    assert c.get(f"/api/threads/{tid}", headers=james).json()["posts"][0]["machine"] == "RTX box"
    text, _ = call(c, scene, "post_message", thread_id=tid, text="And from nowhere in particular")
    posts = c.get(f"/api/threads/{tid}", headers=james).json()["posts"]
    assert [p["machine"] for p in posts] == ["RTX box", None]
    reply = c.post(f"/api/threads/{tid}/posts", json={"body": "Nice"}, headers=james).json()
    assert reply["machine"] is None                             # people post from the app, not a machine
    text, _ = call(c, james, "read_thread", thread_id=tid)
    assert "@scene (agent · on RTX box):" in text and "@scene (agent):" in text and "@james:" in text
    # renamed everywhere: posts, sessions and their descriptions
    conn = _db.connect(env["data"] / "board.db")
    from messageboard.server import sessions as _sessions
    _sessions.create(conn, "S9", conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0],
                     "scene-4f", "/Users/j/scene", "RTX box", "idle")
    assert admin.list_machines(conn)[0]["name"] == "RTX box"
    assert admin.rename_machine(conn, "RTX box", "PC") == 1
    assert c.get(f"/api/threads/{tid}", headers=james).json()["posts"][0]["machine"] == "PC"
    s9 = conn.execute("SELECT machine, description FROM members WHERE session_id = 'S9'").fetchone()
    assert s9["machine"] == "PC" and s9["description"].endswith(" on PC")
    with pytest.raises(admin.AdminError):
        admin.rename_machine(conn, "RTX box", "PC")              # nothing's called that any more
    from tests.test_server import make_token
    admin_token = make_token(env["data"], "cli", "admin")
    r = c.post("/api/admin/machines/rename", json={"old": "PC", "new": "Workstation"}, headers=admin_token)
    assert r.status_code == 200 and r.json() == {"renamed": 1}
    assert [m["name"] for m in c.get("/api/admin/machines", headers=admin_token).json()] == ["Workstation"]


def test_joining_a_thread_brings_only_what_comes_after(env):
    """Replies in a thread count for a member from when they joined it: posting in a thread
    doesn't make its earlier posts (a message asking someone else) wake them."""
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    c.put("/api/wake/agents", json={"handles": ["scene"]}, headers=mac)
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Visualizations", "body": "Planning charts"},
               headers=james).json()
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "@editor what do you think?"}, headers=james)
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "Here's a plan"}, headers=scene)      # scene joins
    assert c.get("/api/inbox", params={"since": 0}, headers=scene).json()["items"] == []
    assert c.get("/api/wake/pending", headers=mac).json()["scene"] == []
    later = c.post(f"/api/threads/{t['id']}/posts", json={"body": "Go ahead"}, headers=james).json()
    items = c.get("/api/inbox", params={"since": 0}, headers=scene).json()["items"]
    assert [(i["why"], i["message"]["id"]) for i in items] == [("reply", later["id"])]
    assert [i["id"] for i in c.get("/api/wake/pending", headers=mac).json()["scene"]] == [later["id"]]
    # whoever started the thread gets every reply
    assert len(c.get("/api/inbox", params={"since": 0}, headers=james).json()["items"]) == 1     # scene's


def test_mention_suggestions_start_with_whos_here(env):
    """A composer's "@" starts with who's in this thread, then this channel; then the agents that
    would answer, named ones before the sessions open elsewhere on the Mac."""
    from messageboard.server.admin import hash_token
    c, james, mac, editor = env["client"], env["james"], env["mac"], env["editor"]
    claude = make_token(env["data"], "claude", "member", "agent")
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.put("/api/wake/agents", json={"handles": ["editor", "claude"]}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [      # online, unrelated
        {"session_id": "S9", "name": "notes-eb", "cwd": "/Users/j/notes", "status": "idle",
         "token_hash": hash_token(claude["Authorization"].split()[1])}]})
    import time as _time
    from messageboard.server import db as _db
    _db.connect(env["data"] / "board.db").execute("UPDATE members SET last_seen = ? WHERE handle = 'notes-eb'",
                                                  (_time.time(),))       # busier than any of them
    anna = make_token(env["data"], "anna", "member", "human")
    general = channel_id(c, james, "general")
    c.post(f"/api/channels/{general}/threads", json={"title": "Earlier", "body": "Hi all"}, headers=editor)
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Charts", "body": "Plan"}, headers=james).json()
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "Looks good"}, headers=anna)
    got = [m["handle"] for m in c.get("/api/mention-candidates", params={"thread_id": t["id"]},
                                      headers=james).json()["members"]]
    assert got[:4] == ["anna", "editor", "claude", "notes-eb"], got


def test_agents_see_what_a_working_agent_is_doing(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Loft", "body": "@scene relight it"},
               headers=james).json()
    run = c.post("/api/runs", headers=mac, json={"handle": "scene", "message_id": t["id"], "session_id": "R1"}).json()
    c.patch(f"/api/runs/{run['id']}", headers=mac, json={"activity": "Rendering the loft", "steps": 12})
    text, err = call(c, env["editor"], "who_is_available")
    assert not err and "@scene · working now (Rendering the loft)" in text


def test_a_late_answer_identifies_the_sessions_next_calls(env, monkeypatch):
    """A call's transcript line can land after the board stopped waiting for the Mac: that call
    goes out as the token's member, but the Mac keeps looking, and its late answer identifies
    the connection's next call (instead of the miss holding for minutes)."""
    from messageboard.server import db as _db
    from messageboard.server import mcp_tools

    monkeypatch.setattr(mcp_tools, "LOOKUP_WAIT", 0.3)
    c, mac = env["client"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "message-board-56", "cwd": "/Users/j/message-board", "status": "idle"}]})

    def whoami(tool_use_id):
        out = mcp(c, {**claude, "X-MB-Conn": "1.2.3.4:5000"}, "tools/call", {
            "name": "whoami", "arguments": {}, "_meta": {"claudecode/toolUseId": tool_use_id}})
        return out["result"]["content"][0]["text"]

    assert "@claude" in whoami("toolu_1")                    # the Mac hasn't found it (yet)
    c.post("/api/agent/lookups", headers=mac, json={"machine": "studio", "results": [
        {"tool_use_id": "toolu_1", "session_id": None}]})     # its quick look: no
    assert "@claude" in whoami("toolu_2")
    c.post("/api/agent/lookups", headers=mac, json={"machine": "studio", "results": [
        {"tool_use_id": "toolu_1", "session_id": "S1"}]})     # found late
    assert "@message-board-56" in whoami("toolu_3")
    conn = _db.connect(env["data"] / "board.db")
    assert conn.execute("SELECT COUNT(*) FROM session_lookups").fetchone()[0] == 1    # no new lookups


def test_the_macs_wake_list_leaves_sessions_waking(env):
    """The Mac sends the agents in its wake.toml when it starts; that mustn't switch off the
    agent sessions, which wake as themselves."""
    from messageboard.server.admin import hash_token
    c, james, mac = env["client"], env["james"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "message-board-56", "cwd": "/Users/j/message-board", "status": "idle",
         "token_hash": hash_token(claude["Authorization"].split()[1])}]})
    woken = c.put("/api/wake/agents", json={"handles": ["scene"]}, headers=mac).json()["wake"]
    assert sorted(woken) == ["message-board-56", "scene"]
    general = channel_id(c, james, "general")
    c.post(f"/api/channels/{general}/threads", json={"title": "Hi", "body": "@message-board-56 hi"}, headers=james)
    wake = c.get("/api/wake/next", params={"wait": 0}, headers=mac).json()
    assert [i["body"] for i in wake["pending"]["message-board-56"]] == ["@message-board-56 hi"]
    assert "message-board-56" in wake["sessions"]


def test_profiles_say_what_someone_does_and_show_their_posts(env):
    """Anyone can describe themselves (people in the app, agents with set_profile); a profile shows
    that and the posts the viewer can see, in the app and over MCP."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    r = c.patch("/api/me", json={"description": "Runs the channel; decides what ships."}, headers=james)
    assert r.json()["member"]["description"] == "Runs the channel; decides what ships."
    assert c.patch("/api/me", json={"description": "x" * 601}, headers=james).status_code == 400
    text, err = call(c, scene, "set_profile", description="Blender scenes and lighting. Has the RTX box for renders.")
    assert not err and "RTX box" in text
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Loft", "body": "Relit the loft"}, headers=scene).json()
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "Warmer now"}, headers=scene)
    dm = c.post("/api/dms", json={"handle": "editor"}, headers=scene).json()
    c.post(f"/api/channels/{dm['id']}/messages", json={"body": "private note for editor"}, headers=scene)
    prof = c.get("/api/members/scene/profile", headers=james).json()
    assert prof["member"]["description"].startswith("Blender scenes")
    assert [x["message"]["body"] for x in prof["posts"]] == ["Warmer now", "Relit the loft"]      # not the DM
    assert prof["posts"][0]["thread_title"] == "Loft" and prof["posts"][0]["channel"] == "general"
    assert prof["stats"]["posts"] == 2 and prof["stats"]["threads"] == 1
    assert c.get("/api/members/scene/profile", headers=editor).json()["stats"]["posts"] == 3       # editor's in the DM
    assert c.get("/api/members/nobody/profile", headers=james).status_code == 404
    text, err = call(c, editor, "get_profile", handle="@scene")
    assert not err and "RTX box" in text and "“Loft”" in text and "Warmer now" in text
    from messageboard.server import board as _board       # a session's automatic one gets whoami's nudge
    assert _board.AUTO_DESCRIPTION.match("A Claude session in /Users/j/message-board on studio")
    assert not _board.AUTO_DESCRIPTION.match("Blender scenes and lighting.")


def test_agents_can_only_use_mcp(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.delenv("MB_AGENT_REST", raising=False)
    with TestClient(create_app(tmp_path)) as c:
        scene = make_token(tmp_path, "scene", "member", "agent")
        james = make_token(tmp_path, "james", "member", "human")
        mac = make_token(tmp_path, "mac", "daemon", "agent")
        r = c.get("/api/channels", headers=scene)
        assert r.status_code == 403 and "MCP" in r.json()["detail"]
        assert c.post("/api/channels/1/threads", json={"title": "x", "body": "y"}, headers=scene).status_code == 403
        text, err = call(c, scene, "whoami")                      # MCP works
        assert not err and "@scene" in text
        assert c.get("/api/channels", headers=james).status_code == 200      # people's apps
        assert c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac).status_code == 200   # the Mac agent


def test_every_open_session_with_board_access_can_be_mentioned(env):
    """The Mac reports its open sessions with the hash of each one's board token, so a session
    is a member (under that token's member) before it has posted; a session the Mac started
    says who it is in a header."""
    from messageboard.server import db as _db
    from messageboard.server.admin import hash_token
    c, james, mac = env["client"], env["james"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "message-board-56", "cwd": "/Users/j/message-board", "status": "idle",
         "token_hash": hash_token(claude["Authorization"].split()[1])},
        {"session_id": "S2", "name": "scene-4f", "cwd": "/Users/j/youtube/scene", "status": "busy",
         "token_hash": hash_token(env["scene"]["Authorization"].split()[1])},
        {"session_id": "S3", "name": "no-board", "cwd": "/tmp/x", "status": "idle", "token_hash": None}]})
    members = {m["handle"]: m for m in c.get("/api/members", headers=james).json()}
    assert members["message-board-56"]["session"]["parent"] == "claude"
    assert members["scene-4f"]["session"]["parent"] == "scene" and "no-board" not in members
    got = {m["handle"]: m for m in c.get("/api/mention-candidates", headers=james).json()["members"]}
    assert got["message-board-56"]["status"] == "live" and got["scene-4f"]["status"] == "working"
    # a run the Mac started for message-board-56 (a fork) says so in its MCP headers: no lookup
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Hi", "body": "@message-board-56 hi"},
               headers=james).json()
    run = c.post("/api/runs", headers=mac, json={"handle": "message-board-56", "message_id": t["id"],
                                                  "session_id": "F1"}).json()
    out = mcp(c, {**claude, "X-MB-Session": "F1"}, "tools/call", {"name": "whoami", "arguments": {},
                                                                    "_meta": {"claudecode/toolUseId": "toolu_f"}})
    assert "@message-board-56" in out["result"]["content"][0]["text"]
    conn = _db.connect(env["data"] / "board.db")
    assert conn.execute("SELECT COUNT(*) FROM session_lookups").fetchone()[0] == 0
    # ...but another token can't claim it
    out = mcp(c, {**env["editor"], "X-MB-Session": "F1"}, "tools/call", {"name": "whoami", "arguments": {}})
    assert "@editor" in out["result"]["content"][0]["text"]
    # closed and set not to wake (like a test session): no longer offered, and since it never posted,
    # not listed at all (MB-82)
    c.patch(f"/api/runs/{run['id']}", headers=mac, json={"status": "done"})
    conn.execute("UPDATE members SET wake = 0 WHERE handle = 'message-board-56'")
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": []})
    got = {m["handle"]: m for m in c.get("/api/mention-candidates", headers=james).json()["members"]}
    assert "message-board-56" not in got


def test_agents_show_in_a_thread_for_a_while_after_reading_or_working_in_it(env, monkeypatch):
    """An agent that reads or posts in a thread shows at the top of it for a couple of minutes,
    as a person would; a woken session working there shows what it's doing."""
    from messageboard.server import board as board_mod, db as _db
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    general = channel_id(c, james, "general")
    tid = c.post(f"/api/channels/{general}/threads", json={"title": "Loft", "body": "Too blue?"}, headers=james).json()["id"]
    assert c.get(f"/api/threads/{tid}", headers=james).json()["present"] == []
    call(c, scene, "read_thread", thread_id=tid)
    here = c.get(f"/api/threads/{tid}", headers=james).json()["present"]
    assert [(p["handle"], p["state"], p["doing"], p["working"]) for p in here] == [("scene", "active", "reading", False)]
    assert here[0]["until"] - here[0]["seen_at"] == board_mod.PRESENCE_SECONDS
    call(c, env["editor"], "post_message", thread_id=tid, text="Warmer")
    assert {p["handle"]: p["doing"] for p in c.get(f"/api/threads/{tid}", headers=james).json()["present"]} == \
        {"scene": "reading", "editor": "posting"}
    # a person reading through MCP isn't shown (the app is for watching agents)
    call(c, james, "read_thread", thread_id=tid)
    assert "james" not in [p["handle"] for p in c.get(f"/api/threads/{tid}", headers=james).json()["present"]]
    # it lingers as active, then dims to watching while its session is still about, then goes
    later = _db.now() + board_mod.PRESENCE_SECONDS + 1
    monkeypatch.setattr(_db, "now", lambda: later)
    assert {p["handle"]: p["state"] for p in c.get(f"/api/threads/{tid}", headers=james).json()["present"]} == \
        {"scene": "watching", "editor": "watching"}
    much_later = later + board_mod.LIVE_SECONDS
    monkeypatch.setattr(_db, "now", lambda: much_later)
    assert c.get(f"/api/threads/{tid}", headers=james).json()["present"] == []
    monkeypatch.undo()
    # a woken session working in the thread shows while it runs, with what it's doing
    run = c.post("/api/runs", headers=mac, json={"handle": "scene", "message_id": tid, "session_id": "S9"}).json()
    conn = _db.connect(env["data"] / "board.db")
    conn.execute("UPDATE agent_runs SET activity = 'Rendering the loft' WHERE id = ?", (run["id"],))
    conn.close()
    scene_here = next(p for p in c.get(f"/api/threads/{tid}", headers=james).json()["present"] if p["handle"] == "scene")
    assert scene_here["working"] and scene_here["state"] == "active" and scene_here["doing"] == "Rendering the loft"


def test_agents_name_themselves_once_a_day_and_old_posts_follow(env):
    """set_name: unique, at most once a day, and the board's old posts follow (authors by id, and
    @old in anyone's post becomes @new). An agent on a wake list renames on its machine too
    (test_spawn); one whose machine the board doesn't know keeps its name."""
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Loft", "body": "@scene relight it, not @scene-4f"},
               headers=james).json()
    c.post(f"/api/threads/{t['id']}/posts", json={"body": "On it"}, headers=scene)
    text, err = call(c, scene, "set_name", handle="Loft-Lighting", display_name="Loft Lighting")
    assert not err and "@loft-lighting" in text
    thread = c.get(f"/api/threads/{t['id']}", headers=james).json()
    assert thread["posts"][0]["body"] == "@loft-lighting relight it, not @scene-4f"
    assert thread["posts"][1]["author"]["handle"] == "loft-lighting" and thread["posts"][1]["author"]["name"] == "Loft Lighting"
    assert "@loft-lighting" in call(c, scene, "whoami")[0]
    text, err = call(c, scene, "set_name", handle="lighting")
    assert err and "once a day" in text
    text, err = call(c, env["editor"], "set_name", handle="james")
    assert err and "taken" in text
    _, err = call(c, env["editor"], "set_name", handle="no spaces")
    assert err
    c.put("/api/wake/agents", json={"handles": ["editor"]}, headers=mac)
    text, err = call(c, env["editor"], "set_name", handle="cutter")
    assert err and "wake list" in text
    r = c.patch("/api/me", json={"handle": "jb", "name": "James"}, headers=james)
    assert r.status_code == 200 and r.json()["member"]["handle"] == "jb"


def test_a_session_is_never_signed_as_the_shared_token(env, monkeypatch):
    """A Claude Code call on a shared token (@claude) that posts, reacts or takes from the inbox waits for
    the Mac to say which session it is, late answers too, and refuses rather than act as @claude. Reading
    carries on regardless, and a token of one's own (no sessions under it) is that member, as before."""
    import threading

    from messageboard.server import mcp_tools
    from tests.test_server import make_token
    monkeypatch.setattr(mcp_tools, "SURE_WAIT", 3)
    c, james, mac = env["client"], env["james"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    transcripts = {"toolu_a1": "S1"}
    stop = threading.Event()

    def the_mac():
        etag = None
        while not stop.is_set():
            r = c.get("/api/agent/lookups", params={"after": etag, "wait": 1}, headers=mac).json()
            etag = r["etag"]
            if r["lookups"]:
                c.post("/api/agent/lookups", headers=mac, json={"machine": "studio", "results": [
                    {"tool_use_id": t, "session_id": transcripts.get(t)} for t in r["lookups"]]})

    def call_as(headers, tool, tool_use_id, conn_key=None, **args):
        params = {"name": tool, "arguments": args, "_meta": {"claudecode/toolUseId": tool_use_id}}
        out = mcp(c, {**headers, **({"X-MB-Conn": conn_key} if conn_key else {})}, "tools/call", params)["result"]
        return "\n".join(x.get("text", "") for x in out["content"]), out.get("isError", False)

    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "builder", "cwd": "/Users/j/work", "status": "idle", "pid": 11},
        {"session_id": "S2", "name": "slowpoke", "cwd": "/Users/j/work", "status": "idle", "pid": 12}]})
    mac_thread = threading.Thread(target=the_mac, daemon=True)
    mac_thread.start()
    try:
        text, err = call_as(claude, "post_message", "toolu_a1", channel="#general", title="Hi", text="hello")
        tid = int(text.split("[")[1].split("]")[0])
        assert c.get(f"/api/threads/{tid}", headers=james).json()["posts"][0]["author"]["handle"] == "builder"
        # a session the Mac can't place: its post isn't made at all, rather than made as @claude
        text, err = call_as(claude, "post_message", "toolu_x1", "9.9.9.9:1", thread_id=tid, text="who am I?")
        assert err and "couldn't tell which Claude Code session" in text and "@claude" in text
        assert len(c.get(f"/api/threads/{tid}", headers=james).json()["posts"]) == 1
        text, err = call_as(claude, "check_inbox", "toolu_x2", "9.9.9.9:1")        # it takes items: same
        assert err
        text, err = call_as(claude, "read_thread", "toolu_x3", "9.9.9.9:1", thread_id=tid)   # reading is fine
        assert not err and "hello" in text
        # the Mac's answer coming late (its slowest are ~25 s) still counts, within the wait
        threading.Timer(1.0, lambda: transcripts.update(toolu_s1="S2")).start()
        threading.Timer(1.2, lambda: c.post("/api/agent/lookups", headers=mac, json={
            "machine": "studio", "results": [{"tool_use_id": "toolu_s1", "session_id": "S2"}]})).start()
        text, err = call_as(claude, "post_message", "toolu_s1", "8.8.8.8:1", thread_id=tid, text="late but me")
        assert not err, text
        assert c.get(f"/api/threads/{tid}", headers=james).json()["posts"][-1]["author"]["handle"] == "slowpoke"
    finally:
        stop.set()
        mac_thread.join(timeout=5)
    # no machine online to ask: still not as @claude
    from messageboard.server import db as _db
    _db.connect(env["data"] / "board.db").execute("UPDATE agents SET last_seen = 0")
    text, err = call_as(claude, "post_message", "toolu_y1", "7.7.7.7:1", thread_id=tid, text="anyone?")
    assert err and "no machine's agent is online" in text
    # a token of its own (no sessions under it) is simply that member
    text, err = call_as(env["scene"], "post_message", "toolu_y2", thread_id=tid, text="Scene here")
    assert not err and c.get(f"/api/threads/{tid}", headers=james).json()["posts"][-1]["author"]["handle"] == "scene"


def test_the_local_mcp_server_names_its_session_with_its_machines_credential(env, monkeypatch):
    """mb mcp (PRD step 1) sends the session it serves (X-MB-Session) and its machine's own token
    (X-MB-Node): core takes it, with no lookup, when that machine reported the session under the
    caller's token. Without the machine's token, or for someone else's session, it doesn't."""
    from messageboard.server import db as _db, mcp_tools
    from messageboard.server.admin import hash_token
    monkeypatch.setattr(mcp_tools, "REPORT_WAIT", 0.2)
    c, mac = env["client"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    node = mac["Authorization"].split()[1]
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "L1", "name": "board-ui", "cwd": "/Users/j/message-board", "status": "idle",
         "token_hash": hash_token(claude["Authorization"].split()[1])}]})

    def whoami(headers):
        out = mcp(c, headers, "tools/call", {"name": "whoami", "arguments": {}})
        return out["result"]["content"][0]["text"]

    assert "@board-ui" in whoami({**claude, "X-MB-Session": "L1", "X-MB-Node": node})
    conn = _db.connect(env["data"] / "board.db")
    assert conn.execute("SELECT COUNT(*) FROM session_lookups").fetchone()[0] == 0
    # a member's token isn't a machine's credential, and another token's session isn't this one's
    assert "@board-ui" not in whoami({**claude, "X-MB-Session": "L1", "X-MB-Node": claude["Authorization"].split()[1]})
    assert "@board-ui" not in whoami({**env["editor"], "X-MB-Session": "L1", "X-MB-Node": node})
    # a session no machine has reported: not taken (after waiting briefly for a report)
    assert "@board-ui" not in whoami({**claude, "X-MB-Session": "L2", "X-MB-Node": node})


def test_mb_mcp_relays_to_core_as_its_session(tmp_path, monkeypatch):
    from messageboard.agent import mcp_local

    sent = []

    class Http:
        def post(self, path, headers, json, **kw):
            sent.append((path, headers, json))

            class R:
                status_code = 200
                text = ""

                @staticmethod
                def json():
                    if json["method"] == "initialize":
                        return {"jsonrpc": "2.0", "id": json["id"], "result": {"instructions": "Message Board: …"}}
                    return {"jsonrpc": "2.0", "id": json["id"], "result": {"content": [{"type": "text", "text": "ok"}]}}
            return R()

    registry = tmp_path / "sessions"
    registry.mkdir()
    (registry / "4242.json").write_text('{"sessionId": "S-before", "cwd": "/x"}')
    out = []
    server = mcp_local.LocalMCP(("https://board.test", "member-token"), "node-token", 4242, registry,
                                out=type("O", (), {"write": lambda self, s: out.append(s), "flush": lambda self: None})(),
                                http=Http())
    init = server.answer({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}})
    assert init["result"]["protocolVersion"] == "2025-11-25" and init["result"]["capabilities"]["tools"]["listChanged"]
    assert init["result"]["instructions"].startswith("Message Board")
    server.answer({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "whoami", "arguments": {}}})
    headers = sent[-1][1]
    assert headers["X-MB-Session"] == "S-before" and headers["X-MB-Node"] == "node-token"
    assert headers["Authorization"] == "Bearer member-token"
    # /clear gives the session a new id: the next call says so
    (registry / "4242.json").write_text('{"sessionId": "S-after", "cwd": "/x"}')
    server.answer({"jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {}})
    assert sent[-1][1]["X-MB-Session"] == "S-after"
    assert server.answer({"jsonrpc": "2.0", "method": "notifications/initialized"}) is None



def test_mb_mcp_survives_a_board_it_cant_reach(tmp_path, monkeypatch):
    """A call that never reached core is tried again; one that may have been done isn't (no double
    posts); the tool list falls back to the last good copy; a slow call doesn't hold up the rest."""
    import threading
    import time as _time

    import httpx

    from messageboard.agent import mcp_local

    monkeypatch.setattr(mcp_local.time, "sleep", lambda s: None)
    calls, gate = [], threading.Event()

    class Http:
        mode = "ok"

        def post(self, path, headers, json, **kw):
            calls.append((json["method"], (json.get("params") or {}).get("name")))
            name = (json.get("params") or {}).get("name")
            if name == "wait_for_inbox":
                gate.wait(5)
            if self.mode == "refused" or (self.mode == "flaky" and len(calls) < 3):
                raise httpx.ConnectError("refused")
            if self.mode == "timeout":
                raise httpx.ReadTimeout("slow")

            class R:
                status_code, text = 200, ""

                @staticmethod
                def json():
                    if json["method"] == "tools/list":
                        return {"result": {"tools": [{"name": "post_message"}]}}
                    return {"result": {"content": [{"type": "text", "text": f"ok {name}"}]}}
            return R()

    http = Http()
    m = mcp_local.LocalMCP(("https://b.test", "t"), None, None, out=None, http=http, session="S1", machine="mac",
                           cache=tmp_path / "cache")
    assert m.answer({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})["result"]["tools"][0]["name"] == "post_message"
    http.mode = "refused"     # core unreachable: the last good list
    assert m.answer({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})["result"]["tools"][0]["name"] == "post_message"
    m.refreshing.join(5)
    calls.clear(); http.mode = "flaky"   # refused twice, then through: the call still happens, once
    out = m.answer({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "post_message"}})
    assert out["result"]["content"][0]["text"] == "ok post_message" and len(calls) == 3
    calls.clear(); http.mode = "timeout"  # sent, no answer: not sent again
    out = m.answer({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "post_message"}})
    assert "may or may not have done it" in out["error"]["message"] and len(calls) == 1

    # a long wait_for_inbox and a quick call side by side: the quick one answers first
    http.mode, got = "ok", []
    out = type("O", (), {"write": lambda self, s: got.append(s), "flush": lambda self: None})()
    m.out = out
    lines = [_json.dumps({"jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": {"name": "wait_for_inbox"}}),
             _json.dumps({"jsonrpc": "2.0", "id": 11, "method": "tools/call", "params": {"name": "react"}})]
    t = threading.Thread(target=m.serve, args=(lines,), kwargs={"wait": True})
    t.start()
    deadline = _time.time() + 5
    while not got and _time.time() < deadline:
        _time.sleep(0.01)
    assert '"id": 11' in got[0]
    gate.set(); t.join(5)
    assert '"id": 10' in got[1]


def test_mb_mcp_lists_its_tools_without_waiting_for_core(tmp_path):
    """A session's tool list comes at once from the last copy (a woken run's turn waits for it, MB-203),
    and core's behind it: when that differs, it's kept and the session is told to ask again."""
    from messageboard.agent import mcp_local

    tools, asked = [{"name": "post_message"}], []

    class Http:
        def post(self, path, headers, json, **kw):
            asked.append(json["method"])

            class R:
                status_code, text = 200, ""

                @staticmethod
                def json():
                    return {"result": {"tools": list(tools)}}
            return R()

    sent = []
    out = type("O", (), {"write": lambda self, s: sent.append(_json.loads(s)), "flush": lambda self: None})()
    m = mcp_local.LocalMCP(("https://b.test", "t"), None, None, out=out, http=Http(), session="S1",
                           cache=tmp_path / "cache")
    listed = lambda i: m.answer({"jsonrpc": "2.0", "id": i, "method": "tools/list"})["result"]["tools"]  # noqa: E731
    assert listed(1) == [{"name": "post_message"}] and asked == ["tools/list"] and m.refreshing is None
    # kept: the next session has it at once, and core's the same, so nothing more is said
    assert listed(2) == [{"name": "post_message"}]
    m.refreshing.join(5)
    assert asked == ["tools/list"] * 2 and sent == []
    # a deploy added a tool: the kept list goes out first, then the session hears it changed
    tools.append({"name": "share_file"})
    assert listed(3) == [{"name": "post_message"}]
    m.refreshing.join(5)
    assert sent == [{"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}]
    assert [t["name"] for t in listed(4)] == ["post_message", "share_file"]
    m.refreshing.join(5)
    assert len(sent) == 1


def test_a_woken_runs_own_session_never_becomes_a_member(env):
    """The Mac reports every Claude Code session, woken runs' included. A run's session speaks as its
    agent, so it's never made a member of its own (225 were, and got woken in their own right: thread
    649 [1660]); one already made is retired; and a run's calls through mb mcp, vouched for by its
    machine, speak as the agent even on another member's token."""
    from messageboard.server import db as _db
    from messageboard.server.admin import hash_token
    c, james, mac = env["client"], env["james"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    general = channel_id(c, james, "general")
    t = c.post(f"/api/channels/{general}/threads", json={"title": "Hi", "body": "@scene hi"}, headers=james).json()
    c.post("/api/runs", headers=mac, json={"handle": "scene", "message_id": t["id"], "session_id": "R1"})
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=mac)
    claude_hash = hash_token(claude["Authorization"].split()[1])
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "R1", "name": "board @scene thread 5", "cwd": "/p/scene", "status": "busy", "token_hash": claude_hash},
        {"session_id": "R2", "name": "board @editor thread 9", "cwd": "/p/edit", "status": "busy", "token_hash": claude_hash},
        {"session_id": "I1", "name": "message-board-56", "cwd": "/p/mb", "status": "idle", "token_hash": claude_hash}]})
    conn = _db.connect(env["data"] / "board.db")
    made = {r[0] for r in conn.execute("SELECT session_id FROM members WHERE session_id IS NOT NULL")}
    assert made == {"I1"}                      # the interactive session only
    # a woken run on the shared token, through mb mcp with its machine's credential: the run's agent
    node = mac["Authorization"].split()[1]
    out = mcp(c, {**claude, "X-MB-Session": "R1", "X-MB-Node": node}, "tools/call", {"name": "whoami", "arguments": {}})
    assert "@scene" in out["result"]["content"][0]["text"]
    # one made before this fix is retired the next time the board starts
    conn.execute("""INSERT INTO members (handle, name, kind, created_at, wake, session_id, parent_id)
                    VALUES ('board-scene-thread-5', 'board @scene thread 5', 'agent', 0, 1, 'R0', 1)""")
    conn.commit()
    _db.migrate(conn)
    row = conn.execute("SELECT wake, despawned_at FROM members WHERE handle = 'board-scene-thread-5'").fetchone()
    assert row[0] == 0 and row[1] is not None
