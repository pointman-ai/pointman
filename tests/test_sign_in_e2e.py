"""MB-216 end to end: the node's own code (agent/sign_in.py, through the node's real client) against core's real
routes, as the app drives them. The value the extension gives back reaches the vault sealed to the machine's
key, bound to the version core made, and opens to the same value; neither it nor the code is in any job."""

import json

from messageboard.agent import sign_in, vault
from messageboard.agent.client import Client
from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_sign_in import TOKEN, Host
from tests.test_v1 import app_token

BASE = "/v1/workspaces/ws_1"


def test_the_node_and_core_sign_an_account_in_together(env, tmp_path):  # noqa: F811
    c, mac = env["client"], env["mac"]
    key = vault.load_key(tmp_path / "machine.key")
    conn = db.connect(env["data"] / "board.db")
    conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                 "VALUES ('studio', ?, 'mac', 0, ?)", (vault.public_key(key), vault.public_key(key)))
    app = app_token(env["data"], "james", "iphone")

    node_client = Client("http://test", "x")
    node_client.http = c
    c.headers.update({"Authorization": mac["Authorization"]})
    finished = []
    host = Host()
    ext = type("Ext", (), {"hosts": {"rota": host}, "refresh_credentials": lambda self: True})()
    node = sign_in.SignIns(ext, node_client, "studio", lambda req, status, message, result=None: (
        finished.append((status, message, result)),
        c.patch(f"/v1/node/requests/{req['id']}", json={"status": status, "message": message, "result": result})))

    def take(kind):
        req = c.post("/v1/node/requests/claim", json={"kinds": [kind], "machine": "studio"}).json()
        assert req and req["kind"] == kind, req
        node.handle(req)

    # the app starts it; the node's job gives the link back to the app
    s = c.post(f"{BASE}/extensions/rota/sign-in", json={"machine": "studio", "form": "account", "label": "Work"},
               headers=app).json()
    take("credential.sign_in")
    got = c.get(f"{BASE}/sign-ins/{s['id']}", headers=app).json()
    assert (got["state"], got["url"], got["item"]) == ("code", "https://claude.com/cai/oauth/authorize?x", "rota.work")

    # the person pastes the code; the node takes it once, gets the value, seals it and stores it as James's
    assert c.post(f"{BASE}/sign-ins/{s['id']}/code", json={"code": "c0de-c0de"}, headers=app).json()["state"] == "storing"
    take("credential.code")
    assert finished[-1][0] == "done", finished[-1]
    assert host.asked[-1] == ("credentials.code", {"form": "account", "session": s["id"], "code": "c0de-c0de"})
    got = c.get(f"{BASE}/sign-ins/{s['id']}", headers=app).json()
    assert (got["state"], got["item"], got["version"]) == ("done", "rota.work", 1)

    # what core keeps opens with the machine's key, to the value, bound to that version's number
    row = conn.execute("""SELECT x.sealed, s.id FROM secret_seals x JOIN secrets s ON s.id = x.secret_id
                          WHERE s.item = 'rota.work' AND x.machine = 'studio'""").fetchone()
    assert vault.unseal(row["sealed"], key, row["id"]).decode() == TOKEN
    # and nowhere else: not in a job, its result or message
    jobs = json.dumps([dict(r) for r in conn.execute("SELECT params, message, result FROM requests").fetchall()])
    assert "c0de-c0de" not in jobs and "sk-ant-oat01" not in jobs
