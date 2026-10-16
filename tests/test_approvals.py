"""A command on a machine acting as a person, approved from their device (approvals.py; thread 10562 [11205],
[11215], [11217]): a node asks with its own token, the person's device signs the card, and the node's calls on the
card's routes run as the person, up to its limit, for two minutes. Never routes that make new trust."""

import base64
import json
from datetime import datetime
from pathlib import Path

import pytest

from messageboard.server import approvals, db, devices
from tests.test_device_network import pin
from tests.test_server import make_token
from tests.test_terminals import core, device_key, sign  # noqa: F401  (core: a fixture)

VECTOR = json.loads((Path(__file__).parent / "fixtures" / "approval_vector.json").read_text())
ASK = {"machine": "studio", "command": "pm import-mcp", "summary": "Bring in 1 MCP server from ~/.claude.json",
       "routes": [{"method": "PUT", "path": "/v1/workspaces/ws_1/extensions/{name}"}], "limit": 2}


def test_the_apps_shared_vector():
    """approveapps' card, made and signed in Swift (thread 10562 [11232]): core hashes it the same, a non-ASCII
    command included, and its signature verifies as core checks one."""
    card = VECTOR["card"]
    assert approvals.canonical_sha256(card) == VECTOR["request_sha256"]
    expires = datetime.fromisoformat(card["expires_at"].replace("Z", "+00:00")).timestamp()
    row = {"command": card["command"], "routes": card["routes"], "lim": card["limit"], "machine": card["machine"],
           "expires_at": expires}
    assert approvals.card_sha256(row) == VECTOR["request_sha256"]
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.asymmetric import ec
    from cryptography.hazmat.primitives.asymmetric.utils import encode_dss_signature

    sig = base64.b64decode(VECTOR["signature"])
    devices.public_key(VECTOR["device_public_x963_b64"]).verify(
        encode_dss_signature(int.from_bytes(sig[:32], "big"), int.from_bytes(sig[32:], "big")),
        devices.PREFIX + VECTOR["payload"].encode(), ec.ECDSA(hashes.SHA256()))
    assert devices.fingerprint(VECTOR["device_public_x963_b64"]) == VECTOR["device"]


def james_device(core):
    """James's phone's key, registered and pinned on studio (in): (its key, its fingerprint)."""
    k, public = device_key()
    fp = core["c"].post("/v1/me/devices", headers=core["james"],
                        json={"name": "iPhone", "key": public, "kind": "mobile"}).json()["fingerprint"]
    pin(core["c"], core["mac"], fp)
    return k, fp


def signed(k, fp, a, **over):
    fields = {"op": "approval", "id": a["id"], "request_sha256": a["request_sha256"], "ws": "ws_1",
              "machine": a["machine"], **over}
    return {"signed": sign(k, fp, **fields)}


def call(c, mac, a, method, path, body=None):
    return c.post(f"/v1/node/approvals/{a['id']}/calls", headers=mac,
                  json={"machine": "studio", "method": method, "path": path, **({"body": body} if body else {})})


def test_a_node_asks_james_approves_and_its_calls_run_as_him(core):
    c, mac, james = core["c"], core["mac"], core["james"]
    k, fp = james_device(core)
    cursor = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]
    r = c.post("/v1/node/approvals", headers=mac, json=ASK)
    assert r.status_code == 201, r.text
    a = r.json()
    assert (a["state"], a["person"], a["machine"], a["limit"], a["calls"]) == ("pending", "james", "studio", 2, [])
    assert a["request_sha256"] == approvals.canonical_sha256(
        {"command": a["command"], "routes": a["routes"], "limit": 2, "machine": "studio", "expires_at": a["expires_at"]})
    # his card, live; nobody else's
    assert [x["id"] for x in c.get("/v1/workspaces/ws_1/approvals?state=pending", headers=james).json()["items"]] \
        == [a["id"]]
    events = [e for e in c.get("/v1/workspaces/ws_1/events", params={"after": cursor}, headers=james).json()["items"]
              if e["type"].startswith("approval.")]
    assert [(e["type"], e["approval"]["id"]) for e in events] == [("approval.created", a["id"])]
    editor = core["editor"]
    assert c.get(f"/v1/workspaces/ws_1/approvals/{a['id']}", headers=editor).status_code in (403, 404)
    # nothing runs before it's approved
    assert call(c, mac, a, "PUT", "/v1/workspaces/ws_1/extensions/linear",
                {"kind": "mcp", "url": "https://mcp.linear.app/mcp"}).json()["error"]["code"] == "not_approved"
    # a signature over another card, or from a device that isn't his, is refused
    assert c.post(f"/v1/workspaces/ws_1/approvals/{a['id']}/approve", headers=james,
                  json=signed(k, fp, a, request_sha256="0" * 64)).status_code == 400
    r = c.post(f"/v1/workspaces/ws_1/approvals/{a['id']}/approve", headers=james, json=signed(k, fp, a))
    assert r.status_code == 200, r.text
    assert (r.json()["state"], r.json()["decided_by_device"]) == ("approved", fp) and r.json()["ends_at"]
    assert c.post(f"/v1/workspaces/ws_1/approvals/{a['id']}/approve", headers=james,
                  json=signed(k, fp, a)).status_code == 409
    # its calls run as James: on the card, up to its limit
    r = call(c, mac, a, "PUT", "/v1/workspaces/ws_1/extensions/linear", {"kind": "mcp", "url": "https://mcp.linear.app/mcp"})
    assert r.status_code == 200 and r.json()["status"] == 200, r.text
    assert r.json()["body"]["id"] == "linear"
    added = next(x for x in c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"]
                 if x["action"] == "mcp_server.add")
    assert added["by"] == "james", added
    r = call(c, mac, a, "GET", "/v1/workspaces/ws_1/extensions")
    assert r.status_code == 403 and r.json()["error"]["code"] == "not_on_card"
    assert call(c, mac, a, "PUT", "/v1/workspaces/ws_1/extensions/notes",
                {"kind": "mcp", "url": "https://notes.dev/mcp"}).json()["status"] == 200
    r = call(c, mac, a, "PUT", "/v1/workspaces/ws_1/extensions/third", {"kind": "mcp", "url": "https://x.dev/mcp"})
    assert r.status_code == 403 and r.json()["error"]["code"] == "limit_reached"
    got = c.get(f"/v1/workspaces/ws_1/approvals/{a['id']}", headers=james).json()
    assert [(x["method"], x["path"], x["status"]) for x in got["calls"]] == [
        ("PUT", "/v1/workspaces/ws_1/extensions/linear", 200), ("PUT", "/v1/workspaces/ws_1/extensions/notes", 200)]
    # done: no more calls, and its token is gone
    assert c.post(f"/v1/node/approvals/{a['id']}/done?machine=studio", headers=mac).status_code == 204
    assert call(c, mac, a, "PUT", "/v1/workspaces/ws_1/extensions/linear",
                {"kind": "mcp", "url": "https://mcp.linear.app/mcp"}).json()["error"]["code"] == "expired"
    cx = db.connect(core["data"] / "board.db")
    try:
        assert cx.execute("SELECT count(*) FROM tokens WHERE name LIKE 'approval:%'").fetchone()[0] == 0
    finally:
        cx.close()
    assert c.get(f"/v1/node/approvals/{a['id']}?machine=studio", headers=mac).json()["state"] == "done"
    actions = {x["action"] for x in c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"]}
    assert {"approval.asked", "approval.approved", "approval.call"} <= actions


@pytest.mark.parametrize("method,path", [
    ("POST", "/v1/me/devices"), ("POST", "/v1/me/devices/{device}/join"), ("POST", "/v1/me/pairings"),
    ("POST", "/v1/me/tokens"), ("POST", "/v1/me/nodes"), ("DELETE", "/v1/me/nodes/studio"),
    ("POST", "/v1/workspaces/ws_1/tokens"), ("POST", "/v1/admin/tokens"),
    ("GET", "/v1/admin/members"), ("POST", "/v1/node/approvals"), ("PUT", "/v1/me/*"),
    ("POST", "/v1/workspaces/{ws}/approvals/{id}/approve"), ("GET", "/v1/*/ws_1/extensions"), ("GET", "/api/me"),
    ("GET", "/v1/auth/grant"), ("POST", "/v1/me/%74okens"), ("POST", "/v1/%6De/devices"),
    ("PUT", "/v1/workspaces/ws_1/extensions/%2e%2e")])
def test_a_card_never_carries_new_trust(core, method, path):
    r = core["c"].post("/v1/node/approvals", headers=core["mac"], json={**ASK, "routes": [{"method": method, "path": path}]})
    assert r.status_code == 400, (method, path, r.text)


def test_denied_expired_and_other_nodes(core):
    c, mac, james = core["c"], core["mac"], core["james"]
    k, fp = james_device(core)
    a = c.post("/v1/node/approvals", headers=mac, json=ASK).json()
    r = c.post(f"/v1/workspaces/ws_1/approvals/{a['id']}/deny", headers=james)
    assert r.status_code == 200 and r.json()["state"] == "denied"
    assert call(c, mac, a, "PUT", "/v1/workspaces/ws_1/extensions/x", {"kind": "mcp", "url": "https://x.dev"}
                ).json()["error"]["code"] == "not_approved"
    assert c.post(f"/v1/workspaces/ws_1/approvals/{a['id']}/approve", headers=james,
                  json=signed(k, fp, a)).status_code == 409
    # one nobody decides in time expires
    b = c.post("/v1/node/approvals", headers=mac, json=ASK).json()
    cx = db.connect(core["data"] / "board.db")
    try:
        cx.execute("UPDATE approvals SET expires_at = ? WHERE id = ?", (db.now() - 1, int(b["id"][4:])))
    finally:
        cx.close()
    assert c.get(f"/v1/node/approvals/{b['id']}?machine=studio", headers=mac).json()["state"] == "expired"
    assert c.post(f"/v1/workspaces/ws_1/approvals/{b['id']}/approve", headers=james,
                  json=signed(k, fp, b)).status_code == 409
    # another node can't see it, nor call on it; a person can't ask as a node
    other = make_token(core["data"], "laptop", "agent")
    assert c.get(f"/v1/node/approvals/{a['id']}?machine=laptop", headers=other).status_code in (403, 404)
    assert c.post("/v1/node/approvals", headers=james, json=ASK).status_code == 403
    # a card names an owner, never anyone else
    assert c.post("/v1/node/approvals", headers=mac, json={**ASK, "person": "editor"}).status_code == 400


def test_a_call_never_climbs_out_of_its_route():
    routes = [{"method": "GET", "path": "/v1/workspaces/ws_1/extensions/{name}"}]
    assert approvals.on_card(routes, "GET", "/v1/workspaces/ws_1/extensions/linear")
    assert approvals.on_card(routes, "GET", "/v1/workspaces/ws_1/extensions/linear?nodes=all")
    for path in ("/v1/workspaces/ws_1/extensions/..", "/v1/workspaces/ws_1/extensions/%2e%2e",
                 "/v1/workspaces/ws_1/extensions/%74okens",
                 "/v1/workspaces/ws_1/extensions/a%2Fb", "/v1/workspaces/ws_1/extensions/", "/v1/workspaces/ws_1/extensions",
                 "/v1/workspaces/ws_1/extensions/a/b", "/v1/workspaces/ws_1/extensions/{name}"):
        assert not approvals.on_card(routes, "GET", path), path
    assert not approvals.on_card(routes, "PUT", "/v1/workspaces/ws_1/extensions/linear")
    # a connector's name has a space: `%20` alone, inside a segment (pm-cli and irohnix, [11307], [11308])
    grants = [{"method": "DELETE", "path": "/v1/workspaces/ws_1/extensions/{name}/agents/{handle}"}]
    assert approvals.on_card(grants, "DELETE", "/v1/workspaces/ws_1/extensions/claude.ai%20Gmail/agents/scene")
    for path in ("/v1/workspaces/ws_1/extensions/%2074okens/agents/scene",
                 "/v1/workspaces/ws_1/extensions/%2520/agents/scene",
                 "/v1/workspaces/ws_1/extensions/claude.ai%20%2e/agents/scene",
                 "/v1/workspaces/ws_1/extensions/%20/agents/scene",
                 "/v1/workspaces/ws_1/extensions/linear%20/agents/scene"):
        assert not approvals.on_card(grants, "DELETE", path), path
    assert not approvals.on_card([{"method": "POST", "path": "/v1/me/{x}"}], "POST", "/v1/me/%20tokens")


def test_the_push_keeps_its_alert_with_a_category():
    """approveapps, [11254]: an approval's push has its title, body and sound, and the category the apps' Deny
    action hangs off, all under `aps`."""
    from messageboard.server.push import Notifier

    got = json.loads(Notifier.payload("mac-m4 asks to act as you", "Bring in 6 MCP servers", {"approval": "apr_3"},
                                      "approval"))
    assert got == {"approval": "apr_3", "aps": {"alert": {"title": "mac-m4 asks to act as you",
                                                          "body": "Bring in 6 MCP servers"},
                                                "sound": "default", "thread-id": "board", "category": "approval"}}
    assert "category" not in json.loads(Notifier.payload("t", "b", {}))["aps"]
