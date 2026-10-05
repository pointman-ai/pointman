"""Project evidence from GitHub (docs/dev/projects.md section 4; pm and patchbay, thread 2065 [2120]–[2123]).

Every delivery github.deliver takes comes here too, once. Each workspace that sees the repo (the
installation's, or for a plain repo webhook the ones following it) gets the evidence event, its detail
and the refs it names in that workspace's projects (MB-14), and core's `project_evidence.apply` moves the items.

- **Pushes** go through `push_events` (projects/evidence.py): a new branch is branch.created, a commit is
  commit.pushed, and a closing commit on the default branch ("Fixes MB-14") counts as pr.merged.
- **PRs:** opened (or ready for review) is pr.opened; review requested, pr.review_requested; merged into
  the default branch, pr.merged (into another branch, nothing yet); closed unmerged, pr.closed. A
  review is pr.approved or pr.changes_requested. Refs in the branch name and the title close on merge;
  in the body, only after a closing word.
- **Deploys:** a successful run of the repo's deploy workflow (a name containing "deploy") on its
  default branch. A deploy covers every commit since the repo's last one: the refs come from GitHub's
  compare of the two (the App's token), or from the deployed commit alone the first time, or without
  the App. Branch names in merge commits and PR titles in squash commits count as closing, so a feature
  closes on deploy only once a closing pr.merged has been seen.
- **Releases:** like a deploy, from the last release's tag, plus the refs in the release notes.
- **Core's own deploys** don't run on GitHub (deploy/push.sh). `git archive` writes the commit into
  messageboard/DEPLOYED (.gitattributes, export-subst), and core records a deploy of its repo
  (MB_GITHUB_REPO, jamescalam/message-board) when it starts on a new commit.

Projects whose team Linear leads are left out: Linear's own GitHub automation moves their issues.
Anything that needs GitHub's API runs in `prepare`, before the delivery's transaction, so no write waits
on GitHub."""

from __future__ import annotations

import json
import logging
import re
from dataclasses import dataclass, field
from pathlib import Path

from ..env import env
from ..projects import evidence as ev
from . import db, github_app, project_evidence

log = logging.getLogger(__name__)

DEPLOY_WORKFLOW = re.compile(r"deploy", re.I)
DEPLOYED = Path(__file__).resolve().parent.parent / "DEPLOYED"
SHA = re.compile(r"^[0-9a-f]{40}$")
MAX_COMMITS = 250                                  # what one compare gives

SCHEMA = """
CREATE TABLE IF NOT EXISTS github_deploys (      -- the last deploy or release per repo: the next covers what's new
    repo TEXT NOT NULL,                          -- owner/name, in lowercase
    track TEXT NOT NULL,                         -- deploy:<workflow> | release | core
    sha TEXT NOT NULL,                           -- a commit, or a release's tag
    at REAL NOT NULL,
    PRIMARY KEY (repo, track)
);
"""


def migrate(db_path) -> None:
    """SQLite's table (Postgres has it in pg.SCHEMA)."""
    conn = db.connect(db_path)
    try:
        if not db.is_postgres(conn):
            conn.executescript(SCHEMA)
    finally:
        conn.close()


@dataclass
class Evidence:
    event: str                                   # pr.merged, deploy.succeeded…
    detail: dict
    texts: list[tuple[str, bool]] = field(default_factory=list)   # (text, closes by default)


@dataclass
class Range:
    """A deploy's or release's span: the commits since the last one on the same track."""
    repo: str
    track: str
    head: str                                    # the commit (a release: its tag)
    messages: list[str]


# ---------------------------------------------------------------- reading deliveries


def _pr_texts(pr: dict) -> list[tuple[str, bool]]:
    return [((pr.get("head") or {}).get("ref") or "", True), (pr.get("title") or "", True),
            (pr.get("body") or "", False)]


def _pr_detail(repo: str, pr: dict) -> dict:
    return {"repo": repo, "url": pr.get("html_url"), "title": pr.get("title"), "number": pr.get("number"),
            "branch": (pr.get("head") or {}).get("ref"), "via": "pr"}


def read(event: str, payload: dict) -> list[Evidence]:
    """The evidence in a delivery, except pushes (which need the workspace's keys: push_events) and
    the commits a deploy or release covers (prepare). Pure."""
    repo = (payload.get("repository") or {}).get("full_name") or ""
    default = (payload.get("repository") or {}).get("default_branch") or "main"
    action = payload.get("action")
    if event == "pull_request":
        pr = payload.get("pull_request") or {}
        detail, texts = _pr_detail(repo, pr), _pr_texts(pr)
        if action in ("opened", "reopened", "ready_for_review"):
            return [Evidence("pr.opened", {**detail, "draft": bool(pr.get("draft"))}, texts)]
        if action == "review_requested":
            return [Evidence("pr.review_requested", detail, texts)]
        if action == "closed":
            if not pr.get("merged"):
                return [Evidence("pr.closed", detail, texts)]
            if (pr.get("base") or {}).get("ref") == default:
                return [Evidence("pr.merged", {**detail, "sha": pr.get("merge_commit_sha")}, texts)]
        return []
    if event == "pull_request_review" and action == "submitted":
        pr, review = payload.get("pull_request") or {}, payload.get("review") or {}
        name = {"approved": "pr.approved", "changes_requested": "pr.changes_requested"}.get(
            (review.get("state") or "").lower())
        if name:
            return [Evidence(name, {**_pr_detail(repo, pr), "url": review.get("html_url") or pr.get("html_url"),
                                    "by": (review.get("user") or {}).get("login")}, _pr_texts(pr))]
        return []
    if event == "workflow_run" and is_deploy(payload):
        run = payload["workflow_run"]
        return [Evidence("deploy.succeeded", {"repo": repo, "url": run.get("html_url"), "sha": run.get("head_sha"),
                                              "title": run.get("name"), "via": "workflow"})]
    if event == "release" and action == "published":
        rel = payload.get("release") or {}
        if rel.get("draft") or rel.get("prerelease"):
            return []
        return [Evidence("release.published", {"repo": repo, "url": rel.get("html_url"), "tag": rel.get("tag_name"),
                                               "title": rel.get("name") or rel.get("tag_name")},
                         [(rel.get("body") or "", False)])]
    return []


def is_deploy(payload: dict) -> bool:
    run = payload.get("workflow_run") or {}
    default = (payload.get("repository") or {}).get("default_branch") or "main"
    return (payload.get("action") == "completed" and run.get("conclusion") == "success"
            and bool(DEPLOY_WORKFLOW.search(run.get("name") or "")) and run.get("head_branch") == default)


# ---------------------------------------------------------------- deploys and releases: what they cover


def _api_installation(conn, payload: dict) -> int | None:
    """An installation that can read the repo: the delivery's, else one that a workspace following the
    repo has on its owner (never another workspace's, shipwright [2201])."""
    inst = (payload.get("installation") or {}).get("id")
    if inst:
        return int(inst)
    owner = ((payload.get("repository") or {}).get("full_name") or "/").split("/", 1)[0]
    for ws in workspaces(conn, payload):
        row = github_app.installation_for(conn, ws, owner)
        if row:
            return row["id"]
    return None


def commit_messages(repo: str, base: str | None, head: str, installation: int | None,
                    fallback: str | None = None) -> list[str]:
    """The messages of the commits after `base` up to `head` (GitHub's compare), or the head commit's
    alone with no base or no App (`fallback` when there's no App to ask)."""
    if installation is None or not github_app.app():
        return [fallback] if fallback else []
    try:
        if base and base != head:
            r = github_app.call("GET", f"/repos/{repo}/compare/{base}...{head}", installation=installation,
                                params={"per_page": MAX_COMMITS})
            if r.status_code == 200:
                return [(c.get("commit") or {}).get("message") or "" for c in r.json().get("commits") or []]
            log.info("github evidence: no compare for %s %s...%s (%s): the head commit alone", repo, base, head,
                     r.status_code)
        if base == head:
            return []
        r = github_app.call("GET", f"/repos/{repo}/commits/{head}", installation=installation)
        if r.status_code == 200:
            return [(r.json().get("commit") or {}).get("message") or ""]
    except github_app.GitHubError as e:
        log.warning("github evidence: %s", e)
    return [fallback] if fallback else []


def last(conn, repo: str, track: str) -> str | None:
    row = conn.execute("SELECT sha FROM github_deploys WHERE repo = ? AND track = ?",
                       (repo.lower(), track)).fetchone()
    return row["sha"] if row else None


def prepare(conn, event: str, payload: dict) -> Range | None:
    """For a deploy or a release: the commits it covers, asked of GitHub before the delivery's
    transaction. Reads only."""
    repo = (payload.get("repository") or {}).get("full_name")
    if not repo:
        return None
    if event == "workflow_run" and is_deploy(payload):
        run = payload["workflow_run"]
        track, head = f"deploy:{run.get('name')}", run.get("head_sha")
        fallback = (run.get("head_commit") or {}).get("message")
    elif event == "release" and read(event, payload):
        track, head, fallback = "release", payload["release"].get("tag_name"), None
    else:
        return None
    if not head:
        return None
    return Range(repo, track, head, commit_messages(repo, last(conn, repo, track), head,
                                                    _api_installation(conn, payload), fallback))


def _record(conn, r: Range) -> None:
    conn.execute("""INSERT INTO github_deploys (repo, track, sha, at) VALUES (?, ?, ?, ?)
                    ON CONFLICT (repo, track) DO UPDATE SET sha = excluded.sha, at = excluded.at""",
                 (r.repo.lower(), r.track, r.head, db.now()))


# ---------------------------------------------------------------- handing it to core


def workspaces(conn, payload: dict) -> list[int]:
    repo = (payload.get("repository") or {}).get("full_name") or ""
    inst = (payload.get("installation") or {}).get("id")
    if inst:
        rows = conn.execute("SELECT workspace_id FROM github_installations WHERE id = ? AND suspended_at IS NULL",
                            (inst,))
    else:
        rows = conn.execute("SELECT DISTINCT workspace_id FROM github_follows WHERE LOWER(repo) = LOWER(?)", (repo,))
    return sorted({r["workspace_id"] for r in rows})


def keys(conn, workspace_id: int) -> list[str]:
    """The keys of the workspace's projects that the board leads (MB), not Linear's or another tool's."""
    led_elsewhere = set()
    for t in conn.execute("SELECT slug, spec FROM teams WHERE workspace_id = ?", (workspace_id,)):
        spec = db.loads(t["spec"], {}) or {}
        if spec.get("led_by") not in (None, "", "board"):
            led_elsewhere.add(t["slug"])
    return sorted(r["ref"] for r in conn.execute(
        "SELECT ref, team FROM items WHERE workspace_id = ? AND level = 'project' AND ref IS NOT NULL",
        (workspace_id,)) if r["team"] not in led_elsewhere)


def refs_in(texts: list[tuple[str, bool]], ks: list[str]) -> list[ev.Ref]:
    """The refs in several texts, once each; closing wins."""
    out: dict[str, ev.Ref] = {}
    for text, closing in texts:
        for r in ev.find_refs(text, ks, closing_by_default=closing):
            if r.ref not in out or (r.closes and not out[r.ref].closes):
                out[r.ref] = r
    return list(out.values())


def _push(payload: dict, ks: list[str]) -> list[tuple[str, dict, list[ev.Ref]]]:
    """A push as (event, detail, refs), through push_events (projects/evidence.py). A new branch's
    evidence is keyed by the branch's URL, so a redelivery counts once."""
    ref = payload.get("ref") or ""
    if not ref.startswith("refs/heads/") or payload.get("deleted"):
        return []
    repo = payload["repository"]
    branch = ref.removeprefix("refs/heads/")
    found = ev.push_events(branch, repo.get("default_branch") or "main", bool(payload.get("created")),
                           payload.get("commits") or [], ks)
    grouped: dict[str, tuple[str, dict, list[ev.Ref]]] = {}
    for event, r, detail in found:
        detail = {"repo": repo.get("full_name"), **detail}
        if event == "branch.created":
            detail.setdefault("url", f"https://github.com/{repo.get('full_name')}/tree/{branch}")
        k = event + json.dumps(detail, sort_keys=True, default=str)
        grouped.setdefault(k, (event, detail, []))[2].append(r)
    return list(grouped.values())


def record(conn, event: str, delivery: str | None, payload: dict, prepared: Range | None = None) -> int:
    """Hand a delivery's evidence to core, in each workspace that sees the repo. Inside the delivery's
    transaction; `prepared` is prepare()'s answer, made before it (asked here if not given). Returns
    how many times project_evidence.apply was called."""
    if prepared is None and event in ("workflow_run", "release"):
        prepared = prepare(conn, event, payload)
    found = read(event, payload)
    if prepared is not None:
        _record(conn, prepared)
    calls = 0
    for ws in workspaces(conn, payload):
        ks = keys(conn, ws)
        if not ks:
            continue
        batches = _push(payload, ks) if event == "push" else []
        for e in found:
            texts = list(e.texts) + [(m, True) for m in (prepared.messages if prepared else [])]
            batches.append((e.event, e.detail, refs_in(texts, ks)))
        for name, detail, refs in batches:
            if refs:
                project_evidence.apply(conn, ws, name, {**detail, "delivery": delivery}, refs)
                calls += 1
    return calls


# ---------------------------------------------------------------- core's own deploys


def deployed_commit(path: Path = DEPLOYED) -> str | None:
    """The commit this core was deployed from: git archive fills messageboard/DEPLOYED in (export-subst).
    None when running from a checkout, where the file still says $Format:%H$."""
    try:
        text = path.read_text().strip()
    except OSError:
        return None
    return text if SHA.match(text) else None


def self_deploy(db_path, path: Path = DEPLOYED) -> int:
    """At start: if this core runs a commit it hasn't recorded, that's a deploy of its own repo. The
    commits since the last one are evidence (deploy.succeeded) in the workspaces whose App installation
    covers the repo. Returns how many times project_evidence.apply was called."""
    sha = deployed_commit(path)
    if sha is None:
        return 0
    repo = env("GITHUB_REPO", "jamescalam/message-board")
    conn = db.connect(db_path)
    try:
        before = last(conn, repo, "core")
        if before == sha:
            return 0
        owner = repo.split("/", 1)[0]
        installs = conn.execute("""SELECT id, workspace_id FROM github_installations WHERE LOWER(account) = LOWER(?)
                                   AND suspended_at IS NULL ORDER BY id""", (owner,)).fetchall()
        # each workspace reads the commits through its own installation, never another's
        messages = {i["workspace_id"]: commit_messages(repo, before, sha, i["id"]) if before else []
                    for i in installs}
        r = Range(repo, "core", sha, [])
        detail = {"repo": repo, "sha": sha, "title": "deploy/push.sh", "via": "core",
                  "url": f"https://github.com/{repo}/commit/{sha}"}
        calls = 0
        with db.transaction(conn):
            _record(conn, r)
            for ws in sorted(messages):
                ks = keys(conn, ws)
                refs = refs_in([(m, True) for m in messages[ws]], ks) if ks else []
                if refs:
                    project_evidence.apply(conn, ws, "deploy.succeeded", {**detail, "delivery": f"core:{sha}"}, refs)
                    calls += 1
        return calls
    finally:
        conn.close()
