"""Node health on /v1 (node_health.py; thread 2255): what each node runs and what needs doing, and
doing it. Members read it; owners and admins update and restart; a sign-in is its person's."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Request

from .. import audit, github_evidence, node_binding, node_health, sessions
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, iso, workspace
from .conversations import actor
from .models import HealthCheck, HealthFix, HealthJobOut, NodeHealthOut, NodeHealthReport

router = APIRouter()


def catalogue(request: Request) -> dict[str, str]:
    """What core says is latest: each extension's version in its catalogue."""
    reg = getattr(request.app.state.ctx, "registry", None)
    return {i: m.extension.version for i, m in (reg.manifests.items() if reg else ()) if m.extension.version}


def node(p=Depends(caller)):
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "a node reports its own health, with its node's token")
    return p


def errors(fn):
    try:
        return fn()
    except node_health.NotYours as e:
        raise ApiError(403, "forbidden", str(e)) from None
    except node_health.HealthError as e:
        raise ApiError(400, "invalid_request", str(e)) from None


@router.post("/node/health", include_in_schema=False)
def node_report(body: NodeHealthReport, p=Depends(node), c: sqlite3.Connection = Depends(conn)):
    """A node's parts as it sees them now (hourly, after a fix, on a health.check job): replaces its last."""
    machine = sessions.clean_machine(body.machine)
    if not machine:
        raise ApiError(400, "invalid_request", "machine")
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    with core_db.transaction(c):
        errors(lambda: node_health.report(c, audit.workspace_of(c, p.member_id), machine, body.parts))
    # the commit core runs (None from a checkout): the node checks it against its own history, and says
    # itself whether it's behind (thread 2484 [2657])
    return {"ok": True, "commit": github_evidence.deployed_commit()}


@router.get("/workspaces/{ws}/health", response_model=list[NodeHealthOut], tags=["machines"])
def health(request: Request, machine: str | None = None, all: bool = False, w: Workspace = Depends(workspace),
           p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Each node's health: by default only what needs something (an update, a sign-in, a restart) or is
    failing; `all` for every part. `stale` when a node hasn't reported in over 3 hours."""
    out = node_health.nodes(c, w.id, catalogue(request), machine=machine, everything=all)
    return [NodeHealthOut(machine=n["machine"], reported_at=iso(n["reported_at"]), stale=n["stale"],
                          parts=n["parts"], summary=node_health.summary(n)) for n in out]


@router.post("/workspaces/{ws}/health/fix", response_model=list[HealthJobOut], status_code=201, tags=["machines"])
def health_fix(body: HealthFix, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """Fix one part or a batch: one job each (`health.fix`), followed like any job. Updating and
    restarting are for owners and admins; a sign-in is for its person. All or none are queued."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests read node health")
    with core_db.transaction(c):
        jobs = errors(lambda: node_health.fix(c, w.id, p, w.role, [i.model_dump() for i in body.items],
                                              catalogue(request)))
    return [HealthJobOut(job=f"job_{j['job']}", machine=j["machine"], part=j["part"], action=j["action"])
            for j in jobs]


@router.post("/workspaces/{ws}/health/check", response_model=list[HealthJobOut], status_code=201,
             tags=["machines"])
def health_check(body: HealthCheck, w: Workspace = Depends(workspace), p=Depends(actor),
                 c: sqlite3.Connection = Depends(conn)):
    """Check now: each node (or the one named) checks its parts again and reports."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests read node health")
    machines = [body.machine] if body.machine else [r[0] for r in c.execute(
        "SELECT machine FROM node_health WHERE workspace_id = ? ORDER BY machine", (w.id,))]
    with core_db.transaction(c):
        jobs = node_health.check_now(c, w.id, p, machines)
    return [HealthJobOut(job=f"job_{j['job']}", machine=j["machine"], part=None, action="check") for j in jobs]
