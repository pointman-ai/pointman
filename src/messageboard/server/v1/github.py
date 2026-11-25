"""GitHub (github.py, github_app.py): the signed webhook GitHub delivers to, which repos a
workspace's channels follow, and the GitHub App: making it once, installing it, the repos it
covers and live state for links."""

from __future__ import annotations

import json
import logging
import sqlite3
import threading

from fastapi import APIRouter, Depends, Query, Request
from fastapi.responses import HTMLResponse
from pydantic import BaseModel, Field
from starlette.concurrency import run_in_threadpool

from .. import audit, docs, extension_releases, github, github_app, github_evidence, github_links, github_mirror
from .. import node_binding, workflow_runs
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, limited, not_found, workspace
from .conversations import actor, channel_row
from .items import item_row, writer

log = logging.getLogger(__name__)
router = APIRouter()
MAX_BODY = 5 << 20
BAD_SIGNATURES = (0.2, 10.0)      # per address: a secret can't be guessed by trying many
NODE_TOKEN_LEFT = 900             # seconds a token given to a node has to go, at least


class GitHubAppOut(BaseModel):
    slug: str = Field(examples=["message-board"])
    owner: str | None = Field(None, description="the account or organisation that owns it")
    url: str | None = Field(None, description="its page on GitHub")


class GitHubStatus(BaseModel):
    connected: bool = Field(description="core has a webhook secret (a repo webhook's or the App's), so it accepts "
                                        "GitHub's deliveries")
    hook_url: str = Field(description="where a repo webhook or a GitHub App sends its events (content type JSON)")
    events: list[str] = Field(description="the events worth sending")
    app: GitHubAppOut | None = Field(None, description="the GitHub App, once it's made: people install it to connect repos")


class AppIn(BaseModel):
    org: str | None = Field(None, examples=["pointman-ai"], description="the organisation that owns the App; "
                                                                      "left out, the owner's own account")
    name: str = Field("Pointman", min_length=3, max_length=34, description="its name on GitHub (unique there)")


class OfferOut(BaseModel):
    sent_to: str = Field(description="who got the one-time link (the board's owner)")
    message: str = Field(examples=["msg_1912"])
    channel: str = Field(examples=["ch_1911"], description="the DM it's in")


class InstallLinks(BaseModel):
    url: str = Field(description="install the App on an account or organisation, then come back")
    connect_url: str = Field(description="for an App installed already: sign in with GitHub to connect it")


class InstallationOut(BaseModel):
    id: str = Field(examples=["ghi_51234567"])
    account: str = Field(examples=["pointman-ai"])
    account_type: str | None = Field(None, examples=["Organization"])
    repos: str = Field(description="all or selected")
    suspended: bool
    created_at: str | None


class RepoOut(BaseModel):
    repo: str = Field(examples=["pointman-ai/message-board"])
    private: bool
    account: str
    followed_in: list[str] = Field(description="channels following it")


class LinkState(BaseModel):
    repo: str
    kind: str = Field(description="pull, issue or commit")
    state: str | None = Field(None, description="open, draft, merged, closed or not_planned")
    title: str | None = None
    number: int | None = None
    checks: str | None = Field(None, description="CI: passing, failing or pending; null when there's none")
    sha: str | None = Field(None, description="a commit's short hash")
    additions: int | None = Field(None, description="lines added (a PR's or a commit's)")
    deletions: int | None = Field(None, description="lines removed")
    changed_files: int | None = None
    show: list[str] | None = Field(None, description="what its pill shows, in this order (always sent; optional so "
                                                    "clients still read an older core): the GitHub integration's [[links]] "
                                        "(extensions/github/extension.toml). Parts: state, number, sha, title, checks, "
                                        "lines, repo; an app skips any it doesn't know")


class FollowIn(BaseModel):
    repo: str = Field(examples=["pointman-ai/pointman"], description="owner/name")
    channel: str = Field(examples=["ch_3"])


class FollowOut(BaseModel):
    id: str = Field(examples=["ghf_1"])
    repo: str
    channel: str
    created_at: str | None


EVENTS = github_app.EVENTS
# a pill's parts when the integration's extension.toml says nothing for a kind
SHOW = {"pull": ["state", "number", "checks", "lines"], "issue": ["state", "number"], "commit": ["sha", "checks", "lines"]}


def follow_out(row) -> FollowOut:
    return FollowOut(id=f"ghf_{row['id']}", repo=row["repo"], channel=encode("channel", row["channel_id"]),
                     created_at=iso(row["created_at"]))


@router.post("/hooks/github", status_code=202, tags=["github"])
async def github_hook(request: Request):
    """GitHub's deliveries. Signed with core's webhook secret (`X-Hub-Signature-256`); anything else
    is refused. Each delivery is handled once, and posts only in channels following its repo."""
    keys = github_app.webhook_secrets()
    if not keys:
        raise ApiError(503, "not_connected", "GitHub isn't connected to this core")
    # never more than MAX_BODY in memory, whatever Content-Length says (or doesn't)
    declared = request.headers.get("content-length", "")
    if declared.isdigit() and int(declared) > MAX_BODY:
        raise ApiError(413, "too_large", "that delivery is too large")
    chunks, size = [], 0
    async for chunk in request.stream():
        size += len(chunk)
        if size > MAX_BODY:
            raise ApiError(413, "too_large", "that delivery is too large")
        chunks.append(chunk)
    body = b"".join(chunks)
    signature = request.headers.get("x-hub-signature-256")
    if not any(github.verify(k, body, signature) for k in keys):
        limited(("github", request.client.host if request.client else "?"), *BAD_SIGNATURES, "unsigned deliveries")
        raise ApiError(401, "unauthenticated", "the signature doesn't match")
    event = request.headers.get("x-github-event", "")
    if event == "ping":
        return {"ok": True, "posted": 0}
    try:
        payload = json.loads(body)
    except ValueError:
        raise ApiError(400, "invalid_request", "not JSON") from None

    delivery = request.headers.get("x-github-delivery")

    def deliver() -> int:
        c = core_db.connect(request.app.state.ctx.db_path)
        try:
            if event in ("installation", "installation_repositories"):
                with core_db.transaction(c):
                    if github.take(c, delivery):      # once: a repeated suspend mustn't undo a later unsuspend
                        github_app.on_installation(c, event, payload)
                return 0
            again = github.handled(c, delivery)
            if event == "release" and not again:      # an extension's release joins the catalogue (MB-37)
                threading.Thread(target=extension_releases.on_release, name="extension-release", daemon=True,
                                 args=(request.app.state.ctx.db_path, payload,
                                       extension_releases.taken(getattr(request.app.state.ctx, "registry", None)),
                                       getattr(request.app.state.ctx, "storage", None))
                                 ).start()
            prepared = None
            if not again:
                try:                                   # a deploy's commits, asked of GitHub outside the transaction
                    prepared = github_evidence.prepare(c, event, payload)
                except Exception:  # noqa: BLE001 - evidence mustn't cost the post
                    log.exception("github evidence: couldn't read what %s covers", event)
            with core_db.transaction(c):
                if event == "push":
                    docs.on_push(c, payload)           # docs/dev changed on main: publish them (docs.py)
                posted = len(github.deliver(c, event, delivery, payload))
            if not again:
                try:                                   # project evidence (github_evidence.py), once per delivery
                    with core_db.transaction(c):
                        github_evidence.record(c, event, delivery, payload, prepared)
                except Exception:  # noqa: BLE001 - evidence mustn't cost the post
                    log.exception("github evidence failed for %s", event)
                try:                                   # workflows that start on it, through the App (FLOW-55)
                    with core_db.transaction(c):
                        workflow_runs.github_events(c, event, payload)
                except Exception:  # noqa: BLE001 - nor must a workflow
                    log.exception("github workflows failed for %s", event)
                try:                                   # issues of board-led projects (github_mirror.py)
                    with core_db.transaction(c):
                        github_mirror.on_delivery(c, event, payload)
                        if event == "issues":          # and tasks linked to issues (github_links.py)
                            github_links.on_issue(c, payload)
                except Exception:  # noqa: BLE001 - nor must the mirror
                    log.exception("github mirror failed for %s", event)
            return posted
        finally:
            c.close()
    return {"ok": True, "posted": await run_in_threadpool(deliver)}


@router.get("/github", response_model=GitHubStatus, tags=["github"])
def github_status(request: Request, p=Depends(caller)):
    """Whether GitHub is connected, and what to give GitHub to connect a repo."""
    base = str(request.base_url).rstrip("/")
    a = github_app.app()
    return GitHubStatus(connected=bool(github_app.webhook_secrets()), hook_url=f"{base}/v1/hooks/github",
                        events=EVENTS, app=GitHubAppOut(slug=a.slug, owner=a.owner, url=a.html_url) if a else None)


@router.get("/workspaces/{ws}/github/follows", response_model=list[FollowOut], tags=["github"])
def list_follows(w: Workspace = Depends(workspace), c: sqlite3.Connection = Depends(conn)):
    """The repos this workspace's channels follow."""
    return [follow_out(r) for r in c.execute("SELECT * FROM github_follows WHERE workspace_id = ? ORDER BY id",
                                             (w.id,))]


class RepoRenameIn(BaseModel):
    from_: str = Field(alias="from", examples=["jamescalam/message-board"])
    to: str = Field(examples=["pointman-ai/pointman"])


@router.post("/workspaces/{ws}/github/rename", response_model=dict[str, int], tags=["github"])
def rename_repo(body: RepoRenameIn, w: Workspace = Depends(workspace), p=Depends(caller),
                c: sqlite3.Connection = Depends(conn)):
    """A repo was renamed or moved on GitHub: everything core keeps under its old name moves to the new
    one, so its webhooks keep matching (github_rename.py). Owners and admins; audited. Returns how many
    rows moved, by table."""
    from .. import audit, github_rename

    if w.role not in ("owner", "admin") or p.kind != "human":
        raise ApiError(403, "forbidden", "a workspace's owners and admins")
    old, new = body.from_.strip(), body.to.strip()
    if not (github.REPO.match(old) and github.REPO.match(new)):
        raise ApiError(400, "invalid_request", "repos look like owner/name")
    with core_db.transaction(c):
        moved = github_rename.rename(c, old, new)
        audit.by(c, p, "github.repo_renamed", new, {"from": old, "moved": moved}, w.id)
    return moved


@router.post("/workspaces/{ws}/github/follows", response_model=FollowOut, status_code=201, tags=["github"])
def add_follow(body: FollowIn, w: Workspace = Depends(workspace), p=Depends(caller),
               c: sqlite3.Connection = Depends(conn)):
    """A channel follows a repo: its PRs, reviews, CI, issues, pushes and releases post there."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't connect repos")
    ch = channel_row(c, w, p, body.channel)
    if ch["kind"] != "channel":
        raise ApiError(400, "invalid_request", "only a channel can follow a repo, not a DM")
    repo = body.repo.strip()
    if not github.REPO.match(repo):
        raise ApiError(400, "invalid_request", "a repo looks like owner/name")
    try:
        github_app.check_repo(c, w.id, repo)     # with the App: one of the workspace's installations covers it
    except github_app.GitHubError as e:
        raise _error(e) from None
    with core_db.transaction(c):
        fid = github.follow(c, w.id, repo, ch["id"], p.member_id)
        audit.by(c, p, "github.follow", f"ghf_{fid}", {"repo": body.repo, "channel": body.channel}, w.id)
    return follow_out(c.execute("SELECT * FROM github_follows WHERE id = ?", (fid,)).fetchone())


@router.delete("/workspaces/{ws}/github/follows/{follow}", status_code=204, tags=["github"])
def remove_follow(follow: str, w: Workspace = Depends(workspace), p=Depends(caller),
                  c: sqlite3.Connection = Depends(conn)):
    prefix, _, n = follow.partition("_")
    row = c.execute("SELECT * FROM github_follows WHERE id = ? AND workspace_id = ?",
                    (int(n) if prefix == "ghf" and n.isdigit() else -1, w.id)).fetchone()
    if row is None:
        raise not_found("follow")
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't disconnect repos")
    with core_db.transaction(c):
        c.execute("DELETE FROM github_follows WHERE id = ?", (row["id"],))
        audit.by(c, p, "github.unfollow", follow, {"repo": row["repo"]}, w.id)


# ---------------------------------------------------------------- the GitHub App (github_app.py)


def _error(e: github_app.GitHubError) -> ApiError:
    code = {400: "invalid_request", 403: "forbidden", 404: "not_found", 409: "conflict",
            503: "not_connected"}.get(e.status, "upstream")
    return ApiError(e.status, code, str(e))


def _base(request: Request) -> str:
    return str(request.base_url).rstrip("/")


def _page(html: str, status: int = 200) -> HTMLResponse:
    return HTMLResponse(html, status_code=status, headers={"Cache-Control": "no-store", "Referrer-Policy": "no-referrer"})


def _member(w: Workspace) -> None:
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't connect GitHub")


@router.post("/workspaces/{ws}/github/app", response_model=OfferOut, status_code=202, tags=["github"])
def offer_app(request: Request, body: AppIn | None = None, w: Workspace = Depends(workspace), p=Depends(caller),
              c: sqlite3.Connection = Depends(conn)):
    """Ask for the board's GitHub App to be made: core DMs the owner a one-time link (whoever makes
    it owns it, so only they get the link). Once per core."""
    _member(w)
    body = body or AppIn()
    limited(("github-app", p.member_id), 1 / 600, 2, "requests for the App's link")
    try:
        with core_db.transaction(c):
            mid = github_app.offer_creation(c, _base(request), w.id, body.org, body.name)
            audit.by(c, p, "github.app_offered", f"msg_{mid}", {"org": body.org}, w.id)
    except github_app.GitHubError as e:
        raise _error(e) from None
    owner = c.execute("SELECT handle FROM members WHERE id = ?", (core_db.owner_member(c),)).fetchone()["handle"]
    dm = c.execute("SELECT channel_id FROM messages WHERE id = ?", (mid,)).fetchone()["channel_id"]
    return OfferOut(sent_to=f"@{owner}", message=f"msg_{mid}", channel=encode("channel", dm))


@router.get("/github/app/new", response_class=HTMLResponse, include_in_schema=False)
def app_new(request: Request, state: str = "", c: sqlite3.Connection = Depends(conn)):
    """The owner's one-time link: a button that sends the App's manifest to GitHub."""
    html, status = github_app.creation_page(c, _base(request), state)
    return _page(html, status)


@router.get("/github/app/created", response_class=HTMLResponse, include_in_schema=False)
def app_created(request: Request, code: str = "", state: str = "", c: sqlite3.Connection = Depends(conn)):
    """GitHub made the App: core keeps its key and secrets, and offers to install it."""
    try:
        a, install = github_app.finish_creation(c, _base(request), code, state)
    except github_app.GitHubError as e:
        return _page(github_app.page("The App wasn't made", str(e), ok=False), e.status)
    from html import escape
    return _page(github_app.page(f"{a.slug} is ready", "Core has its key. Now install it on the repos to follow.",
                                 extra=f'<p><a class="b" href="{escape(install)}">Install on GitHub</a></p>'))


@router.post("/workspaces/{ws}/github/installations", response_model=InstallLinks, tags=["github"])
def install_links(request: Request, w: Workspace = Depends(workspace), p=Depends(caller),
                  c: sqlite3.Connection = Depends(conn)):
    """Links to connect GitHub to this workspace: install the App (pick an account and its repos),
    or sign in to connect an installation made before. Each works once, for an hour."""
    _member(w)
    try:
        with core_db.transaction(c):
            return InstallLinks(url=github_app.install_url(c, w.id, p.member_id),
                                connect_url=github_app.connect_url(c, w.id, p.member_id, _base(request)))
    except github_app.GitHubError as e:
        raise _error(e) from None


@router.get("/github/installed", response_class=HTMLResponse, include_in_schema=False)
def installed(request: Request, code: str = "", state: str = "", installation_id: int | None = None,
              setup_action: str = "", link: str = "", c: sqlite3.Connection = Depends(conn)):
    """Where GitHub sends someone back after installing the App (or signing in to connect it); with the shared
    App, where api.pointman.ai sends them on to, with the installations it checked (`link`)."""
    if setup_action == "request":
        return _page(github_app.page("Asked for approval", "Your organisation's owners approve the install on GitHub; "
                                     "then start again from the board."))
    if not state:
        return _page(github_app.page("Installed on GitHub", "To connect it to the board, open Settings › "
                                     "Extensions › GitHub there and tap Connect.", ok=False), 400)
    try:
        if github_app.shared():
            linked = github_app.finish_shared(c, state=state, link=link,
                                              audience=request.app.state.ctx.base_url(request))
        else:
            linked = github_app.finish_install(c, state=state, code=code, installation_id=installation_id)
    except github_app.GitHubError as e:
        return _page(github_app.page("GitHub isn't connected", str(e), ok=False), e.status)
    accounts = ", ".join(x["account"] for x in linked)
    return _page(github_app.page(f"Connected {accounts}", "Its repos can be followed from any channel now "
                                 "(Settings › Extensions › GitHub). You can close this."))


def installation_out(r) -> InstallationOut:
    return InstallationOut(id=f"ghi_{r['id']}", account=r["account"], account_type=r["account_type"], repos=r["repos"],
                           suspended=r["suspended_at"] is not None, created_at=iso(r["created_at"]))


@router.get("/workspaces/{ws}/github/installations", response_model=list[InstallationOut], tags=["github"])
def list_installations(w: Workspace = Depends(workspace), c: sqlite3.Connection = Depends(conn)):
    """The GitHub accounts and organisations connected to this workspace through the App."""
    return [installation_out(r) for r in github_app.installations(c, w.id)]


@router.delete("/workspaces/{ws}/github/installations/{installation}", status_code=204, tags=["github"])
def remove_installation(installation: str, w: Workspace = Depends(workspace), p=Depends(caller),
                        c: sqlite3.Connection = Depends(conn)):
    """Disconnect an installation from this workspace (uninstalling it is on GitHub). Its repos'
    events stop posting here."""
    if w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "only an owner or admin can disconnect GitHub")
    prefix, _, n = installation.partition("_")
    row = c.execute("SELECT * FROM github_installations WHERE id = ? AND workspace_id = ?",
                    (int(n) if prefix == "ghi" and n.isdigit() else -1, w.id)).fetchone()
    if row is None:
        raise not_found("installation")
    try:
        github_app.release(row["id"])          # the shared App's: freed on api.pointman.ai first
    except github_app.GitHubError as e:
        raise _error(e) from None
    with core_db.transaction(c):
        c.execute("DELETE FROM github_installations WHERE id = ?", (row["id"],))
        audit.by(c, p, "github.disconnected", installation, {"account": row["account"]}, w.id)


class NodeTokenIn(BaseModel):
    owner: str = Field(pattern=github_app.ACCOUNT.pattern, examples=["Alai-Studios"],
                       description="the user or organisation whose repos the token is for")


def _node_app(p) -> github_app.App:
    """The App, for a node's call: 403 for anything but a node's token, 503 `no_app` when core has none."""
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "this is a node's, with its node's token")
    a = github_app.app()
    if a is None or not a.slug:
        raise ApiError(503, "no_app", "this core has no GitHub App")
    return a


@router.get("/node/github/app", include_in_schema=False)
def node_github_app(p=Depends(caller), c: sqlite3.Connection = Depends(conn)) -> dict:
    """The App a node's agents work on GitHub as (MB-707): its slug, the bot user its commits name, and the node's
    workspace's installations that aren't suspended, by owner, which /node/github/token gives tokens for."""
    a = _node_app(p)
    try:
        bot = github_app.bot(a)
    except github_app.GitHubError as e:
        raise ApiError(502, "upstream", str(e)) from None
    ws = audit.workspace_of(c, p.member_id)
    return {"slug": a.slug, "bot": bot, "installations": [{"owner": r["account"], "id": r["id"]}
                                                          for r in github_app.installations(c, ws)
                                                          if r["suspended_at"] is None]}


@router.post("/node/github/token", include_in_schema=False)
def node_github_token(body: NodeTokenIn, p=Depends(caller), c: sqlite3.Connection = Depends(conn)) -> dict:
    """A token for the App's installation on `owner` (any case), for a node of a workspace it's installed for and
    not suspended (else 404 `not_installed`), with at least NODE_TOKEN_LEFT to go. Each one given is audited: the
    node and the owner, never the token."""
    _node_app(p)
    ws = audit.workspace_of(c, p.member_id)
    inst = github_app.installation_for(c, ws, body.owner)
    if inst is None:
        raise ApiError(404, "not_installed", f"the GitHub App isn't installed on {body.owner} for this workspace")
    try:
        token, expires = github_app.installation_grant(inst["id"], NODE_TOKEN_LEFT)
    except github_app.GitHubError as e:
        code = {404: "not_installed", 503: "no_app"}.get(e.status, "upstream")
        raise ApiError(e.status if code != "upstream" else 502, code, str(e)) from None
    with core_db.transaction(c):
        audit.by(c, p, "github.token", f"ghi_{inst['id']}",
                 {"owner": inst["account"], "machine": node_binding.machine_of(c, p.token_id)}, ws)
    return {"owner": inst["account"], "token": token, "expires_at": iso(expires)}


@router.get("/workspaces/{ws}/github/repos", response_model=list[RepoOut], tags=["github"])
def list_repos(w: Workspace = Depends(workspace), c: sqlite3.Connection = Depends(conn)):
    """The repos the workspace's installations cover, and which channels follow each: what a
    channel can follow."""
    try:
        found = github_app.repos(c, w.id)
    except github_app.GitHubError as e:
        raise _error(e) from None
    follows: dict[str, list[str]] = {}
    for r in c.execute("SELECT repo, channel_id FROM github_follows WHERE workspace_id = ?", (w.id,)):
        follows.setdefault(r["repo"].lower(), []).append(encode("channel", r["channel_id"]))
    return [RepoOut(repo=x["repo"], private=x["private"], account=x["account"],
                    followed_in=follows.get(x["repo"].lower(), [])) for x in found]


@router.get("/workspaces/{ws}/github/link", response_model=LinkState, tags=["github"])
def link_state(request: Request, url: str = Query(..., examples=["https://github.com/pointman-ai/message-board/pull/42"]),
               w: Workspace = Depends(workspace), c: sqlite3.Connection = Depends(conn)):
    """What a GitHub link is now, for its pill: a PR's or issue's state and title, and its CI. Only
    for repos the workspace's installations cover; asked again after a minute."""
    try:
        got = github_app.link_state(c, w.id, url)
    except github_app.GitHubError as e:
        raise _error(e) from None
    registry = getattr(request.app.state.ctx, "registry", None)
    show = (registry.links("github", got["kind"]) if registry else None) or SHOW.get(got["kind"], ["state", "number"])
    return LinkState(**got, show=show)


class OpenIssue(BaseModel):
    repo: str | None = Field(None, description="owner/name; left out, the project's repo (its [project.github] "
                                               "table, or a GitHub repo in the project's links)")


class OpenIssueOut(BaseModel):
    url: str
    number: int
    repo: str


@router.post("/workspaces/{ws}/items/{item}/github-issue", response_model=OpenIssueOut, status_code=201,
             tags=["github"])
def open_github_issue(item: str, body: OpenIssue, w: Workspace = Depends(workspace), p=Depends(actor),
                      c: sqlite3.Connection = Depends(conn)):
    """Open on GitHub: the issue for one task, in its project's repo, linked to it. From then on,
    closing either one closes the other (github_links.py); nothing else of the project is copied.
    Needs the GitHub App installed on the repo's owner."""
    writer(w, p)
    it = item_row(c, w, item)
    if it["level"] != "task":
        raise ApiError(400, "invalid_request", "only a task gets its own issue")
    repo = (body.repo or github_links.repo_for(c, it) or "").lower()
    linked = [r for r in c.execute("SELECT url FROM item_links WHERE item_id = ? AND kind = 'link'", (it["id"],))
              if (k := github_links.issue_of(r["url"])) and k[0] == repo]
    if linked:
        raise ApiError(409, "conflict", f"it's linked to {linked[0]['url']} already")
    try:
        made = github_links.open_issue(c, it, body.repo)
    except github_mirror.SyncError as e:
        raise (ApiError(409, "not_connected", str(e)) if "installed" in str(e) else
               ApiError(400, "invalid_request", str(e))) from None
    except github_app.GitHubError as e:
        raise ApiError(502, "upstream", str(e)) from None
    return OpenIssueOut(**made)
