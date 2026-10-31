"""Agents work on GitHub as the board's App, not as a person (MB-707): a node asks core for the App (its slug, its bot
user, its workspace's installations) and for a short-lived token for an owner's installation, through its github
extension. Core gives one only for its own workspace's installations that aren't suspended, whatever the owner's case,
and audits each (the node and the owner, never the token). The App is this core's own, or Pointman's shared one
through api.pointman.ai; GitHub and the cloud are stand-ins (httpx.MockTransport)."""

import json
import time

import httpx
import pytest

from messageboard.server import db, github_app
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_extension_releases import other_workspace
from tests.test_github_app import CONVERSION, FakeGitHub
from tests.test_node_adds_extensions import node_token
from tests.test_v1 import app_token

APP, TOKEN = "/v1/node/github/app", "/v1/node/github/token"


class GitHub(FakeGitHub):
    """test_github_app's GitHub, and the App's bot user (message-board[bot], user 4242)."""

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path == "/users/message-board[bot]":
            self.calls.append((request.method, request.url.path))
            return httpx.Response(200, json={"login": "message-board[bot]", "id": 4242, "type": "Bot"})
        return super().__call__(request)


def stand_in(monkeypatch, transport) -> None:
    monkeypatch.setattr(github_app, "http", lambda: httpx.Client(transport=httpx.MockTransport(transport), timeout=5))
    github_app._tokens.clear()
    github_app._bots.clear()


def installed(env, *rows) -> None:  # noqa: F811
    """Installations of the App: (id, workspace, account, suspended)."""
    conn = db.connect(env["data"] / "board.db")
    try:
        with db.transaction(conn):
            for iid, ws, account, suspended in rows:
                conn.execute("""INSERT INTO github_installations (id, workspace_id, account, account_type, created_at,
                                suspended_at) VALUES (?, ?, ?, 'Organization', 0, ?)""",
                             (iid, ws, account, 1.0 if suspended else None))
    finally:
        conn.close()


def audited(env) -> list[dict]:  # noqa: F811
    """Every token given, as the audit has it: who, on what, the detail, and every row's whole text."""
    conn = db.connect(env["data"] / "board.db")
    try:
        rows = conn.execute("""SELECT a.*, m.handle FROM audit a JOIN members m ON m.id = a.member_id
                               ORDER BY a.id""").fetchall()
    finally:
        conn.close()
    return [{"action": r["action"], "handle": r["handle"], "kind": r["token_kind"], "target": r["target"],
             "detail": json.loads(r["detail"]) if r["detail"] else None, "text": json.dumps(dict(r), default=str)}
            for r in rows]


@pytest.fixture
def board(env, monkeypatch):  # noqa: F811
    """A core with its own App, installed for its workspace on Alai-Studios and pointman-ai, suspended on spacesheep-dev,
    and for another workspace (acme) on acme-co; a node in each workspace."""
    gh = GitHub()
    stand_in(monkeypatch, gh)
    github_app.save(CONVERSION)
    other_workspace(env["data"])
    installed(env, (77, 1, "Alai-Studios", False), (78, 1, "pointman-ai", False), (79, 1, "spacesheep-dev", True),
              (80, 2, "acme-co", False))
    return {**env, "gh": gh, "node": node_token(env["data"], "ghbox"),
            "acme": node_token(env["data"], "acmebox", 2, "olive")}


def test_a_node_gets_the_app_its_bot_and_its_own_workspaces_installations(board):
    c = board["client"]
    r = c.get(APP, headers=board["node"])
    assert r.status_code == 200, r.text
    bot = {"name": "message-board[bot]", "email": "4242+message-board[bot]@users.noreply.github.com"}
    assert r.json() == {"slug": "message-board", "bot": bot,
                        "installations": [{"owner": "Alai-Studios", "id": 77}, {"owner": "pointman-ai", "id": 78}]}
    r = c.get(APP, headers=board["acme"])
    assert r.json()["installations"] == [{"owner": "acme-co", "id": 80}], "another workspace's node: its own alone"
    assert board["gh"].calls.count(("GET", "/users/message-board[bot]")) == 1, "the bot's id is kept"


def test_a_token_for_an_owner_in_any_case_audited_without_the_token(board):
    c = board["client"]
    for owner in ("alai-studios", "ALAI-STUDIOS", "Alai-Studios"):
        r = c.post(TOKEN, json={"owner": owner}, headers=board["node"])
        assert r.status_code == 200, r.text
        assert r.json() == {"owner": "Alai-Studios", "token": "inst-77", "expires_at": "2099-01-01T00:00:00.000Z"}
    given = [a for a in audited(board) if a["action"] == "github.token"]
    assert [(a["handle"], a["kind"], a["target"], a["detail"]) for a in given] == \
        [("ghbox", "node", "ghi_77", {"owner": "Alai-Studios", "machine": "ghbox"})] * 3
    assert not any("inst-77" in a["text"] for a in audited(board)), "never the token"
    minted = [p for m, p in board["gh"].calls if p.endswith("/access_tokens")]
    assert minted == ["/app/installations/77/access_tokens"], "one token, kept and given again"


def test_another_workspace_a_suspended_installation_or_none_is_not_installed(board):
    c = board["client"]
    for headers, owner in ((board["acme"], "Alai-Studios"), (board["node"], "acme-co"),
                           (board["node"], "spacesheep-dev"), (board["node"], "SpaceSheep-Dev"),
                           (board["node"], "jamescalam")):
        r = c.post(TOKEN, json={"owner": owner}, headers=headers)
        assert r.status_code == 404, (owner, r.text)
        assert r.json()["error"]["code"] == "not_installed"
    assert not [p for m, p in board["gh"].calls if p.endswith("/access_tokens")], "nothing minted"
    assert not [a for a in audited(board) if a["action"] == "github.token"]
    r = c.post(TOKEN, json={"owner": "acme-co"}, headers=board["acme"])
    assert r.status_code == 200 and r.json()["token"] == "inst-80", "its own workspace's"


def test_a_node_s_token_has_a_while_to_go(board):
    """A token core keeps for itself with 10 minutes left is fine for core, but a node gets a new one."""
    github_app._tokens[77] = ("old", time.time() + 600)
    assert github_app.installation_token(77) == "old"
    r = board["client"].post(TOKEN, json={"owner": "Alai-Studios"}, headers=board["node"])
    assert r.json()["token"] == "inst-77"


def test_only_a_node_asks_only_for_an_owner_and_only_with_an_app(board, monkeypatch):
    c, james = board["client"], app_token(board["data"], "james", "iPhone")
    for r in (c.get(APP, headers=james), c.post(TOKEN, json={"owner": "Alai-Studios"}, headers=james)):
        assert r.status_code == 403, r.text
    for owner in ("../x", "", "a" * 40, "-x"):
        assert c.post(TOKEN, json={"owner": owner}, headers=board["node"]).status_code == 422, owner
    monkeypatch.setattr(github_app, "app", lambda: None)
    for r in (c.get(APP, headers=board["node"]), c.post(TOKEN, json={"owner": "Alai-Studios"}, headers=board["node"])):
        assert r.status_code == 503 and r.json()["error"]["code"] == "no_app", r.text


def test_with_pointman_s_shared_app_the_cloud_mints_the_token(env, monkeypatch):  # noqa: F811
    """A hosted core holds none of the App's secrets: api.pointman.ai mints its installations' tokens."""
    asked = []

    def transport(request: httpx.Request) -> httpx.Response:
        asked.append((request.url.host, request.method, request.url.path, request.headers.get("authorization")))
        if request.url.host == "api.github.com" and request.url.path == "/users/pointman-app[bot]":
            return httpx.Response(200, json={"login": "pointman-app[bot]", "id": 99, "type": "Bot"})
        if request.url.host == "api.pointman.ai" and request.url.path == "/v1/github/installations/77/token":
            return httpx.Response(200, json={"token": "ghs_shared", "expires_at": "2099-01-01T00:00:00Z"})
        return httpx.Response(404, json={})

    monkeypatch.setenv("MB_GITHUB_SHARED", "1")
    monkeypatch.setenv("MB_GITHUB_APP_SLUG", "pointman-app")
    monkeypatch.setenv("MB_CLOUD_TOKEN", "cloud-token-for-tests")
    stand_in(monkeypatch, transport)
    installed(env, (77, 1, "Alai-Studios", False))
    node, c = node_token(env["data"], "ghbox"), env["client"]
    r = c.get(APP, headers=node)
    assert r.status_code == 200, r.text
    assert r.json()["bot"] == {"name": "pointman-app[bot]", "email": "99+pointman-app[bot]@users.noreply.github.com"}
    r = c.post(TOKEN, json={"owner": "alai-studios"}, headers=node)
    assert r.status_code == 200, r.text
    assert (r.json()["token"], r.json()["owner"]) == ("ghs_shared", "Alai-Studios")
    assert ("api.pointman.ai", "POST", "/v1/github/installations/77/token", "Bearer cloud-token-for-tests") in asked
    assert not any(h == "api.github.com" and p.endswith("/access_tokens") for h, _, p, _ in asked)
