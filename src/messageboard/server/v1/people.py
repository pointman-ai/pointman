"""You, your apps, your workspaces, their members and nodes."""

from __future__ import annotations

import asyncio
import json
import logging
import sqlite3
import time

from fastapi import APIRouter, Depends, Query, Request, Response

from .. import (agent_registry, answer, audit, avatars, board, db as core_db, devices, ext_scope, extension_releases,
                grants, machines, names, node_binding, node_settings, pairing, sessions, vault)
from .common import FAILED_AUTH, ApiError, Workspace, caller, conn, decode, encode, iso, limited, not_found, person, workspace
from .models import (ApiCallOut, AppOut, AuditOut, Grant, Granted, GrantedMember, MachineDecision, MachineKeyOut, MeChanges,
                     MeOut, MemberOut, MyNodeOut, NodeOut, MemberChanges, NewNode, NewPairing, NodeMade, NodePublishingOut, Page, ResidentSessionOut, SessionUsageOut, Pair, Paired, PairingOut, ProgressOut, SessionOut, StatusCountsOut, StatusOut, PublishingFailureOut, PublishingJobOut,
                     PushDevice, PushRegistered, Removal, Removed, RoleChange, RoleChanged, WorkspaceOut)

router = APIRouter()
log = logging.getLogger("messageboard.v1.people")
ONLINE_SECONDS = 90
USAGE_SEEN = 300                    # a session's usage shows while its node reported it this recently


def workspaces_of(c: sqlite3.Connection, member_id: int) -> list[WorkspaceOut]:
    return [WorkspaceOut(id=encode("workspace", r["id"]), slug=r["slug"], name=r["name"], role=r["role"],
                         trace_days=r["trace_days"])
            for r in c.execute("""SELECT w.id, w.slug, w.name, m.role, w.trace_days FROM workspaces w
                                  JOIN workspace_members m ON m.workspace_id = w.id
                                  WHERE m.member_id = ? ORDER BY w.id""", (member_id,))]


def app_out(r, current_id: int | None) -> AppOut:
    return AppOut(id=encode("app", r["id"]), name=r["name"], created_at=iso(r["created_at"]),
                  last_used_at=iso(r["last_used"]), current=r["id"] == current_id, device=r["paired_at"] is not None)


def picture(request: Request, sha: str | None) -> str | None:
    return request.app.state.ctx.media_url(sha, "avatar.webp") if sha else None


@router.get("/me", response_model=MeOut, tags=["you"])
def me(request: Request, p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """Who this token is: the person (or agent, or node), their profile, their workspaces, and the
    app it's from."""
    row = c.execute("SELECT * FROM tokens WHERE id = ?", (p.token_id,)).fetchone()
    m = board.member(c, p.member_id)
    return MeOut(id=encode("member", p.member_id), handle=m["handle"], name=m["name"], kind=p.kind,
                 description=m["description"], avatar_url=picture(request, m["avatar_sha"]),
                 workspaces=workspaces_of(c, p.member_id),
                 app=app_out(row, p.token_id) if row is not None and p.token_kind == "app" else None)


@router.patch("/me", response_model=MeOut, tags=["you"])
def edit_me(body: MeChanges, request: Request, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Your name, handle (unique, at most once a day) and profile's description. Agents change
    theirs over MCP (update_me)."""
    with core_db.transaction(c):
        if body.handle or body.name:
            m = board.member(c, p.member_id)
            board.rename(c, p.member_id, body.handle or m["handle"], body.name or m["name"])
        if body.description is not None:
            board.set_description(c, p.member_id, body.description)
    return me(request, p, c)


@router.put("/me/avatar", response_model=MeOut, tags=["you"],
            openapi_extra={"requestBody": {"required": True, "content": {
                "image/*": {"schema": {"type": "string", "format": "binary"}}}}})
async def set_avatar(request: Request, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Your picture, from a photo (the body, up to 20 MB): kept as a 512 px square."""
    data = await request.body()
    if len(data) > 20 << 20:
        raise ApiError(413, "invalid_request", "a picture can be up to 20 MB")
    try:
        webp = await asyncio.to_thread(avatars.square, data)
        await asyncio.to_thread(avatars.store, c, request.app.state.ctx.storage, p.member_id, webp)
    except avatars.AvatarError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return me(request, p, c)


@router.delete("/me/avatar", response_model=MeOut, tags=["you"])
def remove_avatar(request: Request, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Take your picture away: your initials show instead."""
    c.execute("UPDATE members SET avatar_sha = NULL WHERE id = ?", (p.member_id,))
    return me(request, p, c)


@router.post("/me/push", response_model=PushRegistered, tags=["you"])
def register_push(body: PushDevice, request: Request, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """This phone's APNs token, so core can notify you (mentions, DMs, decisions). Sending it again
    is the same as once."""
    c.execute("""INSERT INTO push_devices (token, device_name, environment, member_id, created_at, topic)
                 VALUES (?, ?, ?, ?, ?, ?)
                 ON CONFLICT(token) DO UPDATE SET device_name = excluded.device_name,
                 environment = excluded.environment, member_id = excluded.member_id, topic = excluded.topic""",
              (body.token, body.device_name or p.name, body.environment, p.member_id, core_db.now(), body.topic))
    return PushRegistered(enabled=bool(request.app.state.ctx.notifier.enabled))


@router.post("/me/pairings", response_model=PairingOut, status_code=201, tags=["you"])
def new_pairing(body: NewPairing, request: Request, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """A one-time code to sign a new device in as you (an iPad, a second phone): show `link` as a QR.
    It works once, for 10 minutes; the device gets its own app, which you can sign out on its own."""
    from urllib.parse import quote

    try:
        code, expires = pairing.new_code(c, p.member_id, p.token_id, body.name)
    except pairing.PairingError as e:
        raise ApiError(429, "rate_limited", str(e)) from None
    base = request.app.state.ctx.base_url(request)
    return PairingOut(code=code, link=f"pointman://pair?url={quote(base, safe='')}&code={code}", expires_at=iso(expires))


@router.post("/pair", response_model=Paired, tags=["you"])
def pair(body: Pair, request: Request, c: sqlite3.Connection = Depends(conn)):
    """A new device trades a pairing code (from `POST /v1/me/pairings`) for its own app token. No
    token needed to ask; wrong codes count against the address, like unknown tokens."""
    address = request.client.host if request.client else "?"
    try:
        with core_db.transaction(c):
            token, member_id = pairing.redeem(c, body.code, body.name)
    except pairing.PairingError as e:
        limited(("unauthenticated", address), *FAILED_AUTH, "pairing attempts")
        raise ApiError(400, "invalid_request", str(e)) from None
    return Paired(token=token, member=board.member(c, member_id)["handle"])


@router.post("/auth/grant", response_model=Granted, tags=["you"])
def redeem_grant(body: Grant, request: Request, c: sqlite3.Connection = Depends(conn)):
    """A device signed in through api.pointman.ai trades the grant it got there for its own app token, already a
    device's, so there's no Let in (grants.py). Its person becomes a member at their first sign-in, and takes the
    grant's role each time. No token needed to ask; bad grants count against the address, like wrong pairing codes.
    401 `grant_expired` for a grant that's expired or used, `invalid_grant` for any other; 404 on a core that
    doesn't take grants (no MB_GRANT_ISSUER), or for a workspace it doesn't have."""
    if not (iss := grants.issuer()):
        raise ApiError(404, "not_found", "this core doesn't take sign-in grants: pair from one of your apps instead")
    address = request.client.host if request.client else "?"
    try:
        claims = grants.verify(body.grant, iss, request.app.state.ctx.base_url(request))
        with core_db.transaction(c):
            token, member_id, workspace_id = grants.sign_in(c, claims, body.device.name, body.device.kind)
    except grants.GrantError as e:
        if e.status == 401:
            limited(("unauthenticated", address), *FAILED_AUTH, "sign-in attempts")
        raise ApiError(e.status, e.code, str(e)) from None
    return Granted(token=token, member=GrantedMember(id=encode("member", member_id),
                                                     handle=board.member(c, member_id)["handle"]),
                   workspace=encode("workspace", workspace_id))


@router.post("/auth/revoke", response_model=Removed, include_in_schema=False)
def revoke_grant(body: Removal, request: Request, c: sqlite3.Connection = Depends(conn)):
    """api.pointman.ai shuts someone out (grants.py): with a removal it signed for this core, their member leaves
    the workspace, every token of theirs is deleted and the terminals those opened close. Not the apps': no token
    needed, and bad removals count against the address as bad grants do. 404 on a core that doesn't take grants."""
    if not (iss := grants.issuer()):
        raise ApiError(404, "not_found", "this core doesn't take sign-in grants")
    address = request.client.host if request.client else "?"
    try:
        claims = grants.verify_removal(body.removal, iss, request.app.state.ctx.base_url(request))
        with core_db.transaction(c):
            member_id, ids = grants.remove(c, claims)
    except grants.GrantError as e:
        if e.status == 401:
            limited(("unauthenticated", address), *FAILED_AUTH, "sign-in attempts")
        raise ApiError(e.status, e.code, str(e)) from None
    if ids:
        marks = ",".join("?" * len(ids))
        for t in c.execute(f"SELECT id FROM terminals WHERE token_id IN ({marks}) AND closed_at IS NULL", ids).fetchall():
            request.app.state.ctx.streams.terminals.close_now(t["id"], "removed from the workspace")
    return Removed(removed=member_id is not None, tokens=len(ids),
                   member=board.member(c, member_id)["handle"] if member_id is not None else None)


@router.post("/auth/role", response_model=RoleChanged, include_in_schema=False)
def change_role(body: RoleChange, request: Request, c: sqlite3.Connection = Depends(conn)):
    """api.pointman.ai gives a member a new role (grants.py), on the devices they're already in on as well as at
    their next sign-in. As the revoke route: not the apps', no token, bad changes count against the address."""
    if not (iss := grants.issuer()):
        raise ApiError(404, "not_found", "this core doesn't take sign-in grants")
    address = request.client.host if request.client else "?"
    try:
        claims = grants.verify_role(body.change, iss, request.app.state.ctx.base_url(request))
        with core_db.transaction(c):
            member_id, was = grants.set_role(c, claims)
    except grants.GrantError as e:
        if e.status == 401:
            limited(("unauthenticated", address), *FAILED_AUTH, "sign-in attempts")
        raise ApiError(e.status, e.code, str(e)) from None
    return RoleChanged(changed=member_id is not None, role=claims["role"], was=was,
                       member=board.member(c, member_id)["handle"] if member_id is not None else None)


@router.get("/me/progress", response_model=ProgressOut, tags=["you"])
def my_progress(tz: int = Query(0, ge=-840, le=840, description="minutes east of UTC"), p=Depends(caller),
                c: sqlite3.Connection = Depends(conn)):
    """Your days on the board, your current streak (in your time zone), decisions you've answered and
    posts, for the looks you unlock. Invites come with sign-in."""
    days = sorted({int((r[0] + tz * 60) // 86400) for r in c.execute(
        "SELECT created_at FROM messages WHERE author_id = ? AND deleted = 0", (p.member_id,))})
    today = int((core_db.now() + tz * 60) // 86400)
    streak, day = 0, today if today in days else today - 1
    have = set(days)
    while day in have:
        streak, day = streak + 1, day - 1
    answered = c.execute(f"""SELECT COUNT(*) FROM messages WHERE author_id = ? AND deleted = 0
                             AND {core_db.json_text('meta', 'answer.to')} IS NOT NULL""", (p.member_id,)).fetchone()[0]
    posts = c.execute("SELECT COUNT(*) FROM messages WHERE author_id = ? AND deleted = 0", (p.member_id,)).fetchone()[0]
    unlock = c.execute("SELECT unlock_all FROM members WHERE id = ?", (p.member_id,)).fetchone()[0]
    return ProgressOut(days_on_board=len(days), days_in_a_row=streak, decisions_answered=answered, posts=posts,
                       unlock_all=bool(unlock))


@router.get("/workspaces/{ws}/status", response_model=StatusOut, tags=["workspaces"])
def status(request: Request, w: Workspace = Depends(workspace), c: sqlite3.Connection = Depends(conn)):
    """Core's version, where it keeps files and its database, and this workspace's counts: files,
    versions, open notes and jobs, and the bytes its files use."""
    from ... import __version__
    from . import API_VERSION

    files = """SELECT a.id FROM assets a JOIN projects pr ON pr.id = a.project_id WHERE pr.workspace_id = ?"""
    r = c.execute(f"""SELECT (SELECT COUNT(*) FROM ({files}) f) AS files,
                             (SELECT COUNT(*) FROM versions WHERE asset_id IN ({files})) AS versions,
                             (SELECT COUNT(*) FROM notes WHERE asset_id IN ({files}) AND deleted = 0 AND resolved = 0)
                                 AS open_notes,
                             (SELECT COUNT(*) FROM requests WHERE workspace_id = ? AND status IN ('queued', 'running')
                                 AND substr(kind, 1, 6) != 'agent.' AND substr(kind, 1, 7) != 'secret_'
                                 AND substr(kind, 1, 6) != 'oauth_') AS open_jobs,
                             (SELECT COALESCE(SUM(b.size), 0) FROM blobs b WHERE b.held_on IS NULL AND b.sha256 IN (
                                 SELECT f.sha256 FROM files f JOIN versions v ON v.id = f.version_id
                                 WHERE v.asset_id IN ({files}))) AS bytes""",
                  (w.id, w.id, w.id, w.id, w.id)).fetchone()
    ctx = request.app.state.ctx
    return StatusOut(version=__version__, api=API_VERSION, storage=ctx.storage.kind,
                     database="postgres" if core_db.postgres() else "sqlite", time=iso(core_db.now()),
                     counts=StatusCountsOut(files=r["files"], versions=r["versions"], open_notes=r["open_notes"],
                                            open_jobs=r["open_jobs"], bytes_stored=r["bytes"]))


@router.get("/apps", response_model=list[AppOut], tags=["you"])
def list_apps(p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """The apps signed in as you, most recently used first."""
    return [app_out(r, p.token_id) for r in c.execute(
        "SELECT * FROM tokens WHERE member_id = ? AND kind = 'app' ORDER BY COALESCE(last_used, created_at) DESC",
        (p.member_id,))]


@router.delete("/apps/{app}", status_code=204, tags=["you"])
def sign_out_app(app: str, request: Request, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Sign an app out: its token stops working at once, and the terminals it opened close (only it held
    their keys). Signing out the app you're using works too."""
    row = c.execute("SELECT id, name FROM tokens WHERE id = ? AND member_id = ? AND kind = 'app'",
                    (decode("app", app), p.member_id)).fetchone()
    if row is None:
        raise not_found("app")
    with core_db.transaction(c):
        c.execute("DELETE FROM tokens WHERE id = ?", (row["id"],))
        audit.by(c, p, "app.sign_out", encode("app", row["id"]), {"name": row["name"]})
    for t in c.execute("SELECT id FROM terminals WHERE token_id = ? AND closed_at IS NULL", (row["id"],)).fetchall():
        request.app.state.ctx.streams.terminals.close_now(t["id"], "app signed out")    # a shell would wait forever
    return Response(status_code=204)


# ---------------------------------------------------------------- machines you add from a device (machines.py)

ADDING = (1 / 60, 10.0)         # machines a person adds (or tries to): 10 at once, then one a minute


def a_members_device(c: sqlite3.Connection, p) -> int:
    """The workspace a device's app adds machines to, its person's (the first, on a core with several), as long
    as they're a member there and not a guest."""
    if not pairing.is_device(c, p.token_id):
        raise ApiError(403, "forbidden", "only an app paired as a device adds or removes machines")
    ws = audit.workspace_of(c, p.member_id)
    row = c.execute("SELECT role FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                    (ws, p.member_id)).fetchone()
    if row is None or row["role"] not in ("owner", "admin", "member"):
        raise ApiError(403, "forbidden", "a workspace's guests don't add machines")
    return ws


@router.post("/me/nodes", response_model=NodeMade, status_code=201, tags=["you"])
def add_node(body: NewNode, request: Request, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """A machine of yours, from this device's app (the Mac app setting up its node): core makes the machine, yours,
    and its node's token, bound to it from the start and shown this once. The token is a node's (role daemon): a
    node's routes only, as the machine, never as you. The machine's key for secrets still waits for an owner's
    approval. 409 `machine_exists` for a name a machine has already, anyone's (core names machines across
    workspaces), and `machine_limit` past 5 of yours; 422 for a name a node can't have; 429 past 10 at once, then
    one a minute. A device's app, of a member and not a guest; audited as `node.token.create`."""
    ws = a_members_device(c, p)
    limited(("nodes.add", p.member_id), *ADDING, "machines added")
    streams = getattr(request.app.state.ctx, "streams", None)
    online = {n.machine for n in streams.nodes.values() if n.machine} if streams is not None else set()
    device = c.execute("""SELECT id FROM devices WHERE token_id = ? AND kind <> 'machine' AND replaced_by IS NULL
                          ORDER BY id DESC LIMIT 1""", (p.token_id,)).fetchone()
    try:
        with core_db.transaction(c):
            token, m = machines.add(c, p.member_id, ws, p.token_id, body.name, online,
                                    f"The node on {body.name}, @{p.handle}'s, added from {p.name}")
            audit.by(c, p, "node.token.create", m["machine"],
                     {"app": encode("app", p.token_id), "name": p.name,
                      "device": encode("device", device["id"]) if device else None}, ws)
    except machines.Refused as e:
        raise ApiError(422 if e.code == "invalid_request" else 409, e.code, e.message) from None
    except core_db.IntegrityError:
        # the same name added at the same moment: one of them made it
        raise ApiError(409, "machine_exists", f"there's a machine called {body.name} already") from None
    return NodeMade(token=token, machine=m["machine"])


@router.get("/me/nodes", response_model=list[MyNodeOut], tags=["you"])
def list_my_nodes(p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """The machines you added from your devices (POST /v1/me/nodes), oldest first."""
    apps = {r["id"] for r in c.execute("SELECT id FROM tokens WHERE member_id = ? AND kind = 'app'", (p.member_id,))}
    return [MyNodeOut(machine=m["machine"], created_at=iso(m["created_at"]),
                      app=encode("app", m["asked_by"]) if m["asked_by"] in apps else None,
                      last_seen_at=iso(m["last_used"])) for m in machines.of(c, p.member_id)]


@router.delete("/me/nodes/{machine}", status_code=204, tags=["you"])
def remove_node(machine: str, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Take a machine you added away, as you would a device: its node's token stops working at once, and core
    forgets what that token made the machine's (its binding, its key for secrets, its own device key, and the
    devices it pinned). Its name stays yours, to add it again. 404 for one that
    isn't yours. A device's app; audited as `node.token.revoke`."""
    if not pairing.is_device(c, p.token_id):
        raise ApiError(403, "forbidden", "only an app paired as a device adds or removes machines")
    with core_db.transaction(c):
        m = machines.remove(c, p.member_id, machine)
        if m is None:
            raise not_found("machine")
        audit.by(c, p, "node.token.revoke", machine, {"app": encode("app", p.token_id), "name": p.name},
                 m["workspace_id"])
    return Response(status_code=204)


@router.get("/workspaces", response_model=list[WorkspaceOut], tags=["workspaces"])
def list_workspaces(p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    return workspaces_of(c, p.member_id)


@router.get("/workspaces/{ws}", response_model=WorkspaceOut, tags=["workspaces"])
def get_workspace(w: Workspace = Depends(workspace)):
    return WorkspaceOut(id=encode("workspace", w.id), slug=w.slug, name=w.name, role=w.role)


MEMBER_SELECT = f"""SELECT m.id, m.handle, m.name, m.kind, m.last_seen, m.description, m.avatar_sha, w.role,
                          m.session_id, m.session_status, m.cwd, {names.machine_named('m.machine_id')},
                          pm.handle AS parent_handle, m.unlock_all, m.extension, m.shown,
                          {agent_registry.member_harness_columns()}
                   FROM members m JOIN workspace_members w ON w.member_id = m.id AND w.workspace_id = ?
                   {agent_registry.member_harness_joins()}
                   LEFT JOIN members pm ON pm.id = m.parent_id
                   WHERE m.despawned_at IS NULL"""


def members_out(c: sqlite3.Connection, x, w: Workspace, rows) -> list[MemberOut]:
    answer.members(rows, w.id if w is not None else None)
    streams = getattr(x, "streams", None)
    on_stream = {a.member_id for a in streams.apps.values()} if streams else set()
    recent = core_db.now() - board.LIVE_SECONDS      # (used the board in the last 10 minutes)
    return [MemberOut(id=encode("member", r["id"]), handle=r["handle"], name=r["name"], kind=r["kind"], role=r["role"],
                      online=r["id"] in on_stream or (r["last_seen"] or 0) > recent, last_seen_at=iso(r["last_seen"]),
                      description=r["description"],
                      avatar_url=x.media_url(r["avatar_sha"], "avatar.webp") if r["avatar_sha"] else None,
                      session=SessionOut(machine=r["machine"], folder=r["cwd"], open=r["session_status"] in sessions.OPEN,
                                         parent=r["parent_handle"]) if r["session_id"] else None)
            for r in rows]


def members_by_id(c: sqlite3.Connection, x, workspace_id: int, ids: list[int]) -> dict[int, MemberOut]:
    """These members as GET …/members lists them (the ones it leaves out, missing)."""
    if not ids:
        return {}
    hidden, args = board.unlisted_sql()
    rows = c.execute(MEMBER_SELECT + f" AND m.id IN ({','.join('?' * len(ids))}) AND m.id NOT IN ({hidden})",
                     (workspace_id, *ids, *args)).fetchall()
    return {r["id"]: m for r, m in zip(rows, members_out(c, x, None, rows))}


def member_row(c: sqlite3.Connection, x, w: Workspace, handle: str) -> MemberOut:
    row = c.execute(MEMBER_SELECT + " AND m.handle = ?", (w.id, handle.lstrip("@").lower())).fetchone()
    if row is None:
        raise not_found("member")
    return members_out(c, x, w, [row])[0]


@router.patch("/workspaces/{ws}/members/{handle}", response_model=MemberOut, tags=["workspaces"])
def edit_member(handle: str, body: MemberChanges, request: Request, w: Workspace = Depends(workspace),
                p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Change a member: open everything the apps unlock for them (testing). Owners and admins, through
    an app; audited."""
    if w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "a workspace's owners and admins change its members")
    m = member_row(c, request.app.state.ctx, w, handle)
    if body.unlock_all is not None:
        with core_db.transaction(c):
            c.execute("UPDATE members SET unlock_all = ? WHERE id = ?", (int(body.unlock_all), decode("member", m.id)))
            audit.by(c, p, "member.unlock_all", m.id, {"handle": m.handle, "on": body.unlock_all}, w.id)
    return member_row(c, request.app.state.ctx, w, handle)


@router.get("/workspaces/{ws}/members", response_model=list[MemberOut], tags=["workspaces"])
def list_members(request: Request, w: Workspace = Depends(workspace), c: sqlite3.Connection = Depends(conn)):
    """People, agents and robots in the workspace, in that order, each with their role, picture, description
    and whether they're here now. Agents taken away (/despawn) aren't listed, nor ones that have never
    posted and that nothing would answer for now (board.unlisted)."""
    # (those left out, in the read: most members are benches' and tests' sessions; VEL-9)
    hidden, args = board.unlisted_sql()
    rows = c.execute(MEMBER_SELECT + f" AND m.id NOT IN ({hidden}) ORDER BY m.kind = 'robot', m.kind = 'agent', m.handle",
                     (w.id, *args)).fetchall()
    return members_out(c, request.app.state.ctx, w, rows)


@router.get("/workspaces/{ws}/api-calls", response_model=list[ApiCallOut], tags=["workspaces"])
def list_api_calls(days: int = Query(1, ge=1, le=30), w: Workspace = Depends(workspace),
                   c: sqlite3.Connection = Depends(conn)):
    """Who still calls /api, and how often: by day, route and caller, the busiest first. /api goes once
    a day passes with none. Owners and admins."""
    if w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "for a workspace's owners and admins")
    since = time.strftime("%Y-%m-%d", time.gmtime(core_db.now() - (days - 1) * 86400))
    return [ApiCallOut(day=r["day"], method=r["method"], route=r["route"], caller=r["caller"], kind=r["kind"],
                       count=r["count"], last_at=iso(r["last_at"]))
            for r in c.execute("SELECT * FROM api_calls WHERE day >= ? ORDER BY day DESC, count DESC", (since,))]


@router.get("/workspaces/{ws}/audit", response_model=Page[AuditOut], tags=["workspaces"])
def list_audit(after: str | None = None, limit: int = Query(100, ge=1, le=500), w: Workspace = Depends(workspace),
               c: sqlite3.Connection = Depends(conn)):
    """Who did what, newest first: edits and deletes (with what the post said), apps signed out,
    tokens, machines approved, secrets revoked, agents spawned, runs stopped. Owners and admins only."""
    if w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "the audit is for the workspace's owners and admins")
    before = int(after.removeprefix("cur_")) if after and after.startswith("cur_") and after[4:].isdigit() else None
    rows = c.execute(f"""SELECT a.*, m.handle FROM audit a LEFT JOIN members m ON m.id = a.member_id
                         WHERE a.workspace_id = ? {"AND a.id < ?" if before else ""} ORDER BY a.id DESC LIMIT ?""",
                     (w.id, *([before] if before else []), limit + 1)).fetchall()
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[AuditOut](items=[AuditOut(at=iso(r["at"]), by=r["handle"], by_kind=r["token_kind"],
                                          app=encode("app", r["token_id"]) if r["token_kind"] == "app" else None,
                                          action=r["action"], target=r["target"],
                                          detail=core_db.loads(r["detail"], None)) for r in rows],
                          next=f"cur_{rows[-1]['id']}" if more else None)


@router.get("/workspaces/{ws}/nodes", response_model=list[NodeOut], tags=["nodes"])
def list_nodes(request: Request, w: Workspace = Depends(workspace), c: sqlite3.Connection = Depends(conn)):
    """The nodes that run this workspace's agents, online first. A node on the stream says so
    (`via: stream`), with the jobs it has taken over and its extensions."""
    return nodes_out(c, request.app.state.ctx, w.id)


def nodes_out(c: sqlite3.Connection, x, workspace_id: int) -> list[NodeOut]:
    """The workspace's nodes as GET …/nodes lists them."""
    now = core_db.now()
    streams = getattr(x, "streams", None)
    # by the token it connected with (stream.Node.token_name), which is the node's row here
    on_stream = {n.token_name: n.out() for n in streams.nodes.values()} if streams is not None else {}
    resident: dict[str, list[ResidentSessionOut]] = {}
    for r in c.execute("""SELECT mc.name AS machine, m.handle, r.state, r.state_since FROM resident_sessions r
                          JOIN machines mc ON mc.id = r.machine_id JOIN members m ON m.id = r.member_id
                          ORDER BY m.handle"""):
        resident.setdefault(r["machine"], []).append(ResidentSessionOut(
            handle=r["handle"], state=r["state"], state_since=iso(r["state_since"])))
    usage: dict[str, list[SessionUsageOut]] = {}
    for r in c.execute("""SELECT mc.name AS machine, m.handle, s.name, s.session_id, s.ram_mb, s.procs, s.top,
                                 s.scratch_mb, s.scratch_partial, s.seen_at FROM machine_sessions s
                          JOIN machines mc ON mc.id = s.machine_id LEFT JOIN members m ON m.id = s.member_id
                          WHERE s.seen_at > ? AND s.ram_mb IS NOT NULL
                          ORDER BY s.ram_mb DESC""", (now - USAGE_SEEN,)):
        usage.setdefault(r["machine"], []).append(SessionUsageOut(
            who=r["handle"] or r["name"] or r["session_id"][:8], agent=bool(r["handle"]), ram_mb=r["ram_mb"],
            procs=r["procs"], top=[tuple(t) for t in json.loads(r["top"] or "[]")], scratch_mb=r["scratch_mb"],
            scratch_partial=bool(r["scratch_partial"]), seen_at=iso(r["seen_at"])))
    harnesses = None       # most reads have no key harnesses; don't read the catalogue for those
    out = []
    for r in c.execute(f"""SELECT t.id, t.name, a.last_seen, a.info, mc.name AS machine, k.opens, h.parts AS health_parts, host.name AS health_machine
                          FROM tokens t JOIN workspace_members m ON m.member_id = t.member_id AND m.workspace_id = ?
                          LEFT JOIN agents a ON a.name = t.name
                          LEFT JOIN machine_keys k ON k.token_name = t.name LEFT JOIN machines mc ON mc.id = k.machine_id
                          LEFT JOIN node_machines nm ON nm.token_id = t.id
                          LEFT JOIN machines host ON host.id = COALESCE(nm.machine_id, k.machine_id)
                          LEFT JOIN node_health h ON h.machine_id = host.id
                                                 AND h.workspace_id = ?
                          WHERE t.kind = 'node'""", (workspace_id, workspace_id)):
        info = json.loads(r["info"] or "{}")
        s = on_stream.get(r["name"])
        seen = max(filter(None, (r["last_seen"], s and s["last_seen"])), default=None)
        machine = (s and s["machine"]) or r["machine"] or info.get("hostname")
        # a node goes by its machine's short name, the one `--node` takes (mac-m4, nixos: James, 2850 [3791]);
        # one from before short names, by its token's
        name = machine if machine and sessions.MACHINE_NAME.fullmatch(machine) else r["name"]
        parts = (core_db.loads(r["health_parts"], []) or []) if machine == r["health_machine"] else []
        forms = []
        if any(isinstance(p, dict) and str(p.get("id", "")).startswith("harness/") for p in parts):
            if harnesses is None:
                harnesses = {i: e.manifest for i, e in extension_releases.catalogue(c, workspace_id=workspace_id).items()
                           if e.manifest.harness is not None and e.manifest.credentials}
            forms = harness_extensions(c, workspace_id, machine, harnesses, parts=parts)
        out.append(NodeOut(id=encode("node", r["id"]), name=name, machine=machine,
                           platform=info.get("platform"), version=(s and s["version"]) or info.get("version"),
                           online=bool(s) or bool(r["last_seen"] and now - r["last_seen"] < ONLINE_SECONDS),
                           last_seen_at=iso(seen), disk_free_gb=info.get("disk_free_gb"),
                           opens=[x for x in (r["opens"] or "v1").split(",") if x] if r["machine"] else [],
                           via="stream" if s else "http", kinds=list(s["kinds"]) if s else [],
                           extensions=node_extensions(s, info, forms),
                           publishing=publishing_out(info),
                           sessions=resident.get(machine, []), usage=usage.get(machine, [])))
    return sorted(out, key=lambda n: (not n.online, n.name))


def node_fingerprint(n: NodeOut, settings: list | None = None) -> str:
    """What a node.updated is for (ionet, thread 7376 [7455]): online or not, its version, its disk to the GB
    and its extensions' states, and its node.toml's version and keep-awake status once it has reported them
    (`settings`: node_settings.fingerprint, MB-782). Not when it was last seen, nor what its sessions are doing. Its
    extensions stay last (versions_moved)."""
    exts = [(e.get("id"), e.get("version"), e.get("state"),
             [(f.get("id"), f.get("needed"), f.get("have")) for f in e.get("credentials") or []]) for e in n.extensions]
    return json.dumps([n.name, n.machine, n.platform, n.version, n.online, round(n.disk_free_gb or 0), n.opens, n.via,
                       n.kinds, *([settings] if settings else []), exts], default=str)


def versions_moved(was: str | None, now: str) -> list[str]:
    """The extensions whose version on a node differs between two of its fingerprints, one it took up or dropped
    too; none for a node seen the first time."""
    def versions(fp: str | None) -> dict | None:
        try:
            return {e[0]: e[1] for e in json.loads(fp)[-1]} if fp else None
        except (ValueError, TypeError, IndexError, KeyError):
            return None

    old, new = versions(was), versions(now)
    if old is None or new is None:
        return []
    return sorted(i for i in old.keys() | new.keys() if old.get(i) != new.get(i))


def refresh_nodes(c: sqlite3.Connection, x, workspace_ids: list[int] | None = None) -> int:
    """Each node's fingerprint, kept in node_status: a change there is a node.updated (its trigger), so the
    apps follow their nodes by events. One that moved an extension to another version is that extension's
    extension.updated too, so the apps' Extensions page says what each machine runs (James, thread 9921 [14478]).
    Returns how many changed."""
    spaces = workspace_ids or [r[0] for r in c.execute("SELECT id FROM workspaces")]
    changed = 0
    for ws in spaces:
        kept = {r["node_id"]: r["fingerprint"] for r in c.execute(
            "SELECT node_id, fingerprint FROM node_status WHERE workspace_id = ?", (ws,))}
        reported = node_settings.kept(c, ws)
        for n in nodes_out(c, x, ws):
            nid, fp = decode("node", n.id), node_fingerprint(n, node_settings.fingerprint(reported.get(n.machine)))
            if kept.get(nid) != fp:
                c.execute("""INSERT INTO node_status (node_id, workspace_id, fingerprint, updated_at) VALUES (?, ?, ?, ?)
                             ON CONFLICT (node_id, workspace_id) DO UPDATE SET fingerprint = excluded.fingerprint,
                             updated_at = excluded.updated_at""", (nid, ws, fp, core_db.now()))
                for ext in versions_moved(kept.get(nid), fp):
                    ext_scope.changed(c, ws, ext, "changed")
                changed += 1
    return changed


def refresh_nodes_at(db_path, x, workspace_ids: list[int] | None = None) -> int:
    """refresh_nodes on a connection of its own (the stream and core's clock call it); 0 if it fails."""
    c = core_db.connect(db_path)
    try:
        return refresh_nodes(c, x, workspace_ids)
    except Exception:  # noqa: BLE001 - a node.updated missed is caught up by the next pass
        log.exception("nodes: refreshing their status failed")
        return 0
    finally:
        c.close()


CREDENTIAL_KEYS = {"id": 64, "title": 120, "help": 500, "item": 128, "value": 300, "placeholder": 120}
FIELD_KEYS = {"name": 64, "title": 120, "value": 300, "placeholder": 120}


def _fields(raw) -> list[dict]:
    """A form's fields (MB-912): {name, title, value, placeholder, plain, optional}, every key there. `plain` is true
    only when the node said so, so a field nobody marked plain stays hidden."""
    out = []
    for f in raw[:12] if isinstance(raw, list) else []:
        if not isinstance(f, dict) or not isinstance(f.get("name"), str) or not f["name"]:
            continue
        field = {k: str(f[k])[:n] if isinstance(f.get(k), str) else "" for k, n in FIELD_KEYS.items()}
        field["plain"] = f.get("plain") is True
        field["optional"] = f.get("optional") is True
        out.append(field)
    return out


def _credentials(raw) -> list[dict]:
    """An extension's credential forms as its node reported them (MB-154; patchbay, thread 2255 [2807]):
    {id, title, help, item, value, placeholder, needed, have, sign_in, open, fields}, only those keys, sizes capped.
    The apps draw the sheet from them; `have` counts the items this machine holds a seal of, `sign_in` says the
    extension signs the person in itself, so the sheet offers Sign in (MB-216), `fields` are the values a form
    asks for one by one (MB-912), each with its own pattern, and `open` says the person names the values, `fields`
    being only the rows it starts with (MB-926): true only when the node said so."""
    out = []
    for c in raw[:10] if isinstance(raw, list) else []:
        if not isinstance(c, dict) or not isinstance(c.get("id"), str):
            continue
        form = {k: str(c[k])[:n] for k, n in CREDENTIAL_KEYS.items() if isinstance(c.get(k), str)}
        for k in ("needed", "have"):
            form[k] = c[k] if isinstance(c.get(k), int) and 0 <= c[k] <= 1000 else 0
        form["sign_in"] = c.get("sign_in") is True
        form["open"] = c.get("open") is True
        if fields := _fields(c.get("fields")):
            form["fields"] = fields
        out.append(form)
    return out


def harness_extensions(c, workspace_id: int, machine: str | None, harnesses: dict, *, parts=None) -> list[dict]:
    """A process-free harness's forms, from the workspace catalogue, only where health says it is installed.
    Counts include only live items sealed to this machine; core never opens their values."""
    if not machine or not harnesses:
        return []
    if parts is None:
        row = c.execute("""SELECT h.parts FROM node_health h JOIN machines mc ON mc.id = h.machine_id
                           WHERE h.workspace_id = ? AND mc.name = ?""", (workspace_id, machine)).fetchone()
        parts = core_db.loads(row["parts"], []) if row else []
    installed = {p["id"].removeprefix("harness/"): p for p in parts or []
                 if isinstance(p, dict) and isinstance(p.get("id"), str) and p["id"].startswith("harness/")}
    if not installed.keys() & harnesses.keys():
        return []
    items = [r["name"] for r in c.execute("""SELECT DISTINCT i.name FROM vault_items i
                JOIN secrets s ON s.item_id = i.id AND s.status = 'ready'
                     AND (s.expires_at IS NULL OR s.expires_at > ?)
                     AND s.version = (SELECT MAX(v.version) FROM secrets v
                                      WHERE v.item_id = i.id AND v.status = 'ready')
                JOIN secret_seals x ON x.secret_id = s.id
                JOIN machines mc ON mc.id = x.machine_id AND mc.name = ?
                WHERE i.workspace_id = ? AND i.revoked_at IS NULL""", (core_db.now(), machine, workspace_id))]
    return [{"id": i, "version": installed[i].get("version"), "state": "installed",
             "credentials": [{**f.model_dump(), "have": sum(f.matches(name) for name in items)}
                             for f in m.credentials]}
            for i, m in harnesses.items() if i in installed]


def node_extensions(s: dict | None, info: dict, harnesses: list[dict] | None = None) -> list[dict]:
    """What a node runs (`pointman nodes`, the Machines page): its extensions as it said on the stream,
    then the Python node's from its heartbeat, each {id, version, state}, with `credentials` when it has
    forms for a person to fill in. The stream says only {id, version, state}, so one there takes its forms
    from the heartbeat (rota, since the Rust node runs it: thread 1018 [4458]). Installed harnesses get
    catalogue-backed forms from `harness_extensions`, since they have no extension host."""
    out = [dict(e) for e in s.get("extensions") or []] if s else []
    have = {e.get("id"): e for e in out}
    for e in info.get("extensions") or []:
        if not isinstance(e, dict) or not e.get("id"):
            continue
        forms = _credentials(e.get("credentials"))
        if e["id"] in have:
            if forms:
                have[e["id"]].setdefault("credentials", forms)
            continue
        ext = {"id": e["id"], "version": e.get("version"), "state": e.get("state")}
        if forms:
            ext["credentials"] = forms
        out.append(ext)
        have[e["id"]] = ext
    for e in harnesses or []:
        # Catalogue metadata wins for harnesses even if an old heartbeat still lists an extension host.
        if e["id"] in have:
            have[e["id"]]["credentials"] = _credentials(e.get("credentials"))
        else:
            out.append(e)
    return out


def publishing_out(info: dict) -> NodePublishingOut | None:
    """The Python node's folder-watching, from its heartbeat (none for a node that doesn't publish)."""
    q = info.get("queue")
    if not isinstance(q, dict) and not info.get("root"):
        return None
    q = q if isinstance(q, dict) else {}
    return NodePublishingOut(
        root=info.get("root"), waiting=q.get("waiting"), queued=q.get("queued"), published=q.get("published"),
        failed=q.get("failed"),
        active=[PublishingJobOut(path=j.get("path"), stage=j.get("stage"), progress=j.get("progress"),
                                 started_at=iso(j.get("started"))) for j in q.get("active") or [] if isinstance(j, dict)],
        failures=[PublishingFailureOut(path=f["path"], error=f.get("error"), attempts=f.get("attempts"))
                  for f in info.get("failures") or [] if isinstance(f, dict) and f.get("path")])


# ---------------------------------------------------------------- machines' keys (the vault)


def key_out(k: dict, pinned: list[str] | None = None) -> MachineKeyOut:
    return MachineKeyOut(machine=k["machine"], status=k["status"], fingerprint=k["fingerprint"],
                         approved_fingerprint=k["approved_fingerprint"], sent_at=iso(k["sent_at"]),
                         approved_at=iso(k["approved_at"]), approved_by=k["approved_by"], key=k.get("key"),
                         devices=pinned or [])


def owner_or_admin(w: Workspace, p) -> None:
    if p.token_kind != "app" or w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "a workspace's owners and admins decide which machines get secrets, "
                                         "through an app")


@router.get("/workspaces/{ws}/machines", response_model=list[MachineKeyOut], tags=["nodes"])
def list_machines(w: Workspace = Depends(workspace), p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """The workspace's machines that sent a key for secrets: approved, waiting, or with a new key to approve.
    Each with the devices its node has pinned (`devices`, from its heartbeat)."""
    keys = [k for k in vault.all_machine_keys(c) if node_binding.workspace_of_machine(c, k["machine"]) == w.id]
    pinned = devices.pinned_on(c, [k["machine"] for k in keys])
    return [key_out(k, pinned.get(k["machine"])) for k in keys]


def own_machine(c: sqlite3.Connection, w: Workspace, machine: str) -> None:
    if node_binding.workspace_of_machine(c, machine) != w.id:
        raise not_found("machine")


@router.post("/workspaces/{ws}/machines/{machine}/approve", response_model=MachineKeyOut, tags=["nodes"])
def approve_machine(machine: str, body: MachineDecision, w: Workspace = Depends(workspace), p=Depends(person),
                    c: sqlite3.Connection = Depends(conn)):
    """Approve a machine's key, so secrets can be sealed to it: only the key whose fingerprint you
    compared. Owners and admins; audited."""
    owner_or_admin(w, p)
    own_machine(c, w, machine)
    try:
        with core_db.transaction(c):
            out = vault.approve(c, machine, p.handle, body.fingerprint)
            audit.by(c, p, "machine.approve", machine, {"fingerprint": body.fingerprint}, w.id)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return key_out(out, devices.pinned_on(c, [machine]).get(machine))


@router.post("/workspaces/{ws}/machines/{machine}/reject", status_code=204, tags=["nodes"])
def reject_machine(machine: str, w: Workspace = Depends(workspace), p=Depends(person),
                   c: sqlite3.Connection = Depends(conn)):
    """Refuse a machine's key: nothing is sealed to it. Owners and admins; audited."""
    owner_or_admin(w, p)
    own_machine(c, w, machine)
    try:
        with core_db.transaction(c):
            vault.reject(c, machine)
            audit.by(c, p, "machine.reject", machine, None, w.id)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return Response(status_code=204)
