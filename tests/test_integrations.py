"""A workspace's extensions in one list (v1/extensions.py, MB-237), as Settings › Extensions shows them,
and the old integrations list (v1/integrations.py), which answers as it did until the apps move."""

from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_v1 import app_token


def test_the_list(env, monkeypatch):  # noqa: F811
    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")

    def listed():
        r = c.get("/v1/workspaces/ws_1/extensions", headers=james)
        assert r.status_code == 200, r.text
        return {i["id"]: i for i in r.json()}

    first = listed()
    assert {"resolve", "blender", "github", "spacesheep"} <= set(first)
    assert "claude_design" not in first          # dropped for Open Design (James, 649 [2034])
    blender = first["blender"]
    assert blender["runs_in"] == "node" and blender["state"] == "available" and blender["sign_in"] is None
    assert blender["adds"] == ["commands", "tools", "events"]
    assert {"extensions": [".blend"], "open_with": "Blender", "preview": "blender.preview"} in blender["files"]
    assert "sequence" in blender["outputs"] and "blender.render" in [x["kind"] for x in blender["commands"]]
    gh = first["github"]
    assert gh["runs_in"] == "core" and gh["state"] == "needs_sign_in"
    assert gh["sign_in"] == {"per": "workspace", "signed_in": False, "machines": []} and gh["adds"] == ["links"]
    sheep = first["spacesheep"]
    # its page links, for the apps' pills (649 [3299])
    assert sheep["runs_in"] == "node" and sheep["detail"] == {
        "server": "https://mcp.spacesheep.dev/mcp",
        "links": [{"kind": "page", "match": "https://spacesheep.dev/@{owner}/{space}", "show": ["title"]}]}
    assert sheep["sign_in"] == {"per": "person", "signed_in": False, "machines": []} and sheep["adds"] == ["mcp", "links"]
    assert "links" not in blender["detail"]

    # a Python node: Blender, Spacesheep with nobody signed in, and Resolve through its built-in bridge
    info = {"hostname": "studio", "resolve": {"connected": True, "project": "Loft Video"},
            "extensions": [{"id": "blender", "version": "0.1.0", "state": "running",
                            "events": {"blender.status": {"installed": True, "gpu_users": [{"name": "DaVinci Resolve"}]}}},
                           {"id": "spacesheep", "version": "0.1.0", "state": "running"}]}
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    now = listed()
    node = now["blender"]["nodes"][0]["node"]
    assert node.startswith("node_")
    assert now["blender"]["state"] == "ready"
    assert now["blender"]["nodes"] == [{"node": node, "machine": "studio", "via": "heartbeat", "version": "0.1.0",
                                        "state": "running", "status": {"installed": True,
                                                                       "gpu_users": [{"name": "DaVinci Resolve"}]}}]
    assert now["resolve"]["state"] == "ready" and now["resolve"]["nodes"][0]["status"]["project"] == "Loft Video"
    assert now["spacesheep"]["state"] == "needs_sign_in"

    monkeypatch.setenv("MB_GITHUB_WEBHOOK_SECRET", "s")
    ch = channel_id(c, env["james"], "general")
    c.post("/v1/workspaces/ws_1/github/follows", json={"repo": "jamescalam/message-board", "channel": f"ch_{ch}"},
           headers=james)
    gh = listed()["github"]
    assert gh["state"] == "ready" and gh["sign_in"]["signed_in"]
    assert gh["detail"]["follows"][0]["repo"] == "jamescalam/message-board"


def test_behaviours_run_on_nodes_for_the_agents_they_are_on_for(env, tmp_path):  # noqa: F811
    from messageboard.server.registry import Registry

    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    folder = tmp_path / "extensions" / "terse"
    folder.mkdir(parents=True)
    (folder / "SKILL.md").write_text("Say less.\n")
    (folder / "extension.toml").write_text('[extension]\nid = "terse"\nname = "Terse"\nversion = "0.1.0"\n'
                                           'publisher = "aurelio"\nsummary = "Short answers."\n\n[behavior]\n')
    registry = Registry(tmp_path / "extensions")
    env["app"].state.ctx.registry = registry
    next(r.app for r in env["app"].routes if getattr(r, "path", "") == "/v1").state.ctx.registry = registry

    def terse() -> dict:
        return next(i for i in c.get("/v1/workspaces/ws_1/extensions", headers=james).json() if i["id"] == "terse")

    assert terse()["runs_in"] == "node" and terse()["state"] == "available" and terse()["agents"] == []
    assert terse()["adds"] == ["guidance"]
    c.put("/api/wake/agents", json={"handles": ["scene"], "machine": "studio", "agents": [
        {"handle": "scene", "dir": "/Users/j/scene", "type": "claude", "behaviors": ["terse"]}]}, headers=mac)
    assert terse()["state"] == "ready" and terse()["agents"] == ["scene"]
    # the old list had no word for it: an extension nothing runs
    old = next(i for i in c.get("/v1/workspaces/ws_1/integrations", headers=james).json() if i["id"] == "terse")
    assert old["kind"] == "extension" and old["state"] == "available"


def test_the_old_list_answers_as_before(env, monkeypatch):  # noqa: F811
    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")

    def listed():
        r = c.get("/v1/workspaces/ws_1/integrations", headers=james)
        assert r.status_code == 200, r.text
        return {i["id"]: i for i in r.json()}

    first = listed()
    assert first["blender"]["kind"] == "extension" and first["blender"]["state"] == "available"
    assert first["blender"]["detail"]["commands"][0].startswith("blender.")
    assert first["github"]["kind"] == "service" and first["github"]["state"] == "not_connected"
    sheep = first["spacesheep"]
    assert sheep["kind"] == "mcp" and sheep["detail"]["server"] == "https://mcp.spacesheep.dev/mcp"
    assert sheep["detail"]["sign_in"] == "/v1/workspaces/ws_1/integrations/spacesheep/sign-in"
    assert sheep["detail"]["links"][0]["match"] == "https://spacesheep.dev/@{owner}/{space}"     # today's apps' pills

    info = {"hostname": "studio", "extensions": [{"id": "blender", "version": "0.1.0", "state": "running"},
                                                 {"id": "spacesheep", "version": "0.1.0", "state": "running"}]}
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    now = listed()
    assert now["blender"]["state"] == "ready" and now["blender"]["nodes"][0]["machine"] == "studio"
    assert now["spacesheep"]["state"] == "ready"          # the old list never said who'd signed in

    monkeypatch.setenv("MB_GITHUB_WEBHOOK_SECRET", "s")
    assert listed()["github"]["state"] == "available"     # connected, but no channel follows a repo
    ch = channel_id(c, env["james"], "general")
    c.post("/v1/workspaces/ws_1/github/follows", json={"repo": "jamescalam/message-board", "channel": f"ch_{ch}"},
           headers=james)
    assert listed()["github"]["state"] == "ready"


def test_an_extension_without_a_sign_in_of_its_own(env):  # noqa: F811
    c = env["client"]
    james = app_token(env["data"], "james", "iPhone")
    r = c.post("/v1/workspaces/ws_1/extensions/blender/sign-in", json={"machine": "studio"}, headers=james)
    assert r.status_code == 400 and "no sign-in of its own" in r.text
    r = c.post("/v1/workspaces/ws_1/extensions/spacesheep/sign-in", json={}, headers=james)
    assert r.status_code == 409 and "no machine runs spacesheep" in r.text
    # two machines run it and you've signed in on neither: say which
    laptop = make_token(env["data"], "laptop", "daemon", "agent")
    for name, node in (("studio", env["mac"]), ("laptop", laptop)):
        c.post("/api/agent/heartbeat", json={"info": {"hostname": name, "extensions": [
            {"id": "spacesheep", "version": "0.1.0", "state": "running"}]}}, headers=node)
    r = c.post("/v1/workspaces/ws_1/extensions/spacesheep/sign-in", json={}, headers=james)
    assert r.status_code == 400 and "runs on laptop, studio; say which" in r.text
    # agents don't sign in for a person
    assert c.post("/v1/workspaces/ws_1/extensions/spacesheep/sign-in", json={"machine": "studio"},
                  headers=env["scene"]).status_code == 403


def test_pointman_list_all_is_the_one_list(env, monkeypatch, capsys):  # noqa: F811
    """MB-238 (gtm, thread 2650 [3288]): `pointman integrations` folds into `pointman list --all`: every
    extension, where it runs and whether it's ready, read with the node's own token (no admin token).
    `list --node` reads another node's the same way."""
    import types

    from fastapi.testclient import TestClient

    from messageboard import cli
    from messageboard.agent import config

    c, mac = env["client"], env["mac"]
    info = {"hostname": "studio", "extensions": [{"id": "blender", "version": "0.1.0", "state": "running"}]}
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)

    class Core:
        def __enter__(self):
            return TestClient(env["app"], headers=mac)

        def __exit__(self, *exc):
            return False

    monkeypatch.setattr(config, "load", lambda *a, **k: types.SimpleNamespace(name="laptop", server="x", token="t"))
    monkeypatch.setattr(cli, "_core", lambda cfg: Core())
    cli.main(["list", "--all"])
    every = capsys.readouterr().out
    assert f"{'Blender':<20} {'node':<10} ready" in every and "on studio: running (0.1.0)" in every
    assert f"{'github':<20} {'core':<10}" in every.lower()
    cli.main(["integrations"])                                   # the old name
    assert capsys.readouterr().out == every
    cli.main(["list", "--node", "studio"])
    assert capsys.readouterr().out.split() == ["blender", "0.1.0", "running"]
