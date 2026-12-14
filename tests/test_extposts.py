"""EXT-151 (James, thread 49759 [54148]): an extension whose manifest says `[permissions] read = true` reads the board's
posts through its node, as its robot member sees them: posts that link a page, a search, and a channel's posts or a thread's. Never a
DM it isn't in; never for a node that doesn't run it, nor for a version without `read`; never anyone but a node."""

import pytest
from fastapi.testclient import TestClient

from messageboard.server.app import create_app
from tests.conftest import put_in_catalogue
from tests.test_needs import bind
from tests.test_server import make_token
from tests.test_stream import connect, replies
from tests.test_typed_conversations import NEXT, first_post, new_channel, new_post, ok

EXT = "pager"
PAGE = "https://spacesheep.dev/space/971ae1ce"
PROFILE = "https://spacesheep.dev/@james/loft"


def manifest(version: str, read: bool) -> str:
    return (f'[extension]\nid = "{EXT}"\nname = "Pager"\nversion = "{version}"\npublisher = "aurelio"\n'
            'summary = "Pages, and the posts that link them."\nplatforms = ["macos-arm64", "linux-x86_64"]\n\n'
            '[run]\ncommand = ["python", "-m", "pager"]\nruntime = "python3.12"\n'
            + ("\n[permissions]\nread = true\n" if read else ""))


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_AGENT_REST", "1")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as client:
        yield {"client": client, "data": tmp_path, "mac": make_token(tmp_path, "mac", "daemon", "agent"),
               "james": make_token(tmp_path, "james", "member", "human"),
               "scene": make_token(tmp_path, "scene", "member", "agent")}


def running(env, version: str, ext: str = EXT, machine: str = "studio") -> None:
    """The node on `machine` says `ext` is running there at `version` (its heartbeat); its token speaks for it."""
    bind(env, machine)
    hb = {"hostname": machine, "extensions": [{"id": ext, "version": version, "state": "running"}]}
    assert env["client"].post("/api/agent/heartbeat", json={"info": hb}, headers=env["mac"]).status_code == 200


def read(env, path: str, who: str = "mac", **query):
    return env["client"].get(f"/v1/node/ext/{path}", params={"extension": EXT, **query}, headers=env[who])


def number(ref: str) -> int:
    return int(ref.split("_")[1])


def board(env) -> dict:
    """A channel with posts that link the page (as a chip, in words with a ?query, with a trailing / in a thread) and
    one that only nearly does, and a DM between scene and james that links it too."""
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = new_channel(c, james, "Pages", "The loft page")["id"]
    chip = new_post(c, james, ch, "A comment on your page", links=[f"{PAGE}?comment=49a23c7f"])
    words = new_post(c, scene, ch, f"Made it bigger: {PAGE}?v=2#top.")
    near = new_post(c, scene, ch, f"Another page: {PAGE}2 and {PAGE}/x")
    reply = new_post(c, james, chip["id"], "The diagram, again", links=[f"{PAGE}/"])
    profile = new_post(c, james, ch, f"And the profile <{PROFILE}>")
    dm = ok(c.post(f"{NEXT}/dms:open", headers=scene, json={"members": [{"name": "james"}]}))["channel"]
    new_post(c, scene, dm["id"], f"The diagram, privately: {PAGE}")
    return {"ch": ch, "chip": chip, "words": words, "near": near, "reply": reply, "profile": profile, "dm": dm["id"]}


def test_posts_that_link_a_page_oldest_first_matched_bare_and_never_in_a_dm(env):
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": manifest("0.2.0", read=True)})
    running(env, "0.2.0")
    b = board(env)
    got = ok(read(env, "posts", link=PAGE))["posts"]
    assert [p["id"] for p in got] == [b["chip"]["id"], b["words"]["id"], b["reply"]["id"]], got
    first = got[0]
    assert first == {"id": b["chip"]["id"], "channel_id": number(b["ch"]), "in_thread": None,
                     "author": {"id": b["chip"]["author"]["id"], "handle": "james"}, "created_at": first["created_at"],
                     "text": "A comment on your page", "links": [f"{PAGE}?comment=49a23c7f"]}
    assert first["created_at"].endswith("Z") and got[2]["in_thread"] == b["chip"]["id"]
    # any of several (its trailing / and #fragment dropped too), at most `limit`
    two = ok(read(env, "posts", link=[f"{PROFILE}/#x", PAGE], limit=2))["posts"]
    assert [p["id"] for p in two] == [b["chip"]["id"], b["words"]["id"]]
    assert [p["id"] for p in ok(read(env, "posts", link=PROFILE))["posts"]] == [b["profile"]["id"]]
    assert ok(read(env, "posts", link="https://spacesheep.dev/space/nothing"))["posts"] == []
    # what isn't a link, or too many
    for bad in ({"link": "http://spacesheep.dev/space/971ae1ce"}, {"link": "https://"}, {},
                {"link": [f"{PAGE}{n}" for n in range(11)]}):
        assert read(env, "posts", **bad).status_code == 400, bad
    assert read(env, "posts", link=PAGE, limit=51).status_code == 422


def test_a_search_as_search_posts_has_it_finds_only_what_the_robot_sees(env):
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": manifest("0.2.0", read=True)})
    running(env, "0.2.0")
    b = board(env)
    found = [p["id"] for p in ok(read(env, "posts/search", q="diagram"))["posts"]]
    assert found == [b["reply"]["id"]], found                                        # not the DM's
    assert [p["id"] for p in ok(read(env, "posts/search", q="from:@scene bigger"))["posts"]] == [b["words"]["id"]]
    assert read(env, "posts/search", q="diagram before:yesterday").status_code == 400
    assert read(env, "posts/search", q="").status_code == 422
    assert read(env, "posts/search", q="diagram", limit=51).status_code == 422


def test_a_channels_posts_its_threads_and_pages_and_a_dm_it_isnt_in_is_no_channel(env):
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": manifest("0.2.0", read=True)})
    running(env, "0.2.0")
    b = board(env)
    first = first_post(env["client"], env["james"], b["ch"])
    main = [b["chip"]["id"], b["words"]["id"], b["near"]["id"], b["profile"]["id"]]
    got = ok(read(env, f"channels/{number(b['ch'])}/posts"))
    assert [p["id"] for p in got["posts"]] == [first, *main] and got["next"] is None
    assert got["posts"][0]["text"] == "The loft page" and got["posts"][0]["channel_id"] == number(b["ch"])
    newest = ok(read(env, f"channels/{b['ch']}/posts", order="newest", limit=2))       # ch_N works too
    assert [p["id"] for p in newest["posts"]] == [b["profile"]["id"], b["near"]["id"]]
    assert newest["next"] == b["near"]["id"]
    older = ok(read(env, f"channels/{b['ch']}/posts", order="newest", after=newest["next"], limit=2))
    assert [p["id"] for p in older["posts"]] == [b["words"]["id"], b["chip"]["id"]] and older["next"]
    after = ok(read(env, f"channels/{b['ch']}/posts", after=b["words"]["id"]))
    assert [p["id"] for p in after["posts"]] == [b["near"]["id"], b["profile"]["id"]]
    for post in (b["chip"]["id"], b["reply"]["id"]):                 # a reply's own id means the thread it's in
        got = ok(read(env, f"channels/{b['ch']}/posts", in_thread=post))["posts"]
        assert [p["id"] for p in got] == [b["chip"]["id"], b["reply"]["id"]] and got[1]["links"] == [f"{PAGE}/"]
    assert read(env, f"channels/{b['ch']}/posts", in_thread="post_999999").status_code == 422
    assert read(env, f"channels/{b['ch']}/posts", limit=201).status_code == 422
    # the DM the robot isn't in reads as no channel at all, as one that isn't there
    for missing in (b["dm"], str(number(b["dm"])), "999999", "post_1", "x"):
        r = read(env, f"channels/{missing}/posts")
        assert r.status_code == 404 and r.json()["error"]["message"] == "no such channel", (missing, r.text)


def test_only_a_node_running_a_version_that_may_read(env):
    db = env["data"] / "board.db"
    put_in_catalogue(db, {"extension.toml": manifest("0.1.0", read=False)})
    put_in_catalogue(db, {"extension.toml": manifest("0.2.0", read=True)})
    b = board(env)

    def refused(r, says: str) -> None:
        assert r.status_code == 403 and says in r.json()["error"]["message"], r.text

    paths = (("posts", {"link": PAGE}), ("posts/search", {"q": "diagram"}), (f"channels/{b['ch']}/posts", {}))
    for path, query in paths:
        refused(read(env, path, **query), f"isn't running {EXT}")                  # the node doesn't run it yet
    running(env, "0.1.0")                                                            # a version without read
    for path, query in paths:
        refused(read(env, path, **query), f"{EXT} may not read posts: its permissions have no read = true")
    running(env, "0.3.0")                                                            # one the catalogue hasn't got
    refused(read(env, "posts", link=PAGE), "may not read posts")
    running(env, "0.2.0")
    for path, query in paths:
        assert read(env, path, **query).status_code == 200, path
        refused(read(env, path, "scene", **query), "with its node's token")         # an agent
        refused(read(env, path, "james", **query), "with its node's token")         # a person
    refused(env["client"].get("/v1/node/ext/posts", params={"extension": "obs", "link": PAGE}, headers=env["mac"]),
            "isn't running obs")                                                    # another extension, not here
    assert env["client"].get("/v1/node/ext/posts", params={"link": PAGE}, headers=env["mac"]).status_code == 400


def test_a_list_of_links_reaches_the_route_whole_through_the_nodes_stream(env):
    """The Spacesheep extension sends `link` as a list in core.call's `query` (patchbay, 49759 [54302]): the node
    passes the Struct on over its stream, and core's route gets every link, and `limit` as a number."""
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": manifest("0.2.0", read=True)})
    running(env, "0.2.0")
    b = board(env)
    with connect(env["client"], env["mac"]) as (ws, _):
        ws.send_json({"t": "call", "id": 1, "method": "GET", "path": "/v1/node/ext/posts",
                      "query": {"link": [PAGE, PROFILE], "limit": 10, "extension": EXT}})
        ws.send_json({"t": "call", "id": 2, "method": "GET", "path": "/v1/node/ext/posts",
                      "query": {"link": [PROFILE], "limit": 1, "extension": EXT}})
        got = replies(ws, 2)
    assert got[1]["status"] == 200, got[1]
    assert [p["id"] for p in got[1]["body"]["posts"]] == [b["chip"]["id"], b["words"]["id"], b["reply"]["id"],
                                                          b["profile"]["id"]]
    assert [p["id"] for p in got[2]["body"]["posts"]] == [b["profile"]["id"]]


def test_one_member_with_who_spawned_and_despawned_it_never_a_list(env):
    """EXT-214: `members/{handle}` gives one member, its kind, and who spawned and despawned it (a despawn records its
    actor as despawned_by), so the Spacesheep extension knows whom to pass a finished agent's page
    comment to. Only with `read`; no list, and a handle that isn't the workspace's member is a 404."""
    from messageboard.server import db, spawning
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": manifest("0.1.0", read=False)})
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": manifest("0.2.0", read=True)})
    running(env, "0.1.0")
    assert read(env, "members/james").status_code == 403
    running(env, "0.2.0")
    make_token(env["data"], "helper", "member", "agent")
    ch = number(new_channel(env["client"], env["james"], "Helpers", "More hands")["id"])
    conn = db.connect(env["data"] / "board.db")
    try:
        with db.transaction(conn):
            ids = {r["handle"]: r["id"] for r in conn.execute("SELECT id, handle FROM members")}
            conn.execute("UPDATE members SET spawned_by = ? WHERE handle = 'helper'", (ids["scene"],))
        assert ok(read(env, "members/helper")) == {"handle": "helper", "kind": "agent", "despawned_at": None,
                                                    "spawned_by": {"handle": "scene", "kind": "agent"},
                                                    "despawned_by": None}
        with db.transaction(conn):
            spawning.despawn(conn, ids["scene"], "helper", channel_id=ch)
        got = ok(read(env, "members/@helper"))
        assert got["despawned_by"] == {"handle": "scene", "kind": "agent"} and got["despawned_at"].endswith("Z"), got
        assert ok(read(env, "members/james")) == {"handle": "james", "kind": "human", "despawned_at": None,
                                                   "spawned_by": None, "despawned_by": None}
    finally:
        conn.close()
    assert read(env, "members/nobody").status_code == 404
    assert read(env, "members").status_code == 404
