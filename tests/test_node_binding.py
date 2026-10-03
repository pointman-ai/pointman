"""Node tokens (security review, thread 1809 [1882]): only a node's own token reaches node routes,
however high an app's role (M3), and each node token speaks for one machine (M2, node_binding.py)."""

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db
from messageboard.server.app import create_app
from tests.test_server import make_token

HELLO = {"t": "hello", "protocol": 1, "node": "studio-rs", "machine": "studio", "version": "0.1.0", "kinds": []}


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        yield {"c": c, "data": tmp_path, "mac": make_token(tmp_path, "mac", "agent"),
               "james": make_token(tmp_path, "james", "admin")}


def test_an_admins_app_has_no_node_powers(core):
    c, james = core["c"], core["james"]
    for method, path, body in (("post", "/api/requests/claim", {"kinds": ["publish"], "machine": "studio"}),
                               ("post", "/api/agent/resident", {"machine": "studio", "sessions": []}),
                               ("put", "/api/wake/agents", {"handles": [], "machine": "studio"}),
                               ("post", "/api/agent/heartbeat", {"info": {}})):
        r = getattr(c, method)(path, json=body, headers=james)
        assert r.status_code == 403 and "node" in r.json()["detail"], path


def audit_actions(data):
    conn = db.connect(data / "board.db")
    return [r[0] for r in conn.execute("SELECT action FROM audit ORDER BY id")]


def test_a_node_speaks_for_one_machine(core, monkeypatch):
    c, mac = core["c"], core["mac"]
    # the first machine it speaks for binds it
    assert c.post("/api/requests/claim", json={"kinds": ["publish"], "machine": "studio"}, headers=mac).status_code == 200
    # another: audited (once), and allowed until enforcing
    for _ in range(2):
        r = c.post("/api/agent/resident", json={"machine": "laptop", "sessions": []}, headers=mac)
        assert r.status_code == 200
    assert audit_actions(core["data"]).count("node.machine_mismatch") == 1
    monkeypatch.setenv("MB_NODE_BINDING", "enforce")
    r = c.post("/api/agent/resident", json={"machine": "laptop", "sessions": []}, headers=mac)
    assert r.status_code == 403 and "studio" in r.json()["detail"]
    assert c.put("/api/wake/agents", json={"handles": [], "machine": "studio"}, headers=mac).status_code == 200
    # on the stream too: a hello naming another machine is refused
    with c.websocket_connect("/v1/stream", headers=mac) as ws:
        ws.send_json({**HELLO, "machine": "laptop"})
        err = ws.receive_json()
        assert err["t"] == "error" and "studio" in err["error"]
    with c.websocket_connect("/v1/stream", headers=mac) as ws:
        ws.send_json(HELLO)
        assert ws.receive_json()["t"] == "welcome"


def test_bindings_are_seeded_from_the_keys_machines_sent(core):
    from messageboard.server import node_binding

    conn = db.connect(core["data"] / "board.db")
    mac = conn.execute("SELECT id FROM tokens WHERE name = 'mac'").fetchone()[0]
    conn.execute("DELETE FROM node_machines")
    conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at) VALUES ('studio', 'k', 'mac', 0)")
    node_binding.migrate(core["data"] / "board.db")
    assert node_binding.machine_of(conn, mac) == "studio"
