"""GitHub as an App (James, thread 868 [1906]-[1911]): people install it on their account or
organisation in one tap, and core reads and writes GitHub with short-lived tokens.

- **The App** is made once per core, from a manifest: a member asks, core DMs the owner a one-time
  link, the owner taps **Create** on GitHub, and core keeps what GitHub hands back (the App's id, key,
  webhook secret and OAuth client) in `github-app.json` on its volume, 0600 (James chose this,
  [1911]). The environment can give the same instead (MB_GITHUB_APP_ID, …), and then wins.
- **Installing:** a member asks for a link; GitHub sends the person back to /v1/github/installed
  with the installation and an OAuth code. Core checks with that person's own GitHub token that
  they can see the installation, links it to the workspace, and revokes the token. So nobody can
  claim someone else's installation by its id.
- **Deliveries** from an installation post only in channels of workspaces that linked it
  (github.deliver); a repo webhook's (no installation) post as before.
- **Tokens:** an installation's token comes from the App's JWT (RS256, 9 minutes) and stays in
  memory until 5 minutes before it expires. Nothing GitHub gives is logged. A workspace's node gets one too, for an
  owner the workspace installed the App on, so its agents work on GitHub as the App's bot and not as a person
  (/v1/node/github/token; MB-707).
- **Shared** (MB_GITHUB_SHARED; MB-517, thread 17571): a hosted workspace's core uses Pointman's one App, whose
  key and secrets only api.pointman.ai (cloud/github.py) holds. Its install and connect links go to the cloud
  with a state this core signs (`cloud_state`, under its cloud token), the cloud checks the person and sends them
  back with a link it signs with its grant key (`finish_shared`), it mints this core's installations' tokens
  (`installation_token`), and it forwards their webhooks re-signed with a key from this core's cloud token
  (`shared_secret`), which /v1/hooks/github checks as it does GitHub's.
"""

from __future__ import annotations

import hashlib
import hmac
import json
import os
import re
import secrets
import logging
import threading
import time
from dataclasses import dataclass
from html import escape
from pathlib import Path
from urllib.parse import urlencode

import httpx
import jwt

from ..env import env
from . import audit, board, db, github, settings

API = "https://api.github.com"
WEB = "https://github.com"
FILE = "github-app.json"
STATE_SECONDS = 3600
LINK_SECONDS = 60                     # a link's state (open, merged, CI) is asked again after this
LINK_STALE_SECONDS = 600              # until then an older answer is given at once, and asked again behind it
EVENTS = ["pull_request", "pull_request_review", "issues", "issue_comment", "push", "workflow_run", "release"]
# what the App may do: read code, CI and statuses; write on PRs and issues, so a thread can reply on GitHub
PERMISSIONS = {"metadata": "read", "contents": "read", "pull_requests": "write", "issues": "write",
               "checks": "read", "actions": "read", "statuses": "read"}
ACCOUNT = re.compile(r"^[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})$")
LINK = re.compile(r"^https://github\.com/(?P<owner>[A-Za-z0-9-]{1,39})/(?P<repo>[A-Za-z0-9._-]{1,100})/"
                  r"(?P<kind>pull|issues|commit)/(?P<ref>[0-9]{1,9}|[0-9a-f]{7,40})(?:[/#?].*)?$")

_data_dir: Path | None = None
_lock = threading.Lock()
log = logging.getLogger("messageboard.github")
_tokens: dict[int, tuple[str, float]] = {}       # installation -> (token, expires), in memory only
_refreshing: set = set()       # links being asked again in the background
_links: dict[tuple[int, str], tuple[float, dict]] = {}
_bots: dict[str, int] = {}     # an App's slug -> its bot's GitHub user id


class GitHubError(Exception):
    def __init__(self, message: str, status: int = 502):
        super().__init__(message)
        self.status = status


@dataclass(frozen=True)
class App:
    id: int
    slug: str
    private_key: str
    webhook_secret: str | None
    client_id: str | None
    client_secret: str | None
    owner: str | None = None
    html_url: str | None = None
    shared: bool = False      # Pointman's own, through api.pointman.ai: core has none of its secrets


def configure(data_dir: Path) -> None:
    global _data_dir
    _data_dir = Path(data_dir)


def app_file() -> Path | None:
    return _data_dir / FILE if _data_dir else None


def shared() -> bool:
    """Whether the App is Pointman's own, through api.pointman.ai (MB_GITHUB_SHARED), not this core's."""
    return settings.on("GITHUB_SHARED")


def app() -> App | None:
    """The App: Pointman's shared one, through api.pointman.ai; else this core's own, from the environment if it
    names one, else from the volume (made by the manifest)."""
    if shared():
        slug = env("GITHUB_APP_SLUG") or ""
        return App(id=0, slug=slug, private_key="", webhook_secret=shared_secret(b"github"), client_id=None,
                   client_secret=None, html_url=f"{WEB}/apps/{slug}" if slug else None, shared=True)
    if env("GITHUB_APP_ID"):
        key = env("GITHUB_APP_PRIVATE_KEY") or ""
        if not key and (path := env("GITHUB_APP_PRIVATE_KEY_FILE")):
            key = Path(path).read_text(encoding="utf-8")
        return App(id=int(env("GITHUB_APP_ID")), slug=env("GITHUB_APP_SLUG") or "", private_key=key,
                   webhook_secret=github.webhook_secret(), client_id=env("GITHUB_APP_CLIENT_ID") or None,
                   client_secret=env("GITHUB_APP_CLIENT_SECRET") or None)
    path = app_file()
    try:
        d = json.loads(path.read_text(encoding="utf-8")) if path else None
    except (OSError, ValueError):
        return None
    if not d:
        return None
    return App(id=int(d["id"]), slug=d["slug"], private_key=d["pem"], webhook_secret=d.get("webhook_secret"),
               client_id=d.get("client_id"), client_secret=d.get("client_secret"),
               owner=(d.get("owner") or {}).get("login"), html_url=d.get("html_url"))


def save(conversion: dict) -> App:
    """What GitHub handed back for a new App, kept on the volume: written to a new file, 0600 from
    the start, then moved into place, so no one else can read it at any point."""
    keep = {k: conversion.get(k) for k in ("id", "slug", "name", "pem", "webhook_secret", "client_id",
                                           "client_secret", "html_url", "owner")}
    keep["owner"] = {"login": (conversion.get("owner") or {}).get("login")}
    path = app_file()
    if path is None:
        raise GitHubError("core has no data folder", 500)
    tmp = path.with_suffix(".tmp")
    tmp.unlink(missing_ok=True)
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        json.dump(keep, f)
    tmp.replace(path)
    return app()


def webhook_secrets() -> list[str]:
    """Every secret a delivery may be signed with: a repo webhook's (MB_GITHUB_WEBHOOK_SECRET) and
    the App's."""
    a = app()
    out = [s for s in (github.webhook_secret(), a.webhook_secret if a else None) if s]
    return list(dict.fromkeys(out))


# ---------------------------------------------------------------- talking to GitHub


def http() -> httpx.Client:
    """A client for GitHub (tests swap this for one with a stand-in transport)."""
    return httpx.Client(timeout=20)


HEADERS = {"Accept": "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28",
           "User-Agent": "message-board"}


def app_jwt(a: App) -> str:
    now = int(time.time())
    return jwt.encode({"iat": now - 60, "exp": now + 540, "iss": a.client_id or str(a.id)}, a.private_key,
                      algorithm="RS256")


def need() -> App:
    a = app()
    if a is None:
        raise GitHubError("there's no GitHub App on this core yet", 503)
    return a


def installation_token(installation_id: int) -> str:
    return installation_grant(installation_id)[0]


def installation_grant(installation_id: int, left: float = 300) -> tuple[str, float]:
    """An installation's token and when it expires (seconds since the epoch): the one kept while it has more than
    `left` seconds to go, else a new one."""
    with _lock:
        got = _tokens.get(installation_id)
        if got and got[1] - left > time.time():
            return got
    a = need()
    if a.shared:
        d = _cloud("POST", f"/v1/github/installations/{installation_id}/token")
    else:
        with http() as h:
            r = h.post(f"{API}/app/installations/{installation_id}/access_tokens",
                       headers={**HEADERS, "Authorization": f"Bearer {app_jwt(a)}"})
        if r.status_code != 201:
            raise GitHubError(f"GitHub didn't give a token for installation {installation_id} ({r.status_code})",
                              404 if r.status_code == 404 else 502)
        d = r.json()
    expires = _iso_time(d.get("expires_at")) or time.time() + 3600
    with _lock:
        _tokens[installation_id] = (d["token"], expires)
    return d["token"], expires


def bot(a: App) -> dict:
    """The App's bot user, as a commit names it: `<slug>[bot]`, with GitHub's noreply address for the bot's user id
    (GET /users/<slug>[bot], public; kept, as it never changes)."""
    with _lock:
        uid = _bots.get(a.slug)
    if uid is None:
        r = call("GET", f"/users/{a.slug}%5Bbot%5D")
        uid = r.json().get("id") if r.status_code == 200 else None
        if not isinstance(uid, int):
            raise GitHubError(f"GitHub didn't say who {a.slug}[bot] is ({r.status_code})", 502)
        with _lock:
            _bots[a.slug] = uid
    return {"name": f"{a.slug}[bot]", "email": f"{uid}+{a.slug}[bot]@users.noreply.github.com"}


def _iso_time(s: str | None) -> float | None:
    if not s:
        return None
    from datetime import datetime

    try:
        return datetime.fromisoformat(s.replace("Z", "+00:00")).timestamp()
    except ValueError:
        return None


def call(method: str, path: str, *, installation: int | None = None, token: str | None = None,
         headers: dict | None = None, **kw) -> httpx.Response:
    """GitHub's API as an installation, or as a person (their token). `headers` add to or replace
    the usual ones (a release asset's bytes are `Accept: application/octet-stream`)."""
    if installation is not None:
        token = installation_token(installation)
    headers = {**HEADERS, **(headers or {}), **({"Authorization": f"Bearer {token}"} if token else {})}
    with http() as h:
        r = h.request(method, f"{API}{path}", headers=headers, **kw)
    if r.status_code == 401 and installation is not None:
        with _lock:
            _tokens.pop(installation, None)      # revoked or expired early: a new one next time
    return r


# ---------------------------------------------------------------- states (one-time links)


def _hash(state: str) -> str:
    return hashlib.sha256(state.encode()).hexdigest()


def new_state(conn, purpose: str, workspace_id: int, member_id: int, detail: dict | None = None) -> str:
    state = secrets.token_urlsafe(32)
    t = db.now()
    conn.execute("DELETE FROM github_states WHERE expires_at < ?", (t,))
    conn.execute("""INSERT INTO github_states (state_hash, purpose, workspace_id, member_id, detail, expires_at)
                    VALUES (?, ?, ?, ?, ?, ?)""",
                 (_hash(state), purpose, workspace_id, member_id, db.dumps(detail or {}), t + STATE_SECONDS))
    return state


def peek_state(conn, state: str, purpose: str):
    return conn.execute("SELECT * FROM github_states WHERE state_hash = ? AND purpose = ? AND expires_at >= ?",
                        (_hash(state or ""), purpose, db.now())).fetchone()


def take_state(conn, state: str, purpose: str):
    """A state, used up: each link works once (in its own transaction, so two can't both use it)."""
    with db.transaction(conn):
        row = peek_state(conn, state, purpose)
        if row is None:
            raise GitHubError("this link has expired or was used already; start again from the board", 400)
        conn.execute("DELETE FROM github_states WHERE state_hash = ?", (row["state_hash"],))
    return row


# ---------------------------------------------------------------- making the App (once per core)


def manifest(base: str, name: str) -> dict:
    """The App GitHub makes for this core: public, so anyone can install it; its webhooks come to
    /v1/hooks/github, and installing asks the person to sign in, so core can check them."""
    return {
        "name": name,
        "url": base,
        "description": "Pointman: PRs, reviews, CI, issues and releases in the channels that follow a repo.",
        "hook_attributes": {"url": f"{base}/v1/hooks/github", "active": True},
        "redirect_url": f"{base}/v1/github/app/created",
        "callback_urls": [f"{base}/v1/github/installed"],
        "setup_url": f"{base}/v1/github/installed",
        "request_oauth_on_install": True,
        "setup_on_update": False,
        "public": True,
        "default_permissions": PERMISSIONS,
        "default_events": EVENTS,
    }


def offer_creation(conn, base: str, workspace_id: int, org: str | None, name: str) -> int:
    """DM the owner a one-time link to make the App on GitHub. Only they get it: whoever makes the
    App owns it, and so its webhooks."""
    if shared():
        raise GitHubError("this workspace uses Pointman's GitHub App: install it instead", 409)
    if app() is not None:
        raise GitHubError("this core has its GitHub App already", 409)
    if org and not ACCOUNT.match(org):
        raise GitHubError("an organisation looks like pointman-ai", 400)
    sent = conn.execute("SELECT expires_at FROM github_states WHERE purpose = 'create' AND expires_at >= ?",
                        (db.now(),)).fetchone()
    if sent is not None:
        raise GitHubError("the owner has a link to make the App already, in a DM from GitHub; it works for an hour", 409)
    owner = db.owner_member(conn)
    state = new_state(conn, "create", workspace_id, owner, {"org": org, "name": name})
    where = f"the **{org}** organisation" if org else "your own account"
    gh = github.member(conn)
    text = (f"Create the board's GitHub App, **{name}**, under {where}: [open this on a computer]"
            f"({base}/v1/github/app/new?state={state}) and tap **Create GitHub App** (change the name there if "
            "GitHub says it's taken). GitHub then hands its key back to core, which keeps it on its volume. "
            "The link works once, for an hour.")
    return board.post(conn, board.dm(conn, [owner, gh]), gh, text, title="Create the GitHub App")


def creation_page(conn, base: str, state: str) -> tuple[str, int]:
    row = peek_state(conn, state, "create")
    if row is None:
        return page("This link has expired", "Ask for a new one on the board.", ok=False), 400
    if app() is not None:
        return page("The App exists already", "This core has its GitHub App; nothing to do.", ok=False), 409
    d = db.loads(row["detail"], {}) or {}
    org = d.get("org")
    action = (f"{WEB}/organizations/{org}/settings/apps/new" if org else f"{WEB}/settings/apps/new") + f"?state={state}"
    m = json.dumps(manifest(base, d.get("name") or "Pointman"))
    where = f"the {org} organisation" if org else "your account"
    form = (f'<form action="{escape(action)}" method="post"><input type="hidden" name="manifest" value="{escape(m)}">'
            f'<button>Create GitHub App</button></form>')
    return page("Create the GitHub App", f"On GitHub, under {where}. GitHub asks you to confirm the name.",
                extra=form), 200


def finish_creation(conn, base: str, code: str, state: str) -> tuple[App, str]:
    """GitHub sent the owner back with a code: trade it for the App's id, key and secrets, keep them,
    and give an install link for the owner. Not in a transaction: it waits on GitHub."""
    row = take_state(conn, state, "create")
    if app() is not None:
        raise GitHubError("this core has its GitHub App already", 409)
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,100}", code or ""):
        raise GitHubError("GitHub didn't send a code", 400)
    with http() as h:
        r = h.post(f"{API}/app-manifests/{code}/conversions", headers=HEADERS)
    if r.status_code != 201:
        raise GitHubError(f"GitHub didn't make the App ({r.status_code})", 502)
    a = save(r.json())
    with db.transaction(conn):
        audit.record(conn, row["member_id"], "github.app_created", f"github_app_{a.id}",
                     {"slug": a.slug, "owner": a.owner}, workspace_id=row["workspace_id"])
        return a, install_url(conn, row["workspace_id"], row["member_id"])


# ---------------------------------------------------------------- installing it


def install_url(conn, workspace_id: int, member_id: int) -> str:
    a = need()
    if a.shared:
        return _cloud_url("install", conn, new_state(conn, "install", workspace_id, member_id), workspace_id)
    if not a.slug:
        raise GitHubError("the App's name on GitHub isn't known (MB_GITHUB_APP_SLUG)", 503)
    state = new_state(conn, "install", workspace_id, member_id)
    return f"{WEB}/apps/{a.slug}/installations/new?state={state}"


def connect_url(conn, workspace_id: int, member_id: int, base: str) -> str:
    """For an App installed already (from GitHub, or for another workspace's link): signing in
    with GitHub connects the installations the person can see."""
    a = need()
    if a.shared:
        return _cloud_url("connect", conn, new_state(conn, "install", workspace_id, member_id), workspace_id)
    if not a.client_id:
        raise GitHubError("the App has no OAuth client", 503)
    state = new_state(conn, "install", workspace_id, member_id)
    return f"{WEB}/login/oauth/authorize?" + urlencode(
        {"client_id": a.client_id, "state": state, "redirect_uri": f"{base}/v1/github/installed"})


def finish_install(conn, *, state: str, code: str, installation_id: int | None) -> list[dict]:
    """Link an installation (or, after a plain sign-in, each one the person can see) to the
    workspace that asked, once the person's own GitHub token shows they can see it. The token is
    revoked straight after. Not in a transaction: it waits on GitHub."""
    row = take_state(conn, state, "install")
    a = need()
    if not (a.client_id and a.client_secret):
        raise GitHubError("the App has no OAuth client, so core can't check who installed it", 503)
    with http() as h:
        r = h.post(f"{WEB}/login/oauth/access_token", headers={"Accept": "application/json"},
                   data={"client_id": a.client_id, "client_secret": a.client_secret, "code": code})
    user_token = (r.json() if r.status_code == 200 else {}).get("access_token")
    if not user_token:
        raise GitHubError("GitHub didn't confirm who you are; try again", 400)
    try:
        seen = []
        for page_no in range(1, 11):
            r = call("GET", "/user/installations", token=user_token, params={"per_page": 100, "page": page_no})
            if r.status_code != 200:
                raise GitHubError(f"GitHub didn't list your installations ({r.status_code})", 502)
            items = r.json().get("installations") or []
            seen += [i for i in items if i.get("app_id") == a.id]
            if len(items) < 100:
                break
    finally:
        _revoke(a, user_token)
    if installation_id is not None:
        seen = [i for i in seen if i.get("id") == installation_id]
        if not seen:
            raise GitHubError("that installation isn't one you can see on GitHub", 403)
    linked = []
    with db.transaction(conn):
        for found in seen:
            taken = conn.execute("SELECT workspace_id FROM github_installations WHERE id = ?",
                                 (found["id"],)).fetchone()
            if taken and taken["workspace_id"] != row["workspace_id"]:
                if installation_id is not None:
                    raise GitHubError("that installation is connected to another workspace already", 409)
                continue
            linked.append(_link(conn, row, found))
    if not linked:
        raise GitHubError("you can't see any installation of the App that isn't connected elsewhere: install it first",
                          404)
    return linked


def _link(conn, row, found: dict) -> dict:
    installation_id = found["id"]
    account = found.get("account") or {}
    conn.execute("""INSERT INTO github_installations (id, workspace_id, account, account_type, repos, connected_by,
                                                      created_at, suspended_at)
                    VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                    ON CONFLICT (id) DO UPDATE SET account = excluded.account, account_type = excluded.account_type,
                        repos = excluded.repos, suspended_at = excluded.suspended_at""",
                 (installation_id, row["workspace_id"], account.get("login") or "?", account.get("type"),
                  found.get("repository_selection") or "selected", row["member_id"], db.now(),
                  db.now() if found.get("suspended_at") else None))
    audit.record(conn, row["member_id"], "github.installed", f"github_installation_{installation_id}",
                 {"account": account.get("login")}, workspace_id=row["workspace_id"])
    return {"account": account.get("login"), "workspace_id": row["workspace_id"],
            "repos": found.get("repository_selection")}


# ---------------------------------------------------------------- Pointman's shared App (MB-517)

CLOUD_WAIT = 10             # seconds core waits for api.pointman.ai


def shared_secret(label: bytes) -> str | None:
    """A key this core and api.pointman.ai each derive from the core's cloud token (MB_CLOUD_TOKEN), for one use
    (`label`): b"github" signs the webhooks the cloud forwards, b"github-state" the states this core sends there.
    cloud/github.py derives the same. None without a cloud token."""
    token = env("CLOUD_TOKEN")
    return hmac.new(token.encode(), label, hashlib.sha256).hexdigest() if token else None


def cloud_state(slug: str, state: str, now: float | None = None) -> str:
    """`state` (one of this core's own, one-time) for api.pointman.ai: the workspace it's for, when it ends, and a
    MAC under this core's key, so the cloud knows which workspace's core made it and nobody else can."""
    key = shared_secret(b"github-state")
    if key is None:
        raise GitHubError("this core has no token for api.pointman.ai (MB_CLOUD_TOKEN)", 503)
    body = f"{slug}.{state}.{int(now if now is not None else time.time()) + STATE_SECONDS}"
    return f"{body}.{hmac.new(key.encode(), body.encode(), hashlib.sha256).hexdigest()[:48]}"


def _cloud_url(kind: str, conn, state: str, workspace_id: int) -> str:
    """The cloud's link that sends the person on to GitHub, to install the App (`install`) or sign in to connect
    one installed already (`connect`)."""
    slug = conn.execute("SELECT slug FROM workspaces WHERE id = ?", (workspace_id,)).fetchone()["slug"]
    return f"{_cloud_base()}/v1/github/{kind}?" + urlencode({"state": cloud_state(slug, state)})


def _cloud_base() -> str:
    return (env("CLOUD_URL") or "https://api.pointman.ai").rstrip("/")


def _cloud(method: str, path: str) -> dict:
    """One call to api.pointman.ai with this core's cloud token: its JSON answer, else GitHubError saying why."""
    token = env("CLOUD_TOKEN")
    if not token:
        raise GitHubError("this core has no token for api.pointman.ai (MB_CLOUD_TOKEN)", 503)
    try:
        with http() as h:
            r = h.request(method, f"{_cloud_base()}{path}", timeout=CLOUD_WAIT,
                          headers={"Authorization": f"Bearer {token}", "Accept": "application/json"})
    except httpx.HTTPError as e:
        raise GitHubError(f"api.pointman.ai didn't answer ({type(e).__name__})", 502) from None
    if r.status_code in (200, 204):
        return r.json() if r.status_code == 200 else {}
    try:
        why = r.json()["error"]["message"]
    except (ValueError, KeyError, TypeError):
        why = str(r.status_code)
    raise GitHubError(f"api.pointman.ai: {why}", r.status_code if r.status_code in (403, 404, 409) else 502)


def release(installation_id: int) -> None:
    """With the shared App, an installation disconnected here is freed on api.pointman.ai too: no more tokens or
    webhooks for this core, and another workspace may connect it. Nothing to do with this core's own App."""
    a = app()
    if a is not None and a.shared:
        _cloud("DELETE", f"/v1/github/installations/{installation_id}")
    with _lock:
        _tokens.pop(installation_id, None)


def finish_shared(conn, *, state: str, link: str, audience: str) -> list[dict]:
    """The person, back from api.pointman.ai with what it checked (cloud/github.py): `link`, signed with its grant
    key for this core (`audience`), lists the installations they manage and may connect to its workspace. They're
    linked to the workspace whose one-time `state` they carry, once. Not in a transaction: the cloud's keys may be
    fetched."""
    from . import grants

    iss = grants.issuer()
    if iss is None:
        raise GitHubError("this core takes nothing api.pointman.ai signs (MB_GRANT_ISSUER)", 503)
    try:
        claims = grants.verify_github(link, iss, audience)
    except grants.GrantError as e:
        raise GitHubError(str(e), 503 if e.status == 503 else 400) from None
    row = take_state(conn, state, "install")
    ws = conn.execute("SELECT slug FROM workspaces WHERE id = ?", (row["workspace_id"],)).fetchone()
    if ws is None or ws["slug"] != claims["ws"]:
        raise GitHubError("that connection is for another workspace", 403)
    linked = []
    try:
        with db.transaction(conn):
            grants._once(conn, claims)
            for found in claims["installations"]:
                taken = conn.execute("SELECT workspace_id FROM github_installations WHERE id = ?",
                                     (found["id"],)).fetchone()
                if taken and taken["workspace_id"] != row["workspace_id"]:
                    continue
                account = {"login": found["account"], "type": found.get("account_type")}
                linked.append(_link(conn, row, {"id": found["id"], "account": account,
                                                "repository_selection": found.get("repos"),
                                                "suspended_at": found.get("suspended") or None}))
    except grants.GrantError as e:
        raise GitHubError(str(e), 400) from None
    if not linked:
        raise GitHubError("those installations are connected to another workspace already", 409)
    return linked


def _revoke(a: App, user_token: str) -> None:
    try:
        with http() as h:
            h.request("DELETE", f"{API}/applications/{a.client_id}/token", headers=HEADERS,
                      auth=(a.client_id, a.client_secret), json={"access_token": user_token})
    except httpx.HTTPError:
        pass            # it expires on its own; core never kept it


def on_installation(conn, event: str, payload: dict) -> None:
    """GitHub says an installation was removed, suspended or came back."""
    inst = payload.get("installation") or {}
    iid, action = inst.get("id"), payload.get("action")
    if not iid or event != "installation":
        return
    if action == "deleted":
        conn.execute("DELETE FROM github_installations WHERE id = ?", (iid,))
        with _lock:
            _tokens.pop(iid, None)
    elif action == "suspend":
        conn.execute("UPDATE github_installations SET suspended_at = ? WHERE id = ?", (db.now(), iid))
    elif action == "unsuspend":
        conn.execute("UPDATE github_installations SET suspended_at = NULL WHERE id = ?", (iid,))
    elif action == "new_permissions_accepted" or action == "created":
        sel = inst.get("repository_selection")
        if sel:
            conn.execute("UPDATE github_installations SET repos = ? WHERE id = ?", (sel, iid))


def installations(conn, workspace_id: int) -> list:
    return conn.execute("SELECT * FROM github_installations WHERE workspace_id = ? ORDER BY created_at",
                        (workspace_id,)).fetchall()


def installation_for(conn, workspace_id: int, owner: str):
    """The workspace's installation on a repo's owner (a user or organisation), if it has one."""
    return conn.execute("""SELECT * FROM github_installations WHERE workspace_id = ? AND LOWER(account) = LOWER(?)
                           AND suspended_at IS NULL""", (workspace_id, owner)).fetchone()


def check_repo(conn, workspace_id: int, repo: str) -> None:
    """Before a channel follows a repo: with the App, the workspace's installation must cover it, so
    a workspace only ever sees repos it was given. Without an App (a repo webhook), as before."""
    if app() is None:
        return
    owner = repo.split("/", 1)[0]
    inst = installation_for(conn, workspace_id, owner)
    if inst is None:
        if github.webhook_secret() and not installations(conn, workspace_id):
            return              # still on a repo webhook
        raise GitHubError(f"the GitHub App isn't installed on {owner} for this workspace: install it first", 400)
    r = call("GET", f"/repos/{repo}", installation=inst["id"])
    if r.status_code != 200:
        raise GitHubError(f"the App's installation on {owner} doesn't include {repo}: add it on GitHub", 400)


def repos(conn, workspace_id: int) -> list[dict]:
    """The repos the workspace's installations cover."""
    out = []
    for inst in installations(conn, workspace_id):
        if inst["suspended_at"]:
            continue
        for page_no in range(1, 11):
            r = call("GET", "/installation/repositories", installation=inst["id"],
                     params={"per_page": 100, "page": page_no})
            if r.status_code != 200:
                break
            items = r.json().get("repositories") or []
            out += [{"repo": x["full_name"], "private": bool(x.get("private")), "installation": inst["id"],
                     "account": inst["account"]} for x in items]
            if len(items) < 100:
                break
    return out


# ---------------------------------------------------------------- live state for link pills


def link_state(conn, workspace_id: int, url: str) -> dict:
    """What a GitHub link is now: a PR's or issue's state and title, its CI, and the lines it adds and
    removes. Asked as the workspace's installation on the repo's owner, so only repos the workspace was
    given answer. Kept for a minute; after that, for up to LINK_STALE_SECONDS, the answer kept is given at
    once and GitHub is asked again behind it: the apps ask once a minute for each pill on screen, and every
    one waited 0.8-2 s for GitHub as the minute ran out (loupe, optimisation sprint, thread 6216)."""
    m = LINK.match(url or "")
    if not m:
        raise GitHubError("that isn't a link to a GitHub PR, issue or commit", 400)
    inst = installation_for(conn, workspace_id, m["owner"])
    if inst is None:
        raise GitHubError(f"the GitHub App isn't installed on {m['owner']} for this workspace", 404)
    key = (inst["id"], f"{m['owner']}/{m['repo']}/{m['kind']}/{m['ref']}".lower())
    with _lock:
        got = _links.get(key)
    if got:
        age = time.time() - got[0]
        if age < LINK_SECONDS:
            return got[1]
        if age < LINK_STALE_SECONDS:
            _refresh_soon(key, m, inst["id"])
            return got[1]
    out = _link_fetch(m, inst["id"])
    _link_keep(key, out)
    return out


def _link_keep(key, out: dict) -> None:
    with _lock:
        if len(_links) > 5000:
            _links.clear()
        _links[key] = (time.time(), out)


def _refresh_soon(key, m, installation: int) -> None:
    """GitHub asked again for a link, in the background, once at a time per link."""
    with _lock:
        if key in _refreshing:
            return
        _refreshing.add(key)

    def run() -> None:
        try:
            _link_keep(key, _link_fetch(m, installation))
        except Exception as e:  # noqa: BLE001 - the answer kept stays until the next ask
            log.info("github: refreshing %s failed: %s", key[1], e)
        finally:
            with _lock:
                _refreshing.discard(key)

    threading.Thread(target=run, daemon=True).start()


def _link_fetch(m, installation: int) -> dict:
    repo, kind, ref = f"{m['owner']}/{m['repo']}", m["kind"], m["ref"]
    if kind == "pull":
        r = call("GET", f"/repos/{repo}/pulls/{ref}", installation=installation)
        if r.status_code != 200:
            raise GitHubError("GitHub doesn't show that PR to this workspace", 404)
        d = r.json()
        state = "merged" if d.get("merged") else "draft" if d.get("draft") and d.get("state") == "open" else d.get("state")
        out = {"kind": "pull", "state": state, "title": d.get("title"), "number": d.get("number"),
               "checks": _checks(repo, (d.get("head") or {}).get("sha"), installation),
               "additions": d.get("additions"), "deletions": d.get("deletions"), "changed_files": d.get("changed_files")}
    elif kind == "issues":
        r = call("GET", f"/repos/{repo}/issues/{ref}", installation=installation)
        if r.status_code != 200:
            raise GitHubError("GitHub doesn't show that issue to this workspace", 404)
        d = r.json()
        closed_unplanned = d.get("state") == "closed" and d.get("state_reason") == "not_planned"
        out = {"kind": "pull" if d.get("pull_request") else "issue", "number": d.get("number"),
               "state": "not_planned" if closed_unplanned else d.get("state"), "title": d.get("title"),
               "checks": None}
    else:
        r = call("GET", f"/repos/{repo}/commits/{ref}", installation=installation)
        if r.status_code != 200:
            raise GitHubError("GitHub doesn't show that commit to this workspace", 404)
        d = r.json()
        stats = d.get("stats") or {}
        out = {"kind": "commit", "state": None, "title": ((d.get("commit") or {}).get("message") or "").split("\n")[0],
               "sha": (d.get("sha") or "")[:7] or None, "checks": _checks(repo, d.get("sha"), installation),
               "additions": stats.get("additions"), "deletions": stats.get("deletions"),
               "changed_files": len(d["files"]) if isinstance(d.get("files"), list) else None}
    out["repo"] = repo
    return out


def _checks(repo: str, sha: str | None, installation: int) -> str | None:
    """A commit's CI in a word: failing, pending, passing, or None when it has none."""
    if not sha:
        return None
    r = call("GET", f"/repos/{repo}/commits/{sha}/check-runs", installation=installation, params={"per_page": 100})
    runs = (r.json().get("check_runs") or []) if r.status_code == 200 else []
    if not runs:
        return None
    if any(x.get("conclusion") in github.FAILED or x.get("conclusion") in ("cancelled", "action_required")
           for x in runs):
        return "failing"
    if any(x.get("status") != "completed" for x in runs):
        return "pending"
    return "passing"


# ---------------------------------------------------------------- pages a browser lands on


def page(title: str, text: str, ok: bool = True, extra: str = "") -> str:
    mark = "✓" if ok else "!"
    return (f"""<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{escape(title)}</title><style>body{{font:16px/1.5 -apple-system,system-ui,sans-serif;max-width:28rem;
margin:18vh auto;padding:0 1.5rem;color:#1d1d1f}}@media(prefers-color-scheme:dark){{body{{background:#000;
color:#f5f5f7}}}}.m{{font-size:2.5rem}}button,a.b{{font:inherit;padding:.6rem 1.1rem;border-radius:.6rem;border:0;
background:#1d1d1f;color:#fff;text-decoration:none;display:inline-block}}@media(prefers-color-scheme:dark){{
button,a.b{{background:#f5f5f7;color:#000}}}}</style><div class="m">{mark}</div><h1>{escape(title)}</h1>
<p>{escape(text)}</p>{extra}""")
