"""Extensions from their own repos (server/extension_releases.py, MB-37): a release of an mb-<id> repo
the workspace's GitHub App covers joins that workspace's catalogue, packed by core, served only to it,
and given as the latest node health compares with. GitHub is a stand-in (tests/test_github_app.py's)."""

import hashlib
import io
import re
import tarfile
import time

import httpx
import pytest

from messageboard.server import db, extension_releases, github_app
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_github_app import CONVERSION, FakeGitHub, connect, signed
from tests.test_server import make_token
from tests.test_v1 import app_token, machine_ref as machine

SHA = "c0ffee" + "0" * 34
MANIFEST = """[extension]
id = "{id}"
name = "Rota"
publisher = "aurelio"
version = "{version}"
summary = "Claude accounts taken in turns."
node = ">=0.1,<1"
platforms = ["macos-arm64", "linux-x86_64"]
{run}
[detect]
macos = ["/usr/local/bin/claude"]

[[commands]]
kind = "{id}.status"
title = "Accounts and their limits"
params = {{ type = "object", properties = {{}} }}
"""
RUN = '\n[run]\ncommand = ["python", "-m", "rota"]\nruntime = "python3.12"\n'


def tarball(files: dict[str, str], top: str = "pointman-ai-mb-rota-c0ffee0") -> bytes:
    """As GitHub gives one: a pax global header with the commit, then everything under one folder."""
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz", format=tarfile.PAX_FORMAT, pax_headers={"comment": SHA}) as tar:
        dirs = {top} | {f"{top}/{p.rsplit('/', 1)[0]}" for p in files if "/" in p}
        for d in sorted(dirs):
            info = tarfile.TarInfo(d)
            info.type, info.mtime = tarfile.DIRTYPE, time.time()
            tar.addfile(info)
        for name, text in files.items():
            data = text if isinstance(text, bytes) else text.encode()
            info = tarfile.TarInfo(f"{top}/{name}")
            info.size, info.mtime, info.mode = len(data), time.time(), 0o755
            tar.addfile(info, io.BytesIO(data))
    return buf.getvalue()


def rota_files(version: str = "0.6.0", ext: str = "rota", run: str = RUN) -> dict[str, str]:
    return {"extension.toml": MANIFEST.format(id=ext, version=version, run=run),
            "rota/__init__.py": f"VERSION = {version!r}\n", "README.md": "# Rota\n",
            ".github/workflows/test.yml": "on: push\n", "rota/__pycache__/x.pyc": "junk"}


class FakeReleases(FakeGitHub):
    """GitHub with extension repos: each repo's releases (tag → files) under pointman-ai."""

    def __init__(self):
        super().__init__()
        self.releases: dict[str, dict[str, dict[str, str]]] = {"pointman-ai/mb-rota": {"v0.6.0": rota_files()}}

    def __call__(self, request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if request.url.host == "codeload.github.com":         # where the tarball's redirect goes
            self.calls.append(("GET", path))
            repo, tag = request.url.params["repo"], request.url.params["tag"]
            return httpx.Response(200, content=tarball(self.releases[repo][tag]))
        m = re.fullmatch(r"/repos/([^/]+/[^/]+)/"
                         r"(releases|releases/latest|releases/tags/([^/]+)|commits/([^/]+)|tarball/([^/]+))", path)
        if m and request.headers.get("authorization") == "Bearer inst-77" and m[1] in self.releases:
            self.calls.append(("GET", path))
            tags = self.releases[m[1]]
            if m[2] == "releases":                              # newest first, as GitHub lists them
                return httpx.Response(200, json=[{"tag_name": t, "draft": False, "prerelease": "-" in t}
                                                 for t in reversed(tags)])
            if m[2] == "releases/latest":
                return httpx.Response(200, json={"tag_name": list(tags)[-1]})
            if m[3]:
                return httpx.Response(200 if m[3] in tags else 404, json={"tag_name": m[3]})
            if m[4]:
                return httpx.Response(200, json={"sha": SHA, "tag": m[4]}) if m[4] in tags else httpx.Response(404)
            # the tarball of a commit: GitHub sends it from codeload; the commit's tag is the newest asked
            tag = self.asked_tag(m[1])
            return httpx.Response(302, headers={"Location": f"https://codeload.github.com/x?repo={m[1]}&tag={tag}"})
        return super().__call__(request)

    def asked_tag(self, repo: str) -> str:
        for method, path in reversed(self.calls):
            if path.startswith(f"/repos/{repo}/commits/"):
                return path.rsplit("/", 1)[1]
        raise AssertionError("no commit asked for")


@pytest.fixture
def gh(env, monkeypatch):  # noqa: F811
    f = FakeReleases()
    monkeypatch.setattr(github_app, "http", lambda: httpx.Client(transport=httpx.MockTransport(f), timeout=5))
    github_app._tokens.clear()
    github_app.save(CONVERSION)
    made = {"env": env, "fake": f, "client": env["client"], "james": app_token(env["data"], "james", "iPhone")}
    connect(made)                    # installation 77, on pointman-ai, linked to ws_1
    return made


def release(c, repo: str, tag: str, action: str = "released", installation: int = 77, **rel):
    return signed(c, "release", {"action": action, "installation": {"id": installation},
                                 "repository": {"full_name": repo}, "release": {"tag_name": tag, **rel}})


def catalogue(c, headers) -> dict:
    """The catalogue's packages (ListPackages, one page of all), by id."""
    r = c.get("/v1/packages", headers=headers, params={"limit": 200})
    assert r.status_code == 200 and not r.json().get("page", {}).get("next"), r.text
    return {p["id"]: p for p in r.json().get("packages", [])}


def versions(c, headers, ext: str) -> list[dict]:
    """A package's versions, newest first (ListPackageVersions, one page of all): each {version, state}."""
    r = c.get(f"/v1/packages/{ext}/versions", headers=headers)
    assert r.status_code == 200 and not r.json().get("page", {}).get("next"), r.text
    return r.json().get("versions", [])


def approved(*numbers: str) -> list[dict]:
    """These versions, each approved: what `versions` answers when none waits for an owner's OK."""
    return [{"version": v, "state": "STATE_APPROVED"} for v in numbers]


def listed(c, headers) -> dict:
    """The workspace's extensions (ListExtensions), by id."""
    r = c.get("/v1/workspaces/ws_1/extensions", headers=headers)
    assert r.status_code == 200, r.text
    return {e["id"]: e for e in r.json()["extensions"]}


def until(fn, seconds: float = 5.0):
    """The release is fetched on its own thread: wait for what it should have done."""
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if got := fn():
            return got
        time.sleep(0.05)
    raise AssertionError("it didn't happen")


def other_workspace(data) -> dict:
    conn = db.connect(data / "board.db")
    conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
    olive = db.ensure_member(conn, "olive", "Olive", "human", None)
    conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (olive,))
    conn.execute("INSERT INTO workspace_members VALUES (2, ?, 'owner', 0)", (olive,))
    conn.close()
    return make_token(data, "olive", "member", "human")


def test_a_release_joins_its_workspaces_catalogue_and_is_served_only_there(gh):
    c, james = gh["client"], gh["james"]
    assert "rota" not in catalogue(c, james)
    assert c.get("/v1/extensions/rota/package", headers=james).status_code == 404

    assert release(c, "pointman-ai/mb-rota", "v0.6.0").status_code == 202
    rota = until(lambda: catalogue(c, james).get("rota"))
    assert rota["version"] == "0.6.0" and [k["kind"] for k in rota["commands"]] == ["rota.status"]
    assert {k: rota["source"][k] for k in ("repo", "tag", "commit")} == \
        {"repo": "pointman-ai/mb-rota", "tag": "v0.6.0", "commit": SHA}
    assert {"resolve", "blender"} <= set(catalogue(c, james))          # core's own are still there
    # its commands are jobs as core's own are (MB-276: the apps' Swap now was refused as an unknown kind), for a
    # machine whose node says it runs the extension (CreateJob checks: typed/jobs.py)
    beat = {"hostname": "studio", "extensions": [{"id": "rota", "version": "0.6.0", "state": "running"}]}
    assert c.post("/api/agent/heartbeat", json={"info": beat}, headers=gh["env"]["mac"]).status_code == 200
    machine(gh["env"], "studio")                                # as core has heard of it, so a job can name it
    job = c.post("/v1/workspaces/ws_1/jobs", json={"job": {"kind": "rota.status", "machine": {"name": "studio"}}},
                 headers=james)
    assert job.status_code == 201, job.text
    assert c.post("/v1/workspaces/ws_1/jobs", json={"job": {"kind": "rota.nope"}}, headers=james).status_code == 400

    # the package core made: its hash names it, and only what the repo's code is went in
    r = c.get("/v1/extensions/rota/package", headers=james)
    assert r.status_code == 200 and r.headers["x-mb-version"] == "0.6.0"
    assert hashlib.sha256(r.content).hexdigest() == r.headers["x-mb-sha256"] == rota["source"]["sha256"]
    with tarfile.open(fileobj=io.BytesIO(r.content), mode="r:gz") as tar:
        members = {m.name: m for m in tar.getmembers()}
        assert sorted(members) == ["README.md", "extension.toml", "rota/__init__.py"]
        assert all(m.mtime == 0 and m.mode == 0o644 and m.isfile() for m in members.values())
    # the same files pack to the same bytes, gzip header and all
    again = extension_releases.pack(extension_releases._files(tarball(rota_files())))
    assert again == (r.content, r.headers["x-mb-sha256"])
    assert r.content[4:8] == b"\x00\x00\x00\x00"                         # no time in the gzip header

    # a node of this workspace sees it, and health's latest is its version
    assert c.get("/v1/extensions/rota/package", headers=gh["env"]["mac"]).status_code == 200
    assert "rota" in catalogue(c, gh["env"]["mac"])                    # with what its detect paths are, as a node reads
    from messageboard.server.v1 import health
    conn = db.connect(gh["env"]["data"] / "board.db")
    try:
        assert health.catalogue(type("R", (), {"app": gh["env"]["app"]})(), conn, 1)["rota"] == "0.6.0"
    finally:
        conn.close()
    # it's in the workspace's extensions, with where it came from, and can be added to a machine
    ws = listed(c, james)
    assert ws["rota"]["kind"] == "KIND_EXTENSION" and ws["rota"]["source"]["tag"] == "v0.6.0"
    assert ws["rota"]["source"]["repo"] == "pointman-ai/mb-rota"

    # another workspace never sees it
    olive = other_workspace(gh["env"]["data"])
    assert "rota" not in catalogue(c, olive)
    assert c.get("/v1/extensions/rota/package", headers=olive).status_code == 404

    # a newer release becomes the latest; the old version stays kept
    gh["fake"].releases["pointman-ai/mb-rota"]["v0.7.0"] = rota_files("0.7.0")
    release(c, "pointman-ai/mb-rota", "v0.7.0")
    until(lambda: catalogue(c, james)["rota"]["version"] == "0.7.0")
    assert c.get("/v1/extensions/rota/package", headers=james).headers["x-mb-version"] == "0.7.0"


def test_a_release_coming_in_tells_the_apps(gh):
    """An extension.updated for each release that joins the catalogue, so the apps' Extensions page lists it again (it
    read 0.3.0 with 0.4.1 out: James, thread 9921 [14478]); the same release again is nothing new."""
    c, james = gh["client"], gh["james"]

    def changes(after):
        got = c.get("/v1/workspaces/ws_1/events", params={"after": after, "limit": 500}, headers=james).json()
        return [e["extensionUpdated"] for e in got.get("events", []) if "extensionUpdated" in e]

    def cursor():
        return c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]["id"]

    after = cursor()
    release(c, "pointman-ai/mb-rota", "v0.6.0")
    until(lambda: catalogue(c, james).get("rota"))
    assert until(lambda: changes(after)) == [{"extension": {"id": "rota"}, "change": "CHANGE_CHANGED"}]   # by nobody
    after = cursor()
    release(c, "pointman-ai/mb-rota", "v0.6.0")                  # delivered twice: kept once, said once
    gh["fake"].releases["pointman-ai/mb-rota"]["v0.7.0"] = rota_files("0.7.0")
    release(c, "pointman-ai/mb-rota", "v0.7.0")
    until(lambda: catalogue(c, james)["rota"]["version"] == "0.7.0")
    assert until(lambda: changes(after)) == [{"extension": {"id": "rota"}, "change": "CHANGE_CHANGED"}]


def test_only_released_releases_from_a_connected_installation_come_in(gh):
    c, james, fake = gh["client"], gh["james"], gh["fake"]
    fake.releases["pointman-ai/mb-rota"]["v0.7.0-rc1"] = rota_files("0.7.0-rc1")
    release(c, "pointman-ai/mb-rota", "v0.6.0", action="published")      # its `released` twin is the one taken
    release(c, "pointman-ai/mb-rota", "v0.7.0-rc1", prerelease=True)
    release(c, "pointman-ai/mb-rota", "v0.6.0", draft=True)
    release(c, "pointman-ai/mb-rota", "v0.6.0", installation=5)          # not this workspace's installation
    release(c, "pointman-ai/message-board", "v1.0.0")                    # not an extension's repo
    time.sleep(0.3)
    assert "rota" not in catalogue(c, james)
    assert not any("/releases" in p or "/tarball" in p for _, p in fake.calls)


def test_a_release_that_doesnt_check_isnt_kept(gh):
    c, james, fake = gh["client"], gh["james"], gh["fake"]

    def add(repo, tag=None):
        return c.post("/v1/workspaces/ws_1/extensions", json={"repo": repo, "tag": tag}, headers=james)

    fake.releases["pointman-ai/mb-rota"]["v0.9.0"] = rota_files("0.8.0")
    r = add("pointman-ai/mb-rota", "v0.9.0")
    assert r.status_code == 400 and "the tag and the version must match" in r.json()["error"]["message"]
    fake.releases["pointman-ai/mb-other"] = {"v1.0.0": rota_files("1.0.0")}             # says id rota
    r = add("pointman-ai/mb-other")
    assert r.status_code == 400 and "it must be 'other'" in r.json()["error"]["message"]
    fake.releases["pointman-ai/mb-svc"] = {"v1.0.0": {"extension.toml": "\n".join(
        MANIFEST.format(id="svc", version="1.0.0", run="").splitlines()[:8])}}     # a service: no [run], no commands
    r = add("pointman-ai/mb-svc")
    assert r.status_code == 400 and "nothing for a node to run" in r.json()["error"]["message"]
    fake.releases["pointman-ai/mb-github"] = {"v9.0.0": rota_files("9.0.0", "github")}    # GitHub's half is one repo's
    r = add("pointman-ai/mb-github")
    assert r.status_code == 409 and "one core ships" in r.json()["error"]["message"]
    assert add("pointman-ai/rota").status_code == 400                                     # not mb-<id>
    r = add("jamescalam/mb-karpathy")
    assert r.status_code == 403 and "jamescalam's repos" in r.json()["error"]["message"]
    assert "rota" not in catalogue(c, james)
    # paths that climb out, and links, are never unpacked
    with pytest.raises(extension_releases.ReleaseError, match="isn't safe"):
        extension_releases._files(tarball({"../escape": "x", **rota_files()}))
    buf = io.BytesIO(tarball(rota_files()))
    with tarfile.open(fileobj=buf, mode="r:gz") as tar:
        members = [(m, tar.extractfile(m).read() if m.isfile() else None) for m in tar.getmembers()]
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz") as tar:
        for m, data in members:
            tar.addfile(m, io.BytesIO(data) if data is not None else None)
        link = tarfile.TarInfo("pointman-ai-mb-rota-c0ffee0/rota/secrets")
        link.type, link.linkname = tarfile.SYMTYPE, "/etc/passwd"
        tar.addfile(link)
    with pytest.raises(extension_releases.ReleaseError, match="isn't a plain file"):
        extension_releases._files(out.getvalue())


def test_a_version_is_kept_once_even_if_its_tag_moves(gh):
    c, james, fake = gh["client"], gh["james"], gh["fake"]
    first = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota"}, headers=james)
    assert first.status_code == 201 and first.json()["extension"]["version"] == "0.6.0"
    # the same release again: nothing changes
    again = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota", "tag": "v0.6.0"},
                   headers=james)
    assert again.status_code == 201 and again.json()["extension"]["source"] == first.json()["extension"]["source"]
    # the tag moved to other files: refused, and the package stays the one kept
    fake.releases["pointman-ai/mb-rota"]["v0.6.0"] = {**rota_files(), "rota/extra.py": "x = 1\n"}
    moved = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota"}, headers=james)
    assert moved.status_code == 409 and "release it as a new version" in moved.json()["error"]["message"]
    r = c.get("/v1/extensions/rota/package", headers=james)
    assert r.headers["x-mb-sha256"] == first.json()["extension"]["source"]["sha256"]


def test_owners_add_and_take_out_others_cant(gh, monkeypatch):
    c, james, board = gh["client"], gh["james"], gh["env"]
    # an agent's token isn't a person's; a member who isn't an owner or admin can't either
    assert c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota"},
                  headers=board["scene"]).status_code == 403
    conn = db.connect(board["data"] / "board.db")
    conn.execute("UPDATE workspace_members SET role = 'member' WHERE member_id = "
                 "(SELECT id FROM members WHERE handle = 'james')")
    conn.close()
    assert c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota"},
                  headers=james).status_code == 403
    conn = db.connect(board["data"] / "board.db")
    conn.execute("UPDATE workspace_members SET role = 'owner' WHERE member_id = "
                 "(SELECT id FROM members WHERE handle = 'james')")
    conn.close()

    # until releases are signed, core is told whose repos it serves: pointman-ai's unless it's told
    for owners in ("jamescalam", ""):
        monkeypatch.setenv("MB_EXTENSION_OWNERS", owners)
        r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota"}, headers=james)
        assert r.status_code == 403 and "MB_EXTENSION_OWNERS" in r.json()["error"]["message"]
    for owners in ("jamescalam, Pointman-AI", "*"):
        monkeypatch.setenv("MB_EXTENSION_OWNERS", owners)
        assert extension_releases.owner_allowed("pointman-ai")
    monkeypatch.delenv("MB_EXTENSION_OWNERS")
    assert not extension_releases.owner_allowed("jamescalam")
    assert c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota"},
                  headers=james).status_code == 201

    assert c.delete("/v1/workspaces/ws_1/extensions/rota", headers=board["scene"]).status_code == 403
    assert c.delete("/v1/workspaces/ws_1/extensions/rota", headers=james).json() == {"versions": 1}
    assert "rota" not in catalogue(c, james)
    assert c.delete("/v1/workspaces/ws_1/extensions/rota", headers=james).status_code == 404
    conn = db.connect(board["data"] / "board.db")
    try:
        acts = [r["action"] for r in conn.execute("SELECT action FROM audit WHERE target = 'rota' ORDER BY id")]
    finally:
        conn.close()
    assert acts == ["extension.release", "extension.unlisted"]


def test_pointman_core_ext_lists_and_takes_out(gh):
    """One from its own repo comes in with the Rust `pointman add owner/repo` (core's POST …/extensions);
    `pointman core ext` lists the catalogue and takes one out."""
    import argparse

    from fastapi.testclient import TestClient

    from messageboard.cli import RemoteAdmin, core_ext
    http = TestClient(gh["env"]["app"], headers=gh["james"])
    ws = http.get("/v1/me").json()["me"]["workspaces"][0]["id"]
    added = http.post(f"/v1/workspaces/{ws}/extensions", json={"repo": "pointman-ai/mb-rota", "tag": None})
    assert added.status_code < 300 and added.json()["extension"]["source"]["tag"] == "v0.6.0", added.text
    admin = RemoteAdmin("", "", http=http)
    rows = core_ext(admin, argparse.Namespace(ext_action="list")).splitlines()
    assert any(r.split()[:3] == ["rota", "0.6.0", "pointman-ai/mb-rota"] for r in rows)
    assert any(r.split()[:3] == ["blender", "0.1.1", "pointman-ai/pointman-blender"] for r in rows)   # its own repo's
    out = core_ext(admin, argparse.Namespace(ext_action="remove", id="rota"))
    assert out.startswith("rota is out of the catalogue (1 version(s))")
    with pytest.raises(SystemExit, match="no such extension"):
        core_ext(admin, argparse.Namespace(ext_action="remove", id="rota"))


def test_every_version_is_kept_and_any_one_can_be_had(gh):
    """Versions as uv has them (James, thread 2255 [3342]): core lists every version it keeps, newest
    first, and gives the package of the one asked for."""
    c, james, mac = gh["client"], gh["james"], gh["env"]["mac"]
    for tag in ("v0.5.0", "v0.6.0", "v0.7.0"):
        gh["fake"].releases["pointman-ai/mb-rota"][tag] = rota_files(tag[1:])
        assert c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota", "tag": tag},
                      headers=james).status_code == 201
    assert versions(c, mac, "rota") == approved("0.7.0", "0.6.0", "0.5.0")
    r = c.get("/v1/extensions/rota/package?version=0.6.0", headers=mac)
    assert r.status_code == 200 and r.headers["x-mb-version"] == "0.6.0"
    assert hashlib.sha256(r.content).hexdigest() == r.headers["x-mb-sha256"]
    assert c.get("/v1/extensions/rota/package", headers=mac).headers["x-mb-version"] == "0.7.0"
    assert c.get("/v1/extensions/rota/package?version=0.4.0", headers=mac).status_code == 404
    # a default one, as every workspace has it from its repo (thread 9921 [12842])
    assert versions(c, mac, "blender") == approved("0.1.1")
    assert c.get("/v1/extensions/blender/package?version=0.1.1", headers=mac).status_code == 200
    assert c.get("/v1/extensions/blender/package?version=0.2.0", headers=mac).status_code == 404
    olive = other_workspace(gh["env"]["data"])
    assert c.get("/v1/packages/rota/versions", headers=olive).status_code == 404
    assert c.get("/v1/packages/nothing/versions", headers=mac).status_code == 404


def test_the_catalogue_reads_the_newest_first_and_says_a_left_out_one_once(gh, caplog):
    """AGC-17 (thread 16150): the v1 clients core's checks now refuse were parsed, and warned about, on every read
    of the catalogue (~90 times a minute), though a newer version of each was in. Newest first, an older one isn't
    read once a newer one is in; one left out is said once."""
    c, james = gh["client"], gh["james"]
    for tag in ("v0.5.0", "v0.6.0"):
        gh["fake"].releases["pointman-ai/mb-rota"][tag] = rota_files(tag[1:])
        assert c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota", "tag": tag},
                      headers=james).status_code == 201
    conn = db.connect(gh["env"]["data"] / "board.db")
    conn.execute("UPDATE extension_releases SET manifest = 'not a manifest', sha256 = ? "
                 "WHERE ext = 'rota' AND version = '0.5.0'", ("a" * 64,))
    caplog.set_level("WARNING", logger=extension_releases.log.name)
    for _ in range(3):
        assert extension_releases.catalogue(conn, workspace_id=1)["rota"].manifest.extension.version == "0.6.0"
    assert not [r for r in caplog.records if "left out" in r.getMessage()], "0.5.0 is older: never read"
    conn.execute("UPDATE extension_releases SET manifest = 'not a manifest either', sha256 = ? "
                 "WHERE ext = 'rota' AND version = '0.6.0'", ("b" * 64,))
    for _ in range(3):
        assert "rota" not in extension_releases.catalogue(conn, workspace_id=1)
    said = sorted(r.getMessage().split(" left out")[0] for r in caplog.records if "left out" in r.getMessage())
    assert said == ["extensions: rota 0.5.0", "extensions: rota 0.6.0"], said


def test_a_node_gets_only_the_versions_it_runs(gh):
    """AGC-94: a node says its version in its User-Agent (`pointman/0.5.0`), and a release whose `[extension] node`
    leaves it out isn't served to it: neither listed nor the newest package; asked for by name, a 409 that says
    why. A caller that doesn't say (an app) is served every version, as before."""
    c, james, mac = gh["client"], gh["james"], gh["env"]["mac"]
    gh["fake"].releases["pointman-ai/mb-rota"]["v0.7.0"] = {
        **rota_files("0.7.0"), "extension.toml": rota_files("0.7.0")["extension.toml"].replace(
            'node = ">=0.1,<1"', 'node = ">=0.6"')}
    for tag in ("v0.6.0", "v0.7.0"):
        assert c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota", "tag": tag},
                      headers=james).status_code == 201
    old, new = {**mac, "User-Agent": "pointman/0.5.0"}, {**mac, "User-Agent": "pointman/0.6.0"}
    assert versions(c, mac, "rota") == versions(c, new, "rota") == approved("0.7.0", "0.6.0")
    assert versions(c, old, "rota") == approved("0.6.0")
    assert c.get("/v1/extensions/rota/package", headers=mac).headers["x-mb-version"] == "0.7.0"
    assert c.get("/v1/extensions/rota/package", headers=new).headers["x-mb-version"] == "0.7.0"
    assert c.get("/v1/extensions/rota/package", headers=old).headers["x-mb-version"] == "0.6.0"
    r = c.get("/v1/extensions/rota/package?version=0.7.0", headers=old)
    assert r.status_code == 409 and r.json()["error"]["code"] == "node_too_old", r.text
    assert c.get("/v1/extensions/rota/package?version=0.7.0", headers=new).status_code == 200
    # every version needs a newer node: the list says so, rather than "not found"
    conn = db.connect(gh["env"]["data"] / "board.db")
    conn.execute("DELETE FROM extension_releases WHERE ext = 'rota' AND version = '0.6.0'")
    r = c.get("/v1/packages/rota/versions", headers=old)
    assert r.status_code == 409 and "no version of rota runs on pointman 0.5.0; the latest requires >=0.6" in r.text, r.text
    r = c.get("/v1/extensions/rota/package", headers=old)      # the package says the same (AGC-97), not 404
    assert r.status_code == 409 and r.json()["error"]["code"] == "node_too_old", r.text
    assert "the latest requires >=0.6" in r.text, r.text
    assert c.get("/v1/extensions/nothing/package", headers=old).status_code == 404
    assert versions(c, new, "rota") == approved("0.7.0")


def test_a_release_core_can_no_longer_read_is_left_out_of_its_versions(gh):
    """AGC-94 (review of PR 237): an old release whose stored manifest core's checks have since refused, beside one
    it reads, isn't listed, and an old node's fallback to the newest it runs passes it by, rather than a 500."""
    c, james, mac = gh["client"], gh["james"], gh["env"]["mac"]
    gh["fake"].releases["pointman-ai/mb-rota"]["v0.7.0"] = {
        **rota_files("0.7.0"), "extension.toml": rota_files("0.7.0")["extension.toml"].replace(
            'node = ">=0.1,<1"', 'node = ">=0.6"')}
    for tag in ("v0.5.0", "v0.6.0", "v0.7.0"):
        gh["fake"].releases["pointman-ai/mb-rota"].setdefault(tag, rota_files(tag[1:]))
        assert c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota", "tag": tag},
                      headers=james).status_code == 201
    conn = db.connect(gh["env"]["data"] / "board.db")
    conn.execute("UPDATE extension_releases SET manifest = 'not a manifest', sha256 = ? "
                 "WHERE ext = 'rota' AND version = '0.6.0'", ("a" * 64,))
    old = {**mac, "User-Agent": "pointman/0.5.0"}
    assert versions(c, mac, "rota") == approved("0.7.0", "0.5.0")
    assert versions(c, old, "rota") == approved("0.5.0")
    r = c.get("/v1/extensions/rota/package", headers=old)
    assert r.status_code == 200 and r.headers["x-mb-version"] == "0.5.0", r.text
    assert c.get("/v1/extensions/rota/package?version=0.6.0", headers=old).status_code == 404


def test_an_owner_adds_one_by_its_name(gh):
    """`pointman add rota` (James, thread 2255 [3341]): only a name, and core finds its mb-<name> repo on
    an account the workspace installed the App on."""
    c, james = gh["client"], gh["james"]
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "rota"}, headers=james)
    assert r.status_code == 201 and r.json()["extension"]["source"]["repo"] == "pointman-ai/mb-rota"
    assert r.json()["extension"]["version"] == "0.6.0"
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "nothing"}, headers=james)
    assert r.status_code == 404 and r.json()["error"]["message"] == \
        "no pointman-ai/pointman-nothing that the GitHub App can see"
    # a release it doesn't have: it says which it has (James, thread 2255 [3393])
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "rota", "tag": "v0.5.1"}, headers=james)
    assert r.status_code == 404 and r.json()["error"]["message"] == \
        "pointman-ai/mb-rota has no release v0.5.1: its releases are v0.6.0"
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota", "tag": "v0.5.1"}, headers=james)
    assert r.json()["error"]["message"] == "pointman-ai/mb-rota has no release v0.5.1: its releases are v0.6.0"
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "github"}, headers=james)   # GitHub's half: one repo
    assert r.status_code == 404 and r.json()["error"]["message"] == \
        "the GitHub App can't see pointman-ai/pointman-github"
    # one core shipped once, taken out: its own repo brings it back (thread 9921 [12842])
    assert c.delete("/v1/workspaces/ws_1/extensions/blender", headers=james).json() == {"versions": 1}
    gh["fake"].releases["pointman-ai/pointman-blender"] = {"v0.1.2": rota_files("0.1.2", "blender")}
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "blender"}, headers=james)
    assert r.status_code == 201 and r.json()["extension"]["source"]["repo"] == "pointman-ai/pointman-blender", r.text
    assert r.json()["extension"]["version"] == "0.1.2"
    assert c.post("/v1/workspaces/ws_1/extensions", json={"repo": "rota"}, headers=gh["env"]["scene"]).status_code == 403


def test_install_on_a_machine_with_a_range(gh):
    """`pointman add rota==0.6.0 --node studio`: the job carries the range for that node to keep to."""
    c, james, mac = gh["client"], gh["james"], gh["env"]["mac"]
    c.post("/v1/workspaces/ws_1/extensions", json={"repo": "rota"}, headers=james)
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio"}}, headers=mac)
    ask = {"nodes": [machine(gh["env"], "studio")], "want": ">=0.1,<1"}
    r = c.post("/v1/workspaces/ws_1/extensions/rota:install", json={**ask, "want": "soon"}, headers=james)
    assert r.status_code == 400 and "isn't a version range" in r.json()["error"]["message"]
    r = c.post("/v1/workspaces/ws_1/extensions/rota:install", json=ask, headers=james)
    assert r.status_code == 200, r.text
    req = c.post("/api/requests/claim", json={"kinds": ["extension.install"], "machine": "studio"}, headers=mac).json()
    assert req["params"] == {"id": "rota", "version": "0.6.0", "want": ">=0.1,<1"}


def test_repos_are_named_pointman_and_the_old_mb_names_still_count(gh):
    """James, thread 2255 [3392]: extension repos are pointman-<id> on GitHub. A name finds pointman-rota
    before the old mb-rota, and a release of either joins the catalogue."""
    c, james, fake = gh["client"], gh["james"], gh["fake"]
    fake.releases["pointman-ai/pointman-rota"] = {"v0.7.0": rota_files("0.7.0")}
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "rota"}, headers=james)
    assert r.status_code == 201 and r.json()["extension"]["source"]["repo"] == "pointman-ai/pointman-rota"
    assert not any("/mb-rota/" in path for _, path in fake.calls)           # the new name was enough
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota"}, headers=james)   # 0.6.0
    assert r.status_code == 201 and r.json()["extension"]["version"] == "0.7.0"         # the newest stays the latest
    assert versions(c, james, "rota") == approved("0.7.0", "0.6.0")

    fake.releases["pointman-ai/pointman-rota"]["v0.8.0"] = rota_files("0.8.0")
    release(c, "pointman-ai/pointman-rota", "v0.8.0")
    rota = until(lambda: catalogue(c, james)["rota"]["version"] == "0.8.0" and catalogue(c, james)["rota"])
    assert rota["source"]["repo"] == "pointman-ai/pointman-rota"
    fake.releases["pointman-ai/pointman-other"] = {"v1.0.0": rota_files("1.0.0")}          # says id rota
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/pointman-other"}, headers=james)
    assert r.status_code == 400 and "the repo's name without pointman-" in r.json()["error"]["message"]


GITHUB_HALF = """
[permissions]
secrets = ["github.*"]

[[credentials]]
id = "account"
title = "GitHub account"
item = "github.{label}"

[[commands]]
kind = "github.add"
title = "Add a GitHub account"
params = { type = "object", properties = { name = { type = "string" } } }
slash = "add"
form = "account"
summary = "Add a GitHub account for every node"
"""


def github_files(version: str = "0.1.0") -> dict[str, str]:
    files = rota_files(version, "github")
    files["extension.toml"] += GITHUB_HALF
    return files


def test_githubs_machine_half_comes_from_its_own_repo_and_is_one_github(gh):
    """GitHub's App stays in core, and its part on machines (gh, sign-in, the viewer) is the github extension
    from pointman-ai/pointman-github (James, thread 649 [4668]–[4673]): that repo alone takes the name, and
    the workspace has one GitHub, with one /github."""
    c, james, fake, mac = gh["client"], gh["james"], gh["fake"], gh["env"]["mac"]
    fake.releases["pointman-ai/mb-github"] = {"v0.1.0": github_files()}
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-github"}, headers=james)
    assert r.status_code == 409 and "one core ships" in r.json()["error"]["message"]
    release(c, "pointman-ai/mb-github", "v0.1.0")
    fake.releases["pointman-ai/pointman-github"] = {"v0.1.0": github_files()}
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "github"}, headers=james)
    assert r.status_code == 201 and r.json()["extension"]["source"]["repo"] == "pointman-ai/pointman-github", r.text
    assert c.get("/v1/extensions/github/package", headers=mac).status_code == 200
    fake.releases["pointman-ai/pointman-github"]["v0.2.0"] = github_files("0.2.0")
    release(c, "pointman-ai/pointman-github", "v0.2.0")
    until(lambda: catalogue(c, james).get("github", {}).get("version") == "0.2.0")

    def github():
        r = c.get("/v1/workspaces/ws_1/extensions", headers=james)
        mine = [e for e in r.json()["extensions"] if e["id"] == "github"]
        assert len(mine) == 1
        return mine[0]
    e = github()
    assert e["runsIn"] == "RUNS_IN_CORE" and e["adds"] == ["ADDS_COMMANDS", "ADDS_LINKS", "ADDS_ACCOUNTS"]
    assert "nodes" not in e and "hookUrl" in e["github"]                   # the App's, as before
    c.post("/api/agent/heartbeat", headers=mac, json={"info": {"hostname": "studio", "extensions": [
        {"id": "github", "version": "0.2.0", "state": "running"}]}})
    assert [(n["machine"]["name"], n["version"]) for n in github()["nodes"]] == [("studio", "0.2.0")]

    # the "/" menu: core's /github with the extension's verbs, once it's on a machine
    r = c.post("/v1/node/health", headers=mac, json={"machine": "studio", "parts": [
        {"id": "extension/github", "kind": "extension", "name": "GitHub", "version": "0.2.0", "state": "ok"}]})
    assert r.status_code < 300, r.text
    menu = [x for x in c.get("/v1/workspaces/ws_1/commands", headers=james).json()["commands"] if x["name"] == "github"]
    assert len(menu) == 1 and menu[0]["extension"] == {"id": "github"}
    assert [v["name"] for v in menu[0]["verbs"]] == ["get", "add"]       # the API's get (run), the extension's add
    assert menu[0]["verbs"][-1]["form"] == "account"
    assert menu[0]["args"][0]["choices"] == ["get", "add"]
    assert [(a["name"], a.get("verbs")) for a in menu[0]["args"][1:]] == [("words", ["get"]), ("name", ["add"])]
    # posted, the extension's go to its machine, and core's get is run, not posted
    from tests.fake_waker import channel
    ch = f"ch_{channel(gh['env']['data'], 'GitHub', 'james', 'hi')}"

    def post(text):
        return c.post("/v1/workspaces/ws_1/posts", headers=james, json={
            "channel": {"id": ch}, "blocks": [{"text": {"markdown": text}}]})
    # a form verb opens its form in the app: posted, it starts no job (EXT-197)
    for text, said in (("/github add work", "Open /github add in the app to fill in its GitHub account"),
                       ("/github frob", "/github takes one of: get, add"), ("/github", "/github takes one of: get, add")):
        r = post(text)
        assert r.status_code == 201, r.text
        [reply] = c.get("/v1/workspaces/ws_1/posts", headers=james, params={
            "in_thread": r.json()["post"]["id"]}).json()["posts"][1:]
        assert reply["blocks"][0]["text"]["markdown"] == f"Didn't run: {said}"
    conn = db.connect(gh["env"]["data"] / "board.db")
    try:
        assert not conn.execute("SELECT 1 FROM requests WHERE kind = 'github.add'").fetchall()
    finally:
        conn.close()
    assert "run, not posted" in post("/github get").json()["error"]["message"]
    assert catalogue(c, james)["github"]["source"]["repo"] == "pointman-ai/pointman-github"


def test_a_profile_is_released_as_an_extension(gh):
    """An agent profile (an extension with [agent], thread 7431) is released as any other: core takes it into
    the catalogue though it has no process, unless its permission rules are ones a grant would refuse."""
    from tests.test_agent_profiles import LOUPE

    c, james, fake = gh["client"], gh["james"], gh["fake"]
    loupe = LOUPE.format(more="")
    fake.releases["pointman-ai/pointman-loupe"] = {"v0.3.0": {"extension.toml": loupe, "AGENT.md": "You design.\n"}}
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "loupe"}, headers=james)
    assert r.status_code == 201 and r.json()["extension"]["version"] == "0.3.0", r.text
    assert "loupe" in catalogue(c, james)
    fake.releases["pointman-ai/pointman-loupe"]["v0.4.0"] = {"extension.toml": loupe.replace(
        '"0.3.0"', '"0.4.0"').replace('rules = ["Bash(xcodebuild:*)"]', 'rules = ["Bash(sudo rm:*)"]')}
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "loupe", "tag": "v0.4.0"}, headers=james)
    assert r.status_code == 400 and "permissions.rules: 'Bash(sudo rm:*)': nothing as another user" in \
        r.json()["error"]["message"], r.text


def test_a_process_with_a_behaviour_keeps_its_skill_and_stays_a_process(gh):
    """pointman-resolve's editing rules ship with it (James, thread 10399 [14550]): a process carrying a [behavior] is
    packed with its skill file and folder, which its nodes add to every wake, and the workspace's list has it as a
    process, its state its nodes', adding guidance. Not a behaviour an agent is granted."""
    from messageboard.server import agent_extensions
    from tests.test_behaviors import RESOLVE

    c, james, fake = gh["client"], gh["james"], gh["fake"]
    fake.releases["pointman-ai/pointman-cutter"] = {"v0.5.0": {
        "extension.toml": RESOLVE.replace('id = "resolve"', 'id = "cutter"'), "pointman_resolve/__init__.py": "\n",
        "SKILLS.md": "---\nname: resolve\n---\nKeep the timeline clean.\n", "skills/markers.md": "Markers.\n",
        "skills/colours/blocks.md": "By block type.\n"}}
    r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "cutter"}, headers=james)
    assert r.status_code == 201, r.text
    r = c.get("/v1/extensions/cutter/package", headers=james)
    with tarfile.open(fileobj=io.BytesIO(r.content), mode="r:gz") as tar:
        assert sorted(tar.getnames()) == ["SKILLS.md", "extension.toml", "pointman_resolve/__init__.py",
                                          "skills/colours/blocks.md", "skills/markers.md"]
        assert tar.extractfile("SKILLS.md").read() == b"---\nname: resolve\n---\nKeep the timeline clean.\n"

    def cutter() -> dict:
        return listed(c, james)["cutter"]

    got = cutter()
    assert (got["kind"], got["runsIn"], got["adds"], got["state"], got.get("agents")) == \
        ("KIND_EXTENSION", "RUNS_IN_NODE", ["ADDS_GUIDANCE"], "STATE_AVAILABLE", None)
    hb = {"hostname": "studio", "extensions": [{"id": "cutter", "version": "0.5.0", "state": "running"}]}
    assert c.post("/api/agent/heartbeat", json={"info": hb}, headers=gh["env"]["mac"]).status_code == 200
    got = cutter()
    assert got["state"] == "STATE_READY" and [n["machine"]["name"] for n in got["nodes"]] == ["studio"]
    conn = db.connect(gh["env"]["data"] / "board.db")
    try:
        assert "cutter" not in agent_extensions.behaviours(gh["env"]["app"].state.ctx.registry, conn, 1)
    finally:
        conn.close()



def test_gemini_isnt_a_default_until_it_runs():
    """Core refuses gemini until its client runs through the ACP host (AGC-21, AGC-35), so no workspace's catalogue
    gets it by default; the clients that run (claude, codex) still do (cairn, thread 16144 [16231]). conftest swaps
    defaults() out for every test, so this reads the list it parses (settings.py's default must match it:
    test_settings)."""
    wanted = [x.strip() for x in extension_releases.DEFAULTS.split(",")]
    assert "gemini" not in wanted
    assert {"claude", "codex", "spacesheep"} <= set(wanted)
    assert all(extension_releases.NAME.match(x) for x in wanted)


def test_a_release_gives_its_robot_its_face(gh):
    """EXT-85 (James, thread 21109 [21413]): a release whose manifest names an `avatar` gives the extension's robot
    that face, at once if the robot is there already, and again at its next post if it's lost it. A release whose
    avatar is missing or isn't an image isn't kept."""
    from PIL import Image

    from messageboard.server import avatars
    from tests.fake_waker import channel, kept
    from tests.test_extension_accounts import running
    from tests.test_typed_conversations import NEXT

    c, james, fake, env = gh["client"], gh["james"], gh["fake"], gh["env"]
    data = env["data"]

    def png(colour) -> bytes:
        out = io.BytesIO()
        Image.new("RGB", (64, 64), colour).save(out, "PNG")
        return out.getvalue()

    def with_avatar(version: str, **more) -> dict:
        files = rota_files(version)
        files["extension.toml"] = files["extension.toml"].replace('platforms = [', 'avatar = "icon.png"\nplatforms = [')
        return {**files, **more}

    def face() -> str | None:
        return kept(data, "SELECT avatar_sha FROM members WHERE extension = 'rota'")

    def post() -> None:
        ch = f"ch_{channel(data, 'Pages', 'james', 'hi')}"
        r = c.post(f"{NEXT}/posts", headers=env["mac"],
                   json={"channel": {"id": ch}, "blocks": [{"text": {"markdown": "A comment"}}],
                         "asExtension": {"id": "rota"}})
        assert r.status_code == 201, r.text

    assert release(c, "pointman-ai/mb-rota", "v0.6.0").status_code == 202
    until(lambda: catalogue(c, james).get("rota"))
    running(env, "rota")
    post()                                                        # its robot, made without a face
    assert kept(data, "SELECT kind FROM members WHERE extension = 'rota'") == "robot" and face() is None

    fake.releases["pointman-ai/mb-rota"]["v0.7.0"] = with_avatar("0.7.0", **{"icon.png": png((40, 90, 200))})
    assert release(c, "pointman-ai/mb-rota", "v0.7.0").status_code == 202
    want = hashlib.sha256(avatars.square(png((40, 90, 200)))).hexdigest()
    assert until(lambda: face() == want)                          # at once, as the release lands

    kept(data, "UPDATE members SET avatar_sha = NULL WHERE extension = 'rota' RETURNING id")
    post()                                                        # lost, then back at its next post
    assert face() == want

    for version, files, why in [
        ("0.8.0", with_avatar("0.8.0"), "which isn't in the release"),
        ("0.8.1", with_avatar("0.8.1", **{"icon.png": b"not an image"}), "isn't an image"),
    ]:
        fake.releases["pointman-ai/mb-rota"][f"v{version}"] = files
        r = c.post("/v1/workspaces/ws_1/extensions", json={"repo": "pointman-ai/mb-rota", "tag": f"v{version}"},
                   headers=james)
        assert r.status_code == 400 and why in r.json()["error"]["message"], r.text
    assert catalogue(c, james)["rota"]["version"] == "0.7.0" and face() == want
