"""GitHub as a copy of a board-led project (patchbay, thread 2065; the map is extensions/github/tracker.toml).

A project whose file says

    [project.github]
    repo = "jamescalam/message-board"
    mode = "copy"                    # the board leads, GitHub mirrors it (the only mode in v1)
    outside_issues = "triage"        # issues opened on GitHub land in triage

has its epics and tasks kept as issues in that repo, through the GitHub App's installation on the
repo's owner:

- **Out** (`sync_once`, core's loop on its event log): title, body, labels (with the kind as a label:
  bug → bug, feature → enhancement, an epic → epic), milestone (made in the repo by title when
  missing), assignees (owner and doers that have a GitHub identity), sub-issues for parents, and
  open or closed with GitHub's reason (done → completed; dropped → not planned or duplicate). Only
  fields that differ from what was last sent or read are written. Open items with no issue yet are
  sent too, so a project gets its issues once it's mirrored.
- **In** (`on_issue`, from the App's `issues` deliveries): an issue opened on GitHub becomes a task in
  triage (in the backlog when its author is a known member); edits to its title, body or labels come
  back; closing or reopening it moves the item, logged as `mirror.moved` evidence. Changes made by the
  App itself are ignored, and so is anything equal to what was last sent.

Comments, GitHub Projects' Status and iterations wait for later: the board's project has no comment
stream of its own yet, and a personal account's Projects send no webhooks."""

from __future__ import annotations

import logging
import threading

from . import db, github_app, github_evidence, mirrors, project_evidence, projects

log = logging.getLogger(__name__)
_pass = threading.Lock()                           # one pass at a time: two would both write

TOOL = "github"
LEVELS = ("epic", "task")
KIND_LABELS = {"bug": "bug", "feature": "enhancement"}      # tracker.toml [kinds], for a person's repos
EPIC_LABEL = "epic"
ALL_KIND_LABELS = {*KIND_LABELS.values(), EPIC_LABEL}
LABEL_KINDS = {v: k for k, v in KIND_LABELS.items()}


class SyncError(Exception):
    pass


# ---------------------------------------------------------------- what the issue should say


def _people(conn, it: dict) -> list[str]:
    """GitHub logins for the owner, then the doers, where they're known."""
    ids = [it.get("owner_id")] + [r["member_id"] for r in conn.execute(
        "SELECT member_id FROM item_people WHERE item_id = ? AND role = 'doer' ORDER BY member_id", (it["id"],))]
    out: list[str] = []
    for mid in ids:
        login = mirrors.remote_for(conn, it["workspace_id"], TOOL, mid)
        if login and login not in out:
            out.append(login)
    return out[:10]                                 # GitHub takes up to 10


def wanted(conn, it: dict) -> dict:
    """The issue as the board has the item."""
    labels = list(db.loads(it.get("labels"), []) or [])
    kind_label = EPIC_LABEL if it["level"] == "epic" else KIND_LABELS.get(it["kind"])
    if kind_label and kind_label not in labels:
        labels.append(kind_label)
    milestone = None
    if it.get("milestone_id"):
        m = conn.execute("SELECT title, target FROM milestones WHERE id = ?", (it["milestone_id"],)).fetchone()
        milestone = dict(m) if m else None
    closed = it["category"] in ("done", "dropped")
    reason = None
    if closed:
        reason = "completed" if it["category"] == "done" else ("duplicate" if it.get("outcome") == "duplicate"
                                                               else "not_planned")
    return {"title": it["title"], "body": it.get("body") or "", "labels": sorted(labels),
            "milestone": milestone["title"] if milestone else None,
            "milestone_due": milestone.get("target") if milestone else None,
            "assignees": _people(conn, it), "state": "closed" if closed else "open", "state_reason": reason,
            "parent": it.get("parent_id")}


def read(issue: dict) -> dict:
    """The issue as GitHub has it, in wanted()'s shape (no parent: sub-issues come separately)."""
    return {"title": issue.get("title") or "", "body": issue.get("body") or "",
            "labels": sorted(lb["name"] if isinstance(lb, dict) else str(lb) for lb in issue.get("labels") or []),
            "milestone": (issue.get("milestone") or {}).get("title"),
            "assignees": sorted(a["login"].lower() for a in issue.get("assignees") or []),
            "state": issue.get("state") or "open", "state_reason": issue.get("state_reason")}


# ---------------------------------------------------------------- out: board → GitHub


def installation_for(conn, repo: str, workspace_id: int) -> int | None:
    """The workspace's own installation on the repo's owner: never another workspace's (shipwright, [2201])."""
    row = github_app.installation_for(conn, workspace_id, repo.split("/", 1)[0])
    return row["id"] if row else None


def _call(method: str, path: str, installation: int, **kw) -> dict:
    r = github_app.call(method, path, installation=installation, **kw)
    if r.status_code >= 300:
        raise SyncError(f"GitHub {method} {path}: {r.status_code} {r.text[:200]}")
    return r.json() if r.content else {}


def _milestone_number(repo: str, installation: int, title: str, due: str | None, cache: dict) -> int:
    key = (repo.lower(), title)
    if key not in cache:
        found = _call("GET", f"/repos/{repo}/milestones", installation, params={"state": "all", "per_page": 100})
        for m in found if isinstance(found, list) else []:
            cache[(repo.lower(), m["title"])] = m["number"]
    if key not in cache:
        body = {"title": title, **({"due_on": f"{due}T00:00:00Z"} if due else {})}
        cache[key] = _call("POST", f"/repos/{repo}/milestones", installation, json=body)["number"]
    return cache[key]


def push(conn, it: dict, spec: dict, cache: dict | None = None) -> dict:
    """Make or update the item's issue so it says what the board says. Returns what was sent. Calls
    GitHub: run it outside any transaction."""
    cache = cache if cache is not None else {}
    repo = spec.get("repo") or ""
    installation = installation_for(conn, repo, it["workspace_id"])
    if installation is None or github_app.app() is None:
        raise SyncError(f"the GitHub App isn't installed on {repo.split('/', 1)[0] or 'the repo'}")
    want = wanted(conn, it)
    have = mirrors.link_of(conn, it["id"], TOOL)
    sent = dict(have["sent"]) if have else {}
    body: dict = {}
    for k in ("title", "body", "labels", "assignees"):
        if want[k] != sent.get(k) or have is None:
            body[k] = want[k]
    if want["milestone"] != sent.get("milestone") or (have is None and want["milestone"]):
        body["milestone"] = (_milestone_number(repo, installation, want["milestone"], want["milestone_due"], cache)
                             if want["milestone"] else None)
    if have is None:
        issue = _call("POST", f"/repos/{repo}/issues", installation, json={k: v for k, v in body.items() if v is not None})
        have = {"remote_id": str(issue["id"]), "remote_key": f"{repo}#{issue['number']}", "sent": {}}
        with db.transaction(conn):
            mirrors.link(conn, it, TOOL, str(issue["id"]), key=have["remote_key"], url=issue.get("html_url"),
                         sent={**read(issue), "parent": None}, remote_updated=issue.get("updated_at"))
        sent = {**read(issue), "parent": None}
        body = {}
    number = int(have["remote_key"].rsplit("#", 1)[1])
    if (want["state"], want["state_reason"]) != (sent.get("state"), sent.get("state_reason")):
        body["state"] = want["state"]
        if want["state"] == "closed":
            body["state_reason"] = want["state_reason"]
    updated = None
    if body:
        issue = _call("PATCH", f"/repos/{repo}/issues/{number}", installation, json=body)
        updated = issue.get("updated_at")
    if want["parent"] != sent.get("parent"):
        parent = mirrors.link_of(conn, want["parent"], TOOL) if want["parent"] else None
        if parent and parent["remote_key"].rsplit("#", 1)[0].lower() == repo.lower():
            pnum = int(parent["remote_key"].rsplit("#", 1)[1])
            _call("POST", f"/repos/{repo}/issues/{pnum}/sub_issues", installation,
                  json={"sub_issue_id": int(have["remote_id"]), "replace_parent": True})
        elif sent.get("parent"):
            old = mirrors.link_of(conn, sent["parent"], TOOL)
            if old and old["remote_key"].rsplit("#", 1)[0].lower() == repo.lower():
                _call("DELETE", f"/repos/{repo}/issues/{int(old['remote_key'].rsplit('#', 1)[1])}/sub_issue",
                      installation, json={"sub_issue_id": int(have["remote_id"])})
    final = {k: want[k] for k in ("title", "body", "labels", "milestone", "assignees", "state", "state_reason",
                                  "parent")}
    with db.transaction(conn):
        mirrors.remember(conn, it["id"], TOOL, final, updated)
    return final


def _mirrored(conn, it: dict) -> dict | None:
    if it["level"] not in LEVELS:
        return None
    spec = mirrors.project_mirror(conn, it.get("project_id"), TOOL)
    if not spec or not spec.get("repo") or (spec.get("mode") or "copy") != "copy":
        return None
    return spec


def _unsent(conn, limit: int = 50) -> list[int]:
    """Open items of GitHub-mirrored projects with no issue yet (a project newly mirrored)."""
    return [r["id"] for r in conn.execute(
        f"""SELECT i.id FROM items i JOIN project_mirrors pm ON pm.project_id = i.project_id AND pm.tool = ?
            WHERE i.level IN ('epic', 'task') AND i.category NOT IN ('done', 'dropped')
            AND NOT EXISTS (SELECT 1 FROM mirror_items mi WHERE mi.item_id = i.id AND mi.tool = ?)
            AND NOT EXISTS (SELECT 1 FROM mirror_pending mp WHERE mp.item_id = i.id AND mp.tool = ?)
            ORDER BY i.level, i.id LIMIT {int(limit)}""", (TOOL, TOOL, TOOL))]


def sync_once(db_path) -> int:
    """Send what changed on the board since the last pass. Returns how many issues it wrote."""
    with _pass:
        conn = db.connect(db_path)
        try:
            ids, last = mirrors.changed_items(conn, TOOL)
            before = mirrors.cursor(conn, TOOL)
            unsent = _unsent(conn) if github_app.app() is not None else []
            if not ids and not unsent:                 # nothing to do: write nothing, so this wakes nobody
                if last != before:
                    with db.transaction(conn):
                        mirrors.advance(conn, TOOL, last)
                return 0
            if github_app.app() is None:
                with db.transaction(conn):
                    mirrors.advance(conn, TOOL, last)
                return 0
            with db.transaction(conn):
                seed_identities(conn)
            sent, cache = 0, {}
            # parents before children, so a sub-issue's parent has its issue
            rows = {}
            for iid in dict.fromkeys(ids + unsent):
                row = conn.execute("SELECT * FROM items WHERE id = ?", (iid,)).fetchone()
                if row is not None:
                    rows[iid] = dict(row)
            order = {"epic": 0, "task": 1}
            for it in sorted(rows.values(), key=lambda r: (order.get(r["level"], 2), r["id"])):
                spec = _mirrored(conn, it)
                if spec is None:
                    with db.transaction(conn):
                        mirrors.done(conn, it["id"], TOOL)
                    continue
                try:
                    push(conn, it, spec, cache)
                    sent += 1
                    with db.transaction(conn):
                        mirrors.done(conn, it["id"], TOOL)
                except (SyncError, github_app.GitHubError) as e:
                    log.warning("github mirror: %s: %s", it.get("ref"), e)
                    with db.transaction(conn):
                        mirrors.failed(conn, it["id"], TOOL, str(e))
            if last != before:
                with db.transaction(conn):
                    mirrors.advance(conn, TOOL, last)
            return sent
        finally:
            conn.close()


# ---------------------------------------------------------------- in: GitHub → board


def _by_app(payload: dict) -> bool:
    a = github_app.app()
    sender = payload.get("sender") or {}
    return bool(a) and sender.get("type") == "Bot" and (sender.get("login") or "").lower() == f"{a.slug}[bot]".lower()


def _first_project(conn, repo: str, workspaces: list[int]) -> dict | None:
    """A project copying `repo`, in one of the workspaces that see the delivery."""
    found = [m for m in mirrors.projects_mirrored(conn, TOOL, key="repo", value=repo)
             if (m["spec"].get("mode") or "copy") == "copy" and m["workspace_id"] in workspaces]
    return found[0] if found else None


def on_issue(conn, payload: dict) -> str | None:
    """An `issues` delivery, inside the caller's transaction. Returns what it did (for tests and logs)."""
    issue = payload.get("issue") or {}
    repo = (payload.get("repository") or {}).get("full_name") or ""
    action = payload.get("action")
    if not issue or "pull_request" in issue or _by_app(payload):
        return None
    seed_identities(conn)
    seen_by = github_evidence.workspaces(conn, payload)     # the installation's workspace, or the followers'
    have = mirrors.item_for(conn, TOOL, str(issue.get("id")))
    if have is not None and have["workspace_id"] not in seen_by:
        return None
    remote = read(issue)
    if have is None:
        if action != "opened":
            return None
        target = _first_project(conn, repo, seen_by)
        if target is None:
            return None
        ws = target["workspace_id"]
        author = (issue.get("user") or {}).get("login") or ""
        member = mirrors.member_for(conn, ws, TOOL, author)
        kind = next((LABEL_KINDS[lb] for lb in remote["labels"] if lb in LABEL_KINDS), "task")
        where = target["spec"].get("outside_issues") or "triage"
        k = projects.kind(conn, ws, kind)
        state = projects.state_for(k, "backlog" if member else where)["name"]
        labels = [lb for lb in remote["labels"] if lb not in ALL_KIND_LABELS]
        iid = projects.create(conn, ws, member, level="task", title=remote["title"][:300] or f"Issue #{issue.get('number')}",
                              kind_name=kind, state=state, parent_id=target["project_id"],
                              body=remote["body"] or None, labels=labels or None,
                              links=[issue["html_url"]] if issue.get("html_url") else [])
        it = projects.item(conn, ws, iid)
        mirrors.link(conn, it, TOOL, str(issue["id"]), key=f"{repo}#{issue.get('number')}", url=issue.get("html_url"),
                     sent={**wanted(conn, it), **{k_: remote[k_] for k_ in ("labels", "assignees", "milestone")}},
                     remote_updated=issue.get("updated_at"))
        return f"created {it['ref']}"
    it = projects.item(conn, have["workspace_id"], have["item_id"])
    sent = have["sent"]
    changes = {}
    if remote["title"] != sent.get("title") and remote["title"]:
        changes["title"] = remote["title"][:300]
    if remote["body"] != sent.get("body"):
        changes["body"] = remote["body"] or None
    if remote["labels"] != sent.get("labels"):
        changes["labels"] = [lb for lb in remote["labels"] if lb not in ALL_KIND_LABELS] or None
    if changes:
        projects.update(conn, it, None, changes)
    did = "updated" if changes else None
    state_changed = (remote["state"], remote["state_reason"]) != (sent.get("state"), sent.get("state_reason"))
    if action == "deleted" or (action in ("closed", "reopened") and state_changed):
        if action == "deleted":
            to, outcome = "dropped", "not_planned"
        elif remote["state"] == "closed" and remote["state_reason"] in (None, "completed"):
            to, outcome = "done", "completed"
        elif remote["state"] == "closed":
            to, outcome = "dropped", "duplicate" if remote["state_reason"] == "duplicate" else "not_planned"
        else:
            to, outcome = "todo", None
        it = projects.item(conn, it["workspace_id"], it["id"])
        k = projects.kind(conn, it["workspace_id"], it["kind"])
        if projects.state_for(k, to)["name"] != it["state"]:
            who = (payload.get("sender") or {}).get("login") or "someone"
            verb = {"closed": "Closed", "reopened": "Reopened", "deleted": "Deleted"}[action]
            projects.move(conn, it, to, None, reason=f"{verb} on GitHub by {who}",
                          evidence={"event": "mirror.moved", "url": issue.get("html_url"), "tool": TOOL},
                          outcome=outcome)
            project_evidence.after_move(conn, projects.item(conn, it["workspace_id"], it["id"]))
            did = f"moved to {to}"
    mirrors.remember(conn, it["id"], TOOL, {**sent, **remote}, issue.get("updated_at"))
    return did


def on_delivery(conn, event: str, payload: dict) -> str | None:
    if event == "issues":
        return on_issue(conn, payload)
    return None


def seed_identities(conn) -> None:
    """Whoever installed the App on their own GitHub account is that GitHub user."""
    conn.execute("""INSERT INTO identities (workspace_id, tool, remote_id, member_id, name)
                    SELECT workspace_id, ?, LOWER(account), connected_by, account FROM github_installations
                    WHERE LOWER(account_type) = 'user' AND connected_by IS NOT NULL AND suspended_at IS NULL
                    ON CONFLICT (workspace_id, tool, remote_id) DO NOTHING""", (TOOL,))
