"""References by id or by name, on every door (TYPES-20, docs/dev/types.md "References: {id, name}"; typed/refs.py): a
request gives a Ref's id, its name, or both when they agree; a name nothing has is a 404 and a pair that names two
things a 422, before the call; an answer gives both halves of every Ref of a kind with a name."""

import pytest

from pointman.v1 import conversations_service_pb2 as cs, refs_pb2

from messageboard.typed import refs
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)

NEXT = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def thread(c, who, channel: dict, title="Refs") -> dict:
    return ok(c.post(f"{NEXT}/threads", headers=who, json={
        "channel": channel, "title": title, "blocks": [{"text": {"markdown": "By name."}}]}), 201)["thread"]


def test_a_channel_by_its_name_or_its_id_answers_with_both(env):  # noqa: F811
    c, james = env["client"], env["james"]
    general = f"ch_{channel_id(c, james, 'general')}"
    by_name = thread(c, james, {"name": "general"})
    by_id = thread(c, james, {"id": general})
    both = thread(c, james, {"id": general, "name": "general"})
    for t in (by_name, by_id, both):
        assert t["channel"] == {"id": general, "name": "general"}


def test_a_name_nothing_has_is_a_404_and_a_pair_that_disagrees_a_422(env):  # noqa: F811
    c, james = env["client"], env["james"]
    general = f"ch_{channel_id(c, james, 'general')}"
    r = c.post(f"{NEXT}/threads", headers=james, json={"channel": {"name": "nowhere"}, "title": "x",
                                                       "blocks": [{"text": {"markdown": "x"}}]})
    assert r.status_code == 404 and "no channel nowhere" in r.text
    ok(c.post(f"{NEXT}/channels", headers=james, json={"name": "other"}), 201)
    r = c.post(f"{NEXT}/threads", headers=james, json={"channel": {"id": general, "name": "other"}, "title": "x",
                                                       "blocks": [{"text": {"markdown": "x"}}]})
    assert r.status_code == 422 and f"not {general}" in r.text


def test_neither_half_is_refused_by_the_protos(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = c.post(f"{NEXT}/threads", headers=james, json={"channel": {}, "title": "x",
                                                       "blocks": [{"text": {"markdown": "x"}}]})
    assert r.status_code == 422 and "give its id or its name" in r.text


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
    req = cs.CreateThreadRequest(channel=refs_pb2.ChannelRef(name="general"), title="x")
    req.workspace.id = "ws_1"
    found = [(where, kind) for where, kind, _ in refs.refs_in(req)]
    assert found == [("workspace", "workspace"), ("channel", "channel")]
    assert refs.number("task_412") == 412 and refs.number("req-412") is None and refs.number("") is None
    assert "thread" not in refs.named().values() and refs.named()["pointman.v1.MemberRef"] == "member"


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


def test_a_channel_is_named_in_the_calls_workspace_only(env):  # noqa: F811
    """A name finds the call's workspace's channel; another workspace's of that name is a 404, as no channel at all."""
    c, james = env["client"], env["james"]
    stranger(env["data"])
    r = c.post(f"{NEXT}/threads", headers=james, json={"channel": {"name": "acme"}, "title": "x",
                                                       "blocks": [{"text": {"markdown": "x"}}]})
    assert r.status_code == 404 and "no channel acme" in r.text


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


def private(data) -> int:
    """#secret: a channel only james is in. No call makes one yet; Linked's rule (convert.visible) reads any channel
    that isn't public as seen by its members only, and this is that shape."""
    from messageboard.server import db
    conn = db.connect(data / "board.db")
    try:
        james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
        n = conn.execute("""INSERT INTO channels (name, kind, workspace_id, created_at)
                            VALUES ('secret', 'private', 1, 0) RETURNING id""").fetchone()[0]
        conn.execute("INSERT INTO channel_members (channel_id, member_id, joined_at) VALUES (?, ?, 0)", (n, james))
        return n
    finally:
        conn.close()


def test_a_channel_the_reader_cant_see_is_no_channel_to_them(env):  # noqa: F811
    """Channels are named by Linked's rule too (convert.visible): a public one, or one the reader is in. To anyone else
    a private channel's name is "no channel X", as for one nobody has; a pair with its name is that 404, not a 422 that
    gives its id away; and its id in an answer stays alone (shipwright [25190])."""
    from types import SimpleNamespace

    from messageboard.server import db
    c, james, scene = env["client"], env["james"], env["scene"]
    secret = f"ch_{private(env['data'])}"
    general = f"ch_{channel_id(c, james, 'general')}"
    for channel in ({"name": "secret"}, {"id": general, "name": "secret"}):
        r = c.post(f"{NEXT}/threads", headers=scene, json={"channel": channel, "title": "x",
                                                           "blocks": [{"text": {"markdown": "x"}}]})
        assert r.status_code == 404 and "no channel secret" in r.text and secret not in r.text, (channel, r.text)
    conn = db.connect(env["data"] / "board.db")
    try:
        x = {h: SimpleNamespace(c=conn, w=SimpleNamespace(id=1), p=SimpleNamespace(member_id=conn.execute(
            "SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0])) for h in ("james", "scene")}
        named = {h: refs.fill(cs.CreateThreadRequest(channel=refs_pb2.ChannelRef(id=secret)), x[h]).channel.name
                 for h in x}
        req = cs.CreateThreadRequest(channel=refs_pb2.ChannelRef(name="secret"), title="x")   # james is in it
        refs.resolve(req, x["james"])
    finally:
        conn.close()
    assert named == {"james": "secret", "scene": ""}
    assert (req.channel.id, req.channel.name) == (secret, "secret")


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
