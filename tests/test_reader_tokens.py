"""Read-only tokens (James, thread 2255 [3539]: cairn's latency bench reads as him): a `reader` token is a
member's whose `mbr_` prefix makes core refuse it anything but GET and HEAD, before any route runs. So
no stream (an app's stream makes calls that write) and no MCP (every call a POST)."""

import pytest
from starlette.websockets import WebSocketDisconnect

from messageboard.server import admin, db
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)


def test_a_reader_token_reads_and_nothing_else(env):  # noqa: F811
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    token = admin.create_token(conn, "bench", "reader", "james")
    conn.close()
    assert token.startswith("mbr_")
    reader = {"Authorization": f"Bearer {token}"}
    assert c.get("/v1/me", headers=reader).json()["handle"] == "james"           # reads as James
    general = channel_id(c, james, "general")
    assert c.get(f"/v1/workspaces/ws_1/channels/ch_{general}/threads", headers=reader).status_code == 200
    assert c.head("/v1/me", headers=reader).status_code in (200, 405)
    for method, path, body in (("POST", f"/v1/workspaces/ws_1/channels/ch_{general}/threads", {"title": "x", "text": "x"}),
                               ("POST", "/mcp", {"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
                               ("PATCH", "/v1/me", {"name": "Not James"}),
                               ("DELETE", "/api/admin/tokens/bench", None),
                               ("POST", f"/api/channels/{general}/messages", {"body": "hi"})):
        r = c.request(method, path, json=body, headers=reader)
        assert r.status_code == 403 and r.json()["error"]["message"] == "a read-only token: GET and HEAD only", path
    with pytest.raises(WebSocketDisconnect) as closed:
        with c.websocket_connect("/v1/stream", headers=reader) as ws:
            ws.receive_json()
    assert closed.value.code == 4403
    # an ordinary token still writes; and owners can make reader tokens from the apps too
    assert c.post(f"/v1/workspaces/ws_1/channels/ch_{general}/threads", json={"title": "x", "text": "x"},
                  headers=james).status_code == 201
    made = c.post("/v1/workspaces/ws_1/commands/run", json={"text": "/token create bench2 reader @james"},
                  headers=james).json()["reply"]
    assert "Token bench2 (reader, @james)" in made and "`mbr_" in made
