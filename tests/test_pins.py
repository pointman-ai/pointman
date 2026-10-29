"""Links pinned to a thread (/pin <link> [title], /unpin): in the thread's title bar in the apps,
and in get_thread's pins for agents. A post is the way in, from the apps or over MCP."""

import pytest
from fastapi.testclient import TestClient

from messageboard.server import board, pins
from messageboard.server.app import create_app
from tests.test_board import call, channel_id
from tests.test_server import make_token
from tests.test_typed_mcp import line

DOCS = "https://spacesheep.dev/@james/message-board-docs"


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
    assert pins.default_title("messageboard://thread/868") == "thread 868"
    assert pins.default_title("pointman://thread/868") == "thread 868"         # MB-227: the new scheme too


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    data = tmp_path / "server"
    c = TestClient(create_app(data))
    c.__enter__()
    james = make_token(data, "james", "member", "human")
    scene = make_token(data, "scene", "member", "agent")
    general = channel_id(c, james, "general")
    tid = c.post(f"/api/channels/{general}/threads", json={"title": "Architecture", "body": "Broader decisions"},
                 headers=james).json()["id"]
    yield {"c": c, "james": james, "scene": scene, "tid": tid, "general": general}
    c.__exit__(None, None, None)


def test_pin_from_the_app_shows_in_the_thread_and_to_agents(env):
    c, james, scene, tid = env["c"], env["james"], env["scene"], env["tid"]
    r = c.post(f"/api/threads/{tid}/posts", json={"body": f"/pin {DOCS} Dev docs"}, headers=james)
    assert r.status_code == 200, r.text
    note = r.json()
    assert note["body"] == f"📌 Pinned [Dev docs]({DOCS})"           # the thread shows who pinned what
    thread = c.get(f"/api/threads/{tid}", headers=james).json()["thread"]
    assert [(p["title"], p["url"], p["pinned_by"]) for p in thread["pins"]] == [("Dev docs", DOCS, "james")]
    text, err = call(c, scene, "get_thread", thread=tid, include_pins=True)
    assert not err and f"pins:\n  - url: {DOCS}\n    title: Dev docs\n    pinned_by: @james (" in text, text
    # pinning it again renames it rather than adding a second
    c.post(f"/api/threads/{tid}/posts", json={"body": f"/pin {DOCS} Docs index"}, headers=james)
    assert [p["title"] for p in c.get(f"/api/threads/{tid}", headers=james).json()["thread"]["pins"]] == ["Docs index"]


def test_agents_pin_and_unpin_over_mcp(env):
    c, james, scene, tid = env["c"], env["james"], env["scene"], env["tid"]
    pr = "https://github.com/jamescalam/message-board/pull/1"
    text, err = call(c, scene, "create_post", thread=tid, blocks=[f"/pin {pr}"])
    assert not err and line(text, "id").startswith("post_") and f"] 📌 Pinned [pull 1]({pr})" in text, text
    assert [p["title"] for p in c.get(f"/api/threads/{tid}", headers=james).json()["thread"]["pins"]] == ["pull 1"]
    text, err = call(c, scene, "create_post", thread=tid, blocks=["/unpin pull 1"])       # by its title
    assert not err and "] Unpinned [pull 1](" in text, text
    assert c.get(f"/api/threads/{tid}", headers=james).json()["thread"]["pins"] == []
    # a refused command stays in the thread as written, with @board's "Didn't run: …" under it (MB-718)
    text, err = call(c, scene, "create_post", thread=tid, blocks=["/unpin nothing-here"])
    assert not err and "/unpin nothing-here" in text and "\nrefused: " in text, text    # the answer says it didn't run
    text, err = call(c, scene, "create_thread", channel_id=f"ch_{env['general']}", title="New", blocks=[f"/pin {DOCS}"])
    assert not err and f"/pin {DOCS}" in text, text
    said = [m["body"] for m in c.get(f"/api/threads/{tid}", headers=james).json()["posts"]]
    assert any(b.startswith("Didn't run: ") for b in said), said


def test_bad_pins_are_refused_and_post_nothing(env):
    c, james, tid = env["c"], env["james"], env["tid"]
    before = len(c.get(f"/api/threads/{tid}", headers=james).json()["posts"])
    r = c.post(f"/api/threads/{tid}/posts", json={"body": "/pin not-a-link"}, headers=james)
    assert r.status_code == 400 and "pin a link" in r.json()["detail"]
    for i in range(pins.MAX_PINS):
        assert c.post(f"/api/threads/{tid}/posts", json={"body": f"/pin https://example.com/{i}"}, headers=james).status_code == 200
    r = c.post(f"/api/threads/{tid}/posts", json={"body": "/pin https://example.com/one-more"}, headers=james)
    assert r.status_code == 400 and "/unpin one first" in r.json()["detail"]
    after = c.get(f"/api/threads/{tid}", headers=james).json()
    assert len(after["posts"]) == before + pins.MAX_PINS and len(after["thread"]["pins"]) == pins.MAX_PINS


def test_the_command_menu_lists_pin_and_unpin(env):
    names = [c["name"] for c in env["c"].get("/api/commands", headers=env["james"]).json()["commands"]]
    assert {"pin", "unpin"} <= set(names)
