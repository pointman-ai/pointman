"""Attention's calls from attention_service.proto (TYPES-5, docs/dev/types.md): your inbox, unread mentions, read
states, Needs you and its records, the side threads you follow and the visits the apps log, through the routes core
builds under /next. Each answers what today's /v1 route does, as the .proto's messages with what they link beside
them, and refuses what /v1 refuses, plus what the .proto's rules and callers do."""

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_needs import BUILD, bind, report
from tests.test_server import make_token
from tests.test_v1 import general_id, machine_ref, new_post, new_thread

V1 = "/v1/workspaces/ws_1"
NEXT = "/v1/workspaces/ws_1"


def general(c, who) -> str:
    return general_id(c, who)


def thread(c, who, text, title="Types") -> tuple[str, str]:
    """A new thread in #general: its id and its first post's."""
    thr = new_thread(c, who, title, text)["id"]
    first = ok(c.get(f"{NEXT}/posts", params={"thread": thr}, headers=who))["posts"][0]["id"]
    return thr, first


def post(c, who, thr, text, **more) -> str:
    return new_post(c, who, thr, text, **more)["id"]


def ok(r, status=200):
    assert r.status_code == status, r.text
    return r.json()


def test_the_inbox_and_its_read_state(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr, first = thread(c, james, "Release 50 is live @scene")
    second = post(c, james, thr, "And the nodes @scene")
    got = ok(c.get(f"{NEXT}/inbox", headers=scene))
    # newest first, each saying why, as typed posts
    assert [i["post"]["id"] for i in got["items"]] == [second, first]
    item = got["items"][1]
    assert (item["why"], item["unread"], item["alert"]) == ("WHY_MENTION", True, True)
    assert item["post"]["blocks"][0]["text"]["markdown"] == "Release 50 is live @scene"
    assert got["unread"] == 2
    # the thread's title and the pills of the author and whom the posts @mention come once each, beside the posts
    assert got["linked"]["threads"] == [{"id": thr, "title": "Types", "channel": {"id": general(c, james), "name": "general"}}]
    author, mentioned = got["linked"]["members"]
    assert (author["handle"], author["kind"], mentioned["handle"]) == ("james", "KIND_PERSON", "scene")
    # paged as /v1 pages it, and only what's arrived since a time
    one = ok(c.get(f"{NEXT}/inbox", params={"limit": 1}, headers=scene))
    assert [i["post"]["id"] for i in one["items"]] == [second] and one["page"]["next"]
    rest = ok(c.get(f"{NEXT}/inbox", params={"limit": 1, "after": one["page"]["next"]}, headers=scene))
    assert [i["post"]["id"] for i in rest["items"]] == [first]
    assert ok(c.get(f"{NEXT}/inbox", params={"since": "2099-01-01T00:00:00Z"}, headers=scene)).get("items", []) == []
    # seen up to the newest: nothing unread
    state = ok(c.patch(f"{NEXT}/inbox/readState", json={"through": {"id": second}}, headers=scene))
    assert state == {"readState": {"through": {"id": second}}}   # (unread 0 is left out, as proto3 JSON does)
    seen = ok(c.get(f"{NEXT}/inbox", headers=scene))
    assert "unread" not in seen and all(not i.get("unread") for i in seen["items"])
    # an older post leaves it where it is
    state = ok(c.patch(f"{NEXT}/inbox/readState", json={"through": {"id": first}}, headers=scene))
    assert state["readState"]["through"] == {"id": second}


def test_what_the_inbox_and_read_states_refuse(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    assert c.get(f"{NEXT}/inbox", params={"limit": 500}, headers=scene).status_code == 422
    assert c.get(f"{NEXT}/inbox", params={"since": "yesterday"}, headers=scene).status_code == 400
    r = c.patch(f"{NEXT}/inbox/readState", json={}, headers=scene)   # through is required
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "through", r.text
    r = c.patch(f"{NEXT}/inbox/readState", json={"through": {"id": "thr_1"}}, headers=scene)
    assert r.status_code == 422 and "through" in r.text
    # a node reads as its machine's own member, as /v1 lets it (MB-549): its own inbox, never another's
    mac = env["mac"]
    assert ok(c.get(f"{NEXT}/inbox", headers=mac)).get("items", []) == []
    assert c.get("/v1/workspaces/ws_9/inbox", headers=scene).status_code == 404
    assert c.patch(f"{NEXT}/threads/thr_999999/readState", json={}, headers=james).status_code == 404


def test_unread_mentions_and_marking_threads_and_channels_read(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = general(c, james)
    thr, first = thread(c, james, "Can you look @scene")
    side = post(c, james, thr, "In the side thread @scene", sideOf={"id": first})
    other, other_first = thread(c, james, "And this one @scene", title="Other")
    got = ok(c.get(f"{NEXT}/channels/{ch}/mentions", headers=scene))
    # each unread post that @mentions you, oldest first, a side thread's naming the post it's the side thread of
    assert got["unreadMentions"] == [{"post": {"id": first}, "thread": {"id": thr}},
                                     {"post": {"id": side}, "thread": {"id": thr}, "sideOf": {"id": first}},
                                     {"post": {"id": other_first}, "thread": {"id": other}}]
    # one thread's, a page at a time
    one = ok(c.get(f"{NEXT}/channels/{ch}/mentions", params={"thread": other, "limit": 1}, headers=scene))
    assert one["unreadMentions"] == [{"post": {"id": other_first}, "thread": {"id": other}}]
    # a thread read up to its first post: its side-thread mention is still unread; read whole, it's gone
    assert ok(c.patch(f"{NEXT}/threads/{thr}/readState", json={"through": {"id": first}}, headers=scene)) == {}
    left = ok(c.get(f"{NEXT}/channels/{ch}/mentions", params={"thread": thr}, headers=scene))
    assert [m["post"]["id"] for m in left["unreadMentions"]] == [side]
    assert ok(c.patch(f"{NEXT}/threads/{thr}/readState", json={}, headers=scene)) == {}
    assert ok(c.get(f"{NEXT}/channels/{ch}/mentions", params={"thread": thr}, headers=scene)) == {}
    # the channel read: the other thread's too
    assert ok(c.patch(f"{NEXT}/channels/{ch}/readState", json={}, headers=scene)) == {}
    assert ok(c.get(f"{NEXT}/channels/{ch}/mentions", headers=scene)) == {}
    assert all(not t.get("unread") for t in ok(c.get(f"{NEXT}/threads", params={"channel": ch}, headers=scene))["threads"])
    # what they refuse
    assert c.get(f"{NEXT}/channels/{ch}/mentions", params={"limit": 0}, headers=scene).status_code == 422
    assert c.get(f"{NEXT}/channels/ch_999999/mentions", headers=scene).status_code == 404
    assert c.patch(f"{NEXT}/channels/{ch}/readState", json={"through": {"id": "post_1"}},
                   headers=scene).status_code == 422
    assert c.patch(f"{NEXT}/threads/{thr}/readState", json={}, headers=env["mac"]).status_code == 403   # writes: never
    # a node reads its machine's own member's mentions, as /v1 lets it (MB-549): none of scene's
    assert ok(c.get(f"{NEXT}/channels/{ch}/mentions", headers=env["mac"])) == {}


def test_asked_and_clearing_it(env):  # noqa: F811
    """An agent's question and request are asked of you (ListAsked, oldest first), not in Needs you (MB-849); either
    list is cleared with ClearNeedsYou."""
    c, james, scene = env["client"], env["james"], env["scene"]
    thr, _ = thread(c, james, "Ship it?", title="Tonight")
    q = post(c, scene, thr, "@james ship it tonight?")
    ask = post(c, scene, thr, "@james could you approve the render")
    assert ok(c.get(f"{NEXT}/needsYou", headers=james)) == {"linked": {}}
    got = ok(c.get(f"{NEXT}/asked", headers=james))
    assert [(i["kind"], i["post"]["id"]) for i in got["items"]] == [("KIND_QUESTION", q), ("KIND_REQUEST", ask)]
    assert got["linked"]["threads"][0]["title"] == "Tonight"
    assert [m["handle"] for m in got["linked"]["members"]] == ["james", "scene"]   # whom they @mention, who asked
    assert len(got["activity"]) == 2
    # cleared: complete unless it says, or dismissed
    assert ok(c.post(f"{NEXT}/needsYou:clear", json={"post": {"id": q}}, headers=james)) == {}
    assert ok(c.post(f"{NEXT}/needsYou:clear", json={"post": {"id": ask}, "reason": "REASON_DISMISSED"},
                     headers=james)) == {}
    assert ok(c.get(f"{NEXT}/asked", headers=james)) == {"linked": {}}
    # what it refuses
    assert c.post(f"{NEXT}/needsYou:clear", json={}, headers=james).status_code == 422
    assert c.post(f"{NEXT}/needsYou:clear", json={"post": {"id": q}, "reason": 7}, headers=james).status_code == 422
    assert c.post(f"{NEXT}/needsYou:clear", json={"post": {"id": "post_999999"}}, headers=james).status_code == 404
    assert ok(c.get(f"{NEXT}/needsYou", headers=env["mac"])) == {"linked": {}}   # a node's own, as /v1: none
    assert ok(c.get(f"{NEXT}/asked", headers=env["mac"])) == {"linked": {}}


def test_needs_you_records_are_a_persons(env):  # noqa: F811
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james = env["client"], env["james"]
    bind(env)
    assert report(env, BUILD).status_code == 200
    got = ok(c.get(f"{NEXT}/needRecords", headers=james))
    [r] = got["needRecords"]
    version = int(r["version"])   # an int64: a string
    assert r == {"id": "studio/checks/build", "state": "STATE_BLOCKED", "kind": "KIND_PERMISSION",
                 "app": "terraform", "title": "terraform apply", "msg": "Apply 3 to add?",
                 "action": {"label": "Open the terminal", "open": "pointman://terminal/term_1"},
                 "version": str(version), "alert": True, "updatedAt": r["updatedAt"], "node": machine_ref(env)}
    # its id is a path, so it goes in the body: acknowledged at its version, a blocked one stays; dismissed, it goes
    rid = {"id": BUILD["id"]}
    assert ok(c.post(f"{NEXT}/needRecords:acknowledge", json={"record": rid, "version": version},
                     headers=james)) == {}
    assert len(ok(c.get(f"{NEXT}/needRecords", headers=james))["needRecords"]) == 1
    assert c.post(f"{NEXT}/needRecords:dismiss", json={"record": rid, "version": version + 1},
                  headers=james).status_code == 409                       # a version it never had, as /v1
    assert ok(c.post(f"{NEXT}/needRecords:dismiss", json={"record": rid, "version": version},
                     headers=james)) == {}
    assert ok(c.get(f"{NEXT}/needRecords", headers=james)) == {"linked": {}}
    # a person's only; a record id is checked as needs.py has them
    assert c.get(f"{NEXT}/needRecords", headers=env["scene"]).status_code == 403
    r = c.post(f"{NEXT}/needRecords:dismiss", json={"record": rid, "version": 1}, headers=env["scene"])
    assert r.status_code == 403 and "people" in r.text
    r = c.post(f"{NEXT}/needRecords:acknowledge", json={"record": {"id": "studio//x"}, "version": 1}, headers=james)
    assert r.status_code == 422 and "record" in r.text
    r = c.post(f"{NEXT}/needRecords:acknowledge", json={"record": rid}, headers=james)   # a version from 1
    assert r.status_code == 422 and "version" in r.text
    assert c.post(f"{NEXT}/needRecords:acknowledge", json={"record": {"id": "studio/none"}, "version": 1},
                  headers=james).status_code == 404


def test_a_records_button_agent_and_thread(env):  # noqa: F811
    """A command button, and the agent and thread a record is about: the agent by id, its pill beside it."""
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james = env["client"], env["james"]
    bind(env)
    thr, first = thread(c, james, "Builds")
    n, at = int(thr.split("_")[1]), int(first.split("_")[1])
    run = {"id": "studio/sessions/scene/ask", "state": "blocked", "kind": "question", "title": "Which branch?",
           "for": ["james"], "action": {"label": "Answer", "command": "resolve.marker_done", "machine": "studio",
                                        "params": {"marker": 3, "note": "ok"}}}
    opens = {"id": "studio/checks/open", "state": "error", "for": ["james"],
             "action": {"label": "Open", "open": f"pointman://thread/{n}?post={at}"}}
    assert report(env, run, opens).status_code == 200
    got = ok(c.get(f"{NEXT}/needRecords", headers=james))
    records = {r["id"]: r for r in got["needRecords"]}
    scene = next(m for m in got["linked"]["members"] if m["handle"] == "scene")
    assert records[run["id"]]["agent"] == {"id": scene["id"], "name": "scene"} and scene["kind"] == "KIND_AGENT"
    assert records[run["id"]]["action"] == {"label": "Answer", "command": {
        "command": "resolve.marker_done", "machine": machine_ref(env), "params": {"marker": 3, "note": "ok"}}}
    assert (records[opens["id"]]["thread"], records[opens["id"]]["post"]) == ({"id": thr}, {"id": first})
    assert records[opens["id"]]["state"] == "STATE_ERROR" and "kind" not in records[opens["id"]]


def test_following_side_threads(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr, first = thread(c, james, "Follow me")
    root = post(c, james, thr, "A root")
    made = ok(c.post(f"{NEXT}/follows", json={"post": {"id": root}}, headers=scene), 201)
    f = made["follow"]
    assert (f["post"], f["thread"], f["reason"]) == ({"id": root}, {"id": thr}, "REASON_MANUAL")
    assert f["followedAt"].endswith("Z") and "latest" not in f
    [summary] = made["linked"]["posts"]
    assert summary == {"id": root, "thread": {"id": thr}, "author": {"id": made["linked"]["members"][0]["id"], "name": "james"},
                       "preview": "A root", "createdAt": summary["createdAt"]} and summary["createdAt"].endswith("Z")
    assert made["linked"]["threads"][0]["title"] == "Types"
    # a reply from someone else: unread, the newest, its post linked beside the root's
    reply = post(c, james, thr, "A reply", sideOf={"id": root})
    got = ok(c.get(f"{NEXT}/follows", headers=scene))
    [f] = got["follows"]
    assert (f["post"], f["latest"], f["unread"]) == ({"id": root}, {"id": reply}, 1)
    assert {p["id"] for p in got["linked"]["posts"]} == {root, reply}
    assert [x["post"]["id"] for x in ok(c.get(f"{NEXT}/follows", params={"unread": "true"}, headers=scene))["follows"]] \
        == [root]
    # done: off the unread ones until something new comes; following again is the same as once
    assert ok(c.post(f"{NEXT}/follows:complete", json={"post": {"id": root}}, headers=scene)) == {}
    assert ok(c.get(f"{NEXT}/follows", params={"unread": "true"}, headers=scene)) == {"linked": {}}
    assert ok(c.get(f"{NEXT}/follows", headers=scene))["follows"][0]["done"] is True
    again = ok(c.post(f"{NEXT}/follows", json={"post": {"id": root}}, headers=scene), 201)
    assert again["follow"]["reason"] == "REASON_MANUAL"
    # unfollowed: gone, and done on one you don't follow is a 404, as /v1
    assert ok(c.delete(f"{NEXT}/follows/{root}", headers=scene)) == {}
    assert ok(c.get(f"{NEXT}/follows", headers=scene)) == {"linked": {}}
    assert c.post(f"{NEXT}/follows:complete", json={"post": {"id": root}}, headers=scene).status_code == 404
    # what they refuse: a post in a side thread (follow its root), none, a node
    r = c.post(f"{NEXT}/follows", json={"post": {"id": reply}}, headers=scene)
    assert r.status_code == 422 and "side thread" in r.text
    assert c.post(f"{NEXT}/follows", json={}, headers=scene).status_code == 422
    assert c.delete(f"{NEXT}/follows/post_999999", headers=scene).status_code == 404
    assert c.delete(f"{NEXT}/follows/thr_1", headers=scene).status_code == 422
    assert c.post(f"{NEXT}/follows", json={"post": {"id": root}}, headers=env["mac"]).status_code == 403
    assert ok(c.get(f"{NEXT}/follows", headers=env["mac"])) == {"linked": {}}   # a node's own follows, as /v1: none


def test_visits_are_a_persons(env):  # noqa: F811
    c, james = env["client"], env["james"]
    thr, _ = thread(c, james, "Visit")
    got = ok(c.post(f"{NEXT}/engagements", json={"thread": {"id": thr}, "source": "SOURCE_SEARCH", "query": "visit"},
                    headers=james), 201)["engagement"]
    assert got["id"].startswith("eng_")
    assert (got["thread"], got["source"], got["query"]) == ({"id": thr}, "SOURCE_SEARCH", "visit")
    eid = got["id"]
    assert ok(c.post(f"{NEXT}/engagements/{eid}:close", json={"dwell": "12.5s", "readToEnd": True}, headers=james)) == {}
    assert ok(c.post(f"{NEXT}/engagements/{eid}:close", json={"dwell": "13s"}, headers=james)) == {}   # twice is fine
    # a task, by its ref or its id; a list's visit keeps no query
    ok(c.post(f"{NEXT}/projects", headers=james, json={"project": {"key": "TY", "work": {"title": "Types"}}}), 201)
    task = ok(c.post(f"{NEXT}/tasks", headers=james, json={"project": {"name": "TY"},
                                                           "task": {"work": {"title": "Type attention"}}}), 201)["task"]
    ref, number = task["ref"], task["id"].split("_")[1]
    by_ref = ok(c.post(f"{NEXT}/engagements", json={"task": {"name": ref}, "source": "SOURCE_LIST", "query": "x"},
                       headers=james), 201)["engagement"]
    assert by_ref["task"] == {"id": task["id"], "name": ref} and "query" not in by_ref
    ok(c.post(f"{NEXT}/engagements", json={"task": {"id": f"task_{number}"}, "source": "SOURCE_PUSH"},
              headers=james), 201)
    # what they refuse
    assert c.post(f"{NEXT}/engagements", json={"source": "SOURCE_LIST"}, headers=james).status_code == 422
    assert c.post(f"{NEXT}/engagements", json={"thread": {"id": thr}}, headers=james).status_code == 422
    assert c.post(f"{NEXT}/engagements", json={"thread": {"id": thr}, "source": "SOURCE_LIST", "query": "q" * 501},
                  headers=james).status_code == 422
    assert c.post(f"{NEXT}/engagements", json={"thread": {"id": "thr_999999"}, "source": "SOURCE_LIST"},
                  headers=james).status_code == 404
    assert c.post(f"{NEXT}/engagements/{eid}:close", json={"dwell": "-1s"}, headers=james).status_code == 422
    assert c.post(f"{NEXT}/engagements/{eid}:close", json={}, headers=james).status_code == 422
    assert c.post(f"{NEXT}/engagements/eng_999999:close", json={"dwell": "1s"}, headers=james).status_code == 404
    r = c.post(f"{NEXT}/engagements", json={"thread": {"id": thr}, "source": "SOURCE_LIST"}, headers=env["scene"])
    assert r.status_code == 403 and "people" in r.text
    assert c.post(f"{NEXT}/engagements/{eid}:close", json={"dwell": "1s"}, headers=env["scene"]).status_code == 403
    other = make_token(env["data"], "ana", "member", "human")
    assert c.post(f"{NEXT}/engagements/{eid}:close", json={"dwell": "1s"}, headers=other).status_code == 404


def test_the_attention_doors(env):  # noqa: F811
    """Each call's route, MCP tool and CLI command as the doors give them: agents get none of the person's."""
    from messageboard.typed.doors import descriptors, doors

    got = {m["method"]: (m["http"], m["path"], m["mcp"], m["cli"]) for s in doors(descriptors())["services"]
           if s["file"] == "pointman/v1/attention_service.proto" for m in s["methods"]}
    w = "/v1/workspaces/{workspace.id}"
    assert got == {
        "ListInbox": ("GET", f"{w}/inbox", "list_inbox", "pointman inbox list"),
        "TakeInbox": ("POST", f"{w}/inbox:take", "take_inbox", "pointman inbox take"),
        "ListUnreadMentions": ("GET", f"{w}/channels/{{channel.id}}/mentions", "list_unread_mentions",
                               "pointman unread-mentions list"),
        "UpdateInboxReadState": ("PATCH", f"{w}/inbox/readState", "update_inbox_read_state",
                                 "pointman inbox-read-states update"),
        "UpdateThreadReadState": ("PATCH", f"{w}/threads/{{thread.id}}/readState", "update_thread_read_state",
                                  "pointman thread-read-states update"),
        "UpdateChannelReadState": ("PATCH", f"{w}/channels/{{channel.id}}/readState", "update_channel_read_state",
                                   "pointman channel-read-states update"),
        "ListNeedsYou": ("GET", f"{w}/needsYou", "list_needs_you", "pointman needs-you list"),
        "ClearNeedsYou": ("POST", f"{w}/needsYou:clear", "clear_needs_you", "pointman needs-you clear"),
        "ListAsked": ("GET", f"{w}/asked", "list_asked", "pointman asked list"),
        "ListNeedRecords": ("GET", f"{w}/needRecords", None, "pointman need-records list"),
        "AcknowledgeNeedRecord": ("POST", f"{w}/needRecords:acknowledge", None, "pointman need-records acknowledge"),
        "DismissNeedRecord": ("POST", f"{w}/needRecords:dismiss", None, "pointman need-records dismiss"),
        "RaiseNeedRecord": ("POST", f"{w}/needRecords:raise", "raise_need_record", "pointman need-records raise"),
        "ClearNeedRecord": ("POST", f"{w}/needRecords:clear", "clear_need_record", "pointman need-records clear"),
        "ListFollows": ("GET", f"{w}/follows", "list_follows", "pointman follows list"),
        "CreateFollow": ("POST", f"{w}/follows", "create_follow", "pointman follows create"),
        "DeleteFollow": ("DELETE", f"{w}/follows/{{post.id}}", "delete_follow", "pointman follows delete"),
        "CompleteFollow": ("POST", f"{w}/follows:complete", "complete_follow", "pointman follows complete"),
        "CreateEngagement": ("POST", f"{w}/engagements", None, "pointman engagements create"),
        "CloseEngagement": ("POST", f"{w}/engagements/{{engagement.id}}:close", None, "pointman engagements close"),
    }
    paths = set(env["client"].get("/v1/openapi.json").json()["paths"])
    assert {"/v1/workspaces/{workspace.id}/inbox", "/v1/workspaces/{workspace.id}/needRecords:acknowledge",
            "/v1/workspaces/{workspace.id}/engagements/{engagement.id}:close"} <= paths
