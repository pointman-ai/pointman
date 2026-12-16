"""A channel's and a thread's reads and the read-state writes answer the same on both cores (MB-1079): with
MB_TEST_CORE=rust, each read here is the Rust core's and is checked against Python's for the same request on the same
database; each write is the Rust core's, and what it changed is read back on both."""

import httpx
import pytest

from tests import both_cores
from tests.fake_waker import open_run
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_needs import sql
from tests.test_rust_attention import W, board, ms, ok, one, post, same


def present_cut(answer: dict) -> dict:
    """GetChannel without what moves with the clock or a set's order: when a face goes (`until`, now + 2 min for one
    watching), and the order of those watching (Python's comes from a set)."""
    out = ms(answer)
    faces = [{k: v for k, v in p.items() if k != "until"} for p in out.get("present", [])]
    active = [p for p in faces if p["state"] == "STATE_ACTIVE"]
    watching = sorted((p for p in faces if p["state"] != "STATE_ACTIVE"), key=lambda p: p["member"]["id"])
    if faces:
        out["present"] = active + watching
    return out


def both(c, who, method: str, path: str, **kw) -> httpx.Response:
    """A request whose answer is an error, or a write's: the Rust core's, and (for an error) the same from Python's."""
    r = c.request(method, path, headers=who, **kw)
    if both_cores.LIVE and r.status_code >= 400:
        (core,) = both_cores.LIVE.values()
        python = httpx.request(method, core.python.url + path, headers=who, **kw)
        assert (r.status_code, r.json()) == (python.status_code, python.json()), path
    if both_cores.LIVE and r.status_code < 400:
        assert r.headers["x-pointman-core"] == "rust", path
    return r


@pytest.mark.both_cores
def test_threads_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    made = board(env)
    for who in (james, scene, editor, env["mac"]):
        for p in (made["rich"], made["reply"], made["asked"]):
            same(c, who, f"{W}/threads/{p}")
    # a reply names its thread; one with no replies isn't followed until someone is in it
    assert same(c, james, f"{W}/threads/{made['reply']}")["thread"]["replies"] == 2
    assert "replies" not in same(c, editor, f"{W}/threads/{made['rich']}")["thread"]
    # the DM's thread for those in it; anyone else is told there's no such channel
    hidden = one(env, f"SELECT MIN(id) FROM messages WHERE channel_id = {made['dm'].split('_')[1]}")
    same(c, editor, f"{W}/threads/post_{hidden}")
    for path, status in ((f"{W}/threads/post_{hidden}", 404), (f"{W}/threads/post_999999", 404),
                         (f"{W}/threads/post_0", 422), (f"{W}/threads/ch_1", 422)):
        assert both(c, scene, "GET", path).status_code == status, path


@pytest.mark.both_cores
def test_a_channel_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    made = board(env)
    ch = made["channel"]
    n = int(ch.split("_")[1])
    post(c, james, ch, "/pin https://example.com/plan The plan")
    post(c, scene, ch, "/pin https://example.com/other")
    # who's here: scene at work in it (a run), editor read it a moment ago, and status lines from promises
    open_run(env["data"], "scene", int(made["asked"].split("_")[1]))
    sql(env, "UPDATE agent_runs SET activity = ? WHERE member_id = (SELECT id FROM members WHERE handle = 'scene')",
        ("Reading   the files\nthen more",))
    post(c, editor, ch, "back in 45", expect="2700s", waitingOn=[{"name": "james"}])
    for who in (james, scene, editor, env["mac"]):
        for q in ("", "?include_posts=true&include_pins=true&include_runs=true&limit=3",
                  "?include_posts=true&limit=200", "?include_pins=true"):
            same(c, who, f"{W}/channels/{ch}{q}", present_cut)
    got = same(c, james, f"{W}/channels/{ch}?include_posts=true&include_pins=true&include_runs=true&limit=3",
               present_cut)
    assert len(got["posts"]) == 3 and got["earlier"] and len(got["activity"]) == 3
    assert [p["url"] for p in got["pins"]] == ["https://example.com/plan", "https://example.com/other"]
    scene_id = one(env, "SELECT id FROM members WHERE handle = 'scene'")
    assert [r["agent"]["id"] for r in got["runs"]] == [f"mem_{scene_id}"]
    assert {s["state"] for s in got["status"]} >= {"STATE_WORKING", "STATE_WAITING"}
    assert any(p["state"] == "STATE_ACTIVE" and p.get("doing") == "Reading the files" for p in got["present"])
    # an archived channel and a DM with no posts are still a channel's own read
    ok(c.post(f"{W}/channels/{ch}:archive", headers=james, json={}))
    same(c, editor, f"{W}/channels/{ch}", present_cut)
    empty = ok(c.post(f"{W}/dms:open", headers=james, json={"members": [{"name": "scene"}]}))["channel"]["id"]
    same(c, scene, f"{W}/channels/{empty}", present_cut)
    # whom the reply box suggests is Python's
    r = c.get(f"{W}/channels/{made['dm']}?include_available=true", headers=james)
    assert r.status_code == 200 and "available" in r.json(), r.text
    if both_cores.LIVE:
        assert r.headers["x-pointman-core"] == "python"
    for path, status in ((f"{W}/channels/{made['dm']}", 404), (f"{W}/channels/ch_{n + 999}", 404),
                         (f"{W}/channels/{ch}?limit=0", 422), (f"{W}/channels/{ch}?limit=201", 422),
                         (f"{W}/channels/post_1", 422)):
        assert both(c, scene, "GET", path).status_code == status, path


@pytest.mark.both_cores
def test_a_channels_members_pins_files_and_mentions_on_both_cores(env):  # noqa: F811
    from tests.test_server import publish, upload

    c, mac, james, scene, editor = env["client"], env["mac"], env["james"], env["scene"], env["editor"]
    made = board(env)
    ch = made["channel"]
    post(c, james, ch, "/pin https://example.com/plan The plan")
    # files: one posted twice (each version once), one in a thread, one a note with its timecode
    shown = []
    for name in ("one.png", "two.png"):
        sha = upload(c, mac, name.encode().ljust(64, b"."), "image/png")
        made_file = publish(c, mac, f"set/{name}", [{"role": "image", "sha256": sha, "name": name, "mime": "image/png",
                                                     "size": 64}])
        shown.append({"files": {"files": [{"file": {"id": f"file_{made_file['asset_id']}"}}]}})
    post(c, james, ch, "first", shown[0])
    post(c, james, ch, "again", shown[0])
    note = post(c, editor, made["reply"], "in a thread", shown[1])
    sql(env, "UPDATE messages SET kind = 'note', meta = ? WHERE id = ?", ('{"timecode": 12.5}', int(note[5:])))
    for who in (james, scene, editor, mac):
        same(c, who, f"{W}/channels/{ch}/members")
        same(c, who, f"{W}/channels/{ch}/pins")
        same(c, who, f"{W}/channels/{ch}/files")
    files = same(c, james, f"{W}/channels/{ch}/files")["channelFiles"]
    assert len(files) == 2 and files[1]["timecode"] == "12.500s", files
    # members a page at a time, by handle; any other cursor starts again
    first = same(c, james, f"{W}/channels/{ch}/members?limit=1")
    assert first["page"]["next"] == "cur_editor"
    same(c, james, f"{W}/channels/{ch}/members?limit=1&after=cur_editor")
    same(c, james, f"{W}/channels/{ch}/members?after=nonsense")
    # unread mentions: james has some in the channel and its thread, once he hasn't read them
    sql(env, f"UPDATE channel_members SET last_read = 0 WHERE channel_id = {ch[3:]}")
    sql(env, "UPDATE thread_follows SET last_read_id = 0")
    got = same(c, james, f"{W}/channels/{ch}/mentions")
    assert len(got["unreadMentions"]) >= 3 and any("inThread" in m for m in got["unreadMentions"])
    page = same(c, james, f"{W}/channels/{ch}/mentions?limit=1")
    same(c, james, f"{W}/channels/{ch}/mentions?limit=2&after={page['page']['next']}")
    same(c, scene, f"{W}/channels/{ch}/mentions")
    for path, status in ((f"{W}/channels/{ch}/mentions?after=post_3", 400), (f"{W}/channels/{ch}/mentions?limit=201", 422),
                         (f"{W}/channels/{ch}/members?limit=501", 422), (f"{W}/channels/{made['dm']}/pins", 404),
                         (f"{W}/channels/{made['dm']}/files", 404), (f"{W}/channels/{made['dm']}/members", 404)):
        assert both(c, scene, "GET", path).status_code == status, path


@pytest.mark.both_cores
def test_read_states_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    made = board(env)
    ch = made["channel"]
    me = one(env, "SELECT id FROM members WHERE handle = 'james'")
    # a channel read up to a post, then all of it; never back
    sql(env, f"UPDATE channel_members SET last_read = 0 WHERE member_id = {me} AND channel_id = {ch[3:]}")
    before = same(c, james, f"{W}/channels/{ch}", present_cut)["channel"]
    assert before["unread"] > 0
    r = both(c, james, "PATCH", f"{W}/channels/{ch}/readState", json={"readThrough": {"id": made["rich"]}})
    assert r.status_code == 200 and r.json() == {}, r.text
    assert one(env, f"SELECT last_read FROM channel_members WHERE member_id = {me} AND channel_id = {ch[3:]}") == \
        int(made["rich"][5:])
    ok(both(c, james, "PATCH", f"{W}/channels/{ch}/readState", json={}))
    ok(both(c, james, "PATCH", f"{W}/channels/{ch}/readState", json={"readThrough": {"id": made["rich"]}}))
    after = same(c, james, f"{W}/channels/{ch}", present_cut)["channel"]
    assert after.get("unread", 0) == 0 and after["readThrough"]["id"] != made["rich"]
    # a thread followed, read up to its reply (a reply's id names its thread), then all of it
    thread = f"{W}/threads/{made['reply']}"
    ok(c.post(f"{W}/follows", headers=scene, json={"post": {"id": made["reply"]}}), 201)
    sql(env, "UPDATE thread_follows SET last_read_id = 0 WHERE member_id = (SELECT id FROM members WHERE handle = 'scene')")
    unread = same(c, scene, thread)["thread"]["unread"]
    assert unread == 1
    ok(both(c, scene, "PATCH", f"{thread}/readState", json={"through": {"id": made["reply"]}}))
    assert same(c, scene, thread)["thread"].get("unread", 0) == unread - 1
    ok(both(c, scene, "PATCH", f"{thread}/readState", json={}))
    assert same(c, scene, thread)["thread"].get("unread", 0) == 0
    # the inbox seen up to a post: it only moves on, and says what's still past it
    inbox = same(c, james, f"{W}/inbox")
    newest, oldest = inbox["items"][0]["post"]["id"], inbox["items"][-1]["post"]["id"]
    seen = ok(both(c, james, "PATCH", f"{W}/inbox/readState", json={"through": {"id": oldest}}))["readState"]
    assert seen["through"]["id"] == oldest and seen["unread"] == len(inbox["items"]) - 1, seen
    seen = ok(both(c, james, "PATCH", f"{W}/inbox/readState", json={"through": {"id": newest}}))["readState"]
    assert seen == {"through": {"id": newest}}, seen
    seen = ok(both(c, james, "PATCH", f"{W}/inbox/readState", json={"through": {"id": oldest}}))["readState"]
    assert seen == {"through": {"id": newest}}, seen
    # refused the same on both: a channel or thread you can't see, ids of the wrong shape, nothing to read through,
    # and a node, which never writes
    hidden = one(env, f"SELECT MIN(id) FROM messages WHERE channel_id = {made['dm'].split('_')[1]}")
    for who, path, body, status in (
            (scene, f"{W}/channels/{made['dm']}/readState", {}, 404),
            (scene, f"{W}/threads/post_{hidden}/readState", {}, 404),
            (scene, f"{W}/threads/post_999999/readState", {}, 404),
            (scene, f"{W}/channels/{ch}/readState", {"readThrough": {"id": "ch_1"}}, 422),
            (scene, f"{W}/threads/{made['reply']}/readState", {"through": {"id": "x"}}, 422),
            (scene, f"{W}/inbox/readState", {}, 422),
            (scene, f"{W}/inbox/readState", {"through": {"id": "post_0"}}, 422),
            (env["mac"], f"{W}/channels/{ch}/readState", {}, 403),
            (env["mac"], f"{W}/inbox/readState", {"through": {"id": newest}}, 403)):
        r = both(c, who, "PATCH", path, json=body)
        assert r.status_code == status, (path, body, r.text)


@pytest.mark.both_cores
def test_mark_read_with_its_threads_on_both_cores(env):  # noqa: F811
    """Mark Read (MB-1138): `threads` reads every thread of the channel you follow too, so a mention in one stops
    counting; without it (opening a channel, posting in it) the threads stay unread."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    ch = ok(c.post(f"{W}/channels", headers=james, json={"name": "Reads", "blocks": [{"text": {"markdown": "Hi"}}]}),
            201)["channel"]["id"]
    for who in (scene, editor):
        ok(c.post(f"{W}/channels/{ch}:join", json={}, headers=who))
    a, b = post(c, james, ch, "first"), post(c, james, ch, "second")
    post(c, editor, a, "look @james")
    post(c, scene, b, "a reply")

    def counts():
        got = same(c, james, f"{W}/channels/{ch}", present_cut)["channel"]
        return (got.get("mentions", 0), *(same(c, james, f"{W}/threads/{t}")["thread"].get("unread", 0) for t in (a, b)))

    assert counts() == (1, 1, 1)
    ok(both(c, james, "PATCH", f"{W}/channels/{ch}/readState", json={}))
    ok(both(c, james, "PATCH", f"{W}/channels/{ch}/readState", json={"readThrough": {"id": b}, "threads": True}))
    assert counts() == (1, 1, 1)
    ok(both(c, james, "PATCH", f"{W}/channels/{ch}/readState", json={"threads": True}))
    assert counts() == (0, 0, 0)
    listed = {x["id"]: x for x in same(c, james, f"{W}/channels")["channels"]}[ch]
    assert listed.get("mentions", 0) == 0 and listed.get("unread", 0) == 0, listed


@pytest.mark.both_cores
def test_read_marks_answer_while_the_board_moves(env):  # noqa: F811
    """A read mark is one UPDATE outside a transaction, which pg.py's WHILE_MOVING lets through a freeze (#402): the
    Rust core's too (MB-1088), so marking something read never shows an app an error while a board moves."""
    from tests.test_core_move import NAME, move

    c, james, scene = env["client"], env["james"], env["scene"]
    made = board(env)
    ch = made["channel"]
    me = one(env, "SELECT id FROM members WHERE handle = 'james'")
    ok(c.post(f"{W}/follows", headers=scene, json={"post": {"id": made["reply"]}}), 201)
    sql(env, f"UPDATE channel_members SET last_read = 0 WHERE member_id = {me} AND channel_id = {ch[3:]}")
    sql(env, "UPDATE thread_follows SET last_read_id = 0 WHERE member_id = (SELECT id FROM members WHERE handle = 'scene')")
    oldest = same(c, james, f"{W}/inbox")["items"][-1]["post"]["id"]
    move(env["data"], "freeze")
    try:
        assert c.patch("/v1/me", json=NAME, headers=james).status_code == 409        # a write is refused
        ok(both(c, james, "PATCH", f"{W}/channels/{ch}/readState", json={"readThrough": {"id": made["rich"]}}))
        assert one(env, f"SELECT last_read FROM channel_members WHERE member_id = {me} AND channel_id = {ch[3:]}") == \
            int(made["rich"][5:])
        ok(both(c, scene, "PATCH", f"{W}/threads/{made['reply']}/readState", json={}))
        assert one(env, "SELECT last_read_id FROM thread_follows WHERE member_id = "
                        "(SELECT id FROM members WHERE handle = 'scene')") > 0
        seen = ok(both(c, james, "PATCH", f"{W}/inbox/readState", json={"through": {"id": oldest}}))["readState"]
        assert seen["through"]["id"] == oldest, seen
        # Mark Read with its threads too (MB-1138): one statement, let through the same
        sql(env, "UPDATE thread_follows SET last_read_id = 0 WHERE member_id = (SELECT id FROM members WHERE handle = 'scene')")
        ok(both(c, scene, "PATCH", f"{W}/channels/{ch}/readState", json={"threads": True}))
        assert one(env, "SELECT COUNT(*) FROM thread_follows f JOIN messages m ON m.id = f.post_id WHERE f.member_id = "
                        f"(SELECT id FROM members WHERE handle = 'scene') AND m.channel_id = {ch[3:]} "
                        "AND COALESCE(f.last_read_id, 0) < COALESCE(m.last_reply_id, m.id)") == 0
    finally:
        move(env["data"], "unfreeze")
