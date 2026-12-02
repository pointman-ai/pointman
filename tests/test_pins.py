"""Links pinned to a channel (/pin <link> [title], /unpin): in the channel's title bar in the apps,
and in get_channel's pins for agents. A post is the way in, from the apps or over MCP."""

import pytest
from fastapi.testclient import TestClient

from messageboard.server import board, pins
from messageboard.server.app import create_app
from tests.test_board import call, num
from tests.test_server import make_token
from tests.test_typed_mcp import line

DOCS = "https://spacesheep.dev/@james/message-board-docs"
V1 = "/v1/workspaces/ws_1"


def test_parse_and_default_titles():
    assert pins.parse(f"/pin {DOCS} Dev docs") == ("pin", DOCS, "Dev docs")
    assert pins.parse(f"/pin <{DOCS}>") == ("pin", DOCS, None)
    assert pins.parse("/unpin Dev docs") == ("unpin", "Dev docs", None)
    assert pins.parse("pin this /pin x") is None and pins.parse("/pinned x") is None
    with pytest.raises(board.BoardError, match="usage"):
        pins.parse("/pin")
    with pytest.raises(board.BoardError, match="pin a link"):
        pins.parse("/pin the docs please")
    assert pins.default_title(DOCS) == "message board docs"
    assert pins.default_title("https://github.com/Alai-Studios/spark/pull/4579") == "pull 4579"
    assert pins.default_title("https://example.com") == "example.com"
    assert pins.default_title("messageboard://channel/868") == "channel 868"
    assert pins.default_title("pointman://channel/868") == "channel 868"       # MB-227: the new scheme too


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    data = tmp_path / "server"
    with TestClient(create_app(data)) as c:
        james = make_token(data, "james", "member", "human")
        scene = make_token(data, "scene", "member", "agent")
        made = c.post(f"{V1}/channels", json={"name": "Architecture",
                                              "blocks": [{"text": {"markdown": "Broader decisions"}}]}, headers=james)
        assert made.status_code == 201, made.text
        yield {"c": c, "james": james, "scene": scene, "ch": made.json()["channel"]["id"]}


def send(env, text: str, who="james"):
    """A post in the channel from the apps (`/api/channels/{id}/messages`, where /pin and /unpin run)."""
    return env["c"].post(f"/api/channels/{num(env['ch'])}/messages", json={"body": text}, headers=env[who])


def pinned(env, ch=None) -> list[dict]:
    """ListChannelPins, first first."""
    r = env["c"].get(f"{V1}/channels/{ch or env['ch']}/pins", headers=env["james"])
    assert r.status_code == 200, r.text
    return r.json().get("channelPins", [])


def posts(env, **params) -> list[dict]:
    """ListPosts: a channel's own posts (`channel`), or a post's thread (`in_thread`)."""
    r = env["c"].get(f"{V1}/posts", params={"limit": 100, **params}, headers=env["james"])
    assert r.status_code == 200, r.text
    return r.json().get("posts", [])


def words(post: dict) -> str:
    return "\n\n".join(b["text"]["markdown"] for b in post.get("blocks", []) if "text" in b)


def test_pin_from_the_app_shows_in_the_channel_and_to_agents(env):
    c, scene, ch = env["c"], env["scene"], env["ch"]
    r = send(env, f"/pin {DOCS} Dev docs")
    assert r.status_code == 200, r.text
    assert r.json()["body"] == f"📌 Pinned [Dev docs]({DOCS})"     # the channel shows who pinned what
    assert [(p["title"], p["url"], p["pinnedBy"]["name"]) for p in pinned(env)] == [("Dev docs", DOCS, "james")]
    text, err = call(c, scene, "get_channel", channel=ch, include_pins=True)
    assert not err and f"pins:\n  - url: {DOCS}\n    title: Dev docs\n    pinned_by: @james (" in text, text
    # pinning it again renames it rather than adding a second
    send(env, f"/pin {DOCS} Docs index")
    assert [p["title"] for p in pinned(env)] == ["Docs index"]


def test_agents_pin_and_unpin_over_mcp(env):
    c, scene, ch = env["c"], env["scene"], env["ch"]
    pr = "https://github.com/jamescalam/message-board/pull/1"
    text, err = call(c, scene, "create_post", channel=ch, blocks=[f"/pin {pr}"])
    assert not err and line(text, "id").startswith("post_") and f"] 📌 Pinned [pull 1]({pr})" in text, text
    assert [p["title"] for p in pinned(env)] == ["pull 1"]
    text, err = call(c, scene, "create_post", channel=ch, blocks=["/unpin pull 1"])       # by its title
    assert not err and "] Unpinned [pull 1](" in text, text
    assert pinned(env) == []
    # a refused command stays in the channel as written, with @board's "Didn't run: …" in its thread (MB-718)
    text, err = call(c, scene, "create_post", channel=ch, blocks=["/unpin nothing-here"])
    assert not err and "/unpin nothing-here" in text and "\nrefused: " in text, text    # the answer says it didn't run
    said = [words(p) for p in posts(env, in_thread=line(text, "id"))]
    assert any(w.startswith("Didn't run: ") for w in said), said
    # a new channel's first post runs as any post does
    text, err = call(c, scene, "create_channel", name="New", blocks=[f"/pin {DOCS}"])
    assert not err, text
    assert [p["url"] for p in pinned(env, line(text, "id"))] == [DOCS]


def test_bad_pins_are_refused_and_post_nothing(env):
    before = len(posts(env, channel=env["ch"]))
    r = send(env, "/pin not-a-link")
    assert r.status_code == 400 and "pin a link" in r.json()["detail"]
    for i in range(pins.MAX_PINS):
        assert send(env, f"/pin https://example.com/{i}").status_code == 200
    r = send(env, "/pin https://example.com/one-more")
    assert r.status_code == 400 and "/unpin one first" in r.json()["detail"]
    assert len(posts(env, channel=env["ch"])) == before + pins.MAX_PINS and len(pinned(env)) == pins.MAX_PINS


def test_the_command_menu_lists_pin_and_unpin(env):
    names = [c["name"] for c in env["c"].get("/v1/workspaces/ws_1/commands", headers=env["james"]).json()["commands"]]
    assert {"pin", "unpin"} <= set(names)
