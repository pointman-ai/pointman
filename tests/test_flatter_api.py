"""The flatter board's API end to end (docs/dev/flatter-board.md, MB-823), through the typed routes the apps and agents
use: channels (made, listed, browsed, joined, left, renamed, archived), one DM per set of people, posts and their
threads, groups (each person's own), follows and read states."""

import pytest

from tests.test_board import env  # noqa: F401  (a fixture)

BASE = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json() if r.content else {}


def text(words: str) -> list[dict]:
    return [{"text": {"markdown": words}}]


def new_channel(c, who, name, **more) -> dict:
    return ok(c.post(f"{BASE}/channels", json={"name": name, **more}, headers=who), 201)["channel"]


def mine(c, who) -> dict[str, dict]:
    return {ch["id"]: ch for ch in ok(c.get(f"{BASE}/channels", headers=who)).get("channels", [])}


def post(c, who, words, *, channel=None, in_thread=None, **more) -> dict:
    where = {"channel": {"id": channel}} if channel else {"in_thread": {"id": in_thread}}
    return ok(c.post(f"{BASE}/posts", json={**where, "blocks": text(words), **more}, headers=who), 201)["post"]


def test_a_channel_is_made_with_its_first_post_and_its_maker_in_it(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Zebracorp acquisition", topic="the deal", blocks=text("Kicking this off"))
    assert ch["id"].startswith("ch_") and ch["kind"] == "KIND_CHANNEL" and ch["topic"] == "the deal"
    assert ch["joined"] is True and ch.get("postCount") == 1
    assert ch["id"] in mine(c, james) and ch["id"] not in mine(c, scene)
    # names repeat: a second channel with the same name is its own channel
    again = new_channel(c, james, "Zebracorp acquisition")
    assert again["id"] != ch["id"]
    got = ok(c.get(f"{BASE}/posts", params={"channel": ch["id"]}, headers=james))
    assert [p["blocks"][0]["text"]["markdown"] for p in got["posts"]] == ["Kicking this off"]


def test_browse_finds_channels_youre_not_in_and_joining_and_leaving_move_them(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Render farm", topic="GPUs")
    browsed = ok(c.post(f"{BASE}/channels:browse", json={"query": "render"}, headers=scene))
    assert ch["id"] in [b["id"] for b in browsed["channels"]]
    assert ok(c.post(f"{BASE}/channels/{ch['id']}:join", json={}, headers=scene))["channel"]["joined"] is True
    assert ch["id"] in mine(c, scene)
    browsed = ok(c.post(f"{BASE}/channels:browse", json={"query": "render"}, headers=scene))
    assert ch["id"] not in [b["id"] for b in browsed.get("channels", [])]
    members = ok(c.get(f"{BASE}/channels/{ch['id']}/members", headers=james))["members"]
    assert {m["member"]["id"] for m in members} == {_id(c, james), _id(c, scene)}
    assert all(m["joinedAt"] for m in members)
    ok(c.post(f"{BASE}/channels/{ch['id']}:leave", json={}, headers=scene))
    assert ch["id"] not in mine(c, scene)
    # posting puts you back in
    post(c, scene, "back again", channel=ch["id"])
    assert mine(c, scene)[ch["id"]]["joined"] is True


def _id(c, who) -> str:
    return ok(c.get("/v1/me", headers=who))["me"]["id"]


def test_one_dm_per_set_of_people(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    first = ok(c.post(f"{BASE}/dms:open", json={"members": [{"name": "scene"}]}, headers=james))["channel"]
    again = ok(c.post(f"{BASE}/dms:open", json={"members": [{"name": "james"}]}, headers=scene))["channel"]
    assert first["id"] == again["id"] and first["kind"] == "KIND_DM" and "name" not in first
    # a DM with no posts isn't listed; once it has one, it is, for both
    assert first["id"] not in mine(c, james)
    post(c, james, "psst", channel=first["id"])
    assert first["id"] in mine(c, james) and first["id"] in mine(c, scene)
    # and nobody else sees it
    r = c.get(f"{BASE}/channels/{first['id']}", headers=env["editor"])
    assert r.status_code == 404, r.text


def test_a_reply_goes_in_its_posts_thread_and_shows_in_the_channel_only_when_asked(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Planning")
    top = post(c, james, "What's next?", channel=ch["id"])
    reply = post(c, scene, "Ship it", in_thread=top["id"], reply_to={"id": top["id"]})
    assert reply["channel"]["id"] == ch["id"] and reply["inThread"]["id"] == top["id"]
    # a reply's own id names the thread it's in
    second = post(c, james, "Agreed", in_thread=reply["id"], also_in_channel=True)
    assert second["inThread"]["id"] == top["id"] and second["alsoInChannel"] is True
    thread = ok(c.get(f"{BASE}/threads/{top['id']}", headers=james))["thread"]
    assert thread["post"]["id"] == top["id"] and thread["replies"] == 2 and thread["following"] is True
    in_channel = [p["id"] for p in ok(c.get(f"{BASE}/posts", params={"channel": ch["id"]}, headers=james))["posts"]]
    assert in_channel == [top["id"], second["id"]]
    in_thread = [p["id"] for p in ok(c.get(f"{BASE}/posts", params={"in_thread": top["id"]}, headers=james))["posts"]]
    assert in_thread == [top["id"], reply["id"], second["id"]]
    # a reply answers a post in its own thread only
    r = c.post(f"{BASE}/posts", headers=scene, json={"channel": {"id": ch["id"]}, "blocks": text("no"),
                                                    "reply_to": {"id": reply["id"]}})
    assert r.status_code == 422, r.text


def test_renaming_and_archiving_a_channel(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Old name")
    got = ok(c.patch(f"{BASE}/channels/{ch['id']}", headers=james,
                     json={"name": "New name", "topic": "now with a topic", "update_mask": "name,topic"}))["channel"]
    assert got["name"] == "New name" and got["topic"] == "now with a topic"
    # only a person archives one
    r = c.post(f"{BASE}/channels/{ch['id']}:archive", json={}, headers=scene)
    assert r.status_code == 403, r.text
    got = ok(c.post(f"{BASE}/channels/{ch['id']}:archive", json={}, headers=james))["channel"]
    assert got["archivedAt"]
    # read-only until a person restores it: posting fails loudly (MB-638)
    r = c.post(f"{BASE}/posts", headers=james, json={"channel": {"id": ch["id"]}, "blocks": text("hello?")})
    assert r.status_code == 409 and "archived" in r.text
    assert ch["id"] in {x["id"] for x in ok(c.get(f"{BASE}/channels", params={"archived": "true"},
                                                   headers=james)).get("channels", [])}
    got = ok(c.post(f"{BASE}/channels/{ch['id']}:restore", json={}, headers=james))["channel"]
    assert not got.get("archivedAt")
    post(c, james, "hello again", channel=ch["id"])


@pytest.mark.both_cores
def test_groups_are_each_persons_own(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    a, b = new_channel(c, james, "Alpha"), new_channel(c, james, "Beta")
    eng = ok(c.post(f"{BASE}/groups", json={"name": "Eng"}, headers=james), 201)["group"]
    ok(c.post(f"{BASE}/channels/{a['id']}:move", json={"group": {"id": eng["id"]}}, headers=james))
    moved = ok(c.post(f"{BASE}/channels/{b['id']}:move", json={"group": {"id": eng["id"]}, "after": {"id": a["id"]}},
                      headers=james))["group"]
    assert [x["id"] for x in moved["channels"]] == [a["id"], b["id"]]
    assert mine(c, james)[a["id"]]["group"]["id"] == eng["id"]
    # first instead; folded; another group first
    ok(c.post(f"{BASE}/channels/{b['id']}:move", json={"group": {"id": eng["id"]}}, headers=james))
    ops = ok(c.post(f"{BASE}/groups", json={"name": "Ops"}, headers=james), 201)["group"]
    ok(c.patch(f"{BASE}/groups/{ops['id']}", json={"update_mask": "after"}, headers=james))
    ok(c.patch(f"{BASE}/groups/{eng['id']}", json={"folded": True, "update_mask": "folded"}, headers=james))
    groups = ok(c.get(f"{BASE}/groups", headers=james))["groups"]
    assert [g["name"] for g in groups] == ["Ops", "Eng"]
    assert [x["id"] for x in groups[1]["channels"]] == [b["id"], a["id"]] and groups[1]["folded"] is True
    # nobody else sees them, and an agent has none
    assert c.get(f"{BASE}/groups", headers=scene).status_code == 403
    # deleting a group leaves its channels ungrouped
    r = c.delete(f"{BASE}/groups/{eng['id']}", headers=james)
    assert r.status_code in (200, 204), r.text
    assert not mine(c, james)[a["id"]].get("group")


def test_follows_and_read_states(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Reads")
    top = post(c, james, "Started here", channel=ch["id"])
    reply = post(c, scene, "A reply", in_thread=top["id"])
    follows = ok(c.get(f"{BASE}/follows", headers=james))["follows"]
    mine_ = next(f for f in follows if f["post"]["id"] == top["id"])
    assert mine_["channel"]["id"] == ch["id"] and mine_["unread"] == 1
    ok(c.patch(f"{BASE}/threads/{top['id']}/readState", json={"through": {"id": reply["id"]}}, headers=james))
    follows = ok(c.get(f"{BASE}/follows", params={"unread": "true"}, headers=james)).get("follows", [])
    assert top["id"] not in [f["post"]["id"] for f in follows]
    ok(c.post(f"{BASE}/follows:complete", json={"post": {"id": top["id"]}}, headers=james))
    r = c.delete(f"{BASE}/follows/{top['id']}", headers=james)
    assert r.status_code in (200, 204), r.text
    assert top["id"] not in [f["post"]["id"] for f in ok(c.get(f"{BASE}/follows", headers=james)).get("follows", [])]
    # a channel's posts read through one: nothing unread before it
    post(c, scene, "In the channel", channel=ch["id"])
    assert mine(c, james)[ch["id"]]["unread"] == 1
    last = ok(c.get(f"{BASE}/posts", params={"channel": ch["id"]}, headers=james))["posts"][-1]
    ok(c.patch(f"{BASE}/channels/{ch['id']}/readState", json={"read_through": {"id": last["id"]}}, headers=james))
    assert mine(c, james)[ch["id"]].get("unread", 0) == 0
