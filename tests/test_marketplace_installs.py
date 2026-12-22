"""Installing from the marketplace (docs/dev/marketplace.md, "Installing from it"; James, thread 9921 [12616]): core
asks the index about a repo outside MB_EXTENSION_OWNERS and its tier decides (a community one needs an owner's OK);
a public repo's release comes from GitHub's public API and download links, with no App installation, and its later
releases by polling. The index and GitHub are stand-ins (tests/test_extension_binary.py's, with public repos)."""

import re
from types import SimpleNamespace

import httpx
import pytest

from messageboard.server import db, ext_scope, extension_releases, github_app
from tests.conftest import FIXTURES
from tests.fake_ext_node import fetch_package
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_extension_binary import FakeBuilds, builds, source
from tests.test_extension_releases import approved, catalogue, other_workspace, rota_files, versions
from tests.test_github_app import CONVERSION, connect
from tests.test_v1 import app_token


class FakePublic(FakeBuilds):
    """GitHub where some repos are public: they answer calls with no token as the App's are answered, and their
    builds come from their download links on github.com. Anyone else's, with no token, is a 404."""

    def __init__(self):
        super().__init__()
        self.public: set[str] = set()
        self.anonymous: list[str] = []          # what was asked with no token
        self.limited = False                    # GitHub's hourly limit for calls with no token, used up

    def __call__(self, request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if request.url.host == "github.com" and \
                (m := re.fullmatch(r"/([^/]+/[^/]+)/releases/download/([^/]+)/([^/]+)", path)):
            self.anonymous.append(path)
            if m[1] not in self.public:
                return httpx.Response(404)
            n = self.asset_id(m[1], m[2], m[3]) - 1000
            return httpx.Response(302, headers={"Location": f"https://release-assets.githubusercontent.com/x?n={n}"})
        repo = re.fullmatch(r"/repos/([^/]+/[^/]+)(/.*)?", path)
        if request.url.host == "api.github.com" and repo and "authorization" not in request.headers:
            self.anonymous.append(path)
            if self.limited:
                return httpx.Response(403, headers={"x-ratelimit-remaining": "0"},
                                      json={"message": "API rate limit exceeded"})
            if repo[1] not in self.public:
                return httpx.Response(404, json={"message": "Not Found"})
            request.headers["authorization"] = "Bearer inst-77"      # answered as the App's are
        r = super().__call__(request)
        m = re.fullmatch(r"/repos/([^/]+/[^/]+)/releases/(latest|tags/[^/]+)", path)
        if m and r.status_code == 200:
            got = r.json()
            for a in got.get("assets", []):
                a["browser_download_url"] = f"https://github.com/{m[1]}/releases/download/{got['tag_name']}/{a['name']}"
            return httpx.Response(200, json=got)
        return r

    def publish(self, repo: str, tag: str, files: dict[str, str], assets: dict[str, bytes] | None = None) -> None:
        self.add(repo, tag, files, assets or {})
        self.public.add(repo)


class FakeIndex:
    """api.pointman.ai's /v1/marketplace/repos/{owner}/{repo}: a listed repo's card, else 404."""

    def __init__(self):
        self.cards: dict[str, dict] = {}
        self.asked: list[str] = []
        self.down: str | None = None            # "timeout", or "500"

    def list(self, repo: str, tier: str, version: str = "0.1.0") -> None:
        owner, name = repo.split("/")
        self.cards[repo.lower()] = {"id": name.removeprefix("pointman-"), "publisher": owner.lower(), "repo": repo,
                                    "version": version, "tier": tier, "install": f"pointman add {repo}"}

    def __call__(self, request: httpx.Request) -> httpx.Response:
        self.asked.append(request.url.path.removeprefix("/v1/marketplace/repos/"))
        assert request.url.host == "index.test" and request.url.path.startswith("/v1/marketplace/repos/")
        if self.down == "timeout":
            raise httpx.ConnectTimeout("timed out", request=request)
        if self.down:
            return httpx.Response(int(self.down), json={"error": {"code": "unavailable", "message": "down"}})
        card = self.cards.get(request.url.path.removeprefix("/v1/marketplace/repos/").lower())
        return httpx.Response(200, json=card) if card else \
            httpx.Response(404, json={"error": {"code": "not_found", "message": "isn't in the marketplace"}})


@pytest.fixture
def m(env, monkeypatch):  # noqa: F811
    gh, index = FakePublic(), FakeIndex()
    monkeypatch.setattr(github_app, "http", lambda: httpx.Client(transport=httpx.MockTransport(gh), timeout=5))
    monkeypatch.setattr(extension_releases, "index_http",
                        lambda: httpx.Client(transport=httpx.MockTransport(index), timeout=5))
    monkeypatch.setenv("MB_MARKETPLACE_URL", "https://index.test/")
    github_app._tokens.clear()
    github_app.save(CONVERSION)
    gh.releases.clear()
    gh.publish("acme/pointman-tickets", "v0.1.0", rota_files("0.1.0", "tickets"))
    gh.publish("someone/pointman-notes", "v0.1.0", rota_files("0.1.0", "notes"))
    gh.publish("spammer/pointman-spam", "v0.1.0", rota_files("0.1.0", "spam"))
    gh.publish("pointman-ai/pointman-rota", "v0.6.0", rota_files("0.6.0"))
    index.list("acme/pointman-tickets", "verified")
    index.list("someone/pointman-notes", "community")
    james = app_token(env["data"], "james", "iPhone")
    c = env["client"]

    def add(repo, tag=None, who=james, **more):
        return c.post("/v1/workspaces/ws_1/extensions", json={"repo": repo, "tag": tag, **more}, headers=who)

    def audit(action):
        conn = db.connect(env["data"] / "board.db")
        try:
            return [(r["target"], db.loads(r["detail"], {})) for r in conn.execute(
                "SELECT target, detail FROM audit WHERE action = ? ORDER BY id", (action,))]
        finally:
            conn.close()

    def poll():
        return extension_releases.poll(env["data"] / "board.db", extension_releases.taken(env["app"].state.ctx.registry))

    return SimpleNamespace(gh=gh, index=index, c=c, james=james, mac=env["mac"], scene=env["scene"], env=env,
                           add=add, audit=audit, poll=poll,
                           connect=lambda: connect({"client": c, "james": james}))


def error(r) -> dict:
    return r.json()["error"]


def test_the_index_decides_for_repos_outside_the_owners(m):
    # verified: added, by an owner or by one of the workspace's nodes
    r = m.add("acme/pointman-tickets", who=m.mac)
    assert r.status_code == 201, r.text
    assert r.json()["extension"]["version"] == "0.1.0" and r.json()["extension"]["source"]["repo"] == \
        "acme/pointman-tickets"
    assert m.index.asked == ["acme/pointman-tickets"]

    # community: a 409 the caller can tell apart, from a person or a node alike, until it's confirmed
    for who in (m.james, m.mac):
        r = m.add("someone/pointman-notes", who=who)
        assert r.status_code == 409 and error(r)["code"] == "unverified_publisher"
        assert {k: error(r)[k] for k in ("publisher", "repo", "tier")} == \
            {"publisher": "someone", "repo": "someone/pointman-notes", "tier": "community"}
        assert "unverified publisher" in error(r)["message"]
    assert m.add("someone/pointman-notes", who=m.scene, allowUnverified=True).status_code == 403   # an agent's own token
    assert "notes" not in catalogue(m.c, m.james)
    assert not any("pointman-notes" in p for p in m.gh.anonymous)               # GitHub wasn't asked
    assert m.audit("extension.unverified_added") == []

    # confirmed by one of the workspace's nodes, as an agent's `pointman add` does, with no card (James, 21796 [21893])
    r = m.add("someone/pointman-notes", who=m.mac, allowUnverified=True)
    assert r.status_code == 201 and r.json()["extension"]["version"] == "0.1.0"
    commit = r.json()["extension"]["source"]["commit"]
    assert m.audit("extension.unverified_added") == [
        ("notes", {"repo": "someone/pointman-notes", "tag": "v0.1.0", "commit": commit,
                   "tier": "community"})]
    # or by an owner, as the apps' confirm does
    m.gh.publish("someone/pointman-memo", "v0.1.0", rota_files("0.1.0", "memo"))
    m.index.list("someone/pointman-memo", "community")
    assert m.add("someone/pointman-memo", allowUnverified=True).status_code == 201
    assert [target for target, _ in m.audit("extension.unverified_added")] == ["notes", "memo"]
    # once in the catalogue, its other versions come in as its later releases do: a node pins one by its name
    m.gh.publish("someone/pointman-notes", "v0.0.9", rota_files("0.0.9", "notes"))
    r = m.add("notes", "v0.0.9", who=m.mac)
    assert r.status_code == 201 and r.json()["extension"]["version"] == "0.1.0"
    assert versions(m.c, m.mac, "notes") == approved("0.1.0", "0.0.9")
    assert len(m.audit("extension.unverified_added")) == 2

    # not listed (or blocked: the index lists neither): MB_EXTENSION_OWNERS, as before
    r = m.add("spammer/pointman-spam", allowUnverified=True)
    assert r.status_code == 403 and error(r)["message"] == \
        "core serves no extensions from spammer's repos (MB_EXTENSION_OWNERS)"
    assert not any("pointman-spam" in p for p in m.gh.anonymous)


def test_a_persons_slash_add_confirms_with_unverified(m):
    """`/add owner/repo --unverified`, typed by a person, is a confirm, as `pointman add --unverified` and the apps'
    button are (shipwright, thread 21796 [22007], EXT-88): without it, the warning and how to add it."""
    def run(args, who=m.james):
        return m.c.post("/v1/workspaces/ws_1/commands/add:run", headers=who, json={"args": args})     # RunCommand
    r = run("someone/pointman-notes")
    assert r.status_code == 409 and error(r)["code"] == "unverified_publisher", r.text
    assert error(r)["message"] == (
        "someone/pointman-notes is from someone, an unverified publisher: Pointman hasn't checked who they are or "
        "reviewed their extensions. It runs on your machines with what its extension.toml asks for. Add it only if "
        "you trust someone: `/add someone/pointman-notes --unverified`")
    assert "notes" not in catalogue(m.c, m.james) and m.audit("extension.unverified_added") == []
    assert run("someone/pointman-notes --unverified", who=m.scene).status_code == 403   # an agent's own token
    assert "an MCP server has no publisher" in error(run("docs --url https://docs.example/mcp --unverified"))["message"]
    r = run("someone/pointman-notes --unverified")
    assert r.status_code == 200, r.text
    assert r.json()["reply"].startswith("Brought Rota 0.1.0 into the workspace's catalogue.\nAdding **Rota** 0.1.0")
    assert [target for target, _ in m.audit("extension.unverified_added")] == ["notes"]


def test_official_ones_and_the_owners_own(m, monkeypatch):
    # pointman-ai is in MB_EXTENSION_OWNERS: the index isn't asked
    assert m.add("pointman-ai/pointman-rota").status_code == 201
    assert m.index.asked == []
    # outside it, the index's official is added as verified is
    m.gh.publish("pointman-ai/pointman-rota", "v0.7.0", rota_files("0.7.0"))
    m.index.list("pointman-ai/pointman-rota", "official", "0.7.0")
    monkeypatch.setenv("MB_EXTENSION_OWNERS", "")
    r = m.add("pointman-ai/pointman-rota", "v0.7.0", who=m.mac)
    assert r.status_code == 201 and r.json()["extension"]["version"] == "0.7.0"
    assert m.index.asked == ["pointman-ai/pointman-rota"]


def test_the_index_down_leaves_the_old_rule_saying_so(m, monkeypatch):
    m.index.down = "timeout"
    r = m.add("acme/pointman-tickets")
    assert r.status_code == 403 and error(r)["message"] == (
        "core serves no extensions from acme's repos (MB_EXTENSION_OWNERS), and the marketplace (https://index.test) "
        "couldn't say whether it lists acme/pointman-tickets (timed out): try again in a while")
    m.index.down = "500"
    r = m.add("acme/pointman-tickets")
    assert r.status_code == 403 and "(it answered 500): try again" in error(r)["message"]
    assert m.add("pointman-ai/pointman-rota").status_code == 201          # what the owners allow, as ever
    # `*`: any account the workspace installed the App on, which it hasn't on acme
    monkeypatch.setenv("MB_EXTENSION_OWNERS", "*")
    r = m.add("acme/pointman-tickets")
    assert r.status_code == 400 and error(r)["message"].startswith(
        "the GitHub App isn't installed on acme for this workspace: install it first, and the marketplace")
    assert not any("pointman-tickets" in p for p in m.gh.anonymous)

    # up again: an answer is kept a while, so a second add doesn't ask again
    m.index.down, m.index.asked = None, []
    assert m.add("acme/pointman-tickets").status_code == 201
    assert m.add("acme/pointman-tickets").status_code == 201
    assert m.index.asked == ["acme/pointman-tickets"]
    # an answer that isn't that repo's card is the index down too
    extension_releases._listings.clear()
    m.index.cards["acme/pointman-tickets"] = {"repo": "acme/pointman-other", "tier": "official"}
    r = m.add("acme/pointman-tickets")
    assert r.status_code == 400 and "(its answer wasn't that repo's card)" in error(r)["message"]


def test_a_public_repo_comes_without_the_app(m):
    # no App on pointman-ai for this workspace: GitHub's public API, with no token
    r = m.add("pointman-ai/pointman-rota")
    assert r.status_code == 201 and r.json()["extension"]["source"]["repo"] == "pointman-ai/pointman-rota"
    assert m.gh.anonymous == ["/repos/pointman-ai/pointman-rota/releases/latest",
                              "/repos/pointman-ai/pointman-rota/commits/v0.6.0",
                              f"/repos/pointman-ai/pointman-rota/tarball/{r.json()['extension']['source']['commit']}"]
    assert m.c.get("/v1/extensions/rota/package", headers=m.mac).headers["x-mb-version"] == "0.6.0"

    # a compiled one: each platform's build from its download link, not the API
    m.gh.publish("acme/pointman-tick", "v0.1.0", source(), builds())
    m.index.list("acme/pointman-tick", "verified")
    r = m.add("acme/pointman-tick")
    assert r.status_code == 201, r.text
    assert set(r.json()["extension"]["source"]["builds"]) == {"macos-arm64", "linux-x86_64"}
    assert [p for p in m.gh.anonymous if "/releases/download/" in p] == [
        "/acme/pointman-tick/releases/download/v0.1.0/tick-0.1.0-macos-arm64.tar.gz",
        "/acme/pointman-tick/releases/download/v0.1.0/tick-0.1.0-linux-x86_64.tar.gz"]
    assert sorted(m.gh.fetched) == [("tick-0.1.0-linux-x86_64.tar.gz", None), ("tick-0.1.0-macos-arm64.tar.gz", None)]
    assert not any("/releases/assets/" in p for _, p in m.gh.calls)

    # by its name: pointman-ai's (MB_EXTENSION_OWNERS) public repo; one that isn't there says where it looked
    m.c.delete("/v1/workspaces/ws_1/extensions/rota", headers=m.james)
    r = m.add("rota", who=m.mac)
    assert r.status_code == 201 and r.json()["extension"]["source"]["repo"] == "pointman-ai/pointman-rota"
    r = m.add("nothing")
    assert r.status_code == 404 and error(r)["message"] == "no public pointman-ai/pointman-nothing"

    # a private repo needs the App
    m.gh.add("pointman-ai/pointman-private", "v0.1.0", rota_files("0.1.0", "private"), {})
    r = m.add("pointman-ai/pointman-private")
    assert r.status_code == 404 and error(r)["message"] == (
        "pointman-ai/pointman-private isn't a public repo on GitHub, and the GitHub App isn't installed on pointman-ai "
        "for this workspace: install it first")
    # with the App, it comes through it, as before
    m.connect()
    n = len(m.gh.anonymous)
    assert m.add("pointman-ai/pointman-private").status_code == 201 and len(m.gh.anonymous) == n

    # GitHub's hourly limit for calls with no token, said as that
    m.gh.limited = True
    r = m.add("acme/pointman-tickets")
    assert r.status_code == 502 and "GitHub's hourly limit for calls without the GitHub App is used up" in \
        error(r)["message"]


def test_later_releases_of_public_repos_are_polled(m):
    # the defaults every workspace has from pointman-ai's repos (thread 9921 [12842]) are polled too: the index lists
    # each at its newest, so GitHub isn't asked
    defaults = {i: e for i, e in catalogue(m.c, m.james).items() if e["source"]["repo"].startswith("pointman-ai/")}
    # and gemini, which a workspace made before it left the defaults keeps (AGC-21, thread 16144), as live ones do;
    # desktop (EXT-235) was never one of core's folders, so the test board's fixtures have no copy of it
    assert set(defaults) == set(extension_releases.DEFAULTS.split(",")) - {"desktop"} | {"gemini"}
    for e in defaults.values():
        m.index.list(e["source"]["repo"], "official", e["version"])
    assert m.add("acme/pointman-tickets").status_code == 201               # listed: the index has its newest
    assert m.add("pointman-ai/pointman-rota").status_code == 201           # not listed, pointman-ai's: GitHub's
    assert m.add("someone/pointman-notes", allowUnverified=True).status_code == 201
    asked = len(m.gh.anonymous)
    assert m.poll() == 0
    assert m.gh.anonymous[asked:] == ["/repos/pointman-ai/pointman-rota/releases/latest"]   # nothing new: no more

    m.gh.publish("acme/pointman-tickets", "v0.2.0", rota_files("0.2.0", "tickets"))
    m.gh.publish("someone/pointman-notes", "v0.2.0", rota_files("0.2.0", "notes"))
    m.gh.publish("pointman-ai/pointman-rota", "v0.7.0", rota_files("0.7.0"))
    assert m.poll() == 1                                                   # only rota: the index hasn't seen the rest
    extension_releases._listings.clear()
    m.index.list("acme/pointman-tickets", "verified", "0.2.0")
    m.index.list("someone/pointman-notes", "community", "0.2.0")            # a community one's, as its first came in
    assert m.poll() == 2
    got = catalogue(m.c, m.james)
    assert (got["tickets"]["version"], got["notes"]["version"], got["rota"]["version"]) == ("0.2.0", "0.2.0", "0.7.0")
    assert [d["via"] for _, d in m.audit("extension.release")][-3:] == ["poll", "poll", "poll"]

    # one the index stops listing (blocked) gets no more; nor does one whose owner's App brings its own
    extension_releases._listings.clear()
    del m.index.cards["someone/pointman-notes"]
    m.gh.publish("someone/pointman-notes", "v0.3.0", rota_files("0.3.0", "notes"))
    m.connect()                                                            # the App, on pointman-ai
    m.gh.publish("pointman-ai/pointman-rota", "v0.8.0", rota_files("0.8.0"))
    asked = len(m.gh.anonymous)
    assert m.poll() == 0
    assert not any("pointman-rota" in p or "pointman-notes" in p for p in m.gh.anonymous[asked:])
    got = catalogue(m.c, m.james)
    assert (got["notes"]["version"], got["rota"]["version"]) == ("0.2.0", "0.7.0")


def fixture_files(ext: str) -> dict[str, str]:
    """A default extension's files as its repo's release has them (tests/fixtures/extensions: its folder's copy)."""
    return {name: data.decode() for name, data in extension_releases.folder_files(FIXTURES / ext).items()}


def test_a_workspace_from_the_folders_days_gets_the_repos_releases_once(m, monkeypatch, tmp_path):
    """Core's switch-over (thread 9921 [12842]): spacesheep and codex came from core's extensions/ folder, installed
    (`pm add`) and granted from there. Each now comes from its own pointman-ai repo, one patch on: fill puts each
    repo's newest release in every workspace's catalogue, fetching it once for all of them, and what was installed
    and granted carries over by its id, so `pointman upgrade` moves a node onto 0.2.1. Once per workspace: one an
    owner takes out stays out."""
    data = m.env["data"] / "board.db"
    conn = db.connect(data)
    try:
        # as a workspace was before: none of them in its catalogue, both installed on every node, spacesheep @scene's
        conn.execute("DELETE FROM extension_releases")
        conn.execute("DELETE FROM extension_defaults")
        james_id = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
        for ext in ("spacesheep", "codex"):
            ext_scope.put(conn, 1, ext, ext_scope.ALL, None, james_id)
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        conn.execute("INSERT INTO agent_settings (member_id, workspace_id, behaviors, source, updated_at) "
                     "VALUES (?, 1, ?, 'test', 0) ON CONFLICT (member_id) DO UPDATE SET behaviors = excluded.behaviors",
                     (scene, db.dumps(["spacesheep"])))
    finally:
        conn.close()
    olive = other_workspace(m.env["data"])
    assert "spacesheep" not in catalogue(m.c, m.james) and "spacesheep" not in catalogue(m.c, olive)
    m.gh.publish("pointman-ai/pointman-spacesheep", "v0.2.1", fixture_files("spacesheep"))
    m.gh.publish("pointman-ai/pointman-codex", "v0.2.0", fixture_files("codex"))
    monkeypatch.setattr(extension_releases, "defaults", lambda: ["codex", "spacesheep"])

    asked = len(m.gh.anonymous)
    assert extension_releases.fill(data) == 4                       # two repos, two workspaces
    latest = [p for p in m.gh.anonymous[asked:] if p.endswith("/releases/latest")]
    assert sorted(latest) == ["/repos/pointman-ai/pointman-codex/releases/latest",
                              "/repos/pointman-ai/pointman-spacesheep/releases/latest"]   # once each, for both
    for who in (m.james, olive):
        got = catalogue(m.c, who)
        assert got["spacesheep"]["version"] == "0.2.1" and got["codex"]["version"] == "0.2.0"
        assert got["spacesheep"]["source"]["repo"] == "pointman-ai/pointman-spacesheep"

    # what was installed and granted carries over by its id
    r = m.c.get("/v1/workspaces/ws_1/extensions", headers=m.james)
    listed = {e["id"]: e for e in r.json()["extensions"]}
    scene = {p["handle"]: p["id"] for p in r.json()["linked"]["members"]}["scene"]
    assert listed["spacesheep"]["kind"] == "KIND_BEHAVIOUR" and listed["spacesheep"]["scope"] == {"all": True}
    assert listed["spacesheep"]["agents"] == [{"id": scene, "name": "scene"}] and listed["spacesheep"]["state"] == "STATE_READY"
    assert listed["codex"]["kind"] == "KIND_HARNESS" and listed["codex"]["scope"] == {"all": True}
    # and `pointman upgrade` on a node with 0.2.0 moves it to 0.2.1: the newest version, its package and node health
    assert versions(m.c, m.mac, "spacesheep") == approved("0.2.1")
    got, dest = fetch_package(m.c, m.mac, "spacesheep", tmp_path / "installed")
    assert dest == tmp_path / "installed" / "spacesheep" / "0.2.1" and got.behavior is not None
    assert (dest / "SKILL.md").read_text() == (FIXTURES / "spacesheep" / "SKILL.md").read_text()
    part = {"id": "extension/spacesheep", "kind": "extension", "version": "0.2.0", "state": "ok"}
    assert m.c.post("/v1/node/health", json={"machine": "studio", "parts": [part]}, headers=m.mac).status_code == 200
    health = {p["id"]: p for p in m.c.get("/v1/workspaces/ws_1/health", headers=m.james).json()["health"][0]["parts"]}
    assert health["extension/spacesheep"]["latest"] == "0.2.1" and \
        health["extension/spacesheep"]["needs"] == ["ACTION_UPDATE"]
    # a harness's package is served like any other (AGC-76): the node unpacks its manifest, then installs the program
    r = m.c.get("/v1/extensions/codex/package", headers=m.mac)
    assert r.status_code == 200 and r.headers["x-mb-version"] == "0.2.0", r.text
    got, dest = fetch_package(m.c, m.mac, "codex", tmp_path / "client")
    assert got.harness is not None and (dest / "extension.toml").exists()

    # once: again, GitHub isn't asked; one an owner takes out stays out; a workspace made later gets them
    asked = len(m.gh.anonymous)
    assert extension_releases.fill(data) == 0 and m.gh.anonymous[asked:] == []
    assert m.c.delete("/v1/workspaces/ws_1/extensions/spacesheep", headers=m.james).status_code == 200
    conn = db.connect(data)
    conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (3, 'later', 'Later', 0)")
    conn.close()
    assert extension_releases.fill(data) == 2
    assert "spacesheep" not in catalogue(m.c, m.james)
    conn = db.connect(data)
    try:
        assert {r["ext"] for r in conn.execute("SELECT ext FROM extension_releases WHERE workspace_id = 3")} == \
            {"codex", "spacesheep"}
    finally:
        conn.close()
    assert not m.audit("extension.release")                         # by nobody: core's own doing


def test_the_defaults_come_through_the_app_where_there_is_one(m, monkeypatch):
    """With the App on pointman-ai, fill fetches through its installation (GitHub's hourly limit is the App's), and a
    release GitHub can't give is tried again on the next pass."""
    data = m.env["data"] / "board.db"
    conn = db.connect(data)
    conn.execute("DELETE FROM extension_releases WHERE ext = 'resolve'")
    conn.execute("DELETE FROM extension_defaults WHERE ext = 'resolve'")
    conn.close()
    monkeypatch.setattr(extension_releases, "defaults", lambda: ["resolve"])
    m.connect()
    asked = len(m.gh.anonymous)
    assert extension_releases.fill(data) == 0                       # no release yet: nothing kept, nothing marked
    m.gh.add("pointman-ai/pointman-resolve", "v0.2.1", fixture_files("resolve"), {})     # private would do too
    assert extension_releases.fill(data) == 1 and m.gh.anonymous[asked:] == []
    assert catalogue(m.c, m.james)["resolve"]["version"] == "0.2.1"
