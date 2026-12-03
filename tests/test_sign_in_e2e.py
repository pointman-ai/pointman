"""MB-216 end to end: an extension's account signed in from the apps, against core's real routes, with
the calls the Rust node makes (node/src/extensions/mod.rs: `credential.sign_in`, `credential.code`). The
value the extension gives back reaches the vault sealed to the machine's key, bound to the version core
made, and opens to the same value; neither it nor the code is in any job."""

import hashlib
import json
import logging
import re
import threading
import time
from urllib.parse import urlparse

from fastapi.testclient import TestClient

from messageboard.server import db, names, oauth, sign_ins
from tests import sealing
from tests.fake_vault_node import Node
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_oauth import callback, came_back_with, everything_stored, finish_token
from tests.test_server import make_token
from tests.test_sign_ins import BASE, answer, claim, finish, setup, sign_in, start
from tests.test_v1 import app_token

URL = "https://claude.com/cai/oauth/authorize?x"
TOKEN = json.dumps({"kind": "env", "vars": {"CLAUDE_CODE_OAUTH_TOKEN": "sk-ant-oat01-" + "s" * 40}})


def test_the_node_and_core_sign_an_account_in_together(env):  # noqa: F811
    c = env["client"]
    conn = db.connect(env["data"] / "board.db")
    node = Node(env["app"], env["mac"])
    conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                 "VALUES (?, ?, 'mac', 0, ?)", (names.machine_number(conn, "studio"), node.public, node.public))
    conn.commit()
    app = app_token(env["data"], "james", "iphone")

    def take(kind):
        req = node.ask("POST", "/v1/node/requests/claim", json={"kinds": [kind], "machine": "studio"})
        assert req and req["kind"] == kind, req
        p = req["params"]
        assert (p["ext"], p["form"], p["sign_in"]) == ("rota", "account", sid) and p["label"].lower() == "work"
        return req

    def finish(req, status, message, result=None):
        node.ask("PATCH", f"/v1/node/requests/{req['id']}", json={"status": status, "message": message,
                                                                  "result": result})

    # the app starts it; the node's job gives the extension's link back to the app
    sid = start(c, app, "rota", ["studio"], form="account", label="Work").json()["signIn"]["id"]
    req = take("credential.sign_in")
    assert req["params"]["person"] == "james"
    finish(req, "done", "Open the link and sign in for rota.work",
           {"url": URL, "prompt": "Paste the code the page shows.", "item": "rota.work"})
    got = sign_in(c, app, sid)
    assert (got["state"], got["url"], got["secret"]) == ("STATE_CODE", URL, {"name": "rota.work"})   # (not in the vault yet)

    # the person pastes the code; the node takes it once, gets the value, seals it and stores it as James's
    assert answer(c, app, sid, "c0de-c0de").json()["signIn"]["state"] == "STATE_STORING"
    req = take("credential.code")
    code = node.ask("GET", f"/v1/node/sign-ins/{sid}/code", params={"machine": "studio"})
    assert code["code"] == "c0de-c0de"
    assert not node.call("GET", f"/v1/node/sign-ins/{sid}/code", params={"machine": "studio"}).json().get("code")
    made = node.ask("POST", "/v1/node/secrets", json={"sign_in": sid, "name": "rota.work"})
    assert made["item"] == "rota.work" and made["version"] == 1
    assert made["seal_to"] == [{"machine": "studio", "key": node.public}]
    number = int(made["id"].rsplit("_", 1)[-1])
    node.ask("PUT", f"/v1/node/secrets/{made['id']}/seals", json={"seals": [
        {"machine": t["machine"], "sealed": sealing.seal(TOKEN.encode(), t["key"], number)} for t in made["seal_to"]]})
    finish(req, "done", "rota.work is in the vault, version 1", {"item": "rota.work", "version": 1})
    got = sign_in(c, app, sid)
    assert (got["state"], got["secret"]["name"], got["version"]) == ("STATE_DONE", "rota.work", 1)
    assert got["secret"]["id"].startswith("secret_")                                # in the vault: both halves

    # what core keeps opens with the machine's key, to the value, bound to that version's number
    row = conn.execute("""SELECT x.sealed, s.id FROM secret_seals x JOIN secrets s ON s.id = x.secret_id
                          JOIN vault_items i ON i.id = s.item_id JOIN machines mc ON mc.id = x.machine_id
                          WHERE i.name = 'rota.work' AND mc.name = 'studio'""").fetchone()
    assert row["id"] == number and sealing.unseal(row["sealed"], node.key, row["id"]).decode() == TOKEN
    # and nowhere else: not in a job, its result or message
    jobs = json.dumps([dict(r) for r in conn.execute("SELECT params, message, result FROM requests").fetchall()])
    assert "c0de-c0de" not in jobs and "sk-ant-oat01" not in jobs


def test_a_sign_in_that_waits_finishes_once_the_page_says_yes(env):  # noqa: F811
    # EXT-69 (James, thread 17421 [19057]): GitHub's device flow. The person enters the code shown on GitHub's
    # page; nothing comes back to paste, so the node waits for the extension and stores the value itself.
    c = env["client"]
    conn = db.connect(env["data"] / "board.db")
    node = Node(env["app"], env["mac"])
    conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                 "VALUES (?, ?, 'mac', 0, ?)", (names.machine_number(conn, "studio"), node.public, node.public))
    conn.commit()
    app = app_token(env["data"], "james", "iphone")
    gh = json.dumps({"kind": "env", "vars": {"GH_TOKEN": "gho_" + "g" * 36}})

    sid = start(c, app, "github", ["studio"], form="account", label="work").json()["signIn"]["id"]
    req = node.ask("POST", "/v1/node/requests/claim", json={"kinds": ["credential.sign_in"], "machine": "studio"})
    node.ask("PATCH", f"/v1/node/requests/{req['id']}", json={
        "status": "done", "message": "Open the link and sign in for github.work",
        "result": {"url": "https://github.com/login/device", "prompt": "Enter B6A7-33B7 at github.com/login/device",
                   "code": "B6A7-33B7", "waits": True, "item": "github.work"}})
    got = sign_in(c, app, sid)
    assert (got["state"], got["code"], got["waits"], got["secret"]) == ("STATE_WAITING", "B6A7-33B7", True,
                                                                       {"name": "github.work"})

    # nothing to paste: sending one is refused, and the node already has its wait job
    sent = answer(c, app, sid, "B6A7-33B7")
    assert sent.status_code == 409 and "finishes by itself" in sent.text
    req = node.ask("POST", "/v1/node/requests/claim", json={"kinds": ["credential.wait"], "machine": "studio"})
    assert req["kind"] == "credential.wait" and req["params"]["sign_in"] == sid
    assert sign_in(c, app, sid)["state"] == "STATE_WAITING"

    # the page said yes: the node stores the value as it does for a pasted code, past the 5-minute code window
    conn.execute("UPDATE sign_ins SET code_at = code_at - 400 WHERE id = ?", (int(sid.rsplit("_", 1)[-1]),))
    conn.commit()
    made = node.ask("POST", "/v1/node/secrets", json={"sign_in": sid, "name": "github.work"})
    number = int(made["id"].rsplit("_", 1)[-1])
    node.ask("PUT", f"/v1/node/secrets/{made['id']}/seals", json={"seals": [
        {"machine": t["machine"], "sealed": sealing.seal(gh.encode(), t["key"], number)} for t in made["seal_to"]]})
    node.ask("PATCH", f"/v1/node/requests/{req['id']}", json={
        "status": "done", "message": "github.work is in the vault, version 1",
        "result": {"item": "github.work", "version": 1}})
    got = sign_in(c, app, sid)
    assert (got["state"], got["secret"]["name"], got["version"]) == ("STATE_DONE", "github.work", 1)
    jobs = json.dumps([dict(r) for r in conn.execute("SELECT params, message, result FROM requests").fetchall()])
    assert "gho_" not in jobs


STATE = "St8-" + "k" * 28          # the stand-in extension's state (URL-safe, 16 to 128 characters)
GOOGLE = "https://accounts.google.com/o/oauth2/v2/auth?client_id=c&code_challenge=x&state=" + STATE
GO_PATH = "/oauth/go/" + hashlib.sha256(STATE.encode()).hexdigest()     # core's go link for it, as the node makes it
GO = "https://board.example" + GO_PATH
CODE = "4/0Ab-g00gle-c0de"


def finish_in_app(c, who, token: str):
    return c.post(f"{BASE}/signIns:finish", json={"token": token}, headers=who)       # FinishSignIn


def test_a_sign_in_that_comes_back_by_redirect_needs_nothing_pasted(env, caplog):  # noqa: F811
    # MB-816 (James, #extensions thread 32338): Google's Gmail and Calendar scopes need the authorization-code flow,
    # whose page shows no code. The extension's link comes back to core's /oauth/callback with its state and a code,
    # which go to the node as a pasted code would; the state is taken once, and neither is kept or logged.
    caplog.set_level(logging.DEBUG)
    c = env["client"]
    conn = db.connect(env["data"] / "board.db")
    node = Node(env["app"], env["mac"])
    conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                 "VALUES (?, ?, 'mac', 0, ?)", (names.machine_number(conn, "studio"), node.public, node.public))
    conn.commit()
    app = app_token(env["data"], "james", "iphone")
    refresh = "1//0g-refresh-" + "r" * 40

    # the node's start gives core's go link, and the provider's link and its state beside it: core keeps those two in
    # memory, and the result without them (MB-820: the provider's link is never kept or shown)
    sid = start(c, app, "google", ["studio"], form="account", label="work").json()["signIn"]["id"]
    req = node.ask("POST", "/v1/node/requests/claim", json={"kinds": ["credential.sign_in"], "machine": "studio"})
    node.ask("PATCH", f"/v1/node/requests/{req['id']}", json={
        "status": "done", "message": "Open the link and sign in for google.work",
        "result": {"url": GO, "provider_url": GOOGLE, "prompt": "Sign in with Google", "item": "google.work",
                   "state": STATE}})
    kept = db.loads(conn.execute("SELECT result FROM requests WHERE id = ?", (req["id"],)).fetchone()[0])
    assert kept == {"url": GO, "prompt": "Sign in with Google", "item": "google.work", "redirects": True}
    got = sign_in(c, app, sid)
    assert (got["state"], got["url"], got["waits"], got["secret"]) == ("STATE_WAITING", GO, True,
                                                                      {"name": "google.work"})
    # the go link, which the app opens in its sign-in window, goes on to the provider's page while it waits
    to = c.get(GO_PATH, follow_redirects=False)
    assert (to.status_code, to.headers["location"]) == (302, GOOGLE)
    assert "used or has expired" in came_back_with(c.get("/oauth/go/" + "0" * 64, follow_redirects=False))
    assert not got.get("code")                                          # nothing to show
    sent = answer(c, app, sid, "pasted")                                # and nothing to paste
    assert sent.status_code == 409 and "finishes by itself" in sent.text
    assert node.ask("POST", "/v1/node/requests/claim", json={"kinds": ["credential.wait", "credential.code"],
                                                             "machine": "studio"}) is None

    # a state that isn't one of ours gets the page as before, and the sign-in still waits
    assert "isn't one of ours" in came_back_with(callback(c, state="W" * 32, code="x"))
    assert sign_in(c, app, sid)["state"] == "STATE_WAITING"

    # Google sends the person back: core holds the code and sends the browser back to the app's sign-in window with a
    # one-time token (MB-820). Nothing goes to the node yet.
    token = finish_token(callback(c, state=STATE, code=CODE, scope="openid email", authuser="0", prompt="consent"))
    assert node.ask("POST", "/v1/node/requests/claim", json={"kinds": ["credential.code"], "machine": "studio"}) is None
    assert sign_in(c, app, sid)["state"] == "STATE_WAITING"

    # James's app finishes it: core queues credential.code, and the node takes the code once, its extension exchanges
    # it, and the node seals the value and stores it, while the finish waits to say how it went
    problems, phone = [], TestClient(env["app"])      # (the app's own client, from the node's thread)

    def the_node():
        try:
            deadline = time.time() + 20
            while (job := node.ask("POST", "/v1/node/requests/claim",
                                   json={"kinds": ["credential.code"], "machine": "studio"})) is None:
                assert time.time() < deadline, "no credential.code job"
                time.sleep(0.1)
            assert job["params"] == {"ext": "google", "form": "account", "label": "work", "sign_in": sid}
            assert sign_in(phone, app, sid)["state"] == "STATE_STORING"
            assert node.ask("GET", f"/v1/node/sign-ins/{sid}/code", params={"machine": "studio"}) == {"code": CODE}
            assert node.call("GET", f"/v1/node/sign-ins/{sid}/code", params={"machine": "studio"}).status_code == 404
            made = node.ask("POST", "/v1/node/secrets", json={"sign_in": sid, "name": "google.work"})
            number = int(made["id"].rsplit("_", 1)[-1])
            node.ask("PUT", f"/v1/node/secrets/{made['id']}/seals", json={"seals": [
                {"machine": s["machine"], "sealed": sealing.seal(refresh.encode(), s["key"], number)}
                for s in made["seal_to"]]})
            node.ask("PATCH", f"/v1/node/requests/{job['id']}", json={
                "status": "done", "message": "google.work is in the vault, version 1",
                "result": {"item": "google.work", "version": 1}})
        except Exception as e:      # noqa: BLE001 (said below, in the test's thread)
            problems.append(e)

    t = threading.Thread(target=the_node, daemon=True)
    t.start()
    done = finish_in_app(c, app, token)
    t.join(30)
    assert not problems, problems
    assert done.status_code == 200 and done.json()["signIn"]["state"] == "STATE_DONE", done.text
    assert finish_in_app(c, app, token).status_code == 404                 # a token finishes once
    got = sign_in(c, app, sid)
    assert (got["state"], got["secret"]["name"], got["version"]) == ("STATE_DONE", "google.work", 1)
    row = conn.execute("""SELECT x.sealed, s.id FROM secret_seals x JOIN secrets s ON s.id = x.secret_id
                          JOIN vault_items i ON i.id = s.item_id WHERE i.name = 'google.work'""").fetchone()
    assert sealing.unseal(row["sealed"], node.key, row["id"]).decode() == refresh

    # its state was taken once: coming back again doesn't finish
    assert "already used" in came_back_with(callback(c, state=STATE, code=CODE))
    # and its go link opens nothing now
    assert "used or has expired" in came_back_with(c.get(GO_PATH, follow_redirects=False))
    # neither the code, the state, the provider's link nor the token is in the database or a log line
    stored = everything_stored(env["data"])
    assert CODE not in stored and STATE not in stored and refresh not in stored and token not in stored
    logged = "\n".join(r.getMessage() for r in caplog.records          # (but the test client's own request lines)
                       if not r.name.startswith(("httpx", "httpcore")))
    assert CODE not in logged and STATE not in logged and token not in logged and GOOGLE not in logged


def test_a_redirect_with_an_error_a_bad_state_or_a_core_restart_fails_the_sign_in(env, monkeypatch):  # noqa: F811
    c, mac = env["client"], env["mac"]
    conn, app = setup(env)

    def started(label: str, state: str) -> str:
        sid = start(c, app, "google", ["studio"], form="account", label=label).json()["signIn"]["id"]
        finish(c, mac, claim(c, mac, "credential.sign_in"),
               {"url": "https://accounts.google.com/o/oauth2/v2/auth", "item": f"google.{label}", "state": state})
        return sid

    # Google says no: the page has its words, and the sign-in ends with them; no code goes to the node
    sid = started("work", "a" * 32)
    said = came_back_with(callback(c, state="a" * 32, error="access_denied", error_description="The user denied access"))
    assert said == "The user denied access"
    got = sign_in(c, app, sid)
    assert got["state"] == "STATE_FAILED" and got["error"] == "The user denied access"
    assert c.post("/v1/node/requests/claim", json={"kinds": ["credential.code"], "machine": "studio"},
                  headers=mac).json() is None
    assert "already used" in came_back_with(callback(c, state="a" * 32, code="x"))                # and it's used

    # core restarted: the state is gone from memory, so the sign-in has failed, and its link doesn't finish
    sid = started("home", "b" * 32)
    assert sign_in(c, app, sid)["state"] == "STATE_WAITING"
    monkeypatch.setattr(sign_ins, "_states", {})
    got = sign_in(c, app, sid)
    assert got["state"] == "STATE_FAILED" and "restarted" in got["error"]
    assert "isn't one of ours" in came_back_with(callback(c, state="b" * 32, code="x"))

    # one left alone past its 15 minutes has failed, and its link doesn't finish either
    sid = started("old", "c" * 32)
    conn.execute("UPDATE sign_ins SET created_at = created_at - 1000 WHERE id = ?", (int(sid[4:]),))
    conn.commit()
    assert sign_in(c, app, sid)["state"] == "STATE_FAILED"
    assert "expired" in came_back_with(callback(c, state="c" * 32, code="x"))

    # a state that isn't URL-safe, or too short to be safe, fails the start, and isn't kept
    for label, bad in (("short", "s" * 15), ("spaces", "a b " * 8), ("long", "l" * 129)):
        sid = started(label, bad)
        got = sign_in(c, app, sid)
        assert got["state"] == "STATE_FAILED" and "URL-safe" in got["error"], (label, got)
    assert "s" * 15 not in str(conn.execute("SELECT result FROM requests").fetchall())


def test_only_the_sign_ins_own_person_finishes_it(env, monkeypatch):  # noqa: F811
    # MB-820 (shipwright, thread 32338 [32494]): login CSRF. Whose browser comes back to the callback isn't known, so a
    # link sent to someone else would finish with their account, into James's vault item. The callback finishes
    # nothing; only James's own app does, with the one-time token that browser was given.
    c, mac = env["client"], env["mac"]
    conn, app = setup(env)
    monkeypatch.setattr(oauth, "CALLBACK_WAIT", 0.5)                 # FinishSignIn's wait for the node
    make_token(env["data"], "ana", "member", "human")
    ana = app_token(env["data"], "ana", "ana-iphone")

    def came_back(label: str, state: str) -> tuple[str, str]:
        sid = start(c, app, "google", ["studio"], form="account", label=label).json()["signIn"]["id"]
        finish(c, mac, claim(c, mac, "credential.sign_in"),
               {"url": "https://accounts.google.com/o/oauth2/v2/auth", "item": f"google.{label}", "state": state})
        return sid, finish_token(callback(c, state=state, code="c0de-" + label))

    # James started it; Ana's browser came back with it (he sent her the link, say) and her app tries: refused, and
    # nothing goes to the node. James's sign-in ends, saying who tried, and the token is used up all the same.
    sid, token = came_back("work", "a" * 32)
    r = finish_in_app(c, ana, token)
    assert r.status_code == 403 and "@james started this sign-in" in r.text
    got = sign_in(c, app, sid)
    assert got["state"] == "STATE_FAILED" and "@ana tried to finish this sign-in" in got["error"]
    audit = c.get(f"{BASE}/auditEvents", params={"limit": 200}, headers=app).json()["auditEvents"]
    entry = next(a for a in audit if a["action"] == "sign_in.finish_refused")
    assert (entry["detail"]["whose"], entry["detail"]["tried"], entry["detail"]["label"]) == ("james", "ana", "work")
    assert c.post("/v1/node/requests/claim", json={"kinds": ["credential.code"], "machine": "studio"},
                  headers=mac).json() is None
    assert c.get(f"/v1/node/sign-ins/{sid}/code", params={"machine": "studio"}, headers=mac).status_code == 404
    assert finish_in_app(c, app, token).status_code == 404

    # an agent can't finish one, nor can a made-up token; James's own app does, and the code goes to his node
    sid, token = came_back("home", "b" * 32)
    assert finish_in_app(c, env["scene"], token).status_code in (401, 403)
    assert finish_in_app(c, app, "x" * 32).status_code == 404
    r = finish_in_app(c, app, token)
    assert r.status_code == 200 and r.json()["signIn"]["state"] == "STATE_STORING", r.text
    job = claim(c, mac, "credential.code")
    assert job["params"]["sign_in"] == sid
    assert c.get(f"/v1/node/sign-ins/{sid}/code", params={"machine": "studio"}, headers=mac).json() == {
        "code": "c0de-home"}
    stored = json.dumps([dict(r) for r in conn.execute("SELECT params, message, result FROM requests").fetchall()])
    assert "c0de-" not in stored and token not in stored


def test_a_finish_token_works_once_and_not_after_10_minutes(monkeypatch):
    # MB-820: the callback's token for the app is random (at least 128 bits), single use and short-lived
    from types import SimpleNamespace

    from messageboard.server import finishes

    token = finishes.hold(finishes.ACCOUNT, 7, "c0de", extension="google", label="work", person="james")
    assert re.fullmatch(r"[A-Za-z0-9_-]{32}", token)                    # 24 random bytes, URL-safe
    assert finishes.take(token).code == "c0de" and finishes.take(token) is None
    late = finishes.hold(finishes.MCP, "s" * 20, "c0de", extension="sheep", label=None, person="james")
    now = time.time()
    monkeypatch.setattr(finishes, "time", SimpleNamespace(time=lambda: now + finishes.FINISH_SECONDS + 1))
    assert finishes.take(late) is None
    assert finishes.take("") is None and finishes.take("x" * 32) is None


def check_go_link(c, who, h: str):
    return c.post(f"{BASE}/signIns:check", json={"hash": h}, headers=who)          # CheckSignIn


def test_the_app_opens_only_its_own_waiting_go_links(env):  # noqa: F811
    # MB-832 (shipwright, thread 32338 [32640]): someone else's go link would show you a real consent page for their
    # sign-in, so the app asks core first. One 404 for anything but your own waiting sign-in, never saying whose.
    c, mac = env["client"], env["mac"]
    conn, app = setup(env)
    make_token(env["data"], "ana", "member", "human")
    ana = app_token(env["data"], "ana", "ana-iphone")
    state = "g" * 32
    h = hashlib.sha256(state.encode()).hexdigest()
    start(c, app, "google", ["studio"], form="account", label="work")
    finish(c, mac, claim(c, mac, "credential.sign_in"),
           {"url": "https://board.example/oauth/go/" + h, "item": "google.work", "state": state,
            "provider_url": "https://accounts.google.com/o/oauth2/v2/auth?state=" + state})
    mine = check_go_link(c, app, h)
    assert (mine.status_code, mine.json()) == (200, {})
    theirs, unknown = check_go_link(c, ana, h), check_go_link(c, app, "0" * 64)
    assert theirs.status_code == unknown.status_code == 404 and theirs.json() == unknown.json()
    assert "james" not in theirs.text and "google" not in theirs.text
    assert check_go_link(c, env["scene"], h).status_code in (401, 403)     # an agent isn't an app's person
    assert check_go_link(c, app, "G" * 64).status_code == 422               # a hash is 64 lowercase hex
    # once it has come back it isn't waiting any more, for James either
    finish_token(callback(c, state=state, code="c0de"))
    assert check_go_link(c, app, h).status_code == 404


def open_in_browser(c, who, h: str):
    return c.post(f"{BASE}/signIns:open", json={"hash": h}, headers=who)          # OpenSignIn


def go(c, url: str):
    u = urlparse(url)
    return c.get(f"{u.path}?{u.query}", follow_redirects=False)


def test_a_sign_in_opened_in_your_own_browser_finishes_there(env, monkeypatch, caplog):  # noqa: F811
    # MB-1051 (boardsmith's design, thread 87076 [87091]): the Mac opens a sign-in in the person's own browser. Core
    # gives only them a one-time key for its go link, go gives that browser a fresh cookie, and the callback, seeing
    # it, finishes the sign-in itself and says so on a page. Nothing from outside the app can do it.
    caplog.set_level(logging.DEBUG)
    c, mac = env["client"], env["mac"]
    _, app = setup(env)
    monkeypatch.setattr(oauth, "CALLBACK_WAIT", 10)
    make_token(env["data"], "ana", "member", "human")
    ana = app_token(env["data"], "ana", "ana-iphone")

    def started(label: str, state: str, back: str | None = "https://board.example/oauth/callback") -> str:
        sid = start(c, app, "google", ["studio"], form="account", label=label).json()["signIn"]["id"]
        finish(c, mac, claim(c, mac, "credential.sign_in"),
               {"url": "https://board.example/oauth/go/x", "item": f"google.{label}", "state": state,
                "provider_url": "https://accounts.google.com/o/oauth2/v2/auth?state=" + state +
                (f"&redirect_uri={back}" if back else "")})
        return sid

    state = "g" * 32
    h = hashlib.sha256(state.encode()).hexdigest()
    sid = started("work", state)
    # a key only for the sign-in's own person, with CheckSignIn's one 404 for anyone else
    theirs, unknown = open_in_browser(c, ana, h), open_in_browser(c, app, "0" * 64)
    assert theirs.status_code == unknown.status_code == 404 and theirs.json() == unknown.json()
    assert open_in_browser(c, env["scene"], h).status_code in (401, 403)
    url = open_in_browser(c, app, h).json()["url"]
    # on the address the callback comes to (the provider page's redirect_uri), where go's cookie must be set
    assert re.fullmatch(rf"https://board\.example/oauth/go/{h}\?k=[A-Za-z0-9_-]{{32}}", url), url
    key = url.rsplit("=", 1)[1]

    # a made-up key is refused, and sets none
    bad = c.get(f"/oauth/go/{h}?k=" + "x" * 32, follow_redirects=False)
    assert bad.status_code == 200 and "used or has expired" in bad.text and "set-cookie" not in bad.headers
    # the key: a fresh random cookie for this sign-in, then on to the provider; the key is used up
    to = go(c, url)
    assert to.status_code == 302 and to.headers["location"].startswith("https://accounts.google.com/")
    set_cookie = to.headers["set-cookie"]
    cookie = set_cookie.split(";", 1)[0]
    name, value = cookie.split("=", 1)
    assert name == "pm_sign_in_" + h[:16] and re.fullmatch(r"[A-Za-z0-9_-]{32}", value)
    assert value not in (key, state, h) and h[:32] not in value
    flags = set_cookie.lower()
    assert "httponly" in flags and "secure" in flags and "samesite=lax" in flags and "path=/oauth" in flags
    again = go(c, url)
    assert again.status_code == 200 and "used or has expired" in again.text
    # once a key is used the provider's page goes to that browser only: not to someone with the plain go link, who
    # could sign in as themselves and get James to click the callback (login CSRF)
    assert "used or has expired" in came_back_with(c.get(f"/oauth/go/{h}", follow_redirects=False))

    # the provider sends that browser back: core finishes it as James, the node saves it, and the page says so
    problems = []

    def the_node():
        try:
            deadline = time.time() + 10
            while (job := c.post("/v1/node/requests/claim", json={"kinds": ["credential.code"], "machine": "studio"},
                                 headers=mac).json()) is None:
                assert time.time() < deadline, "no credential.code job"
                time.sleep(0.1)
            assert job["params"]["sign_in"] == sid
            assert c.get(f"/v1/node/sign-ins/{sid}/code", params={"machine": "studio"},
                         headers=mac).json() == {"code": "c0de-work"}
            finish(c, mac, job, {"item": "google.work", "version": 1}, message="google.work is in the vault")
        except Exception as e:      # noqa: BLE001 (said below, in the test's thread)
            problems.append(e)

    t = threading.Thread(target=the_node, daemon=True)
    t.start()
    page = c.get("/oauth/callback", params={"state": state, "code": "c0de-work"}, headers={"Cookie": cookie},
                 follow_redirects=False)
    t.join(15)
    assert not problems, problems
    assert page.status_code == 200 and page.headers["content-type"].startswith("text/html"), page.text
    assert "Pointman is signed in to" in page.text and "(work)" in page.text and "on studio" in page.text
    assert "You can close this tab" in page.text and "<script" not in page.text
    assert name in page.headers["set-cookie"] and "max-age=0" in page.headers["set-cookie"].lower()   # cleared
    assert sign_in(c, app, sid)["state"] in ("STATE_DONE", "STATE_STORING")
    # its cookie works once: back again, it's refused
    assert "didn't start in this browser" in c.get("/oauth/callback", params={"state": state, "code": "x"},
                                                   headers={"Cookie": cookie}).text

    # the right cookie's name with a made-up value: refused, and nothing goes to the node
    state2 = "m" * 32
    h2 = hashlib.sha256(state2.encode()).hexdigest()
    sid2 = started("home", state2)
    assert go(c, open_in_browser(c, app, h2).json()["url"]).status_code == 302
    forged = c.get("/oauth/callback", params={"state": state2, "code": "c0de-home"},
                   headers={"Cookie": f"pm_sign_in_{h2[:16]}={'f' * 32}"}, follow_redirects=False)
    assert forged.status_code == 200 and "didn't start in this browser" in forged.text
    assert "Nothing was saved" in forged.text
    assert c.post("/v1/node/requests/claim", json={"kinds": ["credential.code"], "machine": "studio"},
                  headers=mac).json() is None
    assert sign_in(c, app, sid2)["state"] == "STATE_WAITING"
    # without a cookie the callback is as it was: back to the app's sign-in window with a finish token
    token = finish_token(callback(c, state=state2, code="c0de-home"))

    # go without a key is as it was (the app's own window, no cookie), but then a key is refused: one browser only
    state3 = "p" * 32
    h3 = hashlib.sha256(state3.encode()).hexdigest()
    started("play", state3, back=None)
    plain = c.get(f"/oauth/go/{h3}", follow_redirects=False)
    assert plain.status_code == 302 and "set-cookie" not in plain.headers
    assert c.get(f"/oauth/go/{h3}", follow_redirects=False).status_code == 302           # again, as before
    late = open_in_browser(c, app, h3).json()["url"]
    assert late.startswith(f"http://testserver/oauth/go/{h3}?k="), late     # no redirect_uri: this core's address
    late = go(c, late)
    assert late.status_code == 200 and "used or has expired" in late.text and "set-cookie" not in late.headers

    # neither the key, the cookie, the code nor the state is in the database or a log line
    stored = everything_stored(env["data"])
    logged = "\n".join(r.getMessage() for r in caplog.records if not r.name.startswith(("httpx", "httpcore")))
    for secret in (key, value, "c0de-work", "c0de-home", state, state2, token):
        assert secret not in stored and secret not in logged, secret


def test_a_go_key_is_single_use_and_bound_to_its_sign_in(monkeypatch):
    from types import SimpleNamespace

    from messageboard.server import finishes

    h, other = "a" * 64, "b" * 64
    key = finishes.open_key(h)
    assert finishes.use_key(other, key) is None and finishes.use_key(h, key) is None     # used up by a wrong try
    key = finishes.open_key(h)
    cookie = finishes.use_key(h, key)
    assert cookie and finishes.use_key(h, key) is None
    assert not finishes.is_browser(other, cookie) and finishes.is_browser(h, cookie)
    assert not finishes.is_browser(h, cookie)                                            # once
    assert finishes.use_key(h, finishes.open_key(h)) is None                             # one browser per sign-in
    assert not finishes.may_go(h, keyed=False)                                           # a plain go after a key's
    assert finishes.may_go(other, keyed=False) and finishes.may_go(other, keyed=False)   # plain gos as before
    assert finishes.use_key(other, finishes.open_key(other)) is None                     # but no key after one
    h4 = "c" * 64
    late = finishes.use_key(h4, finishes.open_key(h4))
    now = time.time()
    monkeypatch.setattr(finishes, "time", SimpleNamespace(time=lambda: now + finishes.OPEN_SECONDS + 1))
    assert not finishes.is_browser(h4, late)
    assert finishes.may_go(h4, keyed=False)                                              # forgotten once it's over
