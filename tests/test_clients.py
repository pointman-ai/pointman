"""Clients are extensions (James, thread 10399 [10869]: "I don't see why we would have an allow list … the clients
should be treated as extensions, so `pm add codex` should be all we need there"): claude, codex and gemini are
catalogue entries of kind `client`, each node says which it has installed (the stream's `clients`), and core refuses
a spawn or holds a wake for one its node hasn't got, saying `pm add <client> --nodes <machine>`. The node's half (npm
into its own folder, the person's own install left alone) is node/src/clients.rs and node/tests/clients.rs."""

import time

import pytest

from messageboard.extensions import manifest
from messageboard.server import db, spawning, unheard, waking
from tests.fake_ext_node import stream_node
from tests.fake_waker import FakeNode
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_v1 import app_token

KINDS = ["extension.install", "extension.remove"]


@pytest.fixture(autouse=True)
def stream_on(monkeypatch):
    """Nodes are on the stream (set before env makes core)."""
    monkeypatch.setenv("MB_STREAM", "1")


def entry(c, h, ext: str) -> dict:
    return next(i for i in c.get("/v1/workspaces/ws_1/extensions", headers=h).json() if i["id"] == ext)


def test_an_extensions_kind_stays_open_in_the_spec(env):  # noqa: F811
    """A plain string, never an enum (loupe, thread 10873 [11045]): an app's generated client then reads a kind added
    after it was built, and shows it as a plain row rather than failing the whole list."""
    kind = env["client"].get("/v1/openapi.json").json()["components"]["schemas"]["WorkspaceExtensionOut"]["properties"]["kind"]
    assert kind["type"] == "string" and "enum" not in kind, kind
    for known in ("extension", "behaviour", "mcp", "client"):
        assert known in kind["description"], known


def test_a_client_is_its_npm_package_only():
    m = manifest.parse('[extension]\nid = "codex"\nname = "Codex CLI"\nversion = "0.1.0"\npublisher = "aurelio"\n'
                       'summary = "s"\n[client]\nnpm = "@openai/codex"\n')
    assert m.client.npm == "@openai/codex" and not m.service, "installed on nodes, not run in core"
    with pytest.raises(manifest.ManifestError, match="npm package only"):
        manifest.parse('[extension]\nid = "codex"\nname = "C"\nversion = "0.1.0"\npublisher = "aurelio"\n'
                       'summary = "s"\n[client]\nnpm = "@openai/codex"\n[behavior]\n')
    with pytest.raises(manifest.ManifestError, match="client.npm"):
        manifest.parse('[extension]\nid = "codex"\nname = "C"\nversion = "0.1.0"\npublisher = "aurelio"\n'
                       'summary = "s"\n[client]\nnpm = "codex; rm -rf ~"\n')


def test_clients_are_in_the_catalogue_and_each_node_says_which_it_has(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE tokens SET kind = 'node' WHERE name = 'mac'")
    assert {"claude", "codex", "gemini"} <= {e["id"] for e in c.get("/v1/extensions", headers=mac).json()}
    codex = entry(c, james, "codex")
    assert (codex["kind"], codex["name"], codex["runs_in"], codex["state"], codex["version"], codex["nodes"],
            codex["detail"]) == ("client", "Codex CLI", "node", "available", "", [], {"npm": "@openai/codex"})
    # nothing to download: each node installs it from npm
    r = c.get("/v1/extensions/codex/package", headers=mac)
    assert r.status_code == 400 and "pm add codex" in r.text
    # nor is one agent given it: it's for whole nodes
    r = c.put("/v1/workspaces/ws_1/extensions/codex/agents/scene", headers=james)
    assert r.status_code == 400 and "`pm add codex`" in r.text

    have = [{"id": "claude", "version": "", "how": "cask"}, {"id": "codex", "version": "0.154.0", "how": "pointman"}]
    with stream_node(c, mac, node="studio", machine="studio", kinds=KINDS, clients=have) as n:
        claude, codex = entry(c, james, "claude"), entry(c, james, "codex")
        assert claude["state"] == "ready"
        assert [(x["machine"], x["state"], x["version"], x["status"]) for x in claude["nodes"]] == \
            [("studio", "installed", None, {"how": "cask"})]
        assert (codex["nodes"][0]["version"], codex["nodes"][0]["status"]) == ("0.154.0", {"how": "pointman"})
        assert codex["scope"] == ["studio"], "where it is, before anyone adds it"
        assert entry(c, james, "gemini")["state"] == "available"
        # `pm add gemini --nodes studio`: a job with only its name (npm's newest, no version, no package)
        r = c.post("/v1/workspaces/ws_1/extensions/gemini/install", json={"nodes": ["studio"]}, headers=james)
        assert r.status_code == 202
        cmd = n.command()
        assert (cmd["kind"], cmd["params"]) == ("extension.install", {"id": "gemini"})
        n.report(cmd["id"], "done", "Gemini CLI 0.62.0 installed on studio, in ~/.local/share/message-board/clients/gemini")
        # `pm remove codex`: a job for each node that has it
        r = c.post("/v1/workspaces/ws_1/extensions/codex/uninstall", json={}, headers=james)
        assert r.status_code == 202 and [j["machine"] for j in r.json()["jobs"]] == ["studio"]
        cmd = n.command()
        assert (cmd["kind"], cmd["params"]["id"]) == ("extension.remove", "codex")
        n.report(cmd["id"], "done", "Codex CLI is gone from studio")

    # `pm add codex`: every node, so one that connects without it is sent the install, and one that has it isn't
    r = c.post("/v1/workspaces/ws_1/extensions/codex/install", json={}, headers=james)
    assert r.status_code == 202 and r.json()["scope"] == "all"
    installs = lambda: [r[0] for r in conn.execute(  # noqa: E731
        f"SELECT machine FROM requests WHERE kind = 'extension.install' AND {db.json_text('params', 'id')} = 'codex'")]
    with stream_node(c, mac, node="studio", machine="studio", kinds=KINDS, clients=have):
        pass
    assert installs() == []
    with stream_node(c, mac, node="studio", machine="studio", kinds=KINDS, clients=have[:1]) as n:
        cmd = n.command()
        assert (cmd["kind"], cmd["params"]) == ("extension.install", {"id": "codex"})
    assert installs() == ["studio"]


@pytest.fixture
def studio(tmp_path, monkeypatch):
    """Core with studio known (a session reported from it) and a thread to /spawn in; its node joins in the test."""
    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app

    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_CORE_WAKES", "1")
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "agent")
        james = make_token(tmp_path, "james", "member", "human")
        c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
            {"session_id": "S1", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]})
        general = channel_id(c, james, "general")
        tid = c.post(f"/api/channels/{general}/threads", json={"title": "Agents", "body": "More hands"},
                     headers=james).json()["id"]
        yield {"c": c, "mac": mac, "james": james, "tid": tid, "data": tmp_path}


def test_a_spawn_for_a_client_its_node_hasnt_got_is_refused_with_pm_add(studio):
    c, james, mac, tid, data = studio["c"], studio["james"], studio["mac"], studio["tid"], studio["data"]
    with FakeNode(c, mac, data, clients=["claude"]) as node:
        r = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex studio"}, headers=james)
        assert r.status_code == 400
        assert r.json()["detail"] == \
            "studio doesn't have Codex CLI: `pm add codex --nodes studio` installs it, then spawn again"
        assert not any(m["handle"] == "thumbs" for m in c.get("/api/members", headers=james).json()), "no member"
        # once it's there (`pm add codex`: the node's update says so), the same spawn goes through
        node.say_clients(["claude", "codex"])
        deadline = time.time() + 5
        while time.time() < deadline and spawning.missing_client("studio", "codex"):
            time.sleep(0.05)
        post = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex studio"}, headers=james)
        assert post.status_code < 300 and post.json()["body"].startswith("⏳ Spawning **thumbs**: Codex CLI on studio")
        assert node.take("spawn")["params"]["type"] == "codex"
    # a node that hasn't said which it has decides itself
    with FakeNode(c, mac, data):
        post = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn scout gemini studio"}, headers=james)
        assert post.status_code < 300, post.text


def test_an_agent_whose_client_isnt_there_is_held_and_the_thread_is_told(monkeypatch):
    """Not woken (its posts wait in its inbox), and not shown as waking; a mention of it says why, with the fix."""
    agents = [{"handle": "render", "machine": "nixos", "client": "codex", "resident": True},
              {"handle": "scene", "machine": "nixos", "client": None, "resident": True}]
    kinds = lambda m: {"agent.wake", waking.RUNS}  # noqa: E731
    monkeypatch.setattr(spawning, "stream_clients", lambda m: {"claude"})
    assert sorted(waking.core_woken(agents, kinds)) == ["scene"], "claude is the default client"
    monkeypatch.setattr(spawning, "stream_clients", lambda m: {"claude", "codex"})
    assert sorted(waking.core_woken(agents, kinds)) == ["render", "scene"]
    monkeypatch.setattr(spawning, "stream_clients", lambda m: None)          # a node from before: it decides
    assert sorted(waking.core_woken(agents, kinds)) == ["render", "scene"]

    monkeypatch.setattr(spawning, "stream_clients", lambda m: {"claude"})
    registered = {a["handle"]: a for a in agents}
    render = {"handle": "render", "despawned_at": None, "channel_until": None, "machine": "nixos", "last_seen": 1}
    assert unheard.reason(render, registered, set(waking.core_woken(agents, kinds)), time.time()) == (
        "no_client", "`@render` runs on Codex CLI, which nixos doesn't have: `pm add codex --nodes nixos` installs it, "
                     "and it hears this then.")


def test_a_node_that_installs_clients_itself_gets_the_spawn(studio):
    """A node that takes client.install installs a client it lacks before the spawn goes on (James, thread 13661
    [14115], [14116]: spawning or moving an agent installs its client; none is preinstalled), so core lets the spawn
    through to it; one that doesn't is refused as before."""
    from tests.fake_waker import KINDS as NODE_KINDS

    c, james, mac, tid, data = studio["c"], studio["james"], studio["mac"], studio["tid"], studio["data"]
    with FakeNode(c, mac, data, kinds=[*NODE_KINDS, spawning.CLIENT_INSTALL], clients=[]) as node:
        assert spawning.missing_client("studio", "codex") is None
        post = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex studio"}, headers=james)
        assert post.status_code < 300 and post.json()["body"].startswith("⏳ Spawning **thumbs**: Codex CLI on studio")
        assert node.take("spawn")["params"]["type"] == "codex"
    with FakeNode(c, mac, data, clients=[]):
        r = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn scout codex studio"}, headers=james)
        assert r.status_code == 400 and r.json()["detail"].startswith("studio doesn't have Codex CLI")


def test_an_agent_whose_node_installs_its_client_is_woken_and_no_note_says_otherwise(monkeypatch):
    """Woken, so its node installs the client and runs it; a mention that isn't heard for another reason says that
    reason, never "no client". A node that doesn't take client.install still holds it."""
    agents = [{"handle": "render", "machine": "nixos", "client": "codex", "resident": True}]
    kinds = lambda m: {"agent.wake", waking.RUNS}  # noqa: E731
    monkeypatch.setattr(spawning, "stream_clients", lambda m: {"claude"})
    monkeypatch.setattr(spawning, "stream_kinds", lambda m: {"agent.wake", spawning.CLIENT_INSTALL})
    assert sorted(waking.core_woken(agents, kinds)) == ["render"]
    registered = {a["handle"]: a for a in agents}
    render = {"handle": "render", "despawned_at": None, "channel_until": None, "machine": "nixos", "last_seen": 1}
    assert unheard.reason(render, registered, {"render"}, time.time()) is None
    assert unheard.reason(render, registered, set(), time.time())[0] == "offline"
    monkeypatch.setattr(spawning, "stream_kinds", lambda m: {"agent.wake"})
    assert waking.core_woken(agents, kinds) == {}
    assert unheard.reason(render, registered, set(), time.time())[0] == "no_client"


def test_a_node_that_says_none_has_none(tmp_path, monkeypatch):
    """An empty list is a node that has no client (refused), not one from before them (which decides)."""
    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app

    monkeypatch.setenv("MB_STORAGE", "local")
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "agent")
        with stream_node(c, mac, node="bare", machine="bare", kinds=KINDS, clients=[]):
            assert spawning.missing_client("bare", "claude") == "Claude Code"
        with stream_node(c, mac, node="bare", machine="bare", kinds=KINDS):
            assert spawning.missing_client("bare", "claude") is None
        assert spawning.missing_client("bare", "claude") is None, "no node on the stream: nothing said"
