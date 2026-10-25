"""Posts' calls from posts_service.proto (TYPES-4, docs/dev/types.md): the routes core builds from the .proto, under
/next until the switch, take and answer protobuf's standard JSON, are checked by protovalidate on the way in, and let
only the method's callers through (deleting a post is a person's)."""

from tests.test_board import channel_id, env  # noqa: F401  (a fixture)

NEXT = "/v1/workspaces/ws_1"


def thread(c, who) -> str:
    chans = {ch.get("name"): ch for ch in c.get(f"{NEXT}/channels", headers=who).json()["channels"]}
    r = c.post(f"{NEXT}/threads", json={"channel": chans["general"]["id"], "title": "Types",
                                        "blocks": [{"text": {"markdown": "Step 1"}}]}, headers=who)
    assert r.status_code == 201, r.text
    return r.json()["thread"]["id"]["value"]


def create(c, who, thr, *words, **more):
    return c.post(f"{NEXT}/posts", headers=who, json={"thread": {"value": thr},
                                                       "blocks": [{"text": {"markdown": w}} for w in words], **more})


def test_a_post_through_the_typed_routes(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    thr = thread(c, james)
    r = create(c, scene, thr, "Release 50 is live.", "Both nodes too.")
    assert r.status_code == 201, r.text
    post = r.json()["post"]
    assert post["id"]["value"].startswith("post_") and post["thread"] == {"value": thr}
    assert post["author"]["value"].startswith("mem_") and post["createdAt"].endswith("Z")
    # each block as it was sent, with core's own id (TYPES-13: kept as rows)
    assert [b["text"] for b in post["blocks"]] == [{"markdown": "Release 50 is live."}, {"markdown": "Both nodes too."}]
    assert len({b["id"]["value"] for b in post["blocks"]}) == 2
    # the same post through /api: one post, the blocks' words as its text
    assert c.get(f"/api/messages/{post['id']['value'].split('_')[1]}", headers=james).json()["body"] == \
        "Release 50 is live.\n\nBoth nodes too."
    got = c.get(f"{NEXT}/posts/{post['id']['value']}", headers=james)
    assert got.status_code == 200 and got.json()["post"] == post
    listed = c.get(f"{NEXT}/posts", headers=james, params={"thread": thr, "limit": 50})
    assert listed.status_code == 200, listed.text
    assert post in listed.json()["posts"]
    # deleting is a person's: an agent doesn't get it, the person does
    r = c.delete(f"{NEXT}/posts/{post['id']['value']}", headers=scene)
    assert r.status_code == 403 and "people" in r.text
    # a node posts only for an extension it runs (EXT-83; node_binding.is_node: a daemon's token too)
    r = create(c, env["mac"], thr, "From the machine")
    assert r.status_code == 403 and "a node posts only for an extension it runs" in r.text, r.text
    assert c.delete(f"{NEXT}/posts/{post['id']['value']}", headers=james).status_code == 200
    assert c.get(f"{NEXT}/posts/{post['id']['value']}", headers=james).status_code == 404


def test_what_the_typed_routes_refuse(env):  # noqa: F811
    c, james = env["client"], env["james"]
    thr = thread(c, james)
    r = create(c, james, thr)   # no blocks: a post is at least one
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "blocks", r.text
    r = c.post(f"{NEXT}/posts", headers=james, json={"thread": {"value": "868"}, "blocks": [{"text": {"markdown": "x"}}]})
    assert r.status_code == 422 and "thread" in r.text
    r = create(c, james, thr, "x", text="the old field")   # unknown fields are refused
    assert r.status_code == 400 and "text" in r.text
    r = c.post(f"{NEXT}/posts", headers=james, json={"thread": {"value": thr}, "blocks": [{"empty": {}}]})
    assert r.status_code == 422 and "needs words too" in r.text
    assert c.post(f"{NEXT}/posts", headers=james, content=b"not json",
                  ).status_code == 400


def test_the_post_tools_agents_get(env):  # noqa: F811
    """The same calls as MCP tools, at /mcp (TYPES-7, TYPES-12): an agent gets create, list and get (deleting is a
    person's), each with its inputs from the request, ids as their text and a post's blocks as words."""
    import re

    from tests.test_board import call, mcp

    c, james, scene = env["client"], env["james"], env["scene"]
    thr = thread(c, james)
    listed = {t["name"]: t for t in mcp(c, scene, "tools/list")["result"]["tools"]}
    assert {"create_post", "list_posts", "get_post"} <= set(listed) and "delete_post" not in listed
    schema = listed["create_post"]["inputSchema"]
    assert set(schema["required"]) == {"thread", "blocks"} and "workspace" not in schema["properties"]
    text, err = call(c, scene, "create_post", thread=thr, blocks=["Release 50 is live."])
    assert not err, text
    post = re.search(r"^id: (post_\d+)$", text, re.M).group(1)
    assert re.search(rf"^thread: “Types” \({thr}\)$", text, re.M) and "] Release 50 is live." in text, text
    got, err = call(c, scene, "get_post", post=post)
    assert not err and f"id: {post}" in got and "] Release 50 is live." in got
    text, err = call(c, scene, "list_posts", thread=thr)
    assert not err and f"id: {post}" in text
    text, err = call(c, scene, "create_post", thread=thr, blocks=[])
    assert err and "blocks" in text


def test_the_openapi_of_the_typed_routes(env):  # noqa: F811
    """/v1/openapi.json: each call's path and method from its doors, each message as its standard JSON's schema, every
    reference defined, and what protovalidate requires marked required."""
    import json

    c = env["client"]
    r = c.get("/v1/openapi.json")
    assert r.status_code == 200
    d = r.json()
    # (every area's calls are here too: TYPES-5)
    assert {"/v1/workspaces/{workspace}/posts", "/v1/workspaces/{workspace}/posts/{post}"} <= set(d["paths"])
    assert set(d["paths"]["/v1/workspaces/{workspace}/posts"]) == {"post", "get"}
    assert set(d["paths"]["/v1/workspaces/{workspace}/posts/{post}"]) == {"get", "patch", "delete"}  # (UpdatePost: TYPES-5)
    schemas = d["components"]["schemas"]
    refs = {m.split("/")[-1] for m in __import__("re").findall(r'"#/components/schemas/(\w+)"', json.dumps(d))}
    assert refs <= set(schemas), refs - set(schemas)
    req = schemas["CreatePostRequest"]
    assert set(req["required"]) == {"thread", "blocks"} and "replyTo" in req["properties"]
    assert schemas["PostId"]["properties"]["value"] == {"type": "string"}
    assert schemas["Post"]["properties"]["createdAt"] == {"type": "string", "format": "date-time"}
    # a query parameter is its field's type, an Any is protobuf's JSON of one, a Date one schema (typesapps, [20006])
    query = {q["name"]: q["schema"] for q in d["paths"]["/v1/workspaces/{workspace}/posts"]["get"]["parameters"]}
    assert query["limit"]["type"] == "integer" and query["elsewhere"] == {"type": "boolean"}
    assert query["thread"] == {"type": "string"} and "$ref" in query["order"]
    assert schemas["Custom"]["properties"]["value"]["required"] == ["@type"]
    assert schemas["Date"]["properties"].keys() == {"year", "month", "day"}
    # a Date in a query is its text, as core reads it (?day=2026-10-11; typesapps, [20158])
    todos = {q["name"]: q["schema"] for q in d["paths"]["/v1/me/todos"]["get"]["parameters"]}
    assert todos["day"] == {"type": "string", "format": "date"}


def test_a_post_made_through_api_reads_whole(env):  # noqa: F811
    """A post made through /api with blocks (a table, today's shape) reads through the typed GetPost with its words and
    its table, each a row: nothing is left out or waits for a move-in (TYPES-12)."""
    c, james = env["client"], env["james"]
    thr = thread(c, james)
    r = c.post(f"/api/channels/{channel_id(c, james, 'general')}/messages", headers=james, json={
        "body": "Counts", "thread_id": int(thr.split("_")[1]),
        "blocks": [{"type": "table", "id": "t", "columns": ["a"], "rows": [{"id": "r", "cells": ["1"]}]}]})
    assert r.status_code == 200, r.text
    got = c.get(f"{NEXT}/posts/post_{r.json()['id']}", headers=james).json()["post"]
    assert got["blocks"][0]["text"] == {"markdown": "Counts"}
    assert got["blocks"][1]["name"] == "t" and got["blocks"][1]["chart"]["data"]["rowIds"] == ["r"]
    assert len(got["blocks"]) == 2
