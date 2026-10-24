"""Posts you pinned (docs/dev/pins.md, MB-624; James, thread 649 [19387]): yours alone, like a bookmark, one per
post you can see, with its side thread or not; listed newest first, a deleted post's pin kept, marked missing, and
one you can't see any more hidden; PostActivity.pinned, pinAdded and pinRemoved, and Pinned in Today."""

import time

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_replies import ok, start
from tests.test_typed_events import cursor as typed_cursor, since

BASE = "/v1/workspaces/ws_1"
TZ = {"tz": "Europe/London"}


def thread(c, headers, title, text, channel=None) -> dict:
    """CreateThread's thread, its id as a string (thr_N)."""
    t = start(c, headers, title, text, channel=channel)
    return {**t, "id": t["id"]["value"]}


def post(c, headers, thr, text) -> dict:
    """CreatePost's post, its id as a string (post_N)."""
    p = ok(c.post(f"{BASE}/posts", json={"thread": {"value": thr}, "blocks": [{"text": {"markdown": text}}]},
                  headers=headers), 201)["post"]
    return {**p, "id": p["id"]["value"]}


def pin(c, headers, post_id, **body):
    """PinPost: again, only `side` changes."""
    return c.post(f"{BASE}/posts/{post_id}:pin", json=body, headers=headers)


def unpin(c, headers, post_id):
    return c.post(f"{BASE}/posts/{post_id}:unpin", json={}, headers=headers)


def pins(c, headers, **params) -> dict:
    """ListPostPins: postPins, newest first, with what they link."""
    r = c.get(f"{BASE}/pins", headers=headers, params=params)
    assert r.status_code == 200, r.text
    return r.json()


def pinned_posts(c, headers, **params) -> list[str]:
    return [p["post"]["value"] for p in pins(c, headers, **params).get("postPins", [])]


def root_post(t) -> str:
    return "post_" + t["id"].removeprefix("thr_")


def thread_posts(c, headers, thr) -> dict:
    """ListPosts' activity beside each post, by post id."""
    r = c.get(f"{BASE}/posts", params={"thread": thr}, headers=headers)
    assert r.status_code == 200, r.text
    return {a["post"]["value"]: a for a in r.json()["activity"]}


def summary(body, kind, rid) -> dict | None:
    """The summary Linked has of `rid` (an id message), if any."""
    return next((x for x in body.get("linked", {}).get(kind, []) if x["id"] == rid), None)


def test_pin_repin_unpin(env):  # noqa: F811
    """A pin is yours: PinPost pins it (idempotent; again, only `side` changes), UnpinPost unpins it, 404 when it
    isn't."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = thread(c, james, "Relight", "Can you re-light the set?\n\nThe key is too warm, and the fill is far too low.")
    reply = post(c, scene, t["id"], "On it")

    got = ok(pin(c, james, root_post(t)))
    mine = got["pin"]
    assert mine["post"] == {"value": root_post(t)} and not mine.get("missing")
    assert summary(got, "posts", mine["post"])["thread"] == {"value": t["id"]}
    assert summary(got, "threads", mine["thread"])["title"] == "Relight"
    assert summary(got, "channels", mine["channel"])["name"] == "general"
    assert summary(got, "members", mine["author"])["handle"] == "james" and not mine.get("side")
    assert mine["excerpt"] == "Can you re-light the set? The key is too warm, and the fill is far too low."
    first_at = mine["pinnedAt"]

    # again, with its side thread: the same pin, side now, pinned when it was
    again = ok(pin(c, james, root_post(t), side=True))["pin"]
    assert again["side"] is True and again["pinnedAt"] == first_at
    assert pinned_posts(c, james) == [root_post(t)]
    assert not ok(pin(c, james, root_post(t), side=False))["pin"].get("side")

    # someone else's pins are their own
    assert pinned_posts(c, scene) == []
    assert pin(c, scene, reply["id"]).status_code == 200
    assert pinned_posts(c, scene) == [reply["id"]]
    assert pinned_posts(c, james) == [root_post(t)]

    assert ok(unpin(c, james, root_post(t))) == {}
    assert pinned_posts(c, james) == []
    r = unpin(c, james, root_post(t))
    assert r.status_code == 404 and r.json()["error"]["code"] == "not_found"
    assert unpin(c, james, reply["id"]).status_code == 404     # scene's, not his
    assert pinned_posts(c, scene) == [reply["id"]]
    assert pin(c, james, "post_99999").status_code == 404
    assert pin(c, james, "nonsense").status_code == 422        # not a post's id


def events(c, headers, after) -> list[dict]:
    return since(c, headers, after).get("events", [])


def cursor(c, headers) -> dict:
    return typed_cursor(c, headers)


def test_only_a_post_you_can_see_and_hidden_once_you_cant(env):  # noqa: F811
    """No pin, and no excerpt, for a post you can't see (a DM you're not in, another workspace's); one you pinned
    is left out once you lose access, kept, and back when you see it again."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    dm = ok(c.post(f"{BASE}/dms:open", json={"members": [{"handle": "@scene"}]}, headers=james))["channel"]
    secret = thread(c, james, "Just us", "The launch date is the 30th", channel=dm["id"]["value"])
    r = pin(c, editor, root_post(secret))
    assert r.status_code == 404 and "30th" not in r.text
    assert pinned_posts(c, editor) == []

    assert pin(c, scene, root_post(secret)).status_code == 200
    got = pins(c, scene)
    seen = got["postPins"]
    assert [p["excerpt"] for p in seen] == ["The launch date is the 30th"]
    assert summary(got, "channels", seen[0]["channel"])["kind"] == "KIND_DM"
    conn = db.connect(env["data"] / "board.db")
    scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    dm_id = int(dm["id"]["value"].removeprefix("ch_"))
    conn.execute("DELETE FROM channel_members WHERE channel_id = ? AND member_id = ?", (dm_id, scene_id))
    out = c.get(f"{BASE}/pins", headers=scene)
    assert out.json().get("postPins", []) == [] and "30th" not in out.text
    assert conn.execute("SELECT COUNT(*) FROM post_pins WHERE member_id = ?", (scene_id,)).fetchone()[0] == 1
    assert pin(c, scene, root_post(secret)).status_code == 404       # not again, either
    conn.execute("INSERT INTO channel_members (channel_id, member_id, joined_at) VALUES (?, ?, ?)",
                 (dm_id, scene_id, time.time()))
    conn.close()
    assert pinned_posts(c, scene) == [root_post(secret)]
    # another workspace's address for it is no address
    assert c.post(f"/v1/workspaces/ws_2/posts/{root_post(secret)}:pin", json={}, headers=scene).status_code in (
        403, 404)


def test_newest_pin_first_a_page_at_a_time(env):  # noqa: F811
    """Newest pin first, whenever the posts were written; a repin keeps its place; `next` pages on."""
    c, james = env["client"], env["james"]
    t = thread(c, james, "Order", "first post")
    ids = [root_post(t)] + [post(c, james, t["id"], f"post {n}")["id"] for n in range(1, 5)]
    for i in (ids[2], ids[0], ids[4], ids[1], ids[3]):
        assert pin(c, james, i).status_code == 200
    assert pin(c, james, ids[2], side=True).status_code == 200            # a repin doesn't move it
    newest = [ids[3], ids[1], ids[4], ids[0], ids[2]]
    assert pinned_posts(c, james) == newest
    first = pins(c, james, limit=2)
    assert [p["post"]["value"] for p in first["postPins"]] == newest[:2] and first["page"]["next"]
    second = pins(c, james, limit=2, after=first["page"]["next"])
    third = pins(c, james, limit=2, after=second["page"]["next"])
    assert [p["post"]["value"] for p in second["postPins"] + third["postPins"]] == newest[2:]
    assert "next" not in third.get("page", {})
    assert c.get(f"{BASE}/pins", headers=james, params={"after": "evt_3"}).status_code == 404


def test_post_out_says_whether_you_pinned_it(env):  # noqa: F811
    """PostActivity.pinned is the reader's own: post, side (with its side thread), or none."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = thread(c, james, "Tint", "pin me")
    other = post(c, scene, t["id"], "and me, with my side thread")
    plain = post(c, scene, t["id"], "not me")
    pin(c, james, root_post(t))
    pin(c, james, other["id"], side=True)
    mine = thread_posts(c, james, t["id"])
    assert tuple(mine[p].get("pinned") for p in (root_post(t), other["id"], plain["id"])) == (
        "PINNED_POST", "PINNED_SIDE", None)
    assert all("pinned" not in a for a in thread_posts(c, scene, t["id"]).values())      # james's, not scene's


def test_events_to_the_pinner_alone(env):  # noqa: F811
    """pinAdded (with the pin) and pinRemoved reach the pinner's other apps, and nobody else's."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = thread(c, james, "Events", "watch this")
    start, theirs = cursor(c, james), cursor(c, scene)
    pin(c, james, root_post(t))
    pin(c, james, root_post(t), side=True)
    pin(c, james, root_post(t), side=True)                    # no change: no event
    unpin(c, james, root_post(t))

    def pin_events(who, after) -> list[tuple[str, dict, dict]]:
        return [(k, e[k], e["thread"]) for e in events(c, who, after) for k in ("pinAdded", "pinRemoved") if k in e]

    got = pin_events(james, start)
    assert [(k, e["post"]["value"], thr["value"]) for k, e, thr in got] == [
        ("pinAdded", root_post(t), t["id"]), ("pinAdded", root_post(t), t["id"]),
        ("pinRemoved", root_post(t), t["id"])]
    # each pinAdded carries the pin as it is when read: unpinned since, so none
    assert [e.get("pin") for _, e, _ in got] == [None, None, None]
    pin(c, james, root_post(t), side=True)
    now = [e for k, e, _ in pin_events(james, start) if k == "pinAdded"][-1]
    assert now["pin"]["side"] is True and now["pin"]["excerpt"] == "watch this"
    assert not pin_events(scene, theirs)


def test_a_deleted_post_stays_pinned_as_missing(env):  # noqa: F811
    """Never dropped silently: a post deleted since is still listed, missing, its excerpt empty."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = thread(c, james, "Gone", "keep this")
    doomed = post(c, scene, t["id"], "this goes away")
    pin(c, james, doomed["id"])
    assert ok(c.delete(f"{BASE}/posts/{doomed['id']}", headers=james)) == {}    # (DeletePost: a person's call)
    body = pins(c, james)
    (got,) = body["postPins"]
    assert got["missing"] is True and got.get("excerpt", "") == "" and not summary(body, "posts", got["post"])
    assert summary(body, "threads", got["thread"])["title"] == "Gone"
    assert summary(body, "members", got["author"])["handle"] == "scene"
    assert pin(c, james, doomed["id"]).status_code == 404               # can't pin it again
    assert ok(unpin(c, james, doomed["id"])) == {}                      # but can unpin it
    assert pinned_posts(c, james) == []

    # a deleted channel's pins read the same way: missing, never its text
    look = ok(c.post(f"{BASE}/channels", json={"name": "lookdev"}, headers=james), 201)["channel"]["id"]["value"]
    shot = thread(c, james, "Shot 12", "too blue", channel=look)
    pin(c, james, root_post(shot))
    assert ok(c.delete(f"{BASE}/channels/{look}", headers=james)) == {}
    out = c.get(f"{BASE}/pins", headers=james)
    (got,) = out.json()["postPins"]
    assert got["missing"] is True
    assert not any(summary(out.json(), k + "s", got[k]) for k in ("post", "thread", "channel"))   # none of it linked
    assert "too blue" not in out.text and "Shot 12" not in out.text


def today(c, headers, **params) -> dict:
    """GetToday's answer: today, and what you could add when asked."""
    r = c.get(f"{BASE}/today", headers=headers, params={**TZ, **params})
    assert r.status_code == 200, r.text
    return r.json()


def section(c, headers, sid) -> dict:
    return next(s for s in today(c, headers)["today"]["sections"] if s["id"] == sid)


def today_input(c, headers, **event):
    """InputTodaySection on Pinned."""
    return c.post(f"{BASE}/today/sections/pinned:input", headers=headers,
                  json={**TZ, "block": "pinned", "input": event})


def today_updated(c, headers, after) -> bool:
    return any("pinned" in e["todayUpdated"].get("sections", []) for e in events(c, headers, after)
               if "todayUpdated" in e)


def test_pinned_in_today(env):  # noqa: F811
    """A core section, offered in `available` and shown once added: the newest ten, each opening its post or side
    thread; a swipe or delete unpins; All pinned opens the panel; today.updated names it."""
    c, james, scene = env["client"], env["james"], env["scene"]
    out = today(c, james, available="true")
    assert "pinned" not in [s["id"] for s in out["today"]["sections"]]          # not by default
    assert {"id": "pinned", "title": "Pinned"} in out["available"]               # (core's: no extension)
    ok(c.patch("/v1/me/config", headers=james,
               json={"version": 0, "values": {"app.today.sections": ["todos", "pinned"]}}))
    (empty,) = section(c, james, "pinned")["blocks"]
    assert "empty" in empty

    t = thread(c, james, "Today", "the root")
    side = post(c, scene, t["id"], "a long one " + "x" * 300)
    start = cursor(c, james)
    pin(c, james, root_post(t))
    pin(c, james, side["id"], side=True)
    assert today_updated(c, james, start)
    got = today(c, james)
    pinned = next(s for s in got["today"]["sections"] if s["id"] == "pinned")
    assert pinned["title"] == "Pinned"
    rows, more = pinned["blocks"]
    items = rows["list"]["items"]
    assert [i["id"] for i in items] == [side["id"], root_post(t)]
    first = items[0]
    assert first["title"].startswith("a long one x") and len(first["title"]) <= 200
    assert first["subtitle"] == "Today · #general" and summary(got, "members", first["who"])["handle"] == "scene"
    assert first["link"] == f"pointman://thread/{t['id'][4:]}?post={side['id'][5:]}&side=1"
    assert items[1]["link"] == f"pointman://thread/{t['id'][4:]}?post={root_post(t)[5:]}"
    assert first["swipe"] == [{"id": "unpin", "title": "Unpin", "tone": "TONE_BAD"}]
    assert more == {"name": "pinned.all", "text": {"markdown": "[All pinned](pointman://pinned)"}}

    # an edit to a pinned post moves it too
    start = cursor(c, james)
    ok(c.patch(f"{BASE}/posts/{side['id']}", headers=scene, json={"blocks": [{"text": {"markdown": "shorter"}}]}))
    assert today_updated(c, james, start)

    # swipe and delete unpin; one that's gone already is gone, as asked
    r = today_input(c, james, swipe={"item": side["id"], "action": "unpin"})
    assert r.status_code == 200, r.text
    assert [i["id"] for i in r.json()["todaySection"]["blocks"][0]["list"]["items"]] == [root_post(t)]
    for _ in range(2):
        r = today_input(c, james, delete={"item": root_post(t)})
        assert r.status_code == 200 and "empty" in r.json()["todaySection"]["blocks"][0], r.text
    r = today_input(c, james, check={"item": root_post(t)})
    assert r.status_code == 422 and r.json()["error"]["refused"]["reason"]

    # at most ten, the newest
    posts = [post(c, james, t["id"], f"n{n}")["id"] for n in range(12)]
    for i in posts:
        pin(c, james, i)
    rows = section(c, james, "pinned")["blocks"][0]
    assert [i["id"] for i in rows["list"]["items"]] == posts[::-1][:10]
