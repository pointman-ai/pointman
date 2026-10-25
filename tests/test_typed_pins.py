"""The posts you pin, through the typed routes (TYPES-5; docs/dev/pins.md, MB-624): PinPost and UnpinPost on a post,
and your pins listed with the summaries of their posts, threads, channels and authors."""

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_typed_conversations import NEXT, linked_ids, new_post, new_thread, ok


def test_pins_through_the_typed_routes(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    tid = new_thread(c, james, "Pins", "Root")["id"]["value"]
    first = new_post(c, scene, tid, "Worth keeping")["id"]["value"]
    second = new_post(c, scene, tid, "This one too")["id"]["value"]
    r = ok(c.post(f"{NEXT}/posts/{first}:pin", headers=james, json={}))
    pin = r["pin"]
    assert pin["post"] == {"value": first} and pin["thread"] == {"value": tid} and not pin.get("side")
    assert pin["excerpt"] == "Worth keeping" and pin["pinnedAt"].endswith("Z") and not pin.get("missing")
    assert first in linked_ids(r, "posts") and tid in linked_ids(r, "threads")
    assert pin["channel"]["value"] in linked_ids(r, "channels") and pin["author"]["value"] in linked_ids(r, "members")
    # again: only `side` changes
    assert ok(c.post(f"{NEXT}/posts/{first}:pin", headers=james, json={"side": True}))["pin"]["side"] is True
    ok(c.post(f"{NEXT}/posts/{second}:pin", headers=james, json={}))
    # yours alone, newest first, paged; a post's own read says you pinned it
    page = ok(c.get(f"{NEXT}/pins", headers=james, params={"limit": 1}))
    assert [p["post"]["value"] for p in page["postPins"]] == [second] and page["page"]["next"]
    rest = ok(c.get(f"{NEXT}/pins", headers=james, params={"after": page["page"]["next"]}))
    assert [p["post"]["value"] for p in rest["postPins"]] == [first]
    assert "postPins" not in ok(c.get(f"{NEXT}/pins", headers=editor))
    assert ok(c.get(f"{NEXT}/posts/{first}", headers=james))["activity"]["pinned"] == "PINNED_SIDE"
    assert "pinned" not in ok(c.get(f"{NEXT}/posts/{first}", headers=editor))["activity"]
    # a deleted post's pin stays, marked missing
    assert ok(c.delete(f"{NEXT}/posts/{second}", headers=james)) == {}
    gone = ok(c.get(f"{NEXT}/pins", headers=james))["postPins"]
    assert [(p["post"]["value"], p.get("missing", False), p["excerpt"] if "excerpt" in p else "") for p in gone] == \
        [(second, True, ""), (first, False, "Worth keeping")]
    assert ok(c.post(f"{NEXT}/posts/{first}:unpin", headers=james)) == {}
    assert c.post(f"{NEXT}/posts/{first}:unpin", headers=james).status_code == 404
    # refusals: a post you can't see, a page too big, a node's pin
    assert c.post(f"{NEXT}/posts/post_999999:pin", headers=james, json={}).status_code == 404
    assert c.get(f"{NEXT}/pins", headers=james, params={"limit": 0}).status_code == 422
    assert c.post(f"{NEXT}/posts/{first}:pin", headers=env["mac"], json={}).status_code == 403
    # a node reads what an agent reads (MB-549; ListPostPins names nodes since 294a09cb): its own pins, none of james's
    assert "postPins" not in ok(c.get(f"{NEXT}/pins", headers=env["mac"]))
