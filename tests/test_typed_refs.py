"""References by id or by name, on every door (TYPES-20, docs/dev/types.md "References: {id, name}"; typed/refs.py): a
request gives a Ref's id, its name, or both when they agree; a name nothing has is a 404 and a pair that names two
things a 422, before the call; an answer gives both halves of every Ref of a kind with a name."""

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
