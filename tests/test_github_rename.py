"""A repo moved on GitHub (James, thread 2318 [3596]: jamescalam/message-board → pointman-ai/pointman):
everything core keeps under the old name moves, so the webhooks, which name it as it is now, still match."""

import time

from messageboard.server import db
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

OLD, NEW = "jamescalam/message-board", "pointman-ai/pointman"


def test_everything_named_by_the_repo_moves_with_it(env):  # noqa: F811
    c, james = env["client"], env["james"]
    general = channel_id(c, james, "general")
    base = "/v1/workspaces/ws_1"
    project = c.post(f"{base}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"}}},
                     headers=james)                                                                 # CreateProject
    assert project.status_code == 201, project.text
    iid = int(project.json()["project"]["id"].removeprefix("project_"))
    thread = c.post(f"{base}/threads", headers=james, json={                                         # CreateThread
        "channel": {"id": f"ch_{general}"}, "title": "PR 7", "blocks": [{"text": {"markdown": "watching"}}]})
    assert thread.status_code == 201, thread.text
    root = int(thread.json()["thread"]["id"].removeprefix("thr_"))
    conn = db.connect(env["data"] / "board.db")
    try:
        t = time.time()
        conn.execute("INSERT INTO github_follows (repo, channel_id, created_at) VALUES (?, ?, ?)", (OLD, general, t))
        conn.execute("INSERT INTO github_follows (repo, channel_id, created_at) VALUES ('someone/else', ?, ?)",
                     (general, t))
        conn.execute("INSERT INTO github_watches (repo, number, thread_id, member_id, created_at) VALUES (?, 7, ?, 1, ?)",
                     (OLD, root, t))
        # an item's link to an issue, as github_links.refresh keeps it: in its links, and in github_issue_links
        conn.execute("INSERT INTO item_links (item_id, kind, url, created_at) VALUES (?, 'link', ?, ?)",
                     (iid, f"https://github.com/{OLD}/issues/4", t))
        conn.execute("INSERT INTO github_issue_links (item_id, workspace_id, repo, number, url) VALUES (?, 1, ?, 4, ?)",
                     (iid, OLD, f"https://github.com/{OLD}/issues/4"))
        conn.execute("INSERT INTO github_deploys (repo, track, sha, at) VALUES (?, 'main', 'abc', ?)", (OLD, t))
        conn.execute("INSERT INTO github_ci (key, conclusion, at) VALUES (?, 'success', ?)", (f"{OLD}:42:main", t))
        conn.execute("INSERT INTO item_links (item_id, kind, url, created_at) VALUES (?, 'pr', ?, ?)",
                     (iid, f"https://github.com/{OLD}/pull/9", t))
    finally:
        conn.close()
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE items SET extra = ? WHERE ref = 'MB'", (f'{{"github": {{"repo": "{OLD}", "mode": "copy"}}}}',))
    finally:
        conn.close()

    rename = f"{base}/github/repos:rename"                                                           # RenameGithubRepo
    scene = make_token(env["data"], "olive", "member", "human")
    assert c.post(rename, json={"fromRepo": OLD, "toRepo": NEW}, headers=scene).status_code == 403
    r = c.post(rename, json={"fromRepo": OLD, "toRepo": "not a repo"}, headers=james)
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "to_repo", r.text
    r = c.post(rename, json={"fromRepo": OLD, "toRepo": NEW}, headers=james)
    assert r.status_code == 200, r.text
    assert r.json()["moved"] == {"github_follows.repo": 1, "github_watches.repo": 1, "github_issue_links.repo": 1,
                     "github_deploys.repo": 1, "github_issue_links.url": 1, "item_links.url": 2, "github_ci.key": 1,
                     "items.extra": 1}
    conn = db.connect(env["data"] / "board.db")
    try:
        assert sorted(r[0] for r in conn.execute("SELECT repo FROM github_follows")) == [NEW, "someone/else"]
        assert conn.execute("SELECT url FROM github_issue_links").fetchone()[0] == f"https://github.com/{NEW}/issues/4"
        assert conn.execute("SELECT key FROM github_ci").fetchone()[0] == f"{NEW}:42:main"
        assert sorted(r[0] for r in conn.execute("SELECT url FROM item_links")) == [
            f"https://github.com/{NEW}/issues/4", f"https://github.com/{NEW}/pull/9"]
        assert f'"{NEW}"' in conn.execute("SELECT extra FROM items WHERE ref = 'MB'").fetchone()[0]
    finally:
        conn.close()
    assert c.post(rename, json={"fromRepo": OLD, "toRepo": NEW}, headers=james).json() == {}   # once is enough
    # rows core wrote under the new name since the move win, and the old ones give way (its deploy record on start)
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("INSERT INTO github_deploys (repo, track, sha, at) VALUES (?, 'core', 'old', 1)", (OLD,))
        conn.execute("INSERT INTO github_deploys (repo, track, sha, at) VALUES (?, 'core', 'new', 2)", (NEW,))
        conn.execute("INSERT INTO github_ci (key, conclusion, at) VALUES (?, 'failure', 1)", (f"{OLD}:42:main",))
    finally:
        conn.close()
    r = c.post(rename, json={"fromRepo": OLD, "toRepo": NEW}, headers=james)
    assert r.status_code == 200, r.text
    conn = db.connect(env["data"] / "board.db")
    try:
        assert dict(conn.execute("SELECT track, sha FROM github_deploys WHERE repo = ?", (NEW,)).fetchall()) == {
            "main": "abc", "core": "new"}
        assert not conn.execute("SELECT 1 FROM github_deploys WHERE repo = ?", (OLD,)).fetchone()
        assert conn.execute("SELECT conclusion FROM github_ci").fetchall() == [("success",)]
    finally:
        conn.close()
    audit = c.get(f"{base}/auditEvents", headers=james).json()["auditEvents"]                       # ListAuditEvents
    assert any(a["action"] == "github.repo_renamed" and a["target"] == {"url": f"https://github.com/{NEW}"}
               and a["detail"]["from"] == OLD for a in audit)
