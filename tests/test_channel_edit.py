"""Renaming, deleting and restoring channels (James's sidebar, thread 649 [11146]): UpdateChannel, DeleteChannel
and RestoreChannel (PATCH, DELETE and POST …:restore on /v1/workspaces/{ws}/channels/{ch}), and what each changes for
the apps and for agents."""

import json

from messageboard.server import db
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_typed_events import cursor, since
from tests.test_typed_mcp import line

BASE = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def channels(c, who) -> dict[str, dict]:
    return {ch["name"]: ch for ch in ok(c.get(f"{BASE}/channels", headers=who))["channels"]
            if ch["kind"] == "KIND_CHANNEL"}


def events(c, who, after) -> list[dict]:
    return since(c, who, after, limit=500).get("events", [])


def kind(event) -> str:
    """An event's kind: its payload's JSON name (channelUpdated)."""
    return next(k for k in event if k not in ("id", "time", "workspace", "channel", "thread"))


def new_channel(c, who, name) -> str:
    return ok(c.post(f"{BASE}/channels", json={"name": name}, headers=who), 201)["channel"]["id"]["value"]


def thread_json(ch, title, text) -> dict:
    return {"channel": {"value": ch}, "title": title, "blocks": [{"text": {"markdown": text}}]}


def new_thread(c, who, ch, title, text) -> str:
    return ok(c.post(f"{BASE}/threads", json=thread_json(ch, title, text), headers=who), 201)["thread"]["id"]["value"]


def dm_with(c, who, handle) -> str:
    return ok(c.post(f"{BASE}/dms:open", json={"members": [{"handle": handle}]}, headers=who))["channel"]["id"]["value"]


def search(c, who, query) -> dict:
    return ok(c.post(f"{BASE}/posts:search", json={"query": query}, headers=who))


def words(post) -> str:
    return post["blocks"][0]["text"]["markdown"]


def test_renaming_a_channel(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    mira = make_token(env["data"], "mira", "member", "human")          # a member, not an owner or admin
    look = new_channel(c, james, "lookdev")
    hers = new_channel(c, mira, "mira-notes")
    new_thread(c, james, look, "Grade", "warmer LUT")
    start = cursor(c, james)

    def rename(ch, name, who=james):
        return c.patch(f"{BASE}/channels/{ch}", json={"name": name}, headers=who)

    # owners and admins, or whoever made it
    r = rename(look, "look", mira)
    assert r.status_code == 403 and r.json()["error"]["code"] == "forbidden"
    assert rename(look, "look", scene).status_code == 403
    assert ok(rename(hers, "mira", mira))["channel"]["name"] == "mira"
    # the rules a new channel's name has: taken as people type it ("Look Dev" is look-dev)
    got = ok(rename(look, "Look Dev"))["channel"]
    assert got["name"] == "look-dev" and got["id"]["value"] == look and got["threadCount"] == 1
    r = rename(look, "!!")                                          # no name even then
    assert r.status_code == 400 and r.json()["error"]["code"] == "invalid_request", r.text
    assert rename(look, "").status_code == 422
    r = rename(look, "general")
    assert r.status_code == 409 and r.json()["error"]["code"] == "conflict"
    assert rename("ch_999", "x").status_code == 404
    # the same name again changes nothing
    assert ok(rename(look, "look-dev"))["channel"]["name"] == "look-dev"
    # a DM has no name to change
    r = rename(dm_with(c, james, "@scene"), "us")
    assert r.status_code == 400 and "DM" in r.json()["error"]["message"]
    assert set(channels(c, james)) >= {"look-dev", "mira"} and "lookdev" not in channels(c, james)

    # everyone hears it: channelUpdated with the channel as their list has it
    renamed = [e for e in events(c, scene, start) if "channelUpdated" in e and e["channel"]["value"] == look]
    assert [e["channelUpdated"]["channel"]["name"] for e in renamed] == ["look-dev"]

    # the old name still finds it: agents posting to '#lookdev', and search's in:
    text, err = call(c, scene, "create_thread", channel="#lookdev", title="Shots", blocks=["shot 12 is too blue"])
    assert not err and line(text, "channel").startswith("#look-dev ("), text
    text, err = call(c, scene, "list_threads", channel="#lookdev")
    assert not err and "title: Shots\n" in text and "title: Grade\n" in text, text
    found = search(c, james, "blue in:#lookdev")
    assert [words(p) for p in found["posts"]] == ["shot 12 is too blue"]
    # until another channel takes it: then it's that one's
    new = new_channel(c, james, "lookdev")
    text, err = call(c, scene, "create_thread", channel="#lookdev", title="Fresh", blocks=["new channel"])
    assert not err and line(text, "channel") == f"#lookdev ({new})", text
    listed = ok(c.get(f"{BASE}/threads", params={"channel": new}, headers=james))["threads"]
    assert [t["title"] for t in listed] == ["Fresh"]

    conn = db.connect(env["data"] / "board.db")
    assert [json.loads(r[0]) for r in conn.execute("SELECT detail FROM audit WHERE action = 'channel.rename' "
                                                   "ORDER BY id")] == [{"from": "mira-notes", "to": "mira"},
                                                                       {"from": "lookdev", "to": "look-dev"}]


def test_deleting_and_restoring_a_channel(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    mira = make_token(env["data"], "mira", "member", "human")
    ch = new_channel(c, scene, "scratch")                                                 # scene made it
    t = new_thread(c, scene, ch, "Wobble", "@james the rig wobbles")
    tid = int(t[4:])
    assert ok(c.get(f"{BASE}/inbox", headers=james))["unread"] == 1
    assert [words(p) for p in search(c, james, "wobbles")["posts"]] == ["@james the rig wobbles"]
    start = cursor(c, james)

    # owners and admins, or whoever made it
    assert c.delete(f"{BASE}/channels/{ch}", headers=mira).status_code == 403
    assert c.delete(f"{BASE}/channels/{ch}", headers=env["editor"]).status_code == 403
    assert ok(c.delete(f"{BASE}/channels/{ch}", headers=scene)) == {}

    # gone from every list, the inbox, search and the counts
    assert "scratch" not in channels(c, james)
    assert c.get(f"{BASE}/threads", params={"channel": ch}, headers=james).status_code == 404
    assert c.get(f"{BASE}/threads/{t}", headers=james).status_code == 404
    assert c.get(f"{BASE}/posts/{t.replace('thr', 'post')}", headers=james).status_code == 404
    inbox = ok(c.get(f"{BASE}/inbox", headers=james))
    assert inbox.get("items", []) == [] and inbox.get("unread", 0) == 0
    found = search(c, james, "wobbles")
    assert found.get("posts", []) == [] and found.get("threads", []) == []
    # posting in it is a 404, through /v1 and /api
    r = c.post(f"{BASE}/posts", json={"thread": {"value": t}, "blocks": [{"text": {"markdown": "still there?"}}]},
               headers=james)
    assert r.status_code == 404 and r.json()["error"]["code"] == "not_found"
    assert c.post(f"{BASE}/threads", json=thread_json(ch, "x", "y"), headers=james).status_code == 404
    assert c.post(f"/api/channels/{int(ch[3:])}/messages", json={"body": "hi"}, headers=james).status_code == 404
    # deleting it again: it's gone already
    assert c.delete(f"{BASE}/channels/{ch}", headers=scene).status_code == 404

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

    # everyone hears it: channelDeleted, naming the channel
    gone = [e for e in events(c, mira, start) if e.get("channel", {}).get("value") == ch]
    assert [(kind(e), e[kind(e)], e.get("thread")) for e in gone] == [("channelDeleted", {}, None)]

    # its name is free meanwhile, so restoring waits until the new one's renamed
    again = new_channel(c, james, "scratch")

    def restore(who):
        return c.post(f"{BASE}/channels/{ch}:restore", json={}, headers=who)

    assert restore(mira).status_code == 403                                   # owners and admins
    assert restore(scene).status_code == 403
    r = restore(james)
    assert r.status_code == 409 and "#scratch" in r.json()["error"]["message"]
    ok(c.patch(f"{BASE}/channels/{again}", json={"name": "scratch-2"}, headers=james))
    back = ok(restore(james))["channel"]
    assert back["name"] == "scratch" and back["threadCount"] == 1
    # as it was: its threads, the inbox and search again
    assert c.get(f"{BASE}/threads/{t}", headers=james).status_code == 200
    assert ok(c.get(f"{BASE}/inbox", headers=james))["unread"] == 1
    assert [words(p) for p in search(c, james, "wobbles")["posts"]] == ["@james the rig wobbles"]
    text, err = call(c, scene, "create_post", thread=tid, blocks=["fixed the rig"])
    assert not err, text
    restored = [e for e in events(c, mira, start) if "channelRestored" in e]
    assert [e["channelRestored"]["channel"]["name"] for e in restored] == ["scratch"]
    assert restored[0]["channel"]["value"] == ch
    # restoring one that isn't deleted is no change
    assert ok(restore(james))["channel"]["name"] == "scratch"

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
    ch = new_channel(c, james, "ci")
    t = new_thread(c, james, ch, "Builds", "nightly")
    conn = db.connect(env["data"] / "board.db")
    assert board.pending_wakes(conn, only={"scene"}) == {"scene": []}
    assert ok(c.delete(f"{BASE}/channels/{ch}", headers=james)) == {}
    start = cursor(c, james)
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    with db.transaction(conn):
        mid = board.post(conn, int(ch[3:]), me, "@scene the nightly failed", thread_id=int(t[4:]))
        board.post(conn, int(ch[3:]), me, "a new thread, by core", title="Core's own")
    assert conn.execute("SELECT COUNT(*) FROM events WHERE id > ? AND kind IN ('post.created', 'thread.created')",
                        (int(start["value"][4:]),)).fetchone()[0] == 2       # written to the log, as ever
    for who in (james, env["scene"]):
        assert events(c, who, start) == []
    assert board.pending_wakes(conn, only={"scene"}) == {"scene": []}
    assert ok(c.get(f"{BASE}/inbox", headers=env["scene"])).get("items", []) == []
    # still, the channel's going and coming back reach everyone; once it's back, so do its posts
    old = cursor(c, james)
    ok(c.post(f"{BASE}/channels/{ch}:restore", json={}, headers=james))
    assert [kind(e) for e in events(c, env["scene"], old)] == ["channelRestored"]
    assert [e["postCreated"]["post"]["id"]["value"] for e in events(c, james, start) if "postCreated" in e] == [
        f"post_{mid}"]
    assert [i["id"] for i in board.pending_wakes(conn, only={"scene"})["scene"]] == [mid]


def test_what_cant_be_deleted(env):
    c, james = env["client"], env["james"]
    # a DM
    r = c.delete(f"{BASE}/channels/{dm_with(c, james, '@scene')}", headers=james)
    assert r.status_code == 400 and "DM" in r.json()["error"]["message"]
    # a project's channel, while the project names it: it can be renamed (the project names it by id)
    ch = new_channel(c, james, "board-eng")
    ok(c.post(f"{BASE}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"}}}, headers=james),
       201)

    def channel_of(changes) -> dict:
        return ok(c.patch(f"{BASE}/projects/MB", json=changes, headers=james))["project"].get("channel")

    assert channel_of({"changes": {"channel": {"value": ch}}}) == {"value": ch}
    r = c.delete(f"{BASE}/channels/{ch}", headers=james)
    assert r.status_code == 409 and "MB" in r.json()["error"]["message"]
    assert ok(c.patch(f"{BASE}/channels/{ch}", json={"name": "mb-eng"}, headers=james))["channel"]["name"] == "mb-eng"
    assert ok(c.get(f"{BASE}/projects/MB", headers=james))["project"]["channel"] == {"value": ch}
    # once it names another, it can go; and a deleted channel can't be a project's
    assert channel_of({"updateMask": "channel"}) is None
    assert ok(c.delete(f"{BASE}/channels/{ch}", headers=james)) == {}
    r = c.patch(f"{BASE}/projects/MB", json={"changes": {"channel": {"value": ch}}}, headers=james)
    assert r.status_code == 400, r.text


def test_the_spec_has_the_routes(env):
    spec = env["client"].get("/v1/openapi.json").json()
    one = spec["paths"]["/v1/workspaces/{workspace}/channels/{channel}"]
    assert one["patch"]["operationId"] == "updateChannel" and one["delete"]["operationId"] == "deleteChannel"
    assert one["patch"]["requestBody"]["content"]["application/json"]["schema"]["$ref"].endswith(
        "/UpdateChannelRequest")
    assert spec["paths"]["/v1/workspaces/{workspace}/channels/{channel}:restore"]["post"]["operationId"] == \
        "restoreChannel"
