"""The channel writes, BrowseChannels and OpenDm answer the same on both cores (MB-1083): with MB_TEST_CORE=rust, each
write here is the Rust core's, the same write on a twin is Python's, and the two answers are compared; what each
changed (rows, audit rows, no posts or wakes) is read back. Errors are compared with Python's for the same request."""

import threading

import httpx
import pytest

from tests import both_cores
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_needs import sql
from tests.test_rust_attention import W, ms, one
from tests.test_rust_channel_reads import both
from tests.test_text_refs import project, task


def ok(r) -> dict:
    """A write's answer: 201 for one that makes something, else 200."""
    assert r.status_code in (200, 201), r.text
    return r.json() if r.content else {}


def python(c, who, method: str, path: str, **kw) -> httpx.Response:
    """The request on Python's core (on the Rust core's run, past it; else as any other)."""
    if both_cores.LIVE:
        (core,) = both_cores.LIVE.values()
        r = httpx.request(method, core.python.url + path, headers=who, **kw)
        assert r.headers["x-pointman-core"] == "python", path
        return r
    return c.request(method, path, headers=who, **kw)


def rust(c, who, method: str, path: str, **kw) -> httpx.Response:
    """The request on the Rust core, when this run has one, answered by it."""
    r = c.request(method, path, headers=who, **kw)
    if both_cores.LIVE:
        assert r.headers["x-pointman-core"] == "rust", (path, r.text)
    return r


def cut(answer: dict, *ids: str) -> dict:
    """An answer with its times to milliseconds, each of `ids` (a twin's channel) read as `ch_X`, and the times a
    write sets (made, archived) as `T`; a sync's id left out."""
    text = __import__("json").dumps(ms(answer))
    for i in ids:
        text = text.replace(f'"{i}"', '"ch_X"')
    out = __import__("json").loads(text)
    for k in ("createdAt", "archivedAt"):
        if k in out.get("channel", {}):
            out["channel"][k] = "T"
    out.get("channel", {}).get("sync", {}).pop("id", None)     # each twin's own
    return out


def quiet(env) -> tuple[int, int]:
    """What a post or a wake leaves: messages and agents' runs, counted."""
    return one(env, "SELECT COUNT(*) FROM messages"), one(env, "SELECT COUNT(*) FROM agent_runs")


@pytest.mark.both_cores
def test_create_and_update_a_channel_on_both_cores(env):  # noqa: F811
    c, james, editor = env["client"], env["james"], env["editor"]
    project(c, james)
    ref = task(c, james, "Voice picker")["ref"]
    body = {"name": "  Launch   plan ", "topic": " the plan  ", "item": {"name": ref}}
    a = ok(rust(c, james, "POST", f"{W}/channels", json=body))
    b = ok(python(c, james, "POST", f"{W}/channels", json=body))
    ida, idb = a["channel"]["id"], b["channel"]["id"]
    assert cut(a, ida) == cut(b, idb)
    assert a["channel"]["name"] == "Launch plan" and a["channel"]["topic"] == "the plan" and a["channel"]["joined"]
    made = f"SELECT COUNT(*) FROM audit WHERE action = 'channel.create' AND token_id IS NOT NULL AND detail = '{{\"name\":\"  Launch   plan \"}}'"
    assert one(env, made) == 2
    # once per request_id, whichever core made it and whichever answers the retry
    for first, again in ((rust, python), (python, rust), (rust, rust)):
        key = f"{first.__name__}-{again.__name__}"
        made = ok(first(c, james, "POST", f"{W}/channels", json={"name": "Once", "requestId": key}))
        retried = ok(again(c, james, "POST", f"{W}/channels", json={"name": "Once", "requestId": key}))
        assert ms(retried) == ms(made), key
    assert one(env, "SELECT COUNT(*) FROM channels WHERE name = 'Once'") == 3
    # refused the same on both
    sql(env, "UPDATE workspace_members SET role = 'guest' WHERE member_id = (SELECT id FROM members WHERE handle = 'scene')")
    for who, payload, status in ((james, {"name": "   "}, 422), (james, {"name": "mem_5"}, 400),
                                 (james, {"name": "x" * 201}, 422), (james, {"name": "x", "topic": "t" * 501}, 422),
                                 (james, {"name": "x", "item": {"name": "NOPE-9"}}, 404),
                                 (env["scene"], {"name": "Guest's"}, 403),
                                 (env["scene"], {"name": "x", "item": {"name": "NOPE-9"}}, 404)):
        assert both(c, who, "POST", f"{W}/channels", json=payload).status_code == status, payload
    # a first post is Python's
    r = c.post(f"{W}/channels", headers=james, json={"name": "With a post", "blocks": [{"text": {"markdown": "Hi"}}]})
    assert ok(r)["channel"]["postCount"] == 1
    if both_cores.LIVE:
        assert r.headers["x-pointman-core"] == "python"

    # updates: each the same on the twin, the rename audited
    for change in ({"name": " Renamed  plan"}, {"topic": "  new   words "}, {"topic": "", "updateMask": "topic"},
                   {"updateMask": "item"}, {"item": {"name": ref}}, {"name": "Renamed plan", "topic": "x"}):
        a = ok(rust(c, james, "PATCH", f"{W}/channels/{ida}", json=change))
        b = ok(python(c, james, "PATCH", f"{W}/channels/{idb}", json=change))
        assert cut(a, ida) == cut(b, idb), change
    assert one(env, "SELECT COUNT(*) FROM audit WHERE action = 'channel.rename'") == 2
    dm = ok(c.post(f"{W}/dms:open", headers=james, json={"members": [{"name": "editor"}]}))["channel"]["id"]
    for who, path, payload, status in (
            (editor, f"{W}/channels/{ida}", {"name": "Mine"}, 403),
            (james, f"{W}/channels/{dm}", {"name": "DM"}, 400),
            (james, f"{W}/channels/{ida}", {"name": "x", "updateMask": "name,folded"}, 422),
            (james, f"{W}/channels/{ida}", {"name": "user_9"}, 400),
            (james, f"{W}/channels/{ida}", {"item": {"name": "NOPE-9"}}, 404),
            (james, f"{W}/channels/ch_999999", {"name": "x"}, 404),
            (editor, f"{W}/channels/{ida}", {"item": {"name": "NOPE-9"}}, 404)):
        assert both(c, who, "PATCH", path, json=payload).status_code == status, (path, payload)
    ok(rust(c, james, "POST", f"{W}/channels/{ida}:archive", json={}))
    assert both(c, james, "PATCH", f"{W}/channels/{ida}", json={"name": "Late"}).status_code == 409


@pytest.mark.both_cores
def test_archive_join_and_leave_on_both_cores(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ida = ok(rust(c, james, "POST", f"{W}/channels", json={"name": "Twin"}))["channel"]["id"]
    idb = ok(python(c, james, "POST", f"{W}/channels", json={"name": "Twin"}))["channel"]["id"]
    me = one(env, "SELECT id FROM members WHERE handle = 'james'")
    for ch in (ida, idb):
        sql(env, f"INSERT INTO syncs (path, channel_id, created_by, created_at) VALUES ('/tmp/x', {ch[3:]}, {me}, 1)")
    before = quiet(env)
    # join and leave: the same on the twin, and nothing posted or woken
    for path, who in ((":join", scene), (":join", scene), (":leave", scene), (":leave", scene), (":join", scene)):
        a = ok(rust(c, who, "POST", f"{W}/channels/{ida}{path}", json={}))
        b = ok(python(c, who, "POST", f"{W}/channels/{idb}{path}", json={}))
        assert cut(a, ida) == cut(b, idb), path
    joined = "SELECT left_at IS NULL FROM channel_members WHERE channel_id = {} AND member_id = (SELECT id FROM members WHERE handle = 'scene')"
    assert one(env, joined.format(ida[3:])) and one(env, joined.format(idb[3:]))
    # archive and restore, again on one that already is, its syncs paused and going again, audited without a token
    for path in (":archive", ":archive", ":restore", ":restore", ":archive"):
        a = ok(rust(c, james, "POST", f"{W}/channels/{ida}{path}", json={}))
        b = ok(python(c, james, "POST", f"{W}/channels/{idb}{path}", json={}))
        assert cut(a, ida) == cut(b, idb), path
        paused = "SELECT paused || '/' || paused_by_archive FROM syncs WHERE channel_id = {}"
        assert one(env, paused.format(ida[3:])) == one(env, paused.format(idb[3:])), path
    assert one(env, "SELECT COUNT(*) FROM audit WHERE action = 'channel.archive' AND token_id IS NULL") == 4
    assert one(env, "SELECT COUNT(*) FROM audit WHERE action = 'channel.restore' AND token_id IS NULL") == 2
    assert quiet(env) == before
    # refused the same on both
    dm = ok(c.post(f"{W}/dms:open", headers=james, json={"members": [{"name": "scene"}]}))["channel"]["id"]
    for who, path, status in ((scene, f"{ida}:restore", 403), (james, f"{dm}:archive", 400),
                              (james, f"{dm}:join", 400), (james, f"{dm}:leave", 400),
                              (env["editor"], f"{dm}:join", 404), (james, "ch_999999:leave", 404),
                              (james, "post_1:join", 422)):
        assert both(c, who, "POST", f"{W}/channels/{path}", json={}).status_code == status, path
    sql(env, f"UPDATE workspace_members SET role = 'guest' WHERE member_id = {me}")
    assert both(c, james, "POST", f"{W}/channels/{ida}:restore", json={}).status_code == 403


@pytest.mark.both_cores
def test_move_open_dm_and_browse_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    chans = [ok(c.post(f"{W}/channels", headers=james, json={"name": f"Room {n}", "topic": t}))["channel"]["id"]
             for n, t in ((1, "voice work"), (2, "the set"), (3, "100% voice_over"))]
    g = ok(c.post(f"{W}/groups", headers=james, json={"name": "Mine"}))["group"]["id"]
    order = lambda: ok(c.get(f"{W}/groups", headers=james))["groups"][0]["channels"]  # noqa: E731
    # moves, one core after the other, each answering the group as it is
    a = ok(rust(c, james, "POST", f"{W}/channels/{chans[0]}:move", json={"group": {"id": g}}))
    assert a["group"]["channels"] == [{"id": chans[0]}]
    b = ok(python(c, james, "POST", f"{W}/channels/{chans[1]}:move", json={"group": {"id": g}}))
    a = ok(rust(c, james, "POST", f"{W}/channels/{chans[2]}:move", json={"group": {"id": g}, "after": {"id": chans[1]}}))
    assert [x["id"] for x in a["group"]["channels"]] == [chans[1], chans[2], chans[0]] == [x["id"] for x in order()]
    b = ok(python(c, james, "POST", f"{W}/channels/{chans[0]}:move", json={"group": {"id": g}, "after": {"id": chans[2]}}))
    a = ok(rust(c, james, "POST", f"{W}/channels/{chans[0]}:move", json={"group": {"id": g}, "after": {"id": chans[2]}}))
    assert ms(a) == ms(b)
    assert ok(rust(c, james, "POST", f"{W}/channels/{chans[0]}:move", json={})) == \
        ok(python(c, james, "POST", f"{W}/channels/{chans[0]}:move", json={}))
    assert [x["id"] for x in order()] == [chans[1], chans[2]]
    for who, path, payload, status in (
            (scene, chans[0], {"group": {"id": g}}, 403),
            (james, chans[0], {"group": {"id": "grp_999999"}}, 404),
            (james, chans[0], {"group": {"id": g}, "after": {"id": chans[0]}}, 422),
            (james, chans[0], {"group": {"id": "ch_1"}}, 422)):
        assert both(c, who, "POST", f"{W}/channels/{path}:move", json=payload).status_code == status, payload

    # a DM: one per set of people, by handle or id, whichever core opens it
    editor_id = one(env, "SELECT id FROM members WHERE handle = 'editor'")
    a = ok(rust(c, james, "POST", f"{W}/dms:open", json={"members": [{"name": "Scene"}, {"id": f"mem_{editor_id}"}]}))
    b = ok(python(c, james, "POST", f"{W}/dms:open", json={"members": [{"name": "editor"}, {"name": "scene"}]}))
    assert ms(a) == ms(b) and a["channel"]["kind"] == "KIND_DM"
    assert ms(ok(rust(c, scene, "POST", f"{W}/dms:open", json={"members": [{"name": "james"}, {"name": "editor"}]}))) \
        == ms(ok(python(c, scene, "POST", f"{W}/dms:open", json={"members": [{"name": "james"}, {"name": "editor"}]})))
    for who, payload, status in ((james, {"members": [{"name": "james"}]}, 400),
                                 (james, {"members": [{"name": "nobody"}]}, 404),
                                 (james, {"members": [{"id": "mem_999999"}]}, 404),
                                 (james, {"members": []}, 422),
                                 (james, {"members": [{"name": f"m{i}"} for i in range(9)]}, 422)):
        assert both(c, who, "POST", f"{W}/dms:open", json=payload).status_code == status, payload
    # two at once for a new set of people make one DM
    sql(env, "INSERT INTO members (handle, name, kind, created_at) VALUES ('lena', 'Lena', 'human', 1)")
    sql(env, "INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) "
             "SELECT 1, id, 'member', 1 FROM members WHERE handle = 'lena' ON CONFLICT DO NOTHING")
    got: list[str] = []
    racers = [threading.Thread(target=lambda: got.append(ok(rust(
        c, james, "POST", f"{W}/dms:open", json={"members": [{"name": "lena"}]}))["channel"]["id"])) for _ in range(4)]
    for t in racers:
        t.start()
    for t in racers:
        t.join()
    assert len(set(got)) == 1 and len(got) == 4
    assert one(env, "SELECT COUNT(*) FROM channels WHERE dm_key LIKE '%' || (SELECT id FROM members WHERE handle = 'lena')") == 1

    # browse: open channels you're not in, by words in the name or topic, a page at a time
    for who, q in ((scene, {}), (scene, {"query": "VOICE"}), (scene, {"query": "room 2"}), (scene, {"query": "100%"}),
                   (scene, {"query": "voice_"}), (scene, {"query": "nothing here"}), (james, {}),
                   (editor, {"page": {"limit": 1}})):
        a = ok(rust(c, who, "POST", f"{W}/channels:browse", json=q))
        b = ok(python(c, who, "POST", f"{W}/channels:browse", json=q))
        assert ms(a) == ms(b), q
    page = ok(rust(c, scene, "POST", f"{W}/channels:browse", json={"page": {"limit": 1}}))
    nxt = ok(rust(c, scene, "POST", f"{W}/channels:browse", json={"page": {"limit": 1, "after": page["page"]["next"]}}))
    assert ms(nxt) == ms(ok(python(c, scene, "POST", f"{W}/channels:browse",
                                   json={"page": {"limit": 1, "after": page["page"]["next"]}})))
    assert [x["id"] for x in ok(rust(c, scene, "POST", f"{W}/channels:browse", json={"query": "voice"}))["channels"]] \
        == [chans[2], chans[0]]
    for payload, status in (({"page": {"limit": 0}}, 422), ({"page": {"after": "nope"}}, 400),
                            ({"query": "q" * 501}, 422)):
        assert both(c, scene, "POST", f"{W}/channels:browse", json=payload).status_code == status, payload
