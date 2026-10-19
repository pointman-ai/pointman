"""Our iroh relays (relays.py; PFE-33, thread 13661 [14107]): a node's endpoint registers for its machine and an app's
for its device as each asks for the relay list, which comes from core's env; a relay lets through only endpoints
registered in the last week; one machine or device holds at most a few."""

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db, relays
from messageboard.server.app import create_app
from messageboard.server.v1.common import decode
from tests.test_node_sessions import node
from tests.test_panes_per_device import app_token
from tests.test_server import make_token
from tests.test_terminals import device_key

STUDIO = {"t": "hello", "protocol": 1, "node": "studio-rs", "machine": "studio", "version": "0.1.0", "kinds": []}
SG = "https://sg1.relay.pointman.network"
NODE_ID, APP_ID = "5e" * 32, "a7" * 32


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setenv("RELAYS", f"{SG}, http://plain.example ,")
    monkeypatch.delenv("RELAY_QUIC_PORT", raising=False)
    with TestClient(create_app(tmp_path)) as c:
        studio = make_token(tmp_path, "studio", "agent")             # a node's token
        james = make_token(tmp_path, "james", "admin")               # the CLI: an app with no device
        mac = app_token(tmp_path, "james", "Mac")
        r = c.post("/v1/me/devices", headers=mac, json={"name": "James's Mac", "key": device_key()[1], "kind": "desktop"})
        assert r.status_code == 201, r.text
        conn = db.connect(tmp_path / "board.db")
        mac_id = decode("device", r.json()["id"])
        yield {"c": c, "conn": conn, "studio": studio, "james": james, "mac": mac, "mac_id": mac_id}
        conn.close()


def rows(conn) -> list[dict]:
    return [dict(r) for r in conn.execute("SELECT endpoint_id, workspace_id, machine, device_id FROM iroh_endpoints "
                                          "ORDER BY endpoint_id")]


def test_a_node_registers_for_its_machine_and_gets_the_relays(core):
    c, conn, studio = core["c"], core["conn"], core["studio"]
    # a token that hasn't said which machine it's on yet has none to register for
    r = c.post("/v1/node/relays", headers=studio, json={"endpoint_id": NODE_ID})
    assert r.status_code == 409, r.text
    with node(c, studio, STUDIO):
        r = c.post("/v1/node/relays", headers=studio, json={"endpoint_id": NODE_ID})
        assert r.status_code == 200, r.text
        # https only, each with iroh's QUIC address discovery port
        assert r.json() == {"relays": [{"url": SG + "/", "quic_port": 7842}]}
        assert rows(conn) == [{"endpoint_id": NODE_ID, "workspace_id": 1, "machine": "studio", "device_id": None}]
        assert relays.allowed(conn, NODE_ID) and not relays.allowed(conn, APP_ID)
        # not an endpoint ID
        for bad in ("5E" * 32, "5e" * 31, "z" * 64):
            assert c.post("/v1/node/relays", headers=studio, json={"endpoint_id": bad}).status_code in (400, 422)
        # an app's token isn't a node's
        assert c.post("/v1/node/relays", headers=core["mac"], json={"endpoint_id": APP_ID}).status_code == 403


def test_an_app_registers_for_its_device_and_only_a_device_can(core):
    c, conn = core["c"], core["conn"]
    r = c.post("/v1/workspaces/ws_1/relays", headers=core["mac"], json={"endpoint_id": APP_ID})
    assert r.status_code == 200, r.text
    assert r.json() == {"relays": [{"url": SG + "/", "quic_port": 7842}]}
    assert rows(conn) == [{"endpoint_id": APP_ID, "workspace_id": 1, "machine": None, "device_id": core["mac_id"]}]
    assert relays.allowed(conn, APP_ID)
    # an app with no device (the CLI), and a node, are refused here
    r = c.post("/v1/workspaces/ws_1/relays", headers=core["james"], json={"endpoint_id": "11" * 32})
    assert r.status_code == 403 and "pair the app" in r.text, r.text
    r = c.post("/v1/workspaces/ws_1/relays", headers=core["studio"], json={"endpoint_id": "11" * 32})
    assert r.status_code == 403, r.text
    assert c.post("/v1/workspaces/ws_1/relays", headers=core["mac"], json={"endpoint_id": "x"}).status_code == 422
    assert len(rows(conn)) == 1


def test_only_a_fresh_endpoint_may_relay_and_one_machine_holds_a_few(core):
    conn = core["conn"]
    relays.register(conn, NODE_ID, 1, machine="studio")
    assert relays.allowed(conn, NODE_ID)
    conn.execute("UPDATE iroh_endpoints SET seen_at = ?", (db.now() - relays.FRESH - 1,))
    assert not relays.allowed(conn, NODE_ID), "unseen for a week: no longer let through"
    relays.register(conn, NODE_ID, 1, machine="studio")
    assert relays.allowed(conn, NODE_ID), "back again"
    # the same endpoint moving to a device is that device's now
    relays.register(conn, NODE_ID, 1, device_id=core["mac_id"])
    assert rows(conn)[0]["machine"] is None and rows(conn)[0]["device_id"] == core["mac_id"]
    # past MOST_EACH, a machine's oldest go
    ids = [f"{i:02x}" * 32 for i in range(relays.MOST_EACH + 2)]
    for n, e in enumerate(ids):
        relays.register(conn, e, 1, machine="studio")
        conn.execute("UPDATE iroh_endpoints SET seen_at = ? WHERE endpoint_id = ?", (1000.0 + n, e))
    kept = {r["endpoint_id"] for r in rows(conn) if r["machine"] == "studio"}
    assert kept == set(ids[-relays.MOST_EACH:]), "the newest stay"
    with pytest.raises(relays.Refused):
        relays.register(conn, NODE_ID, 1)
    assert not relays.allowed(conn, "not hex")


def test_the_list_comes_from_core_s_env(monkeypatch):
    monkeypatch.setenv("RELAYS", "https://a.example/, https://b.example")
    monkeypatch.setenv("RELAY_QUIC_PORT", "none")
    assert relays.listed() == [{"url": "https://a.example/", "quic_port": None},
                               {"url": "https://b.example/", "quic_port": None}]
    monkeypatch.setenv("RELAY_QUIC_PORT", "9443")
    assert relays.listed()[0]["quic_port"] == 9443
    monkeypatch.setenv("RELAYS", "")
    assert relays.listed() == []
