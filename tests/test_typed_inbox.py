"""What's for you, taken, and an agent's own Needs you records (TYPES-7, docs/dev/types.md): TakeInbox,
RaiseNeedRecord and ClearNeedRecord, through the routes core builds under /next. Each does what the board's inbox and
needs do, by the same functions, and refuses what they refuse, plus what the .proto's rules and callers do."""

import threading
import time

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_typed_attention import NEXT, ok, post, thread


def member(env, handle) -> str:
    conn = db.connect(env["data"] / "board.db")
    try:
        return f"mem_{conn.execute('SELECT id FROM members WHERE handle = ?', (handle,)).fetchone()[0]}"
    finally:
        conn.close()


def records(c, who) -> list[dict]:
    """The Needs you records `who` sees, through ListNeedRecords."""
    return ok(c.get(f"{NEXT}/needRecords", headers=who)).get("needRecords", [])


def take(c, who, status=200, **body):
    return ok(c.post(f"{NEXT}/inbox:take", json=body, headers=who), status)


def taken(got) -> list[str]:
    return [i["post"]["id"] for i in got.get("items", [])]


def test_taking_the_inbox(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr, first = thread(c, james, "Release 50 is live @scene")
    second = post(c, james, thr, "And the nodes @scene")
    third = post(c, james, thr, "And the apps @scene")
    # what take_inbox takes, oldest first, at most `limit`, and what's still waiting after them
    got = take(c, scene, limit=2)
    assert taken(got) == [first, second] and got["unread"] == 2 - 1
    item = got["items"][0]
    assert (item["why"], item["unread"], item["alert"]) == ("WHY_MENTION", True, True)
    assert item["post"]["blocks"][0]["text"]["markdown"] == "Release 50 is live @scene"
    assert [(t["id"], t["title"]) for t in got["linked"]["threads"]] == [(thr, "Types")]
    assert [m["handle"] for m in got["linked"]["members"]] == ["james"]
    # each take only what's new: what was taken is seen, as ListInbox counts it
    got = take(c, scene)
    assert taken(got) == [third] and "unread" not in got
    assert take(c, scene) == {"linked": {}}
    assert "unread" not in ok(c.get(f"{NEXT}/inbox", headers=scene))
    # an agent's take has what wakes it too (board.WAKE_RULES): a person's post, no mention, in a thread it's in
    post(c, scene, thr, "On it")
    plain = post(c, james, thr, "Thanks")
    got = take(c, scene)
    assert [(i["post"]["id"], i["why"]) for i in got["items"]] == [(plain, "WHY_THREAD")]
    assert "alert" not in got["items"][0]
    assert plain not in [i["post"]["id"] for i in ok(c.get(f"{NEXT}/inbox", headers=scene)).get("items", [])]
    # a person takes theirs too: a person's has no wake rules
    done = post(c, scene, thr, "Done @james")
    assert taken(take(c, james)) == [done]


def test_what_a_take_refuses(env):  # noqa: F811
    c, scene = env["client"], env["scene"]
    for body, why in (({"limit": 0}, "limit"), ({"limit": 101}, "limit"), ({"wait": "56s"}, "wait"),
                      ({"wait": "-1s"}, "wait")):
        r = c.post(f"{NEXT}/inbox:take", json=body, headers=scene)
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == why, (body, r.text)
    assert c.post(f"{NEXT}/inbox:take", json={"peek": True}, headers=scene).status_code == 400   # no peek: ListInbox
    r = c.post(f"{NEXT}/inbox:take", json={}, headers=env["mac"])        # a node reads its inbox, and never takes
    assert r.status_code == 403 and "people and agents" in r.text


def test_a_take_waits_for_something_new(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr, _ = thread(c, james, "Ready @scene")
    take(c, scene)
    # nothing new: it waits as long as it says, then answers with nothing
    start = time.monotonic()
    assert take(c, scene, wait="1s") == {"linked": {}}
    assert 1 <= time.monotonic() - start < 5
    # something new while it waits: it answers with that at once, not at the end of its wait
    got = {}
    waiting = threading.Thread(target=lambda: got.update(take(c, scene, wait="30s")))
    start = time.monotonic()
    waiting.start()
    time.sleep(0.5)
    new = post(c, james, thr, "Go ahead @scene")
    waiting.join(30)
    assert taken(got) == [new] and time.monotonic() - start < 10


def test_agents_raise_and_clear_their_own_records(env):  # noqa: F811
    c, scene, editor, james = env["client"], env["scene"], env["editor"], env["james"]
    raised = ok(c.post(f"{NEXT}/needRecords:raise", headers=scene, json={
        "id": "deploy/creds", "title": "AWS keys for the deploy", "kind": "KIND_AUTH", "link": "pointman://thread/1",
        "label": "Open the thread"}))
    r = raised["needRecord"]
    assert (r["id"], r["state"], r["kind"], r["app"], r["title"]) == (
        "agents/scene/deploy/creds", "STATE_BLOCKED", "KIND_AUTH", "pointman", "AWS keys for the deploy")
    assert r["action"] == {"label": "Open the thread", "open": "pointman://thread/1"} and r["alert"]
    # for the workspace's owners when it doesn't say, and the agent it's about by id, its pill beside it
    assert raised["people"] == [{"id": member(env, "james"), "name": "james"}] and r["agent"] == {"id": member(env, "scene"), "name": "scene"}
    assert {m["handle"] for m in raised["linked"]["members"]} == {"james", "scene"}
    # what raise_need_record keeps: the person sees it
    assert records(c, james) == [r]
    # raised again: replaced whole, for whom it names, by id or handle
    again = ok(c.post(f"{NEXT}/needRecords:raise", headers=scene, json={
        "id": "deploy/creds", "title": "Deployed", "state": "STATE_DONE", "people": [{"id": member(env, "james")}]}))
    assert again["needRecord"]["state"] == "STATE_DONE" and "action" not in again["needRecord"]
    assert int(again["needRecord"]["version"]) > int(r["version"])
    assert [x["state"] for x in records(c, james)] == ["STATE_DONE"]

    # what raise_need_record refuses, by needs' own checks
    for more, status, why in (({"state": "STATE_DONE", "kind": "KIND_AUTH"}, 400, "kind"),
                              ({"people": [{"name": "nobody"}]}, 404, "no member nobody"),
                              ({"people": [{"id": "mem_999999"}]}, 422, "mem_999999"),
                              ({"link": "file:///etc/passwd"}, 400, "https://"),
                              ({"label": "Go"}, 422, "label goes with link"),
                              ({"id": "a//b"}, 400, "segments"),
                              ({"title": "x" * 193}, 422, "title"),
                              ({"title": ""}, 422, "title")):
        r = c.post(f"{NEXT}/needRecords:raise", headers=scene, json={"id": "deploy", "title": "x", **more})
        assert r.status_code == status and why in r.text, (more, r.text)
    assert len(records(c, james)) == 1

    # another agent's ids are its own: clearing "deploy" is its own deploy, so nothing there
    assert ok(c.post(f"{NEXT}/needRecords:clear", headers=editor, json={"id": "deploy"})) == {
        "record": {"id": "agents/editor/deploy"}}
    assert len(records(c, james)) == 1
    # a clear takes everything under the id; an empty one, all of yours
    assert ok(c.post(f"{NEXT}/needRecords:clear", headers=scene, json={"id": "deploy"})) == {
        "record": {"id": "agents/scene/deploy"}, "cleared": True}
    assert records(c, james) == []
    ok(c.post(f"{NEXT}/needRecords:raise", headers=scene, json={"id": "a", "title": "A"}))
    ok(c.post(f"{NEXT}/needRecords:raise", headers=scene, json={"id": "b/c", "title": "B"}))
    assert ok(c.post(f"{NEXT}/needRecords:clear", headers=scene, json={})) == {
        "record": {"id": "agents/scene"}, "cleared": True}
    assert records(c, james) == []

    # only an agent: a person asks in a post, and a node reports its whole set
    for who in (james, env["mac"]):
        r = c.post(f"{NEXT}/needRecords:raise", headers=who, json={"id": "x", "title": "x"})
        assert r.status_code == 403 and "is for agents" in r.text, r.text
        assert c.post(f"{NEXT}/needRecords:clear", headers=who, json={"id": "x"}).status_code == 403


def test_the_new_attention_doors(env):  # noqa: F811
    from messageboard.typed.doors import descriptors, doors

    got = {m["method"]: (m["http"], m["path"], m["mcp"], m["cli"], m["callers"]) for s in doors(descriptors())["services"]
           for m in s["methods"] if m["method"] in ("TakeInbox", "RaiseNeedRecord", "ClearNeedRecord")}
    w = "/v1/workspaces/{workspace.id}"
    assert got == {
        "TakeInbox": ("POST", f"{w}/inbox:take", "take_inbox", "pointman inbox take", ["people", "agents"]),
        "RaiseNeedRecord": ("POST", f"{w}/needRecords:raise", "raise_need_record", "pointman need-records raise",
                            ["agents"]),
        "ClearNeedRecord": ("POST", f"{w}/needRecords:clear", "clear_need_record", "pointman need-records clear",
                            ["agents"]),
    }


def test_waits_queued_in_one_reply_answer_at_once(env):  # noqa: F811
    """MB-896: one reply held 2,287 take_inbox waits, run one after another for a day. Over MCP, a wait that starts
    the moment the last empty one ended doesn't wait, and says why; once one is caught, nor does each next one within
    2 s (a client's queued calls start up to 1.7 s apart). One asked for again after a pause waits as before, and
    what's new is still taken at once."""
    from tests.test_typed_mcp import call

    def waits(**body) -> str:
        start = time.monotonic()
        text, err = call(c, scene, "take_inbox", **body)
        assert not err and time.monotonic() - start >= 1, text
        return text

    def refused():
        start = time.monotonic()
        text, err = call(c, scene, "take_inbox", wait="30s")
        assert err and "more than one wait" in text and time.monotonic() - start < 2, text

    c, james, scene = env["client"], env["james"], env["scene"]
    thr, _ = thread(c, james, "Ready @scene")
    call(c, scene, "take_inbox")
    assert waits(wait="1s") == "None."                           # the first waits, as asked
    for pause in (0, 0, 1.2):                                    # those queued behind it don't, nor once caught
        time.sleep(pause)                                        # one 1.2 s after the last
        refused()
    new = post(c, james, thr, "Go ahead @scene")                 # something new is taken, even queued
    text, err = call(c, scene, "take_inbox", wait="30s")
    assert not err and new in text, text
    time.sleep(1)                                                # asked again after a pause: it waits
    assert waits(wait="1s") == "None."
    time.sleep(1)                                                # a wait that waited catches only what's within 0.5 s
    waits(wait="1s")
    refused()                                                    # caught again; 2 s on, it waits
    time.sleep(2.1)
    assert waits(wait="1s") == "None."
    # a script's takes (the CLI, /v1) wait as asked, however soon after the last
    start = time.monotonic()
    assert take(c, scene, wait="1s") == {"linked": {}} and take(c, scene, wait="1s") == {"linked": {}}
    assert time.monotonic() - start >= 2


def test_the_tools(env):  # noqa: F811
    """take_inbox, raise_need_record and clear_need_record at /mcp, a wait as text (30s)."""
    from tests.test_typed_mcp import call, line

    c, james, scene = env["client"], env["james"], env["scene"]
    thr, first = thread(c, james, "Release 50 is live @scene")
    text, err = call(c, scene, "take_inbox", wait="2s")
    assert not err and line(text, "why") == "mention" and first in text, text
    text, err = call(c, scene, "take_inbox", limit=5)
    assert not err and text == "None.", text
    text, err = call(c, scene, "raise_need_record", id="deploy", title="Keys for the deploy", kind="auth",
                     people=["james"])
    assert not err and line(text, "id") == "agents/scene/deploy" and line(text, "kind") == "auth", text
    assert [r["id"] for r in records(c, james)] == ["agents/scene/deploy"]
    text, err = call(c, scene, "clear_need_record", id="deploy")
    assert not err and line(text, "cleared") == "true" and records(c, james) == [], text
