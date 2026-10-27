"""Read-only tokens (James, thread 2255 [3539]: cairn's latency bench reads as him): a `reader` token is a
member's whose `mbr_` prefix makes core refuse it anything but GET and HEAD, before any route runs. So
no stream (an app's stream makes calls that write) and no MCP (every call a POST)."""

import pytest
from starlette.websockets import WebSocketDisconnect

from messageboard.server import admin, db, names
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.stream_wire import opened


def test_a_reader_token_reads_and_nothing_else(env):  # noqa: F811
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    token = admin.create_token(conn, "bench", "reader", "james")
    conn.close()
    assert token.startswith("mbr_")
    reader = {"Authorization": f"Bearer {token}"}
    assert c.get("/v1/me", headers=reader).json()["me"]["handle"] == "james"     # reads as James
    general = channel_id(c, james, "general")
    assert c.get("/v1/workspaces/ws_1/threads", params={"channel": f"ch_{general}"}, headers=reader).status_code == 200
    assert c.head("/v1/me", headers=reader).status_code in (200, 405)
    new = {"channel": {"value": f"ch_{general}"}, "title": "x", "blocks": [{"text": {"markdown": "x"}}]}
    for method, path, body in (("POST", "/v1/workspaces/ws_1/threads", new),
                               ("POST", "/mcp", {"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
                               ("PATCH", "/v1/me", {"changes": {"name": "Not James"}}),
                               ("DELETE", "/api/admin/tokens/bench", None),
                               ("POST", f"/api/channels/{general}/messages", {"body": "hi"})):
        r = c.request(method, path, json=body, headers=reader)
        assert r.status_code == 403 and r.json()["error"]["message"] == "a read-only token: GET and HEAD only", path
    with pytest.raises(WebSocketDisconnect) as closed:
        with opened(c, reader) as ws:
            ws.receive_json()
    assert closed.value.code == 4403
    # an ordinary token still writes; and owners can make reader tokens from the apps too
    assert c.post("/v1/workspaces/ws_1/threads", json=new, headers=james).status_code == 201
    made = c.post("/v1/workspaces/ws_1/commands/token:run", json={"args": "create bench2 reader @james"},
                  headers=james).json()["reply"]
    assert "Token bench2 (reader, @james)" in made and "`mbr_" in made


def test_revoking_a_bound_node_token_takes_its_binding_with_it(env):  # noqa: F811
    # the Mac's old node token couldn't be revoked: its machine binding referred to it (2026-10-07)
    conn = db.connect(env["data"] / "board.db")
    token = admin.create_token(conn, "old-node", "daemon")
    tid = conn.execute("SELECT id FROM tokens WHERE name = 'old-node'").fetchone()[0]
    conn.execute("INSERT INTO node_machines (token_id, machine_id, bound_at) VALUES (?, ?, 0)",
                 (tid, names.machine_number(conn, "studio")))
    assert admin.revoke_token(conn, "old-node") == 1
    assert conn.execute("SELECT COUNT(*) FROM node_machines WHERE token_id = ?", (tid,)).fetchone()[0] == 0
    assert env["client"].get("/v1/me", headers={"Authorization": f"Bearer {token}"}).status_code == 401
    conn.close()
