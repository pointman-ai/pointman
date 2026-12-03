"""Extensions' calls from extensions_service.proto (TYPES-5), under /next until the switch, over today's /v1 routes:
the catalogue's packages, the workspace's extensions (installed on nodes, approved, taken out), its MCP servers as a
resource of their own, sign-ins, and what agents are given. Owners and admins and the workspace's nodes change them;
agents install and uninstall what the catalogue has, and ask for an MCP server (ask_mcp_server: TYPES-7)."""

import pytest

from messageboard.server import db, github_app
from tests.conftest import put_in_catalogue
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_extension_releases import gh  # noqa: F401  (a fixture: GitHub's releases, a stand-in)
from tests.test_github_app import CONVERSION, fake  # noqa: F401  (a fixture)
from tests.test_integrations import SHEEP
from tests.test_mcp_access import linear, setup
from tests.test_v1 import app_token, machine_ref as machine, ok, text_of
from tests.test_mcp_servers import store

NEXT = "/v1/workspaces/ws_1"
TERSE = ('[extension]\nid = "terse"\nname = "Terse"\nversion = "0.1.0"\npublisher = "aurelio"\n'
         'summary = "Short answers."\n\n[behavior]\n')
SETTINGS_PAGE = ('\n[settings]\ntype = "object"\n[settings.properties.style]\ntype = "string"\n\n'
                 '[settings_page]\nkeys = ["app.panes.opacity", "style"]\n')


@pytest.fixture
def catalogue(env):  # noqa: F811
    """Beside the workspace's defaults, an MCP server's extension (sheep) and a behaviour (terse)."""
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": SHEEP})
    put_in_catalogue(env["data"] / "board.db", {"SKILL.md": "Say less.\n", "extension.toml": TERSE + SETTINGS_PAGE})
    return env


def extensions(c, who) -> dict:
    r = c.get(f"{NEXT}/extensions", headers=who)
    assert r.status_code == 200, r.text
    return {e["id"]: e for e in r.json()["extensions"]}


def test_the_catalogue_and_the_workspaces_list(catalogue):
    c, james, scene, mac = catalogue["client"], catalogue["james"], catalogue["scene"], catalogue["mac"]
    r = c.get("/v1/packages", headers=mac)                          # nodes read it too
    assert r.status_code == 200, r.text
    packages = {p["id"]: p for p in r.json()["packages"]}
    sheep = packages["sheep"]
    assert (sheep["name"], sheep["version"], sheep["platforms"]) == ("Sheep", "0.1.0", ["macos-arm64"])
    assert sheep["source"]["repo"] == "pointman-ai/pointman-sheep" and sheep["source"]["tag"] == "v0.1.0"
    assert len(sheep["source"]["sha256"]) == 64 and sheep["source"]["addedAt"].endswith("Z")
    assert sheep["settings"]["type"] == "object"                       # its own JSON Schema, free-form
    assert set(packages) >= {"sheep", "terse"} and "detect" not in packages["terse"]
    assert c.get("/v1/packages", headers=james, params={"limit": 1}).json()["page"]["next"]

    r = c.get("/v1/packages/terse/versions", headers=scene)
    assert r.status_code == 200 and r.json()["versions"] == [{"version": "0.1.0", "state": "STATE_APPROVED"}], r.text
    assert c.get("/v1/packages/nothere/versions", headers=james).status_code == 404
    assert c.get("/v1/packages/Not_An_Id/versions", headers=james).status_code == 422

    listed = extensions(c, scene)
    assert listed["terse"]["kind"] == "KIND_CONFIGURATION" and listed["terse"]["state"] == "STATE_AVAILABLE"
    assert listed["terse"]["adds"] == ["ADDS_GUIDANCE"] and listed["terse"]["runsIn"] == "RUNS_IN_NODE"
    assert listed["terse"]["settingsPage"] == {"title": "Terse", "keys": ["app.panes.opacity", "style"]}  # EXT-190
    assert "settingsPage" not in listed["sheep"]
    assert listed["sheep"]["kind"] == "KIND_EXTENSION" and "ADDS_MCP" in listed["sheep"]["adds"]
    assert listed["sheep"]["scope"] == {}                                  # on no node yet
    gh = listed["github"]
    assert gh["runsIn"] == "RUNS_IN_CORE" and gh["github"]["hookUrl"].endswith("/v1/hooks/github")
    assert gh["signIn"] == {"per": "PER_WORKSPACE"} and gh["links"][0]["show"][0].startswith("PART_")
    assert c.get(f"{NEXT}/extensions", headers=mac).status_code == 200       # a node reads it, as /v1


def test_installed_on_nodes_and_taken_out(catalogue):
    c, james, scene = catalogue["client"], catalogue["james"], catalogue["scene"]
    # an agent installs what the catalogue has: every node, ones that join later too (none is on now)
    r = c.post(f"{NEXT}/extensions/sheep:install", headers=scene, json={"want": ">=0.1,<1"})
    assert r.status_code == 200, r.text
    assert r.json() == {"extension": {"id": "sheep"}, "scope": {"all": True}}
    r = c.post(f"{NEXT}/extensions/sheep:install", headers=scene, json={"nodes": [{"name": "studio"}]})
    assert r.status_code == 404 and "studio" in r.text                  # no node there
    r = c.post(f"{NEXT}/extensions/sheep:install", headers=james, json={"want": "soon"})
    assert r.status_code == 400 and "version range" in r.text
    # "" is any version, the newest (@latest), as /v1's: not refused as empty (switchext, typesswitch, 20439 [20477])
    r = c.post(f"{NEXT}/extensions/sheep:install", headers=scene, json={"want": ""})
    assert r.status_code == 200, r.text
    assert c.post(f"{NEXT}/extensions/nothere:install", headers=james, json={}).status_code == 404
    r = c.post(f"{NEXT}/extensions/sheep:uninstall", headers=scene, json={})
    assert r.status_code == 200 and r.json() == {"extension": {"id": "sheep"}, "scope": {}}, r.text
    assert extensions(c, james)["sheep"]["scope"] == {}

    # approving a version that waits is an owner's or admin's: there's none waiting here
    assert c.post(f"{NEXT}/extensions/terse:approve", headers=scene, json={"version": "0.1.0"}).status_code == 403
    assert c.post(f"{NEXT}/extensions/terse:approve", headers=james, json={"version": "9.9.9"}).status_code == 404
    r = c.post(f"{NEXT}/extensions/terse:approve", headers=james, json={"version": "0.1.0"})
    assert r.status_code == 200 and r.json() == {"extension": {"id": "terse"}, "version": "0.1.0"}, r.text

    # bringing a repo in and taking one out are a person's (or a node's), not an agent's
    r = c.post(f"{NEXT}/extensions", headers=scene, json={"repo": "pointman-ai/pointman-rota"})
    assert r.status_code == 403 and "people and nodes" in r.text
    assert c.post(f"{NEXT}/extensions", headers=james, json={"repo": ""}).status_code == 422
    assert c.delete(f"{NEXT}/extensions/terse", headers=scene).status_code == 403
    r = c.delete(f"{NEXT}/extensions/terse", headers=james)
    assert r.status_code == 200 and r.json() == {"versions": 1}, r.text
    assert "terse" not in extensions(c, james)
    assert c.delete(f"{NEXT}/extensions/terse", headers=james).status_code == 404


def test_mcp_servers_are_their_own(catalogue):
    c, james, scene, mac = catalogue["client"], catalogue["james"], catalogue["scene"], catalogue["mac"]
    made = {"name": "linear", "mcpServer": {"transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}}
    assert c.post(f"{NEXT}/mcp-servers", headers=scene, json=made).status_code == 403   # not an agent's
    r = c.post(f"{NEXT}/mcp-servers", headers=james, json=made)
    assert r.status_code == 201, r.text
    assert r.json()["mcpServer"] == {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP",
                                     "url": "https://mcp.linear.app/mcp", "scope": {"all": True}}
    assert c.post(f"{NEXT}/mcp-servers", headers=james, json=made).status_code == 409
    listed = extensions(c, james)["linear"]
    assert listed["kind"] == "KIND_MCP" and listed["mcpServer"]["url"] == "https://mcp.linear.app/mcp"

    # an update changes what it's given; the rest stays
    store(db.connect(catalogue["data"] / "board.db"), "LINEAR_KEY", {"studio": "sealed-for-studio"})
    r = c.patch(f"{NEXT}/mcp-servers/linear", headers=james,
                json={"changes": {"headers": {"Authorization": "secret:LINEAR_KEY"}}})
    assert r.status_code == 200, r.text
    got = r.json()["mcpServer"]
    assert got["headers"] == {"Authorization": "secret:LINEAR_KEY"} and got["url"] == "https://mcp.linear.app/mcp"
    r = c.patch(f"{NEXT}/mcp-servers/linear", headers=james,
                json={"changes": {"headers": {"Authorization": "Bearer abc"}}})
    assert r.status_code == 422 and "changes.headers" in r.text          # a secret's name, never a value
    # another transport: what went with the old one goes
    r = c.patch(f"{NEXT}/mcp-servers/linear", headers=mac, json={
        "updateMask": "transport,command,args", "changes": {"transport": "TRANSPORT_STDIO", "command": "npx",
                                                            "args": ["-y", "linear-mcp"]}})
    assert r.status_code == 200, r.text
    assert r.json()["mcpServer"] == {"name": {"id": "linear"}, "transport": "TRANSPORT_STDIO", "command": "npx",
                                     "args": ["-y", "linear-mcp"], "scope": {"all": True}}
    # where it is, a scope: every node, these machines, or none of them (on no machine), which a list alone
    # couldn't say, since [] is unset in proto's JSON (v1ext, thread 20439 [20893])
    studio = machine(catalogue, "studio")                       # as core has heard of it, so a scope can name it
    for scope in ({"machines": [studio]}, {}, {"all": True}):
        r = c.patch(f"{NEXT}/mcp-servers/linear", headers=james, json={"changes": {"scope": scope},
                                                                        "updateMask": "scope"})
        assert r.status_code == 200 and r.json()["mcpServer"]["scope"] == scope, (scope, r.text)
    assert c.patch(f"{NEXT}/mcp-servers/linear", headers=james, json={"updateMask": "agents"}).status_code == 400
    assert c.patch(f"{NEXT}/mcp-servers/nothere", headers=james, json={}).status_code == 404

    # an MCP server and an extension don't stand in for each other
    r = c.delete(f"{NEXT}/extensions/linear", headers=james)
    assert r.status_code == 400 and "MCP server" in r.text
    assert c.delete(f"{NEXT}/mcp-servers/terse", headers=james).status_code == 404
    assert c.delete(f"{NEXT}/mcp-servers/linear", headers=james).status_code == 200
    assert "linear" not in extensions(c, james)
    assert c.delete(f"{NEXT}/mcp-servers/linear", headers=james).status_code == 404


def test_what_agents_are_given(catalogue):
    c, james, scene = catalogue["client"], catalogue["james"], catalogue["scene"]
    r = c.post(f"{NEXT}/agents/scene/extensions:grant", headers=scene, json={"name": "terse"})
    assert r.status_code == 403 and "people" in r.text
    r = c.post(f"{NEXT}/agents/scene/extensions:grant", headers=james, json={"name": "terse"})
    assert r.status_code == 200, r.text
    assert r.json()["extension"] == {"name": "terse", "kind": "KIND_BEHAVIOUR"}
    assert c.get(f"{NEXT}/agents/scene", headers=james).json()["agent"]["behaviors"] == [{"id": "terse"}]
    assert extensions(c, james)["terse"]["agents"][0]["id"].startswith("mem_")
    r = c.post(f"{NEXT}/agents/scene/extensions:grant", headers=james, json={"name": "claude.ai Gmail"})
    assert r.status_code == 200 and r.json()["extension"]["kind"] == "KIND_CONNECTOR", r.text
    assert c.get(f"{NEXT}/agents/scene", headers=james).json()["agent"]["mcpServers"] == ["claude.ai Gmail"]
    r = c.post(f"{NEXT}/agents/scene/extensions:revoke", headers=james, json={"name": "terse"})
    assert r.status_code == 200, r.text
    assert "behaviors" not in c.get(f"{NEXT}/agents/scene", headers=james).json()["agent"]
    assert c.post(f"{NEXT}/agents/scene/extensions:grant", headers=james, json={"name": "nothere"}).status_code == 404
    assert c.post(f"{NEXT}/agents/nobody/extensions:grant", headers=james, json={"name": "terse"}).status_code == 404
    r = c.post(f"{NEXT}/agents/scene/extensions:grant", headers=james, json={"name": "sheep"})
    assert r.status_code == 400 and "pm add sheep" in r.text            # a whole node's, not one agent's
    assert c.post(f"{NEXT}/agents/scene/extensions:grant", headers=james, json={"name": "a b"}).status_code == 422


def test_signing_in(catalogue, fake):  # noqa: F811
    c, james, scene = catalogue["client"], catalogue["james"], catalogue["scene"]
    assert c.post(f"{NEXT}/signIns", headers=scene, json={"extension": {"id": "github"}}).status_code == 403
    # GitHub's sign-in is the workspace's App install: none until the App is made
    r = c.post(f"{NEXT}/signIns", headers=james, json={"extension": {"id": "github"}})
    assert r.status_code == 503 and "no GitHub App" in r.text
    github_app.save(CONVERSION)
    r = c.post(f"{NEXT}/signIns", headers=james, json={"extension": {"id": "github"}})
    assert r.status_code == 201, r.text
    got = r.json()["signIn"]
    assert got["state"] == "STATE_OPEN" and "id" not in got
    assert got["url"].startswith("https://github.com/apps/message-board/installations/new?state=")
    # an MCP server's OAuth is signed in on a machine it's on: sheep is on none
    r = c.post(f"{NEXT}/signIns", headers=james, json={"extension": {"id": "sheep"}})
    assert r.status_code == 409 and "no machine" in r.text, r.text
    # one of an extension's accounts, on the one machine its nodes come down to
    r = c.post(f"{NEXT}/signIns", headers=james, json={"extension": {"id": "sheep"}, "form": "work"})
    assert r.status_code == 400 and "one machine" in r.text, r.text
    assert c.post(f"{NEXT}/signIns", headers=james, json={}).status_code == 422


def test_an_extension_brought_in_from_its_repo(gh):  # noqa: F811
    c, james = gh["client"], gh["james"]
    r = c.post(f"{NEXT}/extensions", headers=james, json={"repo": "pointman-ai/mb-rota"})
    assert r.status_code == 201, r.text
    ext = r.json()["extension"]
    assert (ext["id"], ext["version"], ext["kind"]) == ("rota", "0.6.0", "KIND_EXTENSION")
    assert ext["source"]["repo"] == "pointman-ai/mb-rota" and ext["source"]["tag"] == "v0.6.0"
    assert "rota" in {e["id"] for e in ok(c.get(f"{NEXT}/extensions", headers=james))["extensions"]}
    r = c.post(f"{NEXT}/extensions", headers=james, json={"repo": "pointman-ai/mb-rota", "tag": "v9.9.9"})
    assert r.status_code >= 400 and "v9.9.9" in r.text, r.text
    assert c.get("/v1/packages/rota/versions", headers=james).json()["versions"] == [
        {"version": "0.6.0", "state": "STATE_APPROVED"}]


def test_an_agent_asks_for_an_mcp_server_through_the_typed_route(env):  # noqa: F811
    c, james, mac, scene, conn, ch = setup(env)
    linear(c, james)
    url, where = f"{NEXT}/mcp-servers:ask", {"id": f"ch_{ch}"}
    r = c.post(url, headers=scene, json={"server": "linear", "why": "to file the bugs", "channel": where})
    assert r.status_code == 200, r.text
    assert r.json() == {"post": r.json()["post"], "server": "linear"}
    ask = ok(c.get(f"{NEXT}/posts", params={"channel": f"ch_{ch}"}, headers=james))["posts"][-1]
    [card] = [b["ask"] for b in ask["blocks"] if "ask" in b]
    assert ask["id"] == r.json()["post"]["id"] and card["choice"]["options"] == ["Allow linear", "Not now"]
    assert "@james" in text_of(ask) and "to file the bugs" in text_of(ask)
    # a claude.ai connector by its name, as its machine lists it
    c.post("/v1/node/health", json={"machine": "studio", "parts": [
        {"id": "mcp/claude.ai Google Drive", "kind": "mcp", "state": "ok"}]}, headers=mac)
    r = c.post(url, headers=scene, json={"server": "Google Drive", "why": "the contract templates", "channel": where})
    assert r.status_code == 200 and r.json()["server"] == "claude.ai Google Drive", r.text
    # only the workspace's servers, never the board; an agent's, not a person's
    for server, why in (("sentry", "has no MCP server called sentry"), ("pointman", "server:")):
        r = c.post(url, headers=scene, json={"server": server, "why": "x", "channel": where})
        assert r.status_code == 400 and why in r.json()["error"]["message"], (server, r.text)
    r = c.post(url, headers=app_token(env["data"], "james", "iphone"), json={"server": "linear", "why": "x",
                                                                            "channel": where})
    assert r.status_code == 403
    for body, field in (({"why": "x", "channel": where}, "server"), ({"server": "linear", "channel": where}, "why"),
                        ({"server": "linear", "why": "x"}, "channel")):
        r = c.post(url, headers=scene, json=body)
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == field, (body, r.text)


def test_a_community_dependency_names_its_repo():
    """One the catalogue doesn't have but the index lists: its repo, for `pointman add` to name (switchext, 20439
    [20464]); one the catalogue has gives none."""
    from messageboard.typed.extensions import dependency_pb
    listed = dependency_pb({"id": "notes", "kind": "node", "state": "not_in_catalogue", "action": "add",
                            "repo": "someone/pointman-notes"})
    assert listed.repo == "someone/pointman-notes" and listed.HasField("repo")
    assert not dependency_pb({"id": "notes", "kind": "node", "state": "ok"}).HasField("repo")
