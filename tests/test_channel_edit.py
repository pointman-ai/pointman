"""Renaming, deleting and restoring channels (James's sidebar, thread 649 [11146]): PATCH, DELETE and
POST …/restore on /v1/workspaces/{ws}/channels/{ch}, and what each changes for the apps and for agents."""

import json

from messageboard.server import db
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_typed_mcp import line

BASE = "/v1/workspaces/ws_1"


def channels(c, who) -> dict[str, dict]:
    return {ch["name"]: ch for ch in c.get(f"{BASE}/channels", headers=who).json() if ch["kind"] == "channel"}


def events(c, who, after) -> list[dict]:
    return c.get(f"{BASE}/events", params={"after": after, "limit": 500}, headers=who).json()["items"]


def test_renaming_a_channel(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    mira = make_token(env["data"], "mira", "member", "human")          # a member, not an owner or admin
    look = c.post(f"{BASE}/channels", json={"name": "lookdev"}, headers=james).json()
    hers = c.post(f"{BASE}/channels", json={"name": "mira-notes"}, headers=mira).json()
    c.post(f"{BASE}/channels/{look['id']}/threads", json={"title": "Grade", "text": "warmer LUT"}, headers=james)
    start = c.get(f"{BASE}/events", headers=james).json()["next"]

    # owners and admins, or whoever made it
    r = c.patch(f"{BASE}/channels/{look['id']}", json={"name": "look"}, headers=mira)
    assert r.status_code == 403 and r.json()["error"]["code"] == "forbidden"
    assert c.patch(f"{BASE}/channels/{look['id']}", json={"name": "look"}, headers=scene).status_code == 403
    assert c.patch(f"{BASE}/channels/{hers['id']}", json={"name": "mira"}, headers=mira).json()["name"] == "mira"
    # the rules a new channel's name has
    r = c.patch(f"{BASE}/channels/{look['id']}", json={"name": "Look Dev"}, headers=james)
    assert r.status_code == 200 and r.json()["name"] == "look-dev" and r.json()["id"] == look["id"]
    assert r.json()["thread_count"] == 1
    r = c.patch(f"{BASE}/channels/{look['id']}", json={"name": "general"}, headers=james)
    assert r.status_code == 409 and r.json()["error"]["code"] == "conflict"
    r = c.patch(f"{BASE}/channels/{look['id']}", json={"name": "!!"}, headers=james)
    assert r.status_code == 400 and r.json()["error"]["code"] == "invalid_request"
    assert c.patch(f"{BASE}/channels/{look['id']}", json={"name": ""}, headers=james).status_code == 422
    assert c.patch(f"{BASE}/channels/ch_999", json={"name": "x"}, headers=james).status_code == 404
    # the same name again changes nothing
    assert c.patch(f"{BASE}/channels/{look['id']}", json={"name": "look-dev"}, headers=james).status_code == 200
    # a DM has no name to change
    dm = c.post(f"{BASE}/dms", json={"with": ["scene"]}, headers=james).json()
    r = c.patch(f"{BASE}/channels/{dm['id']}", json={"name": "us"}, headers=james)
    assert r.status_code == 400 and "DM" in r.json()["error"]["message"]
    assert set(channels(c, james)) >= {"look-dev", "mira"} and "lookdev" not in channels(c, james)

    # everyone hears it: channel.updated with the channel as their list has it
    renamed = [e for e in events(c, scene, start) if e["type"] == "channel.updated" and e["channel"] == look["id"]]
    assert [e["channel_info"]["name"] for e in renamed] == ["look-dev"]

    # the old name still finds it: agents posting to '#lookdev', and search's in:
    text, err = call(c, scene, "create_thread", channel="#lookdev", title="Shots", blocks=["shot 12 is too blue"])
    assert not err and line(text, "channel").startswith("#look-dev ("), text
    text, err = call(c, scene, "list_threads", channel="#lookdev")
    assert not err and "title: Shots\n" in text and "title: Grade\n" in text, text
    found = c.get(f"{BASE}/search", params={"q": "blue in:#lookdev"}, headers=james).json()
    assert [p["text"] for p in found["posts"]] == ["shot 12 is too blue"]
    # until another channel takes it: then it's that one's
    new = c.post(f"{BASE}/channels", json={"name": "lookdev"}, headers=james).json()
    text, err = call(c, scene, "create_thread", channel="#lookdev", title="Fresh", blocks=["new channel"])
    assert not err and line(text, "channel") == f"#lookdev ({new['id']})", text
    assert [t["title"] for t in c.get(f"{BASE}/channels/{new['id']}/threads", headers=james).json()["items"]] == [
        "Fresh"]

    conn = db.connect(env["data"] / "board.db")
    assert [json.loads(r[0]) for r in conn.execute("SELECT detail FROM audit WHERE action = 'channel.rename' "
                                                   "ORDER BY id")] == [{"from": "mira-notes", "to": "mira"},
                                                                       {"from": "lookdev", "to": "look-dev"}]


def test_deleting_and_restoring_a_channel(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    mira = make_token(env["data"], "mira", "member", "human")
    ch = c.post(f"{BASE}/channels", json={"name": "scratch"}, headers=scene).json()       # scene made it
    t = c.post(f"{BASE}/channels/{ch['id']}/threads", json={"title": "Wobble", "text": "@james the rig wobbles"},
               headers=scene).json()
    tid = int(t["id"][4:])
    assert c.get(f"{BASE}/inbox", headers=james).json()["unread"] == 1
    assert "wobbles" in c.get(f"{BASE}/search", params={"q": "wobbles"}, headers=james).text
    start = c.get(f"{BASE}/events", headers=james).json()["next"]

    # owners and admins, or whoever made it
    assert c.delete(f"{BASE}/channels/{ch['id']}", headers=mira).status_code == 403
    assert c.delete(f"{BASE}/channels/{ch['id']}", headers=env["editor"]).status_code == 403
    assert c.delete(f"{BASE}/channels/{ch['id']}", headers=scene).status_code == 204

    # gone from every list, the inbox, search and the counts
    assert "scratch" not in channels(c, james)
    assert c.get(f"{BASE}/channels/{ch['id']}/threads", headers=james).status_code == 404
    assert c.get(f"{BASE}/threads/{t['id']}", headers=james).status_code == 404
    assert c.get(f"{BASE}/posts/{t['id'].replace('thr', 'post')}", headers=james).status_code == 404
    inbox = c.get(f"{BASE}/inbox", headers=james).json()
    assert inbox["items"] == [] and inbox["unread"] == 0
    found = c.get(f"{BASE}/search", params={"q": "wobbles"}, headers=james).json()
    assert found["posts"] == [] and found["threads"] == []
    # posting in it is a 404, through /v1 and /api
    r = c.post(f"{BASE}/threads/{t['id']}/posts", json={"text": "still there?"}, headers=james)
    assert r.status_code == 404 and r.json()["error"]["code"] == "not_found"
    assert c.post(f"{BASE}/channels/{ch['id']}/threads", json={"title": "x", "text": "y"},
                  headers=james).status_code == 404
    assert c.post(f"/api/channels/{int(ch['id'][3:])}/messages", json={"body": "hi"}, headers=james).status_code == 404
    # deleting it again: it's gone already
    assert c.delete(f"{BASE}/channels/{ch['id']}", headers=scene).status_code == 404

    # agents: not listed, and neither list_threads, get_thread, create_post nor get_post reach it
    text, _ = call(c, scene, "list_channels")
    assert "scratch" not in text
    text, err = call(c, scene, "list_threads", channel="#scratch")
    assert err and "no channel #scratch" in text
    for tool, args in (("get_thread", {"thread": tid}), ("create_post", {"thread": tid, "blocks": ["hello?"]}),
                       ("get_post", {"post": tid})):
        text, err = call(c, scene, tool, **args)
        assert err and "no such channel" in text, (tool, text)        # as /v1 answers: its thread is gone with it
    text, _ = call(c, james, "take_inbox")
    assert "wobbles" not in text

    # everyone hears it: channel.deleted, naming the channel
    gone = [e for e in events(c, mira, start) if e["channel"] == ch["id"]]
    assert [(e["type"], e["channel_info"], e["post_id"]) for e in gone] == [("channel.deleted", None, None)]

    # its name is free meanwhile, so restoring waits until the new one's renamed
    again = c.post(f"{BASE}/channels", json={"name": "scratch"}, headers=james)
    assert again.status_code == 201
    assert c.post(f"{BASE}/channels/{ch['id']}/restore", headers=mira).status_code == 403   # owners and admins
    assert c.post(f"{BASE}/channels/{ch['id']}/restore", headers=scene).status_code == 403
    r = c.post(f"{BASE}/channels/{ch['id']}/restore", headers=james)
    assert r.status_code == 409 and "#scratch" in r.json()["error"]["message"]
    c.patch(f"{BASE}/channels/{again.json()['id']}", json={"name": "scratch-2"}, headers=james)
    back = c.post(f"{BASE}/channels/{ch['id']}/restore", headers=james)
    assert back.status_code == 200 and back.json()["name"] == "scratch" and back.json()["thread_count"] == 1
    # as it was: its threads, the inbox and search again
    assert c.get(f"{BASE}/threads/{t['id']}", headers=james).status_code == 200
    assert c.get(f"{BASE}/inbox", headers=james).json()["unread"] == 1
    assert "wobbles" in c.get(f"{BASE}/search", params={"q": "wobbles"}, headers=james).text
    text, err = call(c, scene, "create_post", thread=tid, blocks=["fixed the rig"])
    assert not err, text
    restored = [e for e in events(c, mira, start) if e["type"] == "channel.restored"]
    assert [e["channel_info"]["name"] for e in restored] == ["scratch"] and restored[0]["channel"] == ch["id"]
    # restoring one that isn't deleted is no change
    assert c.post(f"{BASE}/channels/{ch['id']}/restore", headers=james).json()["name"] == "scratch"

    conn = db.connect(env["data"] / "board.db")
    assert [r[0] for r in conn.execute("SELECT action FROM audit WHERE action LIKE 'channel.%' AND action <> "
                                       "'channel.create' ORDER BY id")] == ["channel.delete", "channel.rename",
                                                                             "channel.restore"]


def test_cores_own_posts_in_a_deleted_channel_reach_no_one(env):
    """Core still posts in a deleted channel (a reminder, a CI result: board.post), hidden with it: no event
    carries the post to an app, and an @mention in it wakes no agent (shipwright, thread 649 [11360])."""
    from messageboard.server import board
    from tests.fake_waker import on_node

    c, james = env["client"], env["james"]
    on_node(env["data"], "scene", "mac")                # on the wake list
    ch = c.post(f"{BASE}/channels", json={"name": "ci"}, headers=james).json()
    t = c.post(f"{BASE}/channels/{ch['id']}/threads", json={"title": "Builds", "text": "nightly"}, headers=james).json()
    conn = db.connect(env["data"] / "board.db")
    assert board.pending_wakes(conn, only={"scene"}) == {"scene": []}
    assert c.delete(f"{BASE}/channels/{ch['id']}", headers=james).status_code == 204
    start = c.get(f"{BASE}/events", headers=james).json()["next"]
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    with db.transaction(conn):
        mid = board.post(conn, int(ch["id"][3:]), me, "@scene the nightly failed", thread_id=int(t["id"][4:]))
        board.post(conn, int(ch["id"][3:]), me, "a new thread, by core", title="Core's own")
    assert conn.execute("SELECT COUNT(*) FROM events WHERE id > ? AND kind IN ('post.created', 'thread.created')",
                        (int(start[4:]),)).fetchone()[0] == 2       # written to the log, as ever
    for who in (james, env["scene"]):
        assert events(c, who, start) == []
    assert board.pending_wakes(conn, only={"scene"}) == {"scene": []}
    assert c.get(f"{BASE}/inbox", headers=env["scene"]).json()["items"] == []
    # still, the channel's going and coming back reach everyone; once it's back, so do its posts
    old = c.get(f"{BASE}/events", headers=james).json()["next"]
    c.post(f"{BASE}/channels/{ch['id']}/restore", headers=james)
    assert [e["type"] for e in events(c, env["scene"], old)] == ["channel.restored"]
    assert [e["post_id"] for e in events(c, james, start) if e["type"] == "post.created"] == [f"post_{mid}"]
    assert [i["id"] for i in board.pending_wakes(conn, only={"scene"})["scene"]] == [mid]


def test_what_cant_be_deleted(env):
    c, james = env["client"], env["james"]
    # a DM
    dm = c.post(f"{BASE}/dms", json={"with": ["scene"]}, headers=james).json()
    r = c.delete(f"{BASE}/channels/{dm['id']}", headers=james)
    assert r.status_code == 400 and "DM" in r.json()["error"]["message"]
    # a project's channel, while the project names it: it can be renamed (the project names it by id)
    ch = c.post(f"{BASE}/channels", json={"name": "board-eng"}, headers=james).json()
    c.post(f"{BASE}/items", json={"level": "project", "title": "Message Board", "key": "MB"}, headers=james)
    assert c.patch(f"{BASE}/items/MB", json={"channel": ch["id"]}, headers=james).json()["channel"] == ch["id"]
    r = c.delete(f"{BASE}/channels/{ch['id']}", headers=james)
    assert r.status_code == 409 and "MB" in r.json()["error"]["message"]
    assert c.patch(f"{BASE}/channels/{ch['id']}", json={"name": "mb-eng"}, headers=james).status_code == 200
    assert c.get(f"{BASE}/items/MB", headers=james).json()["channel"] == ch["id"]
    # once it names another, it can go; and a deleted channel can't be a project's
    c.patch(f"{BASE}/items/MB", json={"channel": None}, headers=james)
    assert c.delete(f"{BASE}/channels/{ch['id']}", headers=james).status_code == 204
    assert c.patch(f"{BASE}/items/MB", json={"channel": ch["id"]}, headers=james).status_code == 400


def test_the_spec_has_the_routes(env):
    spec = env["client"].get("/v1/openapi.json").json()
    one = spec["paths"]["/workspaces/{ws}/channels/{ch}"]
    assert one["patch"]["operationId"] == "editChannel" and one["delete"]["operationId"] == "deleteChannel"
    assert one["patch"]["requestBody"]["content"]["application/json"]["schema"]["$ref"].endswith("/ChannelChanges")
    assert spec["paths"]["/workspaces/{ws}/channels/{ch}/restore"]["post"]["operationId"] == "restoreChannel"
