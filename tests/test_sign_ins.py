"""An extension's account signed in from the apps (MB-216; shape in thread 2255 [3156], [3158]): the app
starts it, the machine's node gives the link, the person pastes the code, which core gives the node
once, and the node stores exactly the item its start named, as the person, sealed. Nobody else can
read the sign-in, take the code or store through it."""

from messageboard.server import db, names
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_v1 import app_token

BASE = "/v1/workspaces/ws_1"


def setup(env):
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                 "VALUES ('studio', 'age1studio', 'mac', 0, 'age1studio')")
    names.machine_number(conn, "studio")        # as core has heard of it (TYPES-19), so a sign-in can name it
    return conn, app_token(env["data"], "james", "iphone")


def claim(c, mac, kind):
    got = c.post("/v1/node/requests/claim", json={"kinds": [kind], "machine": "studio"}, headers=mac).json()
    assert got and got["kind"] == kind, got
    return got


def finish(c, mac, req, result=None, status="done", message="ok"):
    r = c.patch(f"/v1/node/requests/{req['id']}", json={"status": status, "message": message, "result": result},
                headers=mac)
    assert r.status_code == 200, r.text


def start(c, who, ext: str, nodes=(), **more):
    """A sign-in to `ext` on the machines `nodes` (CreateSignIn); `more`: its form and label."""
    return c.post(f"{BASE}/signIns", json={"extension": {"id": ext}, "nodes": [{"name": m} for m in nodes], **more},
                  headers=who)


def sign_in(c, who, sid: str) -> dict:
    r = c.get(f"{BASE}/signIns/{sid}", headers=who)            # GetSignIn
    assert r.status_code == 200, r.text
    return r.json()["signIn"]


def answer(c, who, sid: str, code: str):
    return c.post(f"{BASE}/signIns/{sid}:answer", json={"code": code}, headers=who)    # AnswerSignIn


def test_signed_in_from_the_app_stored_by_the_node(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    conn, app = setup(env)
    r = start(c, app, "rota", ["studio"], form="claude", label="Work")
    assert r.status_code == 201, r.text
    s = r.json()["signIn"]
    sid = s["id"]
    assert sid.startswith("sgn_") and s["state"] == "STATE_STARTING"
    assert start(c, env["scene"], "rota", ["studio"], form="claude").status_code == 403   # a person's, never an agent's
    # the node starts it: its job says which sign-in, form and label; its result is the link
    job = claim(c, mac, "credential.sign_in")
    assert job["params"] == {"ext": "rota", "form": "claude", "label": "work", "person": "james", "sign_in": sid}
    assert s["job"] == {"id": f"job_{job['id']}"}
    finish(c, mac, job, {"url": "https://claude.ai/oauth?x=1", "prompt": "Paste the code", "item": "rota.work"})
    got = sign_in(c, app, sid)
    assert (got["state"], got["url"], got["secret"]) == ("STATE_CODE", "https://claude.ai/oauth?x=1",
                                                         {"name": "rota.work"})              # not in the vault yet
    # the code: kept in memory, a job for the node, which takes it once
    assert c.get(f"/v1/node/sign-ins/{sid}/code", params={"machine": "studio"}, headers=mac).status_code == 404
    r = answer(c, app, sid, "abc-123")
    assert r.status_code == 200 and r.json()["signIn"]["state"] == "STATE_STORING", r.text
    assert answer(c, app, sid, "again").status_code == 409
    assert "abc-123" not in str(conn.execute("SELECT * FROM requests").fetchall())          # never stored
    code = claim(c, mac, "credential.code")
    assert code["params"] == {"ext": "rota", "form": "claude", "label": "work", "sign_in": sid}
    assert c.get(f"/v1/node/sign-ins/{sid}/code", params={"machine": "studio"}, headers=james).status_code == 403
    assert c.get(f"/v1/node/sign-ins/{sid}/code", params={"machine": "studio"}, headers=mac).json() == {
        "code": "abc-123"}
    assert c.get(f"/v1/node/sign-ins/{sid}/code", params={"machine": "studio"}, headers=mac).status_code == 404
    # the store: exactly the item the start named, once, sealed to the approved machines
    assert c.post("/v1/node/secrets", json={"sign_in": sid, "name": "OPENAI_API_KEY"},
                  headers=mac).status_code == 403
    made = c.post("/v1/node/secrets", json={"sign_in": sid, "name": "rota.work"}, headers=mac)
    assert made.status_code == 201, made.text
    made = made.json()
    assert made["item"] == "rota.work" and made["seal_to"] == [{"machine": "studio", "key": "age1studio"}]
    assert c.post("/v1/node/secrets", json={"sign_in": sid, "name": "rota.work"}, headers=mac).status_code == 409
    r = c.put(f"/v1/node/secrets/{made['id']}/seals", json={"seals": [{"machine": "studio", "sealed": "SEALED"}]},
              headers=mac)
    assert r.status_code == 200 and r.json() == {"item": "rota.work", "version": 1}
    assert c.put(f"/v1/node/secrets/{made['id']}/seals", json={"seals": [{"machine": "studio", "sealed": "x"}]},
                 headers=mac).status_code == 409
    finish(c, mac, code, {"item": "rota.work", "version": 1})
    got = sign_in(c, app, sid)
    assert (got["state"], got["secret"]["name"], got["version"]) == ("STATE_DONE", "rota.work", 1)
    assert got["secret"]["id"].startswith("secret_")                                # in the vault now: both halves
    # it's James's: on his access list, stored as him, and the audit says it came through the node
    item = c.get(f"{BASE}/secrets/rota.work", headers=james).json()            # GetSecret
    handles = {m["id"]: m["handle"] for m in item["linked"]["members"]}
    assert [handles[m["id"]] for m in item["secret"]["access"]] == ["james"]
    got = c.get(f"{BASE}/auditEvents", params={"limit": 200}, headers=james).json()
    handles = {m["id"]: m["handle"] for m in got["linked"]["members"]}
    entry = next(a for a in got["auditEvents"] if a["action"] == "secret.store" and a["target"] == "rota.work")
    assert handles[entry["by"]["id"]] == "james"
    assert entry["detail"]["via"] == "node studio" and entry["detail"]["sign_in"] == sid


def test_a_failed_start_or_a_stranger_gets_nothing(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    conn, app = setup(env)
    sid = start(c, app, "rota", ["studio"], form="claude", label="x").json()["signIn"]["id"]
    other = app_token(env["data"], "scene", "scene-app")
    assert c.get(f"{BASE}/signIns/{sid}", headers=other).status_code == 404        # only who started it
    assert answer(c, app, sid, "c").status_code == 409                              # no link yet
    assert c.post("/v1/node/secrets", json={"sign_in": sid, "name": "rota.x"}, headers=mac).status_code == 409
    finish(c, mac, claim(c, mac, "credential.sign_in"), status="failed", message="rota isn't running on studio")
    got = sign_in(c, app, sid)
    assert got["state"] == "STATE_FAILED" and "isn't running" in got["error"]
    # one left alone for over 10 minutes has failed
    s2 = start(c, app, "rota", ["studio"], form="claude", label="y").json()["signIn"]["id"]
    conn.execute("UPDATE sign_ins SET created_at = created_at - 700 WHERE id = ?", (int(s2[4:]),))
    assert sign_in(c, app, s2)["state"] == "STATE_FAILED"
    names.machine_number(conn, "laptop")         # known, so it's the one-machine rule that refuses two
    for nodes, more in ((["studio"], {"form": "Claude!"}), (["studio"], {"form": "claude", "label": "a b"}),
                        ((), {"form": "claude"}), (["studio", "laptop"], {"form": "claude"})):   # one machine
        r = start(c, app, "rota", nodes, **more)
        assert r.status_code == 400, (nodes, more, r.text)
