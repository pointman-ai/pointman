"""Permission rules on /v1 (permissions.py, docs/dev/permissions.md; MB-335): anyone in a thread asks for a
rule in a machine's ~/.claude/settings.json, as a card there; an owner approves it, signed by their
device's key through a device's own app (as a terminal's open: B2), or declines it. The machine's node
checks the signature again and adds the rule."""

from __future__ import annotations

import asyncio
import sqlite3
import time

from fastapi import APIRouter, Depends, Request, Response

from .. import board, permissions, sessions, terminals
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, decode, encode, not_found, workspace
from .conversations import actor, visible
from .models import NewPermission, Permission, PermissionApproval, PermissionLists
from .terminals import checked, owner, refused

router = APIRouter()


def permission_out(r, asked_by: str | None, decided_by: str | None) -> Permission:
    return Permission(id=permissions.ref(r["id"]), rule=r["rule"], list=r["list"], machine=r["machine"],
                      file=r["file"], why=r["why"], asked_by=asked_by, state=r["state"], decided_by=decided_by,
                      device=r["device"], result=r["result"])


def permissions_out(c: sqlite3.Connection, message_ids: list[int]) -> dict[int, Permission]:
    """The requests these posts are cards of, by post: one query, however many."""
    if not message_ids:
        return {}
    rows = c.execute(f"""SELECT r.*, mc.name AS machine, a.handle AS asker, d.handle AS decider FROM permission_requests r
                         JOIN machines mc ON mc.id = r.machine_id
                         JOIN members a ON a.id = r.asked_by LEFT JOIN members d ON d.id = r.decided_by
                         WHERE r.message_id IN ({','.join('?' * len(message_ids))})""", message_ids).fetchall()
    return {r["message_id"]: permission_out(r, r["asker"], r["decider"]) for r in rows}


def one(c: sqlite3.Connection, pid: int) -> Permission:
    r = c.execute("SELECT message_id FROM permission_requests WHERE id = ?", (pid,)).fetchone()
    return permissions_out(c, [r["message_id"]])[r["message_id"]]


def row(c: sqlite3.Connection, w: Workspace, p, perm: str):
    """A request in this workspace, in a channel the caller sees."""
    r = c.execute("""SELECT r.*, mc.name AS machine FROM permission_requests r JOIN machines mc ON mc.id = r.machine_id
                     WHERE r.id = ? AND r.workspace_id = ?""", (decode("permission", perm), w.id)).fetchone()
    if r is None:
        raise not_found("permission request")
    try:
        visible(c, w, p, r["channel_id"])
    except ApiError:
        raise not_found("permission request") from None
    return r


@router.post("/workspaces/{ws}/permissions", response_model=Permission, status_code=201, tags=["permissions"])
def create_permission(body: NewPermission, response: Response, w: Workspace = Depends(workspace),
                      p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Ask for a permission rule in a machine's ~/.claude/settings.json: a card by you in the thread,
    mentioning the workspace's owners. Nothing changes until one approves it. An agent's machine is where it
    runs, unless it names one; a person names one, which core must know (404, "no machine called X"). The
    same rule asked again while it's open is that card (200)."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't ask for permission rules")
    n = terminals.thread_number(body.thread)
    root = terminals.root_in(c, w.id, n) if n is not None else None
    if root is None:
        raise not_found("thread")
    visible(c, w, p, root["channel_id"])
    me = board.member(c, p.member_id)
    machine = sessions.clean_machine(body.machine or (permissions.machine_of(me) if me["kind"] == "agent" else None))
    if not machine:
        raise ApiError(400, "invalid_request", "machine: whose ~/.claude/settings.json it goes in")
    pid, new = permissions.request(c, workspace_id=w.id, asker_id=p.member_id, root=root, machine=machine,
                                   rule=body.rule, list_=body.list, why=body.why)
    response.status_code = 201 if new else 200
    return one(c, pid)


@router.get("/workspaces/{ws}/permissions/{perm}", response_model=Permission, tags=["permissions"])
def get_permission(perm: str, w: Workspace = Depends(workspace), p=Depends(caller),
                   c: sqlite3.Connection = Depends(conn)):
    """A permission request as it is now (the same as its card's `permission`)."""
    return one(c, row(c, w, p, perm)["id"])


@router.post("/workspaces/{ws}/permissions/{perm}/approve", response_model=Permission, tags=["permissions"])
def approve_permission(perm: str, body: PermissionApproval, w: Workspace = Depends(workspace),
                       p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """Approve it, signed by your device: its machine's node is sent `permission.add` with the signature,
    checks it against the devices pinned there, and adds the rule. Owners only, through a device's app;
    audited. 409 once it isn't open. A machine whose node is away gets it when its node is back, as any job
    (James, thread 1018 [13734]: an Approve that met an offline mac-m4 was refused): the card says `approved`
    till then, and the node takes one signed up to a day before (node/src/permissions.rs, QUEUED_FOR)."""
    owner(c, w, p)
    r = row(c, w, p, perm)
    if r["state"] != "open":
        raise ApiError(409, "conflict", "that request isn't open any more")
    device = checked(c, p, body.signed, {"op": permissions.KIND, "ws": encode("workspace", w.id),
                                         "machine": r["machine"], "request": permissions.ref(r["id"]),
                                         "rule": r["rule"], "list": r["list"], "file": r["file"]})
    try:
        permissions.approve(c, r, p, w.id, body.signed.model_dump(), device)
    except terminals.Refused as e:
        raise refused(e) from None
    return one(c, r["id"])


@router.post("/workspaces/{ws}/permissions/{perm}/decline", response_model=Permission, tags=["permissions"])
def decline_permission(perm: str, w: Workspace = Depends(workspace), p=Depends(caller),
                       c: sqlite3.Connection = Depends(conn)):
    """Not now: it's declined, and your reply in the thread tells whoever asked. Owners only, unsigned;
    audited. 409 once it isn't open."""
    if p.token_kind != "app" or w.role != "owner":
        raise ApiError(403, "forbidden", "only the workspace's owners decline permission rules, through an app")
    r = row(c, w, p, perm)
    try:
        permissions.decline(c, r, p, w.id)
    except terminals.Refused as e:
        raise refused(e) from None
    return one(c, r["id"])


# ---------------------------------------------------------------- what's there now (permission.list)


LIST_WAIT = 10.0          # seconds core waits for the node to read its settings


async def read_lists(ctx, workspace_id: int, p, machine: str) -> PermissionLists:
    """The five lists in a machine's settings file, read by its node now (a permission.list job, waited on).
    409 when its node isn't on the stream taking it; 502 when it couldn't read them; 504 without an
    answer in LIST_WAIT seconds."""
    machine = sessions.clean_machine(machine)
    if not machine or not ctx.streams.takes(machine, permissions.LIST_KIND, workspace_id):
        raise ApiError(409, "conflict", f"{machine}'s node isn't on the stream taking permission.list: try again "
                                        "when it's back")

    def queue(c):
        with core_db.transaction(c):
            return terminals.queue(c, permissions.LIST_KIND, {}, machine, p, workspace_id)

    rid = await _in_own_conn(ctx.db_path, queue)
    deadline = time.monotonic() + LIST_WAIT
    while True:
        req = await _in_own_conn(ctx.db_path, lambda c: c.execute(
            "SELECT status, message, result FROM requests WHERE id = ?", (rid,)).fetchone())
        if req["status"] in ("done", "failed", "cancelled") or time.monotonic() >= deadline:
            break
        await asyncio.sleep(0.2)
    if req["status"] == "done":
        return PermissionLists(machine=machine, file=permissions.FILE,
                               lists=permissions.lists_of(core_db.loads(req["result"], {})))
    if req["status"] in ("queued", "running"):
        await _in_own_conn(ctx.db_path, lambda c: c.execute(
            """UPDATE requests SET status = 'cancelled', message = 'not answered in time', updated_at = ?
               WHERE id = ? AND status IN ('queued', 'running')""", (core_db.now(), rid)))
        raise ApiError(504, "timeout", f"{machine}'s node didn't read its settings within {LIST_WAIT:.0f} s")
    raise ApiError(502, "upstream", f"{machine}'s node couldn't read its settings: {req['message'] or req['status']}")


async def _in_own_conn(db_path, fn):
    def run():
        c = core_db.connect(db_path)
        try:
            return fn(c)
        finally:
            c.close()
    return await asyncio.to_thread(run)


@router.get("/workspaces/{ws}/machines/{machine}/permissions", response_model=PermissionLists,
            tags=["permissions"])
async def list_permission_rules(machine: str, request: Request, w: Workspace = Depends(workspace), p=Depends(caller)):
    """The rules in a machine's ~/.claude/settings.json: its node reads the five lists now (never anything
    else in the file). Anyone in the workspace but guests, people and agents alike, as MCP's
    list_permission_rules (James, thread 4841 [5142]: see what's there before asking); not nodes. 409 while its
    node isn't on the stream taking it."""
    if p.token_kind == "node" or w.role == "guest":
        raise ApiError(403, "forbidden", "a machine's permission rules are for the workspace's people and agents")
    return await read_lists(request.app.state.ctx, w.id, p, machine)
