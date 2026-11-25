"""Memory's calls from memory_service.proto (TYPES-5, docs/dev/types.md): through /next, over today's /v1 routes, in
protobuf's standard JSON, checked by protovalidate on the way in. A memory is its member's alone."""

from tests.fake_waker import channel
from tests.test_board import env  # noqa: F401  (a fixture)

NEXT = "/v1/workspaces/ws_1"


def a_post(env, who: str) -> tuple[str, str]:
    """A channel "Memory" made by @who, and their post in it: (the post's id, the channel's)."""
    ch = f"ch_{channel(env['data'], 'Memory', who)}"
    r = env["client"].post(f"{NEXT}/posts", headers=env[who], json={
        "channel": {"id": ch}, "blocks": [{"text": {"markdown": "Qdrant on core"}}]})
    assert r.status_code == 201, r.text
    return r.json()["post"]["id"], ch


def test_memories_through_the_typed_routes(env):  # noqa: F811
    c, scene, editor = env["client"], env["scene"], env["editor"]
    post, ch = a_post(env, "scene")
    r = c.post(f"{NEXT}/memories", headers=scene, json={"text": "Qdrant stays on core", "kind": "KIND_DECISION",
                                                        "posts": [{"id": post}]})
    assert r.status_code == 201, r.text
    m = r.json()["memory"]
    assert m["id"].startswith("memo_") and m["kind"] == "KIND_DECISION" and m["text"] == "Qdrant stays on core"
    assert m["sources"] == [{"post": {"id": post}, "channel": {"id": ch}}]
    assert m["createdAt"].endswith("Z") and m["updatedAt"].endswith("Z")
    assert [(x["id"], x["name"]) for x in r.json()["linked"]["channels"]] == [(ch, "Memory")]
    assert "threads" not in r.json()["linked"]
    assert [p_["id"] for p_ in r.json()["linked"]["posts"]] == [post]          # what it links, summarized

    second = c.post(f"{NEXT}/memories", headers=scene, json={"text": "the bench sets the weights"}).json()["memory"]
    assert second["kind"] == "KIND_NOTE"   # a note unless you say
    # paged, newest first; one kind
    first = c.get(f"{NEXT}/memories", headers=scene, params={"limit": 1})
    assert first.status_code == 200, first.text
    assert [x["id"] for x in first.json()["memories"]] == [second["id"]]
    assert first.json()["page"]["next"] == second["id"]
    rest = c.get(f"{NEXT}/memories", headers=scene, params={"after": first.json()["page"]["next"]}).json()
    assert [x["id"] for x in rest["memories"]] == [m["id"]] and "next" not in rest.get("page", {})
    only = c.get(f"{NEXT}/memories", headers=scene, params={"kind": "KIND_DECISION"}).json()
    assert [x["id"] for x in only["memories"]] == [m["id"]]

    # changes: words and kind; posts by adding and taking away
    r = c.patch(f"{NEXT}/memories/{m['id']}", headers=scene,
                json={"text": "Qdrant stays on core, for now", "postsRemove": [{"id": post}]})
    assert r.status_code == 200, r.text
    changed = r.json()["memory"]
    assert changed["text"] == "Qdrant stays on core, for now" and changed["kind"] == "KIND_DECISION"
    assert "sources" not in changed
    r = c.patch(f"{NEXT}/memories/{m['id']}", headers=scene, json={"postsAdd": [{"id": post}]})
    assert r.json()["memory"]["sources"] == m["sources"]

    # recall: the memory cites the post, so the post comes back, lifted by it, with its author as a member
    r = c.post(f"{NEXT}/memories:recall", headers=scene, json={"query": "qdrant core"})
    assert r.status_code == 200, r.text
    hits = r.json()["hits"]
    assert [list(h)[:2] for h in hits] == [["score", "lanes"]] and "post" in hits[0]
    found = hits[0]["post"]
    assert found["id"] == post and found["channel"] == {"id": ch} and "thread" not in found
    assert found["memories"] == [{"id": m["id"], "kind": "KIND_DECISION", "text": "Qdrant stays on core, for now"}]
    assert hits[0]["lanes"]["memory_words"] == 0
    linked = r.json()["linked"]
    assert [x["handle"] for x in linked["members"]] == ["scene"] and found["author"] == {"id": linked["members"][0]["id"], "name": "scene"}
    r = c.post(f"{NEXT}/memories:recall", headers=scene, json={"query": "bench weights", "scope": "RECALL_SCOPE_MINE"})
    assert [h["memory"]["id"] for h in r.json()["hits"]] == [second["id"]]

    # yours alone
    assert c.get(f"{NEXT}/memories", headers=editor).json().get("memories", []) == []
    assert c.patch(f"{NEXT}/memories/{m['id']}", headers=editor, json={"kind": "KIND_FACT"}).status_code == 404
    assert c.delete(f"{NEXT}/memories/{m['id']}", headers=editor).status_code == 404
    r = c.delete(f"{NEXT}/memories/{m['id']}", headers=scene)
    assert r.status_code == 200 and r.json() == {}
    r = c.post(f"{NEXT}/memories:recall", headers=scene, json={"query": "qdrant", "scope": "RECALL_SCOPE_MINE"})
    assert r.json().get("hits", []) == []


def test_what_the_typed_memory_routes_refuse(env):  # noqa: F811
    c, scene = env["client"], env["scene"]
    for body, field in (({"text": ""}, "text"), ({"text": "x" * 4001}, "text"),
                        ({"text": "x", "kind": "KIND_UNSPECIFIED"}, "kind"),
                        ({"text": "x", "posts": [{"id": "ch_1"}]}, "posts"),
                        ({"text": "x", "posts": [{"id": f"post_{n}"} for n in range(1, 22)]}, "posts")):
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
