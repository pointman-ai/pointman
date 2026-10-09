"""Compiled extensions (`[run] runtime = "binary"`; James, thread 2255 [3563]): a release carries one
build per platform as its assets, `<id>-<version>-<platform>.tar.gz`; core keeps each as a package of
its own, executables kept executable, and a node gets its own platform's. GitHub is a stand-in
(tests/test_extension_releases.py's, with assets)."""

import hashlib
import io
import os
import re
import shutil
import subprocess
import tarfile
from typing import get_args

import httpx
import pytest

from messageboard.agent.config import AgentConfig
from messageboard.agent.extensions import BUILD, NodeExtensions, added, from_core
from messageboard.extensions import manifest
from messageboard.extensions.host import ExtensionError
from messageboard.server import github_app
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_extension_install import NodeClient, allow, wait
from tests.test_extension_releases import FakeReleases
from tests.test_github_app import CONVERSION, connect
from tests.test_v1 import app_token

REPO = "pointman-ai/pointman-tick"
TICK = """[extension]
id = "tick"
name = "Tick"
publisher = "aurelio"
version = "{version}"
summary = "A compiled extension."
platforms = [{platforms}]

[run]
command = ["bin/tick", "--serve"]
runtime = "binary"

[[commands]]
kind = "tick.now"
title = "The time"
params = {{ type = "object", properties = {{}} }}
"""
# the smallest extension there is: it answers initialize and shutdown, as the protocol has them
TICK_C = r"""
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
int main(void) {
    char line[1 << 16];
    setvbuf(stdout, NULL, _IOLBF, 0);
    while (fgets(line, sizeof line, stdin)) {
        char *id = strstr(line, "\"id\":");
        if (!id) continue;
        long n = strtol(id + 5, NULL, 10);
        if (strstr(line, "\"method\":\"initialize\"")) {
            printf("{\"jsonrpc\":\"2.0\",\"id\":%ld,"
                   "\"result\":{\"protocol\":1,\"version\":\"0.1.0\",\"status\":{}}}\n", n);
        } else if (strstr(line, "\"method\":\"shutdown\"")) {
            printf("{\"jsonrpc\":\"2.0\",\"id\":%ld,\"result\":{}}\n", n);
            return 0;
        } else {
            printf("{\"jsonrpc\":\"2.0\",\"id\":%ld,\"error\":{\"code\":-32601,\"message\":\"no such method\"}}\n", n);
        }
    }
    return 0;
}
"""


def toml(version: str = "0.1.0", platforms=("macos-arm64", "linux-x86_64")) -> str:
    return TICK.format(version=version, platforms=", ".join(f'"{p}"' for p in platforms))


def source(version: str = "0.1.0", platforms=("macos-arm64", "linux-x86_64")) -> dict[str, str]:
    """The repo at the tag: a Rust crate, nothing a node could run."""
    return {"extension.toml": toml(version, platforms), "Cargo.toml": '[package]\nname = "tick"\n',
            "src/main.rs": "fn main() {}\n", "README.md": "# Tick\n"}


def build(files: dict[str, bytes | str], modes: dict[str, int] | None = None, dot: bool = False,
          links: dict[str, str] | None = None) -> bytes:
    """A platform's asset as a release workflow makes it: the files at its top (./ first with `dot`)."""
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tar:
        for name, data in files.items():
            data = data.encode() if isinstance(data, str) else data
            info = tarfile.TarInfo(("./" if dot else "") + name)
            info.size, info.mode = len(data), (modes or {}).get(name, 0o644)
            tar.addfile(info, io.BytesIO(data))
        for name, target in (links or {}).items():
            info = tarfile.TarInfo(name)
            info.type, info.linkname = tarfile.SYMTYPE, target
            tar.addfile(info)
    return buf.getvalue()


def builds(version: str = "0.1.0", platforms=("macos-arm64", "linux-x86_64"), binary: bytes = b"\x7fELF tick",
           **files) -> dict[str, bytes]:
    """Each platform's asset, by its name."""
    return {f"tick-{version}-{p}.tar.gz": build({"extension.toml": toml(version, platforms), "bin/tick": binary,
                                                 "README.md": "# Tick\n", "LICENSE": "MIT\n", **files},
                                                {"bin/tick": 0o755})
            for p in platforms}


class FakeBuilds(FakeReleases):
    """GitHub with release assets: a release's JSON lists them, and an asset's bytes come as GitHub
    gives them, the API's redirect to a signed link on another host."""

    def __init__(self):
        super().__init__()
        self.assets: dict[tuple[str, str], dict[str, bytes]] = {}       # (repo, tag) → name → bytes
        self.ids: list[tuple[str, str, str]] = []
        self.fetched: list[tuple[str, str | None]] = []                 # (name, Authorization) at the link

    def add(self, repo: str, tag: str, files: dict[str, str], assets: dict[str, bytes]) -> None:
        self.releases.setdefault(repo, {})[tag] = files
        self.assets[(repo, tag)] = assets

    def asset_id(self, repo: str, tag: str, name: str) -> int:
        if (repo, tag, name) not in self.ids:
            self.ids.append((repo, tag, name))
        return 1000 + self.ids.index((repo, tag, name))

    def __call__(self, request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if request.url.host == "release-assets.githubusercontent.com":
            repo, tag, name = self.ids[int(request.url.params["n"])]
            self.fetched.append((name, request.headers.get("authorization")))
            return httpx.Response(200, content=self.assets[(repo, tag)][name])
        m = re.fullmatch(r"/repos/([^/]+/[^/]+)/releases/assets/(\d+)", path)
        if m and request.headers.get("authorization") == "Bearer inst-77":
            self.calls.append(("GET", path))
            n = int(m[2]) - 1000
            if not 0 <= n < len(self.ids) or self.ids[n][0] != m[1]:
                return httpx.Response(404)
            if request.headers.get("accept") != "application/octet-stream":
                return httpx.Response(200, json={"id": int(m[2]), "name": self.ids[n][2]})    # its JSON, not bytes
            return httpx.Response(302, headers={"Location": f"https://release-assets.githubusercontent.com/x?n={n}"})
        r = super().__call__(request)
        m = re.fullmatch(r"/repos/([^/]+/[^/]+)/releases/(latest|tags/[^/]+)", path)
        if m and r.status_code == 200:
            tag = r.json()["tag_name"]
            assets = self.assets.get((m[1], tag)) or {}
            return httpx.Response(200, json={**r.json(), "assets": [
                {"id": self.asset_id(m[1], tag, name), "name": name, "size": len(data), "state": "uploaded"}
                for name, data in assets.items()]})
        return r


@pytest.fixture
def gh(env, monkeypatch):  # noqa: F811
    f = FakeBuilds()
    monkeypatch.setattr(github_app, "http", lambda: httpx.Client(transport=httpx.MockTransport(f), timeout=5))
    github_app._tokens.clear()
    github_app.save(CONVERSION)
    made = {"env": env, "fake": f, "client": env["client"], "james": app_token(env["data"], "james", "iPhone")}
    connect(made)                    # installation 77, on pointman-ai, linked to ws_1
    return made


def add(gh, repo: str = REPO, tag: str | None = None):
    return gh["client"].post("/v1/workspaces/ws_1/extensions", json={"repo": repo, "tag": tag}, headers=gh["james"])


def members(data: bytes) -> dict[str, tarfile.TarInfo]:
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
        return {m.name: m for m in tar.getmembers()}


def test_a_compiled_release_keeps_a_package_per_platform(gh):
    c, james, mac, fake = gh["client"], gh["james"], gh["env"]["mac"], gh["fake"]
    assets = builds(**{"lib/helper": "#!/bin/sh\n"})
    # one build's run command isn't marked executable, and it marks a helper that is; ./ in front
    assets["tick-0.1.0-linux-x86_64.tar.gz"] = build(
        {"extension.toml": toml(), "bin/tick": b"\x7fELF linux", "lib/helper": "#!/bin/sh\n", "README.md": "x"},
        {"lib/helper": 0o755}, dot=True)
    fake.add(REPO, "v0.1.0", source(), assets)

    r = add(gh)
    assert r.status_code == 201, r.text
    src = r.json()["source"]
    assert r.json()["platforms"] == ["macos-arm64", "linux-x86_64"] and "sha256" not in src
    assert list(src["builds"]) == ["macos-arm64", "linux-x86_64"]           # the manifest's order
    # fetched through the App, as bytes, and the signed link never sees the App's token
    assert sorted(fake.fetched) == [("tick-0.1.0-linux-x86_64.tar.gz", None), ("tick-0.1.0-macos-arm64.tar.gz", None)]

    for platform, binary in (("macos-arm64", b"\x7fELF tick"), ("linux-x86_64", b"\x7fELF linux")):
        r = c.get(f"/v1/extensions/tick/package?platform={platform}", headers=mac)
        assert r.status_code == 200 and r.headers["x-mb-platform"] == platform
        assert hashlib.sha256(r.content).hexdigest() == r.headers["x-mb-sha256"] == src["builds"][platform]
        assert f'filename="tick-0.1.0-{platform}.tar.gz"' in r.headers["content-disposition"]
        got = members(r.content)
        mac_build = platform == "macos-arm64"
        assert {n: oct(m.mode) for n, m in got.items()} == {
            "bin/tick": "0o755", "lib/helper": "0o644" if mac_build else "0o755", "extension.toml": "0o644",
            "README.md": "0o644", **({"LICENSE": "0o644"} if mac_build else {})}
        with tarfile.open(fileobj=io.BytesIO(r.content), mode="r:gz") as tar:
            assert tar.extractfile("bin/tick").read() == binary
        assert all(m.mtime == 0 for m in got.values())

    # a platform with no build says so, and which there are; a compiled one needs a platform
    r = c.get("/v1/extensions/tick/package?platform=linux-arm64", headers=mac)
    assert r.status_code == 404 and r.json()["error"]["message"] == \
        "tick 0.1.0 has no build for linux-arm64: it has macos-arm64, linux-x86_64"
    assert r.json()["error"]["platforms"] == ["macos-arm64", "linux-x86_64"]
    r = c.get("/v1/extensions/tick/package", headers=mac)
    assert r.status_code == 400 and "say which platform's build" in r.json()["error"]["message"]
    assert c.get("/v1/extensions/tick/package?platform=..%2Fetc", headers=mac).status_code == 422
    assert c.get("/v1/extensions/tick/versions", headers=mac).json() == {"id": "tick", "versions": ["0.1.0"]}

    # the same release again changes nothing; Python ones ignore the platform
    again = add(gh, tag="v0.1.0")
    assert again.status_code == 201 and again.json()["source"] == src
    assert add(gh, "pointman-ai/mb-rota").status_code == 201
    for ext in ("rota", "blender"):
        r = c.get(f"/v1/extensions/{ext}/package?platform=linux-arm64", headers=mac)
        assert r.status_code == 200 and "x-mb-platform" not in r.headers
        assert all(m.mode == 0o644 for m in members(r.content).values())

    # a moved tag whose builds changed is refused, as a source package's is
    fake.assets[(REPO, "v0.1.0")] = builds(binary=b"\x7fELF other")
    r = add(gh, tag="v0.1.0")
    assert r.status_code == 409 and "release it as a new version" in r.json()["error"]["message"]
    assert c.get("/v1/extensions/tick/package?platform=macos-arm64", headers=mac).headers["x-mb-sha256"] == \
        src["builds"]["macos-arm64"]

    # a newer release from GitHub's delivery, with one platform fewer, becomes the latest
    from tests.test_extension_releases import release, until
    fake.add(REPO, "v0.2.0", source("0.2.0", ["linux-x86_64"]), builds("0.2.0", ["linux-x86_64"]))
    assert release(c, REPO, "v0.2.0").status_code == 202
    until(lambda: c.get("/v1/extensions/tick/versions", headers=mac).json()["versions"] == ["0.2.0", "0.1.0"])
    r = c.get("/v1/extensions/tick/package?platform=macos-arm64", headers=mac)
    assert r.status_code == 404 and "tick 0.2.0 has no build for macos-arm64" in r.text
    assert c.get("/v1/extensions/tick/package?platform=macos-arm64&version=0.1.0", headers=mac).status_code == 200
    assert c.delete("/v1/workspaces/ws_1/extensions/tick", headers=james).json() == {"removed": "tick", "versions": 2}


@pytest.mark.parametrize("why, assets, error", [
    ("a platform's asset is missing", lambda: {k: v for k, v in builds().items() if "linux" not in k},
     "pointman-ai/pointman-tick v0.1.0 has no build for linux-x86_64: attach tick-0.1.0-linux-x86_64.tar.gz "
     "to the release, or take it out of platforms"),
    ("an asset's extension.toml isn't the tag's", lambda: {
        **builds(), "tick-0.1.0-linux-x86_64.tar.gz": build({"extension.toml": toml() + "\n", "bin/tick": "x"})},
     "tick-0.1.0-linux-x86_64.tar.gz's extension.toml isn't the one v0.1.0 has: build it from the tag"),
    ("an asset has no extension.toml", lambda: {
        **builds(), "tick-0.1.0-linux-x86_64.tar.gz": build({"bin/tick": "x"})},
     "tick-0.1.0-linux-x86_64.tar.gz has no extension.toml at its top"),
    ("an asset has no binary", lambda: {
        **builds(), "tick-0.1.0-linux-x86_64.tar.gz": build({"extension.toml": toml(), "tick": "x"})},
     "tick-0.1.0-linux-x86_64.tar.gz has no bin/tick, which [run] starts"),
    ("an asset's files are under a folder", lambda: {
        **builds(), "tick-0.1.0-linux-x86_64.tar.gz": build({"tick/extension.toml": toml(), "tick/bin/tick": "x"})},
     "tick-0.1.0-linux-x86_64.tar.gz has no extension.toml at its top"),
    ("an asset has a link", lambda: {
        **builds(), "tick-0.1.0-linux-x86_64.tar.gz": build({"extension.toml": toml(), "bin/tick": "x"},
                                                            links={"lib/passwd": "/etc/passwd"})},
     "tick-0.1.0-linux-x86_64.tar.gz has lib/passwd, which isn't a plain file (links aren't packed)"),
    ("an asset's path climbs out", lambda: {
        **builds(), "tick-0.1.0-linux-x86_64.tar.gz": build({"extension.toml": toml(), "bin/tick": "x", "../up": "x"})},
     "tick-0.1.0-linux-x86_64.tar.gz has a path that isn't safe to unpack: '../up'"),
    ("an asset isn't a tarball", lambda: {**builds(), "tick-0.1.0-linux-x86_64.tar.gz": b"not gzip"},
     "tick-0.1.0-linux-x86_64.tar.gz didn't unpack"),
])
def test_a_compiled_release_that_doesnt_check_isnt_kept(gh, why, assets, error):
    gh["fake"].add(REPO, "v0.1.0", source(), assets())
    r = add(gh)
    assert r.status_code == 400 and r.json()["error"]["message"].startswith(error), (why, r.text)
    assert gh["client"].get("/v1/extensions/tick/versions", headers=gh["env"]["mac"]).status_code == 404


def test_a_binary_runs_from_its_package():
    """A binary's command is its own build, bin/<id>, never a program on the node's PATH."""
    assert manifest.parse(toml()).binary
    for command in ('["tick"]', '["/usr/bin/tick"]', '["bin/../../tick"]', '["bin/other"]'):
        with pytest.raises(manifest.ManifestError, match=r'as \["bin/tick", …\]'):
            manifest.parse(toml().replace('["bin/tick", "--serve"]', command))
    with pytest.raises(manifest.ManifestError, match="appears twice"):
        manifest.parse(toml(platforms=("linux-x86_64", "linux-x86_64")))
    assert BUILD in get_args(manifest.Platform)             # this machine's, as a manifest names it


def test_a_development_copy_needs_its_build(tmp_path, monkeypatch):
    """`pointman add <folder>` of a compiled one: its bin/<id> must be built there first."""
    from messageboard.agent.config import AgentConfig
    from messageboard.agent.extensions import add_local
    from tests.test_extension_install import allow

    allow(tmp_path, monkeypatch, None)
    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio",
                      extensions_dir=str(tmp_path / "installed"))
    repo = tmp_path / "pointman-tick"
    (repo / "bin").mkdir(parents=True)
    (repo / "extension.toml").write_text(toml())
    with pytest.raises(ExtensionError, match="has no bin/tick to run: build it"):
        add_local(repo, cfg, tmp_path / "state")
    (repo / "bin" / "tick").write_bytes(b"\x7fELF")
    with pytest.raises(ExtensionError, match="has no bin/tick to run"):          # there, but not executable
        add_local(repo, cfg, tmp_path / "state")
    (repo / "bin" / "tick").chmod(0o755)
    assert "Tick 0.1.0 added on studio" in add_local(repo, cfg, tmp_path / "state")
    assert os.access(tmp_path / "installed" / "tick" / "0.1.0" / "bin" / "tick", os.X_OK)


@pytest.fixture
def tick_binary(tmp_path) -> bytes:
    cc = shutil.which("cc") or shutil.which("gcc") or shutil.which("clang")
    if cc is None:
        pytest.skip("no C compiler to build a real binary with")
    (tmp_path / "tick.c").write_text(TICK_C)
    subprocess.run([cc, "-O1", "-o", str(tmp_path / "tick"), str(tmp_path / "tick.c")], check=True)
    return (tmp_path / "tick").read_bytes()


def test_a_compiled_extension_end_to_end(gh, tick_binary, tmp_path, monkeypatch):
    """A release with two platforms' builds → the workspace's catalogue → installed on this machine as
    `pointman add tick` does, which gets its own platform's build, still executable → the node starts it
    from its package folder and it answers initialize."""
    allow(tmp_path, monkeypatch, None)
    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio",
                      extensions_dir=str(tmp_path / "installed"))
    other = "linux-arm64" if BUILD != "linux-arm64" else "macos-arm64"
    platforms = (other, BUILD)
    assets = builds(platforms=platforms, binary=b"\x7fELF not for this machine")
    assets[f"tick-0.1.0-{BUILD}.tar.gz"] = build({"extension.toml": toml(platforms=platforms), "bin/tick": tick_binary,
                                                  "README.md": "# Tick\n"}, {"bin/tick": 0o755})
    gh["fake"].add(REPO, "v0.1.0", source(platforms=platforms), assets)

    r = add(gh, repo="tick")                    # an owner's add brings it into the catalogue by its name
    assert r.status_code == 201 and r.json()["source"]["repo"] == REPO
    got, dest = from_core(NodeClient(gh["client"], gh["env"]["mac"]).http, "tick", cfg.extensions_dir,
                          tmp_path / "state")
    assert dest == tmp_path / "installed" / "tick" / "0.1.0"
    assert f"Tick 0.1.0 added on studio, in {dest}" in added(got, dest, cfg, tmp_path / "state")
    assert (dest / "bin" / "tick").read_bytes() == tick_binary and os.access(dest / "bin" / "tick", os.X_OK)
    assert not os.access(dest / "README.md", os.X_OK)

    finished = []
    jobs = NodeExtensions(cfg, tmp_path / "state", NodeClient(gh["client"], gh["env"]["mac"]), publisher=None,
                          finish=lambda req, status, message, result=None: finished.append((status, message)),
                          cancelled=lambda rid: False)
    jobs.start()
    try:
        assert wait(lambda: jobs.hosts["tick"].state == "running", 20), jobs.hosts["tick"].error
        assert jobs.hosts["tick"]._proc.args[0] == str((dest / "bin" / "tick").resolve())   # its own, by path
        assert "tick.now" in jobs.kinds()
    finally:
        jobs.stop()
    assert jobs.hosts["tick"]._proc.returncode == 0             # it said shutdown, and it went

    # a release with no build for this machine: core says so, and nothing is installed
    gh["fake"].add(REPO, "v0.2.0", source("0.2.0", [other]), builds("0.2.0", [other]))
    assert add(gh, tag="v0.2.0").status_code == 201
    with pytest.raises(ExtensionError, match=f"^tick 0.2.0 has no build for {BUILD}: it has {other}$"):
        from_core(NodeClient(gh["client"], gh["env"]["mac"]).http, "tick", cfg.extensions_dir, tmp_path / "state")
    assert sorted(p.name for p in (tmp_path / "installed" / "tick").iterdir()) == ["0.1.0"]
