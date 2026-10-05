"""Tasks linked to GitHub issues, in any project, board-only ones too (James, thread 2065 [2188];
shipwright's shape [2190]).

A task follows an issue when the issue's URL is in its `links` (the apps, `update_item`, the file), or
when the issue links itself: an issue whose title names a task (MB-14), or whose body says "Fixes MB-14",
is added to that task's links. From then on:

Linking moves nothing: the issue's state and the task's are noted as they are then, and from then on a
change on either side goes to the other.

- **GitHub → board:** closed as completed, the task is done; closed as not planned (or a duplicate),
  dropped; reopened, back to todo. Each is a logged move ("Closed on GitHub by @x") with
  `mirror.moved` evidence, and `after_move` for its parent.
- **Board → GitHub:** the task done or dropped closes the issue with that reason; reopened, it reopens
  the issue. Nothing else is written: titles, bodies and the rest of the project stay on the board
  (MB is board-only, [2187]).
- **Open on GitHub** (`open_issue`): makes the issue for one task in its project's repo and links it.

`github_issue_links` keeps each link and the issue's state as last seen or sent, so neither side's
change comes back as a change. Tasks of projects mirrored as a whole (`mode = "copy"`, github_mirror.py)
are left to the mirror. Everything that writes to GitHub needs the App installed on the repo's owner."""

from __future__ import annotations

import logging
import threading
import re

from . import db, github, github_app, github_evidence, github_mirror, mirrors, project_evidence, projects
from ..projects import evidence as ev

log = logging.getLogger(__name__)
_pass = threading.Lock()                           # one pass at a time: two would both write

TOOL = "github_link"                               # its cursor and retries in mirrors.py's tables
ISSUE_URL = re.compile(r"^https?://github\.com/([A-Za-z0-9-]{1,39}/[A-Za-z0-9._-]{1,100})/issues/([0-9]{1,9})"
                       r"(?:[/#?].*)?$", re.I)
CLOSED = ("done", "dropped")
WRITERS = ("OWNER", "MEMBER", "COLLABORATOR")      # authors whose "Fixes MB-14" links an issue

SCHEMA = """
CREATE TABLE IF NOT EXISTS github_issue_links (  -- a task following a GitHub issue (github_links.py)
    item_id INTEGER NOT NULL,
    workspace_id INTEGER NOT NULL,
    repo TEXT NOT NULL,                          -- owner/name, in lowercase
    number INTEGER NOT NULL,
    url TEXT NOT NULL,                           -- as the task's links have it
    state TEXT,                                  -- the issue: open | closed, as last seen or sent (none: not yet)
    state_reason TEXT,
    seen TEXT,                                   -- the task as of then: open | closed:completed | closed:not_planned…
    PRIMARY KEY (item_id, repo, number)
);
CREATE INDEX IF NOT EXISTS github_issue_links_issue ON github_issue_links(repo, number);
"""


def migrate(db_path) -> None:
    """SQLite's table (Postgres has it in pg.SCHEMA)."""
    conn = db.connect(db_path)
    try:
        if not db.is_postgres(conn):
            conn.executescript(SCHEMA)
    finally:
        conn.close()


def issue_of(url: str | None) -> tuple[str, int] | None:
    m = ISSUE_URL.match(url or "")
    return (m.group(1).lower(), int(m.group(2))) if m else None


def wanted(it: dict) -> tuple[str, str | None]:
    """The issue's state as the task has it."""
    if it["category"] == "done":
        return "closed", "completed"
    if it["category"] == "dropped":
        return "closed", "duplicate" if it.get("outcome") == "duplicate" else "not_planned"
    return "open", None


def _mark(state: str, reason: str | None) -> str:
    return f"closed:{reason or 'completed'}" if state == "closed" else "open"


def _copied(conn, it: dict) -> bool:
    """Its whole project is mirrored to GitHub (github_mirror.py handles it)."""
    spec = mirrors.project_mirror(conn, it.get("project_id"), "github")
    return bool(spec and spec.get("repo") and (spec.get("mode") or "copy") == "copy")


def refresh(conn, it: dict) -> list[dict]:
    """The task's links to issues, as its `links` now have them (rows for new ones, none for removed)."""
    urls = [r["url"] for r in conn.execute("SELECT url FROM item_links WHERE item_id = ? AND kind = 'link'",
                                           (it["id"],))]
    found = {issue_of(u): u for u in urls if issue_of(u)}
    have = {(r["repo"], r["number"]): dict(r) for r in conn.execute(
        "SELECT * FROM github_issue_links WHERE item_id = ?", (it["id"],))}
    for key in set(have) - set(found):
        conn.execute("DELETE FROM github_issue_links WHERE item_id = ? AND repo = ? AND number = ?",
                     (it["id"], *key))
    for key, url in found.items():
        if key not in have:
            conn.execute("""INSERT INTO github_issue_links (item_id, workspace_id, repo, number, url)
                            VALUES (?, ?, ?, ?, ?) ON CONFLICT DO NOTHING""", (it["id"], it["workspace_id"], *key, url))
    return [dict(r) for r in conn.execute("SELECT * FROM github_issue_links WHERE item_id = ?", (it["id"],))]


def _remember(conn, row: dict, state: str, reason: str | None, task: dict) -> None:
    """The issue's state, and the task's, as they are now on both sides."""
    conn.execute("""UPDATE github_issue_links SET state = ?, state_reason = ?, seen = ? WHERE item_id = ? AND repo = ?
                    AND number = ?""", (state, reason if state == "closed" else None, _mark(*wanted(task)),
                                        row["item_id"], row["repo"], row["number"]))


# ---------------------------------------------------------------- board → GitHub


def sync_once(db_path) -> int:
    """Tasks whose state or links changed since the last pass: their linked issues opened or closed to
    match. A new link is only noted (both sides as they are). Returns how many issues it wrote."""
    with _pass:
        conn = db.connect(db_path)
        try:
            ids, last = mirrors.changed_items(conn, TOOL)
            before = mirrors.cursor(conn, TOOL)
            if not ids:
                if last != before:
                    with db.transaction(conn):
                        mirrors.advance(conn, TOOL, last)
                return 0
            written = 0
            for iid in ids:
                row = conn.execute("SELECT * FROM items WHERE id = ?", (iid,)).fetchone()
                if row is None or _copied(conn, dict(row)):
                    with db.transaction(conn):
                        mirrors.done(conn, iid, TOOL)
                    continue
                try:
                    written += _sync_item(conn, dict(row))
                    with db.transaction(conn):
                        mirrors.done(conn, iid, TOOL)
                except (github_mirror.SyncError, github_app.GitHubError) as e:
                    log.warning("github links: %s: %s", row["ref"], e)
                    with db.transaction(conn):
                        mirrors.failed(conn, iid, TOOL, str(e))
            if last != before:
                with db.transaction(conn):
                    mirrors.advance(conn, TOOL, last)
            return written
        finally:
            conn.close()


def _sync_item(conn, it: dict) -> int:
    with db.transaction(conn):
        rows = refresh(conn, it)
    written = 0
    for row in rows:
        installation = github_mirror.installation_for(conn, row["repo"], it["workspace_id"])
        if installation is None or github_app.app() is None:
            if row["seen"] is None:
                continue                            # noted once the App can read it
            raise github_mirror.SyncError(f"the GitHub App isn't installed on {row['repo'].split('/')[0]}")
        path = f"/repos/{row['repo']}/issues/{row['number']}"
        task = projects.item(conn, it["workspace_id"], it["id"])
        if row["seen"] is None:                     # newly linked: note both sides as they are, move nothing
            issue = github_mirror._call("GET", path, installation)
            with db.transaction(conn):
                _remember(conn, row, issue.get("state") or "open", issue.get("state_reason"), task)
            continue
        state, reason = wanted(task)
        if _mark(state, reason) == row["seen"]:
            continue                                # the task hasn't moved since: nothing to send
        if _mark(state, reason) != _mark(row["state"] or "open", row["state_reason"]):
            github_mirror._call("PATCH", path, installation,
                                json={"state": state, **({"state_reason": reason} if state == "closed" else {})})
            written += 1
        with db.transaction(conn):
            _remember(conn, row, state, reason, task)
    return written


def open_issue(conn, it: dict, repo: str | None = None) -> dict:
    """Make the GitHub issue for one task, in `repo` or its project's, and link it. Outside a
    transaction (it calls GitHub). Returns {url, number, repo}."""
    repo = (repo or repo_for(conn, it) or "").strip()
    if not github.REPO.match(repo):
        raise github_mirror.SyncError("which repo? give one (owner/name), or put the repo in the project's links")
    installation = github_mirror.installation_for(conn, repo, it["workspace_id"])
    if installation is None or github_app.app() is None:
        raise github_mirror.SyncError(f"the GitHub App isn't installed on {repo.split('/')[0]}")
    body = (it.get("body") or "").strip()
    note = f"From {it['ref']} on the Message Board." if it.get("ref") else ""
    issue = github_mirror._call("POST", f"/repos/{repo}/issues", installation, json={
        "title": it["title"], "body": f"{body}\n\n{note}".strip()})
    url = issue["html_url"]
    with db.transaction(conn):
        it = projects.item(conn, it["workspace_id"], it["id"])
        links = [r["url"] for r in conn.execute("SELECT url FROM item_links WHERE item_id = ? AND kind = 'link'",
                                                (it["id"],))]
        projects.update(conn, it, None, {}, relations={"links": [*links, url]})
        for row in refresh(conn, it):
            if (row["repo"], row["number"]) == (repo.lower(), issue["number"]):
                _remember(conn, row, issue.get("state") or "open", None, it)
    return {"url": url, "number": issue["number"], "repo": repo}


def repo_for(conn, it: dict) -> str | None:
    """The repo a project works in: its [project.github] repo, else the first GitHub repo in its links."""
    spec = mirrors.project_mirror(conn, it.get("project_id"), "github")
    if spec and spec.get("repo"):
        return spec["repo"]
    for r in conn.execute("SELECT url FROM item_links WHERE item_id = ? AND kind = 'link' ORDER BY id",
                          (it.get("project_id"),)):
        m = re.match(r"^https?://github\.com/([A-Za-z0-9-]{1,39}/[A-Za-z0-9._-]{1,100})/?$", r["url"] or "", re.I)
        if m:
            return m.group(1)
    return None


# ---------------------------------------------------------------- GitHub → board


def _follow(conn, it: dict, issue: dict, *, who: str | None) -> str | None:
    """Move the task to where the issue is, if it isn't there. Inside the caller's transaction."""
    state, reason = issue.get("state") or "open", issue.get("state_reason")
    if state == "closed":
        to, outcome = ("done", "completed") if reason in (None, "completed") else (
            "dropped", "duplicate" if reason == "duplicate" else "not_planned")
        if it["category"] == to:
            return None
    else:
        if it["category"] not in CLOSED:
            return None
        to, outcome = "todo", None
    k = projects.kind(conn, it["workspace_id"], it["kind"])
    if projects.state_for(k, to)["name"] == it["state"]:
        return None
    why = f"{'Closed' if state == 'closed' else 'Reopened'} on GitHub" + (f" by {who}" if who else "")
    projects.move(conn, it, to, None, reason=why,
                  evidence={"event": "mirror.moved", "url": issue.get("html_url"), "tool": "github"}, outcome=outcome)
    project_evidence.after_move(conn, projects.item(conn, it["workspace_id"], it["id"]))
    return f"moved {it['ref']} to {to}"


def _link_by_refs(conn, payload: dict) -> list[str]:
    """An issue that names a task in its title, or says "Fixes MB-14" in its body, joins that task's links."""
    issue = payload.get("issue") or {}
    url = issue.get("html_url")
    if not url or issue.get("author_association") not in WRITERS:
        return []                                   # only people who can write to the repo (shipwright, [2201])
    added = []
    for ws in github_evidence.workspaces(conn, payload):
        ks = github_evidence.keys(conn, ws)
        if not ks:
            continue
        for r in github_evidence.refs_in([(issue.get("title") or "", True), (issue.get("body") or "", False)], ks):
            if not r.closes:
                continue
            try:
                it = projects.item(conn, ws, r.ref)
            except LookupError:
                continue
            if it["level"] != "task" or _copied(conn, it):
                continue
            links = [x["url"] for x in conn.execute("SELECT url FROM item_links WHERE item_id = ? AND kind = 'link'",
                                                    (it["id"],))]
            if any(issue_of(u) == issue_of(url) for u in links):
                continue
            projects.update(conn, it, None, {}, relations={"links": [*links, url]})
            it = projects.item(conn, ws, it["id"])
            for row in refresh(conn, it):
                if (row["repo"], row["number"]) == issue_of(url):
                    _remember(conn, row, issue.get("state") or "open", issue.get("state_reason"), it)
            added.append(it["ref"])
    return added


def on_issue(conn, payload: dict) -> str | None:
    """An `issues` delivery for an issue that isn't a mirrored copy, inside the caller's transaction."""
    issue = payload.get("issue") or {}
    key = issue_of(issue.get("html_url"))
    if key is None or "pull_request" in issue or github_mirror._by_app(payload):
        return None
    if mirrors.item_for(conn, "github", str(issue.get("id"))) is not None:
        return None                                 # a mirrored copy: github_mirror.py has it
    action = payload.get("action")
    seen_by = github_evidence.workspaces(conn, payload)     # the installation's workspace, or the followers'
    did = []
    if action in ("opened", "edited"):
        did += [f"linked {r}" for r in _link_by_refs(conn, payload)]
    fresh = set()
    for r in conn.execute("""SELECT DISTINCT l.item_id, i.workspace_id FROM item_links l JOIN items i ON i.id = l.item_id
                             WHERE l.kind = 'link' AND LOWER(l.url) LIKE ? AND NOT EXISTS (
                               SELECT 1 FROM github_issue_links g WHERE g.item_id = l.item_id AND g.repo = ?
                               AND g.number = ?)""", (f"https://github.com/{key[0]}/issues/{key[1]}%", *key)):
        if r["workspace_id"] not in seen_by:
            continue
        it = projects.item(conn, r["workspace_id"], r["item_id"])   # linked before the loop noted it
        if it["level"] == "task" and not _copied(conn, it) and any(
                issue_of(u["url"]) == key for u in conn.execute(
                    "SELECT url FROM item_links WHERE item_id = ? AND kind = 'link'", (it["id"],))):
            refresh(conn, it)
            fresh.add(it["id"])
    for row in [dict(r) for r in conn.execute("SELECT * FROM github_issue_links WHERE repo = ? AND number = ?", key)]:
        if action not in ("closed", "reopened", "opened", "edited") or row["workspace_id"] not in seen_by:
            continue
        state, reason = issue.get("state") or "open", issue.get("state_reason")
        try:
            it = projects.item(conn, row["workspace_id"], row["item_id"])
        except LookupError:
            continue
        changed = row["item_id"] in fresh or (
            row["seen"] is not None and _mark(state, reason) != _mark(row["state"] or "open", row["state_reason"]))
        if action in ("closed", "reopened") and changed:
            who = (payload.get("sender") or {}).get("login")
            if (moved := _follow(conn, it, issue, who=who)):
                did.append(moved)
            it = projects.item(conn, row["workspace_id"], row["item_id"])
        _remember(conn, row, state, reason, it)
    return "; ".join(did) or None
