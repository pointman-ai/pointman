"""Adding an extension to a machine from the apps (docs/dev/extensions.md): an owner asks core, the
machine's node is sent the job on its stream, fetches the package from core, checks its hash, installs
it in its own folder and starts it; removing turns it off. The node also says what it could add. The
node's side is the Rust node's (node/src/extensions/install.rs), tested there; here it's its calls."""

import hashlib
import io
import tarfile

import pytest

from messageboard.extensions.manifest import load
from messageboard.server import names
from tests.fake_ext_node import fetch_package, stream_node
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_mcp_access import linear
from tests.test_v1 import app_token, machine_ref as machine

WS = "/v1/workspaces/ws_1"


@pytest.fixture(autouse=True)
def stream_on(monkeypatch):
    """Jobs reach the node as commands on its stream (set before env makes core)."""
    monkeypatch.setenv("MB_STREAM", "1")


class Machines(dict):
    """Each test's machines by name, as answers name them ({id, name}): looked up when a test first names one, so a
    machine a node token made (machines.add) is that one, and one nothing has made yet is made, as a node's report
    makes it (TYPES-19), so a request can name it (TYPES-20)."""
    env: dict | None = None

    def __missing__(self, name: str) -> dict:
        self[name] = machine(self.env, name)
        return self[name]


MACHINES = Machines()


@pytest.fixture(autouse=True)
def machines_known(stream_on, env):  # noqa: F811
    MACHINES.clear()
    MACHINES.env = env


def listed(c, who, ext: str) -> dict:
    """One of the workspace's extensions (ListExtensions)."""
    r = c.get(f"{WS}/extensions", headers=who)
    assert r.status_code == 200, r.text
    return next(e for e in r.json()["extensions"] if e["id"] == ext)


def job(c, who, jid: str) -> dict:
    """One of the workspace's jobs (GetJob)."""
    r = c.get(f"{WS}/jobs/{jid}", headers=who)
    assert r.status_code == 200, r.text
    return r.json()["job"]


def on(*machines: str) -> dict:
    """Where an extension is meant to be (Extension.Scope): these machines; none, nowhere."""
    return {"machines": [MACHINES[m] for m in machines]} if machines else {}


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
    ask = {"nodes": [MACHINES["studio"]]}
    r = c.post(f"{WS}/extensions/blender:install", json=ask, headers=scene)    # an agent may (MB-586),
    assert r.status_code == 404 and "no node on studio" in r.text, r.text      # but studio has no node yet
    r = c.post(f"{WS}/extensions/blender:install", json={"nodes": [{"name": "nowhere"}]}, headers=james)
    assert r.status_code == 404 and "no machine nowhere" in r.text, r.text      # a machine core has never heard of
    hb = {"info": {"hostname": "studio", "detected": ["blender"]}}
    assert c.post("/v1/node/agent/heartbeat", json=hb, headers=mac).status_code == 200
    blender = listed(c, james, "blender")
    assert blender["couldAdd"] == [MACHINES["studio"]] and blender["scope"] == on()
    r = c.post(f"{WS}/extensions/blender:install", json=ask, headers=james)
    assert r.status_code == 200, r.text
    assert (r.json()["extension"], r.json()["scope"], [j["machine"] for j in r.json()["jobs"]]) == \
        ({"id": "blender"}, on("studio"), [MACHINES["studio"]])
    jid = r.json()["jobs"][0]["job"]["id"]
    rid = int(jid.removeprefix("job_"))
    assert job(c, james, jid)["kind"] == "extension.install"              # in this workspace's jobs
    assert listed(c, james, "blender")["scope"] == on("studio")

    # the node on studio is sent it, fetches the package for its platform, installs and starts it
    with stream_node(c, mac, node="studio", machine="studio", kinds=["extension.install", "extension.remove"]) as n:
        cmd = n.command()
        assert (cmd["id"], cmd["kind"]) == (rid, "extension.install")
        assert cmd["params"] == {"id": "blender", "version": "0.1.1"}
        got, dest = fetch_package(c, mac, "blender", tmp_path / "installed")
        assert dest == tmp_path / "installed" / "blender" / "0.1.1" and got.extension.id == "blender"
        assert load(dest).command("blender.render")
        n.report(rid, "done", "Blender 0.1.1 is running on studio")
        got = job(c, james, jid)
        assert got["state"] == "STATE_DONE" and got["message"] == "Blender 0.1.1 is running on studio"

        # uninstall turns it off there, and it's meant to be nowhere now; the old paths are gone
        for path in ("integrations/blender/install", "integrations/blender/remove"):
            assert c.post(f"/v1/workspaces/ws_1/{path}", json={"machine": "studio"}, headers=james).status_code \
                in (404, 405)
        r = c.post(f"{WS}/extensions/blender:uninstall", json=ask, headers=james)
        assert r.status_code == 200 and r.json()["scope"] == on(), r.text
        cmd = n.command()
        assert (cmd["id"], cmd["kind"], cmd["params"]["id"]) == \
            (int(r.json()["jobs"][0]["job"]["id"].removeprefix("job_")), "extension.remove", "blender")
        n.report(cmd["id"], "done", "blender is off on studio")
        got = job(c, james, f"job_{cmd['id']}")
        assert (got["kind"], got["state"], got["message"]) == \
            ("extension.remove", "STATE_DONE", "blender is off on studio")


def test_every_node_unless_it_says_and_one_that_connects_later_gets_it(env):  # noqa: F811
    from messageboard.server import db

    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    conn = db.connect(env["data"] / "board.db")
    installs = lambda: [r[0] for r in conn.execute(  # noqa: E731
        f"SELECT {names.machine_named('machine_id')} FROM requests WHERE kind = 'extension.install' ORDER BY id")]
    # no nodes named: every node, ones that come later too; none is there now, so nothing's sent yet
    r = c.post(f"{WS}/extensions/blender:install", json={}, headers=james)
    assert r.status_code == 200 and (r.json()["scope"], r.json().get("jobs", [])) == ({"all": True}, []), r.text
    assert listed(c, james, "blender")["scope"] == {"all": True}
    kinds = ["extension.install", "extension.remove"]
    # studio's node connects without it: it's sent the install, once for this scope, once its heartbeat says Blender
    # is there (Blender drives an app: it goes only where that is)
    with stream_node(c, mac, node="studio", machine="studio", kinds=kinds) as n:
        assert installs() == []
        hb = {"info": {"hostname": "studio", "detected": ["blender"]}}
        assert c.post("/v1/node/agent/heartbeat", json=hb, headers=mac).status_code == 200
        conn.execute("UPDATE agents SET last_seen = 0")     # its heartbeat's long ago: only the stream says it's on
        cmd = n.command()
        assert (cmd["kind"], cmd["params"]["id"]) == ("extension.install", "blender")
        n.report(cmd["id"], "failed", "not allowed on this machine")
    with stream_node(c, mac, node="studio", machine="studio", kinds=kinds):
        pass
    assert installs() == ["studio"]
    # a change of scope asks again, unless the node runs it already
    assert c.post(f"{WS}/extensions/blender:install", json={"want": ">=0.1"}, headers=james).status_code == 200
    running = [{"id": "blender", "version": "0.1.0", "state": "running"}]
    with stream_node(c, mac, node="studio", machine="studio", kinds=kinds, extensions=running):
        pass
    assert installs() == ["studio"]
    # an MCP server isn't installed: its own record says its nodes
    linear(c, james)
    r = c.post(f"{WS}/extensions/linear:install", json={}, headers=james)
    assert r.status_code == 400 and "its own record" in r.text, r.text
    # uninstalled everywhere: meant to be nowhere, and a node that connects isn't sent it
    r = c.post(f"{WS}/extensions/blender:uninstall", json={}, headers=james)
    assert r.status_code == 200 and r.json()["scope"] == on(), r.text
    assert listed(c, james, "blender")["scope"] == on()


def test_a_node_on_the_stream_and_its_heartbeat_list_it_once(env):  # noqa: F811
    """The Rust node says what runs on the stream and in its heartbeat: one line per node (irohnix, thread 10562
    [11115])."""
    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    running = [{"id": "blender", "version": "0.1.0", "state": "running"}]
    hb = {"info": {"hostname": "studio", "extensions": running}}
    assert c.post("/v1/node/agent/heartbeat", json=hb, headers=mac).status_code == 200
    blender = lambda: listed(c, james, "blender")  # noqa: E731
    assert [(n["machine"]["name"], n["via"]) for n in blender()["nodes"]] == [("studio", "VIA_HEARTBEAT")]
    with stream_node(c, mac, node="studio", machine="studio", kinds=["node_ping"], extensions=running):
        assert [(n["machine"]["name"], n["via"]) for n in blender()["nodes"]] == [("studio", "VIA_STREAM")]


def test_a_node_says_the_behaviours_it_has(env):  # noqa: F811
    """A behaviour runs no process, so the Rust node says it has one as `installed`, with its version (patchbay,
    thread 9921 [12884]): it's listed on that node, and a node that has it isn't sent its install again."""
    from messageboard.server import db

    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    conn = db.connect(env["data"] / "board.db")
    installs = lambda: [r[0] for r in conn.execute(  # noqa: E731
        f"SELECT {names.machine_named('machine_id')} FROM requests WHERE kind = 'extension.install' ORDER BY id")]
    assert c.post(f"{WS}/extensions/spacesheep:install", json={}, headers=james).status_code == 200
    has = [{"id": "spacesheep", "version": "0.2.1", "state": "installed"}]
    with stream_node(c, mac, node="studio", machine="studio", kinds=["extension.install", "extension.remove"],
                     extensions=has):
        spacesheep = listed(c, james, "spacesheep")
        assert [(n["machine"]["name"], n["version"], n["state"]) for n in spacesheep["nodes"]] == [
            ("studio", "0.2.1", "installed")]
    assert installs() == []
    conn.close()


def test_what_any_node_runs_goes_to_every_node_unless_narrowed(env):  # noqa: F811
    """An extension a node runs is on every node from then on, ones that join later too, until someone narrows it
    (James, thread 649 [17696]: "node configured extensions auto install on new machines"). One that drives an app
    goes only where its node's heartbeat says the app is."""
    from messageboard.server import db
    from tests.test_extension_releases import other_workspace
    from tests.test_node_adds_extensions import node_token

    c, data = env["client"], env["data"]
    james = app_token(data, "james", "iPhone")
    studio, loft = node_token(data, "studio"), node_token(data, "loft")
    conn = db.connect(data / "board.db")
    installs = lambda: [(r[0], db.loads(r[1], {})["id"]) for r in conn.execute(  # noqa: E731
        f"SELECT {names.machine_named('machine_id')}, params FROM requests WHERE kind = 'extension.install' ORDER BY id")]
    scope = lambda ext: listed(c, james, ext)["scope"]  # noqa: E731
    kinds = ["extension.install", "extension.remove"]
    # studio runs Spacesheep and Resolve from before they had scopes: both are on every node now
    runs = [{"id": "spacesheep", "version": "0.2.1", "state": "installed"},
            {"id": "resolve", "version": "0.1.0", "state": "running"}]
    with stream_node(c, studio, node="studio", machine="studio", kinds=kinds, extensions=runs):
        pass
    assert (scope("spacesheep"), scope("resolve"), scope("blender")) == ({"all": True}, {"all": True}, on())
    assert installs() == []
    # loft's node connects with nothing: it's sent Spacesheep, not Resolve (no heartbeat says Resolve is there)
    with stream_node(c, loft, node="loft", machine="loft", kinds=kinds) as n:
        cmd = n.command()
        assert (cmd["kind"], cmd["params"]["id"]) == ("extension.install", "spacesheep")
        assert installs() == [("loft", "spacesheep")]
        # its heartbeat says Resolve is there: it's sent that now, and once
        hb = {"info": {"hostname": "loft", "detected": ["resolve"]}}
        assert c.post("/v1/node/agent/heartbeat", json=hb, headers=loft).status_code == 200
        cmd = n.command()
        assert (cmd["kind"], cmd["params"]["id"]) == ("extension.install", "resolve")
        hb["info"]["disk_free_gb"] = 12.0
        assert c.post("/v1/node/agent/heartbeat", json=hb, headers=loft).status_code == 200
    with stream_node(c, loft, node="loft", machine="loft", kinds=kinds):
        pass
    assert installs() == [("loft", "spacesheep"), ("loft", "resolve")]
    # narrowed to studio: a node that joins later isn't sent it
    r = c.post(f"{WS}/extensions/spacesheep:uninstall", json={"nodes": [MACHINES["loft"]]}, headers=james)
    assert r.status_code == 200 and r.json()["scope"] == on("studio"), r.text
    air = node_token(data, "air")
    with stream_node(c, air, node="air", machine="air", kinds=kinds):
        pass
    assert ("air", "spacesheep") not in installs()
    # removed everywhere: a node still running it (off when it was removed) doesn't put it back everywhere
    r = c.post(f"{WS}/extensions/resolve:uninstall", json={}, headers=james)
    assert r.status_code == 200 and r.json()["scope"] == on(), r.text
    with stream_node(c, studio, node="studio", machine="studio", kinds=kinds, extensions=runs):
        pass
    assert scope("resolve") == on()
    # another workspace's node is sent none of this workspace's, and what it runs isn't adopted here
    other_workspace(data)
    acme = node_token(data, "acme-mac", workspace_id=2, person="olive")
    acme_runs = [{"id": "blender", "version": "0.1.1", "state": "running"}]
    with stream_node(c, acme, node="acme-mac", machine="acme-mac", kinds=kinds, extensions=acme_runs):
        pass
    assert not [i for i in installs() if i[0] == "acme-mac"] and scope("blender") == on()
    conn.close()


def test_a_range_sent_to_named_machines_stays_theirs(env):  # noqa: F811
    """MB-752: github's `==0.9.0`, sent to nixos alone, became the range every node was sent, and took mac-m4 back
    from 0.11.0 when it reconnected. A range given with `nodes` goes in those machines' jobs only: the scope keeps
    its own, and a node that connects later is sent that."""
    from messageboard.server import db
    from tests.test_node_adds_extensions import node_token

    c, data = env["client"], env["data"]
    james = app_token(data, "james", "iPhone")
    studio, _ = node_token(data, "studio"), node_token(data, "loft")
    conn = db.connect(data / "board.db")
    sent = lambda: [(r[0], db.loads(r[1], {}).get("want")) for r in conn.execute(  # noqa: E731
        f"SELECT {names.machine_named('machine_id')}, params FROM requests WHERE kind = 'extension.install' "
        "ORDER BY id")]
    kept = lambda: conn.execute("SELECT want FROM extension_scopes WHERE extension = 'spacesheep'").fetchone()[0]  # noqa: E731
    assert c.post(f"{WS}/extensions/spacesheep:install", json={"want": ">=0.2"}, headers=james).status_code == 200
    assert kept() == ">=0.2"
    # one machine pinned: its job says so, every node's range stays
    r = c.post(f"{WS}/extensions/spacesheep:install", json={"nodes": [MACHINES["loft"]], "want": "==0.2.1"},
               headers=james)
    assert r.status_code == 200 and r.json()["scope"] == {"all": True}, r.text
    assert (sent(), kept()) == ([("loft", "==0.2.1")], ">=0.2")
    # another node connects without it: it's sent every node's range, not loft's
    with stream_node(c, studio, node="studio", machine="studio", kinds=["extension.install", "extension.remove"]) as n:
        cmd = n.command()
        assert (cmd["params"]["id"], cmd["params"].get("want")) == ("spacesheep", ">=0.2")
    assert sent() == [("loft", "==0.2.1"), ("studio", ">=0.2")]
    # a range for every node is every node's
    assert c.post(f"{WS}/extensions/spacesheep:install", json={"want": ""}, headers=james).status_code == 200
    assert kept() == ""
    conn.close()


def test_a_machines_own_range_isnt_sent_again_when_nothing_about_the_scope_changed(env):  # noqa: F811
    """MB-752, the other way round (patchbay, thread 8446 [28882]): loft keeps `==0.2.1`, its own. A named install of
    studio changes neither the scope's nodes nor its range, so it isn't a change of scope, and loft, reconnecting
    before spacesheep has started (the 03:48 race), isn't sent every node's range again. Every node's install with no
    range keeps the range there was."""
    from messageboard.server import db
    from tests.test_node_adds_extensions import node_token

    c, data = env["client"], env["data"]
    james = app_token(data, "james", "iPhone")
    loft, _ = node_token(data, "loft"), node_token(data, "studio")
    conn = db.connect(data / "board.db")
    sent = lambda: [(r[0], db.loads(r[1], {}).get("want")) for r in conn.execute(  # noqa: E731
        f"SELECT {names.machine_named('machine_id')}, params FROM requests WHERE kind = 'extension.install' "
        "ORDER BY id")]
    kept = lambda: conn.execute("SELECT want FROM extension_scopes WHERE extension = 'spacesheep'").fetchone()[0]  # noqa: E731
    assert c.post(f"{WS}/extensions/spacesheep:install", json={"want": ">=0.2"}, headers=james).status_code == 200
    assert c.post(f"{WS}/extensions/spacesheep:install", json={"nodes": [MACHINES["loft"]], "want": "==0.2.1"},
                  headers=james).status_code == 200
    conn.execute("UPDATE requests SET status = 'done' WHERE kind = 'extension.install'")     # loft has its pin
    assert c.post(f"{WS}/extensions/spacesheep:install", json={"nodes": [MACHINES["studio"]]},
                  headers=james).status_code == 200
    with stream_node(c, loft, node="loft", machine="loft", kinds=["extension.install", "extension.remove"]):
        pass
    assert sent() == [("loft", "==0.2.1"), ("studio", None)], sent()     # studio keeps what it kept to; loft isn't asked
    # every node's install with no range keeps it
    assert c.post(f"{WS}/extensions/spacesheep:install", json={}, headers=james).status_code == 200
    assert kept() == ">=0.2"
    conn.close()


def test_the_backfill_puts_what_nodes_ran_on_every_node(env):  # noqa: F811
    """At core's start, what each node's last heartbeat said it runs, with no scope yet, is on every node: the
    extensions installed before scopes (rota, Spacesheep, on mac-m4) follow to a new machine."""
    from messageboard.server import db, ext_scope
    from tests.test_extension_releases import other_workspace
    from tests.test_node_adds_extensions import node_token

    c, data = env["client"], env["data"]
    james = app_token(data, "james", "iPhone")
    studio = node_token(data, "studio")
    linear(c, james)
    runs = [{"id": i, "state": "running"} for i in ("spacesheep", "blender", "linear", "not-in-the-catalogue")]
    assert c.post("/v1/node/agent/heartbeat", json={"info": {"hostname": "studio", "extensions": runs}},
                  headers=studio).status_code == 200
    # another workspace's node runs Resolve: that's not this workspace's
    other_workspace(data)
    acme = node_token(data, "acme-mac", workspace_id=2, person="olive")
    assert c.post("/v1/node/agent/heartbeat", json={"info": {"hostname": "acme-mac", "extensions": [
        {"id": "resolve", "state": "running"}]}}, headers=acme).status_code == 200
    conn = db.connect(data / "board.db")
    try:
        conn.execute("DELETE FROM extension_scopes")
        assert ext_scope.backfill(conn) == 2
        rows = conn.execute("SELECT workspace_id, extension, nodes FROM extension_scopes ORDER BY extension").fetchall()
        assert [(r[0], r[1], db.loads(r[2], None)) for r in rows] == [(1, "blender", "all"), (1, "spacesheep", "all")]
        assert ext_scope.backfill(conn) == 0        # once
    finally:
        conn.close()


def test_a_new_scope_reaches_the_nodes_connected_already(env):  # noqa: F811
    """What `adopt` puts on every node goes to the nodes on the stream now, not only the next to connect
    (shipwright, thread 649 [17727]): the Air connected before core's backfill, or before mac-m4 did."""
    from messageboard.server import db, ext_scope
    from tests.test_node_adds_extensions import node_token

    c, data = env["client"], env["data"]
    studio, loft = node_token(data, "studio"), node_token(data, "loft")
    kinds = ["extension.install", "extension.remove"]
    runs = [{"id": "spacesheep", "version": "0.2.1", "state": "installed"}]
    with stream_node(c, loft, node="loft", machine="loft", kinds=kinds) as n:
        # another node connects running Spacesheep: loft, there already, is sent it
        with stream_node(c, studio, node="studio", machine="studio", kinds=kinds, extensions=runs):
            pass
        cmd = n.command()
        assert (cmd["kind"], cmd["params"]["id"]) == ("extension.install", "spacesheep")
        n.report(cmd["id"], "done", "Spacesheep is on loft")
        # core's backfill, from a heartbeat: loft is sent Blender too (it's said Blender is there)
        hb = {"info": {"hostname": "loft", "detected": ["blender"]}}
        assert c.post("/v1/node/agent/heartbeat", json=hb, headers=loft).status_code == 200
        hb = {"info": {"hostname": "studio", "extensions": [{"id": "blender", "state": "running"}]}}
        assert c.post("/v1/node/agent/heartbeat", json=hb, headers=studio).status_code == 200
        conn = db.connect(data / "board.db")
        try:
            assert ext_scope.backfill(conn) == 1
        finally:
            conn.close()
        cmd = n.command()
        assert (cmd["kind"], cmd["params"]["id"]) == ("extension.install", "blender")


def test_install_provisions_a_non_posting_extensions_robot_before_its_first_command(env):
    """A person can grant a named secret before running a command, even if its id names an agent."""
    from messageboard.server import admin, db

    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    conn = db.connect(env["data"] / "board.db")
    assert conn.execute("SELECT id FROM members WHERE extension = 'blender'").fetchone() is None
    admin.upsert_member(conn, "blender")
    assert c.post("/v1/node/agent/heartbeat", headers=mac,
                  json={"info": {"hostname": "studio", "detected": ["blender"]}}).status_code == 200
    ask = {"nodes": [MACHINES["studio"]]}
    assert c.post(f"{WS}/extensions/blender:install", json=ask, headers=james).status_code == 200
    robot = conn.execute("SELECT id, handle, kind FROM members WHERE extension = 'blender'").fetchone()
    assert robot is not None and robot["handle"] == "blender-ext" and robot["kind"] == "robot"
    assert conn.execute("SELECT 1 FROM workspace_members WHERE workspace_id = 1 AND member_id = ?",
                        (robot["id"],)).fetchone()
    assert conn.execute("SELECT COUNT(*) FROM tokens WHERE member_id = ?", (robot["id"],)).fetchone()[0] == 0
    assert conn.execute("SELECT COUNT(*) FROM vault_access WHERE member_id = ?", (robot["id"],)).fetchone()[0] == 0
    assert c.post(f"{WS}/extensions/blender:install", json=ask, headers=james).status_code == 200
    assert conn.execute("SELECT id FROM members WHERE extension = 'blender'").fetchone()[0] == robot["id"]
