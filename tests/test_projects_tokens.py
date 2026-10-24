"""Projects tokens (MB-270; James, thread 2800 [3968]): agents apply the workspace and project files as
their person with a `projects` token, whose `mbp_` prefix makes core refuse it every other route before any
route runs. So the person's own admin token can stay out of agents' reach."""

import pytest
from starlette.websockets import WebSocketDisconnect

from messageboard.server import admin, db
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_project_files import BASE, FILE, put
from tests.stream_wire import opened

REFUSED = "a projects token: only the workspace and project files (and who it is, and the items list)"


def test_a_projects_token_applies_project_files_and_nothing_else(env):  # noqa: F811
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    token = admin.create_token(conn, "agents-apply", "projects", "james")
    conn.close()
    assert token.startswith("mbp_")
    projects = {"Authorization": f"Bearer {token}"}
    # as James, it reads and applies a project's file and the workspace file, and lists items
    assert c.get("/v1/me", headers=projects).json()["handle"] == "james"
    r = put(c, projects, FILE)
    assert r.status_code == 200, r.text
    assert c.get(f"{BASE}/projects/MB/toml", headers=projects).status_code == 200
    assert c.get(f"{BASE}/items", headers=projects, params={"level": "project"}).status_code == 200
    ws_file = c.get(f"{BASE}/projects.toml", headers=projects)
    assert ws_file.status_code == 200
    assert c.put(f"{BASE}/projects.toml", json={"text": ws_file.json()["text"]}, headers=projects).status_code == 200
    # nothing else: not a thread, a DM, an item, a move, a token, MCP, /api or the stream
    general = channel_id(c, james, "general")
    for method, path, body in (("GET", f"{BASE}/channels/ch_{general}/threads", None),
                               ("GET", f"{BASE}/items/MB-1", None),
                               ("GET", f"{BASE}/items/MB-1/moves", None),
                               ("POST", f"{BASE}/items/MB-2/moves", {"to": "Done"}),
                               ("PATCH", f"{BASE}/items/MB-2", {"title": "x"}),
                               ("POST", f"{BASE}/channels/ch_{general}/threads", {"title": "x", "text": "x"}),
                               ("POST", f"{BASE}/commands/run", {"text": "/token create x admin"}),
                               ("PUT", "/v1/me", {"name": "Not James"}),
                               ("POST", "/mcp", {"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
                               ("GET", "/api/admin/tokens", None),
                               ("PUT", f"{BASE}/projects/MB/toml/../../items/MB-2", {"text": ""}),
                               ("GET", f"{BASE}/projects.tomlx", None)):
        r = c.request(method, path, json=body, headers=projects)
        assert r.status_code == 403 and r.json()["error"]["message"] == REFUSED, (method, path, r.status_code)
    with pytest.raises(WebSocketDisconnect) as closed:
        with opened(c, projects) as ws:
            ws.receive_json()
    assert closed.value.code == 4403


def test_owners_make_projects_tokens_from_the_apps(env):  # noqa: F811
    c, james = env["client"], env["james"]
    made = c.post(f"{BASE}/commands/run", json={"text": "/token create agents-apply projects @james"},
                  headers=james).json()["reply"]
    assert "Token agents-apply (projects, @james)" in made and "`mbp_" in made
