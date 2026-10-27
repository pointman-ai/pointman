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

    def removal(self, kid: str = "k1", **claims) -> str:
        """A removal as api.pointman.ai signs one (cloud Signer.removal): Sam is out of James's workspace."""
        now = int(time.time())
        body = {"iss": self.url, "aud": CORE, "sub": "user_01SAM", "ws": "james", "act": "remove",
                "jti": secrets.token_hex(12), "iat": now, "exp": now + 60, **claims}
        return jwt.encode({k: v for k, v in body.items() if v is not None}, self.keys[kid], algorithm="ES256",
                          headers={"kid": kid})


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


def me(c, headers) -> dict:
    return c.get("/v1/me", headers=headers).json()["me"]


def audit(c, headers, action: str) -> list[dict]:
    """The workspace's audit events of `action`, newest first, each `by` as its handle."""
    got = c.get("/v1/workspaces/ws_1/auditEvents", headers=headers, params={"limit": 200}).json()
    return [a for a in got.get("auditEvents", []) if a["action"] == action]


def handles(c, headers) -> set[str]:
    return {m["handle"] for m in c.get("/v1/workspaces/ws_1/members", headers=headers,
                                       params={"limit": 200}).json()["members"]}


def test_a_new_member_signs_in_and_their_device_is_in(core, issuer):
    r = trade(core, issuer.grant())
    assert r.status_code == 200, r.text
    out = r.json()
    assert out["member"]["handle"] == "sam-rivers" and out["member"]["id"].startswith("mem_")
    assert out["workspace"] == "ws_1" and out["token"].startswith("mb_")
    sam = {"Authorization": f"Bearer {out['token']}"}
    you = me(core["client"], sam)
    assert you["handle"] == "sam-rivers" and you["name"] == "Sam Rivers" and you["kind"] == "KIND_PERSON"
    assert you["id"] == out["member"]["id"]
    assert you["workspaces"] == [{"id": "ws_1", "slug": "james", "name": "James's board",
                                  "role": "ROLE_MEMBER", "traceDays": 90}]
    # already a device's (no Let in), named after it, and audited
    assert you["app"]["name"] == "Sam's iPhone" and you["app"]["device"] is True
    granted = audit(core["client"], core["james"], "auth.grant")
    assert len(granted) == 1 and granted[0]["target"] == {"app": {"id": you["app"]["id"]}}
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
    assert me(core["client"], mac)["workspaces"][0]["role"] == "ROLE_ADMIN"
    assert trade(core, issuer.grant(role="member")).status_code == 200
    assert me(core["client"], mac)["workspaces"][0]["role"] == "ROLE_MEMBER"
    # both devices are Sam's own apps; James is still the owner
    apps = {a["name"] for a in core["client"].get("/v1/me/apps", headers=mac).json()["apps"]}
    assert {"Sam's iPhone", "Sam's Mac"} <= apps
    assert me(core["client"], core["james"])["workspaces"][0]["role"] == "ROLE_OWNER"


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


def test_the_route_is_served_plain_beside_the_typed_spec(core, issuer):
    """/v1/auth/grant stays a plain route (server/v1/__init__.py's PLAIN), served with no token; the spec at
    /v1/openapi.json is the typed calls only, so it's served, not described there."""
    r = trade(core, issuer.grant())
    assert r.status_code == 200 and r.json()["token"].startswith("mb_"), r.text
    assert core["client"].post("/v1/auth/grant", json={}).status_code in (400, 422)        # its own checks, not a 404
    spec = core["client"].get("/v1/openapi.json").json()
    assert not [p for p in spec["paths"] if "/auth/" in p]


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


# ---------------------------------------------------------------- a hosted workspace's core (thread 9927, cells)


def revoke(core, removal: str):
    return core["client"].post("/v1/auth/revoke", json={"removal": removal})


def test_a_hosted_workspace_is_named_before_anyone_joins(tmp_path, monkeypatch, issuer):
    """MB_WORKSPACE_SLUG: a new core for `acme` is `acme` from its first start, so the grants into it work, and
    the first person to join doesn't rename it after themselves."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_GRANT_ISSUER", issuer.url)
    monkeypatch.setenv("MB_WORKSPACE_SLUG", "acme")
    with TestClient(create_app(tmp_path)) as c:
        r = c.post("/v1/auth/grant", json={"grant": issuer.grant(ws="acme", role="owner"),
                                           "device": {"name": "Sam's Mac", "kind": "desktop"}})
        assert r.status_code == 200, r.text
        sam = {"Authorization": f"Bearer {r.json()['token']}"}
        assert me(c, sam)["workspaces"] == [{"id": "ws_1", "slug": "acme", "name": "acme",
                                             "role": "ROLE_OWNER", "traceDays": 90}]
        # a second person, and a start again: still acme
        assert c.post("/v1/auth/grant", json={"grant": issuer.grant(ws="acme", sub="user_02", name="Ana"),
                                              "device": {"name": "Ana's iPhone", "kind": "mobile"}}).status_code == 200
    with TestClient(create_app(tmp_path)) as c:
        assert me(c, sam)["workspaces"][0]["slug"] == "acme"
    # a board already named keeps its name
    monkeypatch.setenv("MB_WORKSPACE_SLUG", "other")
    with TestClient(create_app(tmp_path)) as c:
        assert me(c, sam)["workspaces"][0]["slug"] == "acme"


def test_without_the_setting_a_new_board_is_still_named_after_its_first_person(tmp_path, monkeypatch, issuer):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_GRANT_ISSUER", issuer.url)
    with TestClient(create_app(tmp_path)):
        conn = db.connect(tmp_path / "board.db")
        assert conn.execute("SELECT slug FROM workspaces").fetchone()["slug"] == "board"
        make_token(tmp_path, "james", "member", "human")
        assert conn.execute("SELECT slug FROM workspaces").fetchone()["slug"] == "james"


def test_a_hosted_workspaces_core_holds_exactly_one_workspace(tmp_path, monkeypatch):
    """shipwright, thread 9793 [10642]: core-wide names, `member add` and joining at start are only harmless while a
    hosted core has one workspace, so its database refuses a second, whatever tries to add it."""
    import psycopg

    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_WORKSPACE_SLUG", "acme")
    with TestClient(create_app(tmp_path)):
        conn = db.connect(tmp_path / "board.db")
        with pytest.raises(psycopg.errors.UniqueViolation, match="workspaces_just_one"):
            conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'bravo', 'Bravo', 0)")
        assert [r["slug"] for r in conn.execute("SELECT slug FROM workspaces")] == ["acme"]


def test_a_core_with_two_workspaces_wont_start_as_a_hosted_one(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    with TestClient(create_app(tmp_path)):           # not hosted: a second workspace can be made (tests do)
        db.connect(tmp_path / "board.db").execute(
            "INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'bravo', 'Bravo', 0)")
    monkeypatch.setenv("MB_WORKSPACE_SLUG", "acme")
    with pytest.raises(RuntimeError, match="exactly one"):
        create_app(tmp_path)


@pytest.mark.parametrize("bad", ["Acme", "acme co", "-acme", "a" * 33, "acme.pointman"])
def test_a_slug_that_isnt_one_stops_core(tmp_path, monkeypatch, bad):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_WORKSPACE_SLUG", bad)
    with pytest.raises(RuntimeError, match="MB_WORKSPACE_SLUG"):
        create_app(tmp_path)


def test_a_removal_shuts_someone_out(core, issuer):
    c = core["client"]
    phone = trade(core, issuer.grant()).json()
    mac = trade(core, issuer.grant(), name="Sam's Mac", kind="desktop").json()
    sam = {"Authorization": f"Bearer {phone['token']}"}
    assert c.get("/v1/me", headers=sam).status_code == 200
    assert "sam-rivers" in handles(c, core["james"])

    r = revoke(core, issuer.removal())
    assert r.status_code == 200, r.text
    assert r.json() == {"removed": True, "member": "sam-rivers", "tokens": 2}
    # both devices stop at once, and they're out of the workspace
    for token in (phone["token"], mac["token"]):
        assert c.get("/v1/me", headers={"Authorization": f"Bearer {token}"}).status_code == 401
    assert "sam-rivers" not in handles(c, core["james"])
    removed = audit(c, core["james"], "auth.remove")
    assert len(removed) == 1 and removed[0]["target"]["member"]["name"] == "sam-rivers"
    # core starting again doesn't put them back (db._migrate_data joins everyone only on a board from before
    # workspaces)
    with TestClient(create_app(core["data"])) as again:
        assert "sam-rivers" not in handles(again, core["james"])
    # James is untouched
    assert me(c, core["james"])["workspaces"][0]["role"] == "ROLE_OWNER"

    # invited back, they're the same member again
    back = trade(core, issuer.grant())
    assert back.status_code == 200 and back.json()["member"] == phone["member"]
    assert "sam-rivers" in handles(c, core["james"])


def test_a_removal_takes_the_machines_they_added_too(core, issuer):
    """A machine a person added from a device (CreateMyMachine) has its node's own token: it goes with them."""
    c = core["client"]
    phone = trade(core, issuer.grant(), name="Sam's Mac", kind="desktop").json()
    r = c.post("/v1/me/machines", headers={"Authorization": f"Bearer {phone['token']}"},
               json={"myMachine": {"machine": {"name": "sams-mbp"}}})
    assert r.status_code == 201, r.text
    node = {"Authorization": f"Bearer {r.json()['token']}"}
    assert c.get("/v1/me", headers=node).status_code == 200
    r = revoke(core, issuer.removal())
    assert r.status_code == 200 and r.json()["tokens"] == 2, r.text
    assert c.get("/v1/me", headers=node).status_code == 401
    assert [a["detail"]["machines"] for a in audit(c, core["james"], "auth.remove")] == [["sams-mbp"]]


def test_a_removal_for_someone_who_never_signed_in(core, issuer):
    r = revoke(core, issuer.removal(sub="user_09NEVER"))
    assert r.status_code == 200 and r.json() == {"removed": False, "member": None, "tokens": 0}


def test_removals_and_grants_never_pass_for_each_other(core, issuer):
    trade(core, issuer.grant())
    # a grant sent as a removal, a removal sent as a grant
    r = revoke(core, issuer.grant())
    assert r.status_code == 401 and error(r) == "invalid_grant"
    r = trade(core, issuer.removal())
    assert r.status_code == 401 and error(r) == "invalid_grant"
    # a removal with a role and the rest still isn't a grant
    r = trade(core, issuer.grant(act="remove"))
    assert r.status_code == 401 and error(r) == "invalid_grant"
    assert revoke(core, issuer.removal(act="delete")).status_code == 401
    conn = db.connect(core["data"] / "board.db")
    assert conn.execute("SELECT COUNT(*) FROM workspace_members wm JOIN members m ON m.id = wm.member_id "
                        "WHERE m.handle = 'sam-rivers'").fetchone()[0] == 1       # still in


@pytest.mark.parametrize("why, make, code", [
    ("another core's", lambda i: i.removal(aud="https://someone.pointman.network"), "invalid_grant"),
    ("another issuer's", lambda i: i.removal(iss="https://api.evil.example"), "invalid_grant"),
    ("signed by another key", lambda i: jwt.encode(
        {"iss": i.url, "aud": CORE, "sub": "user_01SAM", "ws": "james", "act": "remove", "jti": "x",
         "iat": int(time.time()), "exp": int(time.time()) + 60},
        ec.generate_private_key(ec.SECP256R1()), algorithm="ES256", headers={"kid": "k1"}), "invalid_grant"),
    ("no jti", lambda i: i.removal(jti=None), "invalid_grant"),
    ("no workspace named", lambda i: i.removal(ws=None), "invalid_grant"),
    ("good for too long", lambda i: i.removal(exp=int(time.time()) + 600), "invalid_grant"),
    ("expired", lambda i: i.removal(iat=int(time.time()) - 200, exp=int(time.time()) - 100), "grant_expired"),
])
def test_bad_removals_are_refused(core, issuer, why, make, code):
    trade(core, issuer.grant())
    r = revoke(core, make(issuer))
    assert r.status_code == 401 and error(r) == code, (why, r.text)
    conn = db.connect(core["data"] / "board.db")
    assert conn.execute("SELECT COUNT(*) FROM tokens t JOIN members m ON m.id = t.member_id "
                        "WHERE m.handle = 'sam-rivers'").fetchone()[0] == 1


def test_a_removal_works_once_and_for_its_own_workspace(core, issuer):
    trade(core, issuer.grant())
    removal = issuer.removal()
    assert revoke(core, removal).status_code == 200
    used = revoke(core, removal)
    assert used.status_code == 401 and error(used) == "grant_expired"
    other = revoke(core, issuer.removal(ws="someone-else"))
    assert other.status_code == 404 and error(other) == "not_found"


def test_removals_are_off_unless_the_issuer_is_set(core, issuer, monkeypatch):
    monkeypatch.delenv("MB_GRANT_ISSUER")
    r = revoke(core, issuer.removal())
    assert r.status_code == 404 and error(r) == "not_found"


def test_the_revoke_route_isnt_the_apps(core):
    assert "/auth/revoke" not in core["client"].get("/v1/openapi.json").json()["paths"]


# -------------------------------------------------- a new role, at once (thread 9793: a demoted admin stayed admin)

def role_change(issuer, **claims) -> str:
    """A role change as api.pointman.ai signs one (cloud Signer.role_change): Sam is now `role` in James's workspace."""
    return issuer.removal(**{"act": "role", "role": "member", **claims})


def change(core, token: str):
    return core["client"].post("/v1/auth/role", json={"change": token})


def test_a_new_role_reaches_devices_already_in(core, issuer):
    c = core["client"]
    phone = trade(core, issuer.grant(role="admin")).json()
    sam = {"Authorization": f"Bearer {phone['token']}"}
    assert me(c, sam)["workspaces"][0]["role"] == "ROLE_ADMIN"

    r = change(core, role_change(issuer, role="member"))
    assert r.status_code == 200, r.text
    assert r.json() == {"changed": True, "member": "sam-rivers", "role": "member", "was": "admin"}
    # the same device, no new sign-in: a member now
    assert me(c, sam)["workspaces"][0]["role"] == "ROLE_MEMBER"
    assert [a["target"]["member"]["name"] for a in audit(c, core["james"], "auth.role")] == ["sam-rivers"]


def test_a_role_change_for_someone_not_here(core, issuer):
    r = change(core, role_change(issuer, sub="user_09NEVER"))
    assert r.status_code == 200 and r.json() == {"changed": False, "member": None, "role": "member", "was": None}
    # nor for someone removed: it doesn't put them back
    trade(core, issuer.grant())
    assert revoke(core, issuer.removal()).status_code == 200
    r = change(core, role_change(issuer, role="owner"))
    assert r.status_code == 200 and r.json()["changed"] is False


def test_role_changes_removals_and_grants_never_pass_for_each_other(core, issuer):
    trade(core, issuer.grant())
    for wrong in (issuer.grant(), issuer.removal()):
        assert error(change(core, wrong)) == "invalid_grant"
    assert error(revoke(core, role_change(issuer))) == "invalid_grant"
    assert error(trade(core, role_change(issuer))) == "invalid_grant"
    assert error(change(core, role_change(issuer, role="boss"))) == "invalid_grant"


def test_a_role_change_works_once(core, issuer):
    trade(core, issuer.grant())
    token = role_change(issuer, role="admin")
    assert change(core, token).status_code == 200
    assert error(change(core, token)) == "grant_expired"


def test_the_role_route_is_off_unless_the_issuer_is_set_and_isnt_the_apps(core, issuer, monkeypatch):
    assert "/auth/role" not in core["client"].get("/v1/openapi.json").json()["paths"]
    monkeypatch.delenv("MB_GRANT_ISSUER")
    assert change(core, role_change(issuer)).status_code == 404
