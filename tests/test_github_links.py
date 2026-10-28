"""Tasks linked to GitHub issues (server/github_links.py; James, thread 2065 [2188]): in a board-only
project, a task with an issue in its links follows it. Closing or reopening the issue moves the task,
and moving the task closes or reopens the issue. An issue that says "Fixes MB-2" links itself, and
"Open on GitHub" makes the issue for one task. Linking moves nothing, and no side's change echoes."""

from types import SimpleNamespace

import httpx
import pytest

from messageboard.server import db, github_app, github_links, projects
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_github import gh  # noqa: F401  (a fixture)
from tests.test_github_mirror import REPO, FakeGitHub
from tests.test_v1 import app_token

ISSUE = f"https://github.com/{REPO}/issues/1"


class Fake(FakeGitHub):
    def __call__(self, method, path, *, installation=None, token=None, json=None, params=None):
        parts = path.strip("/").split("/")
        if method == "GET" and parts[-2] == "issues":
            self.calls.append((method, path, None))
            return httpx.Response(200, json=self._issue(int(parts[-1])))
        return super().__call__(method, path, installation=installation, token=token, json=json, params=params)


@pytest.fixture
def linked(gh, monkeypatch):  # noqa: F811
    fake = Fake()
    fake.issues[1] = {"id": 1001, "number": 1, "title": "Crash on start", "body": "", "labels": [], "assignees": [],
                      "milestone": None, "state": "open", "state_reason": None, "html_url": ISSUE, "updated_at": "t"}
    monkeypatch.setattr(github_app, "call", fake)
    monkeypatch.setattr(github_app, "app", lambda: SimpleNamespace(slug="pointman-ai", webhook_secret=None))
    dbfile = gh["env"]["app"].state.ctx.db_path
    conn = db.connect(dbfile)
    try:
        james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()["id"]
        with db.transaction(conn):
            conn.execute("""INSERT INTO github_installations (id, workspace_id, account, account_type, connected_by,
                            created_at) VALUES (77, 1, 'jamescalam', 'User', ?, 0)""", (james,))
            mb = projects.create(conn, 1, None, level="project", title="Message Board", key="MB",
                                 links=[f"https://github.com/{REPO}"])        # board-only: no [project.github]
            for title in ("Crash on start", "Docs typo", "Retry uploads"):
                projects.create(conn, 1, None, level="task", title=title, parent_id=mb)
    finally:
        conn.close()
    github_links.sync_once(dbfile)                       # the loop's first pass: it starts from now
    return {**gh, "fake": fake, "db": dbfile}


def _do(m, fn):
    conn = db.connect(m["db"])
    try:
        with db.transaction(conn):
            return fn(conn)
    finally:
        conn.close()


def item(m, ref):
    conn = db.connect(m["db"])
    try:
        return projects.item(conn, 1, ref)
    finally:
        conn.close()


def link(m, ref, url):
    _do(m, lambda conn: projects.update(conn, projects.item(conn, 1, ref), None, {}, relations={"links": [url]}))


def issue_event(m, action, *, state, reason=None, by="jamescalam", bot=False, association="OWNER", **more):
    issue = {**m["fake"]._issue(1), "state": state, "state_reason": reason, "author_association": association, **more}
    return m["send"]("issues", {"action": action, "issue": issue,
                                "sender": {"login": "pointman-ai[bot]" if bot else by, "type": "Bot" if bot else "User"}})


def test_a_linked_task_closes_and_reopens_with_its_issue(linked):
    m, fake = linked, linked["fake"]
    link(m, "MB-1", ISSUE)
    github_links.sync_once(m["db"])
    assert [c[0] for c in fake.calls] == ["GET"]          # linking only notes both sides
    assert item(m, "MB-1")["category"] == "backlog"

    issue_event(m, "closed", state="closed", reason="completed")
    it = item(m, "MB-1")
    assert (it["category"], it["outcome"]) == ("done", "completed")
    conn = db.connect(m["db"])
    try:
        reason = conn.execute("SELECT reason FROM item_moves WHERE item_id = ? ORDER BY id DESC", (it["id"],)).fetchone()
    finally:
        conn.close()
    assert reason["reason"] == "Closed on GitHub by jamescalam"
    github_links.sync_once(m["db"])
    assert [c[0] for c in fake.calls] == ["GET"]          # GitHub's own close isn't sent back

    issue_event(m, "reopened", state="open")
    assert item(m, "MB-1")["category"] == "todo"
    issue_event(m, "closed", state="closed", reason="not_planned")
    assert (item(m, "MB-1")["category"], item(m, "MB-1")["outcome"]) == ("dropped", "not_planned")


def test_moving_the_task_closes_or_reopens_its_issue(linked):
    m, fake = linked, linked["fake"]
    link(m, "MB-1", ISSUE)
    github_links.sync_once(m["db"])
    _do(m, lambda conn: projects.move(conn, projects.item(conn, 1, "MB-1"), "done", None))
    github_links.sync_once(m["db"])
    assert fake.calls[-1] == ("PATCH", f"/repos/{REPO}/issues/1", {"state": "closed", "state_reason": "completed"})
    asked = len(fake.calls)
    issue_event(m, "closed", state="closed", reason="completed", bot=True)    # the App's own close comes back
    github_links.sync_once(m["db"])
    assert len(fake.calls) == asked and item(m, "MB-1")["category"] == "done"
    _do(m, lambda conn: projects.move(conn, projects.item(conn, 1, "MB-1"), "active", None))
    github_links.sync_once(m["db"])
    assert fake.calls[-1] == ("PATCH", f"/repos/{REPO}/issues/1", {"state": "open"})


def test_an_issue_that_says_fixes_links_itself(linked):
    m = linked
    issue_event(m, "opened", state="open", title="Upload retries", body="Fixes MB-3. Related to MB-2",
                html_url=ISSUE)
    links = lambda ref: [r["url"] for r in _do(m, lambda conn: conn.execute(  # noqa: E731
        "SELECT url FROM item_links WHERE item_id = ? AND kind = 'link'", (item(m, ref)["id"],)).fetchall())]
    assert links("MB-3") == [ISSUE] and links("MB-2") == []           # "related to" doesn't link
    issue_event(m, "closed", state="closed", reason="completed", title="Upload retries", body="Fixes MB-3")
    assert item(m, "MB-3")["category"] == "done"


def test_a_link_made_before_the_loop_saw_it_still_follows(linked):
    m = linked
    link(m, "MB-2", ISSUE + "#issuecomment-5")             # no loop pass since
    issue_event(m, "closed", state="closed", reason="completed")
    assert item(m, "MB-2")["category"] == "done"


def test_open_on_github_makes_one_issue_and_links_it(linked):
    m, fake = linked, linked["fake"]
    c, james = m["client"], app_token(m["env"]["data"], "james", "iPhone")
    r = c.post("/v1/workspaces/ws_1/tasks/MB-3/github-issues", json={}, headers=james)        # CreateGithubIssue
    assert r.status_code == 201, r.text
    made = r.json()["issue"]
    assert made["repo"].lower() == REPO and made["number"] == 2
    assert fake.issues[2]["title"] == "Retry uploads" and "From MB-3 on Pointman." in fake.issues[2]["body"]
    again = c.post("/v1/workspaces/ws_1/tasks/MB-3/github-issues", json={}, headers=james)
    assert again.status_code == 409, again.text
    _do(m, lambda conn: projects.move(conn, projects.item(conn, 1, "MB-3"), "done", None))
    github_links.sync_once(m["db"])
    assert fake.issues[2]["state"] == "closed"
    # a project isn't a task: its key is no task's ref, and its id as a task's is refused as /v1 refused it
    epic = c.post("/v1/workspaces/ws_1/tasks/MB/github-issues", json={}, headers=james)
    assert epic.status_code == 422 and epic.json()["error"]["violations"][0]["field"] == "task.name", epic.text
    epic = c.post(f"/v1/workspaces/ws_1/tasks/task_{item(m, 'MB')['id']}/github-issues", json={}, headers=james)
    assert epic.status_code == 400 and "only a task" in epic.text, epic.text


def test_without_the_app_nothing_is_written(linked):
    m, fake = linked, linked["fake"]
    _do(m, lambda conn: conn.execute("UPDATE github_installations SET suspended_at = 1"))
    link(m, "MB-1", ISSUE)
    assert github_links.sync_once(m["db"]) == 0 and fake.calls == []


def test_an_outsiders_fixes_doesnt_link(linked):
    """A public repo: anyone can open "Fixes MB-3" and close it again; only writers link (shipwright, [2201])."""
    m = linked
    issue_event(m, "opened", state="open", title="Please fix", body="Fixes MB-3", association="NONE")
    issue_event(m, "closed", state="closed", reason="completed", body="Fixes MB-3", association="NONE")
    assert item(m, "MB-3")["category"] == "backlog"
    issue_event(m, "opened", state="open", title="Please fix", body="Fixes MB-3", association="CONTRIBUTOR")
    assert item(m, "MB-3")["category"] == "backlog"


def test_only_the_workspaces_own_installation_writes(linked):
    """Another workspace's installation on the same owner is never used (shipwright, [2201])."""
    m, fake = linked, linked["fake"]
    _do(m, lambda conn: conn.execute("UPDATE github_installations SET workspace_id = 2"))
    c, james = m["client"], app_token(m["env"]["data"], "james", "iPhone")
    r = c.post("/v1/workspaces/ws_1/tasks/MB-3/github-issues", json={"repo": REPO}, headers=james)   # CreateGithubIssue
    assert r.status_code == 409 and r.json()["error"]["code"] == "not_connected", r.text
    link(m, "MB-1", ISSUE)
    github_links.sync_once(m["db"])                         # can't read it: noted as unseen
    _do(m, lambda conn: conn.execute("UPDATE github_issue_links SET seen = 'open', state = 'open'"))
    _do(m, lambda conn: projects.move(conn, projects.item(conn, 1, "MB-1"), "done", None))
    github_links.sync_once(m["db"])
    assert fake.calls == []
    pending = _do(m, lambda conn: conn.execute("SELECT error FROM mirror_pending WHERE tool = 'github_link'").fetchall())
    assert len(pending) == 1 and "isn't installed" in pending[0]["error"]
