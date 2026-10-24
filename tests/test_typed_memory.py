"""Memory's calls from memory_service.proto (TYPES-5, docs/dev/types.md): through /next, over today's /v1 routes, in
protobuf's standard JSON, checked by protovalidate on the way in. A memory is its member's alone."""

from tests.test_board import call, env  # noqa: F401  (a fixture)
from tests.test_replies import general
from tests.test_typed_mcp import line

NEXT = "/next/v1/workspaces/ws_1"


def a_post(c, who) -> tuple[str, str]:
    text, err = call(c, who, "create_thread", channel=general(c, who), title="Memory", blocks=["Qdrant on core"])
    assert not err, text
    thread = line(text, "id")
    return thread.replace("thr_", "post_"), thread       # (its first post)


def test_memories_through_the_typed_routes(env):  # noqa: F811
    c, scene, editor = env["client"], env["scene"], env["editor"]
    post, thread = a_post(c, scene)
    r = c.post(f"{NEXT}/memories", headers=scene, json={"text": "Qdrant stays on core", "kind": "KIND_DECISION",
                                                        "posts": [{"value": post}]})
    assert r.status_code == 201, r.text
    m = r.json()["memory"]
    assert m["id"]["value"].startswith("memo_") and m["kind"] == "KIND_DECISION" and m["text"] == "Qdrant stays on core"
    assert m["sources"] == [{"post": {"value": post}, "thread": {"value": thread}}]
    assert m["createdAt"].endswith("Z") and m["updatedAt"].endswith("Z")
    assert [(t["id"]["value"], t["title"]) for t in r.json()["linked"]["threads"]] == [(thread, "Memory")]
    assert [p_["id"]["value"] for p_ in r.json()["linked"]["posts"]] == [post]          # what it links, summarized
    # the same memory through today's /v1
    assert c.get("/v1/workspaces/ws_1/memories", headers=scene).json()["items"][0]["id"] == m["id"]["value"]

    second = c.post(f"{NEXT}/memories", headers=scene, json={"text": "the bench sets the weights"}).json()["memory"]
    assert second["kind"] == "KIND_NOTE"   # a note unless you say
    # paged, newest first; one kind
    first = c.get(f"{NEXT}/memories", headers=scene, params={"limit": 1})
    assert first.status_code == 200, first.text
    assert [x["id"] for x in first.json()["memories"]] == [second["id"]]
    assert first.json()["page"]["next"] == second["id"]["value"]
    rest = c.get(f"{NEXT}/memories", headers=scene, params={"after": first.json()["page"]["next"]}).json()
    assert [x["id"] for x in rest["memories"]] == [m["id"]] and "next" not in rest.get("page", {})
    only = c.get(f"{NEXT}/memories", headers=scene, params={"kind": "KIND_DECISION"}).json()
    assert [x["id"] for x in only["memories"]] == [m["id"]]

    # changes: words and kind; posts by adding and taking away
    r = c.patch(f"{NEXT}/memories/{m['id']['value']}", headers=scene,
                json={"text": "Qdrant stays on core, for now", "postsRemove": [{"value": post}]})
    assert r.status_code == 200, r.text
    changed = r.json()["memory"]
    assert changed["text"] == "Qdrant stays on core, for now" and changed["kind"] == "KIND_DECISION"
    assert "sources" not in changed
    r = c.patch(f"{NEXT}/memories/{m['id']['value']}", headers=scene, json={"postsAdd": [{"value": post}]})
    assert r.json()["memory"]["sources"] == m["sources"]

    # recall: the memory cites the post, so the post comes back, lifted by it, with its author as a member
    r = c.post(f"{NEXT}/memories:recall", headers=scene, json={"query": "qdrant core"})
    assert r.status_code == 200, r.text
    hits = r.json()["hits"]
    assert [list(h)[:2] for h in hits] == [["score", "lanes"]] and "post" in hits[0]
    found = hits[0]["post"]
    assert found["id"] == {"value": post} and found["thread"] == {"value": thread}
    assert found["memories"] == [{"id": m["id"], "kind": "KIND_DECISION", "text": "Qdrant stays on core, for now"}]
    assert hits[0]["lanes"]["memory_words"] == 0
    linked = r.json()["linked"]
    assert [x["handle"] for x in linked["members"]] == ["scene"] and found["author"] == linked["members"][0]["id"]
    r = c.post(f"{NEXT}/memories:recall", headers=scene, json={"query": "bench weights", "scope": "RECALL_SCOPE_MINE"})
    assert [h["memory"]["id"] for h in r.json()["hits"]] == [second["id"]]

    # yours alone
    assert c.get(f"{NEXT}/memories", headers=editor).json().get("memories", []) == []
    assert c.patch(f"{NEXT}/memories/{m['id']['value']}", headers=editor, json={"kind": "KIND_FACT"}).status_code == 404
    assert c.delete(f"{NEXT}/memories/{m['id']['value']}", headers=editor).status_code == 404
    r = c.delete(f"{NEXT}/memories/{m['id']['value']}", headers=scene)
    assert r.status_code == 200 and r.json() == {}
    r = c.post(f"{NEXT}/memories:recall", headers=scene, json={"query": "qdrant", "scope": "RECALL_SCOPE_MINE"})
    assert r.json().get("hits", []) == []


def test_what_the_typed_memory_routes_refuse(env):  # noqa: F811
    c, scene = env["client"], env["scene"]
    for body, field in (({"text": ""}, "text"), ({"text": "x" * 4001}, "text"),
                        ({"text": "x", "kind": "KIND_UNSPECIFIED"}, "kind"),
                        ({"text": "x", "posts": [{"value": "thr_1"}]}, "posts"),
                        ({"text": "x", "posts": [{"value": f"post_{n}"} for n in range(1, 22)]}, "posts")):
        r = c.post(f"{NEXT}/memories", headers=scene, json=body)
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"].startswith(field), (body, r.text)
    r = c.post(f"{NEXT}/memories", headers=scene, json={"text": "x", "kind": "rumour"})   # not a kind there is
    assert r.status_code == 400, r.text
    r = c.post(f"{NEXT}/memories", headers=scene, json={"text": "x", "refs": []})          # /v1's name, not the type's
    assert r.status_code == 400 and "refs" in r.text
    assert c.get(f"{NEXT}/memories", headers=scene, params={"limit": 201}).status_code == 422
    assert c.patch(f"{NEXT}/memories/memo_x", headers=scene, json={}).status_code == 422
    r = c.post(f"{NEXT}/memories:recall", headers=scene, json={"query": "x", "limit": 51})
    assert r.status_code == 422 and "limit" in r.text
    # a node keeps no memories (people and agents do)
    r = c.post(f"{NEXT}/memories", headers=env["mac"], json={"text": "from the machine"})
    assert r.status_code == 403 and "people and agents" in r.text
