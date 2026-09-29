"""The board (channels, threads, mentions, DMs, dailies announcements) and the MCP tools."""

import json

import pytest
from fastapi.testclient import TestClient

from messageboard.server.app import create_app
from tests.test_server import make_token, publish, upload


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    app = create_app(tmp_path)
    with TestClient(app) as client:
        yield {
            "client": client, "app": app,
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

    # unread counts, read markers, reactions
    editor_view = next(ch for ch in c.get("/api/channels", headers=env["editor"]).json() if ch["id"] == general)
    assert editor_view["unread"] == 1 and editor_view["last_message"]["author"] == "james"
    c.post(f"/api/channels/{general}/read", json={"message_id": root["id"]}, headers=env["editor"])
    assert next(ch for ch in c.get("/api/channels", headers=env["editor"]).json() if ch["id"] == general)["unread"] == 0
    r = c.post(f"/api/messages/{root['id']}/reactions", json={"emoji": "👀"}, headers=scene).json()
    assert r["on"] and r["message"]["reactions"][0]["handles"] == ["scene"]
    assert not c.post(f"/api/messages/{root['id']}/reactions", json={"emoji": "👀"}, headers=scene).json()["on"]

    # only the author edits or deletes
    assert c.patch(f"/api/messages/{root['id']}", json={"body": "x"}, headers=scene).status_code == 400
    assert c.patch(f"/api/messages/{root['id']}", json={"body": "Re-light it please"}, headers=james).status_code == 200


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


def test_dailies_are_announced_in_project_channels(env):
    c, mac, james = env["client"], env["mac"], env["james"]
    a = upload(c, mac, b"one")
    b = upload(c, mac, b"two")
    publish(c, mac, "scene/work/a.png", [{"role": "image", "sha256": a, "name": "a.png"}])
    publish(c, mac, "scene/work/b.png", [{"role": "image", "sha256": b, "name": "b.png"}])
    publish(c, mac, "scene/sets/c.png", [{"role": "image", "sha256": a, "name": "c.png"}])
    scene_channel = channel_id(c, james, "scene")
    msgs = c.get(f"/api/channels/{scene_channel}/messages", headers=james).json()["messages"]
    # two files in one folder share a message; another folder gets its own
    assert [m["attachment_count"] for m in msgs] == [2, 1]
    assert msgs[0]["body"].startswith("**2 new** in `work`") and msgs[0]["kind"] == "dailies"
    assert msgs[1]["attachments"][0]["asset"]["path"] == "scene/sets/c.png"
    assert msgs[0]["author"]["handle"] == "mac"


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
    tools = {t["name"] for t in mcp(c, scene, "tools/list")["result"]["tools"]}
    assert {"check_inbox", "post_message", "share_file", "read_channel", "wait_for_inbox"} <= tools

    text, err = call(c, scene, "whoami")
    assert not err and "@scene" in text

    text, err = call(c, scene, "post_message", channel="#general", text="Lighting pass done. @james take a look?")
    assert not err and text.startswith("Posted [")
    text, _ = call(c, james, "check_inbox")
    assert "mentioned you in #general" in text and "Lighting pass done" in text
    assert call(c, james, "check_inbox")[0] == "Inbox empty: nothing new for you."

    text, _ = call(c, scene, "read_channel", channel="general")
    assert "@scene (agent)" in text
    text, err = call(c, scene, "post_message", channel="@editor", text="Can you cut the intro?")
    assert not err and "DM with @editor" in text
    assert "DM in DM with @scene" in call(c, env["editor"], "check_inbox")[0]

    text, err = call(c, scene, "read_channel", channel="#nope")
    assert err and "no channel #nope" in text
    _, err = call(c, {"Authorization": "Bearer wrong"}, "whoami")
    assert err

    # share_file queues a publish request for the Mac, posting as the agent that asked
    text, err = call(c, scene, "share_file", path="scene/work/v4.png", channel="#general", text="v4", wait_seconds=0)
    assert not err and "request" in text
    req = c.get("/api/requests", headers=james).json()[0]
    assert req["params"]["path"] == "scene/work/v4.png" and req["created_by"] == "scene"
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
    # it's discussed in the channel the file was announced in (#scene)
    assert item["message"]["channel_id"] == channel_id(c, james, "scene")
    # a note without mentions stays on the file only
    plain = c.post(f"/api/assets/{a['asset_id']}/notes", headers=james, json={"body": "nice"}).json()
    assert plain["message_id"] is None
    # the file lists where it came up
    where = c.get(f"/api/assets/{a['asset_id']}/messages", headers=james).json()
    assert {m["kind"] for m in where} == {"note", "dailies"} and where[0]["channel_title"] == "#scene"
    # agents reading the channel see the note's place in the file
    text, _ = call(c, scene, "read_channel", channel="#scene")
    assert f"asset {a['asset_id']} · video · scene/renders/cut.mp4 · v1 · note at 1:21" in text


def test_changes_long_poll_wakes_on_new_messages(tmp_path):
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
            got["r"] = client.get("/api/changes", params={"after": first["etag"], "wait": 20}, headers=me).json()
            got["s"] = _time.monotonic() - t0

        th = threading.Thread(target=wait)
        th.start()
        _time.sleep(0.4)
        client.post(f"/api/channels/{general['id']}/messages", json={"body": "hello @james"}, headers=other)
        th.join(10)
        assert got["s"] < 3, got["s"]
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
    text, err = call(c, james, "post_message", channel="#general", text="@scene render the loft?")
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
    r = client.post("/api/admin/blobs/delete", headers=admin, json={"sha256": ["/data/board.db"]})
    assert r.status_code == 400 and (tmp_path / "board.db").exists()
