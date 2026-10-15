"""An extension's account signed in from the apps (MB-216; shape in thread 2255 [3156], [3158]): the app
starts it, the machine's node gives the link, the person pastes the code, which core gives the node
once, and the node stores exactly the item its start named, as the person, sealed. Nobody else can
read the sign-in, take the code or store through it."""

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_v1 import app_token

BASE = "/v1/workspaces/ws_1"


def setup(env):
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                 "VALUES ('studio', 'age1studio', 'mac', 0, 'age1studio')")
    return conn, app_token(env["data"], "james", "iphone")


def claim(c, mac, kind):
    got = c.post("/v1/node/requests/claim", json={"kinds": [kind], "machine": "studio"}, headers=mac).json()
    assert got and got["kind"] == kind, got
    return got


def finish(c, mac, req, result=None, status="done", message="ok"):
    r = c.patch(f"/v1/node/requests/{req['id']}", json={"status": status, "message": message, "result": result},
                headers=mac)
    assert r.status_code == 200, r.text


def test_signed_in_from_the_app_stored_by_the_node(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    conn, app = setup(env)
    r = c.post(f"{BASE}/extensions/rota/sign-in", json={"nodes": ["studio"], "form": "claude", "label": "Work"},
               headers=app)
    assert r.status_code == 201, r.text
    s = r.json()
    assert s["id"].startswith("sgn_") and s["state"] == "starting"
    assert c.post(f"{BASE}/extensions/rota/sign-in", json={"nodes": ["studio"], "form": "claude"},
                  headers=env["scene"]).status_code == 403              # a person's, never an agent's
    # the node starts it: its job says which sign-in, form and label; its result is the link
    start = claim(c, mac, "credential.sign_in")
    assert start["params"] == {"ext": "rota", "form": "claude", "label": "work", "person": "james", "sign_in": s["id"]}
    assert s["job"] in (start["id"], f"job_{start['id']}")
    finish(c, mac, start, {"url": "https://claude.ai/oauth?x=1", "prompt": "Paste the code", "item": "rota.work"})
    got = c.get(f"{BASE}/sign-ins/{s['id']}", headers=app).json()
    assert (got["state"], got["url"], got["item"]) == ("code", "https://claude.ai/oauth?x=1", "rota.work")
    # the code: kept in memory, a job for the node, which takes it once
    assert c.get(f"/v1/node/sign-ins/{s['id']}/code", params={"machine": "studio"}, headers=mac).status_code == 404
    r = c.post(f"{BASE}/sign-ins/{s['id']}/code", json={"code": "abc-123"}, headers=app)
    assert r.status_code == 200 and r.json()["state"] == "storing"
    assert c.post(f"{BASE}/sign-ins/{s['id']}/code", json={"code": "again"}, headers=app).status_code == 409
    assert "abc-123" not in str(conn.execute("SELECT * FROM requests").fetchall())          # never stored
    code = claim(c, mac, "credential.code")
    assert code["params"] == {"ext": "rota", "form": "claude", "label": "work", "sign_in": s["id"]}
    assert c.get(f"/v1/node/sign-ins/{s['id']}/code", params={"machine": "studio"}, headers=james).status_code == 403
    assert c.get(f"/v1/node/sign-ins/{s['id']}/code", params={"machine": "studio"}, headers=mac).json() == {
        "code": "abc-123"}
    assert c.get(f"/v1/node/sign-ins/{s['id']}/code", params={"machine": "studio"}, headers=mac).status_code == 404
    # the store: exactly the item the start named, once, sealed to the approved machines
    assert c.post("/v1/node/secrets", json={"sign_in": s["id"], "name": "OPENAI_API_KEY"},
                  headers=mac).status_code == 403
    made = c.post("/v1/node/secrets", json={"sign_in": s["id"], "name": "rota.work"}, headers=mac)
    assert made.status_code == 201, made.text
    made = made.json()
    assert made["item"] == "rota.work" and made["seal_to"] == [{"machine": "studio", "key": "age1studio"}]
    assert c.post("/v1/node/secrets", json={"sign_in": s["id"], "name": "rota.work"}, headers=mac).status_code == 409
    r = c.put(f"/v1/node/secrets/{made['id']}/seals", json={"seals": [{"machine": "studio", "sealed": "SEALED"}]},
              headers=mac)
    assert r.status_code == 200 and r.json() == {"item": "rota.work", "version": 1}
    assert c.put(f"/v1/node/secrets/{made['id']}/seals", json={"seals": [{"machine": "studio", "sealed": "x"}]},
                 headers=mac).status_code == 409
    finish(c, mac, code, {"item": "rota.work", "version": 1})
    got = c.get(f"{BASE}/sign-ins/{s['id']}", headers=app).json()
    assert (got["state"], got["item"], got["version"]) == ("done", "rota.work", 1)
    # it's James's: on his access list, stored as him, and the audit says it came through the node
    item = c.get(f"{BASE}/secrets/rota.work", headers=james).json()
    assert item["access"] == ["james"]
    audit = c.get(f"{BASE}/audit", headers=james).json()["items"]
    entry = next(a for a in audit if a["action"] == "secret.store" and a["target"] == "rota.work")
    assert entry["by"] == "james" and entry["detail"]["via"] == "node studio" and entry["detail"]["sign_in"] == s["id"]


def test_a_failed_start_or_a_stranger_gets_nothing(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    conn, app = setup(env)
    s = c.post(f"{BASE}/extensions/rota/sign-in", json={"nodes": ["studio"], "form": "claude", "label": "x"},
               headers=app).json()
    other = app_token(env["data"], "scene", "scene-app")
    assert c.get(f"{BASE}/sign-ins/{s['id']}", headers=other).status_code == 404        # only who started it
    assert c.post(f"{BASE}/sign-ins/{s['id']}/code", json={"code": "c"}, headers=app).status_code == 409  # no link yet
    assert c.post("/v1/node/secrets", json={"sign_in": s["id"], "name": "rota.x"}, headers=mac).status_code == 409
    finish(c, mac, claim(c, mac, "credential.sign_in"), status="failed", message="rota isn't running on studio")
    got = c.get(f"{BASE}/sign-ins/{s['id']}", headers=app).json()
    assert got["state"] == "failed" and "isn't running" in got["error"]
    # one left alone for over 10 minutes has failed
    s2 = c.post(f"{BASE}/extensions/rota/sign-in", json={"nodes": ["studio"], "form": "claude", "label": "y"},
                headers=app).json()
    conn.execute("UPDATE sign_ins SET created_at = created_at - 700 WHERE id = ?", (int(s2["id"][4:]),))
    assert c.get(f"{BASE}/sign-ins/{s2['id']}", headers=app).json()["state"] == "failed"
    for bad in ({"nodes": ["studio"], "form": "Claude!"}, {"nodes": ["studio"], "form": "claude", "label": "a b"},
                {"form": "claude"}, {"nodes": ["studio", "laptop"], "form": "claude"}):     # one machine, not "all"
        assert c.post(f"{BASE}/extensions/rota/sign-in", json=bad, headers=app).status_code == 400
