"""The developer docs through the typed routes (TYPES-5): PublishDocs queues the build for a machine, as /v1's does,
and ListDocs lists the pages it published."""

import pytest

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_typed_conversations import NEXT, ok
from tests.test_v1 import app_token

SHA = "4f7c1d0e9b2a8c3f5e6d7a8b9c0d1e2f3a4b5c6d"


@pytest.mark.both_cores
def test_docs_through_the_typed_routes(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    assert "docs" not in ok(c.get(f"{NEXT}/docs", headers=james))
    job = ok(c.post(f"{NEXT}/docs:publish", headers=james))["job"]["id"]
    claimed = c.post("/api/requests/claim", json={"kinds": ["docs.publish"], "machine": "studio"}, headers=mac).json()
    assert f"job_{claimed['id']}" == job and claimed["params"]["commit"] == "main"
    pages = [{"name": "extensions", "title": "Pointman · Extensions and integrations", "sha": "2",
              "source": "docs/dev/extensions.md", "url": "https://spacesheep.dev/@james/message-board-extensions",
              "space": "u2"}]
    c.patch(f"/api/requests/{claimed['id']}", json={"status": "done", "result": {"commit": SHA, "pages": pages}},
            headers=mac)
    [doc] = ok(c.get(f"{NEXT}/docs", headers=james))["docs"]
    assert doc["name"] == "extensions" and doc["title"] == "Pointman · Extensions and integrations"
    assert doc["pageUrl"] == "https://spacesheep.dev/@james/message-board-extensions" and doc["commit"] == SHA
    assert doc["githubUrl"] == "https://github.com/pointman-ai/pointman/blob/main/docs/dev/extensions.md"
    assert doc["source"] == "docs/dev/extensions.md" and doc["publishedAt"].endswith("Z")
    assert ok(c.get(f"{NEXT}/docs", headers=mac))["docs"] == [doc]     # a node reads them, as on /v1
    # a guest doesn't publish, nor does a node; nothing but the workspace is taken
    conn = db.connect(env["data"] / "board.db")
    try:
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = ?", (scene,))
    finally:
        conn.close()
    assert c.post(f"{NEXT}/docs:publish", headers=app_token(env["data"], "scene", "x")).status_code == 403
    assert c.post(f"{NEXT}/docs:publish", headers=mac).status_code == 403
    assert c.post(f"{NEXT}/docs:publish", headers=james, json={"commit": "main"}).status_code == 400
