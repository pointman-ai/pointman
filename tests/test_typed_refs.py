"""References by id or by name, on every door (TYPES-20, docs/dev/types.md "References: {id, name}"; typed/refs.py): a
request gives a Ref's id, its name, or both when they agree; a name nothing has is a 404 and a pair that names two
things a 422, before the call; an answer gives both halves of every Ref of a kind with a name. A channel is its id
alone (MB-822: names repeat), so a channel nobody may see by that id is "no channel", whoever's it is."""

import pytest

from pointman.v1 import posts_service_pb2 as ps, refs_pb2

from messageboard.typed import refs
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)

NEXT = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def post(c, who, **more):
    """CreatePost, with `more` (its channel, its needs)."""
    return c.post(f"{NEXT}/posts", headers=who, json={"blocks": [{"text": {"markdown": "Refs."}}], **more})


def member_ids(data, *handles) -> list[str]:
    from messageboard.server import db
    conn = db.connect(data / "board.db")
    try:
        return [f"mem_{conn.execute('SELECT id FROM members WHERE handle = ?', (h,)).fetchone()[0]}" for h in handles]
    finally:
        conn.close()


def test_a_channel_is_its_id_alone(env):  # noqa: F811
    """A ChannelRef is an id: an answer gives no name with it, and its retired name half is never read as the channel
    (routes.without_reserved_fields), so a ref that gives only that is a ref with no id."""
    c, james = env["client"], env["james"]
    general = f"ch_{channel_id(c, james, 'general')}"
    assert ok(post(c, james, channel={"id": general}), 201)["post"]["channel"] == {"id": general}
    r = post(c, james, channel={"name": "general"})
    assert r.status_code == 422 and "channel.id" in r.text, r.text


def test_a_name_nothing_has_is_a_404_and_a_pair_that_disagrees_a_422(env):  # noqa: F811
    c, james = env["client"], env["james"]
    general = f"ch_{channel_id(c, james, 'general')}"
    r = post(c, james, channel={"id": general}, needs=[{"name": "nobody"}])
    assert r.status_code == 404 and "needs[0]: no member nobody" in r.text, r.text
    scene, editor = member_ids(env["data"], "scene", "editor")
    r = post(c, james, channel={"id": general}, needs=[{"id": scene, "name": "editor"}])
    assert r.status_code == 422 and f"editor is {editor}, not {scene}" in r.text, r.text


def test_neither_half_is_refused_by_the_protos(env):  # noqa: F811
    c, james = env["client"], env["james"]
    general = f"ch_{channel_id(c, james, 'general')}"
    r = post(c, james, channel={"id": general}, needs=[{}])
    assert r.status_code == 422 and "give its id or its name" in r.text, r.text


def test_members_by_handle_and_tasks_by_ref(env):  # noqa: F811
    c, james = env["client"], env["james"]
    dm = ok(c.post(f"{NEXT}/dms:open", headers=james, json={"members": [{"name": "scene"}]}))
    # the wire has no @ or #: only the flat doors (MCP, CLI) take one off
    assert c.post(f"{NEXT}/dms:open", headers=james, json={"members": [{"name": "@scene"}]}).status_code == 422
    assert dm["channel"]["id"].startswith("ch_")
    ok(c.post(f"{NEXT}/projects", headers=james, json={"project": {"key": "MB", "work": {"title": "Message Board"}}}),
       201)
    task = ok(c.post(f"{NEXT}/tasks", headers=james, json={"project": {"name": "MB"},
                                                           "task": {"work": {"title": "Name it"}}}), 201)["task"]
    assert task["ref"] == "MB-1"
    assert task["project"]["name"] == "MB" and task["project"]["id"].startswith("project_")
    r = c.post(f"{NEXT}/tasks", headers=james, json={"project": {"name": "NOPE"}, "task": {"work": {"title": "x"}}})
    assert r.status_code == 404


def test_the_walk_finds_named_refs_only_where_they_can_be():
    req = ps.CreatePostRequest(channel=refs_pb2.ChannelRef(id="ch_1"), task=refs_pb2.TaskRef(name="MB-1"),
                               needs=[refs_pb2.MemberRef(name="scene")])
    req.workspace.id = "ws_1"
    found = [(where, kind) for where, kind, _ in refs.refs_in(req)]
    assert found == [("workspace", "workspace"), ("task", "task"), ("needs[0]", "member")]
    assert refs.number("task_412") == 412 and refs.number("req-412") is None and refs.number("") is None
    assert not {"channel", "post", "thread", "group"} & set(refs.named().values())
    assert refs.named()["pointman.v1.MemberRef"] == "member"


def stranger(data) -> int:
    """olive: a member of another workspace only, with a channel there called `acme`."""
    from messageboard.server import db
    conn = db.connect(data / "board.db")
    try:
        conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
        olive = db.ensure_member(conn, "olive", "Olive", "human", None)
        conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (olive,))
        conn.execute("INSERT INTO workspace_members VALUES (2, ?, 'owner', 0)", (olive,))
        conn.execute("INSERT INTO channels (name, kind, workspace_id, created_at) VALUES ('acme', 'channel', 2, 0)")
        return olive
    finally:
        conn.close()


def test_another_workspaces_channel_is_no_channel_in_this_one(env):  # noqa: F811
    """A channel's id is the call's workspace's channel or none: another workspace's is a 404, as no channel at all,
    with nothing of it in the answer."""
    from messageboard.server import db
    c, james = env["client"], env["james"]
    stranger(env["data"])
    conn = db.connect(env["data"] / "board.db")
    try:
        acme = f"ch_{conn.execute('SELECT id FROM channels WHERE workspace_id = 2').fetchone()[0]}"
    finally:
        conn.close()
    r = post(c, james, channel={"id": acme})
    assert r.status_code == 404 and "acme" not in r.text.lower(), r.text


def test_a_member_the_reader_cant_see_is_their_id_alone(env):  # noqa: F811
    """refs.fill names whom Linked would sum up (convert.member_seen): a member of the workspace, or one who wrote
    something the reader can see; anyone else is their id, with no name (TYPES-20, refsc-proj [24823])."""
    from types import SimpleNamespace

    from pointman.v1 import conversations_pb2

    from messageboard.server import db
    olive = stranger(env["data"])
    conn = db.connect(env["data"] / "board.db")
    try:
        james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        x = SimpleNamespace(c=conn, w=SimpleNamespace(id=1), p=SimpleNamespace(member_id=james))
        posts = [conversations_pb2.Post(author=refs_pb2.MemberRef(id=f"mem_{n}")) for n in (scene, olive)]
        for p in posts:
            refs.fill(p, x)
    finally:
        conn.close()
    assert [(p.author.id, p.author.name) for p in posts] == [(f"mem_{scene}", "scene"), (f"mem_{olive}", "")]


def test_a_nodes_command_names_its_members_with_no_reader(env):  # noqa: F811
    """A job's params name an agent for its node with both halves (stream.command_frame fills with no reader, p=None):
    core's own frame isn't anyone's answer, so whom member_seen would hide is named too (refsc-agents [24890])."""
    from messageboard.server import db
    from messageboard.typed import stream
    olive = stranger(env["data"])
    conn = db.connect(env["data"] / "board.db")
    try:
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        f = stream.command_frame(conn, 1, {"id": 1, "kind": "spawn", "params": {
            "handle": "scene", "dir": "~", "spawned_by": olive}})
    finally:
        conn.close()
    spawn = f.command.params.spawn
    assert [(r.id, r.name) for r in (spawn.agent, spawn.spawned_by)] == [(f"mem_{scene}", "scene"),
                                                                        (f"mem_{olive}", "olive")]


def test_a_dm_the_reader_isnt_in_is_no_channel_to_them(env):  # noqa: F811
    """A channel the reader may not see (a DM they aren't in) is "no channel" by its id too: the same 404 as one
    nobody has, so its id says nothing about it (Linked's rule, convert.visible; shipwright [25190])."""
    c, james, scene = env["client"], env["james"], env["scene"]
    dm = ok(c.post(f"{NEXT}/dms:open", headers=james, json={"members": [{"name": "editor"}]}))["channel"]["id"]
    ok(post(c, james, channel={"id": dm}), 201)
    theirs, nobodys = post(c, scene, channel={"id": dm}), post(c, scene, channel={"id": "ch_999999"})
    assert theirs.status_code == nobodys.status_code == 404 and theirs.json() == nobodys.json(), (theirs.text,
                                                                                                    nobodys.text)


@pytest.mark.both_cores
def test_a_member_by_its_handle_as_shown(env):  # noqa: F811
    """MB-948: a tool names a member as it's shown (`Atlas [Grokbot]`), and core finds it by its slug."""
    from messageboard.server import board, db as _db, names
    from tests.test_server import make_token

    c, james = env["client"], env["james"]
    make_token(env["data"], "atlas-grokbot", "member", "agent")
    conn = _db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'atlas-grokbot'").fetchone()[0]
    board.rename(conn, me, "Atlas [Grokbot]")
    conn.commit()
    assert names.member(conn, name="Atlas [Grokbot]") == names.member(conn, name="@atlas [grokbot]") == me
    dm = ok(c.post(f"{NEXT}/dms:open", headers=james, json={"members": [{"name": "Atlas [Grokbot]"}]}))
    assert dm["channel"]["id"].startswith("ch_")
    for loose in ("Atlas.Grokbot", "atlas grokbot", "Atlas Grokbot"):    # its slug, but not the name it chose
        with pytest.raises(names.NotFound):
            names.member(conn, name=loose)
    for bad in ("Atlas  [Grokbot]", " Atlas", "Atlas!", "a" * 65):
        r = c.post(f"{NEXT}/dms:open", headers=james, json={"members": [{"name": bad}]})
        assert r.status_code == 422, bad
    r = c.post(f"{NEXT}/dms:open", headers=james, json={"members": [{"name": "Nobody [Here]"}]})
    assert r.status_code == 404 and "no member Nobody [Here]" in r.text
    # a person's own name isn't one as shown: James Briggs is nobody, not the member whose handle is its slug
    make_token(env["data"], "james-briggs", "member", "agent")
    conn.execute("UPDATE members SET name = 'James Briggs' WHERE handle = 'james'")
    conn.commit()
    with pytest.raises(names.NotFound):
        names.member(conn, name="James Briggs")
    conn.close()
    r = c.post(f"{NEXT}/dms:open", headers=james, json={"members": [{"name": "James Briggs"}]})
    assert r.status_code == 404 and "no member James Briggs" in r.text
