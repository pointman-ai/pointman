"""Jobs: work for a machine (a render, a still, a preview, an extension's command), as core's request
log keeps it. Anyone in the workspace but a guest asks for one; its node reports progress and the
result; whoever asked, or a person, cancels it. Every change is an event (`job.updated`).

Core's own commands to a node (a wake, a secret's, a sign-in's, a terminal's, routing's `router.decide`) are jobs too,
but never shown here: what they carry is only the node's.
"""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Header, Query, Request

from .. import db as core_db
from .. import agent_moves, deliveries, ext_commands, names, node_binding, splits, terminals
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, not_found, workspace
from .conversations import actor, once
from .models import JobOut, NewJob, Page

router = APIRouter()
HIDDEN = ("agent.", "secret_", "secret.", "oauth_", "terminal.", "session.", "permission.", "pane.", "device.",
          "workflow.")
SHOWN = ("substr(kind, 1, 6) != 'agent.' AND substr(kind, 1, 7) != 'secret_' AND substr(kind, 1, 6) != 'oauth_' "
         "AND substr(kind, 1, 9) != 'terminal.' AND substr(kind, 1, 8) != 'session.' "
         "AND substr(kind, 1, 11) != 'permission.' AND substr(kind, 1, 5) != 'pane.' AND substr(kind, 1, 7) != 'device.' "
         "AND substr(kind, 1, 7) != 'secret.' AND substr(kind, 1, 9) != 'workflow.' "
         "AND created_by IS DISTINCT FROM 'routing'")   # routing.BY: a post's text for a node's router, wherever the post is
OPEN = ("queued", "running")


def job_out(r: sqlite3.Row) -> JobOut:
    # a delivery's offer key is D's node's alone (deliveries.py): never in a listing
    params, result = deliveries.unkeyed(r["kind"], core_db.loads(r["params"], {}) or {}, core_db.loads(r["result"]))
    asset = result.get("asset_id") if isinstance(result, dict) else None
    return JobOut(id=encode("job", r["id"]), kind=r["kind"], params=params,
                  status=r["status"], progress=r["progress"], message=r["message"], result=result,
                  file=encode("file", asset) if isinstance(asset, int) else None, machine=r["machine"],
                  requested_by=r["created_by"], taken_by=r["claimed_by"], created_at=iso(r["created_at"]),
                  updated_at=iso(r["updated_at"]))


def jobs_by_id(c: sqlite3.Connection, ids: list[int]) -> dict[int, JobOut]:
    if not ids:
        return {}
    return {r["id"]: job_out(r) for r in c.execute(
        f"{names.JOBS} WHERE id IN ({','.join('?' * len(ids))}) AND {SHOWN}", ids)}


def job_row(c: sqlite3.Connection, w: Workspace, job: str) -> sqlite3.Row:
    row = c.execute(f"{names.JOBS} WHERE id = ? AND workspace_id = ? AND {SHOWN}",
                    (decode("job", job), w.id)).fetchone()
    if row is None:
        raise not_found("job")
    return row


@router.get("/workspaces/{ws}/jobs", response_model=Page[JobOut], tags=["jobs"])
def list_jobs(status: str | None = Query(None, description="open (queued or running), or one status"),
              kind: str | None = None, after: str | None = None, limit: int = Query(30, ge=1, le=200),
              w: Workspace = Depends(workspace), p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """The workspace's jobs, the newest first. A node sees only those it asked for: `pm add`'s and `pm upgrade`'s,
    which it follows to how each went (James, thread 649 [12177])."""
    where, args = [f"workspace_id = ? AND {SHOWN} AND parent_id IS NULL"], [w.id]   # a split render, not its parts
    if node_binding.is_node(p):
        where.append("member_id = ?")
        args.append(p.member_id)
    if status == "open":
        where.append("status IN ('queued', 'running')")
    elif status:
        where.append("status = ?")
        args.append(status)
    if kind:
        where.append("kind = ?")
        args.append(kind)
    if after:
        where.append("id < ?")
        args.append(decode("job", after))
    rows = c.execute(f"{names.JOBS} WHERE {' AND '.join(where)} ORDER BY id DESC LIMIT ?",
                     (*args, limit + 1)).fetchall()
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[JobOut](items=[job_out(r) for r in rows], next=encode("job", rows[-1]["id"]) if more else None)


@router.get("/workspaces/{ws}/jobs/{job}", response_model=JobOut, tags=["jobs"])
def get_job(job: str, w: Workspace = Depends(workspace), p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """A job (a node: one it asked for)."""
    row = job_row(c, w, job)
    if node_binding.is_node(p) and row["member_id"] != p.member_id:
        raise not_found("job")
    return job_out(row)


@router.post("/workspaces/{ws}/jobs", response_model=JobOut, status_code=201, tags=["jobs"])
def new_job(body: NewJob, request: Request, idempotency_key: str | None = Header(None),
            w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Ask for work: a built-in kind, or a command of an extension core knows (`GET /v1/extensions`).
    For a machine, or (without one) any that can."""
    ctx = request.app.state.ctx
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't ask machines for work")
    # an extension's commands, from its own repo (rota.status: MB-44's buttons, MB-276)
    if body.kind.startswith(HIDDEN + terminals.CORE_KINDS) or (body.kind not in ctx.request_kinds
                                        and body.kind not in ext_commands.kinds(ctx.registry, c, w.id)):
        raise ApiError(400, "invalid_request", f"unknown kind {body.kind!r}: see GET /v1/extensions")
    m, cmd = (None, None) if body.kind in ctx.request_kinds else ext_commands.command_of(ctx.registry, c, w.id, body.kind)
    kind, params = ext_commands.job(m, cmd, body.params) if cmd is not None else (body.kind, body.params)

    def make():
        t = core_db.now()
        rid = c.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                 created_at, updated_at, waited_until)
                           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (kind, core_db.dumps(params), p.handle, p.member_id,
                         node_binding.known_machine_in(c, w.id, body.machine), w.id, t,
                         t, None if body.waited_for is None else t + body.waited_for)).fetchone()[0]
        return job_out(c.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone()).model_dump()
    return once(c, p, idempotency_key, make)


@router.post("/workspaces/{ws}/jobs/{job}/cancel", response_model=JobOut, tags=["jobs"])
def cancel_job(job: str, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """Stop it: its node hears at once (on the stream) or at its next look. Whoever asked for it, or
    any person but a guest. Cancelling one that's finished changes nothing."""
    row = job_row(c, w, job)
    if not (row["member_id"] == p.member_id or (p.token_kind == "app" and w.role != "guest")):
        raise ApiError(403, "forbidden", "whoever asked for it, or a person, cancels a job")
    with core_db.transaction(c):
        if c.execute("UPDATE requests SET status = 'cancelled', updated_at = ? WHERE id = ? AND status IN "
                     "('queued', 'running')", (core_db.now(), row["id"])).rowcount and row["kind"] == agent_moves.KIND:
            agent_moves.ended(c, row["id"])  # a move's fresh token goes too
    with core_db.transaction(c):
        splits.after_update(c, row["id"], request.app.state.ctx.media_url)     # a split render's parts stop too
    return job_out(job_row(c, w, job))
