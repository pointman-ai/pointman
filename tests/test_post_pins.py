"""Posts you pinned (docs/dev/pins.md, MB-624; James, thread 649 [19387]): yours alone, like a bookmark, one per
post you can see, with its thread or not; listed newest first, a deleted post's pin kept, marked missing, and one
you can't see any more hidden; PostActivity.pinned, pinAdded and pinRemoved, and Pinned in Today."""

import time

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_replies import first, ok, say, start
from tests.test_typed_events import cursor as typed_cursor, since

BASE = "/v1/workspaces/ws_1"
TZ = {"tz": "Europe/London"}


def post(c, headers, ch, text) -> dict:
    """CreatePost's post in channel `ch`, its id as a string (post_N)."""
    return say(c, headers, ch, text)


def pin(c, headers, post_id, **body):
    """PinPost: again, only `with_thread` changes."""
    return c.post(f"{BASE}/posts/{post_id}:pin", json=body, headers=headers)


def unpin(c, headers, post_id):
    return c.post(f"{BASE}/posts/{post_id}:unpin", json={}, headers=headers)


def pins(c, headers, **params) -> dict:
    """ListPostPins: postPins, newest first, with what they link."""
    r = c.get(f"{BASE}/pins", headers=headers, params=params)
    assert r.status_code == 200, r.text
    return r.json()


def pinned_posts(c, headers, **params) -> list[str]:
    return [p["post"]["id"] for p in pins(c, headers, **params).get("postPins", [])]


def channel_posts(c, headers, ch) -> dict:
    """ListPosts' activity beside each post in a channel, by post id."""
    r = c.get(f"{BASE}/posts", params={"channel": ch}, headers=headers)
    assert r.status_code == 200, r.text
    return {a["post"]["id"]: a for a in r.json()["activity"]}


def summary(body, kind, rid) -> dict | None:
    """The summary Linked has of `rid` (a Ref, or its id), if any."""
    rid = rid["id"] if isinstance(rid, dict) else rid
    return next((x for x in body.get("linked", {}).get(kind, []) if x["id"] == rid), None)


def test_pin_repin_unpin(env):  # noqa: F811
    """A pin is yours: PinPost pins it (idempotent; again, only `with_thread` changes), UnpinPost unpins it, 404 when
    it isn't."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james, "Relight", "Can you re-light the set?\n\nThe key is too warm, and the fill is far too low.")
    reply = post(c, scene, t["id"], "On it")

    got = ok(pin(c, james, first(t)))
    mine = got["pin"]
    assert mine["post"] == {"id": first(t)} and not mine.get("missing")
    assert summary(got, "posts", mine["post"])["channel"] == {"id": t["id"]} and mine["channel"] == {"id": t["id"]}
    assert summary(got, "channels", mine["channel"])["name"] == "Relight"
    assert summary(got, "members", mine["author"])["handle"] == "james" and not mine.get("withThread")
    assert "inThread" not in mine
    assert mine["excerpt"] == "Can you re-light the set? The key is too warm, and the fill is far too low."
    first_at = mine["pinnedAt"]

    # again, with its thread: the same pin, with_thread now, pinned when it was
    again = ok(pin(c, james, first(t), with_thread=True))["pin"]
    assert again["withThread"] is True and again["pinnedAt"] == first_at
    assert pinned_posts(c, james) == [first(t)]
    assert not ok(pin(c, james, first(t), with_thread=False))["pin"].get("withThread")

    # someone else's pins are their own
    assert pinned_posts(c, scene) == []
    assert pin(c, scene, reply["id"]).status_code == 200
    assert pinned_posts(c, scene) == [reply["id"]]
    in_thread = say(c, scene, t["id"], "a reply in its thread", in_thread=reply["id"])
    assert ok(pin(c, scene, in_thread["id"]))["pin"]["inThread"] == {"id": reply["id"]}   # a reply's: its thread
    assert ok(unpin(c, scene, in_thread["id"])) == {}
    assert pinned_posts(c, james) == [first(t)]

    assert ok(unpin(c, james, first(t))) == {}
    assert pinned_posts(c, james) == []
    r = unpin(c, james, first(t))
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
    dm = ok(c.post(f"{BASE}/dms:open", json={"members": [{"name": "scene"}]}, headers=james))["channel"]
    secret = say(c, james, dm["id"], "The launch date is the 30th")
    r = pin(c, editor, secret["id"])
    assert r.status_code == 404 and "30th" not in r.text
    assert pinned_posts(c, editor) == []

    assert pin(c, scene, secret["id"]).status_code == 200
    got = pins(c, scene)
    seen = got["postPins"]
    assert [p["excerpt"] for p in seen] == ["The launch date is the 30th"]
    assert summary(got, "channels", seen[0]["channel"])["kind"] == "KIND_DM"
    conn = db.connect(env["data"] / "board.db")
    scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    dm_id = int(dm["id"].removeprefix("ch_"))
    conn.execute("DELETE FROM channel_members WHERE channel_id = ? AND member_id = ?", (dm_id, scene_id))
    out = c.get(f"{BASE}/pins", headers=scene)
    assert out.json().get("postPins", []) == [] and "30th" not in out.text
    assert conn.execute("SELECT COUNT(*) FROM post_pins WHERE member_id = ?", (scene_id,)).fetchone()[0] == 1
    assert pin(c, scene, secret["id"]).status_code == 404       # not again, either
    conn.execute("INSERT INTO channel_members (channel_id, member_id, joined_at) VALUES (?, ?, ?)",
                 (dm_id, scene_id, time.time()))
    conn.close()
    assert pinned_posts(c, scene) == [secret["id"]]
    # another workspace's address for it is no address
    assert c.post(f"/v1/workspaces/ws_2/posts/{secret["id"]}:pin", json={}, headers=scene).status_code in (
        403, 404)


def test_newest_pin_first_a_page_at_a_time(env):  # noqa: F811
    """Newest pin first, whenever the posts were written; a repin keeps its place; `next` pages on."""
    c, james = env["client"], env["james"]
    t = start(c, james, "Order", "first post")
    ids = [first(t)] + [post(c, james, t["id"], f"post {n}")["id"] for n in range(1, 5)]
    for i in (ids[2], ids[0], ids[4], ids[1], ids[3]):
        assert pin(c, james, i).status_code == 200
    assert pin(c, james, ids[2], with_thread=True).status_code == 200     # a repin doesn't move it
    newest = [ids[3], ids[1], ids[4], ids[0], ids[2]]
    assert pinned_posts(c, james) == newest
    page = pins(c, james, limit=2)
    assert [p["post"]["id"] for p in page["postPins"]] == newest[:2] and page["page"]["next"]
    second = pins(c, james, limit=2, after=page["page"]["next"])
    third = pins(c, james, limit=2, after=second["page"]["next"])
    assert [p["post"]["id"] for p in second["postPins"] + third["postPins"]] == newest[2:]
    assert "next" not in third.get("page", {})
    assert c.get(f"{BASE}/pins", headers=james, params={"after": "evt_3"}).status_code == 404


def test_post_out_says_whether_you_pinned_it(env):  # noqa: F811
    """PostActivity.pinned is the reader's own: post, thread (with its thread), or none."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james, "Tint", "pin me")
    other = post(c, scene, t["id"], "and me, with my thread")
    plain = post(c, scene, t["id"], "not me")
    pin(c, james, first(t))
    pin(c, james, other["id"], with_thread=True)
    mine = channel_posts(c, james, t["id"])
    assert tuple(mine[p].get("pinned") for p in (first(t), other["id"], plain["id"])) == (
        "PINNED_POST", "PINNED_THREAD", None)
    assert all("pinned" not in a for a in channel_posts(c, scene, t["id"]).values())      # james's, not scene's


def test_events_to_the_pinner_alone(env):  # noqa: F811
    """pinAdded (with the pin) and pinRemoved reach the pinner's other apps, and nobody else's."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james, "Events", "watch this")
    begin, theirs = cursor(c, james), cursor(c, scene)
    pin(c, james, first(t))
    pin(c, james, first(t), with_thread=True)
    pin(c, james, first(t), with_thread=True)             # no change: no event
    unpin(c, james, first(t))

    def pin_events(who, after) -> list[tuple[str, dict, str | None]]:
        return [(k, e[k], e.get("channel", {}).get("id")) for e in events(c, who, after)
                for k in ("pinAdded", "pinRemoved") if k in e]

    got = pin_events(james, begin)
    # pinAdded in the post's channel, so it reaches only one who can see it; pinRemoved in none, so it always does
    assert [(k, e["post"]["id"], ch) for k, e, ch in got] == [
        ("pinAdded", first(t), t["id"]), ("pinAdded", first(t), t["id"]), ("pinRemoved", first(t), None)]
    # each pinAdded carries the pin as it is when read: unpinned since, so none
    assert [e.get("pin") for _, e, _ in got] == [None, None, None]
    pin(c, james, first(t), with_thread=True)
    now = [e for k, e, _ in pin_events(james, begin) if k == "pinAdded"][-1]
    assert now["pin"]["withThread"] is True and now["pin"]["excerpt"] == "watch this"
    assert not pin_events(scene, theirs)


def test_a_deleted_post_stays_pinned_as_missing(env):  # noqa: F811
    """Never dropped silently: a post deleted since is still listed, missing, its excerpt empty."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = start(c, james, "Gone", "keep this")
    doomed = post(c, scene, t["id"], "this goes away")
    pin(c, james, doomed["id"])
    assert ok(c.delete(f"{BASE}/posts/{doomed['id']}", headers=james)) == {}    # (DeletePost: a person's call)
    body = pins(c, james)
    (got,) = body["postPins"]
    assert got["missing"] is True and got.get("excerpt", "") == "" and not summary(body, "posts", got["post"])
    assert summary(body, "channels", got["channel"])["name"] == "Gone"
    assert summary(body, "members", got["author"])["handle"] == "scene"
    assert pin(c, james, doomed["id"]).status_code == 404               # can't pin it again
    assert ok(unpin(c, james, doomed["id"])) == {}                      # but can unpin it
    assert pinned_posts(c, james) == []

    # an archived channel's pins stay as they were: it's read-only, not gone (channels aren't deleted)
    shot = start(c, james, "Shot 12", "too blue")
    pin(c, james, first(shot))
    ok(c.post(f"{BASE}/channels/{shot['id']}:archive", json={}, headers=james))
    (got,) = pins(c, james)["postPins"]
    assert got["post"] == {"id": first(shot)} and not got.get("missing") and got["excerpt"] == "too blue"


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
    """A core section, offered in `available` and shown once added: the newest ten, each opening its post or, pinned
    with its thread, that thread; a swipe or delete unpins; All pinned opens the panel; today.updated names it."""
    c, james, scene = env["client"], env["james"], env["scene"]
    out = today(c, james, available="true")
    assert "pinned" not in [s["id"] for s in out["today"]["sections"]]          # not by default
    assert {"id": "pinned", "title": "Pinned"} in out["available"]               # (core's: no extension)
    ok(c.patch("/v1/me/config", headers=james,
               json={"version": 0, "values": {"app.today.sections": ["todos", "pinned"]}}))
    (empty,) = section(c, james, "pinned")["blocks"]
    assert "empty" in empty

    t = start(c, james, "Today", "the first post")
    long = post(c, scene, t["id"], "a long one " + "x" * 300)
    begin = cursor(c, james)
    pin(c, james, first(t))
    pin(c, james, long["id"], with_thread=True)
    assert today_updated(c, james, begin)
    got = today(c, james)
    pinned = next(s for s in got["today"]["sections"] if s["id"] == "pinned")
    assert pinned["title"] == "Pinned"
    rows, more = pinned["blocks"]
    items = rows["list"]["items"]
    assert [i["id"] for i in items] == [long["id"], first(t)]
    top = items[0]
    assert top["title"].startswith("a long one x") and len(top["title"]) <= 200
    assert top["subtitle"] == "Today" and summary(got, "members", top["who"])["handle"] == "scene"   # its channel
    n = long["id"][5:]
    assert top["link"] == f"pointman://channel/{t['id'][3:]}?thread={n}&post={n}"     # with its thread open
    assert items[1]["link"] == f"pointman://channel/{t['id'][3:]}?post={first(t)[5:]}"
    assert top["swipe"] == [{"id": "unpin", "title": "Unpin", "tone": "TONE_BAD"}]
    assert more == {"name": "pinned.all", "text": {"markdown": "[All pinned](pointman://pinned)"}}

    # an edit to a pinned post moves it too
    begin = cursor(c, james)
    ok(c.patch(f"{BASE}/posts/{long['id']}", headers=scene, json={"blocks": [{"text": {"markdown": "shorter"}}]}))
    assert today_updated(c, james, begin)

    # swipe and delete unpin; one that's gone already is gone, as asked
    r = today_input(c, james, swipe={"item": long["id"], "action": "unpin"})
    assert r.status_code == 200, r.text
    assert [i["id"] for i in r.json()["todaySection"]["blocks"][0]["list"]["items"]] == [first(t)]
    for _ in range(2):
        r = today_input(c, james, delete={"item": first(t)})
        assert r.status_code == 200 and "empty" in r.json()["todaySection"]["blocks"][0], r.text
    r = today_input(c, james, check={"item": first(t)})
    assert r.status_code == 422 and r.json()["error"]["refused"]["reason"]

    # at most ten, the newest
    posts = [post(c, james, t["id"], f"n{n}")["id"] for n in range(12)]
    for i in posts:
        pin(c, james, i)
    rows = section(c, james, "pinned")["blocks"][0]
    assert [i["id"] for i in rows["list"]["items"]] == posts[::-1][:10]
