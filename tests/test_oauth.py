"""Signing in to an MCP server through the node (server/oauth.py, agent/integrations.py,
agent/mcp_bridge.py): a session asks for a link, the person signs in, the code reaches the node from
core's memory only, the tokens are sealed in the vault as that person's, and the session's calls go
upstream without it ever seeing a token."""

import io
import json
import logging
import shutil
import tempfile
import textwrap
import threading
from pathlib import Path
from urllib.parse import parse_qs, urlparse

import httpx
import pytest
from fastapi.testclient import TestClient

from messageboard.agent.config import AgentConfig
from messageboard.agent.mcp_bridge import Bridge
from messageboard.server import db, oauth

from .oauth_upstream import Upstream
from .test_secrets import board  # noqa: F401 - the fixture
from .test_server import make_token
from .test_v1 import app_token


def extension(root: Path, url: str) -> Path:
    pkg = root / "sheep"
    (pkg / "mb_sheep").mkdir(parents=True)
    (pkg / "mb_sheep" / "__main__.py").write_text("from pointman_mcp_remote import main\nmain()\n")
    (pkg / "extension.toml").write_text(textwrap.dedent(f"""
        [extension]
        id = "sheep"
        name = "Sheep"
        version = "0.1.0"
        publisher = "aurelio"
        summary = "A stand-in for Spacesheep."
        node = ">=0.1,<1"
        platforms = ["macos-arm64", "linux-x86_64"]

        [run]
        command = ["python", "-m", "mb_sheep"]
        runtime = "python3.12"

        [mcp]
        url = "{url}"
        instructions = "Sheep publishes pages."
        """))
    return root


@pytest.fixture
def node(board, tmp_path, monkeypatch):  # noqa: F811
    """studio's node running the sheep extension against a stand-in server, and @scene, an agent
    James spawned, with a session on it."""
    from messageboard.agent import daemon

    with Upstream() as up:
        app, data = board["app"], board["data"]
        conn = db.connect(data / "board.db")
        conn.execute("UPDATE members SET spawned_by = (SELECT id FROM members WHERE handle = 'james') "
                     "WHERE handle = 'scene'")
        conn.close()
        cfg = AgentConfig(server="http://test", token=board["mac"]["Authorization"].split()[1],
                          root=tmp_path / "youtube", name="studio", stable_seconds=0, resolve=False, min_free_gb=0,
                          dailies=False, extensions=["sheep"],
                          extensions_dir=str(extension(tmp_path / "exts", up.url)))
        (tmp_path / "youtube").mkdir(exist_ok=True)
        a = daemon.Agent(cfg, since=0)
        tc = TestClient(app)
        tc.headers.update(a.client.http.headers)
        a.client.http = tc
        a.setup_secrets()
        assert board["c"].post("/api/machines/approve", headers=board["james"],
                               json={"machine": "studio"}).status_code == 200
        sock_dir = Path(tempfile.mkdtemp(prefix="mb", dir="/tmp"))          # unix sockets want short paths
        a.integrations.socket_path = sock_dir / "mcp.sock"
        a.integrations.start()
        stop = threading.Event()

        def poll():                     # the node's request loop
            while not stop.wait(0.2):
                a.poll_requests()

        threading.Thread(target=poll, daemon=True).start()
        scene_token = board["t"]["scene"]["Authorization"].split()[1]
        yield {**board, "a": a, "up": up, "sock": a.integrations.socket_path, "scene_token": scene_token}
        stop.set()
        a.integrations.stop()
        shutil.rmtree(sock_dir, ignore_errors=True)


def ask(bridge: Bridge, method: str, params: dict | None = None) -> dict:
    out = bridge.answer({"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}})
    assert "error" not in out, out
    return out["result"]


def follow_sign_in(up: Upstream, c: TestClient, url: str) -> str:
    """The person opens the link: the server sends their browser to core's callback."""
    r = httpx.get(url, follow_redirects=False)
    back = urlparse(r.headers["location"])
    assert back.path == "/oauth/callback"
    page = c.get("/oauth/callback", params=parse_qs(back.query))
    return page.text


def everything_stored(data: Path) -> str:
    conn = db.connect(data / "board.db")
    if db.is_postgres(conn):
        from messageboard.server import pg

        tables = pg.tables(conn)
    else:
        tables = [r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type = 'table'")]
    return "".join(str(row) for t in tables for row in conn.execute(f"SELECT * FROM {t}"))


def test_a_session_signs_in_through_the_node_and_never_sees_a_token(node):
    c, up = node["c"], node["up"]
    out = io.StringIO()
    bridge = Bridge("sheep", node["scene_token"], node["sock"], out=out)
    init = ask(bridge, "initialize", {"protocolVersion": "2025-06-18"})
    assert init["serverInfo"]["name"] == "sheep" and init["instructions"] == "Sheep publishes pages."
    assert bridge.info["person"] == "james" and bridge.info["member"] == "scene"
    # not signed in yet: the only tool gives a link
    assert [t["name"] for t in ask(bridge, "tools/list")["tools"]] == ["sheep_sign_in"]
    got = ask(bridge, "tools/call", {"name": "sheep_sign_in"})
    text = got["content"][0]["text"]
    assert "Post this link to @james" in text and not got.get("isError")
    url = text.split("\n")[-1]
    assert urlparse(url).netloc == f"127.0.0.1:{up.port}"
    assert parse_qs(urlparse(url).query)["redirect_uri"] == ["http://test/oauth/callback"]

    page = follow_sign_in(up, c, url)
    assert "Signed in to Sheep" in page and "@james" in page

    tools = ask(bridge, "tools/list")["tools"]
    assert [t["name"] for t in tools] == ["publish"]
    res = ask(bridge, "tools/call", {"name": "publish", "arguments": {"name": "notes", "html": "<b>hi</b>"}})
    assert "published notes" in res["content"][0]["text"] and up.calls == ["notes"]

    # the token is sealed in the vault, as James's, and only James is on it
    item = c.get("/api/vault/oauth.sheep.james", headers=node["james"]).json()
    assert item["created_by"] == "james" and item["access"] == ["james"] and item["machines"] == ["studio"]
    assert item["kind"] == "oauth" and {e["action"] for e in item["log"]} >= {"stored", "run"}
    # nothing anywhere holds the token or the code: not core's database, not what the session saw
    stored, said = everything_stored(node["data"]), out.getvalue() + text + json.dumps(tools)
    for token in up.access:
        assert token not in stored and token not in said
    assert not up.codes and "code-" not in stored


def test_the_app_starts_a_sign_in_for_a_person(node):
    c, up = node["c"], node["up"]
    r = c.post("/api/integrations/sheep/sign-in", headers=node["james"], json={"machine": "studio", "wait": 15})
    assert r.status_code == 200, r.text
    got = r.json()
    assert got["status"] == "done" and got["url"].startswith(f"{up.base}/oauth/authorize?")
    assert "Signed in to Sheep" in follow_sign_in(up, c, got["url"])
    item = c.get("/api/vault/oauth.sheep.james", headers=node["james"]).json()
    assert item["access"] == ["james"]
    # agents can't start one for someone
    assert c.post("/api/integrations/sheep/sign-in", headers=node["t"]["scene"],
                  json={"machine": "studio"}).status_code == 403


def test_the_app_signs_in_through_the_extensions_route(node):
    """The same sign-in from the one route (MB-237): no form, so the extension's own; the list says
    which machines you've signed in on."""
    c, up = node["c"], node["up"]
    app = app_token(node["data"], "james", "iPhone")
    r = c.post("/v1/workspaces/ws_1/extensions/sheep/sign-in", headers=app, json={"machine": "studio"})
    assert r.status_code == 201, r.text
    got = r.json()
    assert got["state"] == "open" and got["id"] is None and got["job"].startswith("job_")
    assert got["url"].startswith(f"{up.base}/oauth/authorize?")
    assert "Signed in to Sheep" in follow_sign_in(up, c, got["url"])
    assert c.get("/api/vault/oauth.sheep.james", headers=node["james"]).json()["access"] == ["james"]
    conn = db.connect(node["data"] / "board.db")
    try:
        james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
        assert oauth.signed_in_on(conn, "sheep", james) == ["studio"] and oauth.signed_in_on(conn, "other", james) == []
    finally:
        conn.close()


def test_with_no_machine_core_picks_the_one_running_it(node):
    c, up, mac = node["c"], node["up"], node["mac"]
    app = app_token(node["data"], "james", "iPhone")
    r = c.post("/v1/workspaces/ws_1/extensions/sheep/sign-in", headers=app, json={})
    assert r.status_code == 409 and "no machine runs sheep" in r.text
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "studio", "extensions": [
        {"id": "sheep", "version": "0.1.0", "state": "running"}]}}, headers=mac)
    r = c.post("/v1/workspaces/ws_1/extensions/sheep/sign-in", headers=app, json={})
    assert r.status_code == 201, r.text
    assert r.json()["state"] == "open" and "Signed in to Sheep" in follow_sign_in(up, c, r.json()["url"])


def test_codes_go_once_to_the_machine_that_asked(node, monkeypatch):
    conn = db.connect(node["data"] / "board.db")
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    oauth.register(conn, state="s" * 20, extension="sheep", machine="studio", person_id=james, started_by=None)
    conn.close()
    c, mac = node["c"], node["mac"]
    monkeypatch.setattr(node["a"], "poll_requests", lambda: None)     # leave the code for this test to take
    monkeypatch.setattr(oauth, "CALLBACK_WAIT", 0.5)
    page = c.get("/oauth/callback", params={"state": "s" * 20, "code": "the-code"})
    assert page.status_code == 200 and "Finishing on studio" in page.text
    assert "the-code" not in everything_stored(node["data"])
    # the request it queued doesn't show its state to an app listing requests
    listed = next(r for r in c.get("/api/requests", headers=node["james"]).json() if r["kind"] == "oauth_code")
    assert "state" not in listed["params"] and listed["params"]["extension"] == "sheep"
    assert c.post("/api/agent/oauth/code", headers=mac, json={"state": "s" * 20, "machine": "laptop"}).status_code == 404
    first = c.post("/api/agent/oauth/code", headers=mac, json={"state": "s" * 20, "machine": "studio"})
    assert first.json() == {"code": "the-code", "iss": None}
    assert c.post("/api/agent/oauth/code", headers=mac, json={"state": "s" * 20, "machine": "studio"}).status_code == 404
    # a state can be used once, and an unknown one is refused
    again = c.get("/oauth/callback", params={"state": "s" * 20, "code": "x"})
    assert again.status_code == 400 and "already" in again.text
    assert c.get("/oauth/callback", params={"state": "nope" * 5, "code": "x"}).status_code == 400
    assert "denied" in c.get("/oauth/callback", params={"error": "access_denied",
                                                         "error_description": "denied"}).text


def test_only_a_node_asks_whose_a_session_is(node):
    c = node["c"]
    assert c.post("/api/agent/oauth/person", headers=node["mac"],
                  json={"token": node["scene_token"]}).json() == {"member": "scene", "person": "james"}
    assert c.post("/api/agent/oauth/person", headers=node["t"]["scene"],
                  json={"token": node["scene_token"]}).status_code == 403
    assert c.post("/api/agent/oauth/person", headers=node["mac"], json={"token": "nope"}).status_code == 404


def test_another_persons_session_doesnt_ride_your_sign_in(node):
    c, up = node["c"], node["up"]
    r = c.post("/api/integrations/sheep/sign-in", headers=node["james"], json={"machine": "studio", "wait": 15})
    follow_sign_in(up, c, r.json()["url"])
    ana = make_token(node["data"], "ana", "member", "human")
    conn = db.connect(node["data"] / "board.db")
    conn.execute("UPDATE members SET spawned_by = (SELECT id FROM members WHERE handle = 'ana') "
                 "WHERE handle = 'editor'")
    conn.close()
    assert ana
    bridge = Bridge("sheep", node["t"]["editor"]["Authorization"].split()[1], node["sock"], out=io.StringIO())
    ask(bridge, "initialize")
    assert bridge.info["person"] == "ana"
    assert [t["name"] for t in ask(bridge, "tools/list")["tools"]] == ["sheep_sign_in"]
    res = ask(bridge, "tools/call", {"name": "publish", "arguments": {"name": "x", "html": ""}})
    assert res.get("isError") and "@ana isn't signed in" in res["content"][0]["text"] and up.calls == []


def test_the_access_log_never_has_a_code():
    from messageboard.server.app import _NoOAuthCodes

    rec = logging.LogRecord("uvicorn.access", logging.INFO, "", 0, '%s - "%s %s HTTP/%s" %d',
                            ("1.2.3.4", "GET", "/oauth/callback?code=secret&state=x", "1.1", 200), None)
    _NoOAuthCodes().filter(rec)
    assert "secret" not in rec.getMessage() and "/oauth/callback" in rec.getMessage()


def test_a_bridge_with_no_node_says_so():
    bridge = Bridge("sheep", "t", Path("/tmp/mb-no-such.sock"), out=io.StringIO())
    assert ask(bridge, "initialize")["serverInfo"]["name"] == "sheep"
    assert ask(bridge, "tools/list") == {"tools": []}
    res = ask(bridge, "tools/call", {"name": "publish"})
    assert res["isError"] and "isn't running sheep" in res["content"][0]["text"]


def test_an_mcp_extension_runs_once_on_the_node(node):
    a = node["a"]
    assert "sheep" in a.integrations.hosts and "sheep" not in a.ext_jobs.hosts
    assert a.integrations.kinds() == ["oauth_start", "oauth_code"]
    assert [e["id"] for e in a.info()["extensions"]] == ["sheep"]
