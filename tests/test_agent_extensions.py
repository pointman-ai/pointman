"""An agent's own extensions (James, thread 2484 [3458]; grants for every kind, thread 10562 [10785]):
GrantAgentExtension and RevokeAgentExtension (`pm grant`, `pm revoke`), or `/agent <name> add|remove <extension>` in a
thread, put a behaviour on its list, it on one of the workspace's MCP servers, or a claude.ai connector on its list.
Owners and admins only; anything for a whole node is pointed at `pm add`."""

import pytest

from tests.conftest import put_in_catalogue
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_integrations import SHEEP, listed
from tests.test_mcp_access import linear
from tests.test_server import make_token
from tests.test_v1 import app_token, new_thread, ok, text_of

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
    return [b["value"] for b in a.get("behaviors", [])], a.get("mcpServers", [])


def agents_of(c, who, ext: str) -> list[str]:
    return listed(c, who)[ext]["agents"]


def commands(c, who) -> dict:
    return {x["name"]: x for x in ok(c.get(f"{WS}/commands", headers=who))["commands"]}     # ListCommands


def test_in_a_thread(catalogue):
    c, james = catalogue["client"], app_token(catalogue["data"], "james", "iPhone")
    thr = new_thread(c, james, "Scene", "hi")["id"]["value"]

    def post(text, who=james):
        return c.post(f"{WS}/posts", json={"thread": {"value": thr}, "blocks": [{"text": {"markdown": text}}]},
                      headers=who)

    def said(text) -> str:
        return text_of(ok(post(text), 201)["post"])

    r = post("/agent scene add terse")
    assert r.status_code == 201, r.text
    assert text_of(r.json()["post"]).startswith("🧩 **scene** has terse now")
    assert "@scene" not in text_of(r.json()["post"])              # a note, not a mention: nothing wakes
    # an `[mcp]` extension serves every agent on its node: not one agent's to add
    assert "pm add sheep" in post("/agent scene add sheep").json()["error"]["message"]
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
    assert "pm add blender" in post("/agent scene add blender").json()["error"]["message"]
    assert post("/agent scene add nope").status_code == 400
    assert post("/agent scene frob terse").status_code == 400
    assert post("/agent ghost add terse").status_code == 400
    # an agent, or a member who isn't an owner or admin, can't
    assert post("/agent scene add terse", catalogue["scene"]).status_code == 400
    olive = make_token(catalogue["data"], "olive", "member", "human")
    assert post("/agent scene add terse", olive).status_code in (400, 403)
    audit = [a["action"] for a in ok(c.get(f"{WS}/auditEvents", params={"limit": 200}, headers=james))["auditEvents"]]
    assert "mcp_server.add" in audit and "agent.extension" in audit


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
    after = ok(c.get(f"{WS}/events", headers=james))["next"]["value"]
    r = c.post(f"{WS}/agents/scene/extensions:grant", json={"name": "terse"}, headers=james)
    assert r.status_code == 200 and r.json()["extension"] == {"name": "terse", "kind": "KIND_BEHAVIOUR"}, r.text
    assert agents_of(c, james, "terse") == ["scene"] and settings(c, james, "scene") == (["terse"], [])
    r = c.post(f"{WS}/agents/@scene/extensions:revoke", json={"name": "terse"}, headers=james)
    assert r.status_code == 200, r.text
    assert agents_of(c, james, "terse") == [] and settings(c, james, "scene") == ([], [])
    got = [e["extensionUpdated"] for e in ok(c.get(f"{WS}/events", params={"after": after}, headers=james)).get(
        "events", []) if "extensionUpdated" in e]
    assert got == [{"extension": {"value": "terse"}, "change": "CHANGE_GRANTED"},
                   {"extension": {"value": "terse"}, "change": "CHANGE_REVOKED"}]
    # an `[mcp]` extension serves every agent on its node; an agent can't grant itself anything
    r = c.post(f"{WS}/agents/scene/extensions:grant", json={"name": "sheep"}, headers=james)
    assert r.status_code == 400 and "pm add sheep" in r.text
    assert c.post(f"{WS}/agents/scene/extensions:grant", json={"name": "terse"},
                  headers=catalogue["scene"]).status_code == 403
