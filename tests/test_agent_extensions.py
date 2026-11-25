"""An agent's own extensions (James, thread 2484 [3458]; grants for every kind, thread 10562 [10785]):
GrantAgentExtension and RevokeAgentExtension (`pm grant`, `pm revoke`), or `/agent <name> add|remove <extension>` in a
channel, put a behaviour on its list, it on one of the workspace's MCP servers, or a claude.ai connector on its list.
Owners and admins only; anything for a whole node is pointed at `pm add`."""

import pytest

from tests.conftest import put_in_catalogue
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_integrations import SHEEP, listed
from tests.test_mcp_access import linear
from tests.test_server import make_token
from tests.fake_waker import channel
from tests.test_v1 import app_token, ok, text_of

WS = "/v1/workspaces/ws_1"


@pytest.fixture
def catalogue(env):  # noqa: F811
    """Beside the workspace's defaults (Blender, the behaviours spacesheep and walkthrough), an MCP server's
    extension (sheep) and a behaviour, terse."""
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": SHEEP})
    put_in_catalogue(env["data"] / "board.db", {"SKILL.md": "Say less.\n", "extension.toml": (
        '[extension]\nid = "terse"\nname = "Terse"\nversion = "0.1.0"\npublisher = "aurelio"\n'
        'summary = "Short answers."\n\n[behavior]\n')})
    return env


def settings(c, who, handle):
    """An agent's behaviours and MCP servers (GetAgent)."""
    a = ok(c.get(f"{WS}/agents/{handle}", headers=who))["agent"]
    return [b["id"] for b in a.get("behaviors", [])], a.get("mcpServers", [])


def agents_of(c, who, ext: str) -> list[str]:
    return listed(c, who)[ext]["agents"]


def commands(c, who) -> dict:
    return {x["name"]: x for x in ok(c.get(f"{WS}/commands", headers=who))["commands"]}     # ListCommands


def thread_of(c, who, post) -> list[dict]:
    """The replies in `post`'s thread (ListPosts, in_thread)."""
    return ok(c.get(f"{WS}/posts", params={"in_thread": post["id"]}, headers=who))["posts"][1:]


def test_in_a_channel(catalogue):
    c, james = catalogue["client"], app_token(catalogue["data"], "james", "iPhone")
    ch = f"ch_{channel(catalogue['data'], 'Scene', 'james', 'hi')}"

    def post(text, who=james):
        return c.post(f"{WS}/posts", json={"channel": {"id": ch}, "blocks": [{"text": {"markdown": text}}]},
                      headers=who)

    def said(text) -> str:
        return text_of(ok(post(text), 201)["post"])

    r = post("/agent scene add terse")
    assert r.status_code == 201, r.text
    assert text_of(r.json()["post"]).startswith("🧩 **scene** has terse now")
    assert "@scene" not in text_of(r.json()["post"])              # a note, not a mention: nothing wakes
    # an `[mcp]` extension serves every agent on its node: not one agent's to add
    r = post("/agent scene add sheep")
    assert r.status_code == 201 and "pm add sheep" in text_of(thread_of(c, james, r.json()["post"])[0])
    # one of the workspace's MCP servers: the agent goes on its agents, as Allow does
    linear(c, james)
    assert said("/agent scene add linear").startswith("🧩 **scene** has the linear MCP server now")
    assert agents_of(c, james, "linear") == ["scene"]
    assert "already has" in said("/agent scene add linear")
    assert settings(c, james, "scene") == (["terse"], [])
    assert "already has" in said("/agent scene add terse")
    assert said("/agent scene remove terse").startswith("🧩 **scene** no longer has terse")
    shown = said("/agent scene")
    assert "behaviours: none" in shown and "MCP servers: linear" in shown
    assert said("/agent scene remove linear").startswith("🧩 **scene** no longer has linear")
    assert agents_of(c, james, "linear") == []
    # for a whole node, not one agent; unknown; bad usage; nobody's agent
    # a refused command stays in the channel, as written, with @board's "Didn't run: …" in its thread (MB-718)
    refusals = {}
    for text in ("/agent scene add blender", "/agent scene add nope", "/agent scene frob terse",
                 "/agent ghost add terse"):
        r = post(text)
        assert r.status_code == 201 and text_of(r.json()["post"]) == text, r.text
        refusals[text] = thread_of(c, james, r.json()["post"])
    assert "pm add blender" in text_of(refusals["/agent scene add blender"][0])
    assert "there's no agent" in text_of(refusals["/agent ghost add terse"][0])
    assert all(text_of(r[0]).startswith("Didn't run: ") and r[0]["author"]["name"].lower() == "board"
               for r in refusals.values())
    assert "@scene" not in text_of(refusals["/agent ghost add terse"][0]).replace("@\u2060", "")
    # an agent, or a member who isn't an owner or admin, can't
    assert post("/agent scene add terse", catalogue["scene"]).status_code == 201
    olive = make_token(catalogue["data"], "olive", "member", "human")
    assert post("/agent scene add terse", olive).status_code in (201, 403)
    audit = [a["action"] for a in ok(c.get(f"{WS}/auditEvents", params={"limit": 200}, headers=james))["auditEvents"]]
    assert "mcp_server.add" in audit and "agent.extension" in audit


def test_a_registered_sessions_agent_takes_the_command_too(catalogue):
    """MB-777: an agent its session made, then registered (shipwright: a session of @claude's, with a folder in the
    registry), is the registry's, so /agent finds it as GET …/agents does. A session's member that isn't registered
    still isn't an agent to set up."""
    from messageboard.server import agent_extensions, db, mcp_servers
    c, james = catalogue["client"], app_token(catalogue["data"], "james", "iPhone")
    make_token(catalogue["data"], "drift", "member", "agent")
    conn = db.connect(catalogue["data"] / "board.db")
    with db.transaction(conn):
        conn.execute("UPDATE members SET session_id = 'S-scene', session_status = 'open' WHERE handle = 'scene'")
        conn.execute("UPDATE members SET session_id = 'S-drift', session_status = 'open' WHERE handle = 'drift'")
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        conn.execute("""INSERT INTO agent_settings (member_id, workspace_id, folder, source, updated_at)
                        VALUES (?, 1, '/home/scene', 'core', ?)
                        ON CONFLICT (member_id) DO UPDATE SET folder = excluded.folder""", (scene, db.now()))
    try:
        assert "scene" in agent_extensions.agents(conn, 1) and "drift" not in agent_extensions.agents(conn, 1)
        assert "scene" in mcp_servers.agents_of(conn, 1) and "drift" not in mcp_servers.agents_of(conn, 1)
    finally:
        conn.close()
    ch = f"ch_{channel(catalogue['data'], 'Bosun', 'james', 'hi')}"
    r = ok(c.post(f"{WS}/posts", json={"channel": {"id": ch}, "blocks": [{"text": {"markdown": "/agent scene profile none"}}]},
                  headers=james), 201)
    assert text_of(r["post"]).startswith("🧩 **scene** isn't from a profile now"), text_of(r["post"])


def test_the_menu(catalogue):
    c, james = catalogue["client"], app_token(catalogue["data"], "james", "iPhone")
    agent = commands(c, james)["agent"]
    assert not agent.get("private") and "scene" in agent["args"][0]["choices"]
    # an agent's own only (sheep is its node's): terse, and the workspace's default behaviours
    assert agent["args"][2]["choices"] == ["spacesheep", "terse", "walkthrough"]
    linear(c, james)
    assert commands(c, james)["agent"]["args"][2]["choices"] == ["linear", "spacesheep", "terse", "walkthrough"]
    assert "agent" not in commands(c, catalogue["scene"])


def test_grants_by_route(catalogue):
    c, james = catalogue["client"], app_token(catalogue["data"], "james", "iPhone")
    entry = listed(c, james)["terse"]
    assert (entry["kind"], entry["agents"]) == ("KIND_BEHAVIOUR", [])
    kinds = {e: x["kind"] for e, x in listed(c, james).items()}
    assert kinds["sheep"] == kinds["blender"] == kinds["github"] == "KIND_EXTENSION"
    after = ok(c.get(f"{WS}/events", headers=james))["next"]["id"]
    r = c.post(f"{WS}/agents/scene/extensions:grant", json={"name": "terse"}, headers=james)
    assert r.status_code == 200 and r.json()["extension"] == {"name": "terse", "kind": "KIND_BEHAVIOUR"}, r.text
    assert agents_of(c, james, "terse") == ["scene"] and settings(c, james, "scene") == (["terse"], [])
    r = c.post(f"{WS}/agents/@scene/extensions:revoke", json={"name": "terse"}, headers=james)
    assert r.status_code == 200, r.text
    assert agents_of(c, james, "terse") == [] and settings(c, james, "scene") == ([], [])
    got = [e["extensionUpdated"] for e in ok(c.get(f"{WS}/events", params={"after": after}, headers=james)).get(
        "events", []) if "extensionUpdated" in e]
    assert got == [{"extension": {"id": "terse"}, "change": "CHANGE_GRANTED"},
                   {"extension": {"id": "terse"}, "change": "CHANGE_REVOKED"}]
    # an `[mcp]` extension serves every agent on its node; an agent can't grant itself anything
    r = c.post(f"{WS}/agents/scene/extensions:grant", json={"name": "sheep"}, headers=james)
    assert r.status_code == 400 and "pm add sheep" in r.text
    assert c.post(f"{WS}/agents/scene/extensions:grant", json={"name": "terse"},
                  headers=catalogue["scene"]).status_code == 403
