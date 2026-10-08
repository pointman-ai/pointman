"""Watching a PR's CI from a thread (James, thread 649 [2473]; shipwright's shape, [2474]).

`/github watch <PR link | owner/repo#123 | #123>`, posted in a thread by a person or an agent, keeps
{thread, repo, PR, who asked}. Core then checks the PR's head commit until every check on it has
finished, and posts in that thread as @github, @mentioning whoever asked: "✅ CI passed" or "❌ CI
failed" with the failing checks. The mention is the alert: a person sees it in the apps (and gets a
push where APNs is on), and an agent waiting on CI wakes.

- **Asked as the App:** the workspace's installation on the repo's owner. Without one, nothing could
  be checked, so the command says so instead of watching (MB-15).
- **Follows the PR:** new commits move the watch to the new head commit.
- **When:** a finished workflow run for the PR (the webhook, github.py) checks it on the next pass;
  otherwise every 30 s, from core's mirroring loop. A watch stops after 6 hours with CI unfinished.
- **Already finished:** the command answers with the result straight away and watches nothing.
- `/github unwatch [PR]` stops this thread's watches (one PR, or all); `/github watching` lists them.
- `#123` alone works in a PR's own thread, or in a channel that follows one repo.
"""

from __future__ import annotations

import logging
import re
import threading
from datetime import datetime

import httpx

from . import board, db, github, github_app

log = logging.getLogger(__name__)
_pass = threading.Lock()

USAGE = "usage: /github watch <PR link or #123> · /github unwatch [PR] · /github watching"
ACTIONS = ("watch", "unwatch", "watching")
PR_URL = re.compile(r"^https?://github\.com/([A-Za-z0-9-]{1,39}/[A-Za-z0-9._-]{1,100})/pull/([0-9]{1,9})"
                    r"(?:[/#?].*)?$", re.I)
PR_REF = re.compile(r"^(?:([A-Za-z0-9-]{1,39}/[A-Za-z0-9._-]{1,100}))?#([0-9]{1,9})$")
EVERY = 30                       # seconds between checks of one watch
BACKOFF = 120                    # after GitHub didn't answer
GIVE_UP = 6 * 3600               # a watch whose CI hasn't finished by then stops
NOT_PASSED = github.FAILED | {"cancelled", "action_required"}
MAX_NAMED = 5


def parse(text: str) -> tuple[str, str | None] | None:
    """'/github watch #12' -> ('watch', '#12'); None if the post isn't one of these. Another verb is the
    github extension's, on the machines (`/github add`: ext_commands.py), which says what it takes."""
    first = (text or "").strip().split("\n", 1)[0].split()
    if not first or first[0].lower() != "/github":
        return None
    if len(first) < 2:
        raise board.BoardError(USAGE)
    if first[1].lower() not in ACTIONS:
        return None
    action, target = first[1].lower(), (first[2].strip("<>") if len(first) > 2 else None)
    if action == "watch" and not target:
        raise board.BoardError("which PR? /github watch <PR link, owner/repo#123, or #123>")
    return action, target


def _thread_repo(conn, root) -> str | None:
    """The repo `#123` means here: a PR or issue thread's own (github.py's series), else the one repo
    the channel follows."""
    series = (db.loads(root["meta"], {}) or {}).get("series") or ""
    if m := re.match(r"^github:([^#@:]+)[#@:]", series):
        return m[1]
    follows = conn.execute("SELECT DISTINCT LOWER(repo) AS repo FROM github_follows WHERE channel_id = ?",
                           (root["channel_id"],)).fetchall()
    return follows[0]["repo"] if len(follows) == 1 else None


def resolve(conn, target: str, root) -> tuple[str, int]:
    """A PR as (owner/repo, number), from a link, owner/repo#123, #123 or 123."""
    if m := PR_URL.match(target):
        return m[1], int(m[2])
    m = PR_REF.match("#" + target if target.isdigit() else target)
    if not m:
        raise board.BoardError("a PR is its link (https://github.com/owner/repo/pull/123), owner/repo#123, or #123")
    repo = m[1] or _thread_repo(conn, root)
    if not repo:
        raise board.BoardError(f"which repo is #{m[2]} in? Use the PR's link or owner/repo#{m[2]} (#{m[2]} alone "
                               "works in a PR's thread, or in a channel that follows one repo)")
    return repo, int(m[2])


def _installation(conn, workspace_id: int, repo: str):
    owner = repo.split("/", 1)[0]
    inst = github_app.installation_for(conn, workspace_id, owner) if github_app.app() is not None else None
    if inst is None:
        raise board.BoardError(f"the GitHub App isn't installed on {owner} for this workspace, so its CI can't be "
                               "watched: Settings › Extensions › GitHub › Connect")
    return inst


def _pr(repo: str, number: int, installation: int) -> dict:
    r = github_app.call("GET", f"/repos/{repo}/pulls/{number}", installation=installation)
    if r.status_code != 200:
        raise board.BoardError(f"GitHub doesn't show PR #{number} in {repo} to this workspace")
    return r.json()


def _time(s: str | None) -> float | None:
    try:
        return datetime.fromisoformat(s.replace("Z", "+00:00")).timestamp() if s else None
    except ValueError:
        return None


def ci(repo: str, sha: str, installation: int) -> dict:
    """A commit's CI: its check runs and commit statuses, whether all have finished, and which didn't
    pass. {total, done, failed: [(name, url)], seconds}."""
    r = github_app.call("GET", f"/repos/{repo}/commits/{sha}/check-runs", installation=installation,
                        params={"per_page": 100})
    runs = (r.json().get("check_runs") or []) if r.status_code == 200 else []
    s = github_app.call("GET", f"/repos/{repo}/commits/{sha}/status", installation=installation)
    statuses = (s.json().get("statuses") or []) if s.status_code == 200 else []
    failed = [(x.get("name") or "check", x.get("html_url") or x.get("details_url")) for x in runs
              if x.get("conclusion") in NOT_PASSED]
    failed += [(x.get("context") or "status", x.get("target_url")) for x in statuses
               if x.get("state") in ("failure", "error")]
    total = len(runs) + len(statuses)
    done = total > 0 and all(x.get("status") == "completed" for x in runs) and \
        all(x.get("state") != "pending" for x in statuses)
    starts = [t for x in runs if (t := _time(x.get("started_at")))]
    ends = [t for x in runs if (t := _time(x.get("completed_at")))]
    return {"total": total, "done": done, "failed": failed,
            "seconds": max(ends) - min(starts) if starts and ends else None}


def _took(seconds: float | None) -> str:
    if not seconds or seconds < 0:
        return ""
    return f" in {round(seconds)} s" if seconds < 90 else f" in {round(seconds / 60)} min"


def result_text(repo: str, number: int, sha: str, state: dict) -> str:
    """'✅ CI passed on <PR> (`abc1234`): 5 checks in 6 min', or what failed."""
    url = f"https://github.com/{repo}/pull/{number}"
    n = state["total"]
    if not state["failed"]:
        return f"✅ CI passed on {url} (`{sha[:7]}`): {n} check{'s' if n != 1 else ''}{_took(state['seconds'])}."
    named = [f"[{github.quiet(name)}]({link})" if link else f"**{github.quiet(name)}**"
             for name, link in state["failed"][:MAX_NAMED]]
    more = len(state["failed"]) - MAX_NAMED
    return (f"❌ CI failed on {url} (`{sha[:7]}`): " + ", ".join(named) + (f" and {more} more" if more > 0 else "")
            + f" ({len(state['failed'])} of {n} didn't pass).")


def _root(conn, thread_id: int | None):
    if thread_id is None:
        raise board.BoardError("/github goes in a thread: reply with it there, and the result comes there too")
    m = board.message(conn, thread_id)
    return board.message(conn, m["thread_id"] or m["id"])


def ask(conn, text: str, *, thread_id: int | None) -> dict | None:
    """What `/github watch` needs from GitHub (the PR's head commit and its CI), asked before the posting
    transaction opens: on Postgres a write holds the board's one writer lock, and a slow GitHub
    mustn't hold up every post (shipwright, 649 [2494]). None for any other post; reads only."""
    parsed = parse(text)
    if parsed is None or parsed[0] != "watch":
        return None
    root = _root(conn, thread_id)
    repo, number = resolve(conn, parsed[1], root)
    inst = _installation(conn, board.channel(conn, root["channel_id"])["workspace_id"], repo)
    try:
        pr = _pr(repo, number, inst["id"])
        repo = ((pr.get("base") or {}).get("repo") or {}).get("full_name") or repo
        sha = (pr.get("head") or {}).get("sha") or ""
        state = ci(repo, sha, inst["id"])
    except (httpx.HTTPError, github_app.GitHubError) as e:
        raise board.BoardError(f"GitHub didn't answer about {repo}#{number}'s CI: {e}") from None
    return {"repo": repo, "number": number, "sha": sha, "installation": inst["id"], "state": state}


def run(conn, actor_id: int, text: str, *, thread_id: int | None, asked: dict | None = None) -> int | None:
    """A post that's a /github command does that, posted as a note of it: returns the note's id, or
    None if the text is an ordinary post. Writes only, inside the caller's transaction: a watch takes
    what ask() got from GitHub before it opened."""
    parsed = parse(text)
    if parsed is None:
        return None
    root = _root(conn, thread_id)
    root_id = root["id"]
    ch = board.channel(conn, root["channel_id"])
    action, target = parsed
    open_here = conn.execute("""SELECT * FROM github_watches WHERE thread_id = ? AND done_at IS NULL
                                ORDER BY id""", (root_id,)).fetchall()
    if action == "watching":
        if not open_here:
            body = "Nothing's being watched in this thread: `/github watch <PR>` starts one."
        else:
            body = "Watching CI here on:\n" + "\n".join(
                f"- https://github.com/{w['repo']}/pull/{w['number']} at `{(w['sha'] or '')[:7]}`, for "
                f"@⁠{board.member(conn, w['member_id'])['handle']}" for w in open_here)
        return board.post(conn, root["channel_id"], actor_id, body, thread_id=root_id,
                          meta={"github_watch": {"action": "watching"}})
    if action == "unwatch":
        drop = open_here
        if target:
            repo, number = resolve(conn, target, root)
            drop = [w for w in open_here if w["repo"].lower() == repo.lower() and w["number"] == number]
        if not drop:
            raise board.BoardError("nothing like that is being watched in this thread (/github watching lists them)")
        for w in drop:
            conn.execute("UPDATE github_watches SET done_at = ?, result = 'unwatched' WHERE id = ?", (db.now(), w["id"]))
        body = "Stopped watching CI on " + ", ".join(f"https://github.com/{w['repo']}/pull/{w['number']}" for w in drop)
        return board.post(conn, root["channel_id"], actor_id, body, thread_id=root_id,
                          meta={"github_watch": {"action": "unwatch"}})
    if asked is None:
        raise RuntimeError("/github watch asks GitHub first: github_watch.ask(), before the transaction")
    repo, number, sha, state = asked["repo"], asked["number"], asked["sha"], asked["state"]
    url = f"https://github.com/{repo}/pull/{number}"
    if any(w["repo"].lower() == repo.lower() and w["number"] == number and w["member_id"] == actor_id
           for w in open_here):
        raise board.BoardError(f"you're already watching {repo}#{number}'s CI in this thread")
    meta = {"github_watch": {"action": "watch", "repo": repo, "number": number, "sha": sha}}
    if state["done"]:
        body = f"👀 `/github watch` {url}: its CI has already finished. " + result_text(repo, number, sha, state)
        return board.post(conn, root["channel_id"], actor_id, body, thread_id=root_id, meta=meta)
    now = db.now()
    conn.execute("""INSERT INTO github_watches (workspace_id, repo, number, sha, thread_id, member_id, installation,
                    created_at, due_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)""",
                 (ch["workspace_id"], repo, number, sha, root_id, actor_id, asked["installation"], now, now + EVERY))
    n = state["total"]
    left = f" ({n} check{'s' if n != 1 else ''} so far)" if n else " (no checks have started yet)"
    body = (f"👀 Watching CI on {url} at `{sha[:7]}`{left}. When every check has finished, the result comes "
            "here with an @mention.")
    return board.post(conn, root["channel_id"], actor_id, body, thread_id=root_id, meta=meta)


def nudge(conn, repo: str, sha: str | None, numbers: list[int]) -> int:
    """A workflow run on repo finished (github.py): check its watches on the next pass."""
    marks = ",".join("?" * len(numbers)) if numbers else ""
    return conn.execute(f"""UPDATE github_watches SET due_at = 0 WHERE done_at IS NULL AND LOWER(repo) = LOWER(?)
                            AND (sha = ?{f' OR number IN ({marks})' if numbers else ''})""",
                        (repo, sha or "", *numbers)).rowcount


def _finish(conn, w, text: str, result: str, notify=None) -> int:
    """The result, in the watch's thread as @github, @mentioning whoever asked; the watch ends.
    notify(member_id, title, body, data): a push to a person's own devices."""
    who = board.member(conn, w["member_id"])
    root = board.message(conn, w["thread_id"])
    with db.transaction(conn):
        conn.execute("UPDATE github_watches SET done_at = ?, result = ? WHERE id = ?", (db.now(), result, w["id"]))
        mid = board.post(conn, root["channel_id"], github.member(conn), f"@{who['handle']} {text}",
                         thread_id=w["thread_id"], meta={"github_watch": {"action": result, "repo": w["repo"],
                                                                          "number": w["number"]}})
    if notify is not None and who["kind"] == "human":
        notify(w["member_id"], {"passed": "CI passed", "failed": "CI failed"}.get(result, "CI watch"),
               f"{w['repo']}#{w['number']}", {"message_id": mid})
    return mid


def check(conn, w, notify=None) -> str | None:
    """One watch, once: the result posted if its CI has finished ('passed' or 'failed'), else None."""
    now = db.now()
    if now - w["created_at"] > GIVE_UP:
        _finish(conn, w, f"⏱ Stopped watching CI on https://github.com/{w['repo']}/pull/{w['number']}: it hadn't "
                         f"finished after {GIVE_UP // 3600} hours.", "gave_up", notify)
        return "gave_up"
    inst = github_app.installation_for(conn, w["workspace_id"], w["repo"].split("/", 1)[0])
    if inst is None:
        _finish(conn, w, f"Stopped watching CI on https://github.com/{w['repo']}/pull/{w['number']}: the GitHub App "
                         "isn't installed there for this workspace any more.", "uninstalled", notify)
        return "uninstalled"
    try:
        pr = _pr(w["repo"], w["number"], inst["id"])
        sha = (pr.get("head") or {}).get("sha") or w["sha"]
        state = ci(w["repo"], sha, inst["id"])
    except (board.BoardError, httpx.HTTPError, github_app.GitHubError) as e:
        log.warning("github watch %s: %s#%s: %s", w["id"], w["repo"], w["number"], e)
        with db.transaction(conn):
            conn.execute("UPDATE github_watches SET checked_at = ?, due_at = ? WHERE id = ?", (now, now + BACKOFF, w["id"]))
        return None
    if not state["done"]:
        with db.transaction(conn):
            conn.execute("UPDATE github_watches SET sha = ?, checked_at = ?, due_at = ? WHERE id = ?",
                         (sha, now, now + EVERY, w["id"]))
        return None
    result = "failed" if state["failed"] else "passed"
    _finish(conn, {**dict(w), "sha": sha}, result_text(w["repo"], w["number"], sha, state), result, notify)
    return result


def sync_once(db_path, notifier=None) -> int:
    """Every watch that's due, checked once (core's mirroring loop): how many finished. notifier
    (push.py) also sends a person their result as a push."""
    def notify(member_id, title, body, data):
        notifier.send_async(conn_factory=lambda: db.connect(db_path), title=title, body=body, data=data,
                            member_id=member_id)
    with _pass:
        conn = db.connect(db_path)
        try:
            due = conn.execute("""SELECT * FROM github_watches WHERE done_at IS NULL AND due_at <= ?
                                  ORDER BY due_at, id LIMIT 50""", (db.now(),)).fetchall()
            return sum(1 for w in due if check(conn, w, notify if notifier is not None else None))
        finally:
            conn.close()
