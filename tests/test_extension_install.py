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

    # the package: the extension's folder, named by its hash
    r = c.get("/v1/extensions/blender/package", headers=mac)
    assert r.status_code == 200 and r.headers["x-mb-version"] == "0.1.0"
    assert hashlib.sha256(r.content).hexdigest() == r.headers["x-mb-sha256"]
    names = tarfile.open(fileobj=io.BytesIO(r.content)).getnames()
    assert "extension.toml" in names and "pointman_blender/__main__.py" in names
    assert not any("__pycache__" in n for n in names)
    assert c.get("/v1/extensions/blender/package", headers=mac).headers["x-mb-sha256"] == r.headers["x-mb-sha256"]

    # only owners, through an app, and only for a machine that's online
    ask = {"machine": "studio"}
    assert c.post("/v1/workspaces/ws_1/extensions/blender/install", json=ask, headers=scene).status_code == 403
    r = c.post("/v1/workspaces/ws_1/extensions/blender/install", json=ask, headers=james)
    assert r.status_code == 404 and "no machine called 'studio'" in r.text
    hb = {"info": {"hostname": "studio", "detected": ["blender"]}}
    assert c.post("/v1/node/agent/heartbeat", json=hb, headers=mac).status_code == 200
    blender = next(i for i in c.get("/v1/workspaces/ws_1/extensions", headers=james).json() if i["id"] == "blender")
    assert blender["could_add"] == ["studio"]
    r = c.post("/v1/workspaces/ws_1/extensions/blender/install", json=ask, headers=james)
    assert r.status_code == 202
    rid = r.json()["request"]
    assert r.json()["job"] == f"job_{rid}"
    job = c.get(f"/v1/workspaces/ws_1/jobs/job_{rid}", headers=james)       # in this workspace's jobs
    assert job.status_code == 200 and job.json()["kind"] == "extension.install"

    # the node on studio is sent it, fetches the package for its platform, installs and starts it
    with stream_node(c, mac, node="studio", machine="studio", kinds=["extension.install", "extension.remove"]) as n:
        cmd = n.command()
        assert (cmd["id"], cmd["kind"]) == (rid, "extension.install")
        assert cmd["params"] == {"id": "blender", "version": "0.1.0"}
        got, dest = fetch_package(c, mac, "blender", tmp_path / "installed")
        assert dest == tmp_path / "installed" / "blender" / "0.1.0" and got.extension.id == "blender"
        assert load(dest).command("blender.render")
        n.report(rid, "done", "Blender 0.1.0 is running on studio")
        job = c.get(f"/v1/workspaces/ws_1/jobs/job_{rid}", headers=james).json()
        assert job["status"] == "done" and job["message"] == "Blender 0.1.0 is running on studio"

        # the old paths ask the same of the node until the apps move (MB-237); uninstall turns it off
        for path, kind in (("integrations/blender/install", "extension.install"),
                           ("integrations/blender/remove", "extension.remove"),
                           ("extensions/blender/uninstall", "extension.remove")):
            r = c.post(f"/v1/workspaces/ws_1/{path}", json=ask, headers=james)
            assert r.status_code == 202 and r.json()["kind"] == kind
            cmd = n.command()
            assert (cmd["id"], cmd["kind"], cmd["params"]["id"]) == (r.json()["request"], kind, "blender")
            n.report(cmd["id"], "done", "blender is off on studio" if kind == "extension.remove" else "running")
        job = c.get(f"/v1/workspaces/ws_1/jobs/job_{cmd['id']}", headers=james).json()
        assert (job["kind"], job["status"], job["message"]) == ("extension.remove", "done", "blender is off on studio")
