"""GitHub, connected to core (docs/dev/extensions.md, the `service` kind): GitHub's webhooks post a
followed repo's PRs, reviews, CI, issues, pushes and releases into the channel that follows it.

- **Signed:** a delivery counts only with a valid `X-Hub-Signature-256` (HMAC-SHA256 of the body
  with a repo webhook's secret, MB_GITHUB_WEBHOOK_SECRET, or the GitHub App's: github_app.py),
  checked in constant time. Without either, core isn't connected and refuses every delivery.
- **The App's** deliveries carry their installation, and post only in channels of workspaces that
  connected it; a repo webhook's post wherever its repo is followed.
- **Once:** each delivery id is kept a week, so GitHub's retries never post twice.
- **Threads:** each PR and issue gets its own thread in the following channel (`#42 Title`), and
  its reviews, comments, CI and merge go there. Pushes to the default branch, and CI on it, go to
  one thread per repo and branch; releases to one per repo.
- **Quiet:** edits, labels, new commits on a PR and passing CI are left out; CI that passes after
  failing says so. Text from GitHub never @mentions anyone on the board.
"""

from __future__ import annotations

import hashlib
import hmac
import re
from dataclasses import dataclass, field

from ..env import env
from . import board, db

HANDLE = "github"
DESCRIPTION = ("GitHub: PRs, reviews, CI, issues and releases from the repos a channel follows. "
               "Not an agent: mentioning it does nothing.")
REPO = re.compile(r"^[A-Za-z0-9-]{1,39}/[A-Za-z0-9._-]{1,100}$")
KEEP_DELIVERIES = 7 * 86400
FAILED = {"failure", "timed_out", "startup_failure"}

SCHEMA = """
CREATE TABLE IF NOT EXISTS github_follows (     -- repos a channel follows (github.py)
    id INTEGER PRIMARY KEY,
    workspace_id INTEGER NOT NULL DEFAULT 1,
    repo TEXT NOT NULL COLLATE NOCASE,          -- owner/name
    channel_id INTEGER NOT NULL REFERENCES channels(id),
    created_by INTEGER REFERENCES members(id),
    created_at REAL NOT NULL,
    UNIQUE (repo, channel_id)
);
CREATE INDEX IF NOT EXISTS github_follows_repo ON github_follows(repo);
CREATE TABLE IF NOT EXISTS github_deliveries (  -- handled already: GitHub retries never post twice
    id TEXT PRIMARY KEY,
    at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS github_ci (           -- each workflow's last result per branch, to say "passing again"
    key TEXT PRIMARY KEY,
    conclusion TEXT NOT NULL,
    at REAL NOT NULL
);
"""


def migrate(db_path) -> None:
    """SQLite's tables (Postgres has them in pg.SCHEMA, where a repo is matched by LOWER(repo))."""
    conn = db.connect(db_path)
    try:
        if not db.is_postgres(conn):
            conn.executescript(SCHEMA)
    finally:
        conn.close()


def webhook_secret() -> str | None:
    """MB_GITHUB_WEBHOOK_SECRET, from core's environment only: core never makes or writes one
    itself (how it's made is James's call). The same value goes in the repo's webhook."""
    return env("GITHUB_WEBHOOK_SECRET") or None


def verify(secret: str, body: bytes, signature: str | None) -> bool:
    if not secret or not signature or not signature.startswith("sha256="):
        return False
    expected = "sha256=" + hmac.new(secret.encode(), body, hashlib.sha256).hexdigest()
    return hmac.compare_digest(expected, signature)


# ---------------------------------------------------------------- what an event says

@dataclass
class Post:
    series: str                 # the thread it belongs in, made the first time
    title: str                  # that thread's title
    text: str
    opener: str = ""            # the thread's first post, when this event isn't the one that opens it
    opens: bool = False         # this event's text is the thread's first post
    meta: dict = field(default_factory=dict)


def quiet(text: str | None) -> str:
    """Text from GitHub, made safe to post: no @mentions (a word joiner after each @), no runaway
    length."""
    return re.sub(r"@(?=\w)", "@⁠", text or "")


def excerpt(text: str | None, limit: int = 400) -> str:
    text = re.sub(r"<!--.*?-->", "", text or "", flags=re.S).strip()
    if not text:
        return ""
    if len(text) > limit:
        text = text[:limit].rsplit(" ", 1)[0] + "…"
    return "\n\n" + "\n".join("> " + line for line in quiet(text).splitlines())


def _who(user: dict | None) -> str:
    return quiet((user or {}).get("login") or "someone")


def _thread_of(repo: str, item: dict, kind: str) -> tuple[str, str, str]:
    n, title = item["number"], quiet(item.get("title") or "")
    series = f"github:{repo}#{n}"
    head = f"#{n} {title}"[:120]
    opener = f"**{kind} #{n}** by {_who(item.get('user'))}: {item.get('html_url')}"
    return series, head, opener


def render(event: str, payload: dict) -> list[Post]:
    """What a delivery posts, before CI's "passing again" (which needs the last result)."""
    repo = payload.get("repository", {}).get("full_name", "")
    action = payload.get("action")
    sender = _who(payload.get("sender"))
    if event == "pull_request":
        pr = payload["pull_request"]
        series, title, opener = _thread_of(repo, pr, "PR")
        draft = "Draft PR" if pr.get("draft") else "PR"
        if action == "opened":
            text = f"**{draft} opened** by {_who(pr.get('user'))}: {pr['html_url']}{excerpt(pr.get('body'))}"
            return [Post(series, title, text, opens=True, meta={"url": pr["html_url"]})]
        if action == "closed" and pr.get("merged"):
            by = _who(pr.get("merged_by")) if pr.get("merged_by") else sender
            return [Post(series, title, f"**Merged** by {by} into `{pr['base']['ref']}`", opener)]
        says = {"closed": f"**Closed** by {sender}, not merged", "reopened": f"**Reopened** by {sender}",
                "ready_for_review": f"**Ready for review** ({sender})"}.get(action)
        return [Post(series, title, says, opener)] if says else []
    if event == "pull_request_review" and action == "submitted":
        review, pr = payload["review"], payload["pull_request"]
        series, title, opener = _thread_of(repo, pr, "PR")
        state, body = review.get("state"), review.get("body")
        head = {"approved": "Approved", "changes_requested": "Changes requested"}.get(state)
        if head is None and not (body or "").strip():
            return []           # a bare comment review: its comments say it
        text = f"**{head or 'Review'}** by {_who(review.get('user'))}: {review.get('html_url')}{excerpt(body)}"
        return [Post(series, title, text, opener)]
    if event == "issues":
        issue = payload["issue"]
        series, title, opener = _thread_of(repo, issue, "Issue")
        if action == "opened":
            text = f"**Issue opened** by {_who(issue.get('user'))}: {issue['html_url']}{excerpt(issue.get('body'))}"
            return [Post(series, title, text, opens=True, meta={"url": issue["html_url"]})]
        why = " (not planned)" if issue.get("state_reason") == "not_planned" else ""
        says = {"closed": f"**Closed** by {sender}{why}", "reopened": f"**Reopened** by {sender}"}.get(action)
        return [Post(series, title, says, opener)] if says else []
    if event == "issue_comment" and action == "created":
        issue, comment = payload["issue"], payload["comment"]
        if (comment.get("user") or {}).get("type") == "Bot":
            return []
        series, title, opener = _thread_of(repo, issue, "PR" if issue.get("pull_request") else "Issue")
        text = f"**{_who(comment.get('user'))}** commented: {comment.get('html_url')}{excerpt(comment.get('body'))}"
        return [Post(series, title, text, opener)]
    if event == "push":
        branch = (payload.get("ref") or "").removeprefix("refs/heads/")
        default = payload.get("repository", {}).get("default_branch")
        commits = payload.get("commits") or []
        if branch != default or payload.get("deleted") or not commits:
            return []
        lines = [f"- {quiet(c['message'].splitlines()[0])[:100]} {c['url']}" for c in commits[:8]]
        if len(commits) > 8:
            lines.append(f"- …and {len(commits) - 8} more: {payload.get('compare')}")
        pusher = quiet((payload.get("pusher") or {}).get("name") or sender)
        forced = " (force-pushed)" if payload.get("forced") else ""
        n = len(commits)
        text = f"**{n} commit{'s' if n != 1 else ''}** to `{branch}` by {pusher}{forced}:\n" + "\n".join(lines)
        return [_branch_post(repo, branch, text)]
    if event == "release" and action == "published":
        rel = payload["release"]
        name = quiet(rel.get("name") or "")
        tag = quiet(rel.get("tag_name") or "")
        text = f"**Released {tag}**{': ' + name if name and name != tag else ''} {rel.get('html_url')}{excerpt(rel.get('body'))}"
        short = repo.split("/")[-1]
        return [Post(f"github:{repo}:releases", f"{short} releases", text,
                     opener=f"Releases of {repo} are posted here.")]
    return []


def _branch_post(repo: str, branch: str, text: str) -> Post:
    short = repo.split("/")[-1]
    return Post(f"github:{repo}@{branch}", f"{short}: {branch}", text,
                opener=f"Pushes to `{branch}` of {repo}, and its CI, are posted here.")


def render_ci(conn, payload: dict) -> list[Post]:
    """A finished workflow run: failures always; a pass only when the last run failed. PRs' runs
    go in their threads, the default branch's in its own."""
    run = payload.get("workflow_run") or {}
    repo = payload.get("repository", {}).get("full_name", "")
    if payload.get("action") != "completed" or not run:
        return []
    conclusion = run.get("conclusion") or ""
    branch = run.get("head_branch") or ""
    key = f"{repo}:{run.get('workflow_id')}:{branch}"
    row = conn.execute("SELECT conclusion FROM github_ci WHERE key = ?", (key,)).fetchone()
    if conclusion in FAILED or conclusion == "success":
        conn.execute("INSERT INTO github_ci (key, conclusion, at) VALUES (?, ?, ?) ON CONFLICT (key) DO UPDATE "
                     "SET conclusion = excluded.conclusion, at = excluded.at", (key, conclusion, db.now()))
    name = quiet(run.get("name") or "CI")
    sha = (run.get("head_sha") or "")[:7]
    if conclusion in FAILED:
        text = f"**CI failed:** {name} on `{sha}` ({conclusion.replace('_', ' ')}) {run.get('html_url')}"
    elif conclusion == "success" and row is not None and row["conclusion"] in FAILED:
        text = f"**CI passing again:** {name} on `{sha}` {run.get('html_url')}"
    else:
        return []
    prs = run.get("pull_requests") or []
    if prs:
        out = []
        for pr in prs:
            series = f"github:{repo}#{pr['number']}"
            url = f"https://github.com/{repo}/pull/{pr['number']}"
            out.append(Post(series, f"#{pr['number']}", text, opener=f"**PR #{pr['number']}**: {url}"))
        return out
    if branch == payload.get("repository", {}).get("default_branch"):
        return [_branch_post(repo, branch, text)]
    return []


# ---------------------------------------------------------------- posting

def member(conn) -> int:
    return db.ensure_member(conn, HANDLE, "GitHub", "agent", DESCRIPTION)


def _thread(conn, channel_id: int, author: int, p: Post) -> tuple[int | None, bool]:
    """The thread for p's series in this channel, made the first time: (id, whether p opened it)."""
    row = conn.execute(f"""SELECT id FROM messages WHERE channel_id = ? AND thread_id IS NULL AND deleted = 0
                          AND {db.json_text('meta', 'series')} = ? ORDER BY id DESC LIMIT 1""",
                       (channel_id, p.series)).fetchone()
    if row:
        return row["id"], False
    first = p.text if p.opens else p.opener
    return board.post(conn, channel_id, author, first, title=p.title, meta={"series": p.series, **p.meta}), p.opens


def handled(conn, delivery: str | None) -> bool:
    """Whether this delivery was taken already (GitHub retries)."""
    return bool(delivery) and conn.execute("SELECT 1 FROM github_deliveries WHERE id = ?",
                                           (delivery,)).fetchone() is not None


def deliver(conn, event: str, delivery: str | None, payload: dict) -> list[int]:
    """Post a verified delivery in every channel following its repo. Returns the posts made."""
    if delivery:
        conn.execute("DELETE FROM github_deliveries WHERE at < ?", (db.now() - KEEP_DELIVERIES,))
        if conn.execute("INSERT INTO github_deliveries (id, at) VALUES (?, ?) ON CONFLICT DO NOTHING",
                        (delivery, db.now())).rowcount == 0:
            return []
    repo = (payload.get("repository") or {}).get("full_name")
    if not repo:
        return []
    installation = (payload.get("installation") or {}).get("id")
    if installation:
        # the App's: only workspaces that connected this installation (github_app.py) see its repos
        follows = conn.execute("""SELECT f.channel_id FROM github_follows f JOIN github_installations i
                                  ON i.workspace_id = f.workspace_id WHERE LOWER(f.repo) = LOWER(?) AND i.id = ?
                                  AND i.suspended_at IS NULL""", (repo, installation)).fetchall()
    else:
        # a repo webhook's, in workspaces that haven't the App on the repo's owner (where they have, the
        # App's own delivery posts it, once)
        follows = conn.execute("""SELECT f.channel_id FROM github_follows f WHERE LOWER(f.repo) = LOWER(?)
                                  AND NOT EXISTS (SELECT 1 FROM github_installations i
                                                  WHERE i.workspace_id = f.workspace_id AND i.suspended_at IS NULL
                                                  AND LOWER(i.account) = LOWER(?))""",
                               (repo, repo.split("/", 1)[0])).fetchall()
    if not follows:
        return []
    posts = render_ci(conn, payload) if event == "workflow_run" else render(event, payload)
    if not posts:
        return []
    author = member(conn)
    made = []
    for f in follows:
        for p in posts:
            thread_id, opened = _thread(conn, f["channel_id"], author, p)
            if opened:
                made.append(thread_id)
            else:
                made.append(board.post(conn, f["channel_id"], author, p.text, thread_id=thread_id))
    return made


def follow(conn, workspace_id: int, repo: str, channel_id: int, by: int) -> int:
    if not REPO.match(repo):
        raise board.BoardError("a repo looks like owner/name")
    conn.execute("""INSERT INTO github_follows (workspace_id, repo, channel_id, created_by, created_at)
                    VALUES (?, ?, ?, ?, ?) ON CONFLICT DO NOTHING""", (workspace_id, repo, channel_id, by, db.now()))
    return conn.execute("SELECT id FROM github_follows WHERE LOWER(repo) = LOWER(?) AND channel_id = ?",
                        (repo, channel_id)).fetchone()["id"]
