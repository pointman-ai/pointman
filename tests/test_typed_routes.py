"""How the typed routes read a path or query value (TYPES-5, messageboard/typed/routes.py): each as its field's type, a
date as YYYY-MM-DD, a repeated field's every value, and text that's none of these left for the parse to refuse (400),
never a 500."""

import pytest
from google.protobuf import json_format
from starlette.datastructures import QueryParams

from messageboard.typed.routes import from_query, from_text
from pointman.v1 import posts_service_pb2, projects_pb2, projects_service_pb2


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
    assert given == {"task": {"ref": "MB-12"}, "linksAdd": ["https://a.example", "https://b.example"],
                     "doersAdd": [{"handle": "@cairn"}, {"id": {"value": "mem_7"}}]}
    req = json_format.ParseDict(given, projects_service_pb2.UpdateTaskRequest())
    assert list(req.links_add) == ["https://a.example", "https://b.example"] and req.doers_add[1].id.value == "mem_7"
    # one value is a list of one; a list's page is still `after` and `limit`
    fields = {f.name: f for f in projects_service_pb2.ListTasksRequest.DESCRIPTOR.fields}
    assert from_query(fields, QueryParams("project=MB&closed=true&after=x&limit=5")) == {
        "project": {"key": "MB"}, "closed": True, "page": {"after": "x", "limit": 5}}
