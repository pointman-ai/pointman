"""Archived threads (MB-638; James, thread 649 [21265]): an archived thread can still be read, but nothing can be
posted or changed in it, by anyone or through any door, until a person restores it (loupe [21272], shipwright
[21281]). Your own pins and read state still work; its sync pauses, and restoring resumes it."""

from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_projects_archive import sql
from tests.test_server import make_token
from tests.test_typed_conversations import new_post, new_thread, ok
from tests.test_typed_events import cursor, of, since
from tests.test_typed_projects import member

NEXT = "/v1/workspaces/ws_1"


def refused(r, by="james"):
    """Core's one refusal: a 409 on the thread, naming who archived it."""
    assert r.status_code == 409, r.text
    error = r.json()["error"]
    assert (error["code"], error["field"]) == ("conflict", "thread")
    assert error["message"].startswith(f"this thread was archived by @{by}: nothing can be posted or changed")


def ids(c, who, thr_channel, **params) -> list[str]:
    return [t["id"]["value"] for t in ok(c.get(f"{NEXT}/threads", headers=who, params={
        "channel": thr_channel, **params})).get("threads", [])]


def test_an_archived_thread_reads_but_takes_no_changes(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    t = new_thread(c, james, "Archive me", "The first post")
    other = new_thread(c, james, "Stays open", "Still taking posts")
    thr, channel = t["id"]["value"], t["channel"]["value"]
    reply = new_post(c, scene, thr, "A reply")
    after = cursor(c, james)

    archived = ok(c.post(f"{NEXT}/threads/{thr}:archive", headers=james))["thread"]
    assert archived["archivedAt"].endswith("Z") and archived["archivedBy"] == {"value": member(env, "james")}
    # read as before
    got = ok(c.get(f"{NEXT}/threads/{thr}", headers=scene, params={"include_posts": True}))
    assert got["thread"]["archivedAt"] == archived["archivedAt"]
    assert [p["id"] for p in got["posts"]][-1] == reply["id"]

    # nothing new in it, from anyone: posts, replies to a post, a slash command, edits, blocks, reactions, a new
    # title or a delete
    words = [{"text": {"markdown": "More"}}]
    refused(c.post(f"{NEXT}/posts", headers=scene, json={"thread": {"value": thr}, "blocks": words}))
    refused(c.post(f"{NEXT}/posts", headers=james, json={"thread": {"value": thr}, "blocks": words,
                                                          "replyTo": reply["id"], "side": True}))
    refused(c.post(f"{NEXT}/posts", headers=james, json={"thread": {"value": thr}, "blocks": [
        {"text": {"markdown": "/pin https://example.com/plan Plan"}}]}))
    post = reply["id"]["value"]
    refused(c.patch(f"{NEXT}/posts/{post}", headers=scene, json={"blocks": words}))
    refused(c.post(f"{NEXT}/posts/{post}/blocks", headers=scene, json={"block": {"text": {"markdown": "And"}}}))
    refused(c.post(f"{NEXT}/posts/{post}/reactions", headers=james, json={"emoji": "👀"}))
    refused(c.patch(f"{NEXT}/threads/{thr}", headers=james, json={"title": "Renamed"}))
    refused(c.delete(f"{NEXT}/posts/{post}", headers=james))
    assert sql(env, "SELECT COUNT(*) FROM messages WHERE id = ? OR thread_id = ?",
               (int(thr[4:]), int(thr[4:])))[0][0] == 2
    # your own pins aren't the thread's: they still work, and so does another thread
    ok(c.post(f"{NEXT}/posts/{post}:pin", headers=james, json={}))
    new_post(c, scene, other["id"]["value"], "Fine here")

    # the list: both, or only archived ones, or only open ones (a fold pages its own)
    assert thr in ids(c, james, channel) and other["id"]["value"] in ids(c, james, channel)
    assert ids(c, james, channel, archived=True) == [thr]
    assert thr not in ids(c, james, channel, archived=False)

    # again answers it as it is; restored, it's open as it was
    assert ok(c.post(f"{NEXT}/threads/{thr}:archive", headers=james))["thread"]["archivedAt"] == archived["archivedAt"]
    restored = ok(c.post(f"{NEXT}/threads/{thr}:restore", headers=james))["thread"]
    assert "archivedAt" not in restored and "archivedBy" not in restored
    new_post(c, scene, thr, "Open again")
    assert ok(c.post(f"{NEXT}/threads/{thr}:restore", headers=james))["thread"]["id"]["value"] == thr
    # (a repeat makes no second event: test_typed_events reads them back)
    body = since(c, james, after)
    assert (len(of(body, "threadArchived")), len(of(body, "threadRestored"))) == (1, 1)


def test_only_people_archive_and_restore(env):  # noqa: F811
    """A person's both ways, so a tricked agent can't silence a thread: anyone in the workspace but guests."""
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    thr = new_thread(c, james, "Who may", "Only people")["id"]["value"]
    assert c.post(f"{NEXT}/threads/{thr}:archive", headers=scene).status_code == 403   # an agent
    assert c.post(f"{NEXT}/threads/{thr}:archive", headers=mac).status_code == 403     # a node
    olive = make_token(env["data"], "olive", "member", "human")
    ok(c.post(f"{NEXT}/threads/{thr}:archive", headers=olive))
    assert c.post(f"{NEXT}/threads/{thr}:restore", headers=scene).status_code == 403
    sql(env, "UPDATE workspace_members SET role = 'guest' WHERE member_id = (SELECT id FROM members "
             "WHERE handle = 'olive') RETURNING member_id")
    r = c.post(f"{NEXT}/threads/{thr}:restore", headers=olive)
    assert r.status_code == 403 and "a guest can't archive or restore a thread" in r.json()["error"]["message"]
    ok(c.post(f"{NEXT}/threads/{thr}:restore", headers=james))


def test_an_agent_is_told_why(env):  # noqa: F811
    """An agent's tool gets the same words, so it knows to stop rather than try again; it has no tool to archive."""
    c, james, scene = env["client"], env["james"], env["scene"]
    thr = new_thread(c, james, "Told", "Archived next")["id"]["value"]
    ok(c.post(f"{NEXT}/threads/{thr}:archive", headers=james))
    text, err = call(c, scene, "create_post", thread=thr, blocks=["Still here?"])
    assert err and "this thread was archived by @james: nothing can be posted or changed" in text, text
    text, err = call(c, scene, "restore_thread", thread=thr)
    assert err


def test_its_sync_pauses_and_resumes(env):  # noqa: F811
    """A folder syncing into it pauses while it's archived, and restoring resumes only what archiving paused."""
    c, james = env["client"], env["james"]
    a = new_thread(c, james, "Synced", "Renders")["id"]["value"]
    b = new_thread(c, james, "Paused already", "Renders")["id"]["value"]
    for thr, paused in ((a, 0), (b, 1)):
        sql(env, "INSERT INTO syncs (path, channel_id, thread_id, created_at, paused) SELECT 'renders', channel_id, "
                 "id, 0, ? FROM messages WHERE id = ? RETURNING id", (paused, int(thr[4:])))
    for thr in (a, b):
        assert ok(c.post(f"{NEXT}/threads/{thr}:archive", headers=james))["thread"]["sync"]["paused"] is True
    for thr in (a, b):
        ok(c.post(f"{NEXT}/threads/{thr}:restore", headers=james))
    paused = dict(sql(env, "SELECT thread_id, paused FROM syncs"))
    assert (paused[int(a[4:])], paused[int(b[4:])]) == (0, 1)   # a person's pause stays
