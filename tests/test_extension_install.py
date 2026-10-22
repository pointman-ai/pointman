"""Adding an extension to a machine from the apps (docs/dev/extensions.md): an owner asks core, the
machine's node is sent the job on its stream, fetches the package from core, checks its hash, installs
it in its own folder and starts it; removing turns it off. The node also says what it could add. The
node's side is the Rust node's (node/src/extensions/install.rs), tested there; here it's its calls."""

import hashlib
import io
import tarfile

import pytest

from messageboard.extensions.manifest import load
from tests.fake_ext_node import fetch_package, stream_node
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_v1 import app_token


@pytest.fixture(autouse=True)
def stream_on(monkeypatch):
    """Jobs reach the node as commands on its stream (set before env makes core)."""
    monkeypatch.setenv("MB_STREAM", "1")


def test_install_and_remove_from_the_apps(env, tmp_path):  # noqa: F811
    c, mac, scene = env["client"], env["mac"], env["scene"]
    james = app_token(env["data"], "james", "iPhone")

    # the package: its release's files (from its own repo), named by its hash
    r = c.get("/v1/extensions/blender/package", headers=mac)
    assert r.status_code == 200 and r.headers["x-mb-version"] == "0.1.1"
    assert hashlib.sha256(r.content).hexdigest() == r.headers["x-mb-sha256"]
    names = tarfile.open(fileobj=io.BytesIO(r.content)).getnames()
    assert "extension.toml" in names and "pointman_blender/__main__.py" in names
    assert not any("__pycache__" in n for n in names)
    assert c.get("/v1/extensions/blender/package", headers=mac).headers["x-mb-sha256"] == r.headers["x-mb-sha256"]

    # only owners, through an app, and only for a machine with a node in the workspace
    ask = {"nodes": ["studio"]}
    assert c.post("/v1/workspaces/ws_1/extensions/blender/install", json=ask, headers=scene).status_code == 404   # an agent may (MB-586), but studio has no node yet
    r = c.post("/v1/workspaces/ws_1/extensions/blender/install", json={"nodes": ["nowhere"]}, headers=james)
    assert r.status_code == 404 and "no node on nowhere" in r.text
    hb = {"info": {"hostname": "studio", "detected": ["blender"]}}
    assert c.post("/v1/node/agent/heartbeat", json=hb, headers=mac).status_code == 200
    blender = next(i for i in c.get("/v1/workspaces/ws_1/extensions", headers=james).json() if i["id"] == "blender")
    assert blender["could_add"] == ["studio"] and blender["scope"] == []
    r = c.post("/v1/workspaces/ws_1/extensions/blender/install", json=ask, headers=james)
    assert r.status_code == 202
    assert (r.json()["extension"], r.json()["scope"], [j["machine"] for j in r.json()["jobs"]]) == \
        ("blender", ["studio"], ["studio"])
    rid = int(r.json()["jobs"][0]["job"].removeprefix("job_"))
    job = c.get(f"/v1/workspaces/ws_1/jobs/job_{rid}", headers=james)       # in this workspace's jobs
    assert job.status_code == 200 and job.json()["kind"] == "extension.install"
    blender = next(i for i in c.get("/v1/workspaces/ws_1/extensions", headers=james).json() if i["id"] == "blender")
    assert blender["scope"] == ["studio"]

    # the node on studio is sent it, fetches the package for its platform, installs and starts it
    with stream_node(c, mac, node="studio", machine="studio", kinds=["extension.install", "extension.remove"]) as n:
        cmd = n.command()
        assert (cmd["id"], cmd["kind"]) == (rid, "extension.install")
        assert cmd["params"] == {"id": "blender", "version": "0.1.1"}
        got, dest = fetch_package(c, mac, "blender", tmp_path / "installed")
        assert dest == tmp_path / "installed" / "blender" / "0.1.1" and got.extension.id == "blender"
        assert load(dest).command("blender.render")
        n.report(rid, "done", "Blender 0.1.1 is running on studio")
        job = c.get(f"/v1/workspaces/ws_1/jobs/job_{rid}", headers=james).json()
        assert job["status"] == "done" and job["message"] == "Blender 0.1.1 is running on studio"

        # uninstall turns it off there, and it's meant to be nowhere now; the old paths are gone
        for path in ("integrations/blender/install", "integrations/blender/remove"):
            assert c.post(f"/v1/workspaces/ws_1/{path}", json={"machine": "studio"}, headers=james).status_code \
                in (404, 405)
        r = c.post("/v1/workspaces/ws_1/extensions/blender/uninstall", json=ask, headers=james)
        assert r.status_code == 202 and r.json()["scope"] == []
        cmd = n.command()
        assert (cmd["id"], cmd["kind"], cmd["params"]["id"]) == \
            (int(r.json()["jobs"][0]["job"].removeprefix("job_")), "extension.remove", "blender")
        n.report(cmd["id"], "done", "blender is off on studio")
        job = c.get(f"/v1/workspaces/ws_1/jobs/job_{cmd['id']}", headers=james).json()
        assert (job["kind"], job["status"], job["message"]) == ("extension.remove", "done", "blender is off on studio")


def test_every_node_unless_it_says_and_one_that_connects_later_gets_it(env):  # noqa: F811
    from messageboard.server import db

    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    conn = db.connect(env["data"] / "board.db")
    installs = lambda: [r[0] for r in conn.execute(  # noqa: E731
        "SELECT machine FROM requests WHERE kind = 'extension.install' ORDER BY id")]
    # no nodes named: every node, ones that come later too; none is there now, so nothing's sent yet
    r = c.post("/v1/workspaces/ws_1/extensions/blender/install", json={}, headers=james)
    assert r.status_code == 202 and (r.json()["scope"], r.json()["jobs"]) == ("all", [])
    entry = next(i for i in c.get("/v1/workspaces/ws_1/extensions", headers=james).json() if i["id"] == "blender")
    assert entry["scope"] == "all"
    kinds = ["extension.install", "extension.remove"]
    # studio's node connects without it: it's sent the install, once for this scope
    with stream_node(c, mac, node="studio", machine="studio", kinds=kinds) as n:
        cmd = n.command()
        assert (cmd["kind"], cmd["params"]["id"]) == ("extension.install", "blender")
        n.report(cmd["id"], "failed", "not allowed on this machine")
    with stream_node(c, mac, node="studio", machine="studio", kinds=kinds):
        pass
    assert installs() == ["studio"]
    # a change of scope asks again, unless the node runs it already
    c.post("/v1/workspaces/ws_1/extensions/blender/install", json={"want": ">=0.1"}, headers=james)
    running = [{"id": "blender", "version": "0.1.0", "state": "running"}]
    with stream_node(c, mac, node="studio", machine="studio", kinds=kinds, extensions=running):
        pass
    assert installs() == ["studio"]
    # an MCP server isn't installed: its own record says its nodes
    c.put("/v1/workspaces/ws_1/extensions/linear", json={"kind": "mcp", "url": "https://mcp.linear.app/mcp"},
          headers=james)
    r = c.post("/v1/workspaces/ws_1/extensions/linear/install", json={}, headers=james)
    assert r.status_code == 400 and "its own record" in r.text
    # uninstalled everywhere: meant to be nowhere, and a node that connects isn't sent it
    r = c.post("/v1/workspaces/ws_1/extensions/blender/uninstall", json={}, headers=james)
    assert r.status_code == 202 and r.json()["scope"] == []
    assert next(i for i in c.get("/v1/workspaces/ws_1/extensions", headers=james).json()
                if i["id"] == "blender")["scope"] == []


def test_a_node_on_the_stream_and_its_heartbeat_list_it_once(env):  # noqa: F811
    """The Rust node says what runs on the stream and in its heartbeat: one line per node (irohnix, thread 10562
    [11115])."""
    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    running = [{"id": "blender", "version": "0.1.0", "state": "running"}]
    hb = {"info": {"hostname": "studio", "extensions": running}}
    assert c.post("/v1/node/agent/heartbeat", json=hb, headers=mac).status_code == 200
    blender = lambda: next(i for i in c.get("/v1/workspaces/ws_1/extensions", headers=james).json()  # noqa: E731
                           if i["id"] == "blender")
    assert [(n["machine"], n["via"]) for n in blender()["nodes"]] == [("studio", "heartbeat")]
    with stream_node(c, mac, node="studio", machine="studio", kinds=["node_ping"], extensions=running):
        assert [(n["machine"], n["via"]) for n in blender()["nodes"]] == [("studio", "stream")]


def test_a_node_says_the_behaviours_it_has(env):  # noqa: F811
    """A behaviour runs no process, so the Rust node says it has one as `installed`, with its version (patchbay,
    thread 9921 [12884]): it's listed on that node, and a node that has it isn't sent its install again."""
    from messageboard.server import db

    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    conn = db.connect(env["data"] / "board.db")
    installs = lambda: [r[0] for r in conn.execute(  # noqa: E731
        "SELECT machine FROM requests WHERE kind = 'extension.install' ORDER BY id")]
    assert c.post("/v1/workspaces/ws_1/extensions/spacesheep/install", json={}, headers=james).status_code == 202
    has = [{"id": "spacesheep", "version": "0.2.1", "state": "installed"}]
    with stream_node(c, mac, node="studio", machine="studio", kinds=["extension.install", "extension.remove"],
                     extensions=has):
        spacesheep = next(i for i in c.get("/v1/workspaces/ws_1/extensions", headers=james).json()
                          if i["id"] == "spacesheep")
        assert [(n["machine"], n["version"], n["state"]) for n in spacesheep["nodes"]] == [("studio", "0.2.1",
                                                                                           "installed")]
    assert installs() == []
    conn.close()
