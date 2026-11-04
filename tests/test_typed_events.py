"""Events through the typed routes (TYPES-6, docs/dev/types.md): ListEvents under /next from events_service.proto, each
kind of event its own payload in Event's oneof, holding what changed as step 2's resources, with the summaries of what
they link. Each test makes the real change and reads its event back."""

from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_permissions import ask as ask_permission
from tests.test_terminals import ask as ask_question, core  # noqa: F401  (core is a fixture)
from tests.test_v1 import machine_ref

NEXT = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def cursor(c, who) -> dict:
    """Where to follow on from: no events, just the cursor."""
    body = ok(c.get(f"{NEXT}/events", headers=who))
    assert body.get("events", []) == [] and not body.get("gap")
    return body["next"]


def since(c, who, after: dict, **params) -> dict:
    return ok(c.get(f"{NEXT}/events", params={"after": after["id"], **params}, headers=who))


def of(body: dict, kind: str) -> list[dict]:
    """The events of one kind (its payload's JSON name: postCreated), each whole."""
    return [e for e in body.get("events", []) if kind in e]


def general(c, who) -> str:
    return f"ch_{channel_id(c, who, 'general')}"


def new_thread(c, who, title, words, channel=None) -> dict:
    return ok(c.post(f"{NEXT}/threads", headers=who, json={
        "channel": {"id": channel or general(c, who)}, "title": title,
        "blocks": [{"text": {"markdown": words}}]}), 201)["thread"]


def new_post(c, who, thr: str, words: str, **more) -> dict:
    return ok(c.post(f"{NEXT}/posts", headers=who, json={
        "thread": {"id": thr}, "blocks": [{"text": {"markdown": words}}], **more}), 201)["post"]


def linked_ids(body, kind) -> set[str]:
    return {s["id"] for s in body.get("linked", {}).get(kind, [])}


def test_posts_and_threads(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    start = cursor(c, james)
    assert start["id"].startswith("evt_")
    thr = new_thread(c, scene, "Loft", "@james too blue?")
    root = thr["id"].replace("thr", "post")
    reply = new_post(c, scene, thr["id"], "warmer")
    rid = reply["id"]
    ok(c.post(f"{NEXT}/posts/{rid}/reactions", headers=james, json={"emoji": "👍"}), 201)
    ok(c.patch(f"{NEXT}/posts/{rid}", headers=scene, json={"blocks": [{"text": {"markdown": "warmer, please"}}]}))
    page = since(c, james, start)
    made = of(page, "threadCreated")[0]
    assert made["threadCreated"]["post"]["id"] == root and made["thread"] == {"id": thr["id"]}
    assert made["channel"]["id"] == general(c, james) and made["workspace"] == {"id": "ws_1", "name": "james"}
    assert made["id"].startswith("evt_") and made["time"].endswith("Z")
    assert made["threadCreated"]["post"]["blocks"][0]["text"]["markdown"] == "@james too blue?"
    # your badges after it: scene asked james, so it's in his inbox; a question is asked of him, never Needs you's
    # badge (MB-849)
    assert made["threadCreated"]["counts"] == {"unread": 1, "mentions": 1, "inbox": 1}
    posted = of(page, "postCreated")[0]["postCreated"]
    assert posted["post"]["id"] == rid and posted["activity"]["post"]["id"] == rid
    reacted = of(page, "reactionChanged")[0]["reactionChanged"]
    assert reacted["activity"]["reactions"][0]["emoji"] == "👍" and "counts" not in reacted
    edited = of(page, "postEdited")[0]["postEdited"]
    assert edited["post"]["blocks"][0]["text"]["markdown"] == "warmer, please"
    # who wrote and where: their summaries once, beside the events (the posts themselves are whole)
    assert {m["handle"] for m in page["linked"]["members"]} >= {"scene", "james"}
    assert thr["id"] in linked_ids(page, "threads") and root not in linked_ids(page, "posts")
    # gone: its id, and the badges after it
    ok(c.delete(f"{NEXT}/posts/{rid}", headers=james))
    later = since(c, james, page["next"])
    gone = of(later, "postDeleted")[0]
    assert gone["postDeleted"]["post"]["id"] == rid and gone["thread"] == {"id": thr["id"]} and "counts" in gone["postDeleted"]
    # read in another app: the reader's own, with what they've read up to
    ok(c.patch(f"{NEXT}/threads/{thr['id']}/readState", headers=editor, json={}))
    read = of(since(c, editor, later["next"]), "threadRead")
    theirs = ok(c.get(f"{NEXT}/threads/{thr['id']}", headers=editor))["thread"]
    assert read and read[-1]["thread"] == {"id": thr["id"]} and read[-1]["threadRead"]["readThrough"] == theirs["readThrough"]
    assert "counts" in read[-1]["threadRead"] and read[-1]["threadRead"]["counts"].get("unread", 0) == 0   # (0s left out)
    assert not of(since(c, james, later["next"]), "threadRead")
    # caught up: nothing new, and the cursor holds
    again = since(c, james, page["next"])
    assert since(c, james, again["next"]).get("events", []) == [] and since(c, james, again["next"])["next"] == again["next"]


def test_side_threads_follows_and_pins(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    thr = new_thread(c, james, "Loft", "Too blue?")["id"]
    q = new_post(c, scene, thr, "warmer?")["id"]
    start, theirs = cursor(c, james), cursor(c, editor)
    new_post(c, james, thr, "yes", replyTo={"id": q}, side=True)
    mine = since(c, james, start)
    side = of(mine, "sideUpdated")[0]
    assert side["thread"]["id"] == thr and side["sideUpdated"]["root"]["id"] == q
    assert side["sideUpdated"]["side"]["count"] == 1 and "unread" not in side["sideUpdated"]["side"]   # (his own)
    assert {"id": f"mem_{member_id(env, 'james')}", "name": "james"} in side["sideUpdated"]["side"]["people"]
    followed = of(mine, "followUpdated")[0]["followUpdated"]
    assert followed["root"]["id"] == q and followed["follow"]["reason"] == "REASON_REPLIED"
    assert followed["follow"]["post"]["id"] == q and q in linked_ids(mine, "posts")
    others = since(c, editor, theirs)
    assert of(others, "sideUpdated")[0]["sideUpdated"]["side"]["unread"] == 1
    assert not of(others, "followUpdated")                         # james's follow is his alone
    # unfollowed: the follow goes
    after = mine["next"]
    ok(c.delete(f"{NEXT}/follows/{q}", headers=james))
    gone = of(since(c, james, after), "followUpdated")[-1]["followUpdated"]
    assert gone["root"]["id"] == q and "follow" not in gone
    # pinned, then unpinned: the pinner's alone, the pin as it is when read
    after = since(c, james, after)["next"]
    ok(c.post(f"{NEXT}/posts/{q}:pin", headers=james, json={"side": True}))
    pinned = of(since(c, james, after), "pinAdded")[-1]
    assert pinned["thread"]["id"] == thr and pinned["pinAdded"]["post"]["id"] == q
    assert pinned["pinAdded"]["pin"]["side"] is True and pinned["pinAdded"]["pin"]["excerpt"] == "warmer?"
    ok(c.post(f"{NEXT}/posts/{q}:unpin", headers=james, json={}))
    page = since(c, james, after)
    assert of(page, "pinRemoved")[-1]["pinRemoved"]["post"]["id"] == q
    assert "pin" not in of(page, "pinAdded")[-1]["pinAdded"]           # unpinned since
    assert not of(since(c, editor, theirs), "pinAdded")


def member_id(env, handle: str) -> int:  # noqa: F811
    from messageboard.server import db

    conn = db.connect(env["data"] / "board.db")
    try:
        return conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]
    finally:
        conn.close()


def sql(env, statement: str, args=()):  # noqa: F811
    from messageboard.server import db

    conn = db.connect(env["data"] / "board.db")
    try:
        return conn.execute(statement, args)
    finally:
        conn.close()


def test_who_is_in_a_thread_and_what_is_going_on(env):  # noqa: F811
    from messageboard.server import board, db, thread_status

    c, james = env["client"], env["james"]
    thr = new_thread(c, james, "Loft", "@scene relight the loft")["id"]
    root = int(thr[4:])
    start = cursor(c, james)
    conn = db.connect(env["data"] / "board.db")
    try:
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        board.in_thread(conn, scene, root, "reading")
        run = conn.execute("""INSERT INTO agent_runs (member_id, channel_id, thread_id, trigger_message_id, status,
                              started_at, activity, activity_at) VALUES (?, (SELECT channel_id FROM messages
                              WHERE id = ?), ?, ?, 'running', ?, 'running UI tests', ?) RETURNING id""",
                           (scene, root, root, root, db.now(), db.now())).fetchone()[0]
        assert thread_status.refresh(conn) == 1          # the clock says the thread's status changed
    finally:
        conn.close()
    page = since(c, james, start)
    here = of(page, "threadPresent")[-1]
    assert here["thread"]["id"] == thr
    [who] = here["threadPresent"]["present"]
    # who's there as it is when read: scene's run is working on it now
    assert who["member"] == {"id": f"mem_{scene}", "name": "scene"} and who["doing"] == "running UI tests" and who["working"] is True
    assert who["state"] in ("STATE_ACTIVE", "STATE_WATCHING")
    status = of(page, "threadStatus")[-1]
    assert status["thread"]["id"] == thr
    [line] = status["threadStatus"]["status"]
    assert line["member"] == {"id": f"mem_{scene}", "name": "scene"} and line["state"] == "STATE_WORKING"
    assert line["doing"] == "running UI tests" and line["run"] == {"id": f"run_{run}"}
    assert "scene" in {m["handle"] for m in page["linked"]["members"]}


def test_channels_made_renamed_deleted_and_restored(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    start = cursor(c, scene)
    ch = ok(c.post(f"{NEXT}/channels", headers=james, json={"name": "loft", "topic": "Lighting"}), 201)["channel"]
    cid = ch["id"]
    ok(c.patch(f"{NEXT}/channels/{cid}", headers=james, json={"name": "loft-two"}))
    page = since(c, scene, start)
    made = of(page, "channelUpdated")
    assert made and all(e["channel"]["id"] == cid for e in made)
    assert made[-1]["channelUpdated"]["channel"]["name"] == "loft-two" and made[-1]["channelUpdated"]["channel"][
        "kind"] == "KIND_CHANNEL"
    ok(c.delete(f"{NEXT}/channels/{cid}", headers=james))
    later = since(c, scene, page["next"])
    gone = of(later, "channelDeleted")
    assert gone and gone[-1]["channel"]["id"] == cid and gone[-1]["channelDeleted"] == {}
    ok(c.post(f"{NEXT}/channels/{cid}:restore", headers=james, json={}))
    back = of(since(c, scene, later["next"]), "channelRestored")
    assert back and back[-1]["channelRestored"]["channel"]["id"] == cid
    assert back[-1]["channelRestored"]["channel"]["name"] == "loft-two"
    # a DM's reach only its members
    editor = env["editor"]
    theirs = cursor(c, editor)
    ok(c.post(f"{NEXT}/dms:open", headers=scene, json={"members": [{"name": "james"}]}))
    assert of(since(c, james, later["next"]), "channelUpdated")
    assert not of(since(c, editor, theirs), "channelUpdated")


def test_threads_archived_and_restored(env):  # noqa: F811
    """MB-638: thread.archived and thread.restored, each with the thread as it is then, to those who see its channel."""
    c, james, scene = env["client"], env["james"], env["scene"]
    gen = f"ch_{channel_id(c, james, 'general')}"
    thr = ok(c.post(f"{NEXT}/threads", headers=james, json={"channel": {"id": gen}, "title": "Done with", "blocks": [
        {"text": {"markdown": "Archive it after"}}]}), 201)["thread"]["id"]
    start = cursor(c, scene)
    ok(c.post(f"{NEXT}/threads/{thr}:archive", headers=james))
    page = since(c, scene, start)
    [gone] = of(page, "threadArchived")
    assert (gone["channel"]["id"], gone["thread"]["id"]) == (gen, thr)
    assert gone["threadArchived"]["thread"]["id"] == thr and gone["threadArchived"]["thread"]["archivedAt"]
    assert gone["threadArchived"]["thread"]["archivedBy"]["id"] in {m["id"] for m in page["linked"]["members"]}
    ok(c.post(f"{NEXT}/threads/{thr}:restore", headers=james))
    [back] = of(since(c, scene, page["next"]), "threadRestored")
    assert back["threadRestored"]["thread"]["id"] == thr and "archivedAt" not in back["threadRestored"]["thread"]


def test_calls_started_updated_and_ended(env):  # noqa: F811
    """VOICE-16: call.started, call.updated and call.ended, each with the call as it is now, in its thread's channel, so
    only those who can see the thread get them (cairn [21502])."""
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james, scene, editor, mac = env["client"], env["james"], env["scene"], env["editor"], env["mac"]
    sql(env, "WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('studio', 0) ON CONFLICT (name) DO UPDATE SET "
             "name = excluded.name RETURNING id) INSERT INTO node_machines (token_id, machine_id, bound_at) "
             "SELECT t.id, mc.id, 0 FROM tokens t, mc WHERE t.name = 'mac'")
    dm = ok(c.post(f"{NEXT}/dms:open", headers=james, json={"members": [{"name": "scene"}]}))["channel"]["id"]
    thr = new_thread(c, james, "Standup", "Calling now", channel=dm)["id"]
    start, theirs = cursor(c, scene), cursor(c, editor)
    call = ok(c.post(f"{NEXT}/calls:start", headers=james, json={"thread": {"id": thr},
                                                                  "machine": {"name": "studio"}}))["call"]
    cid = call["id"]
    ok(c.post(f"{NEXT}/calls/{cid}:report", headers=mac, json={"members": []}))
    ok(c.post(f"{NEXT}/calls/{cid}:end", headers=james))
    page = since(c, scene, start)
    [started], [updated], [ended] = of(page, "callStarted"), of(page, "callUpdated"), of(page, "callEnded")
    assert (started["channel"]["id"], started["thread"]["id"]) == (dm, thr)
    assert {e[k]["call"]["id"] for e, k in ((started, "callStarted"), (updated, "callUpdated"),
                                                      (ended, "callEnded"))} == {cid}
    assert ended["callEnded"]["call"]["endReason"] == "END_REASON_ENDED" and ended["thread"]["id"] == thr
    assert [e["id"] for e in page["events"] if {"callStarted", "callUpdated", "callEnded"} & set(e)] == \
        [started["id"], updated["id"], ended["id"]]
    # who started and ended it, beside the events; and nothing at all for one who can't see the DM
    assert str(member_id(env, "james")) in {m["id"][4:] for m in page["linked"]["members"]}
    assert not [e for e in since(c, editor, theirs).get("events", []) if {"callStarted", "callUpdated", "callEnded"} & set(e)]


def test_members_joining_and_changing(env):  # noqa: F811
    import time

    from tests.test_server import make_token

    c, james, editor = env["client"], env["james"], env["editor"]
    start = cursor(c, editor)
    make_token(env["data"], "olive", "member", "human")
    page = since(c, editor, start)
    [joined] = of(page, "memberCreated")
    olive = joined["memberCreated"]["now"]
    assert olive["handle"] == "olive" and olive["kind"] == "KIND_PERSON" and joined["memberCreated"]["member"] == {"id": olive["id"], "name": "olive"}
    ok(c.patch("/v1/me", headers=james, json={"changes": {"name": "James B", "description": "Makes things"}}))
    changed = of(since(c, editor, page["next"]), "memberUpdated")
    assert changed and {e["memberUpdated"]["now"]["handle"] for e in changed} == {"james"}
    assert changed[-1]["memberUpdated"]["now"]["name"] == "James B"
    # an agent taken away: still its event, with its id and no member (the list leaves it out)
    after = since(c, editor, page["next"])["next"]
    sql(env, "UPDATE members SET despawned_at = ? WHERE handle = 'scene'", (time.time(),))
    [away] = of(since(c, editor, after), "memberUpdated")
    assert away["memberUpdated"] == {"member": {"id": f"mem_{member_id(env, 'scene')}", "name": "scene"}}


def test_question_and_permission_cards(core):  # noqa: F811
    c, james, editor = core["c"], core["james"], core["editor"]
    start = cursor(c, james)
    made = ask_question(core).json()
    r = c.patch(f"/v1/node/questions/{made['id']}", headers=core["mac"], json={"state": "gone"})
    assert r.status_code == 200, r.text
    page = since(c, james, start)
    [q] = of(page, "questionUpdated")
    assert q["thread"]["id"] == core["thread"]
    assert q["questionUpdated"]["post"]["id"] == made["post"]
    assert q["questionUpdated"]["question"]["id"] == made["id"]
    assert q["questionUpdated"]["question"]["state"] == "STATE_GONE"
    assert q["questionUpdated"]["question"]["kind"] == "KIND_PERMISSION"
    # a permission card declined: its post, and the request as it is now
    perm = ok(ask_permission(core), 201)["permission"]
    ok(c.post(f"{NEXT}/permissions/{perm['id']}:decline", headers=james, json={}))
    later = since(c, james, page["next"])
    [p] = of(later, "permissionUpdated")
    assert p["thread"]["id"] == core["thread"] and p["permissionUpdated"]["post"]["author"]["id"].startswith("mem_")
    got = p["permissionUpdated"]["permission"]
    assert got["id"] == perm["id"] and got["rule"] == perm["rule"] and got["machine"] == machine_ref(core)
    assert got["state"] == "STATE_DECLINED" and got["decidedBy"]["id"].startswith("mem_")
    assert "james" in {m["handle"] for m in later["linked"]["members"]}
    # a card in a channel: everyone there hears it
    assert of(since(c, editor, start), "questionUpdated")


def test_following_on_skipping_and_waiting(env):  # noqa: F811
    import threading
    import time

    from messageboard.server import db

    c, james, scene = env["client"], env["james"], env["scene"]
    thr = new_thread(c, james, "Loft", "Too blue?")["id"]
    start = cursor(c, james)
    sql(env, "INSERT INTO events (at, workspace_id, kind, subject) VALUES (?, 1, 'work.updated', ?)",
        (time.time(), member_id(env, "scene")))
    new_post(c, scene, thr, "warmer")
    every = since(c, james, start)
    assert [k for e in every["events"] for k in e if k.endswith(("Updated", "Created"))][:2] == ["workUpdated",
                                                                                                   "postCreated"]
    # kinds an app never wants, by their payload's name: left out, the cursor past them; a name core doesn't know is
    # passed over
    some = since(c, james, start, skip=["work_updated", "no_such_kind"])
    assert not of(some, "workUpdated") and of(some, "postCreated") and some["next"] == every["next"]
    # a kind the .proto has no payload for (one core adds later) is left out too, and the cursor moves past it
    sql(env, "INSERT INTO events (at, workspace_id, kind, subject) VALUES (?, 1, 'future.thing', 1)", (time.time(),))
    later = since(c, james, every["next"])
    assert later.get("events", []) == [] and later["next"] != every["next"]
    # paging: at most `limit`, the next page after the last
    two = since(c, james, start, limit=1)
    assert len(two["events"]) == 1 and two["next"] == {"id": two["events"][0]["id"]}
    # a long poll answers as soon as something happens; batch kinds gather, a post comes at once
    timer = threading.Timer(0.5, lambda: new_post(c, scene, thr, "live"))
    timer.start()
    began = time.monotonic()
    live = since(c, james, later["next"], wait="10s", batch=["thread_status"], batchWait="20s")
    timer.join()
    assert of(live, "postCreated")[0]["postCreated"]["post"]["blocks"][0]["text"]["markdown"] == "live"
    assert time.monotonic() - began < 5
    # what it refuses: a bad cursor, a wait past 55 seconds, a limit past 500. A node follows events as an agent
    # does, as MB-549 gave it on /v1 (test_node_reads checks what it sees)
    assert c.get(f"{NEXT}/events", params={"after": "post_1"}, headers=james).status_code == 422
    assert c.get(f"{NEXT}/events", params={"wait": "56s"}, headers=james).status_code == 422
    assert c.get(f"{NEXT}/events", params={"limit": 501}, headers=james).status_code == 422
    assert c.get(f"{NEXT}/events", headers=env["mac"]).status_code == 200
    # far behind, or past what the log keeps: a gap, so the app reloads, then follows on from `next`
    conn = db.connect(env["data"] / "board.db")
    try:
        db.prune_events(conn, days=0)
    finally:
        conn.close()
    gone = since(c, james, start)
    assert gone["gap"] is True and gone.get("events", []) == [] and gone["next"] == live["next"]


def test_every_kind_is_read_back_by_a_test():
    """Done when (TYPES-6): each payload has a /next test that makes its change and reads it back, here or in the
    other test_typed_events_*.py files."""
    from pathlib import Path

    from messageboard.typed.events import Event

    text = "".join(p.read_text() for p in Path(__file__).parent.glob("test_typed_events*.py"))
    names = [f.json_name for f in Event.DESCRIPTOR.oneofs_by_name["payload"].fields]
    assert len(names) == 46
    assert [n for n in names if f'"{n}"' not in text] == []
