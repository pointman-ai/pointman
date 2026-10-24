"""Projects tokens (MB-270; James, thread 2800 [3968]): agents apply the workspace and project files as
their person with a `projects` token, whose `mbp_` prefix makes core refuse it every other route before any
route runs. So the person's own admin token can stay out of agents' reach."""

import pytest
from starlette.websockets import WebSocketDisconnect

from messageboard.server import admin, db
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_project_files import BASE, FILE, put, put_ws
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
    assert c.get("/v1/me", headers=projects).json()["me"]["handle"] == "james"
    r = put(c, projects, FILE)
    assert r.status_code == 200, r.text
    assert c.get(f"{BASE}/projects/MB/file", headers=projects).status_code == 200
    assert c.get(f"{BASE}/projects", headers=projects).status_code == 200
    ws_file = c.get(f"{BASE}/workspaceFile", headers=projects)
    assert ws_file.status_code == 200
    assert put_ws(c, projects, ws_file.json()["file"]["text"]).status_code == 200
    # nothing else: not a thread, a DM, an item, a move, a token, MCP, /api or the stream
    general = channel_id(c, james, "general")
    for method, path, body in (("GET", f"{BASE}/threads?channel=ch_{general}", None),
                               ("GET", f"{BASE}/epics/MB-1", None),
                               ("GET", f"{BASE}/moves?epic=MB-1", None),
                               ("POST", f"{BASE}/tasks/MB-2:transition", {"to": "Done"}),
                               ("PATCH", f"{BASE}/tasks/MB-2", {"changes": {"work": {"title": "x"}}}),
                               ("POST", f"{BASE}/threads", {"channel": {"value": f"ch_{general}"}, "title": "x"}),
                               ("POST", f"{BASE}/commands/token:run", {"args": "create x admin"}),
                               ("PATCH", "/v1/me", {"name": "Not James"}),
                               ("POST", "/mcp", {"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
                               ("GET", "/api/admin/tokens", None),
                               ("PATCH", f"{BASE}/projects/MB/file/../../../tasks/MB-2", {"text": ""}),
                               ("GET", f"{BASE}/workspaceFilex", None)):
        r = c.request(method, path, json=body, headers=projects)
        assert r.status_code == 403 and r.json()["error"]["message"] == REFUSED, (method, path, r.status_code)
    with pytest.raises(WebSocketDisconnect) as closed:
        with opened(c, projects) as ws:
            ws.receive_json()
    assert closed.value.code == 4403


def test_owners_make_projects_tokens_from_the_apps(env):  # noqa: F811
    c, james = env["client"], env["james"]
    made = c.post(f"{BASE}/commands/token:run", json={"args": "create agents-apply projects @james"},
                  headers=james).json()["reply"]
    assert "Token agents-apply (projects, @james)" in made and "`mbp_" in made
