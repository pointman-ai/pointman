"""The developer docs as pages, published through the Spacesheep integration (server/docs.py): a push to
main that changes docs/dev queues a publish; a node builds the docs at that commit and redeploys only
what changed (the Rust node's node/src/docs_publish.rs, tested there); core lists each doc with its page."""

import hashlib
import hmac
import json

import pytest

from messageboard.server import db, docs
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_v1 import app_token

pytestmark = pytest.mark.both_cores     # DocService is the Rust core's too (tests/both_cores.py)

SHA = "c" * 40


def push(ref="refs/heads/main", repo="pointman-ai/pointman", paths=("docs/dev/extensions.md",), after=SHA):
    return {"ref": ref, "after": after, "repository": {"full_name": repo, "default_branch": "main"},
            "commits": [{"id": after, "modified": list(paths)}]}


def test_a_push_to_main_that_changes_the_docs_queues_one_publish(env):  # noqa: F811
    conn = db.connect(env["data"] / "board.db")
    try:
        assert docs.on_push(conn, push(ref="refs/heads/patchbay/x")) is None
        assert docs.on_push(conn, push(paths=("src/messageboard/server/app.py",))) is None
        assert docs.on_push(conn, push(repo="someone/else")) is None
        rid = docs.on_push(conn, push())
        req = conn.execute("SELECT * FROM requests WHERE id = ?", (rid,)).fetchone()
        params = db.loads(req["params"])
        assert req["kind"] == "docs.publish" and req["created_by"] == "github"
        assert params == {"repo": "pointman-ai/pointman", "commit": SHA, "person": "james", "pages": {}}
        # a newer push while it waits moves it on, rather than queueing another
        assert docs.on_push(conn, push(after="d" * 40)) == rid
        assert db.loads(conn.execute("SELECT params FROM requests WHERE id = ?", (rid,)).fetchone()[0])["commit"] == "d" * 40
    finally:
        conn.close()


def test_through_githubs_webhook(env, monkeypatch):  # noqa: F811
    monkeypatch.setenv("MB_GITHUB_WEBHOOK_SECRET", "s")
    body = json.dumps(push()).encode()
    r = env["client"].post("/v1/hooks/github", content=body, headers={
        "X-GitHub-Event": "push", "X-GitHub-Delivery": "d1", "Content-Type": "application/json",
        "X-Hub-Signature-256": "sha256=" + hmac.new(b"s", body, hashlib.sha256).hexdigest()})
    assert r.status_code == 202
    kinds = [x["kind"] for x in env["client"].get("/api/requests", headers=env["mac"]).json()]
    assert kinds == ["docs.publish"]


def test_core_keeps_each_page_and_lists_them(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")
    r = c.post("/v1/workspaces/ws_1/docs:publish", json={}, headers=james)
    assert r.status_code == 200, r.text
    rid = int(r.json()["job"]["id"].removeprefix("job_"))
    job = c.post("/api/requests/claim", json={"kinds": ["docs.publish"], "machine": "studio"}, headers=mac).json()
    assert job["id"] == rid and job["params"]["commit"] == "main" and job["params"]["person"] == "james"
    pages = [{"name": "index", "title": "Pointman developer docs", "source": None, "sha": "1",
              "url": "https://spacesheep.dev/@james/message-board-docs", "space": "u1"},
             {"name": "extensions", "title": "Pointman · Extensions and integrations", "sha": "2",
              "source": "docs/dev/extensions.md", "url": "https://spacesheep.dev/@james/message-board-extensions",
              "space": "u2"},
             {"name": "../evil", "url": "https://x"}, {"name": "bad", "url": "javascript:alert(1)"}]
    c.patch(f"/api/requests/{rid}", json={"status": "done", "message": "Published 2 of 2",
                                          "result": {"commit": SHA, "pages": pages}}, headers=mac)
    got = c.get("/v1/workspaces/ws_1/docs", headers=james).json()["docs"]
    assert [d["name"] for d in got] == ["index", "extensions"]
    ext = got[1]
    assert ext["githubUrl"] == "https://github.com/pointman-ai/pointman/blob/main/docs/dev/extensions.md"
    assert ext["pageUrl"] == "https://spacesheep.dev/@james/message-board-extensions" and ext["commit"] == SHA
    # the next publish knows what's there, so the node redeploys only what changed
    r = c.post("/v1/workspaces/ws_1/docs:publish", json={}, headers=james)
    nxt = c.post("/api/requests/claim", json={"kinds": ["docs.publish"], "machine": "studio"}, headers=mac).json()
    assert nxt["params"]["pages"]["extensions"] == {"url": ext["pageUrl"], "space": "u2", "sha": "2"}


def test_guests_cant_publish(env):  # noqa: F811
    conn = db.connect(env["data"] / "board.db")
    try:
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = ?", (scene,))
    finally:
        conn.close()
    r = env["client"].post("/v1/workspaces/ws_1/docs:publish", json={}, headers=app_token(env["data"], "scene", "x"))
    assert r.status_code == 403, r.text
