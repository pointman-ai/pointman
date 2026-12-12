"""The GitHub App (server/github_app.py): made once from a manifest by the owner, installed by
anyone with one tap, deliveries posting only where their installation was connected, and live state
for links. GitHub itself is a stand-in here (httpx.MockTransport)."""

import hashlib
import hmac
import json
import logging
import os
import re
import time
from urllib.parse import parse_qs, unquote, urlparse

import httpx
import jwt
import pytest
from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import rsa

from messageboard.server import app as core_app
from messageboard.server import db, github_app
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_typed_mcp import line
from tests.test_v1 import app_token

NEXT = "/v1/workspaces/ws_1"
KEY = rsa.generate_private_key(public_exponent=65537, key_size=2048)
PEM = KEY.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                        serialization.NoEncryption()).decode()
PUBLIC = KEY.public_key()
HOOK_SECRET = "app-hook-secret"
REPO = {"full_name": "pointman-ai/message-board", "default_branch": "main"}
PR = {"number": 42, "title": "Install the App", "html_url": "https://github.com/pointman-ai/message-board/pull/42",
      "user": {"login": "jamescalam"}, "body": "", "draft": False, "base": {"ref": "main"}, "merged": False}
CONVERSION = {"id": 123, "slug": "message-board", "name": "Message Board", "pem": PEM, "webhook_secret": HOOK_SECRET,
              "client_id": "Iv1.abc", "client_secret": "client-secret", "html_url": "https://github.com/apps/message-board",
              "owner": {"login": "pointman-ai"}}


class FakeGitHub:
    """GitHub's API, as much of it as core uses: what it was asked, and what it answers."""

    def __init__(self):
        self.calls: list[tuple[str, str]] = []
        self.user_installations = [{"id": 77, "app_id": 123, "repository_selection": "selected",
                                    "account": {"login": "pointman-ai", "type": "Organization"}}]
        self.repos = {"pointman-ai/message-board"}
        self.revoked: list[str] = []
        self.checks = [{"status": "completed", "conclusion": "failure"}]

    def __call__(self, request: httpx.Request) -> httpx.Response:
        path, method = request.url.path, request.method
        self.calls.append((method, path))
        auth = request.headers.get("authorization", "")
        if request.url.host == "github.com" and path == "/login/oauth/access_token":
            form = parse_qs(request.content.decode())
            ok = form.get("code") == ["good-code"] and form.get("client_secret") == ["client-secret"]
            return httpx.Response(200, json={"access_token": "user-token"} if ok else {"error": "bad_verification_code"})
        if path.startswith("/app-manifests/") and method == "POST":
            return httpx.Response(201, json=CONVERSION) if path == "/app-manifests/c0de/conversions" else \
                httpx.Response(404, json={})
        if re.fullmatch(r"/app/installations/\d+/access_tokens", path):
            claims = jwt.decode(auth.removeprefix("Bearer "), PUBLIC, algorithms=["RS256"])
            assert claims["iss"] == "Iv1.abc" and claims["exp"] - claims["iat"] <= 600
            iid = int(path.split("/")[3])
            return httpx.Response(201, json={"token": f"inst-{iid}", "expires_at": "2099-01-01T00:00:00Z"})
        if path == "/user/installations":
            assert auth == "Bearer user-token"
            return httpx.Response(200, json={"installations": self.user_installations})
        if path == "/applications/Iv1.abc/token" and method == "DELETE":
            self.revoked.append(json.loads(request.content)["access_token"])
            return httpx.Response(204)
        if auth != "Bearer inst-77":
            return httpx.Response(401, json={})
        if path == "/installation/repositories":
            return httpx.Response(200, json={"repositories": [{"full_name": r, "private": True} for r in self.repos]})
        if m := re.fullmatch(r"/repos/([^/]+/[^/]+)", path):
            return httpx.Response(200 if m[1] in self.repos else 404, json={"full_name": m[1]})
        if path == "/repos/pointman-ai/message-board/pulls/42":
            return httpx.Response(200, json={**PR, "state": "open", "head": {"sha": "abc1234"}, "additions": 120,
                                             "deletions": 30, "changed_files": 4})
        if path == "/repos/pointman-ai/message-board/pulls/43":
            return httpx.Response(200, json={**PR, "number": 43, "state": "closed", "merged": True,
                                             "head": {"sha": "abc1234"}, "additions": 5, "deletions": 0})
        if path == "/repos/pointman-ai/message-board/commits/abc1234":
            return httpx.Response(200, json={"sha": "abc1234" + "0" * 33, "commit": {"message": "Pills\n\nBody"},
                                             "stats": {"additions": 7, "deletions": 2}, "files": [{}, {}]})
        if path == "/repos/pointman-ai/message-board/commits/abc1234/check-runs":
            return httpx.Response(200, json={"check_runs": self.checks})
        return httpx.Response(404, json={})


@pytest.fixture
def fake(monkeypatch):
    f = FakeGitHub()
    monkeypatch.setattr(github_app, "http", lambda: httpx.Client(transport=httpx.MockTransport(f), timeout=5))
    github_app._tokens.clear()
    github_app._links.clear()
    return f


@pytest.fixture
def made(env, fake):  # noqa: F811
    """A core whose App exists (as the manifest left it)."""
    github_app.save(CONVERSION)
    return {"env": env, "fake": fake, "client": env["client"], "james": app_token(env["data"], "james", "iPhone")}


def latest_dm_text(data) -> str:
    conn = db.connect(data / "board.db")
    try:
        return conn.execute("""SELECT m.body FROM messages m JOIN channels c ON c.id = m.channel_id
                               WHERE c.kind = 'dm' ORDER BY m.id DESC LIMIT 1""").fetchone()["body"]
    finally:
        conn.close()


def state_of(url: str) -> str:
    return parse_qs(urlparse(url).query)["state"][0]


def test_the_owner_makes_the_app_once_from_a_one_time_link(env, fake):  # noqa: F811
    c, james = env["client"], app_token(env["data"], "james", "iPhone")
    assert "app" not in c.get("/v1/github", headers=james).json()["github"]                        # GetGithub
    r = c.post(f"{NEXT}/github/apps:offer", json={"org": "pointman-ai"}, headers=james)             # OfferGithubApp
    assert r.status_code == 200, r.text
    handles = {m["id"]: m["handle"] for m in r.json()["linked"]["members"]}
    assert handles[r.json()["sentTo"]["id"]] == "james" and r.json()["sentTo"]["name"] == "james"

    # only the owner gets the link, in a DM from GitHub
    text = latest_dm_text(env["data"])
    link = re.search(r"\((http://testserver/v1/github/app/new\?state=[^)]+)\)", text)[1]
    page = c.get(link.removeprefix("http://testserver"))
    assert page.status_code == 200 and page.headers["cache-control"] == "no-store"
    action = re.search(r'action="([^"]+)"', page.text)[1].replace("&amp;", "&")
    assert action.startswith("https://github.com/organizations/pointman-ai/settings/apps/new?state=")
    manifest = json.loads(re.search(r'name="manifest" value="([^"]+)"', page.text)[1].replace("&quot;", '"'))
    assert manifest["hook_attributes"]["url"] == "http://testserver/v1/hooks/github"
    assert manifest["public"] is True and manifest["request_oauth_on_install"] is True
    assert manifest["default_permissions"]["pull_requests"] == "write"

    # GitHub made it: core keeps what it handed back, readable only by core
    done = c.get("/v1/github/app/created", params={"code": "c0de", "state": state_of(action)})
    assert done.status_code == 200, done.text
    assert "https://github.com/apps/message-board/installations/new?state=" in done.text
    path = env["data"] / "github-app.json"
    assert os.stat(path).st_mode & 0o777 == 0o600
    assert json.loads(path.read_text())["pem"] == PEM
    status = c.get("/v1/github", headers=james).json()["github"]
    assert status["app"] == {"slug": "message-board", "owner": "pointman-ai", "url": "https://github.com/apps/message-board"}
    assert status["connected"] is True

    # each link works once, and there's only ever one App
    again = c.get("/v1/github/app/created", params={"code": "c0de", "state": state_of(action)})
    assert again.status_code == 400
    assert c.post(f"{NEXT}/github/apps:offer", json={}, headers=james).status_code == 409


def test_the_owner_gets_one_link_at_a_time(env, fake):  # noqa: F811
    c, james = env["client"], app_token(env["data"], "james", "iPhone")
    assert c.post(f"{NEXT}/github/apps:offer", json={"org": "pointman-ai"}, headers=james).status_code == 200
    r = c.post(f"{NEXT}/github/apps:offer", json={"org": "pointman-ai"}, headers=james)
    assert r.status_code == 409 and "already" in r.json()["error"]["message"]
    assert c.post(f"{NEXT}/github/apps:offer", json={}, headers=james).status_code == 429     # and asking is limited
    conn = db.connect(env["data"] / "board.db")
    try:
        with pytest.raises(github_app.GitHubError, match="organisation"):
            github_app.offer_creation(conn, "http://testserver", 1, "../x", "Message Board")
    finally:
        conn.close()


def test_a_bad_state_never_reaches_github(env, fake):  # noqa: F811
    c = env["client"]
    assert c.get("/v1/github/app/new", params={"state": "nope"}).status_code == 400
    assert c.get("/v1/github/app/created", params={"code": "c0de", "state": "nope"}).status_code == 400
    assert not (env["data"] / "github-app.json").exists()
    assert fake.calls == []


def connect(made) -> None:
    """James installs the App on the account (ConnectGithubInstallations, then GitHub's redirect back)."""
    c = made["client"]
    r = c.post("/v1/workspaces/ws_1/github/installations:connect", headers=made["james"])
    assert r.status_code == 200, r.text
    url = r.json()["links"]["installUrl"]
    assert url.startswith("https://github.com/apps/message-board/installations/new?state=")
    r = c.get("/v1/github/installed", params={"code": "good-code", "installation_id": 77, "setup_action": "install",
                                              "state": state_of(url)})
    assert r.status_code == 200, r.text


def test_signing_in_to_github_is_installing_the_app(env, fake):  # noqa: F811
    """GitHub as an extension (MB-237): its sign-in is the workspace's App install, from the one route."""
    c, james = env["client"], app_token(env["data"], "james", "iPhone")
    sign_in = {"extension": {"id": "github"}}                                                     # CreateSignIn
    r = c.post(f"{NEXT}/signIns", json=sign_in, headers=james)
    assert r.status_code == 503 and "no GitHub App" in r.text
    github_app.save(CONVERSION)
    r = c.post(f"{NEXT}/signIns", json=sign_in, headers=james)
    assert r.status_code == 201, r.text
    got = r.json()["signIn"]
    assert got["state"] == "STATE_OPEN" and "id" not in got and "job" not in got
    assert got["url"].startswith("https://github.com/apps/message-board/installations/new?state=")

    def github() -> dict:                                                                            # ListExtensions
        return next(e for e in c.get(f"{NEXT}/extensions", headers=james).json()["extensions"]
                    if e["id"] == "github")

    assert github()["signIn"] == {"per": "PER_WORKSPACE"}               # not signed in, on no machines
    assert github()["state"] == "STATE_NEEDS_SIGN_IN"
    r = c.get("/v1/github/installed", params={"code": "good-code", "installation_id": 77, "setup_action": "install",
                                              "state": state_of(got["url"])})
    assert r.status_code == 200, r.text
    assert github()["signIn"]["signedIn"] and github()["state"] == "STATE_READY"
    assert github()["github"]["installations"][0]["account"]


def test_installing_connects_only_what_the_person_can_see(made):
    c, fake = made["client"], made["fake"]
    r = c.post(f"{NEXT}/github/installations:connect", headers=made["james"])        # ConnectGithubInstallations
    assert r.status_code == 200, r.text
    links = r.json()["links"]
    assert "client_id=Iv1.abc" in links["connectUrl"]

    # someone else's installation id: their own GitHub token doesn't list it, so nothing is linked
    r = c.get("/v1/github/installed", params={"code": "good-code", "installation_id": 999,
                                              "state": state_of(links["installUrl"])})
    assert r.status_code == 403
    assert fake.revoked == ["user-token"]          # the person's token is revoked either way
    assert "installations" not in c.get(f"{NEXT}/github/installations", headers=made["james"]).json()

    connect(made)
    got = c.get(f"{NEXT}/github/installations", headers=made["james"]).json()["installations"]  # ListGithubInstallations
    assert [(i["id"], i["account"], i["repos"]) for i in got] == [
        ("ghi_77", "pointman-ai", "REPOS_SELECTED")]
    assert fake.revoked == ["user-token", "user-token"]

    # a plain sign-in (connect_url) links what the person can see; a used state never works again
    r = c.get("/v1/github/installed", params={"code": "good-code", "state": state_of(links["connectUrl"])})
    assert r.status_code == 200 and "pointman-ai" in r.text
    assert c.get("/v1/github/installed", params={"code": "good-code",
                                                 "state": state_of(links["installUrl"])}).status_code == 400
    # GitHub's own page, with no state from the board: says where to connect it
    assert c.get("/v1/github/installed", params={"code": "good-code", "installation_id": 77}).status_code == 400


def signed(c, event, payload, secret=HOOK_SECRET, delivery=None):
    body = json.dumps({"repository": REPO, "sender": {"login": "jamescalam"}, **payload}).encode()
    sig = "sha256=" + hmac.new(secret.encode(), body, hashlib.sha256).hexdigest()
    return c.post("/v1/hooks/github", content=body, headers={
        "X-GitHub-Event": event, "X-Hub-Signature-256": sig, "Content-Type": "application/json",
        "X-GitHub-Delivery": delivery or f"d-{time.monotonic_ns()}"})


def test_deliveries_post_only_where_their_installation_was_connected(made):
    c, env = made["client"], made["env"]
    ch = channel_id(c, env["james"], "general")
    follow = {"repo": "pointman-ai/message-board", "channel": {"id": f"ch_{ch}"}}

    # before it's installed for this workspace, a channel can't follow the org's repos
    r = c.post(f"{NEXT}/github/follows", json={"follow": follow}, headers=made["james"])          # CreateGithubFollow
    assert r.status_code == 400 and "install it first" in r.json()["error"]["message"], r.text

    connect(made)
    r = c.post(f"{NEXT}/github/follows", json={"follow": {**follow, "repo": "pointman-ai/other"}},
               headers=made["james"])
    assert r.status_code == 400 and "add it on GitHub" in r.json()["error"]["message"], r.text
    assert c.post(f"{NEXT}/github/follows", json={"follow": follow}, headers=made["james"]).status_code == 201

    opened = {"action": "opened", "pull_request": PR}
    assert signed(c, "pull_request", {**opened, "installation": {"id": 77}}).json() == {"ok": True, "posted": 1}
    # another installation's delivery for the same repo name: not this workspace's
    assert signed(c, "pull_request", {**opened, "installation": {"id": 5}}).json()["posted"] == 0
    # a repo webhook on the same repo as well: the App's delivery already posted it, so it doesn't again
    assert signed(c, "pull_request", opened).json()["posted"] == 0
    assert signed(c, "pull_request", {**opened, "installation": {"id": 77}}, secret="wrong").status_code == 401

    # suspended, then uninstalled on GitHub: its events stop
    signed(c, "installation", {"action": "suspend", "installation": {"id": 77}})
    assert signed(c, "pull_request", {**opened, "installation": {"id": 77}}).json()["posted"] == 0
    signed(c, "installation", {"action": "unsuspend", "installation": {"id": 77}})
    signed(c, "installation", {"action": "deleted", "installation": {"id": 77}})
    assert "installations" not in c.get(f"{NEXT}/github/installations", headers=made["james"]).json()
    assert signed(c, "pull_request", {**opened, "installation": {"id": 77}}).json()["posted"] == 0


def test_repos_and_live_link_state(made):
    c, fake = made["client"], made["fake"]
    connect(made)
    repos = c.get(f"{NEXT}/github/repos", headers=made["james"]).json()["repos"]                  # ListGithubRepos
    assert repos == [{"repo": "pointman-ai/message-board", "private": True, "account": "pointman-ai"}]  # followed nowhere

    def link(url: str) -> dict:                                                                      # GetGithubLink
        r = c.get(f"{NEXT}/github/link", params={"url": url}, headers=made["james"])
        assert r.status_code == 200, r.text
        return r.json()["link"]

    url = "https://github.com/pointman-ai/message-board/pull/42/files"
    got = link(url)
    assert got == {"repo": "pointman-ai/message-board", "kind": "KIND_PULL", "state": "STATE_OPEN",      # no sha
                   "title": "Install the App", "number": 42, "checks": "CHECKS_FAILING", "additions": 120,
                   "deletions": 30, "changedFiles": 4,
                   "show": ["PART_STATE", "PART_NUMBER", "PART_CHECKS", "PART_LINES"]}
    asked = len(fake.calls)
    fake.checks = [{"status": "completed", "conclusion": "success"}]
    again = link(url + "#discussion")
    assert again["checks"] == "CHECKS_FAILING" and len(fake.calls) == asked        # kept for a minute
    # after the minute the kept answer comes at once, and GitHub is asked again behind it (optimisation
    # sprint, thread 6216: every pill waited 0.8-2 s for GitHub as its minute ran out)
    for k, (fetched, out) in list(github_app._links.items()):
        github_app._links[k] = (fetched - github_app.LINK_SECONDS - 1, out)
    stale = link(url)
    assert stale["checks"] == "CHECKS_FAILING"                              # the kept one, at once
    import time as _time
    deadline = _time.time() + 5
    while _time.time() < deadline and not any(o["checks"] == "passing" for _, o in github_app._links.values()):
        _time.sleep(0.05)
    fresh = link(url)
    assert fresh["checks"] == "CHECKS_PASSING"                              # the refreshed one, next time

    # a merged PR keeps its CI; a commit shows its short hash, CI and lines, in the toml's order
    merged = link(url.replace("/42/files", "/43"))
    assert (merged["state"], merged["checks"], merged["additions"]) == ("STATE_MERGED", "CHECKS_PASSING", 5)
    commit = link("https://github.com/pointman-ai/message-board/commit/abc1234")
    assert (commit["kind"], commit["sha"], commit["title"], commit["additions"], commit["deletions"]) == (
        "KIND_COMMIT", "abc1234", "Pills", 7, 2)
    assert commit["show"] == ["PART_SHA", "PART_CHECKS", "PART_LINES"] and commit["changedFiles"] == 2

    # a repo whose owner the workspace never installed it on, and links that aren't GitHub's (its url's own rule)
    r = c.get(f"{NEXT}/github/link", params={"url": "https://github.com/torvalds/linux/pull/1"}, headers=made["james"])
    assert r.status_code == 404
    r = c.get(f"{NEXT}/github/link", params={"url": "https://evil.example/a/b/pull/1"}, headers=made["james"])
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "url", r.text


def test_guests_cant_connect_and_only_owners_disconnect(made):
    c = made["client"]
    connect(made)
    conn = db.connect(made["env"]["data"] / "board.db")
    try:
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
        assert conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = ?", (scene,)).rowcount == 1
    finally:
        conn.close()
    guest = app_token(made["env"]["data"], "scene", "Scene's app")
    assert c.post(f"{NEXT}/github/installations:connect", headers=guest).status_code == 403
    assert c.delete(f"{NEXT}/github/installations/ghi_77", headers=guest).status_code == 403  # DeleteGithubInstallation
    assert c.delete(f"{NEXT}/github/installations/ghi_77", headers=made["james"]).status_code == 200
    assert "installations" not in c.get(f"{NEXT}/github/installations", headers=made["james"]).json()


def test_the_app_from_the_environment_wins(env, monkeypatch, tmp_path):  # noqa: F811
    github_app.save(CONVERSION)
    key = tmp_path / "app.pem"
    key.write_text(PEM)
    monkeypatch.setenv("MB_GITHUB_APP_ID", "456")
    monkeypatch.setenv("MB_GITHUB_APP_SLUG", "board-from-env")
    monkeypatch.setenv("MB_GITHUB_APP_PRIVATE_KEY_FILE", str(key))
    a = github_app.app()
    assert (a.id, a.slug, a.private_key) == (456, "board-from-env", PEM)


def test_codes_and_states_never_reach_the_access_log():
    f = core_app._NoOAuthCodes()
    for path in ("/v1/github/installed?code=secret&state=s", "/v1/github/app/created?code=secret&state=s",
                 "/oauth/callback?code=secret"):
        rec = logging.LogRecord("uvicorn.access", logging.INFO, "", 0, '%s - "%s %s HTTP/%s" %d',
                                ("1.2.3.4", "GET", path, "1.1", 200), None)
        f.filter(rec)
        assert "secret" not in rec.getMessage() and unquote(rec.args[2]) == path.split("?")[0]


def test_agents_ask_through_the_github_tools(env, fake):  # noqa: F811
    c, scene = env["client"], env["scene"]
    # no App yet: the owner gets the link, the agent never sees it
    text, err = call(c, scene, "offer_github_app")
    assert not err and line(text, "sent_to").startswith("@james") and "state=" not in text, text
    dm = latest_dm_text(env["data"])
    assert "/v1/github/app/new?state=" in dm
    # no org named: the App goes on the owner's own account, never a particular organisation
    assert "under your own account" in dm
    link = re.search(r"\(http://testserver(/v1/github/app/new\?state=[^)]+)\)", dm)[1]
    action = re.search(r'action="([^"]+)"', c.get(link).text)[1].replace("&amp;", "&")
    assert action.startswith("https://github.com/settings/apps/new?state=")
    text, err = call(c, scene, "offer_github_app")
    assert err and "already" in text, text

    # once it's made, an install link to post to a person
    github_app.save(CONVERSION)
    text, err = call(c, scene, "connect_github_installations")
    assert not err and line(text, "install_url").startswith(
        "https://github.com/apps/message-board/installations/new?state="), text


def test_the_pill_is_what_githubs_toml_says(made, tmp_path):
    """The parts and their order come from extensions/github/extension.toml's [[links]]."""
    from messageboard.server.registry import Registry

    c = made["client"]
    connect(made)
    folder = tmp_path / "extensions" / "github"
    folder.mkdir(parents=True)
    folder.joinpath("extension.toml").write_text('''
[extension]
id = "github"
name = "GitHub"
version = "0.1.0"
publisher = "aurelio"
summary = "For tests."

[[links]]
kind = "pull"
match = "https://github.com/{owner}/{repo}/pull/{number}"
show = ["number", "lines", "state"]
''')
    made["env"]["app"].state.ctx.registry = Registry(tmp_path / "extensions")
    v1 = next(r.app for r in made["env"]["app"].routes if getattr(r, "path", "") == "/v1")
    v1.state.ctx.registry = made["env"]["app"].state.ctx.registry
    url = "https://github.com/pointman-ai/message-board/pull/42"
    assert c.get(f"{NEXT}/github/link", params={"url": url}, headers=made["james"]).json()["link"]["show"] == [
        "PART_NUMBER", "PART_LINES", "PART_STATE"]                                                   # GetGithubLink
    # a kind the toml leaves out: today's parts
    commit = "https://github.com/pointman-ai/message-board/commit/abc1234"
    assert c.get(f"{NEXT}/github/link", params={"url": commit}, headers=made["james"]).json()["link"]["show"] == [
        "PART_SHA", "PART_CHECKS", "PART_LINES"]
    gh = next(e for e in c.get(f"{NEXT}/extensions", headers=made["james"]).json()["extensions"]   # ListExtensions
              if e["id"] == "github")
    assert gh["links"] == [{"kind": "pull", "match": "https://github.com/{owner}/{repo}/pull/{number}",
                            "show": ["PART_NUMBER", "PART_LINES", "PART_STATE"]}]


def test_a_push_through_the_app_starts_a_workflow(made):
    """FLOW-55 (James, thread 1018 [26903]): a workflow starts on GitHub's events through the workspace's App, with no
    webhook or secret of its own: only its installation's, as its `where` says, and never a repo webhook's."""
    c, env = made["client"], made["env"]
    connect(made)
    general = channel_id(c, env["james"], "general")
    checks = '''name = "Checks"
on = true
[trigger]
kind = "event"
event = "github.push"
where = [{ field = "event.branch", is = "main" }]
[[step]]
post = { channel = "GENERAL", text = "Pushed {{ event.sha }}" }
'''.replace("GENERAL", f"ch_{general}")
    r = c.post("/v1/workspaces/ws_1/workflows/checks:save", headers=env["james"], json={"text": checks})
    assert r.status_code == 200 and r.json()["workflow"]["on"], r.text
    push = {"ref": "refs/heads/main", "after": "a" * 40, "before": "b" * 40, "installation": {"id": 77},
            "commits": [{"id": "a" * 40, "message": "never in the event"}]}
    assert signed(c, "push", push).status_code == 202
    signed(c, "push", {**push, "ref": "refs/heads/feature"})                  # its where: main only
    signed(c, "push", {**push, "installation": {"id": 5}})                     # another workspace's installation
    signed(c, "push", {k: v for k, v in push.items() if k != "installation"})  # a repo webhook's
    signed(c, "pull_request", {"action": "opened", "pull_request": PR, "installation": {"id": 77}})  # not its event
    conn = db.connect(env["data"] / "board.db")
    try:
        runs = [json.loads(r[0]) for r in conn.execute("SELECT event FROM workflow_runs ORDER BY id").fetchall()]
        seen = conn.execute("SELECT matched FROM workflow_events ORDER BY id").fetchall()
    finally:
        conn.close()
    assert runs == [{"type": "github.push", "repo": "pointman-ai/message-board", "sender": "jamescalam",
                     "ref": "refs/heads/main", "branch": "main", "sha": "a" * 40, "before": "b" * 40,
                     "deleted": False, "forced": False}]
    assert [bool(m[0]) for m in seen] == [True, False]                          # main, then the feature branch
    # an event the board doesn't know is refused when it's saved
    r = c.post("/v1/workspaces/ws_1/workflows/odd:save", headers=env["james"],
               json={"text": checks.replace("github.push", "github.fork")})
    assert r.status_code == 422 and "github.push" in r.text, r.text


FORK = {"full_name": "someone/message-board"}


def pr_runs(made, *deliveries) -> list[dict]:
    """The runs a workflow on github.pull_request and one on github.workflow_run start for these deliveries."""
    c, env = made["client"], made["env"]
    connect(made)
    general = channel_id(c, env["james"], "general")
    for event in ("pull_request", "workflow_run"):
        flow = f'''name = "On {event}"
on = true
[trigger]
kind = "event"
event = "github.{event}"
where = [{{ field = "event.repo", is = "pointman-ai/message-board" }}]
[[step]]
post = {{ channel = "ch_{general}", text = "Saw {{{{ event.head_sha }}}}" }}
'''
        r = c.post(f"/v1/workspaces/ws_1/workflows/on-{event.replace('_', '-')}:save", headers=env["james"],
                   json={"text": flow})
        assert r.status_code == 200 and r.json()["workflow"]["on"], r.text
    for event, payload in deliveries:
        assert signed(c, event, {**payload, "installation": {"id": 77}}).status_code == 202
    conn = db.connect(env["data"] / "board.db")
    try:
        return [json.loads(r[0]) for r in conn.execute("SELECT event FROM workflow_runs ORDER BY id").fetchall()]
    finally:
        conn.close()


def test_a_forks_pull_request_starts_no_workflow(made):
    """A fork's pull request is code from outside the repo, and a workflow can call a machine's command: neither the
    PR nor an Actions run of it starts one, and a deleted fork (no head repo) counts as a fork."""
    head = {"ref": "patch-1", "sha": "f" * 40}
    runs = pr_runs(made,
                   ("pull_request", {"action": "opened", "pull_request": {**PR, "head": {**head, "repo": FORK}}}),
                   ("pull_request", {"action": "synchronize", "pull_request": {**PR, "head": {**head, "repo": None}}}),
                   ("workflow_run", {"action": "completed", "workflow_run": {
                       "name": "core suite", "head_sha": "f" * 40, "head_branch": "patch-1", "head_repository": FORK}}))
    assert runs == []


def test_a_pull_request_from_a_branch_here_starts_its_workflow(made):
    """The same pull request and run from a branch of the repo itself start their workflows as before."""
    head = {"ref": "feature", "sha": "e" * 40, "repo": REPO}
    runs = pr_runs(made,
                   ("pull_request", {"action": "opened", "pull_request": {**PR, "head": head}}),
                   ("workflow_run", {"action": "completed", "workflow_run": {
                       "name": "core suite", "head_sha": "e" * 40, "head_branch": "feature", "head_repository": REPO}}))
    assert [(r["type"], r["head_sha"]) for r in runs] == [("github.pull_request", "e" * 40),
                                                          ("github.workflow_run", "e" * 40)]
