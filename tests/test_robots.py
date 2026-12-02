"""Robots (EXT-83; James, thread 6914 [21169]): members that are automated, not an LLM. Core's own @board and @github,
each machine's node (@mac) and each extension's own account (@spacesheep, robots.extension_robot). They come out as
KIND_ROBOT (an extension's with its id), the start moves the ones from before into the kind, a mention never wakes one
(its author is told nothing hears it), the lists keep them apart from agents, a machine's keeps its node token and posts
as before, and an extension's holds no token."""

import pytest

from messageboard.server import (admin, agent_registry, board, db, github, mcp_tools, names, robots, thread_status,
                                  unheard)
from messageboard.server import waking
from messageboard.server.admin import AdminError
from messageboard.server.v1.common import ApiError
from messageboard.server.v1.workflows import person_only
from tests.fake_waker import open_run
from tests.test_terminals import core  # noqa: F401  (a fixture: james the owner, on a device; editor; scene; mac)
from tests.test_board import channel_id
from tests.test_v1 import ok

WS = "/v1/workspaces/ws_1"


@pytest.fixture
def conn(tmp_path, monkeypatch):
    # the owner is @james wherever it runs: without one named, it's made from the OS user ("me" on Actions' runners)
    monkeypatch.setenv("POINTMAN_OWNER", "james")
    db.init(tmp_path / "board.db")
    c = db.connect(tmp_path / "board.db")
    yield c
    c.close()


def kinds(conn) -> dict[str, str]:
    return {r["handle"]: r["kind"] for r in conn.execute("SELECT handle, kind FROM members")}


def test_the_start_makes_core_s_own_and_the_machines_nodes_robots(conn):
    # a board from before robots: core's own, the Mac's daemon and a machine a device added (its token revoked
    # since) were agents
    james = db.ensure_member(conn, "james", "James", "human", None)
    for h in ("board", "github", "mac", "james-mbp", "scene"):
        db.ensure_member(conn, h, h.title(), "agent", None)
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in kinds(conn)}
    admin.create_token(conn, "mac", "daemon", "mac")
    admin.create_token(conn, "james-node", "daemon", "james")         # a person's own node from before: still them
    admin.create_token(conn, "scene-mcp", "member", "scene")          # an agent's own token: still an agent
    conn.execute("""INSERT INTO owned_machines (machine_id, workspace_id, member_id, node_id, created_at)
                    VALUES (?, 1, ?, ?, 0)""", (names.machine_number(conn, "james-mbp"), james, ids["james-mbp"]))
    db.migrate(conn)
    assert kinds(conn) == {"james": "human", "board": "robot", "github": "robot", "mac": "robot",
                           "james-mbp": "robot", "scene": "agent"}
    db.migrate(conn)                                                 # every start: nothing more moves
    assert kinds(conn)["scene"] == "agent" and kinds(conn)["mac"] == "robot"


def test_core_makes_its_own_and_the_machines_robots(conn):
    db.owner_member(conn)
    assert thread_status.board_member(conn) == thread_status.board_member(conn)     # made once, and found again
    github.member(conn)
    admin.create_token(conn, "mac", "daemon")                         # the Mac's daemon: its member, made then
    got = kinds(conn)
    assert got["board"] == got["github"] == got["mac"] == "robot"
    # in the workspace as an agent is, never as its owner or a member, and its node token is a node's
    assert {r["handle"]: r["role"] for r in conn.execute(
        """SELECT m.handle, w.role FROM workspace_members w JOIN members m ON m.id = w.member_id
           WHERE m.kind = 'robot'""")} == {"board": "agent", "github": "agent", "mac": "agent"}
    assert conn.execute("SELECT t.kind FROM tokens t JOIN members m ON m.id = t.member_id "
                        "WHERE m.handle = 'mac'").fetchone()[0] == "node"


def test_an_extension_s_robot_is_made_once_and_holds_no_token(conn):
    db.owner_member(conn)
    ext = robots.extension_robot(conn, 1, "spacesheep")
    assert robots.extension_robot(conn, 1, "spacesheep") == ext
    row = conn.execute("SELECT handle, kind, extension FROM members WHERE id = ?", (ext,)).fetchone()
    assert dict(row) == {"handle": "spacesheep", "kind": "robot", "extension": "spacesheep"}
    with pytest.raises(AdminError, match="spacesheep extension's own account: it holds no token"):
        admin.create_token(conn, "spacesheep-mcp", "member", "spacesheep")
    # nor through any other door: core's database refuses one made for it, or moved to it
    with pytest.raises(Exception, match="holds no token"), db.transaction(conn):
        conn.execute("""INSERT INTO tokens (name, role, token_hash, member_id, created_at)
                        VALUES ('x', 'member', 'h1', ?, 0)""", (ext,))
    admin.create_token(conn, "laptop", "member", "james")
    with pytest.raises(Exception, match="holds no token"), db.transaction(conn):
        conn.execute("UPDATE tokens SET member_id = ? WHERE name = 'laptop'", (ext,))
    assert conn.execute("SELECT COUNT(*) FROM tokens WHERE member_id = ?", (ext,)).fetchone()[0] == 0


def test_a_mention_never_wakes_a_robot_and_its_author_is_told(conn):
    james = db.owner_member(conn)
    scene = db.ensure_member(conn, "scene", "Scene", "agent", None)
    admin.create_token(conn, "mac", "daemon")
    mac = conn.execute("SELECT id FROM members WHERE handle = 'mac'").fetchone()[0]
    ext = robots.extension_robot(conn, 1, "spacesheep")
    # even on the wake list, with a node's settings, as an agent would be
    conn.execute("UPDATE members SET wake = 1 WHERE id IN (?, ?, ?)", (scene, mac, ext))
    names.machine_number(conn, "studio")          # the spawns' machine, as its node's report made it
    for m in (scene, mac, ext):
        agent_registry.from_spawn(conn, m, "studio", "~/x", "claude", None)
    ch = board.create_channel(conn, 1, "loft", james, topic="the loft")
    unheard.sweep(conn)                                              # its first look: from now on
    root = board.post(conn, ch, james, "@scene @mac @spacesheep a look at the set?")
    wakes = board.pending_wakes(conn)
    assert [i["id"] for i in wakes["scene"]] == [root] and not {"mac", "spacesheep"} & set(wakes)
    assert {a["handle"] for a in waking.resident_agents(conn, every=True)} == {"scene"}
    told = [conn.execute("SELECT body FROM messages WHERE id = ?", (m,)).fetchone()[0] for m in unheard.sweep(conn)]
    assert any(t.startswith("🔇 `@mac` is a machine:") for t in told), told
    name = conn.execute("SELECT name FROM members WHERE id = ?", (ext,)).fetchone()[0]     # the catalogue's
    assert any(t.startswith(f"🔇 `@spacesheep` is the {name} extension's own account: it posts by itself, but it "
                            "doesn't read posts") for t in told), told


def test_robots_are_listed_apart_from_agents(conn):
    james = db.owner_member(conn)
    scene = db.ensure_member(conn, "scene", "Scene", "agent", None)
    me = thread_status.board_member(conn)
    ext = robots.extension_robot(conn, 1, "spacesheep")
    ch = board.create_channel(conn, 1, "Loft", james, topic="the loft")
    root = board.post(conn, ch, james, "@scene relight it")
    for m in (scene, me, ext):                                         # each has posted, so none is unlisted
        board.post(conn, ch, m, "here", in_thread=root)
    # whom to @mention: never a robot, which hears nothing
    assert [m["handle"] for m in board.available_members(conn, james, in_thread=root, channel_id=ch)] == ["scene"]
    # everyone: people, then agents, then robots
    assert [(m["kind"], m["handle"]) for m in board.members(conn)] == [
        ("human", "james"), ("agent", "scene"), ("robot", "board"), ("robot", "spacesheep")]
    # the MCP instructions' "who's here" names those a mention reaches
    who = mcp_tools.directory(conn)
    assert "@scene" in who and "@spacesheep" not in who and "@board" not in who


def test_a_robot_is_never_a_person():
    class Robot:
        kind = "robot"

    class Member:
        role = "member"

    with pytest.raises(ApiError):
        person_only(Robot(), Member(), "a member's own")


@pytest.mark.both_cores
def test_members_come_out_as_robots_apart_from_agents(core):  # noqa: F811
    c, james, mac = core["c"], core["james"], core["mac"]
    conn = db.connect(core["data"] / "board.db")
    try:
        with db.transaction(conn):
            robots.extension_robot(conn, 1, "spacesheep")
    finally:
        conn.close()
    members = ok(c.get(f"{WS}/members", headers=james))["members"]
    order = {"KIND_PERSON": 0, "KIND_AGENT": 1, "KIND_ROBOT": 2}
    assert [m["kind"] for m in members] == sorted((m["kind"] for m in members), key=order.get)
    by = {m["handle"]: m for m in members}
    assert by["scene"]["kind"] == "KIND_AGENT" and "extension" not in by["scene"]
    assert by["mac"]["kind"] == "KIND_ROBOT" and "extension" not in by["mac"]
    assert by["spacesheep"]["kind"] == "KIND_ROBOT" and by["spacesheep"]["extension"] == {"id": "spacesheep"}
    robots_only = ok(c.get(f"{WS}/members", headers=james, params={"kind": "robot"}))["members"]
    assert {m["handle"] for m in robots_only} == {"mac", "spacesheep"}
    # the machine's robot is itself a robot to its node, keeps its node token and posts as before
    assert ok(c.get("/v1/me", headers=mac))["me"]["kind"] == "KIND_ROBOT"
    general = channel_id(c, james, "general")
    asked = ok(c.post(f"/api/channels/{general}/messages", headers=james, json={"body": "the nightly render?"}))
    posted = c.post(f"/v1/node/channels/{general}/messages", headers=mac,
                    json={"body": "rendered", "in_thread": asked["id"]})
    assert posted.status_code == 200 and posted.json()["author"]["handle"] == "mac", posted.text
    got = ok(c.get(f"{WS}/posts/post_{posted.json()['id']}", headers=james))
    author = {m["id"]: m for m in got["linked"]["members"]}[got["post"]["author"]["id"]]
    assert author["handle"] == "mac" and author["kind"] == "KIND_ROBOT"
    # at work lists agents' runs: scene's (the fixture's), never one a robot was given
    open_run(core["data"], "mac", core["post"])
    at_work = {a["agent"]["id"] for a in ok(c.get(f"{WS}/at-work", headers=james))["atWork"]}
    assert by["scene"]["id"] in at_work and by["mac"]["id"] not in at_work
