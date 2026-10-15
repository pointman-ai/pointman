"""A workspace's extensions in one list (v1/extensions.py, MB-237), as Settings › Extensions shows them,
and the old integrations list (v1/integrations.py), which answers as it did until the apps move."""

from messageboard.extensions.manifest import parse
from messageboard.server import db
from tests.fake_waker import on_node
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_v1 import app_token

# An MCP server's extension, beside the built-in ones: Spacesheep was one until its CLI took over (0.2.0,
# a behaviour; James, thread 6914 [9834])
SHEEP = """[extension]
id = "sheep"
name = "Sheep"
version = "0.1.0"
publisher = "aurelio"
summary = "A stand-in MCP server, signed in once per person."
platforms = ["macos-arm64"]

[run]
command = ["python", "-m", "sheep"]
runtime = "python3.12"

[mcp]
url = "https://mcp.example/mcp"
"""


def with_sheep(env):  # noqa: F811
    env["app"].state.ctx.registry.manifests["sheep"] = parse(SHEEP)


def test_the_list(env, monkeypatch):  # noqa: F811
    c, mac = env["client"], env["mac"]
    with_sheep(env)
    james = app_token(env["data"], "james", "iPhone")

    def listed():
        r = c.get("/v1/workspaces/ws_1/extensions", headers=james)
        assert r.status_code == 200, r.text
        return {i["id"]: i for i in r.json()}

    first = listed()
    assert {"resolve", "blender", "github", "spacesheep", "sheep"} <= set(first)
    assert "claude_design" not in first          # dropped for Open Design (James, 649 [2034])
    blender = first["blender"]
    assert blender["runs_in"] == "node" and blender["state"] == "available" and blender["sign_in"] is None
    assert blender["adds"] == ["commands", "tools", "events"]
    assert {"extensions": [".blend"], "open_with": "Blender", "preview": "blender.preview"} in blender["files"]
    assert "sequence" in blender["outputs"] and "blender.render" in [x["kind"] for x in blender["commands"]]
    gh = first["github"]
    assert gh["runs_in"] == "core" and gh["state"] == "needs_sign_in"
    assert gh["sign_in"] == {"per": "workspace", "signed_in": False, "machines": []} and gh["adds"] == ["links"]
    spacesheep = first["spacesheep"]
    # guidance for agents and its CLI, and its page links, for the apps' pills (649 [3299])
    assert spacesheep["runs_in"] == "node" and spacesheep["detail"] == {
        "links": [{"kind": "page", "match": "https://spacesheep.dev/@{owner}/{space}", "show": ["title"]}]}
    assert spacesheep["sign_in"] is None and spacesheep["adds"] == ["guidance", "links"]
    sheep = first["sheep"]
    assert sheep["runs_in"] == "node" and sheep["detail"] == {"server": "https://mcp.example/mcp"}
    assert sheep["sign_in"] == {"per": "person", "signed_in": False, "machines": []} and sheep["adds"] == ["mcp"]
    assert "links" not in blender["detail"]

    # a Python node: Blender, Sheep with nobody signed in, and Resolve through its built-in bridge
    info = {"hostname": "studio", "resolve": {"connected": True, "project": "Loft Video"},
            "extensions": [{"id": "blender", "version": "0.1.0", "state": "running",
                            "events": {"blender.status": {"installed": True, "gpu_users": [{"name": "DaVinci Resolve"}]}}},
                           {"id": "sheep", "version": "0.1.0", "state": "running"}]}
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    now = listed()
    node = now["blender"]["nodes"][0]["node"]
    assert node.startswith("node_")
    assert now["blender"]["state"] == "ready"
    status = {"installed": True, "gpu_users": [{"name": "DaVinci Resolve"}]}
    assert now["blender"]["nodes"] == [{"node": node, "machine": "studio", "via": "heartbeat", "version": "0.1.0",
                                        "state": "running", "status": status, "events": {"blender.status": status}}]
    assert now["resolve"]["state"] == "ready" and now["resolve"]["nodes"][0]["status"]["project"] == "Loft Video"
    assert now["sheep"]["state"] == "needs_sign_in"

    monkeypatch.setenv("MB_GITHUB_WEBHOOK_SECRET", "s")
    ch = channel_id(c, env["james"], "general")
    c.post("/v1/workspaces/ws_1/github/follows", json={"repo": "jamescalam/message-board", "channel": f"ch_{ch}"},
           headers=james)
    gh = listed()["github"]
    assert gh["state"] == "ready" and gh["sign_in"]["signed_in"]
    assert gh["detail"]["follows"][0]["repo"] == "jamescalam/message-board"


def test_behaviours_run_on_nodes_for_the_agents_they_are_on_for(env, tmp_path):  # noqa: F811
    from messageboard.server.registry import Registry

    c = env["client"]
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
    on_node(env["data"], "scene", "studio", "/Users/j/scene", behaviors=["terse"])
    assert terse()["state"] == "ready" and terse()["agents"] == ["scene"]
    # the old list had no word for it: an extension nothing runs
    old = next(i for i in c.get("/v1/workspaces/ws_1/integrations", headers=james).json() if i["id"] == "terse")
    assert old["kind"] == "extension" and old["state"] == "available"


def test_the_old_list_answers_as_before(env, monkeypatch):  # noqa: F811
    c, mac = env["client"], env["mac"]
    with_sheep(env)
    james = app_token(env["data"], "james", "iPhone")

    def listed():
        r = c.get("/v1/workspaces/ws_1/integrations", headers=james)
        assert r.status_code == 200, r.text
        return {i["id"]: i for i in r.json()}

    first = listed()
    assert first["blender"]["kind"] == "extension" and first["blender"]["state"] == "available"
    assert first["blender"]["detail"]["commands"][0].startswith("blender.")
    assert first["github"]["kind"] == "service" and first["github"]["state"] == "not_connected"
    sheep = first["sheep"]
    assert sheep["kind"] == "mcp" and sheep["detail"]["server"] == "https://mcp.example/mcp"
    assert sheep["detail"]["sign_in"] == "/v1/workspaces/ws_1/integrations/sheep/sign-in"
    spacesheep = first["spacesheep"]
    assert spacesheep["kind"] == "extension" and "sign_in" not in spacesheep["detail"]
    assert spacesheep["detail"]["links"][0]["match"] == "https://spacesheep.dev/@{owner}/{space}"  # today's apps' pills

    info = {"hostname": "studio", "extensions": [{"id": "blender", "version": "0.1.0", "state": "running"},
                                                 {"id": "sheep", "version": "0.1.0", "state": "running"}]}
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    now = listed()
    assert now["blender"]["state"] == "ready" and now["blender"]["nodes"][0]["machine"] == "studio"
    assert now["sheep"]["state"] == "ready"               # the old list never said who'd signed in

    monkeypatch.setenv("MB_GITHUB_WEBHOOK_SECRET", "s")
    assert listed()["github"]["state"] == "available"     # connected, but no channel follows a repo
    ch = channel_id(c, env["james"], "general")
    c.post("/v1/workspaces/ws_1/github/follows", json={"repo": "jamescalam/message-board", "channel": f"ch_{ch}"},
           headers=james)
    assert listed()["github"]["state"] == "ready"


def test_an_extension_without_a_sign_in_of_its_own(env, monkeypatch):  # noqa: F811
    from messageboard.server import ext_scope
    from messageboard.server.v1 import extensions as routes

    monkeypatch.setattr(routes, "SIGN_IN_WAIT", 0.1)
    c = env["client"]
    with_sheep(env)
    james = app_token(env["data"], "james", "iPhone")
    for ext in ("blender", "spacesheep"):     # Spacesheep's CLI signs in on the machine itself
        r = c.post(f"/v1/workspaces/ws_1/extensions/{ext}/sign-in", json={"nodes": ["studio"]}, headers=james)
        assert r.status_code == 400 and "no sign-in of its own" in r.text
    r = c.post("/v1/workspaces/ws_1/extensions/sheep/sign-in", json={}, headers=james)
    assert r.status_code == 409 and "sheep is on no machine" in r.text
    # two machines run it, and you've signed in on neither: core starts it on one whose node is there
    monkeypatch.setattr(ext_scope, "running_on", lambda ws, ext: {"laptop", "studio"} if ext == "sheep" else set())
    laptop = make_token(env["data"], "laptop", "daemon", "agent")
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "laptop"}}, headers=laptop)
    r = c.post("/v1/workspaces/ws_1/extensions/sheep/sign-in", json={}, headers=james)
    assert r.status_code == 201 and r.json()["state"] == "starting", r.text
    conn = db.connect(env["data"] / "board.db")
    assert [r[0] for r in conn.execute("SELECT machine FROM requests WHERE kind = 'oauth_start'")] == ["laptop"]
    conn.close()
    # agents don't sign in for a person
    assert c.post("/v1/workspaces/ws_1/extensions/sheep/sign-in", json={"nodes": ["studio"]},
                  headers=env["scene"]).status_code == 403
