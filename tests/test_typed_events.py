"""Events through the typed routes (TYPES-6, docs/dev/types.md; the flatter board, docs/dev/flatter-board.md): ListEvents
from events_service.proto, each kind of event its own payload in Event's oneof, holding what changed as step 2's
resources, with the summaries of what they link. Each test makes the real change and reads its event back."""

import pytest

from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_node_reads import settled
from tests.test_permissions import ask as ask_permission
from tests.test_terminals import ask as ask_question, core  # noqa: F401  (core is a fixture)
from tests.test_v1 import machine_ref

pytestmark = pytest.mark.both_cores     # ListEvents: the Rust core answers it too (events.rs)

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
    """#general, the channel a new board starts with (in Browse until you're in it, then in your list): its id."""
    browsed = ok(c.post(f"{NEXT}/channels:browse", headers=who, json={"query": "general"})).get("channels", [])
    mine = ok(c.get(f"{NEXT}/channels", headers=who)).get("channels", [])
    return next(ch["id"] for ch in browsed + mine if ch.get("name") == "general")


def new_channel(c, who, name, words=None, **more) -> dict:
    """A channel made with CreateChannel, `words` its first post: the channel."""
    blocks = {"blocks": [{"text": {"markdown": words}}]} if words else {}
    return ok(c.post(f"{NEXT}/channels", headers=who, json={"name": name, **blocks, **more}), 201)["channel"]


def new_post(c, who, where: str, words: str, **more) -> dict:
    """A post in channel `where` (ch_N), or a reply in the thread of post `where` (post_N)."""
    at = {"in_thread" if where.startswith("post_") else "channel": {"id": where}}
    return ok(c.post(f"{NEXT}/posts", headers=who, json={
        **at, "blocks": [{"text": {"markdown": words}}], **more}), 201)["post"]


def first_post(c, who, ch: str) -> str:
    """A channel's first post: its id."""
    return ok(c.get(f"{NEXT}/posts", headers=who, params={"channel": ch, "limit": 1}))["posts"][0]["id"]


def linked_ids(body, kind) -> set[str]:
    return {s["id"] for s in body.get("linked", {}).get(kind, [])}


def test_posts_and_channels(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    start = cursor(c, james)
    assert start["id"].startswith("evt_")
    ch = new_channel(c, scene, "Loft", "@james too blue?")
    cid, root = ch["id"], ch["lastPost"]["id"]
    reply = new_post(c, scene, root, "warmer")
    rid = reply["id"]
    ok(c.post(f"{NEXT}/posts/{rid}/reactions", headers=james, json={"emoji": "👍"}), 201)
    ok(c.patch(f"{NEXT}/posts/{rid}", headers=scene, json={"blocks": [{"text": {"markdown": "warmer, please"}}]}))
    page = since(c, james, start)
    [made] = of(page, "channelCreated")
    assert made["channel"] == {"id": cid} and made["workspace"]["id"] == "ws_1"
    assert made["channelCreated"]["channel"]["id"] == cid and made["channelCreated"]["channel"]["name"] == "Loft"
    assert made["id"].startswith("evt_") and made["time"].endswith("Z")
    posted = {e["postCreated"]["post"]["id"]: e for e in of(page, "postCreated")}
    first = posted[root]
    assert first["channel"] == {"id": cid} and "inThread" not in first
    assert first["postCreated"]["post"]["blocks"][0]["text"]["markdown"] == "@james too blue?"
    # your badges after it: scene asked james, so it's in his inbox; a question is asked of him, never Needs you's
    # badge (MB-849)
    assert first["postCreated"]["counts"] == {"unread": 1, "mentions": 1, "inbox": 1}
    # a reply: in its post's thread, both on the event and on the post
    answer = posted[rid]
    assert answer["channel"] == {"id": cid} and answer["inThread"] == {"id": root}
    assert answer["postCreated"]["post"]["inThread"] == {"id": root} and answer["postCreated"]["activity"]["post"]["id"] == rid
    # its thread's count and newest reply changed: thread.updated, the thread by its first post
    thread = of(page, "threadUpdated")[-1]["threadUpdated"]["thread"]
    assert thread["post"] == {"id": root} and thread["channel"] == {"id": cid} and thread["replies"] == 1
    reacted = of(page, "reactionChanged")[0]["reactionChanged"]
    assert reacted["activity"]["reactions"][0]["emoji"] == "👍" and "counts" not in reacted
    edited = of(page, "postEdited")[0]["postEdited"]
    assert edited["post"]["blocks"][0]["text"]["markdown"] == "warmer, please"
    # who wrote: their summaries once, beside the events (the posts themselves are whole)
    assert {m["handle"] for m in page["linked"]["members"]} >= {"scene", "james"}
    assert root not in linked_ids(page, "posts")
    # gone: its id, and the badges after it
    ok(c.delete(f"{NEXT}/posts/{rid}", headers=james))
    later = since(c, james, page["next"])
    gone = of(later, "postDeleted")[0]
    assert gone["postDeleted"]["post"]["id"] == rid and gone["channel"] == {"id": cid} and "counts" in gone["postDeleted"]
    # read in another app: the reader's own, with what they've read up to
    ok(c.post(f"{NEXT}/channels/{cid}:join", headers=editor, json={}))
    new_post(c, scene, cid, "and the floor")
    ok(c.patch(f"{NEXT}/channels/{cid}/readState", headers=editor, json={}))
    read = of(since(c, editor, later["next"]), "channelRead")
    theirs = ok(c.get(f"{NEXT}/channels/{cid}", headers=editor))["channel"]
    assert read and read[-1]["channel"] == {"id": cid} and read[-1]["channelRead"]["readThrough"] == theirs["readThrough"]
    assert "counts" in read[-1]["channelRead"] and read[-1]["channelRead"]["counts"].get("unread", 0) == 0   # (0s left out)
    assert not of(since(c, james, later["next"]), "channelRead")
    # caught up: nothing new, and the cursor holds, once the Needs you watch has written what these posts left
    # (its needs_you.changed comes a moment after a post, on its own)
    settled(env)
    again = since(c, james, page["next"])
    assert since(c, james, again["next"]).get("events", []) == [] and since(c, james, again["next"])["next"] == again["next"]


def test_threads_follows_reads_and_pins(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    ch = new_channel(c, james, "Loft", "Too blue?")["id"]
    q = new_post(c, scene, ch, "warmer?")["id"]
    start, theirs = cursor(c, james), cursor(c, editor)
    new_post(c, james, q, "yes", reply_to={"id": q})
    mine = since(c, james, start)
    updated = of(mine, "threadUpdated")[0]
    assert updated["channel"]["id"] == ch and updated["threadUpdated"]["thread"]["post"]["id"] == q
    thread = updated["threadUpdated"]["thread"]
    assert thread["replies"] == 1 and "unread" not in thread   # (his own)
    assert {"id": f"mem_{member_id(env, 'james')}", "name": "james"} in thread["people"]
    followed = of(mine, "followUpdated")[0]["followUpdated"]
    assert followed["root"]["id"] == q and followed["follow"]["reason"] == "REASON_REPLIED"
    assert followed["follow"]["post"]["id"] == q and q in linked_ids(mine, "posts")
    others = since(c, editor, theirs)
    assert of(others, "threadUpdated")[0]["threadUpdated"]["thread"]["unread"] == 1
    assert not of(others, "followUpdated")                         # james's follow is his alone
    # a reply he hasn't read, then read in another app: thread.read, his alone
    after = mine["next"]
    last = new_post(c, scene, q, "warmer it is")["id"]
    ok(c.patch(f"{NEXT}/threads/{q}/readState", headers=james, json={"through": {"id": last}}))
    [read] = of(since(c, james, after), "threadRead")
    assert read["threadRead"]["readThrough"] == {"id": last} and read["channel"]["id"] == ch
    assert not of(since(c, editor, after), "threadRead")
    # unfollowed: the follow goes
    after = since(c, james, after)["next"]
    ok(c.delete(f"{NEXT}/follows/{q}", headers=james))
    gone = of(since(c, james, after), "followUpdated")[-1]["followUpdated"]
    assert gone["root"]["id"] == q and "follow" not in gone
    # pinned with its thread, then unpinned: the pinner's alone, the pin as it is when read
    after = since(c, james, after)["next"]
    ok(c.post(f"{NEXT}/posts/{q}:pin", headers=james, json={"with_thread": True}))
    pinned = of(since(c, james, after), "pinAdded")[-1]
    assert pinned["channel"]["id"] == ch and pinned["pinAdded"]["post"]["id"] == q
    assert pinned["pinAdded"]["pin"]["withThread"] is True and pinned["pinAdded"]["pin"]["excerpt"] == "warmer?"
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


def test_who_is_in_a_channel_and_what_is_going_on(env):  # noqa: F811
    from messageboard.server import board, db, thread_status

    c, james = env["client"], env["james"]
    ch = new_channel(c, james, "Loft", "@scene relight the loft")
    cid, root = int(ch["id"][3:]), int(ch["lastPost"]["id"][5:])
    start = cursor(c, james)
    conn = db.connect(env["data"] / "board.db")
    try:
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        board.in_channel(conn, scene, cid, "reading")
        run = conn.execute("""INSERT INTO agent_runs (member_id, channel_id, trigger_message_id, status, started_at,
                              activity, activity_at) VALUES (?, ?, ?, 'running', ?, 'running UI tests', ?)
                              RETURNING id""", (scene, cid, root, db.now(), db.now())).fetchone()[0]
        assert thread_status.refresh(conn) == 1          # the clock says the channel's status changed
    finally:
        conn.close()
    page = since(c, james, start)
    here = of(page, "channelPresent")[-1]
    assert here["channel"]["id"] == ch["id"]
    [who] = here["channelPresent"]["present"]
    # who's there as it is when read: scene's run is working in it now
    assert who["member"] == {"id": f"mem_{scene}", "name": "scene"} and who["doing"] == "running UI tests" and who["working"] is True
    assert who["state"] in ("STATE_ACTIVE", "STATE_WATCHING")
    status = of(page, "channelStatus")[-1]
    assert status["channel"]["id"] == ch["id"]
    [line] = status["channelStatus"]["status"]
    assert line["member"] == {"id": f"mem_{scene}", "name": "scene"} and line["state"] == "STATE_WORKING"
    assert line["doing"] == "running UI tests" and line["run"] == {"id": f"run_{run}"}
    assert "scene" in {m["handle"] for m in page["linked"]["members"]}


def test_channels_made_renamed_joined_archived_and_restored(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    start = cursor(c, scene)
    ch = ok(c.post(f"{NEXT}/channels", headers=james, json={"name": "loft", "topic": "Lighting"}), 201)["channel"]
    cid = ch["id"]
    ok(c.patch(f"{NEXT}/channels/{cid}", headers=james, json={"name": "loft-two"}))
    page = since(c, scene, start)
    [made] = of(page, "channelCreated")
    assert made["channel"]["id"] == cid and made["channelCreated"]["channel"]["kind"] == "KIND_CHANNEL"
    renamed = of(page, "channelUpdated")
    assert renamed and all(e["channel"]["id"] == cid for e in renamed)
    assert renamed[-1]["channelUpdated"]["channel"]["name"] == "loft-two"    # as it is when read
    # someone joins and leaves: channel.members, who and whether they're in it now
    ok(c.post(f"{NEXT}/channels/{cid}:join", headers=scene, json={}))
    joined = of(since(c, james, page["next"]), "channelMembers")
    assert joined[-1]["channel"]["id"] == cid
    assert joined[-1]["channelMembers"]["member"] == {"id": f"mem_{member_id(env, 'scene')}", "name": "scene"}
    ok(c.post(f"{NEXT}/channels/{cid}:leave", headers=scene, json={}))
    left = of(since(c, james, page["next"]), "channelMembers")[-1]["channelMembers"]
    assert left["member"]["name"] == "scene" and not left.get("joined")
    # archived and restored (MB-638): the channel as it is then, to those who see it
    later = since(c, scene, page["next"])["next"]
    ok(c.post(f"{NEXT}/channels/{cid}:archive", headers=james, json={}))
    got = since(c, scene, later)
    [gone] = of(got, "channelArchived")
    assert gone["channel"]["id"] == cid and gone["channelArchived"]["channel"]["archivedAt"]
    assert gone["channelArchived"]["channel"]["archivedBy"]["id"] in {m["id"] for m in got["linked"]["members"]}
    ok(c.post(f"{NEXT}/channels/{cid}:restore", headers=james, json={}))
    [back] = of(since(c, scene, got["next"]), "channelRestored")
    assert back["channelRestored"]["channel"]["id"] == cid and back["channelRestored"]["channel"]["name"] == "loft-two"
    assert "archivedAt" not in back["channelRestored"]["channel"]
    # a person's groups: group.updated, theirs alone
    mine, theirs = cursor(c, james), cursor(c, editor)
    grp = ok(c.post(f"{NEXT}/groups", headers=james, json={"name": "Lighting"}), 201)["group"]
    ok(c.post(f"{NEXT}/channels/{cid}:move", headers=james, json={"group": {"id": grp["id"]}}))
    grouped = of(since(c, james, mine), "groupUpdated")
    assert grouped and grouped[-1]["groupUpdated"]["group"]["id"] == grp["id"]
    assert [x["id"] for x in grouped[-1]["groupUpdated"]["now"]["channels"]] == [cid]
    assert not of(since(c, editor, theirs), "groupUpdated")
    # a DM's reach only its members
    mine = since(c, james, mine)["next"]
    ok(c.post(f"{NEXT}/dms:open", headers=scene, json={"members": [{"name": "james"}]}))
    assert of(since(c, james, mine), "channelCreated")
    assert not of(since(c, editor, theirs), "channelCreated")


def test_calls_started_updated_and_ended(env):  # noqa: F811
    """VOICE-16: call.started, call.updated and call.ended, each with the call as it is now, in its channel, so only
    those who can see the channel get them (cairn [21502])."""
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james, scene, editor, mac = env["client"], env["james"], env["scene"], env["editor"], env["mac"]
    sql(env, "WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('studio', 0) ON CONFLICT (name) DO UPDATE SET "
             "name = excluded.name RETURNING id) INSERT INTO node_machines (token_id, machine_id, bound_at) "
             "SELECT t.id, mc.id, 0 FROM tokens t, mc WHERE t.name = 'mac'")
    dm = ok(c.post(f"{NEXT}/dms:open", headers=james, json={"members": [{"name": "scene"}]}))["channel"]["id"]
    new_post(c, james, dm, "Calling now")
    start, theirs = cursor(c, scene), cursor(c, editor)
    call = ok(c.post(f"{NEXT}/calls:start", headers=james, json={"channel": {"id": dm},
                                                                  "machine": {"name": "studio"}}))["call"]
    cid = call["id"]
    ok(c.post(f"{NEXT}/calls/{cid}:report", headers=mac, json={"members": []}))
    ok(c.post(f"{NEXT}/calls/{cid}:end", headers=james))
    page = since(c, scene, start)
    [started], [updated], [ended] = of(page, "callStarted"), of(page, "callUpdated"), of(page, "callEnded")
    assert started["channel"]["id"] == dm
    assert {e[k]["call"]["id"] for e, k in ((started, "callStarted"), (updated, "callUpdated"),
                                                      (ended, "callEnded"))} == {cid}
    assert ended["callEnded"]["call"]["endReason"] == "END_REASON_ENDED" and ended["channel"]["id"] == dm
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
    assert q["channel"]["id"] == core["channel"]
    assert q["questionUpdated"]["post"]["id"] == made["post"]
    assert q["questionUpdated"]["question"]["id"] == made["id"]
    assert q["questionUpdated"]["question"]["state"] == "STATE_GONE"
    assert q["questionUpdated"]["question"]["kind"] == "KIND_PERMISSION"
    # a permission card declined: its post, and the request as it is now
    perm = ok(ask_permission(core), 201)["permission"]
    ok(c.post(f"{NEXT}/permissions/{perm['id']}:decline", headers=james, json={}))
    later = since(c, james, page["next"])
    [p] = of(later, "permissionUpdated")
    assert p["channel"]["id"] == core["channel"] and p["permissionUpdated"]["post"]["author"]["id"].startswith("mem_")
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
    ch = new_channel(c, james, "Loft", "Too blue?")["id"]
    start = cursor(c, james)
    sql(env, "INSERT INTO events (at, workspace_id, kind, subject) VALUES (?, 1, 'work.updated', ?)",
        (time.time(), member_id(env, "scene")))
    new_post(c, scene, ch, "warmer")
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
    timer = threading.Timer(0.5, lambda: new_post(c, scene, ch, "live"))
    timer.start()
    began = time.monotonic()
    live = since(c, james, later["next"], wait="10s", batch=["channel_status"], batchWait="20s")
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
    assert len(names) == 47
    assert [n for n in names if f'"{n}"' not in text] == []
