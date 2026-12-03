"""Signing in to an MCP server through a node (server/oauth.py; the node's side is node/src/extensions/mcp.rs):
the node asks whose a session is and for a link, the person signs in, the code reaches the node from core's
memory only, and the tokens are sealed in the vault as that person's, which only their sessions' node
opens. Core's routes, with tests/fake_vault_node.py making the node's calls and standing in for the
extension against tests/oauth_upstream.py; the session's bridge is the Rust node's."""

import logging
import re
import time
from pathlib import Path
from urllib.parse import parse_qs, urlparse

import httpx
import pytest
from fastapi.testclient import TestClient

from messageboard.server import db, ext_scope, names, oauth, vault

from .fake_vault_node import McpSignIn, Pump
from .oauth_upstream import Upstream
from .test_secrets import board  # noqa: F401 - the fixture
from .test_server import make_token
from .test_sign_ins import start
from .test_v1 import app_token

WS = "/v1/workspaces/ws_1"


@pytest.fixture
def node(board, monkeypatch):  # noqa: F811
    """studio's node running the sheep extension against a stand-in server, doing its jobs in the
    background, and @scene, an agent James spawned, with a session on it. `running`: the machines the
    stream says run sheep (ext_scope.running_on), where a sign-in to it can go."""
    with Upstream() as up:
        conn = db.connect(board["data"] / "board.db")
        conn.execute("UPDATE members SET spawned_by = (SELECT id FROM members WHERE handle = 'james') "
                     "WHERE handle = 'scene'")
        conn.close()
        running = {"studio"}
        monkeypatch.setattr(ext_scope, "running_on", lambda ws, ext: set(running) if ext == "sheep" else set())
        studio = board["node"]()
        studio.mcp = McpSignIn("sheep", up)
        with Pump(studio, heartbeats=False) as pump:
            yield {**board, "studio": studio, "up": up, "pump": pump, "running": running,
                   "scene_token": board["t"]["scene"]["Authorization"].split()[1]}


@pytest.fixture
def two(node):
    """And laptop's node, with its own token and approved key, running sheep too: both nodes doing their jobs,
    and sending heartbeats, so each is there to reseal."""
    laptop = node["node"]("laptop", token=make_token(node["data"], "laptop", "agent"))
    laptop.mcp = McpSignIn("sheep", node["up"])
    node["running"].add("laptop")
    node["pump"].__exit__(None, None, None)
    for n in (node["studio"], laptop):
        n.heartbeat()
    with Pump(node["studio"], laptop) as pump:
        yield {**node, "laptop": laptop, "pump": pump, "app": app_token(node["data"], "james", "iPhone")}


def follow_sign_in(up: Upstream, c: TestClient, url: str, app: dict) -> dict:
    """The person opens the link, core's go link, in their app's sign-in window (MB-820): core sends it on to the
    provider's page, the provider sends it back to core's callback, which sends the window back to the app with a
    one-time token, and their app (`app`) finishes it. The sign-in, as FinishSignIn says."""
    go = urlparse(url)
    assert go.path.startswith("/oauth/go/"), url
    to = c.get(go.path, follow_redirects=False)
    assert to.status_code == 302 and to.headers["location"].startswith(f"{up.base}/oauth/authorize?"), to.headers
    r = httpx.get(to.headers["location"], follow_redirects=False)
    back = urlparse(r.headers["location"])
    assert back.path == "/oauth/callback"
    done = finish(c, app, finish_token(c.get("/oauth/callback", params=parse_qs(back.query), follow_redirects=False)))
    assert done.status_code == 200, done.text
    return done.json()["signIn"]


def callback(c: TestClient, **params):
    """The provider sends the browser back to core's callback (its redirect to the app isn't followed)."""
    return c.get("/oauth/callback", params=params, follow_redirects=False)


def finish_token(back) -> str:
    """The one-time token core's callback sends back to the app's sign-in window (MB-820), in the fragment."""
    assert back.status_code == 302, back.text
    where = back.headers["location"]
    assert re.fullmatch(r"pointman://finish-sign-in#[A-Za-z0-9_-]{32}", where), where
    return where.split("#", 1)[1]


def came_back_with(back) -> str:
    """The words core's callback sends back to the app instead of a token."""
    assert back.status_code == 302, back.text
    where = urlparse(back.headers["location"])
    assert (where.scheme, where.netloc, where.fragment) == ("pointman", "finish-sign-in", ""), where
    assert "+" not in where.query, where                      # spaces as %20: the apps don't read + as one
    return parse_qs(where.query)["error"][0]


def finish(c: TestClient, app: dict, token: str):
    return c.post(f"{WS}/signIns:finish", json={"token": token}, headers=app)        # FinishSignIn


def everything_stored(data: Path) -> str:
    conn = db.connect(data / "board.db")
    if db.is_postgres(conn):
        from messageboard.server import pg

        tables = pg.tables(conn)
    else:
        tables = [r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type = 'table'")]
    return "".join(str(row) for t in tables for row in conn.execute(f"SELECT * FROM {t}"))


def test_a_session_signs_in_through_its_node_and_never_sees_a_token(node):
    c, up, studio = node["c"], node["up"], node["studio"]
    sheep = studio.mcp
    # whose the session is, from its own token: it uses the sign-ins of the person who spawned it
    who = studio.ask("POST", "/v1/node/agent/oauth/person", json={"token": node["scene_token"]})
    assert who == {"member": "scene", "person": "james"}
    assert sheep.load(studio, "james") is None                    # not signed in yet: the node gives a link
    url = sheep.start(studio, "james", started_by="scene")

    assert follow_sign_in(up, c, url, app_token(node["data"], "james", "iPhone"))["state"] == "STATE_DONE"
    # the node opens James's tokens from its seal, to call upstream with
    assert sheep.load(studio, "james")["access_token"] in up.access

    # the token is sealed in the vault, as James's, and only James is on it
    item = c.get(f"{WS}/secrets/oauth.sheep.james", headers=node["james"]).json()["secret"]
    assert item["createdBy"]["name"] == "james" and [m["name"] for m in item["access"]] == ["james"]
    assert [m["name"] for m in item["machines"]] == ["studio"]
    assert {e["action"] for e in item["log"]} >= {"ACTION_STORED", "ACTION_RUN"}
    audit = c.get(f"{WS}/auditEvents", params={"limit": 200},
                  headers=app_token(node["data"], "james", "iPhone")).json()["auditEvents"]
    assert any(a["action"] == "oauth.sign_in" and a["detail"]["started_by"] == "scene" for a in audit)
    # nothing in core's database holds the token or the code
    stored = everything_stored(node["data"])
    for token in up.access:
        assert token not in stored
    assert not up.codes and "code-" not in stored


def test_the_app_signs_in_through_the_extensions_route(node):
    """The same sign-in from the one route (MB-237): no form, so the extension's own; the list says
    which machines you've signed in on."""
    c, up = node["c"], node["up"]
    app = app_token(node["data"], "james", "iPhone")
    r = start(c, app, "sheep", ["studio"])
    assert r.status_code == 201, r.text
    got = r.json()["signIn"]
    assert got["state"] == "STATE_OPEN" and "id" not in got and got["job"]["id"].startswith("job_")
    assert got["url"].startswith("http://test/oauth/go/")                    # core's go link, never the provider's
    assert f"{up.base}/oauth/authorize" not in everything_stored(node["data"])   # (nor is the provider's kept)
    assert follow_sign_in(up, c, got["url"], app)["state"] == "STATE_DONE"
    # once it's back, its go link opens nothing
    assert "used or has expired" in came_back_with(c.get(urlparse(got["url"]).path, follow_redirects=False))
    assert [m["name"] for m in c.get(f"{WS}/secrets/oauth.sheep.james", headers=app).json()["secret"]["access"]] == \
        ["james"]
    conn = db.connect(node["data"] / "board.db")
    try:
        james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
        assert oauth.signed_in_on(conn, "sheep", james) == ["studio"] and oauth.signed_in_on(conn, "other", james) == []
    finally:
        conn.close()


def test_with_no_nodes_core_picks_one_running_it(node):
    c, up = node["c"], node["up"]
    app = app_token(node["data"], "james", "iPhone")
    node["running"].clear()
    r = start(c, app, "sheep")
    assert r.status_code == 409 and "sheep is on no machine" in r.text
    node["running"].add("studio")
    r = start(c, app, "sheep")
    assert r.status_code == 201, r.text
    got = r.json()["signIn"]
    assert got["state"] == "STATE_OPEN" and follow_sign_in(up, c, got["url"], app)["state"] == "STATE_DONE"


def test_codes_go_once_to_the_machine_that_asked(node, monkeypatch):
    conn = db.connect(node["data"] / "board.db")
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    oauth.register(conn, state="s" * 20, extension="sheep", machine="studio", person_id=james, started_by=None)
    conn.close()
    c, mac = node["c"], node["mac"]
    node["pump"].__exit__(None, None, None)                          # leave the code for this test to take
    monkeypatch.setattr(oauth, "CALLBACK_WAIT", 0.5)
    token = finish_token(callback(c, state="s" * 20, code="the-code"))
    # nothing goes to the machine until James's app finishes it (MB-820)
    assert not [r for r in c.get("/api/requests", headers=node["james"]).json() if r["kind"] == "oauth_code"]
    got = finish(c, app_token(node["data"], "james", "iPhone"), token)
    assert got.status_code == 200 and got.json()["signIn"]["state"] == "STATE_STORING", got.text
    assert "the-code" not in everything_stored(node["data"]) and token not in everything_stored(node["data"])
    # the request it queued doesn't show its state to an app listing requests
    listed = next(r for r in c.get("/api/requests", headers=node["james"]).json() if r["kind"] == "oauth_code")
    assert "state" not in listed["params"] and listed["params"]["extension"] == "sheep"
    assert c.post("/api/agent/oauth/code", headers=mac, json={"state": "s" * 20, "machine": "laptop"}).status_code == 404
    first = c.post("/api/agent/oauth/code", headers=mac, json={"state": "s" * 20, "machine": "studio"})
    assert first.json() == {"code": "the-code", "iss": None}
    assert c.post("/api/agent/oauth/code", headers=mac, json={"state": "s" * 20, "machine": "studio"}).status_code == 404
    # a state can be used once, and an unknown one is refused
    assert "already" in came_back_with(callback(c, state="s" * 20, code="x"))
    assert "isn't one of ours" in came_back_with(callback(c, state="nope" * 5, code="x"))
    assert came_back_with(callback(c, error="access_denied", error_description="denied")) == "denied"


def test_only_the_person_whose_sign_in_it_is_finishes_it(node, monkeypatch):
    # MB-820 (shipwright, thread 32338 [32494]): login CSRF. Whose browser comes back to the callback isn't known, so a
    # link sent to someone else would finish with their account, into James's tokens. Only James's own app finishes it.
    conn = db.connect(node["data"] / "board.db")
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    oauth.register(conn, state="m" * 20, extension="sheep", machine="studio", person_id=james, started_by=None)
    conn.close()
    c, mac = node["c"], node["mac"]
    node["pump"].__exit__(None, None, None)
    monkeypatch.setattr(oauth, "CALLBACK_WAIT", 0.5)
    make_token(node["data"], "ana", "member", "human")
    ana = app_token(node["data"], "ana", "iPad")
    token = finish_token(callback(c, state="m" * 20, code="anas-code"))
    r = finish(c, ana, token)
    assert r.status_code == 403 and "@james started this sign-in" in r.text
    # nothing went to the machine, the code is gone, and so is the token and the state
    assert not [r for r in c.get("/api/requests", headers=node["james"]).json() if r["kind"] == "oauth_code"]
    assert c.post("/api/agent/oauth/code", headers=mac, json={"state": "m" * 20, "machine": "studio"}).status_code == 404
    james_app = app_token(node["data"], "james", "iPhone")
    assert finish(c, james_app, token).status_code == 404
    assert "already" in came_back_with(callback(c, state="m" * 20, code="x"))
    assert "anas-code" not in everything_stored(node["data"]) and token not in everything_stored(node["data"])
    # and James sees it in the audit log: someone consented to his sign-in's link
    audit = c.get(f"{WS}/auditEvents", params={"limit": 200}, headers=james_app).json()["auditEvents"]
    entry = next(a for a in audit if a["action"] == "sign_in.finish_refused")
    assert (entry["detail"]["whose"], entry["detail"]["tried"], entry["detail"]["extension"]) == ("james", "ana",
                                                                                                "sheep")


def test_a_go_link_sends_browsers_only_to_https_or_this_machine():
    # MB-820: what core's /oauth/go may 302 to, as a node gives it
    assert oauth.provider_link("https://accounts.google.com/o/oauth2/v2/auth?state=s")
    assert oauth.provider_link("http://127.0.0.1:8123/oauth/authorize") and oauth.provider_link("http://localhost/a")
    for bad in ("http://evil.example/a", "javascript:alert(1)", "pointman://finish-sign-in#t", "", None):
        assert not oauth.provider_link(bad), bad


def test_the_app_opens_only_its_own_waiting_mcp_go_links(node):
    # MB-832: an MCP sign-in's go link is James's own while it waits (his agents' too, by person_of); one 404 otherwise
    import hashlib

    conn = db.connect(node["data"] / "board.db")
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    oauth.register(conn, state="w" * 20, extension="sheep", machine="studio", person_id=james, started_by=None,
                   url="https://up.example/oauth/authorize?state=" + "w" * 20)
    conn.close()
    c, h = node["c"], hashlib.sha256(("w" * 20).encode()).hexdigest()
    node["pump"].__exit__(None, None, None)
    make_token(node["data"], "ana", "member", "human")
    james_app, ana = app_token(node["data"], "james", "iPhone"), app_token(node["data"], "ana", "iPad")
    check = lambda who: c.post(f"{WS}/signIns:check", json={"hash": h}, headers=who)  # noqa: E731
    assert check(james_app).status_code == 200
    assert check(ana).status_code == 404 and "james" not in check(ana).text
    assert c.get(f"/oauth/go/{h}", follow_redirects=False).headers["location"].startswith("https://up.example/")
    finish_token(callback(c, state="w" * 20, code="c0de"))
    assert check(james_app).status_code == 404                     # used: it isn't waiting any more


def test_only_a_node_asks_whose_a_session_is(node):
    c = node["c"]
    assert c.post("/api/agent/oauth/person", headers=node["mac"],
                  json={"token": node["scene_token"]}).json() == {"member": "scene", "person": "james"}
    assert c.post("/api/agent/oauth/person", headers=node["t"]["scene"],
                  json={"token": node["scene_token"]}).status_code == 403
    assert c.post("/api/agent/oauth/person", headers=node["mac"], json={"token": "nope"}).status_code == 404


def test_another_persons_session_doesnt_ride_your_sign_in(node):
    c, up, studio = node["c"], node["up"], node["studio"]
    app = app_token(node["data"], "james", "iPhone")
    follow_sign_in(up, c, start(c, app, "sheep", ["studio"]).json()["signIn"]["url"], app)
    ana = make_token(node["data"], "ana", "member", "human")
    conn = db.connect(node["data"] / "board.db")
    conn.execute("UPDATE members SET spawned_by = (SELECT id FROM members WHERE handle = 'ana') "
                 "WHERE handle = 'editor'")
    conn.close()
    assert ana
    # @editor's session is Ana's: core gives her no tokens, though James's are there
    editor = node["t"]["editor"]["Authorization"].split()[1]
    assert studio.ask("POST", "/v1/node/agent/oauth/person", json={"token": editor}) == {"member": "editor",
                                                                                         "person": "ana"}
    assert studio.mcp.load(studio, "ana") is None and studio.mcp.load(studio, "james")


def test_the_access_log_never_has_a_code():
    from messageboard.server.app import _NoOAuthCodes

    rec = logging.LogRecord("uvicorn.access", logging.INFO, "", 0, '%s - "%s %s HTTP/%s" %d',
                            ("1.2.3.4", "GET", "/oauth/callback?code=secret&state=x", "1.1", 200), None)
    _NoOAuthCodes().filter(rec)
    assert "secret" not in rec.getMessage() and "/oauth/callback" in rec.getMessage()


# ---------------------------------------------------------------- sign in once, one refresher (thread 10562 [10805])


def tokens(n, person: str = "james") -> dict | None:
    """What GET …/oauth/tokens answers a node: {secret_id, sealed, refresh}, or None (404)."""
    r = n.call("GET", "/v1/node/agent/oauth/tokens", params={"extension": "sheep", "person": person,
                                                             "machine": n.machine})
    if r.status_code == 404:
        return None
    assert r.status_code == 200, r.text
    return r.json()


def eventually(check, seconds: float = 10):
    deadline = time.monotonic() + seconds
    while not (got := check()):
        assert time.monotonic() < deadline, "timed out"
        time.sleep(0.05)
    return got


def sign_in(t, nodes=()) -> str:
    """James signs in to sheep from the app (on every machine it's on, unless `nodes`); the machine core started it
    on."""
    r = start(t["c"], t["app"], "sheep", nodes)
    assert r.status_code == 201 and r.json()["signIn"]["state"] == "STATE_OPEN", r.text
    got = r.json()["signIn"]
    assert follow_sign_in(t["up"], t["c"], got["url"], t["app"])["state"] == "STATE_DONE"
    return t["conn"].execute(f"SELECT {names.machine_named('machine_id')} FROM requests WHERE id = ?", (int(got["job"]["id"][4:]),)).fetchone()[0]


def save(n, state: str | None = None, person: str = "james"):
    """A node's POST of a new version of someone's sheep tokens (a refresh without a state)."""
    return n.call("POST", "/v1/node/agent/oauth/tokens", json={"extension": "sheep", "person": person,
                                                               "machine": n.machine, "state": state})


@pytest.fixture
def conn(two):
    c = db.connect(two["data"] / "board.db")
    yield c
    c.close()


def test_one_sign_in_works_on_every_node_its_on(two, conn):
    studio, laptop = two["studio"], two["laptop"]
    t = {**two, "conn": conn}
    # both there and neither signed in: the first; its node seals the tokens to itself, and is asked to reseal
    # them to studio, the other machine sheep is on with an approved key
    assert sign_in(t) == "laptop"
    asked = [(r["machine"], db.loads(r["params"])["machines"]) for r in
             conn.execute(f"SELECT {names.machine_named('machine_id')}, params FROM requests WHERE kind = 'secret_reseal' ORDER BY id")]
    assert asked == [("laptop", ["studio"])]
    got = eventually(lambda: tokens(studio))
    assert got["secret_id"] == tokens(laptop)["secret_id"]
    assert studio.mcp.load(studio, "james") == laptop.mcp.load(laptop, "james")
    assert studio.mcp.load(studio, "james")["access_token"] in two["up"].access
    # laptop signed in, so it refreshes them; studio uses what laptop stores
    assert (tokens(laptop)["refresh"], got["refresh"]) == (True, False)
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    assert oauth.signed_in_on(conn, "sheep", james) == ["laptop", "studio"]
    # the apps heard twice: signed in on laptop, then on studio
    changes = [r[0] for r in conn.execute("SELECT change FROM extension_changes WHERE extension = 'sheep' ORDER BY id")]
    assert changes == ["signed_in", "signed_in"]


def test_only_the_refresher_stores_a_new_version(two, conn):
    studio, laptop = two["studio"], two["laptop"]
    assert sign_in({**two, "conn": conn}) == "laptop"
    first = eventually(lambda: tokens(studio))["secret_id"]
    # studio's refresh is refused, on /v1/node and on /api alike, and a state that isn't its sign-in's doesn't help
    for path, state in (("/v1/node/agent/oauth/tokens", None), ("/api/agent/oauth/tokens", None),
                        ("/v1/node/agent/oauth/tokens", "s" * 24)):
        r = studio.call("POST", path, json={"extension": "sheep", "person": "james", "machine": "studio",
                                            "state": state})
        assert r.status_code == 409 and r.json()["error"]["code"] == "not_refresher", r.text
        assert "laptop refreshes @james's sheep sign-in" in r.json()["error"]["message"]
    # laptop refreshes: the new version reaches studio, still not its to refresh
    laptop.mcp.save(laptop, "james", {"access_token": "at-new", "refresh_token": "rt-new"})
    newest = tokens(laptop)["secret_id"]
    assert newest != first
    eventually(lambda: tokens(studio)["secret_id"] == newest)
    assert studio.mcp.load(studio, "james")["access_token"] == "at-new" and tokens(studio)["refresh"] is False
    # someone's first save, with nobody refreshing theirs yet, makes that machine their refresher
    assert save(studio, person="scene").status_code == 200
    assert oauth.refresher(conn, "oauth.sheep.scene") == "studio"


def test_a_sign_in_moves_the_refresher_to_its_machine(two, conn):
    studio, laptop = two["studio"], two["laptop"]
    t = {**two, "conn": conn}
    assert sign_in(t) == "laptop"
    eventually(lambda: tokens(studio))
    # James signs in again, on studio: that save carries its sign-in's state, so studio refreshes from now on
    assert sign_in(t, ["studio"]) == "studio"
    assert tokens(studio)["refresh"] is True and oauth.refresher(conn, "oauth.sheep.james") == "studio"
    eventually(lambda: tokens(laptop)["secret_id"] == tokens(studio)["secret_id"])
    assert tokens(laptop)["refresh"] is False
    assert save(laptop).status_code == 409
    # a state counts only once its machine took the code, and for 15 minutes
    two["pump"].__exit__(None, None, None)
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    with db.transaction(conn):
        oauth.register(conn, state="l" * 20, extension="sheep", machine="laptop", person_id=james, started_by=None)
        oauth.came_back(conn, "l" * 20, "the-code")
        oauth.finish(conn, "l" * 20, "the-code", None, james)
    assert save(laptop, "l" * 20).status_code == 409                  # not taken yet
    took = studio.call("POST", "/v1/node/agent/oauth/code", json={"state": "l" * 20, "machine": "studio"})
    assert took.status_code == 404                                    # laptop's code, not studio's
    assert laptop.ask("POST", "/v1/node/agent/oauth/code", json={"state": "l" * 20, "machine": "laptop"})["code"]
    conn.execute("UPDATE oauth_states SET taken_at = taken_at - 901")
    assert save(laptop, "l" * 20).status_code == 409                  # taken over 15 minutes ago
    conn.execute("UPDATE oauth_states SET taken_at = ?", (db.now(),))
    assert save(laptop, "l" * 20).status_code == 200
    assert oauth.refresher(conn, "oauth.sheep.james") == "laptop" and save(studio).status_code == 409
    # each save the sign-in makes carries its state, so it counts again, for those 15 minutes
    assert save(laptop, "l" * 20).status_code == 200


def test_a_refresher_away_15_minutes_hands_on(two, conn, monkeypatch):
    studio, laptop = two["studio"], two["laptop"]
    assert sign_in({**two, "conn": conn}) == "laptop"
    first = eventually(lambda: tokens(studio))["secret_id"]
    two["pump"].__exit__(None, None, None)
    # laptop refreshes, and goes before it reseals the new version to studio, which still gets the one before
    laptop.mcp.save(laptop, "james", {"access_token": "at-2", "refresh_token": "rt-2"})
    assert tokens(studio)["secret_id"] == first and tokens(laptop)["secret_id"] != first
    off = {"laptop": db.now() - 600}                   # studio's node is on the stream (None)
    monkeypatch.setattr(oauth, "off_since", lambda machine: off.get(machine))
    conn.execute("UPDATE agents SET last_seen = last_seen - 1000")
    # off 10 minutes: laptop still refreshes
    refreshes = lambda n: n.ask("GET", "/v1/node/agent/oauth/refreshes", params={"machine": n.machine})  # noqa: E731
    assert tokens(studio)["refresh"] is False and refreshes(studio) == []
    # off 15 minutes, but a heartbeat since: still there
    off["laptop"] = db.now() - 901
    laptop.heartbeat()
    assert tokens(studio)["refresh"] is False
    # off 15 minutes and no heartbeat: studio would take over, but it hasn't the newest version yet
    conn.execute("UPDATE agents SET last_seen = last_seen - 1000")
    assert tokens(studio)["refresh"] is False and refreshes(studio) == []
    assert oauth.refresher(conn, "oauth.sheep.james") == "laptop"
    # once it has, studio refreshes, and laptop, back, uses what studio stores
    assert laptop.poll() >= 1                          # the reseal it was asked for
    assert refreshes(studio) == [{"extension": "sheep", "person": "james"}]
    assert tokens(studio)["refresh"] is True and oauth.refresher(conn, "oauth.sheep.james") == "studio"
    off.pop("laptop")
    assert refreshes(laptop) == [] and tokens(laptop)["refresh"] is False and save(laptop).status_code == 409
    # the route is a node's, for its own machine
    monkeypatch.setenv("MB_NODE_BINDING", "enforce")
    assert two["c"].get("/v1/node/agent/oauth/refreshes", params={"machine": "studio"},
                        headers=two["james"]).status_code == 403
    assert laptop.call("GET", "/v1/node/agent/oauth/refreshes", params={"machine": "studio"}).status_code == 403


def test_a_sign_in_starts_on_one_of_its_nodes(two, conn, monkeypatch):
    from messageboard.server.v1 import extensions as routes

    monkeypatch.setattr(routes, "SIGN_IN_WAIT", 0.1)
    c, app = two["c"], two["app"]
    two["pump"].__exit__(None, None, None)             # its jobs stay queued, to see where each went
    r = c.post(f"{WS}/mcp-servers", headers=app, json={"name": "notion", "mcpServer": {
        "transport": "TRANSPORT_HTTP", "url": "https://mcp.notion.com/mcp", "oauth": True,
        "scope": {"machines": [{"name": "studio"}, {"name": "laptop"}]}}})
    assert r.status_code == 201, r.text

    def on(nodes=(), ext="notion"):
        """Where a sign-in to `ext` on `nodes` (every machine it's on, unless named) starts, or why it can't."""
        r = start(c, app, ext, nodes)
        if r.status_code != 201:
            return r.status_code, r.json()["error"]["message"]
        got = r.json()["signIn"]
        assert got["state"] == "STATE_STARTING"
        return conn.execute(f"SELECT {names.machine_named('machine_id')} FROM requests WHERE id = ?", (int(got["job"]["id"][4:]),)).fetchone()[0]

    # both there, signed in on neither: the first; or the one named
    assert on() == "studio" and on(["laptop"]) == "laptop"
    # signed in on studio: laptop
    with db.transaction(conn):
        james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
        sid = oauth.new_tokens(conn, extension="notion", person_id=james, machine="studio")
        vault.ready(conn, sid, {"studio": "sealed"}, {"kind": "oauth"})
    assert on() == "laptop"
    # laptop's node not there: studio, though signed in there
    conn.execute(f"UPDATE agents SET last_seen = 0 WHERE {db.json_text('info', 'hostname')} = 'laptop'")
    assert on() == "studio"
    names.machine_number(conn, "nixos")                      # a machine core knows, that notion isn't on
    assert on(["nixos"]) == (400, "nodes: notion is on studio, laptop, not nixos")
    # a server whose auth isn't oauth, and one on no machine
    r = c.post(f"{WS}/mcp-servers", headers=app, json={"name": "plain", "mcpServer": {
        "transport": "TRANSPORT_HTTP", "url": "https://plain.dev/mcp"}})
    assert r.status_code == 201, r.text
    assert on(ext="plain") == (400, "plain isn't signed in to: its auth is none")
    r = c.patch(f"{WS}/mcp-servers/notion", headers=app, json={"updateMask": "scope", "changes": {"scope": {}}})
    assert r.status_code == 200 and r.json()["mcpServer"]["scope"] == {}, r.text
    assert on() == (409, "notion is on no machine: give it nodes first")


def test_an_mcp_sign_in_opened_in_your_own_browser_finishes_there(node):
    # MB-1051: an MCP server's sign-in opened in James's own browser with OpenSignIn's key comes back to a page that
    # says it's done, once the node has the tokens; no app finishes it
    c, up, studio = node["c"], node["up"], node["studio"]
    app = app_token(node["data"], "james", "iPhone")
    link = urlparse(studio.mcp.start(studio, "james", started_by="scene"))
    h = link.path.rsplit("/", 1)[1]
    url = urlparse(c.post(f"{WS}/signIns:open", json={"hash": h}, headers=app).json()["url"])
    assert url.netloc == link.netloc        # the node's go link's address: the callback's, where the cookie must be
    to = c.get(f"{url.path}?{url.query}", follow_redirects=False)
    assert to.status_code == 302 and to.headers["location"].startswith(f"{up.base}/oauth/authorize?")
    cookie = to.headers["set-cookie"].split(";", 1)[0]
    back = urlparse(httpx.get(to.headers["location"], follow_redirects=False).headers["location"])
    page = c.get("/oauth/callback", params=parse_qs(back.query), headers={"Cookie": cookie}, follow_redirects=False)
    assert page.status_code == 200 and "Pointman is signed in to" in page.text, page.text
    assert "scene can use" in page.text and "@scene" not in page.text and "on studio" in page.text
    assert studio.mcp.load(studio, "james")["access_token"] in up.access
    stored = everything_stored(node["data"])
    assert cookie.split("=", 1)[1] not in stored and url.query[2:] not in stored
