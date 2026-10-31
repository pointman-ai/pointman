"""How the typed routes read a path or query value (TYPES-5, messageboard/typed/routes.py): each as its field's type, a
date as YYYY-MM-DD, a repeated field's every value, and text that's none of these left for the parse to refuse (400),
never a 500."""

import pytest
from google.protobuf import json_format
from starlette.datastructures import QueryParams

from messageboard.typed.routes import from_query, from_text
from pointman.v1 import posts_service_pb2, projects_pb2, projects_service_pb2
from tests.test_board import env  # noqa: F401  (a fixture)


def test_a_date_is_its_day():
    target = projects_pb2.Milestone.DESCRIPTOR.fields_by_name["target"]
    assert from_text(target, "2026-10-12") == {"year": 2026, "month": 10, "day": 12}
    for text in ("tomorrow", "2026-13-01", "20261012", "2026-W42-1"):
        assert from_text(target, text) == text
        with pytest.raises(json_format.ParseError):
            json_format.ParseDict({"target": text}, projects_pb2.Milestone())


def test_a_message_thats_neither_an_id_nor_a_oneof_is_left_as_text():
    linked = posts_service_pb2.ListPostsResponse.DESCRIPTOR.fields_by_name["linked"]   # (was an IndexError: a 500)
    assert from_text(linked, "anything") == "anything"
    # an `optional` field's hidden oneof isn't a ref's (was read as the Work's body)
    work = projects_pb2.Task.DESCRIPTOR.fields_by_name["work"]
    assert from_text(work, "anything") == "anything"
    with pytest.raises(json_format.ParseError):
        json_format.ParseDict({"work": "anything"}, projects_pb2.Task())


def test_a_repeated_field_takes_every_value_in_the_query():
    fields = {f.name: f for f in projects_service_pb2.UpdateTaskRequest.DESCRIPTOR.fields}
    given = from_query(fields, QueryParams(
        "task=MB-12&links_add=https://a.example&links_add=https://b.example&doers_add=@cairn&doers_add=mem_7"))
    assert given == {"task": {"name": "MB-12"}, "linksAdd": ["https://a.example", "https://b.example"],
                     "doersAdd": [{"name": "cairn"}, {"id": "mem_7"}]}
    req = json_format.ParseDict(given, projects_service_pb2.UpdateTaskRequest())
    assert list(req.links_add) == ["https://a.example", "https://b.example"] and req.doers_add[1].id == "mem_7"
    # one value is a list of one; a list's page is still `after` and `limit`
    fields = {f.name: f for f in projects_service_pb2.ListTasksRequest.DESCRIPTOR.fields}
    assert from_query(fields, QueryParams("project=MB&closed=true&after=x&limit=5")) == {
        "project": {"name": "MB"}, "closed": True, "page": {"after": "x", "limit": 5}}



def test_a_reference_by_id_or_name_through_each_door(env):  # noqa: F811
    """TYPES-20 (doors.py, refsnode [24494]): a path holds the id, and a call whose path ends in one has a twin by name
    (`…/tasks:get?task=TY-1`, the body's for a POST or PATCH); a name in the id's place is read as the name. MCP and
    slash take `task` (its name) or `task_id` (its id). A name nothing has is a 404, a pair that disagrees a 422, and
    the answer's references have both halves."""
    from tests.test_board import call

    c, james, scene = env["client"], env["james"], env["scene"]
    ws = "/v1/workspaces/ws_1"
    assert c.post(f"{ws}/projects", headers=james,
                  json={"project": {"key": "TY", "work": {"title": "Types"}}}).status_code == 201
    made = c.post(f"{ws}/tasks", headers=james, json={"project": {"name": "TY"}, "task": {"work": {"title": "Doors"}}})
    assert made.status_code == 201, made.text
    task = made.json()["task"]
    assert task["ref"] == "TY-1" and task["id"].startswith("task_")
    assert made.json()["task"]["project"]["name"] == "TY" and made.json()["task"]["project"]["id"].startswith("project_")
    for path in (f"{ws}/tasks/{task['id']}", f"{ws}/tasks:get?task=TY-1", f"{ws}/tasks:get?task={task['id']}",
                 f"{ws}/tasks/TY-1"):
        r = c.get(path, headers=james)
        assert r.status_code == 200 and r.json()["task"]["id"] == task["id"], (path, r.text)
    assert c.get(f"{ws}/tasks:get?task=TY-9", headers=james).status_code == 404
    r = c.patch(f"{ws}/tasks:update", headers=james,
                json={"task": {"id": task["id"], "name": "TY-1"}, "changes": {"work": {"title": "Twins"}}})
    assert r.status_code == 200 and r.json()["task"]["work"]["title"] == "Twins", r.text
    r = c.patch(f"{ws}/tasks:update", headers=james,
                json={"task": {"id": "task_999999", "name": "TY-1"}, "changes": {"work": {"title": "No"}}})
    assert r.status_code == 422 and "TY-1 is " in r.text, r.text
    # MCP: its name (a leading @ or # off) or its id (or its number), never a name shaped as an id
    for given in ({"task": "TY-1"}, {"task_id": task["id"]}, {"task_id": int(task["id"][5:])},
                  {"task": "TY-1", "task_id": task["id"]}):
        text, err = call(c, scene, "get_task", **given)
        assert not err and "ref: TY-1" in text, (given, text)
    text, err = call(c, scene, "get_task", task=task["id"])
    assert err and "never shaped like an id" in text, text
    text, err = call(c, scene, "get_task")
    assert err, text
    text, err = call(c, scene, "update_task", task="TY-1", doers_add=["@scene"], doers_add_ids=[env_member(env, "james")])
    assert not err, text
    doers = c.get(f"{ws}/tasks:get?task=TY-1", headers=james).json()["task"]["work"]["doers"]
    assert {d["name"] for d in doers} == {"scene", "james"} and all(d["id"].startswith("mem_") for d in doers)
    # slash: the same pair
    r = c.post(f"{ws}/commands/tasks:run", headers=james, json={"args": f"get --task-id {task['id']}"})
    assert r.status_code == 200 and '"ref": "TY-1"' in r.json()["reply"], r.text
    r = c.post(f"{ws}/commands/tasks:run", headers=james, json={"args": "get TY-9"})
    assert r.status_code == 404, r.text


def env_member(env, handle: str) -> str:
    from messageboard.server import db

    conn = db.connect(env["data"] / "board.db")
    try:
        return f"mem_{conn.execute('SELECT id FROM members WHERE handle = ?', (handle,)).fetchone()['id']}"
    finally:
        conn.close()
