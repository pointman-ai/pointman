"""Posts you pinned (docs/dev/pins.md, MB-624; James, thread 649 [19387]): yours alone, like a bookmark, one per
post you can see, with its side thread or not; listed newest first, a deleted post's pin kept as a missing Ref and
one you can't see any more hidden; PostOut.pinned, pin.added and pin.removed, and Pinned in Today."""

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_launch import general
from tests.test_server import make_token

BASE = "/v1/workspaces/ws_1"
TZ = {"tz": "Europe/London"}


def thread(c, headers, title, text, channel=None):
    r = c.post(f"{BASE}/channels/{channel or general(c, headers)}/threads", json={"title": title, "text": text},
               headers=headers)
    assert r.status_code == 201, r.text
    return r.json()


def post(c, headers, thr, text, **more):
    r = c.post(f"{BASE}/threads/{thr}/posts", json={"text": text, **more}, headers=headers)
    assert r.status_code == 201, r.text
    return r.json()


def pin(c, headers, post_id, **body):
    return c.put(f"{BASE}/pins/{post_id}", json=body or None, headers=headers)


def pins(c, headers, **params) -> dict:
    r = c.get(f"{BASE}/pins", headers=headers, params=params)
    assert r.status_code == 200, r.text
    return r.json()


def root_post(t) -> str:
    return "post_" + t["id"].removeprefix("thr_")


def thread_posts(c, headers, thr) -> dict:
    r = c.get(f"{BASE}/threads/{thr}/posts", headers=headers)
    assert r.status_code == 200, r.text
    return {p["id"]: p for p in r.json()["items"]}


def test_pin_repin_unpin(env):  # noqa: F811
    """A pin is yours: PUT pins it (idempotent; again, only `side` changes), DELETE unpins it, 404 when it isn't."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = thread(c, james, "Relight", "Can you re-light the set?\n\nThe key is too warm, and the fill is far too low.")
    reply = post(c, scene, t["id"], "On it")

    r = pin(c, james, root_post(t))
    assert r.status_code == 200, r.text
    got = r.json()
    assert got["post"]["kind"] == "post" and got["post"]["id"] == root_post(t) and got["post"]["state"] == "open"
    assert got["post"]["url"] == f"pointman://thread/{t['id'][4:]}?post={root_post(t)[5:]}"
    assert got["thread"]["label"] == "Relight" and got["channel"]["label"] == "#general"
    assert got["author"]["label"] == "@james" and got["side"] is False
    assert got["excerpt"] == "Can you re-light the set? The key is too warm, and the fill is far too low."
    first_at = got["pinned_at"]

    # again, with its side thread: the same pin, side now, pinned when it was
    again = pin(c, james, root_post(t), side=True).json()
    assert again["side"] is True and again["pinned_at"] == first_at
    assert [p["post"]["id"] for p in pins(c, james)["items"]] == [root_post(t)]
    assert pin(c, james, root_post(t), side=False).json()["side"] is False

    # someone else's pins are their own
    assert pins(c, scene)["items"] == []
    assert pin(c, scene, reply["id"]).status_code == 200
    assert [p["post"]["id"] for p in pins(c, scene)["items"]] == [reply["id"]]
    assert [p["post"]["id"] for p in pins(c, james)["items"]] == [root_post(t)]

    assert c.delete(f"{BASE}/pins/{root_post(t)}", headers=james).status_code == 204
    assert pins(c, james)["items"] == []
    r = c.delete(f"{BASE}/pins/{root_post(t)}", headers=james)
    assert r.status_code == 404 and r.json()["error"]["code"] == "not_found"
    assert c.delete(f"{BASE}/pins/{reply['id']}", headers=james).status_code == 404     # scene's, not his
    assert [p["post"]["id"] for p in pins(c, scene)["items"]] == [reply["id"]]
    assert pin(c, james, "post_99999").status_code == 404
    assert pin(c, james, "nonsense").status_code == 404
