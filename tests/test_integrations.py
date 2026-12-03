"""A workspace's extensions in one list (v1/extensions.py, MB-237; ListExtensions), as Settings › Extensions shows
them. The old integrations list (v1/integrations.py) went with today's /v1 at the switch (TYPES-12): what it said is
read here through ListExtensions."""

from messageboard.server import db, names
from tests.conftest import put_in_catalogue
from tests.fake_waker import on_node
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_sign_ins import start
from tests.test_v1 import app_token, machine_ref as machine, ok

WS = "/v1/workspaces/ws_1"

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
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": SHEEP})
    names.machine_number(db.connect(env["data"] / "board.db"), "studio")   # (a node's report makes it, TYPES-19)


def listed(c, who) -> dict:
    """The workspace's extensions by id (ListExtensions), each with its agents' handles (from Linked)."""
    got = ok(c.get(f"{WS}/extensions", headers=who))
    handles = {m["id"]: m["handle"] for m in got.get("linked", {}).get("members", [])}
    return {e["id"]: {**e, "agents": [handles[a["id"]] for a in e.get("agents", [])]}
            for e in got["extensions"]}


def test_the_list(env, monkeypatch):  # noqa: F811
    c, mac = env["client"], env["mac"]
    with_sheep(env)
    james = app_token(env["data"], "james", "iPhone")

    first = listed(c, james)
    assert {"resolve", "blender", "github", "spacesheep", "sheep"} <= set(first)
    assert "claude_design" not in first          # dropped for Open Design (James, 649 [2034])
    blender = first["blender"]
    assert blender["runsIn"] == "RUNS_IN_NODE" and blender["state"] == "STATE_AVAILABLE" and "signIn" not in blender
    assert blender["kind"] == "KIND_EXTENSION" and blender["adds"] == ["ADDS_COMMANDS", "ADDS_TOOLS", "ADDS_EVENTS"]
    assert {"extensions": [".blend"], "openWith": "Blender", "preview": "blender.preview"} in blender["files"]
    assert "sequence" in blender["outputs"] and "blender.render" in [x["kind"] for x in blender["commands"]]
    gh = first["github"]
    assert gh["runsIn"] == "RUNS_IN_CORE" and gh["state"] == "STATE_NEEDS_SIGN_IN"
    assert gh["signIn"] == {"per": "PER_WORKSPACE"} and gh["adds"] == ["ADDS_LINKS"]   # signed in on no machine
    assert not gh["github"].get("connected")                                             # GitHub not connected
    spacesheep = first["spacesheep"]
    # guidance for agents and its CLI, and its page links, for the apps' pills (649 [3299])
    assert spacesheep["runsIn"] == "RUNS_IN_NODE" and spacesheep["links"] == [
        {"kind": "page", "match": "https://spacesheep.dev/@{owner}/{space}", "show": ["PART_TITLE"]}]
    assert "signIn" not in spacesheep and spacesheep["adds"] == ["ADDS_GUIDANCE", "ADDS_LINKS"]
    sheep = first["sheep"]
    assert sheep["runsIn"] == "RUNS_IN_NODE" and "links" not in sheep
    assert sheep["mcpServer"] == {"name": {"id": "sheep"}, "transport": "TRANSPORT_HTTP",       # the server it serves
                                  "url": "https://mcp.example/mcp"}
    assert sheep["signIn"] == {"per": "PER_PERSON"} and sheep["adds"] == ["ADDS_MCP"]       # each person's own
    assert "links" not in blender

    # a Python node: Blender, Sheep with nobody signed in, and Resolve through its built-in bridge
    info = {"hostname": "studio", "resolve": {"connected": True, "project": "Loft Video"},
            "extensions": [{"id": "blender", "version": "0.1.0", "state": "running",
                            "events": {"blender.status": {"installed": True, "gpu_users": [{"name": "DaVinci Resolve"}]}}},
                           {"id": "sheep", "version": "0.1.0", "state": "running"}]}
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    now = listed(c, james)
    node = now["blender"]["nodes"][0]["node"]["id"]
    assert node.startswith("node_")
    assert now["blender"]["state"] == "STATE_READY"
    status = {"installed": True, "gpu_users": [{"name": "DaVinci Resolve"}]}
    [on] = now["blender"]["nodes"]
    assert on["machine"]["name"] == "studio"                # its id too once core has heard of it (TYPES-19)
    assert {k: v for k, v in on.items() if k != "machine"} == {"node": {"id": node}, "via": "VIA_HEARTBEAT",
                                                                "version": "0.1.0", "state": "running",
                                                                "status": status, "events": {"blender.status": status}}
    assert now["resolve"]["state"] == "STATE_READY" and now["resolve"]["nodes"][0]["status"]["project"] == "Loft Video"
    assert now["sheep"]["state"] == "STATE_NEEDS_SIGN_IN" and now["sheep"]["nodes"][0]["machine"]["name"] == "studio"

    monkeypatch.setenv("MB_GITHUB_WEBHOOK_SECRET", "s")
    assert listed(c, james)["github"]["github"]["connected"]
    ch = channel_id(c, env["james"], "general")
    ok(c.post(f"{WS}/github/follows", json={"follow": {"repo": "jamescalam/message-board",
                                                         "channel": {"id": f"ch_{ch}"}}}, headers=james), 201)
    gh = listed(c, james)["github"]
    assert gh["state"] == "STATE_READY" and gh["signIn"]["signedIn"]
    assert gh["github"]["follows"][0]["repo"] == "jamescalam/message-board"


def test_an_mcp_extensions_entry_names_its_server(env):  # noqa: F811
    """An extension that serves an MCP server (its [mcp]) says where, as today's detail.server did (92e1df2a)."""
    with_sheep(env)
    sheep = listed(env["client"], app_token(env["data"], "james", "iPhone"))["sheep"]
    assert (sheep["kind"], sheep["mcpServer"]["url"], sheep["mcpServer"]["transport"]) == (
        "KIND_EXTENSION", "https://mcp.example/mcp", "TRANSPORT_HTTP")


def test_behaviours_run_on_nodes_for_the_agents_they_are_on_for(env):  # noqa: F811
    c = env["client"]
    james = app_token(env["data"], "james", "iPhone")
    put_in_catalogue(env["data"] / "board.db", {"SKILL.md": "Say less.\n", "extension.toml": (
        '[extension]\nid = "terse"\nname = "Terse"\nversion = "0.1.0"\npublisher = "aurelio"\n'
        'summary = "Short answers."\n\n[behavior]\n')})

    def terse() -> dict:
        return listed(c, james)["terse"]

    assert terse()["runsIn"] == "RUNS_IN_NODE" and terse()["state"] == "STATE_AVAILABLE" and terse()["agents"] == []
    assert terse()["kind"] == "KIND_BEHAVIOUR" and terse()["adds"] == ["ADDS_GUIDANCE"]
    on_node(env["data"], "scene", "studio", "/Users/j/scene", behaviors=["terse"])
    assert terse()["state"] == "STATE_READY" and terse()["agents"] == ["scene"]


def test_a_configuration_is_ready_once_a_node_has_it(env):  # noqa: F811
    """EXT-211: only settings and a Settings page (Ambient); a [behavior] beside them still adds its guidance."""
    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    page = ('\n[settings]\ntype = "object"\n[settings.properties.movie]\ntype = "string"\n\n'
            '[settings_page]\nkeys = ["movie"]\n')
    for ext, extra in {"ambient": '\n[behavior]\n', "plain": ""}.items():
        put_in_catalogue(env["data"] / "board.db", {"SKILL.md": "Hi.\n", "extension.toml": (
            f'[extension]\nid = "{ext}"\nname = "{ext}"\nversion = "0.1.0"\npublisher = "aurelio"\n'
            f'summary = "A movie."\n{extra}{page}')})
    before = listed(c, james)
    assert [before[e].get("adds") for e in ("ambient", "plain")] == [["ADDS_GUIDANCE"], None]
    for e in ("ambient", "plain"):
        assert (before[e]["kind"], before[e]["runsIn"], before[e]["state"]) == (
            "KIND_CONFIGURATION", "RUNS_IN_NODE", "STATE_AVAILABLE")
    info = {"hostname": "studio", "extensions": [{"id": e, "version": "0.1.0", "state": "installed"}
                                                 for e in ("ambient", "plain")]}
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    now = listed(c, james)
    assert [now[e]["state"] for e in ("ambient", "plain")] == ["STATE_READY"] * 2     # no agent has it on


def test_an_extension_without_a_sign_in_of_its_own(env, monkeypatch):  # noqa: F811
    from messageboard.server import ext_scope
    from messageboard.server.v1 import extensions as routes

    monkeypatch.setattr(routes, "SIGN_IN_WAIT", 0.1)
    c = env["client"]
    with_sheep(env)
    machine(env, "studio")                    # as core has heard of it (TYPES-19), so a sign-in can name it
    james = app_token(env["data"], "james", "iPhone")
    for ext in ("blender", "spacesheep"):     # Spacesheep's CLI signs in on the machine itself
        r = start(c, james, ext, ["studio"])
        assert r.status_code == 400 and "no sign-in of its own" in r.text
    r = start(c, james, "sheep")
    assert r.status_code == 409 and "sheep is on no machine" in r.text
    # two machines run it, and you've signed in on neither: core starts it on one whose node is there
    monkeypatch.setattr(ext_scope, "running_on", lambda ws, ext: {"laptop", "studio"} if ext == "sheep" else set())
    machine(env, "laptop")                    # as its node's report of what it runs made it
    laptop = make_token(env["data"], "laptop", "daemon", "agent")
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "laptop"}}, headers=laptop)
    r = start(c, james, "sheep")
    assert r.status_code == 201 and r.json()["signIn"]["state"] == "STATE_STARTING", r.text
    conn = db.connect(env["data"] / "board.db")
    assert [r[0] for r in conn.execute(f"SELECT {names.machine_named('machine_id')} FROM requests WHERE kind = 'oauth_start'")] == ["laptop"]
    conn.close()
    # agents don't sign in for a person
    assert start(c, env["scene"], "sheep", ["studio"]).status_code == 403
