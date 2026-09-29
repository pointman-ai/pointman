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
