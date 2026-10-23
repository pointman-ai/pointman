"""Posts you pinned (docs/dev/pins.md, MB-624; James, thread 649 [19387]): yours alone, like a bookmark, one per
post you can see, with its side thread or not; listed newest first, a deleted post's pin kept as a missing Ref and
one you can't see any more hidden; PostOut.pinned, pin.added and pin.removed, and Pinned in Today."""

import time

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


def events(c, headers, after) -> list[dict]:
    r = c.get(f"{BASE}/events", headers=headers, params={"after": after})
    assert r.status_code == 200, r.text
    return r.json()["items"]


def cursor(c, headers) -> str:
    return c.get(f"{BASE}/events", headers=headers).json()["next"]


def test_only_a_post_you_can_see_and_hidden_once_you_cant(env):  # noqa: F811
    """No pin, and no excerpt, for a post you can't see (a DM you're not in, another workspace's); one you pinned
    is left out once you lose access, kept, and back when you see it again."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    dm = c.post(f"{BASE}/dms", json={"with": ["scene"]}, headers=james).json()
    secret = thread(c, james, "Just us", "The launch date is the 30th", channel=dm["id"])
    r = pin(c, editor, root_post(secret))
    assert r.status_code == 404 and "30th" not in r.text
    assert pins(c, editor)["items"] == []

    assert pin(c, scene, root_post(secret)).status_code == 200
    seen = pins(c, scene)["items"]
    assert [p["excerpt"] for p in seen] == ["The launch date is the 30th"] and seen[0]["channel"]["label"] == "a DM"
    conn = db.connect(env["data"] / "board.db")
    scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    dm_id = int(dm["id"].removeprefix("ch_"))
    conn.execute("DELETE FROM channel_members WHERE channel_id = ? AND member_id = ?", (dm_id, scene_id))
    out = c.get(f"{BASE}/pins", headers=scene)
    assert out.json()["items"] == [] and "30th" not in out.text
    assert conn.execute("SELECT COUNT(*) FROM post_pins WHERE member_id = ?", (scene_id,)).fetchone()[0] == 1
    assert pin(c, scene, root_post(secret)).status_code == 404       # not again, either
    conn.execute("INSERT INTO channel_members (channel_id, member_id, joined_at) VALUES (?, ?, ?)",
                 (dm_id, scene_id, time.time()))
    conn.close()
    assert [p["post"]["id"] for p in pins(c, scene)["items"]] == [root_post(secret)]
    # another workspace's address for it is no address
    assert c.put(f"/v1/workspaces/ws_2/pins/{root_post(secret)}", headers=scene).status_code in (403, 404)


def test_newest_pin_first_a_page_at_a_time(env):  # noqa: F811
    """Newest pin first, whenever the posts were written; a repin keeps its place; `next` pages on."""
    c, james = env["client"], env["james"]
    t = thread(c, james, "Order", "first post")
    ids = [root_post(t)] + [post(c, james, t["id"], f"post {n}")["id"] for n in range(1, 5)]
    for i in (ids[2], ids[0], ids[4], ids[1], ids[3]):
        assert pin(c, james, i).status_code == 200
    assert pin(c, james, ids[2], side=True).status_code == 200            # a repin doesn't move it
    newest = [ids[3], ids[1], ids[4], ids[0], ids[2]]
    assert [p["post"]["id"] for p in pins(c, james)["items"]] == newest
    first = pins(c, james, limit=2)
    assert [p["post"]["id"] for p in first["items"]] == newest[:2] and first["next"]
    second = pins(c, james, limit=2, after=first["next"])
    third = pins(c, james, limit=2, after=second["next"])
    assert [p["post"]["id"] for p in second["items"] + third["items"]] == newest[2:] and third["next"] is None
    assert c.get(f"{BASE}/pins", headers=james, params={"after": "evt_3"}).status_code == 404


def test_post_out_says_whether_you_pinned_it(env):  # noqa: F811
    """PostOut.pinned is the reader's own: post, side (with its side thread), or null."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = thread(c, james, "Tint", "pin me")
    other = post(c, scene, t["id"], "and me, with my side thread")
    plain = post(c, scene, t["id"], "not me")
    pin(c, james, root_post(t))
    pin(c, james, other["id"], side=True)
    mine = thread_posts(c, james, t["id"])
    assert (mine[root_post(t)]["pinned"], mine[other["id"]]["pinned"], mine[plain["id"]]["pinned"]) == (
        "post", "side", None)
    assert all(p["pinned"] is None for p in thread_posts(c, scene, t["id"]).values())      # james's, not scene's


def test_events_to_the_pinner_alone(env):  # noqa: F811
    """pin.added (with the pin) and pin.removed reach the pinner's other apps, and nobody else's."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = thread(c, james, "Events", "watch this")
    start, theirs = cursor(c, james), cursor(c, scene)
    pin(c, james, root_post(t))
    pin(c, james, root_post(t), side=True)
    pin(c, james, root_post(t), side=True)                    # no change: no event
    c.delete(f"{BASE}/pins/{root_post(t)}", headers=james)
    got = [e for e in events(c, james, start) if e["type"].startswith("pin.")]
    assert [(e["type"], e["post_id"], e["thread"]) for e in got] == [
        ("pin.added", root_post(t), t["id"]), ("pin.added", root_post(t), t["id"]),
        ("pin.removed", root_post(t), t["id"])]
    # each pin.added carries the pin as it is when read: unpinned since, so none
    assert [e["pin"] for e in got] == [None, None, None]
    pin(c, james, root_post(t), side=True)
    now = [e for e in events(c, james, start) if e["type"] == "pin.added"][-1]
    assert now["pin"]["side"] is True and now["pin"]["excerpt"] == "watch this"
    assert not [e for e in events(c, scene, theirs) if e["type"].startswith("pin.")]


def test_a_deleted_post_stays_pinned_as_missing(env):  # noqa: F811
    """Never dropped silently: a post deleted since is still listed, its Ref missing and its excerpt empty."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = thread(c, james, "Gone", "keep this")
    doomed = post(c, scene, t["id"], "this goes away")
    pin(c, james, doomed["id"])
    assert c.delete(f"{BASE}/posts/{doomed['id']}", headers=scene).status_code == 204
    (got,) = pins(c, james)["items"]
    assert got["post"]["state"] == "missing" and got["post"]["url"] == "" and got["excerpt"] == ""
    assert got["thread"]["state"] == "open" and got["author"]["label"] == "@scene"
    assert pin(c, james, doomed["id"]).status_code == 404               # can't pin it again
    assert c.delete(f"{BASE}/pins/{doomed['id']}", headers=james).status_code == 204     # but can unpin it
    assert pins(c, james)["items"] == []

    # a deleted channel's pins read the same way: missing, never its text
    look = c.post(f"{BASE}/channels", json={"name": "lookdev"}, headers=james).json()
    shot = thread(c, james, "Shot 12", "too blue", channel=look["id"])
    pin(c, james, root_post(shot))
    assert c.delete(f"{BASE}/channels/{look['id']}", headers=james).status_code == 204
    out = c.get(f"{BASE}/pins", headers=james)
    (got,) = out.json()["items"]
    assert [got[k]["state"] for k in ("post", "thread", "channel")] == ["missing"] * 3 and "too blue" not in out.text


def today(c, headers, **params):
    r = c.get(f"{BASE}/today", headers=headers, params={**TZ, **params})
    assert r.status_code == 200, r.text
    return r.json()


def test_pinned_in_today(env):  # noqa: F811
    """A core section, offered in `available` and shown once added: the newest ten, each opening its post or side
    thread; a swipe or delete unpins; All pinned opens the panel; today.updated names it."""
    c, james, scene = env["client"], env["james"], env["scene"]
    out = today(c, james, available=1)
    assert "pinned" not in [s["id"] for s in out["sections"]]                     # not by default
    assert {"id": "pinned", "title": "Pinned", "from": "core"} in out["available"]
    r = c.put("/v1/me/config", headers=james,
              json={"version": 0, "values": {"app.today.sections": ["todos", "pinned"]}})
    assert r.status_code == 200, r.text
    (empty,) = next(s for s in today(c, james)["sections"] if s["id"] == "pinned")["blocks"]
    assert empty["type"] == "empty"

    t = thread(c, james, "Today", "the root")
    side = post(c, scene, t["id"], "a long one " + "x" * 300)
    start = cursor(c, james)
    pin(c, james, root_post(t))
    pin(c, james, side["id"], side=True)
    assert any(e["type"] == "today.updated" and "pinned" in e["today"]["sections"] for e in events(c, james, start))
    section = next(s for s in today(c, james)["sections"] if s["id"] == "pinned")
    assert section["title"] == "Pinned"
    rows, more = section["blocks"]
    assert rows["type"] == "list" and [i["id"] for i in rows["items"]] == [side["id"], root_post(t)]
    first = rows["items"][0]
    assert first["title"].startswith("a long one x") and len(first["title"]) <= 200
    assert first["subtitle"] == "Today · #general" and first["avatar"] == "scene"
    assert first["link"] == f"pointman://thread/{t['id'][4:]}?post={side['id'][5:]}&side=1"
    assert rows["items"][1]["link"] == f"pointman://thread/{t['id'][4:]}?post={root_post(t)[5:]}"
    assert first["swipe"] == [{"id": "unpin", "title": "Unpin", "tone": "bad"}]
    assert more == {"type": "text", "id": "pinned.all", "markdown": "[All pinned](pointman://pinned)"}

    # an edit to a pinned post moves it too
    start = cursor(c, james)
    assert c.patch(f"{BASE}/posts/{side['id']}", headers=scene, json={"text": "shorter"}).status_code == 200
    assert any(e["type"] == "today.updated" and "pinned" in e["today"]["sections"] for e in events(c, james, start))

    # swipe and delete unpin; one that's gone already is gone, as asked
    r = c.post(f"{BASE}/today/input", headers=james, params=TZ,
               json={"section": "pinned", "block": "pinned", "input": {"kind": "swipe", "item": side["id"],
                                                                       "action": "unpin"}})
    assert r.status_code == 200, r.text
    assert [i["id"] for i in r.json()["blocks"][0]["items"]] == [root_post(t)]
    for _ in range(2):
        r = c.post(f"{BASE}/today/input", headers=james, params=TZ,
                   json={"section": "pinned", "block": "pinned", "input": {"kind": "delete", "item": root_post(t)}})
        assert r.status_code == 200 and r.json()["blocks"][0]["type"] == "empty", r.text
    r = c.post(f"{BASE}/today/input", headers=james, params=TZ,
               json={"section": "pinned", "block": "pinned", "input": {"kind": "check", "item": root_post(t)}})
    assert r.status_code == 422 and r.json()["error"]["refused"]["reason"]

    # at most ten, the newest
    posts = [post(c, james, t["id"], f"n{n}")["id"] for n in range(12)]
    for i in posts:
        pin(c, james, i)
    rows = next(s for s in today(c, james)["sections"] if s["id"] == "pinned")["blocks"][0]
    assert [i["id"] for i in rows["items"]] == posts[::-1][:10]
