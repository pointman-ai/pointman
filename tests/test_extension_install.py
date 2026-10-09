"""Adding an extension to a machine from the apps (docs/dev/extensions.md): an owner asks core, the
machine's node fetches the package from core, checks its hash, installs it in its own folder and
starts it; removing turns it off. The node also says what it could add."""

import hashlib
import io
import tarfile
import time
from pathlib import Path

import pytest

from messageboard.agent.config import AgentConfig
from messageboard.agent.extensions import PLATFORM, NodeExtensions, wanted
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_v1 import app_token


class NodeClient:
    """The node's client, against the test core, with the node's token."""
    def __init__(self, client, headers):
        class Http:
            def get(self, url, timeout=None):
                return client.get(url, headers=headers)
        self.http = Http()
        self.updates = []

    def update_request(self, rid, **fields):
        self.updates.append((rid, fields))


def wait(cond, timeout=30.0):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if cond():
            return True
        time.sleep(0.1)
    return False


def allow(tmp_path, monkeypatch, text: str | None) -> Path:
    """The node's own allowlist (node-allow.toml), or none at all."""
    path = tmp_path / "node-allow.toml"
    if text is not None:
        path.write_text(text)
    monkeypatch.setenv("MB_NODE_ALLOW", str(path))
    return path


def test_install_and_remove_from_the_apps(env, tmp_path, monkeypatch):  # noqa: F811
    c, mac, scene = env["client"], env["mac"], env["scene"]
    allow(tmp_path, monkeypatch, 'folders = ["/tmp"]\nextensions = ["blender"]\n')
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
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio", "detected": ["blender"]}}, headers=mac)
    blender = next(i for i in c.get("/v1/workspaces/ws_1/extensions", headers=james).json() if i["id"] == "blender")
    assert blender["could_add"] == ["studio"]
    r = c.post("/v1/workspaces/ws_1/extensions/blender/install", json=ask, headers=james)
    assert r.status_code == 202
    rid = r.json()["request"]
    assert r.json()["job"] == f"job_{rid}"
    job = c.get(f"/v1/workspaces/ws_1/jobs/job_{rid}", headers=james)       # in this workspace's jobs
    assert job.status_code == 200 and job.json()["kind"] == "extension.install"
    # the old paths ask the same of the node until the apps move (MB-237)
    for path, kind in (("install", "extension.install"), ("remove", "extension.remove")):
        old = c.post(f"/v1/workspaces/ws_1/integrations/blender/{path}", json=ask, headers=james)
        assert old.status_code == 202 and old.json()["kind"] == kind
    off = c.post("/v1/workspaces/ws_1/extensions/blender/uninstall", json=ask, headers=james)
    assert off.status_code == 202 and off.json()["kind"] == "extension.remove"

    # the node on studio takes it, installs and starts it
    req = c.post("/api/requests/claim", json={"kinds": ["extension.install"], "machine": "studio"}, headers=mac).json()
    assert req["id"] == rid and req["params"] == {"id": "blender", "version": "0.1.0"}
    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio",
                      extensions_dir=str(tmp_path / "installed"))
    finished = []
    jobs = NodeExtensions(cfg, tmp_path / "state", NodeClient(c, mac), publisher=None,
                          finish=lambda req, status, message, result=None: finished.append((status, message)),
                          cancelled=lambda rid: False)
    jobs.start()
    try:
        jobs.manage(req)
        assert wait(lambda: finished, 60)
        assert finished[0] == ("done", "Blender 0.1.0 is running on studio"), finished
        assert (tmp_path / "installed" / "blender" / "0.1.0" / "extension.toml").exists()
        assert jobs.hosts["blender"].state == "running" and "blender.render" in jobs.kinds()
        assert wanted(cfg, tmp_path / "state") == ["blender"]          # it stays on after a restart

        # what this machine could add, by the catalogue's detect paths
        found = jobs.detected()
        assert ("blender" in found) == Path("/Applications/Blender.app").exists() or PLATFORM != "macos"

        jobs.manage({"id": rid + 1, "kind": "extension.remove", "params": {"id": "blender"}})
        assert wait(lambda: len(finished) == 2)
        assert finished[1] == ("done", "blender is off on studio")
        assert "blender" not in jobs.hosts and wanted(cfg, tmp_path / "state") == []
    finally:
        jobs.stop()


def test_a_bad_package_is_refused(env, tmp_path, monkeypatch):  # noqa: F811
    c, mac = env["client"], env["mac"]
    allow(tmp_path, monkeypatch, 'extensions = ["blender"]\n')

    class Tampered(NodeClient):
        def __init__(self):
            super().__init__(c, mac)
            real = self.http

            class Http:
                def get(self, url, timeout=None):
                    r = real.get(url)
                    r._content = r.content + b"x"         # the bytes changed on the way
                    return r
            self.http = Http()

    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio",
                      extensions_dir=str(tmp_path / "installed"))
    jobs = NodeExtensions(cfg, tmp_path / "state", Tampered(), publisher=None, finish=lambda *a, **k: None,
                          cancelled=lambda rid: False)
    with pytest.raises(Exception, match="doesn't match its hash"):
        jobs.install("blender", "0.1.0")
    assert not (tmp_path / "installed" / "blender" / "0.1.0").exists()


@pytest.mark.parametrize("text", [None, "", 'folders = ["/tmp"]\n', "extensions = []\n", 'extensions = ["resolve"]\n',
                                  "not toml ["])
def test_the_node_installs_only_what_its_own_allowlist_names(env, tmp_path, monkeypatch, text):  # noqa: F811
    """Whatever core or an owner's token asks: no list, an empty one, one that doesn't name it, or
    one that can't be read, and nothing is fetched or run."""
    c, mac = env["client"], env["mac"]
    path = allow(tmp_path, monkeypatch, text)
    fetched = []

    class Watched(NodeClient):
        def __init__(self):
            super().__init__(c, mac)
            real = self.http

            class Http:
                def get(self, url, timeout=None):
                    fetched.append(url)
                    return real.get(url)
            self.http = Http()

    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio",
                      extensions_dir=str(tmp_path / "installed"))
    finished = []
    jobs = NodeExtensions(cfg, tmp_path / "state", Watched(), publisher=None,
                          finish=lambda req, status, message, result=None: finished.append((status, message)),
                          cancelled=lambda rid: False)
    jobs.manage({"id": 1, "kind": "extension.install", "params": {"id": "blender", "version": "0.1.0"}})
    assert wait(lambda: finished)
    assert finished == [("failed", f"not allowed on this machine: add blender to extensions in {path}")]
    assert not any("/package" in u for u in fetched) and not (tmp_path / "installed").exists()
    assert "blender" not in jobs.hosts and wanted(cfg, tmp_path / "state") == []
    # nor offered: the apps' could_add comes from what the node reports
    jobs._detect = (time.monotonic(), {"blender": {PLATFORM: [str(tmp_path)]}})
    assert jobs.detected() == []


def test_taken_off_the_list_it_doesnt_start_again(env, tmp_path, monkeypatch):  # noqa: F811
    from messageboard.agent.extensions import _turn

    path = allow(tmp_path, monkeypatch, 'extensions = ["blender"]\n')
    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio", extensions=["resolve"],
                      extensions_dir=str(tmp_path / "installed"))
    _turn(tmp_path / "state", "blender", True)                # added from the apps earlier
    assert wanted(cfg, tmp_path / "state") == ["resolve", "blender"]
    path.write_text("extensions = []\n")
    assert wanted(cfg, tmp_path / "state") == ["resolve"]     # agent.toml's own still run
    path.write_text('extensions = ["blender"]\n')
    jobs = NodeExtensions(cfg, tmp_path / "state", NodeClient(env["client"], env["mac"]), publisher=None,
                          finish=lambda *a, **k: None, cancelled=lambda rid: False)
    jobs._detect = (time.monotonic(), {"blender": {PLATFORM: [str(tmp_path)]}, "other": {PLATFORM: [str(tmp_path)]}})
    assert jobs.detected() == ["blender"]


def test_a_version_never_names_a_path(env, tmp_path, monkeypatch):  # noqa: F811
    c, mac = env["client"], env["mac"]
    allow(tmp_path, monkeypatch, 'extensions = ["blender"]')

    class Lying(NodeClient):
        def __init__(self):
            super().__init__(c, mac)
            real = self.http

            class Http:
                def get(self, url, timeout=None):
                    r = real.get(url)
                    r.headers["x-mb-version"] = "../../../escaped"
                    return r
            self.http = Http()

    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio",
                      extensions_dir=str(tmp_path / "installed"))
    jobs = NodeExtensions(cfg, tmp_path / "state", Lying(), publisher=None, finish=lambda *a, **k: None,
                          cancelled=lambda rid: False)
    with pytest.raises(Exception, match="isn't one"):
        jobs.install("blender", "0.1.0")
    assert not (tmp_path / "escaped").exists()
