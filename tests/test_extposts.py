"""EXT-151 (James, thread 49759 [54148]): an extension whose manifest says `[permissions] read = true` reads the board's
posts through its node, as its robot member sees them: posts that link a page, a search, and a thread's posts. Never a
DM it isn't in; never for a node that doesn't run it, nor for a version without `read`; never anyone but a node."""

import pytest
from fastapi.testclient import TestClient

from messageboard.server.app import create_app
from tests.conftest import put_in_catalogue
from tests.test_needs import bind
from tests.test_server import make_token
from tests.test_stream import connect, replies
from tests.test_typed_conversations import NEXT, new_post, new_thread, ok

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
    """A thread in #general with posts that link the page (as a chip, in words with a ?query, with a trailing / in a
    side thread) and one that only nearly does, and a DM between scene and james that links it too."""
    c, james, scene = env["client"], env["james"], env["scene"]
    tid = new_thread(c, james, "Pages", "The loft page")["id"]
    chip = new_post(c, james, tid, "A comment on your page", links=[f"{PAGE}?comment=49a23c7f"])
    words = new_post(c, scene, tid, f"Made it bigger: {PAGE}?v=2#top.")
    near = new_post(c, scene, tid, f"Another page: {PAGE}2 and {PAGE}/x")
    side = new_post(c, james, tid, "The diagram, again", side_of={"id": chip["id"]}, links=[f"{PAGE}/"])
    profile = new_post(c, james, tid, f"And the profile <{PROFILE}>")
    dm = ok(c.post(f"{NEXT}/dms:open", headers=scene, json={"members": [{"name": "james"}]}))["channel"]
    secret = new_thread(c, scene, "Just us", f"The diagram, privately: {PAGE}", channel=dm["id"])["id"]
    return {"tid": tid, "chip": chip, "words": words, "near": near, "side": side, "profile": profile,
            "secret": secret}


def test_posts_that_link_a_page_oldest_first_matched_bare_and_never_in_a_dm(env):
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": manifest("0.2.0", read=True)})
    running(env, "0.2.0")
    b = board(env)
    got = ok(read(env, "posts", link=PAGE))["posts"]
    assert [p["id"] for p in got] == [b["chip"]["id"], b["words"]["id"], b["side"]["id"]], got
    first = got[0]
    assert first == {"id": b["chip"]["id"], "thread_id": number(b["tid"]), "side_of": None,
                     "author": {"id": b["chip"]["author"]["id"], "handle": "james"}, "created_at": first["created_at"],
                     "text": "A comment on your page", "links": [f"{PAGE}?comment=49a23c7f"]}
    assert first["created_at"].endswith("Z") and got[2]["side_of"] == b["chip"]["id"]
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
    assert found == [b["side"]["id"]], found                                        # not the DM's root
    assert [p["id"] for p in ok(read(env, "posts/search", q="from:@scene bigger"))["posts"]] == [b["words"]["id"]]
    assert read(env, "posts/search", q="diagram before:yesterday").status_code == 400
    assert read(env, "posts/search", q="").status_code == 422
    assert read(env, "posts/search", q="diagram", limit=51).status_code == 422


def test_a_threads_posts_its_side_threads_and_pages_and_a_dm_is_no_thread(env):
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": manifest("0.2.0", read=True)})
    running(env, "0.2.0")
    b = board(env)
    root = f"post_{number(b['tid'])}"
    main = [b["chip"]["id"], b["words"]["id"], b["near"]["id"], b["profile"]["id"]]
    got = ok(read(env, f"threads/{number(b['tid'])}/posts"))
    assert [p["id"] for p in got["posts"]] == [root, *main] and got["next"] is None
    assert got["posts"][0]["text"] == "The loft page" and got["posts"][0]["thread_id"] == number(b["tid"])
    newest = ok(read(env, f"threads/{b['tid']}/posts", order="newest", limit=2))       # thr_N works too
    assert [p["id"] for p in newest["posts"]] == [b["profile"]["id"], b["near"]["id"]]
    assert newest["next"] == b["near"]["id"]
    older = ok(read(env, f"threads/{b['tid']}/posts", order="newest", after=newest["next"], limit=2))
    assert [p["id"] for p in older["posts"]] == [b["words"]["id"], b["chip"]["id"]] and older["next"]
    after = ok(read(env, f"threads/{b['tid']}/posts", after=b["words"]["id"]))
    assert [p["id"] for p in after["posts"]] == [b["near"]["id"], b["profile"]["id"]]
    side = ok(read(env, f"threads/{b['tid']}/posts", side_of=b["chip"]["id"]))["posts"]
    assert [p["id"] for p in side] == [b["chip"]["id"], b["side"]["id"]] and side[1]["links"] == [f"{PAGE}/"]
    assert read(env, f"threads/{b['tid']}/posts", side_of=b["side"]["id"]).status_code == 422
    assert read(env, f"threads/{b['tid']}/posts", limit=201).status_code == 422
    # the DM the robot isn't in reads as no thread at all, as one that isn't there
    for missing in (b["secret"], str(number(b["secret"])), "999999", "post_1", "x"):
        r = read(env, f"threads/{missing}/posts")
        assert r.status_code == 404 and r.json()["error"]["message"] == "no such thread", (missing, r.text)


def test_only_a_node_running_a_version_that_may_read(env):
    db = env["data"] / "board.db"
    put_in_catalogue(db, {"extension.toml": manifest("0.1.0", read=False)})
    put_in_catalogue(db, {"extension.toml": manifest("0.2.0", read=True)})
    b = board(env)

    def refused(r, says: str) -> None:
        assert r.status_code == 403 and says in r.json()["error"]["message"], r.text

    paths = (("posts", {"link": PAGE}), ("posts/search", {"q": "diagram"}), (f"threads/{b['tid']}/posts", {}))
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
    assert [p["id"] for p in got[1]["body"]["posts"]] == [b["chip"]["id"], b["words"]["id"], b["side"]["id"],
                                                          b["profile"]["id"]]
    assert [p["id"] for p in got[2]["body"]["posts"]] == [b["profile"]["id"]]
