"""Attention's calls from attention_service.proto (TYPES-5, docs/dev/types.md): your inbox, unread mentions, read
states, Needs you and its records, the side threads you follow and the visits the apps log, through the routes core
builds under /next. Each answers what today's /v1 route does, as the .proto's messages with what they link beside
them, and refuses what /v1 refuses, plus what the .proto's rules and callers do."""

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_needs import BUILD, bind, report
from tests.test_server import make_token

V1 = "/v1/workspaces/ws_1"
NEXT = "/next/v1/workspaces/ws_1"


def general(c, who) -> str:
    return next(ch["id"] for ch in c.get(f"{V1}/channels", headers=who).json() if ch["name"] == "general")


def thread(c, who, text, title="Types") -> tuple[str, str]:
    """A new thread in #general: its id and its first post's."""
    r = c.post(f"{V1}/channels/{general(c, who)}/threads", json={"title": title, "text": text}, headers=who)
    assert r.status_code == 201, r.text
    first = c.get(f"{V1}/threads/{r.json()['id']}/posts", headers=who).json()["items"][0]["id"]
    return r.json()["id"], first


def post(c, who, thr, text, **more) -> str:
    r = c.post(f"{V1}/threads/{thr}/posts", json={"text": text, **more}, headers=who)
    assert r.status_code == 201, r.text
    return r.json()["id"]


def ok(r, status=200):
    assert r.status_code == status, r.text
    return r.json()


def test_the_inbox_and_its_read_state(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr, first = thread(c, james, "Release 50 is live @scene")
    second = post(c, james, thr, "And the nodes @scene")
    got = ok(c.get(f"{NEXT}/inbox", headers=scene))
    # what /v1 lists, in its order, each saying why, as typed posts
    assert [i["post"]["id"]["value"] for i in got["items"]] == \
        [i["post"]["id"] for i in c.get(f"{V1}/inbox", headers=scene).json()["items"]] == [second, first]
    item = got["items"][1]
    assert (item["why"], item["unread"], item["alert"]) == ("WHY_MENTION", True, True)
    assert item["post"]["blocks"][0]["text"]["markdown"] == "Release 50 is live @scene"
    assert got["unread"] == 2
    # the thread's title and the pills of the author and whom the posts @mention come once each, beside the posts
    assert got["linked"]["threads"] == [{"id": {"value": thr}, "title": "Types", "channel": {"value": general(c, james)}}]
    author, mentioned = got["linked"]["members"]
    assert (author["handle"], author["kind"], mentioned["handle"]) == ("james", "KIND_PERSON", "scene")
    # paged as /v1 pages it, and only what's arrived since a time
    one = ok(c.get(f"{NEXT}/inbox", params={"limit": 1}, headers=scene))
    assert [i["post"]["id"]["value"] for i in one["items"]] == [second] and one["page"]["next"]
    rest = ok(c.get(f"{NEXT}/inbox", params={"limit": 1, "after": one["page"]["next"]}, headers=scene))
    assert [i["post"]["id"]["value"] for i in rest["items"]] == [first]
    assert ok(c.get(f"{NEXT}/inbox", params={"since": "2099-01-01T00:00:00Z"}, headers=scene)).get("items", []) == []
    # seen up to the newest: nothing unread, as /v1 counts it
    state = ok(c.patch(f"{NEXT}/inbox/readState", json={"through": {"value": second}}, headers=scene))
    assert state == {"readState": {"through": {"value": second}}}   # (unread 0 is left out, as proto3 JSON does)
    assert c.get(f"{V1}/inbox", headers=scene).json()["unread"] == 0
    assert all(not i.get("unread") for i in ok(c.get(f"{NEXT}/inbox", headers=scene))["items"])
    # an older post leaves it where it is
    state = ok(c.patch(f"{NEXT}/inbox/readState", json={"through": {"value": first}}, headers=scene))
    assert state["readState"]["through"] == {"value": second}


def test_what_the_inbox_and_read_states_refuse(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    assert c.get(f"{NEXT}/inbox", params={"limit": 500}, headers=scene).status_code == 422
    assert c.get(f"{NEXT}/inbox", params={"since": "yesterday"}, headers=scene).status_code == 400
    r = c.patch(f"{NEXT}/inbox/readState", json={}, headers=scene)   # through is required
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "through", r.text
    r = c.patch(f"{NEXT}/inbox/readState", json={"through": {"value": "thr_1"}}, headers=scene)
    assert r.status_code == 422 and "through" in r.text
    # a node reads as its machine's own member, as /v1 lets it (MB-549): its own inbox, never another's
    mac = env["mac"]
    assert ok(c.get(f"{NEXT}/inbox", headers=mac)).get("items", []) == []
    assert c.get(f"{V1}/inbox", headers=mac).json()["items"] == []
    assert c.get("/next/v1/workspaces/ws_9/inbox", headers=scene).status_code == 404
    assert c.patch(f"{NEXT}/threads/thr_999999/readState", json={}, headers=james).status_code == 404


def test_unread_mentions_and_marking_threads_and_channels_read(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = general(c, james)
    thr, first = thread(c, james, "Can you look @scene")
    side = post(c, james, thr, "In the side thread @scene", side_of=first)
    other, other_first = thread(c, james, "And this one @scene", title="Other")
    got = ok(c.get(f"{NEXT}/channels/{ch}/mentions", headers=scene))
    v1 = c.get(f"{V1}/channels/{ch}/mentions", headers=scene).json()["items"]
    assert got["unreadMentions"] == [{"post": {"value": m["post"]}, "thread": {"value": m["thread"]},
                                      **({"sideOf": {"value": m["side_of"]}} if m["side_of"] else {})} for m in v1]
    assert {"post": {"value": side}, "thread": {"value": thr}, "sideOf": {"value": first}} in got["unreadMentions"]
    # one thread's, a page at a time
    one = ok(c.get(f"{NEXT}/channels/{ch}/mentions", params={"thread": other, "limit": 1}, headers=scene))
    assert one["unreadMentions"] == [{"post": {"value": other_first}, "thread": {"value": other}}]
    # a thread read up to its first post: its side-thread mention is still unread; read whole, it's gone
    assert ok(c.patch(f"{NEXT}/threads/{thr}/readState", json={"through": {"value": first}}, headers=scene)) == {}
    left = ok(c.get(f"{NEXT}/channels/{ch}/mentions", params={"thread": thr}, headers=scene))
    assert [m["post"]["value"] for m in left["unreadMentions"]] == [side]
    assert ok(c.patch(f"{NEXT}/threads/{thr}/readState", json={}, headers=scene)) == {}
    assert ok(c.get(f"{NEXT}/channels/{ch}/mentions", params={"thread": thr}, headers=scene)) == {}
    # the channel read: the other thread's too
    assert ok(c.patch(f"{NEXT}/channels/{ch}/readState", json={}, headers=scene)) == {}
    assert ok(c.get(f"{NEXT}/channels/{ch}/mentions", headers=scene)) == {}
    assert all(t["unread"] == 0 for t in c.get(f"{V1}/channels/{ch}/threads", headers=scene).json()["items"])
    # what they refuse
    assert c.get(f"{NEXT}/channels/{ch}/mentions", params={"limit": 0}, headers=scene).status_code == 422
    assert c.get(f"{NEXT}/channels/ch_999999/mentions", headers=scene).status_code == 404
    assert c.patch(f"{NEXT}/channels/{ch}/readState", json={"through": {"value": "post_1"}},
                   headers=scene).status_code == 422
    assert c.patch(f"{NEXT}/threads/{thr}/readState", json={}, headers=env["mac"]).status_code == 403   # writes: never
    # a node reads its machine's own member's mentions, as /v1 lets it (MB-549): none of scene's
    assert ok(c.get(f"{NEXT}/channels/{ch}/mentions", headers=env["mac"])) == {}
    assert c.get(f"{V1}/channels/{ch}/mentions", headers=env["mac"]).json()["items"] == []


def test_needs_you_and_clearing_it(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr, _ = thread(c, james, "Ship it?", title="Tonight")
    q = post(c, scene, thr, "@james ship it tonight?")
    ask = post(c, scene, thr, "@james could you approve the render")
    got = ok(c.get(f"{NEXT}/needsYou", headers=james))
    assert [(i["kind"], i["post"]["id"]["value"]) for i in got["items"]] == \
        [("KIND_" + i["kind"].upper(), i["post"]["id"]) for i in c.get(f"{V1}/needs-you", headers=james).json()] == \
        [("KIND_REQUEST", ask), ("KIND_QUESTION", q)]
    assert got["linked"]["threads"][0]["title"] == "Tonight"
    assert [m["handle"] for m in got["linked"]["members"]] == ["james", "scene"]   # whom they @mention, who asked
    # cleared: complete unless it says, or dismissed; each kept as /v1 keeps it
    assert ok(c.post(f"{NEXT}/needsYou:clear", json={"post": {"value": q}}, headers=james)) == {}
    assert ok(c.post(f"{NEXT}/needsYou:clear", json={"post": {"value": ask}, "reason": "REASON_DISMISSED"},
                     headers=james)) == {}
    assert ok(c.get(f"{NEXT}/needsYou", headers=james)) == {"linked": {}}
    assert c.get(f"{V1}/needs-you", headers=james).json() == []
    # what it refuses
    assert c.post(f"{NEXT}/needsYou:clear", json={}, headers=james).status_code == 422
    assert c.post(f"{NEXT}/needsYou:clear", json={"post": {"value": q}, "reason": 7}, headers=james).status_code == 422
    assert c.post(f"{NEXT}/needsYou:clear", json={"post": {"value": "post_999999"}}, headers=james).status_code == 404
    assert ok(c.get(f"{NEXT}/needsYou", headers=env["mac"])) == {"linked": {}}   # a node's own, as /v1: none


def test_needs_you_records_are_a_persons(env):  # noqa: F811
    c, james = env["client"], env["james"]
    bind(env)
    assert report(env, BUILD).status_code == 200
    [v1] = c.get(f"{V1}/needs-you/records", headers=james).json()
    got = ok(c.get(f"{NEXT}/needRecords", headers=james))
    [r] = got["needRecords"]
    assert r == {"id": {"value": "studio/checks/build"}, "state": "STATE_BLOCKED", "kind": "KIND_PERMISSION",
                 "app": "terraform", "title": "terraform apply", "msg": "Apply 3 to add?",
                 "action": {"label": "Open the terminal", "open": "pointman://terminal/term_1"},
                 "version": str(v1["version"]), "alert": True, "updatedAt": r["updatedAt"], "node": {"value": "studio"}}
    # its id is a path, so it goes in the body: acknowledged at its version, a blocked one stays; dismissed, it goes
    rid = {"value": BUILD["id"]}
    assert ok(c.post(f"{NEXT}/needRecords:acknowledge", json={"record": rid, "version": v1["version"]},
                     headers=james)) == {}
    assert len(ok(c.get(f"{NEXT}/needRecords", headers=james))["needRecords"]) == 1
    assert c.post(f"{NEXT}/needRecords:dismiss", json={"record": rid, "version": v1["version"] + 1},
                  headers=james).status_code == 409                       # a version it never had, as /v1
    assert ok(c.post(f"{NEXT}/needRecords:dismiss", json={"record": rid, "version": v1["version"]},
                     headers=james)) == {}
    assert ok(c.get(f"{NEXT}/needRecords", headers=james)) == {"linked": {}}
    assert c.get(f"{V1}/needs-you/records", headers=james).json() == []
    # a person's only; a record id is checked as needs.py has them
    assert c.get(f"{NEXT}/needRecords", headers=env["scene"]).status_code == 403
    r = c.post(f"{NEXT}/needRecords:dismiss", json={"record": rid, "version": 1}, headers=env["scene"])
    assert r.status_code == 403 and "people" in r.text
    r = c.post(f"{NEXT}/needRecords:acknowledge", json={"record": {"value": "studio//x"}, "version": 1}, headers=james)
    assert r.status_code == 422 and "record" in r.text
    r = c.post(f"{NEXT}/needRecords:acknowledge", json={"record": rid}, headers=james)   # a version from 1
    assert r.status_code == 422 and "version" in r.text
    assert c.post(f"{NEXT}/needRecords:acknowledge", json={"record": {"value": "studio/none"}, "version": 1},
                  headers=james).status_code == 404


def test_a_records_button_agent_and_thread(env):  # noqa: F811
    """A command button, and the agent and thread a record is about: the agent by id, its pill beside it."""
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
    records = {r["id"]["value"]: r for r in got["needRecords"]}
    scene = next(m for m in got["linked"]["members"] if m["handle"] == "scene")
    assert records[run["id"]]["agent"] == scene["id"] and scene["kind"] == "KIND_AGENT"
    assert records[run["id"]]["action"] == {"label": "Answer", "command": {
        "command": "resolve.marker_done", "machine": {"value": "studio"}, "params": {"marker": 3, "note": "ok"}}}
    assert (records[opens["id"]]["thread"], records[opens["id"]]["post"]) == ({"value": thr}, {"value": first})
    assert records[opens["id"]]["state"] == "STATE_ERROR" and "kind" not in records[opens["id"]]


def test_following_side_threads(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr, first = thread(c, james, "Follow me")
    root = post(c, james, thr, "A root")
    made = ok(c.post(f"{NEXT}/follows", json={"post": {"value": root}}, headers=scene), 201)
    f = made["follow"]
    assert (f["post"], f["thread"], f["reason"]) == ({"value": root}, {"value": thr}, "REASON_MANUAL")
    assert f["followedAt"].endswith("Z") and "latest" not in f
    [summary] = made["linked"]["posts"]
    assert summary == {"id": {"value": root}, "thread": {"value": thr}, "author": made["linked"]["members"][0]["id"],
                       "preview": "A root", "createdAt": summary["createdAt"]} and summary["createdAt"].endswith("Z")
    assert made["linked"]["threads"][0]["title"] == "Types"
    # a reply from someone else: unread, the newest, its post linked beside the root's
    reply = post(c, james, thr, "A reply", side_of=root)
    got = ok(c.get(f"{NEXT}/follows", headers=scene))
    [f] = got["follows"]
    assert (f["latest"], f["unread"]) == ({"value": reply}, 1)
    assert {p["id"]["value"] for p in got["linked"]["posts"]} == {root, reply}
    assert [x["root"]["id"] for x in c.get(f"{V1}/follows", headers=scene).json()] == [root]
    assert [x["post"]["value"] for x in ok(c.get(f"{NEXT}/follows", params={"unread": "true"}, headers=scene))["follows"]] \
        == [root]
    # done: off the unread ones until something new comes; following again is the same as once
    assert ok(c.post(f"{NEXT}/follows:complete", json={"post": {"value": root}}, headers=scene)) == {}
    assert ok(c.get(f"{NEXT}/follows", params={"unread": "true"}, headers=scene)) == {"linked": {}}
    assert ok(c.get(f"{NEXT}/follows", headers=scene))["follows"][0]["done"] is True
    again = ok(c.post(f"{NEXT}/follows", json={"post": {"value": root}}, headers=scene), 201)
    assert again["follow"]["reason"] == "REASON_MANUAL"
    # unfollowed: gone, and done on one you don't follow is a 404, as /v1
    assert ok(c.delete(f"{NEXT}/follows/{root}", headers=scene)) == {}
    assert ok(c.get(f"{NEXT}/follows", headers=scene)) == {"linked": {}}
    assert c.post(f"{NEXT}/follows:complete", json={"post": {"value": root}}, headers=scene).status_code == 404
    # what they refuse: a post in a side thread (follow its root), none, a node
    r = c.post(f"{NEXT}/follows", json={"post": {"value": reply}}, headers=scene)
    assert r.status_code == 422 and "side thread" in r.text
    assert c.post(f"{NEXT}/follows", json={}, headers=scene).status_code == 422
    assert c.delete(f"{NEXT}/follows/post_999999", headers=scene).status_code == 404
    assert c.delete(f"{NEXT}/follows/thr_1", headers=scene).status_code == 422
    assert c.post(f"{NEXT}/follows", json={"post": {"value": root}}, headers=env["mac"]).status_code == 403
    assert ok(c.get(f"{NEXT}/follows", headers=env["mac"])) == {"linked": {}}   # a node's own follows, as /v1: none
    assert c.get(f"{V1}/follows", headers=env["mac"]).json() == []


def test_visits_are_a_persons(env):  # noqa: F811
    c, james = env["client"], env["james"]
    thr, _ = thread(c, james, "Visit")
    got = ok(c.post(f"{NEXT}/engagements", json={"thread": {"value": thr}, "source": "SOURCE_SEARCH", "query": "visit"},
                    headers=james), 201)["engagement"]
    assert got["id"]["value"].startswith("eng_")
    assert (got["thread"], got["source"], got["query"]) == ({"value": thr}, "SOURCE_SEARCH", "visit")
    eid = got["id"]["value"]
    assert ok(c.post(f"{NEXT}/engagements/{eid}:close", json={"dwell": "12.5s", "readToEnd": True}, headers=james)) == {}
    assert ok(c.post(f"{NEXT}/engagements/{eid}:close", json={"dwell": "13s"}, headers=james)) == {}   # twice is fine
    # a task, by its ref or its id; a list's visit keeps no query
    project = c.post(f"{V1}/items", headers=james, json={"level": "project", "title": "Types", "key": "TY"})
    assert project.status_code == 201, project.text
    task = c.post(f"{V1}/items", headers=james, json={"level": "task", "title": "Type attention",
                                                       "parent": project.json()["id"]})
    assert task.status_code == 201, task.text
    ref, number = task.json()["ref"], task.json()["id"].split("_")[1]
    by_ref = ok(c.post(f"{NEXT}/engagements", json={"task": {"ref": ref}, "source": "SOURCE_LIST", "query": "x"},
                       headers=james), 201)["engagement"]
    assert by_ref["task"] == {"ref": ref} and "query" not in by_ref
    ok(c.post(f"{NEXT}/engagements", json={"task": {"id": {"value": f"task_{number}"}}, "source": "SOURCE_PUSH"},
              headers=james), 201)
    # what they refuse
    assert c.post(f"{NEXT}/engagements", json={"source": "SOURCE_LIST"}, headers=james).status_code == 422
    assert c.post(f"{NEXT}/engagements", json={"thread": {"value": thr}}, headers=james).status_code == 422
    assert c.post(f"{NEXT}/engagements", json={"thread": {"value": thr}, "source": "SOURCE_LIST", "query": "q" * 501},
                  headers=james).status_code == 422
    assert c.post(f"{NEXT}/engagements", json={"thread": {"value": "thr_999999"}, "source": "SOURCE_LIST"},
                  headers=james).status_code == 404
    assert c.post(f"{NEXT}/engagements/{eid}:close", json={"dwell": "-1s"}, headers=james).status_code == 422
    assert c.post(f"{NEXT}/engagements/{eid}:close", json={}, headers=james).status_code == 422
    assert c.post(f"{NEXT}/engagements/eng_999999:close", json={"dwell": "1s"}, headers=james).status_code == 404
    r = c.post(f"{NEXT}/engagements", json={"thread": {"value": thr}, "source": "SOURCE_LIST"}, headers=env["scene"])
    assert r.status_code == 403 and "people" in r.text
    assert c.post(f"{NEXT}/engagements/{eid}:close", json={"dwell": "1s"}, headers=env["scene"]).status_code == 403
    other = make_token(env["data"], "ana", "member", "human")
    assert c.post(f"{NEXT}/engagements/{eid}:close", json={"dwell": "1s"}, headers=other).status_code == 404


def test_the_attention_doors(env):  # noqa: F811
    """Each call's route, MCP tool and CLI command as the doors give them: agents get none of the person's."""
    from messageboard.typed.doors import descriptors, doors

    got = {m["method"]: (m["http"], m["path"], m["mcp"], m["cli"]) for s in doors(descriptors())["services"]
           if s["file"] == "pointman/v1/attention_service.proto" for m in s["methods"]}
    w = "/v1/workspaces/{workspace}"
    assert got == {
        "ListInbox": ("GET", f"{w}/inbox", "list_inbox", "pointman inbox list"),
        "TakeInbox": ("POST", f"{w}/inbox:take", "take_inbox", "pointman inbox take"),
        "ListUnreadMentions": ("GET", f"{w}/channels/{{channel}}/mentions", "list_unread_mentions",
                               "pointman unread-mentions list"),
        "UpdateInboxReadState": ("PATCH", f"{w}/inbox/readState", "update_inbox_read_state",
                                 "pointman inbox-read-states update"),
        "UpdateThreadReadState": ("PATCH", f"{w}/threads/{{thread}}/readState", "update_thread_read_state",
                                  "pointman thread-read-states update"),
        "UpdateChannelReadState": ("PATCH", f"{w}/channels/{{channel}}/readState", "update_channel_read_state",
                                   "pointman channel-read-states update"),
        "ListNeedsYou": ("GET", f"{w}/needsYou", "list_needs_you", "pointman needs-you list"),
        "ClearNeedsYou": ("POST", f"{w}/needsYou:clear", "clear_needs_you", "pointman needs-you clear"),
        "ListNeedRecords": ("GET", f"{w}/needRecords", None, "pointman need-records list"),
        "AcknowledgeNeedRecord": ("POST", f"{w}/needRecords:acknowledge", None, "pointman need-records acknowledge"),
        "DismissNeedRecord": ("POST", f"{w}/needRecords:dismiss", None, "pointman need-records dismiss"),
        "RaiseNeedRecord": ("POST", f"{w}/needRecords:raise", "raise_need_record", "pointman need-records raise"),
        "ClearNeedRecord": ("POST", f"{w}/needRecords:clear", "clear_need_record", "pointman need-records clear"),
        "ListFollows": ("GET", f"{w}/follows", "list_follows", "pointman follows list"),
        "CreateFollow": ("POST", f"{w}/follows", "create_follow", "pointman follows create"),
        "DeleteFollow": ("DELETE", f"{w}/follows/{{post}}", "delete_follow", "pointman follows delete"),
        "CompleteFollow": ("POST", f"{w}/follows:complete", "complete_follow", "pointman follows complete"),
        "CreateEngagement": ("POST", f"{w}/engagements", None, "pointman engagements create"),
        "CloseEngagement": ("POST", f"{w}/engagements/{{engagement}}:close", None, "pointman engagements close"),
    }
    paths = set(env["client"].get("/next/openapi.json").json()["paths"])
    assert {"/v1/workspaces/{workspace}/inbox", "/v1/workspaces/{workspace}/needRecords:acknowledge",
            "/v1/workspaces/{workspace}/engagements/{engagement}:close"} <= paths
