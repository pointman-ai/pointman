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
