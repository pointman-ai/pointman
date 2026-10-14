"""Signing in through api.pointman.ai (server/grants.py, thread 9927 [10443]): a grant it signs, traded at
`POST /v1/auth/grant` for a device's token. Its keys come from a stand-in on this machine, so nothing leaves it."""

import json
import secrets
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from types import SimpleNamespace

import jwt
import jwt.jwks_client
import pytest
from cryptography.hazmat.primitives.asymmetric import ec, rsa
from fastapi.testclient import TestClient

from messageboard.server import db, grants
from messageboard.server.app import create_app
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

CORE = "http://testserver"          # base_url as TestClient's requests build it
CONSOLE = "https://console.pointman.ai"


class Issuer:
    """api.pointman.ai's keys at <url>/.well-known/jwks.json, and how often they were asked for."""

    def __init__(self):
        self.keys: dict[str, ec.EllipticCurvePrivateKey] = {}
        self.fetches = 0
        issuer = self

        class Keys(BaseHTTPRequestHandler):
            def do_GET(self):
                if self.path != "/.well-known/jwks.json":
                    self.send_error(404)
                    return
                issuer.fetches += 1
                body = json.dumps({"keys": [{**jwt.algorithms.ECAlgorithm.to_jwk(k.public_key(), as_dict=True),
                                             "kid": kid, "use": "sig", "alg": "ES256"}
                                            for kid, k in issuer.keys.items()]}).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *_):
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Keys)
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def add_key(self, kid: str) -> None:
        self.keys[kid] = ec.generate_private_key(ec.SECP256R1())

    def grant(self, kid: str = "k1", key=None, alg: str = "ES256", **claims) -> str:
        """A grant as api.pointman.ai signs one: Sam, a member of James's workspace, for this core. A claim
        given as None is left out."""
        now = int(time.time())
        body = {"iss": self.url, "aud": CORE, "sub": "user_01SAM", "email": "sam.rivers@example.com",
                "name": "Sam Rivers", "role": "member", "ws": "james", "jti": secrets.token_hex(12),
                "iat": now, "exp": now + 120, **claims}
        return jwt.encode({k: v for k, v in body.items() if v is not None},
                          key if key is not None else self.keys[kid], algorithm=alg, headers={"kid": kid})


@pytest.fixture
def issuer(monkeypatch):
    monkeypatch.setattr(grants, "_clients", {})
    issuer = Issuer()
    issuer.add_key("k1")
    yield issuer
    issuer.server.shutdown()
    issuer.server.server_close()


@pytest.fixture
def core(tmp_path, monkeypatch, issuer):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_GRANT_ISSUER", issuer.url)
    monkeypatch.setenv("MB_CORS_ORIGINS", f"{CONSOLE}, https://staging.console.pointman.ai")
    app = create_app(tmp_path)
    with TestClient(app) as client:
        james = make_token(tmp_path, "james", "member", "human")     # the workspace's owner; its slug is "james"
        yield {"client": client, "data": tmp_path, "james": james}


def trade(core, grant: str, name: str = "Sam's iPhone", kind: str = "mobile"):
    return core["client"].post("/v1/auth/grant", json={"grant": grant, "device": {"name": name, "kind": kind}})


def error(r) -> str:
    return r.json()["error"]["code"]


def test_a_new_member_signs_in_and_their_device_is_in(core, issuer):
    r = trade(core, issuer.grant())
    assert r.status_code == 200, r.text
    out = r.json()
    assert out["member"]["handle"] == "sam-rivers" and out["member"]["id"].startswith("mem_")
    assert out["workspace"] == "ws_1" and out["token"].startswith("mb_")
    sam = {"Authorization": f"Bearer {out['token']}"}
    me = core["client"].get("/v1/me", headers=sam).json()
    assert me["handle"] == "sam-rivers" and me["name"] == "Sam Rivers" and me["kind"] == "human"
    assert me["id"] == out["member"]["id"]
    assert me["workspaces"] == [{"id": "ws_1", "slug": "james", "name": "James's board", "role": "member"}]
    # already a device's (no Let in), named after it, and audited
    assert me["app"]["name"] == "Sam's iPhone" and me["app"]["device"] is True
    audit = core["client"].get("/v1/workspaces/ws_1/audit", headers=core["james"]).json()["items"]
    granted = [a for a in audit if a["action"] == "auth.grant"]
    assert len(granted) == 1 and granted[0]["target"] == me["app"]["id"]
    # their WorkOS user is who they are here from now on
    conn = db.connect(core["data"] / "board.db")
    row = conn.execute("SELECT * FROM identities WHERE tool = 'workos'").fetchone()
    assert (row["remote_id"], row["name"]) == ("user_01sam", "sam.rivers@example.com")
    # someone else with the same name gets digits; one with no name, their email's local part
    other = trade(core, issuer.grant(sub="user_02SAM", email="sam@elsewhere.example")).json()
    assert other["member"]["handle"] == "sam-rivers2"
    no_name = trade(core, issuer.grant(sub="user_03", name=None, email="Dana.Q+work@example.com")).json()
    assert no_name["member"]["handle"] == "dana-q-work"
    accented = trade(core, issuer.grant(sub="user_04", name="José Núñez")).json()
    assert accented["member"]["handle"] == "jose-nunez"


def test_a_returning_member_takes_the_grants_role(core, issuer):
    first = trade(core, issuer.grant()).json()
    again = trade(core, issuer.grant(role="admin"), name="Sam's Mac", kind="desktop")
    assert again.status_code == 200, again.text
    assert again.json()["member"] == first["member"]        # the same member, not a new one
    mac = {"Authorization": f"Bearer {again.json()['token']}"}
    assert core["client"].get("/v1/me", headers=mac).json()["workspaces"][0]["role"] == "admin"
    assert trade(core, issuer.grant(role="member")).status_code == 200
    assert core["client"].get("/v1/me", headers=mac).json()["workspaces"][0]["role"] == "member"
    # both devices are Sam's own apps; James is still the owner
    apps = {a["name"] for a in core["client"].get("/v1/apps", headers=mac).json()}
    assert {"Sam's iPhone", "Sam's Mac"} <= apps
    assert core["client"].get("/v1/me", headers=core["james"]).json()["workspaces"][0]["role"] == "owner"


def test_expired_and_used_grants(core, issuer):
    now = int(time.time())
    late = trade(core, issuer.grant(iat=now - 200, exp=now - 80))
    assert late.status_code == 401 and error(late) == "grant_expired"
    # inside the 30 s leeway it's still good
    assert trade(core, issuer.grant(iat=now - 130, exp=now - 10)).status_code == 200
    grant = issuer.grant()
    assert trade(core, grant).status_code == 200
    used = trade(core, grant)
    assert used.status_code == 401 and error(used) == "grant_expired"
    conn = db.connect(core["data"] / "board.db")
    kept = conn.execute("SELECT expires_at FROM grant_jtis WHERE jti = ?", (jwt.decode(grant, options={
        "verify_signature": False})["jti"],)).fetchone()
    assert kept["expires_at"] == jwt.decode(grant, options={"verify_signature": False})["exp"] + grants.LEEWAY


@pytest.mark.parametrize("why, make", [
    ("another core's", lambda i: i.grant(aud="https://someone.pointman.network")),
    ("an audience list", lambda i: i.grant(aud=[CORE])),
    ("another issuer's", lambda i: i.grant(iss="https://api.evil.example")),
    ("an unknown key", lambda i: i.grant(kid="k9", key=ec.generate_private_key(ec.SECP256R1()))),
    ("signed by another key", lambda i: i.grant(key=ec.generate_private_key(ec.SECP256R1()))),
    ("HS256", lambda i: i.grant(key="a-shared-secret-of-thirty-two-bytes!", alg="HS256")),
    ("RS256", lambda i: i.grant(key=rsa.generate_private_key(public_exponent=65537, key_size=2048), alg="RS256")),
    ("ES384", lambda i: i.grant(key=ec.generate_private_key(ec.SECP384R1()), alg="ES384")),
    ("alg none", lambda i: jwt.encode({"sub": "x"}, None, algorithm="none", headers={"kid": "k1"})),
    ("good for too long", lambda i: i.grant(exp=int(time.time()) + 600)),
    ("no jti", lambda i: i.grant(jti=None)),
    ("a guest", lambda i: i.grant(role="guest")),
    ("no workspace named", lambda i: i.grant(ws=None)),
    ("not a JWT", lambda i: "not-a-grant"),
])
def test_bad_grants_are_refused(core, issuer, why, make):
    r = trade(core, make(issuer))
    assert r.status_code == 401 and error(r) == "invalid_grant", (why, r.text)
    conn = db.connect(core["data"] / "board.db")
    assert conn.execute("SELECT COUNT(*) FROM members WHERE kind = 'human'").fetchone()[0] == 1   # James alone


def test_a_workspace_this_core_doesnt_have(core, issuer):
    r = trade(core, issuer.grant(ws="someone-else"))
    assert r.status_code == 404 and error(r) == "not_found"


def test_keys_are_fetched_again_for_a_new_kid_at_most_once_a_minute(core, issuer, monkeypatch):
    ahead = [0.0]                                    # PyJWKClient's clock, moved on by hand
    monkeypatch.setattr(jwt.jwks_client, "time", SimpleNamespace(monotonic=lambda: time.monotonic() + ahead[0]))
    assert trade(core, issuer.grant()).status_code == 200
    assert issuer.fetches == 1
    issuer.add_key("k2")                             # api.pointman.ai starts signing with a new key
    assert trade(core, issuer.grant(kid="k1")).status_code == 200
    soon = trade(core, issuer.grant(kid="k2"))       # too soon to ask again
    assert error(soon) == "invalid_grant" and issuer.fetches == 1
    ahead[0] = grants.REFETCH + 1
    assert trade(core, issuer.grant(kid="k2")).status_code == 200
    assert issuer.fetches == 2
    for _ in range(3):                               # unknown kids don't make it ask again and again
        assert error(trade(core, issuer.grant(kid="k3", key=ec.generate_private_key(ec.SECP256R1())))) == "invalid_grant"
    assert issuer.fetches == 2


def test_the_keys_out_of_reach(core, issuer):
    issuer.server.shutdown()
    issuer.server.server_close()
    r = trade(core, issuer.grant())
    assert r.status_code == 503 and error(r) == "upstream"


def test_off_unless_the_issuer_is_set(core, issuer, monkeypatch):
    monkeypatch.delenv("MB_GRANT_ISSUER")
    r = trade(core, issuer.grant())
    assert r.status_code == 404 and error(r) == "not_found"
    assert issuer.fetches == 0


def test_the_route_is_in_the_spec(core):
    spec = core["client"].get("/v1/openapi.json").json()
    op = spec["paths"]["/auth/grant"]["post"]
    assert op["operationId"] == "redeemGrant" and "security" not in op
    assert {"Grant", "GrantDevice", "Granted", "GrantedMember"} <= set(spec["components"]["schemas"])


def test_cors_lets_the_console_call_v1(core):
    c = core["client"]
    pre = c.options("/v1/auth/grant", headers={"Origin": CONSOLE, "Access-Control-Request-Method": "POST",
                                                "Access-Control-Request-Headers": "content-type, authorization"})
    assert pre.status_code == 200
    assert pre.headers["access-control-allow-origin"] == CONSOLE
    assert "access-control-allow-credentials" not in pre.headers
    assert {h.strip().lower() for h in pre.headers["access-control-allow-headers"].split(",")} >= {
        "authorization", "content-type"}
    # the response itself carries it too
    me = c.get("/v1/me", headers={**core["james"], "Origin": CONSOLE})
    assert me.status_code == 200 and me.headers["access-control-allow-origin"] == CONSOLE
    # other pages, and other headers, are refused
    other = c.options("/v1/me", headers={"Origin": "https://evil.example", "Access-Control-Request-Method": "GET"})
    assert other.status_code == 400 and "access-control-allow-origin" not in other.headers
    cookie = c.options("/v1/me", headers={"Origin": CONSOLE, "Access-Control-Request-Method": "GET",
                                          "Access-Control-Request-Headers": "x-csrf-token"})
    assert cookie.status_code == 400
    assert "access-control-allow-origin" not in c.get("/v1/me", headers={**core["james"],
                                                                         "Origin": "https://evil.example"}).headers


def test_no_cors_by_default(env):  # noqa: F811
    c = env["client"]
    pre = c.options("/v1/me", headers={"Origin": CONSOLE, "Access-Control-Request-Method": "GET"})
    assert "access-control-allow-origin" not in pre.headers
    assert "access-control-allow-origin" not in c.get("/v1/me", headers={**env["james"], "Origin": CONSOLE}).headers
