"""MB-216 end to end: an extension's account signed in from the apps, against core's real routes, with
the calls the Rust node makes (node/src/extensions/mod.rs: `credential.sign_in`, `credential.code`). The
value the extension gives back reaches the vault sealed to the machine's key, bound to the version core
made, and opens to the same value; neither it nor the code is in any job."""

import json

from messageboard.server import db
from tests import sealing
from tests.fake_vault_node import Node
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_v1 import app_token

BASE = "/v1/workspaces/ws_1"
URL = "https://claude.com/cai/oauth/authorize?x"
TOKEN = json.dumps({"kind": "env", "vars": {"CLAUDE_CODE_OAUTH_TOKEN": "sk-ant-oat01-" + "s" * 40}})


def test_the_node_and_core_sign_an_account_in_together(env):  # noqa: F811
    c = env["client"]
    conn = db.connect(env["data"] / "board.db")
    node = Node(env["app"], env["mac"])
    conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                 "VALUES ('studio', ?, 'mac', 0, ?)", (node.public, node.public))
    conn.commit()
    app = app_token(env["data"], "james", "iphone")

    def take(kind):
        req = node.ask("POST", "/v1/node/requests/claim", json={"kinds": [kind], "machine": "studio"})
        assert req and req["kind"] == kind, req
        p = req["params"]
        assert (p["ext"], p["form"], p["sign_in"]) == ("rota", "account", s["id"]) and p["label"].lower() == "work"
        return req

    def finish(req, status, message, result=None):
        node.ask("PATCH", f"/v1/node/requests/{req['id']}", json={"status": status, "message": message,
                                                                  "result": result})

    # the app starts it; the node's job gives the extension's link back to the app
    s = c.post(f"{BASE}/extensions/rota/sign-in", json={"nodes": ["studio"], "form": "account", "label": "Work"},
               headers=app).json()
    req = take("credential.sign_in")
    assert req["params"]["person"] == "james"
    finish(req, "done", "Open the link and sign in for rota.work",
           {"url": URL, "prompt": "Paste the code the page shows.", "item": "rota.work"})
    got = c.get(f"{BASE}/sign-ins/{s['id']}", headers=app).json()
    assert (got["state"], got["url"], got["item"]) == ("code", URL, "rota.work")

    # the person pastes the code; the node takes it once, gets the value, seals it and stores it as James's
    assert c.post(f"{BASE}/sign-ins/{s['id']}/code", json={"code": "c0de-c0de"}, headers=app).json()["state"] == "storing"
    req = take("credential.code")
    code = node.ask("GET", f"/v1/node/sign-ins/{s['id']}/code", params={"machine": "studio"})
    assert code["code"] == "c0de-c0de"
    assert not node.call("GET", f"/v1/node/sign-ins/{s['id']}/code", params={"machine": "studio"}).json().get("code")
    made = node.ask("POST", "/v1/node/secrets", json={"sign_in": s["id"], "name": "rota.work"})
    assert made["item"] == "rota.work" and made["version"] == 1
    assert made["seal_to"] == [{"machine": "studio", "key": node.public}]
    number = int(made["id"].rsplit("_", 1)[-1])
    node.ask("PUT", f"/v1/node/secrets/{made['id']}/seals", json={"seals": [
        {"machine": t["machine"], "sealed": sealing.seal(TOKEN.encode(), t["key"], number)} for t in made["seal_to"]]})
    finish(req, "done", "rota.work is in the vault, version 1", {"item": "rota.work", "version": 1})
    got = c.get(f"{BASE}/sign-ins/{s['id']}", headers=app).json()
    assert (got["state"], got["item"], got["version"]) == ("done", "rota.work", 1)

    # what core keeps opens with the machine's key, to the value, bound to that version's number
    row = conn.execute("""SELECT x.sealed, s.id FROM secret_seals x JOIN secrets s ON s.id = x.secret_id
                          WHERE s.item = 'rota.work' AND x.machine = 'studio'""").fetchone()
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
    conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                 "VALUES ('studio', ?, 'mac', 0, ?)", (node.public, node.public))
    conn.commit()
    app = app_token(env["data"], "james", "iphone")
    gh = json.dumps({"kind": "env", "vars": {"GH_TOKEN": "gho_" + "g" * 36}})

    s = c.post(f"{BASE}/extensions/github/sign-in", json={"nodes": ["studio"], "form": "account", "label": "work"},
               headers=app).json()
    req = node.ask("POST", "/v1/node/requests/claim", json={"kinds": ["credential.sign_in"], "machine": "studio"})
    node.ask("PATCH", f"/v1/node/requests/{req['id']}", json={
        "status": "done", "message": "Open the link and sign in for github.work",
        "result": {"url": "https://github.com/login/device", "prompt": "Enter B6A7-33B7 at github.com/login/device",
                   "code": "B6A7-33B7", "waits": True, "item": "github.work"}})
    got = c.get(f"{BASE}/sign-ins/{s['id']}", headers=app).json()
    assert (got["state"], got["code"], got["waits"], got["item"]) == ("waiting", "B6A7-33B7", True, "github.work")

    # nothing to paste: sending one is refused, and the node already has its wait job
    sent = c.post(f"{BASE}/sign-ins/{s['id']}/code", json={"code": "B6A7-33B7"}, headers=app)
    assert sent.status_code == 409 and "finishes by itself" in sent.text
    req = node.ask("POST", "/v1/node/requests/claim", json={"kinds": ["credential.wait"], "machine": "studio"})
    assert req["kind"] == "credential.wait" and req["params"]["sign_in"] == s["id"]
    assert c.get(f"{BASE}/sign-ins/{s['id']}", headers=app).json()["state"] == "waiting"

    # the page said yes: the node stores the value as it does for a pasted code, past the 5-minute code window
    conn.execute("UPDATE sign_ins SET code_at = code_at - 400 WHERE id = ?", (int(s["id"].rsplit("_", 1)[-1]),))
    conn.commit()
    made = node.ask("POST", "/v1/node/secrets", json={"sign_in": s["id"], "name": "github.work"})
    number = int(made["id"].rsplit("_", 1)[-1])
    node.ask("PUT", f"/v1/node/secrets/{made['id']}/seals", json={"seals": [
        {"machine": t["machine"], "sealed": sealing.seal(gh.encode(), t["key"], number)} for t in made["seal_to"]]})
    node.ask("PATCH", f"/v1/node/requests/{req['id']}", json={
        "status": "done", "message": "github.work is in the vault, version 1",
        "result": {"item": "github.work", "version": 1}})
    got = c.get(f"{BASE}/sign-ins/{s['id']}", headers=app).json()
    assert (got["state"], got["item"], got["version"]) == ("done", "github.work", 1)
    jobs = json.dumps([dict(r) for r in conn.execute("SELECT params, message, result FROM requests").fetchall()])
    assert "gho_" not in jobs
