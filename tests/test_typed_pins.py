"""The posts you pin, through the typed routes (TYPES-5; docs/dev/pins.md, MB-624): PinPost and UnpinPost on a post,
and your pins listed with the summaries of their posts, threads, channels and authors."""

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_typed_conversations import NEXT, linked_ids, new_post, new_thread, ok


def test_pins_through_the_typed_routes(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    tid = new_thread(c, james, "Pins", "Root")["id"]
    first = new_post(c, scene, tid, "Worth keeping")["id"]
    second = new_post(c, scene, tid, "This one too")["id"]
    r = ok(c.post(f"{NEXT}/posts/{first}:pin", headers=james, json={}))
    pin = r["pin"]
    assert pin["post"] == {"id": first} and pin["thread"] == {"id": tid} and not pin.get("side")
    assert pin["excerpt"] == "Worth keeping" and pin["pinnedAt"].endswith("Z") and not pin.get("missing")
    assert first in linked_ids(r, "posts") and tid in linked_ids(r, "threads")
    assert pin["channel"]["id"] in linked_ids(r, "channels") and pin["author"]["id"] in linked_ids(r, "members")
    # again: only `side` changes
    assert ok(c.post(f"{NEXT}/posts/{first}:pin", headers=james, json={"side": True}))["pin"]["side"] is True
    ok(c.post(f"{NEXT}/posts/{second}:pin", headers=james, json={}))
    # yours alone, newest first, paged; a post's own read says you pinned it
    page = ok(c.get(f"{NEXT}/pins", headers=james, params={"limit": 1}))
    assert [p["post"]["id"] for p in page["postPins"]] == [second] and page["page"]["next"]
    rest = ok(c.get(f"{NEXT}/pins", headers=james, params={"after": page["page"]["next"]}))
    assert [p["post"]["id"] for p in rest["postPins"]] == [first]
    assert "postPins" not in ok(c.get(f"{NEXT}/pins", headers=editor))
    assert ok(c.get(f"{NEXT}/posts/{first}", headers=james))["activity"]["pinned"] == "PINNED_SIDE"
    assert "pinned" not in ok(c.get(f"{NEXT}/posts/{first}", headers=editor))["activity"]
    # a deleted post's pin stays, marked missing
    assert ok(c.delete(f"{NEXT}/posts/{second}", headers=james)) == {}
    gone = ok(c.get(f"{NEXT}/pins", headers=james))["postPins"]
    assert [(p["post"]["id"], p.get("missing", False), p["excerpt"] if "excerpt" in p else "") for p in gone] == \
        [(second, True, ""), (first, False, "Worth keeping")]
    assert ok(c.post(f"{NEXT}/posts/{first}:unpin", headers=james)) == {}
    assert c.post(f"{NEXT}/posts/{first}:unpin", headers=james).status_code == 404
    # refusals: a post you can't see, a page too big, a node's pin
    assert c.post(f"{NEXT}/posts/post_999999:pin", headers=james, json={}).status_code == 404
    assert c.get(f"{NEXT}/pins", headers=james, params={"limit": 0}).status_code == 422
    assert c.post(f"{NEXT}/posts/{first}:pin", headers=env["mac"], json={}).status_code == 403
    # a node reads what an agent reads (MB-549; ListPostPins names nodes since 294a09cb): its own pins, none of james's
    assert "postPins" not in ok(c.get(f"{NEXT}/pins", headers=env["mac"]))


def test_a_pin_says_when_its_side_thread_was_last_active_and_whats_new(env):  # noqa: F811
    """MB-849: the Inbox's Pinned sorts by a pin's `activeAt` (its side thread's newest reply, else the post's own
    time) and marks its `unread` replies, as replies.sides counts them."""
    from datetime import datetime

    def at(text: str) -> float:
        return datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp()

    c, james, scene = env["client"], env["james"], env["scene"]
    tid = new_thread(c, james, "Pins", "Root")["id"]
    first = new_post(c, scene, tid, "Worth keeping")
    pin = ok(c.post(f"{NEXT}/posts/{first['id']}:pin", headers=james, json={"side": True}))["pin"]
    assert abs(at(pin["activeAt"]) - at(first["createdAt"])) < 0.01 and "unread" not in pin   # no side thread yet
    reply = new_post(c, scene, tid, "Two takes in the side thread", replyTo={"id": first["id"]}, side=True)
    [listed] = ok(c.get(f"{NEXT}/pins", headers=james))["postPins"]
    assert abs(at(listed["activeAt"]) - at(reply["createdAt"])) < 0.01 and listed["unread"] == 1
    # read, nothing new
    assert ok(c.patch(f"{NEXT}/threads/{tid}/readState", json={}, headers=james)) == {}
    [listed] = ok(c.get(f"{NEXT}/pins", headers=james))["postPins"]
    assert "unread" not in listed
