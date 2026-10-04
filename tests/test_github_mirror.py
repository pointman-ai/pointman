"""GitHub as a copy of a board-led project (server/github_mirror.py, thread 2065): the board's epics and
tasks become issues (labels, milestone, sub-issues, open or closed), issues opened on GitHub come in as
tasks in triage, and edits and closes come back, without either side's own write echoing."""

from types import SimpleNamespace

import httpx
import pytest

from messageboard.server import db, github_app, github_mirror, mirrors, projects
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_github import gh  # noqa: F401  (a fixture)

REPO = "jamescalam/message-board"


class FakeGitHub:
    """Issues, milestones and sub-issues of one repo, as GitHub's REST API answers them."""

    def __init__(self):
        self.calls: list[tuple[str, str, dict | None]] = []
        self.issues: dict[int, dict] = {}
        self.milestones: list[dict] = []
        self.parents: dict[int, int] = {}                 # child number → parent number

    def _issue(self, n: int) -> dict:
        i = self.issues[n]
        return {**i, "labels": [{"name": lb} for lb in i["labels"]], "assignees": [{"login": a} for a in i["assignees"]],
                "milestone": next(({"title": m["title"]} for m in self.milestones if m["number"] == i["milestone"]),
                                  None)}

    def __call__(self, method: str, path: str, *, installation=None, token=None, json=None, params=None):
        self.calls.append((method, path, json))
        parts = path.strip("/").split("/")
        if parts[-1] == "milestones":
            if method == "GET":
                return httpx.Response(200, json=self.milestones)
            m = {"number": len(self.milestones) + 1, "title": json["title"], "due_on": json.get("due_on")}
            self.milestones.append(m)
            return httpx.Response(201, json=m)
        if parts[-1] == "issues" and method == "POST":
            n = len(self.issues) + 1
            self.issues[n] = {"id": 1000 + n, "number": n, "title": json["title"], "body": json.get("body") or "",
                              "labels": json.get("labels") or [], "assignees": json.get("assignees") or [],
                              "milestone": json.get("milestone"), "state": "open", "state_reason": None,
                              "html_url": f"https://github.com/{REPO}/issues/{n}", "updated_at": f"t{n}"}
            return httpx.Response(201, json=self._issue(n))
        if parts[-2] == "issues" and method == "PATCH":
            n = int(parts[-1])
            self.issues[n].update({k: v for k, v in json.items()})
            if json.get("state") == "open":
                self.issues[n]["state_reason"] = None
            return httpx.Response(200, json=self._issue(n))
        if parts[-1] == "sub_issues" and method == "POST":
            child = next(n for n, i in self.issues.items() if i["id"] == json["sub_issue_id"])
            self.parents[child] = int(parts[-2])
            return httpx.Response(201, json={})
        return httpx.Response(404, json={"message": "not here"})


@pytest.fixture
def mirrored(gh, monkeypatch):  # noqa: F811
    fake = FakeGitHub()
    monkeypatch.setattr(github_app, "call", fake)
    monkeypatch.setattr(github_app, "app", lambda: SimpleNamespace(slug="pointman-ai", webhook_secret=None))
    dbfile = gh["env"]["app"].state.ctx.db_path
    conn = db.connect(dbfile)
    try:
        james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()["id"]
        with db.transaction(conn):
            conn.execute("""INSERT INTO github_installations (id, workspace_id, account, account_type, connected_by,
                            created_at) VALUES (77, 1, 'jamescalam', 'User', ?, 0)""", (james,))
            mb = projects.create(conn, 1, None, level="project", title="Message Board", key="MB")
            conn.execute("INSERT INTO project_mirrors (project_id, tool, spec) VALUES (?, 'github', ?)",
                         (mb, db.dumps({"repo": REPO, "mode": "copy", "outside_issues": "triage"})))
    finally:
        conn.close()
    return {**gh, "fake": fake, "db": dbfile, "project": mb, "james": james}


def _do(m, fn):
    conn = db.connect(m["db"])
    try:
        with db.transaction(conn):
            return fn(conn)
    finally:
        conn.close()


def _item(m, ref):
    conn = db.connect(m["db"])
    try:
        return projects.item(conn, 1, ref)
    finally:
        conn.close()


def test_the_boards_work_goes_out_as_issues_and_only_changes_are_written(mirrored):
    m, fake = mirrored, mirrored["fake"]

    def make(conn):
        ms = conn.execute("""INSERT INTO milestones (workspace_id, project_id, slug, title, target, created_at)
                             VALUES (1, ?, 'v1', 'Projects v1', '2026-10-31', 0) RETURNING id""",
                          (m["project"],)).fetchone()[0]
        epic = projects.create(conn, 1, None, level="epic", title="Projects in core", parent_id=m["project"])
        projects.create(conn, 1, m["james"], level="task", title="Crash on start", kind_name="bug", parent_id=epic,
                        owner_id=m["james"], milestone_id=ms, body="It crashes", labels=["core"])
    _do(m, make)
    assert github_mirror.sync_once(m["db"]) == 2
    epic, bug = fake.issues[1], fake.issues[2]
    assert (epic["title"], epic["labels"]) == ("Projects in core", ["epic"])
    assert (bug["title"], sorted(bug["labels"]), bug["assignees"], bug["body"]) == (
        "Crash on start", ["bug", "core"], ["jamescalam"], "It crashes")      # the installer is james
    assert fake.milestones[0]["title"] == "Projects v1" and bug["milestone"] == 1
    assert fake.parents == {2: 1}                                                # a sub-issue of its epic
    assert _item(m, "MB-2")["ref"] and len(fake.calls) > 0

    asked = len(fake.calls)
    assert github_mirror.sync_once(m["db"]) == 0 and len(fake.calls) == asked   # nothing changed, nothing sent

    _do(m, lambda conn: projects.move(conn, projects.item(conn, 1, "MB-2"), "done", m["james"]))
    github_mirror.sync_once(m["db"])
    assert (fake.issues[2]["state"], fake.issues[2]["state_reason"]) == ("closed", "completed")
    patch = [c for c in fake.calls[asked:] if c[0] == "PATCH"]
    assert patch == [("PATCH", f"/repos/{REPO}/issues/2", {"state": "closed", "state_reason": "completed"})]


def test_an_issue_opened_on_github_lands_in_triage_and_its_life_comes_back(mirrored):
    m, send, fake = mirrored, mirrored["send"], mirrored["fake"]
    issue = {"id": 5005, "number": 55, "title": "Docs typo", "body": "On the API page", "labels": [{"name": "bug"}],
             "assignees": [], "state": "open", "state_reason": None, "user": {"login": "someone"},
             "html_url": f"https://github.com/{REPO}/issues/55", "updated_at": "u1"}
    send("issues", {"action": "opened", "issue": issue, "sender": {"login": "someone", "type": "User"}})
    link = _do(m, lambda conn: mirrors.item_for(conn, "github", "5005"))
    it = _item(m, link["item_id"])
    assert (it["title"], it["kind"], it["category"], it["body"]) == ("Docs typo", "bug", "triage", "On the API page")

    send("issues", {"action": "edited", "issue": {**issue, "title": "Docs typo on the API page"},
                    "sender": {"login": "someone", "type": "User"}})
    assert _item(m, it["id"])["title"] == "Docs typo on the API page"
    asked = len(fake.calls)
    github_mirror.sync_once(m["db"])
    assert [c for c in fake.calls[asked:] if c[0] in ("PATCH", "POST")] == []   # GitHub's own edit isn't sent back

    send("issues", {"action": "closed", "issue": {**issue, "title": "Docs typo on the API page", "state": "closed",
                                                 "state_reason": "not_planned"},
                    "sender": {"login": "jamescalam", "type": "User"}})
    it = _item(m, it["id"])
    assert (it["category"], it["outcome"]) == ("dropped", "not_planned")
    conn = db.connect(m["db"])
    try:
        reason = conn.execute("SELECT reason FROM item_moves WHERE item_id = ? ORDER BY id DESC", (it["id"],)).fetchone()
    finally:
        conn.close()
    assert reason["reason"] == "Closed on GitHub by jamescalam"


def test_the_apps_own_changes_and_unmirrored_repos_are_ignored(mirrored):
    m, send = mirrored, mirrored["send"]
    issue = {"id": 6006, "number": 66, "title": "From the App", "body": "", "labels": [], "assignees": [],
             "state": "open", "state_reason": None, "user": {"login": "pointman-ai[bot]"},
             "html_url": f"https://github.com/{REPO}/issues/66"}
    send("issues", {"action": "opened", "issue": issue, "sender": {"login": "pointman-ai[bot]", "type": "Bot"}})
    assert _do(m, lambda conn: mirrors.item_for(conn, "github", "6006")) is None
    other = {**issue, "id": 7007, "user": {"login": "x"}}
    send("issues", {"action": "opened", "issue": other, "sender": {"login": "x", "type": "User"},
                    "repository": {"full_name": "someone/else", "default_branch": "main"}})
    assert _do(m, lambda conn: mirrors.item_for(conn, "github", "7007")) is None


def test_without_the_app_installed_items_wait_and_retry(mirrored, monkeypatch):
    m = mirrored
    _do(m, lambda conn: conn.execute("UPDATE github_installations SET suspended_at = 1"))
    _do(m, lambda conn: projects.create(conn, 1, None, level="task", title="Waits", parent_id=m["project"]))
    assert github_mirror.sync_once(m["db"]) == 0
    pending = _do(m, lambda conn: conn.execute("SELECT tries, error FROM mirror_pending").fetchall())
    assert len(pending) == 1 and "isn't installed" in pending[0]["error"]
