"""An agent's own extensions from a thread or a terminal (James, thread 2484 [3458]): `/agent <name>
add|remove <extension>` puts a behaviour on its list or grants it an MCP server, and `pointman agent`
does the same unposted. Owners and admins only; anything for a whole node is pointed at `pointman add`."""

import shutil
from pathlib import Path

import pytest

from messageboard.server.registry import Registry
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_v1 import app_token

BUILT_IN = Path(__file__).resolve().parents[1] / "extensions"


@pytest.fixture
def catalogue(env, tmp_path):  # noqa: F811
    """Core's Spacesheep and Blender, and a behaviour, terse."""
    folder = tmp_path / "extensions"
    for i in ("spacesheep", "blender"):
        shutil.copytree(BUILT_IN / i, folder / i)
    (folder / "terse").mkdir(parents=True)
    (folder / "terse" / "SKILL.md").write_text("Say less.\n")
    (folder / "terse" / "extension.toml").write_text(
        '[extension]\nid = "terse"\nname = "Terse"\nversion = "0.1.0"\npublisher = "aurelio"\n'
        'summary = "Short answers."\n\n[behavior]\n')
    registry = Registry(folder)
    env["app"].state.ctx.registry = registry
    next(r.app for r in env["app"].routes if getattr(r, "path", "") == "/v1").state.ctx.registry = registry
    return env


def settings(c, who, handle):
    a = c.get(f"/v1/workspaces/ws_1/agents/{handle}", headers=who).json()
    return a["behaviors"], a["mcp_servers"]


def test_in_a_thread(catalogue):
    c, james = catalogue["client"], app_token(catalogue["data"], "james", "iPhone")
    general = channel_id(c, catalogue["james"], "general")
    root = c.post(f"/v1/workspaces/ws_1/channels/ch_{general}/threads", json={"title": "Scene", "text": "hi"}, headers=james).json()
    thr = root["id"]

    def post(text, who=james):
        return c.post(f"/v1/workspaces/ws_1/threads/{thr}/posts", json={"text": text}, headers=who)

    r = post("/agent scene add terse")
    assert r.status_code == 201, r.text
    assert r.json()["text"].startswith("🧩 **scene** has terse now")
    assert "@scene" not in r.json()["text"]                       # a note, not a mention: nothing wakes
    r = post("/agent scene add spacesheep")
    assert "MCP server" in r.json()["text"]
    assert settings(c, james, "scene") == (["terse"], ["spacesheep"])
    assert "already has" in post("/agent scene add terse").json()["text"]
    assert post("/agent scene remove terse").json()["text"].startswith("🧩 **scene** no longer has terse")
    assert settings(c, james, "scene") == ([], ["spacesheep"])
    listed = post("/agent scene").json()["text"]
    assert "behaviours: none" in listed and "MCP servers: spacesheep" in listed
    # for a whole node, not one agent; unknown; bad usage; nobody's agent
    assert "pointman add blender" in post("/agent scene add blender").json()["error"]["message"]
    assert post("/agent scene add nope").status_code == 400
    assert post("/agent scene frob terse").status_code == 400
    assert post("/agent ghost add terse").status_code == 400
    # an agent, or a member who isn't an owner or admin, can't
    assert post("/agent scene add terse", catalogue["scene"]).status_code == 400
    olive = make_token(catalogue["data"], "olive", "member", "human")
    assert post("/agent scene add terse", olive).status_code in (400, 403)
    audit = [a["action"] for a in c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"]]
    assert "agent.mcp_grant" in audit and "agent.extension" in audit


def test_the_menu_and_the_terminal(catalogue, monkeypatch, capsys):
    import types

    from fastapi.testclient import TestClient

    from messageboard import cli
    from messageboard.agent import config

    c, james = catalogue["client"], app_token(catalogue["data"], "james", "iPhone")
    menu = {x["name"]: x for x in c.get("/v1/workspaces/ws_1/commands", headers=james).json()}
    agent = menu["agent"]
    assert not agent["private"] and "scene" in agent["args"][0]["choices"]
    assert agent["args"][2]["choices"] == ["spacesheep", "terse"]                    # an agent's own only
    assert "agent" not in {x["name"] for x in c.get("/v1/workspaces/ws_1/commands", headers=catalogue["scene"]).json()}

    real = cli.RemoteAdmin
    monkeypatch.setattr(config, "load", lambda *a, **k: types.SimpleNamespace(server="http://testserver", admin_token="t"))
    monkeypatch.setattr(cli, "RemoteAdmin", lambda server, token: real(server, "", http=TestClient(catalogue["app"], headers=james)))
    cli.main(["agent", "scene", "add", "terse"])
    assert capsys.readouterr().out.strip() == "scene has terse now: its node adds its guidance to every run it starts for it."
    cli.main(["agent", "scene"])
    assert "behaviours: terse" in capsys.readouterr().out
    with pytest.raises(SystemExit, match="pointman agent <name>"):
        cli.main(["agent", "scene", "frob"])
    assert settings(c, james, "scene")[0] == ["terse"]
