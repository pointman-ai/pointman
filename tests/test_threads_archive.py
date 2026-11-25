"""Archived channels (MB-638; James, thread 649 [21265]): an archived channel can still be read, but nothing can be
posted or changed in it, by anyone or through any door, until a person restores it (loupe [21272], shipwright
[21281]). Your own pins and read state still work; its sync pauses, and restoring resumes it."""

from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_projects_archive import sql
from tests.test_replies import ok, say, start
from tests.test_server import make_token
from tests.test_typed_events import cursor, of, since
from tests.test_typed_projects import member

NEXT = "/v1/workspaces/ws_1"


def refused(r, by="james"):
    """Core's one refusal: a 409 on the channel, naming who archived it."""
    assert r.status_code == 409, r.text
    error = r.json()["error"]
    assert (error["code"], error["field"]) == ("conflict", "channel")
    assert error["message"].startswith(f"this channel was archived by @{by}: nothing can be posted or changed")


def ids(c, who, **params) -> list[str]:
    return [ch["id"] for ch in ok(c.get(f"{NEXT}/channels", headers=who, params=params)).get("channels", [])]


def test_an_archived_channel_reads_but_takes_no_changes(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = start(c, james, "Archive me", "The first post")["id"]
    other = start(c, james, "Stays open", "Still taking posts")["id"]
    reply = say(c, scene, ch, "A post")
    in_thread = say(c, scene, ch, "A reply", in_thread=reply["id"])
    after = cursor(c, james)

    archived = ok(c.post(f"{NEXT}/channels/{ch}:archive", headers=james))["channel"]
    assert archived["archivedAt"].endswith("Z") and archived["archivedBy"] == {"id": member(env, "james"), "name": "james"}
    # read as before
    got = ok(c.get(f"{NEXT}/channels/{ch}", headers=scene))["channel"]
    assert got["archivedAt"] == archived["archivedAt"]
    assert [p["id"] for p in ok(c.get(f"{NEXT}/posts", headers=scene, params={"channel": ch}))["posts"]][-1] == \
        reply["id"]
    assert [p["id"] for p in ok(c.get(f"{NEXT}/posts", headers=scene, params={"in_thread": reply["id"]}))["posts"]] == \
        [reply["id"], in_thread["id"]]

    # nothing new in it, from anyone: posts, replies in a thread, a slash command, edits, blocks, reactions, a new
    # name or a delete
    words = [{"text": {"markdown": "More"}}]
    refused(c.post(f"{NEXT}/posts", headers=scene, json={"channel": {"id": ch}, "blocks": words}))
    refused(c.post(f"{NEXT}/posts", headers=james, json={"inThread": {"id": reply["id"]}, "blocks": words,
                                                          "replyTo": {"id": reply["id"]}}))
    refused(c.post(f"{NEXT}/posts", headers=james, json={"channel": {"id": ch}, "blocks": [
        {"text": {"markdown": "/pin https://example.com/plan Plan"}}]}))
    post = reply["id"]
    refused(c.patch(f"{NEXT}/posts/{post}", headers=scene, json={"blocks": words}))
    refused(c.post(f"{NEXT}/posts/{post}/blocks", headers=scene, json={"block": {"text": {"markdown": "And"}}}))
    refused(c.post(f"{NEXT}/posts/{post}/reactions", headers=james, json={"emoji": "👀"}))
    refused(c.patch(f"{NEXT}/channels/{ch}", headers=james, json={"name": "Renamed", "update_mask": "name"}))
    refused(c.delete(f"{NEXT}/posts/{post}", headers=james))
    assert sql(env, "SELECT COUNT(*) FROM messages WHERE channel_id = ?", (int(ch[3:]),))[0][0] == 3
    # your own pins aren't the channel's: they still work, and so does another channel
    ok(c.post(f"{NEXT}/posts/{post}:pin", headers=james, json={}))
    say(c, scene, other, "Fine here")

    # the list: open ones, or only archived ones when asked
    assert other in ids(c, james) and ch not in ids(c, james)
    assert ids(c, james, archived=True) == [ch]

    # again answers it as it is; restored, it's open as it was
    assert ok(c.post(f"{NEXT}/channels/{ch}:archive", headers=james))["channel"]["archivedAt"] == archived["archivedAt"]
    restored = ok(c.post(f"{NEXT}/channels/{ch}:restore", headers=james))["channel"]
    assert "archivedAt" not in restored and "archivedBy" not in restored
    say(c, scene, ch, "Open again")
    assert ok(c.post(f"{NEXT}/channels/{ch}:restore", headers=james))["channel"]["id"] == ch
    # (a repeat makes no second event: test_typed_events reads them back)
    body = since(c, james, after)
    assert (len(of(body, "channelArchived")), len(of(body, "channelRestored"))) == (1, 1)


def test_only_people_archive_and_restore(env):  # noqa: F811
    """A person's both ways, so a tricked agent can't silence a channel: anyone in the workspace but guests."""
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    ch = start(c, james, "Who may", "Only people")["id"]
    assert c.post(f"{NEXT}/channels/{ch}:archive", headers=scene).status_code == 403   # an agent
    assert c.post(f"{NEXT}/channels/{ch}:archive", headers=mac).status_code == 403     # a node
    olive = make_token(env["data"], "olive", "member", "human")
    ok(c.post(f"{NEXT}/channels/{ch}:archive", headers=olive))
    assert c.post(f"{NEXT}/channels/{ch}:restore", headers=scene).status_code == 403
    sql(env, "UPDATE workspace_members SET role = 'guest' WHERE member_id = (SELECT id FROM members "
             "WHERE handle = 'olive') RETURNING member_id")
    r = c.post(f"{NEXT}/channels/{ch}:restore", headers=olive)
    assert r.status_code == 403 and "a guest can't archive or restore a channel" in r.json()["error"]["message"]
    ok(c.post(f"{NEXT}/channels/{ch}:restore", headers=james))


def test_an_agent_is_told_why(env):  # noqa: F811
    """An agent's tool gets the same words, so it knows to stop rather than try again; it can't restore one."""
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = start(c, james, "Told", "Archived next")["id"]
    ok(c.post(f"{NEXT}/channels/{ch}:archive", headers=james))
    text, err = call(c, scene, "create_post", channel=ch, blocks=["Still here?"])
    assert err and "this channel was archived by @james: nothing can be posted or changed" in text, text
    text, err = call(c, scene, "restore_channel", channel=ch)
    assert err


def test_its_sync_pauses_and_resumes(env):  # noqa: F811
    """A folder syncing into it pauses while it's archived, and restoring resumes only what archiving paused."""
    c, james = env["client"], env["james"]
    a = start(c, james, "Synced", "Renders")["id"]
    b = start(c, james, "Paused already", "Renders")["id"]
    for ch, paused in ((a, 0), (b, 1)):
        sql(env, "INSERT INTO syncs (path, channel_id, created_at, paused) VALUES ('renders', ?, 0, ?) RETURNING id",
            (int(ch[3:]), paused))
    for ch in (a, b):
        assert ok(c.post(f"{NEXT}/channels/{ch}:archive", headers=james))["channel"]["sync"]["paused"] is True
    for ch in (a, b):
        ok(c.post(f"{NEXT}/channels/{ch}:restore", headers=james))
    paused = dict(sql(env, "SELECT channel_id, paused FROM syncs"))
    assert (paused[int(a[3:])], paused[int(b[3:])]) == (0, 1)   # a person's pause stays
