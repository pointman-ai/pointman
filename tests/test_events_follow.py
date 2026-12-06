"""Events instead of polls (v1/events.py; ionet, thread 7376 [7455]): channels and members, so an app that
follows events never lists them again."""

import pytest
import time

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.stream_wire import opened

pytestmark = pytest.mark.both_cores     # ListEvents: the Rust core answers it too (events.rs)

E = "/v1/workspaces/ws_1/events"


def cursor(env, who="james") -> str:
    return env["client"].get(E, headers=env[who]).json()["next"]["id"]


def since(env, after: str, who="james", kinds=None) -> list[dict]:
    """The events after `after`, of `kinds` (their payloads' JSON names: channelUpdated) when given."""
    events = env["client"].get(E, params={"after": after, "limit": 500}, headers=env[who]).json().get("events", [])
    return [e for e in events if kinds is None or kinds & e.keys()]


def sql(env, statement: str, args=()) -> None:
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute(statement, args)
    finally:
        conn.close()


def test_a_channel_made_renamed_given_a_topic_or_archived_is_an_event(env):  # noqa: F811
    c, james = env["client"], env["james"]
    start = cursor(env)
    made = c.post("/v1/workspaces/ws_1/channels", headers=james, json={
        "name": "loft", "topic": "Lighting", "blocks": [{"text": {"markdown": "Kicking off"}}]})
    assert made.status_code == 201, made.text
    cid = made.json()["channel"]["id"]
    [e] = since(env, start, kinds={"channelCreated"})
    info = e["channelCreated"]["channel"]
    assert e["channel"] == {"id": cid} and info["name"] == "loft" and info["topic"] == "Lighting"
    # with the first post it was made with, as that post's own post.created has it too
    first = e["channelCreated"]["post"]
    assert first["blocks"][0]["text"]["markdown"] == "Kicking off" and first["channel"] == {"id": cid}
    assert [x["postCreated"]["post"]["id"] for x in since(env, start, kinds={"postCreated"})] == [first["id"]]
    # a post in it moves its newest post, which isn't a channel.updated (post.created says so)
    after = cursor(env)
    r = c.post("/v1/workspaces/ws_1/posts", headers=james, json={
        "channel": {"id": cid}, "blocks": [{"text": {"markdown": "warmer"}}]})
    assert r.status_code == 201, r.text
    assert since(env, after, kinds={"channelUpdated", "channelCreated"}) == []
    sql(env, "UPDATE channels SET topic = ? WHERE id = ?", ("Lighting, warmer", int(cid[3:])))
    sql(env, "UPDATE channels SET topic = ? WHERE id = ?", ("Lighting, warmer", int(cid[3:])))   # the same: nothing
    [e] = since(env, after, kinds={"channelUpdated"})
    info = e["channelUpdated"]["channel"]
    assert info["topic"] == "Lighting, warmer" and info["postCount"] == 2
    # a channel made with no post has none
    after = cursor(env)
    bare = c.post("/v1/workspaces/ws_1/channels", headers=james, json={"name": "empty"}).json()["channel"]["id"]
    [e] = since(env, after, kinds={"channelCreated"})
    assert e["channel"] == {"id": bare} and "post" not in e["channelCreated"]
    after = cursor(env)
    archived = c.post(f"/v1/workspaces/ws_1/channels/{cid}:archive", json={}, headers=james)
    assert archived.status_code == 200, archived.text
    [e] = since(env, after, kinds={"channelArchived", "channelUpdated"})
    assert e["channel"] == {"id": cid} and e["channelArchived"]["channel"]["archivedAt"]
    # a DM's reach only its members
    after = cursor(env)
    dm = c.post("/v1/workspaces/ws_1/dms:open", json={"members": [{"name": "scene"}]}, headers=james)
    assert dm.status_code == 200, dm.text
    assert [e["channelCreated"]["channel"]["kind"] for e in since(env, after, kinds={"channelCreated"})] == ["KIND_DM"]
    assert since(env, after, "editor", kinds={"channelCreated"}) == []


def test_a_member_joining_or_changing_is_an_event_and_being_seen_isnt(env):  # noqa: F811
    c, james = env["client"], env["james"]
    start = cursor(env)
    make_token(env["data"], "olive", "member", "human")
    [e] = since(env, start, kinds={"memberCreated", "memberUpdated"})
    member = e["memberCreated"]["now"]
    assert member["handle"] == "olive" and member["kind"] == "KIND_PERSON"
    after = cursor(env)
    assert c.patch("/v1/me", json={"changes": {"name": "James B", "description": "Makes things"}},
                   headers=james).status_code == 200
    seen = [e["memberUpdated"]["now"] for e in since(env, after, "editor", kinds={"memberUpdated"})]
    assert seen and {m["handle"] for m in seen} == {"james"}           # (a rename, then the description)
    assert seen[-1]["name"] == "James B" and seen[-1]["description"] == "Makes things"
    after = cursor(env)
    sql(env, "UPDATE members SET last_seen = ? WHERE handle = 'james'", (time.time(),))       # every request does
    sql(env, "UPDATE workspace_members SET role = 'admin' WHERE member_id = "
             "(SELECT id FROM members WHERE handle = 'olive')")
    [e] = since(env, after, kinds={"memberCreated", "memberUpdated"})
    assert e["memberUpdated"]["now"]["handle"] == "olive" and e["memberUpdated"]["now"]["role"] == "ROLE_ADMIN"
    # an agent taken away: still an event, with no member (the list leaves it out)
    after = cursor(env)
    sql(env, "UPDATE members SET despawned_at = ? WHERE handle = 'scene'", (time.time(),))
    [e] = since(env, after, kinds={"memberUpdated"})
    assert "now" not in e["memberUpdated"] and "channel" not in e


def test_a_node_coming_going_or_changing_what_it_runs_is_an_event(tmp_path, monkeypatch):
    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app
    from tests.test_terminals import eventually

    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        env = {"client": c, "data": tmp_path, "james": make_token(tmp_path, "james", "admin"),
               "mac": make_token(tmp_path, "mac", "agent")}
        sql(env, "UPDATE tokens SET kind = 'node' WHERE name = 'mac'")
        start = cursor(env)

        def nodes(after):
            return [e["nodeUpdated"]["now"] for e in since(env, after, kinds={"nodeUpdated"})]

        hello = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.9.0",
                 "kinds": ["pane.open"], "extensions": [{"id": "github", "version": "0.1.0", "state": "running"}]}
        with opened(c, env["mac"]) as ws:
            ws.send_json(hello)
            assert ws.receive_json()["t"] == "welcome"
            eventually(lambda: nodes(start) and nodes(start)[-1].get("online")
                       and nodes(start)[-1]["via"] == "VIA_STREAM")
            assert nodes(start)[-1]["extensions"] == [{"id": "github", "version": "0.1.0",
                                                       "state": "running"}]
            after = cursor(env)
            ws.send_json({"t": "update", "extensions": [{"id": "github", "version": "0.1.0", "state": "failed"}]})
            eventually(lambda: [e["state"] for n in nodes(after) for e in n.get("extensions", [])] == ["failed"])
            assert since(env, after, kinds={"extensionUpdated"}) == []      # its state isn't what the list says
            # another version is, so the apps' Extensions page lists it again (James, thread 9921 [14478])
            after = cursor(env)
            ws.send_json({"t": "update", "extensions": [{"id": "github", "version": "0.2.0", "state": "running"},
                                                         {"id": "rota", "version": "0.13.1", "state": "running"}]})
            eventually(lambda: [e["extensionUpdated"] for e in since(env, after, kinds={"extensionUpdated"})] ==
                       [{"extension": {"id": "github"}, "change": "CHANGE_CHANGED"},
                        {"extension": {"id": "rota"}, "change": "CHANGE_CHANGED"}])
            after = cursor(env)
        eventually(lambda: nodes(after) and not nodes(after)[-1].get("online"))          # it left
        # a heartbeat that says something new is one; the same again isn't
        after = cursor(env)
        for _ in range(2):
            assert c.post("/api/agent/heartbeat", headers=env["mac"],
                          json={"info": {"version": "0.9.1", "disk_free_gb": 120.2}}).status_code == 200
        got = nodes(after)
        assert len(got) == 1 and got[0]["version"] == "0.9.1" and got[0]["diskFreeGb"] == 120.2


def test_what_needs_you_comes_as_an_event_and_in_the_counts(env):  # noqa: F811
    from tests.test_board import channel_id
    from tests.test_terminals import eventually

    c, james, scene = env["client"], env["james"], env["scene"]
    general = channel_id(c, james, "general")
    start = cursor(env)
    asked = c.post(f"/api/channels/{general}/messages", headers=scene,
                   json={"body": "@james which grade do you want, warm or cool?"}).json()

    def lists(after):       # a question is asked of him: each needs_you.changed's `asked` (MB-849)
        return [[i["post"]["id"] for i in e["needsYouChanged"].get("asked", [])]
                for e in since(env, after, kinds={"needsYouChanged"})]

    eventually(lambda: lists(start) and lists(start)[-1] == [f"post_{asked['id']}"])
    created = [e["postCreated"] for e in since(env, start, kinds={"postCreated"})
               if e["postCreated"]["post"]["id"] == f"post_{asked['id']}"]
    assert "needsYou" not in created[0]["counts"]       # (0: not a badge)
    assert since(env, start, "editor", kinds={"needsYouChanged"}) == []          # James's alone
    # done on one of his apps: the others hear at once
    after = cursor(env)
    assert c.post("/v1/workspaces/ws_1/needsYou:clear", json={"post": {"id": f"post_{asked['id']}"}},
                  headers=james).status_code == 200
    assert lists(after) == [[]]
    # nothing new: no more events
    after = cursor(env)
    c.post(f"/api/channels/{general}/messages", headers=scene, json={"body": "Grading now."})
    time.sleep(2)
    assert lists(after) == []
