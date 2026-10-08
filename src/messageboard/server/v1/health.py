"""Node health on /v1 (node_health.py; thread 2255): what each node runs and what needs doing, and
doing it. Members read it; owners and admins update and restart; a sign-in is its person's."""

from __future__ import annotations

import hashlib
import re
import sqlite3
from pathlib import Path

from fastapi import APIRouter, Depends, Request
from fastapi.responses import FileResponse, Response

from ...env import env
from .. import audit, extension_releases, github_evidence, node_binding, node_health, otel, sessions
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, iso, workspace
from .conversations import actor
from .models import HealthCheck, HealthFix, HealthJobOut, NodeHealthOut, NodeHealthReport

router = APIRouter()


@router.get("/health", include_in_schema=False)
def core_health():
    """Is core up: the container's health check and deploys (MB-160: off /api/health). No token."""
    from ... import __version__

    return {"ok": True, "version": __version__}


def catalogue(request: Request, c, workspace_id: int) -> dict[str, str]:
    """What core says is latest: each extension's version in the workspace's catalogue, core's own and
    those from their own repos (MB-37)."""
    reg = getattr(request.app.state.ctx, "registry", None)
    return {i: m.extension.version for i, (m, _) in
            extension_releases.manifests(reg, c, workspace_id=workspace_id).items() if m.extension.version}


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
    # itself whether it's behind (thread 2484 [2657]); and the Rust `pointman` builds core has, by platform,
    # so a Rust node can tell whether it runs core's without fetching it (MB-350)
    return {"ok": True, "commit": github_evidence.deployed_commit(),
            "binaries": {name: {"sha256": _sha256(path), "version": _binary_commit(path)}
                         for name, path in sorted(node_binaries().items())}}


WHEELS = Path(env("NODE_WHEELS", "/app/dist"))   # the Dockerfile builds core's own wheel there
_sha: dict[tuple, str] = {}


def _sha256(path: Path) -> str:
    key = (str(path), path.stat().st_mtime, path.stat().st_size)
    if key not in _sha:
        _sha[key] = hashlib.sha256(path.read_bytes()).hexdigest()
    return _sha[key]


def node_wheel() -> tuple[Path, str] | None:
    """The node package core ships: the wheel built from the code it runs, and its SHA-256 (worked
    out once per file). None from a checkout, where nothing built one."""
    wheels = sorted(WHEELS.glob("message_board-*.whl"), key=lambda p: p.stat().st_mtime)
    if not wheels:
        return None
    path = wheels[-1]
    return path, _sha256(path)


# `pointman` in Rust (MB-191; James, thread 2255 [2919]), by platform: the image builds Linux's
# (/app/node-dist), and deploy/push.sh sends the Mac's when it runs on one (/app/node-bin, kept across
# deploys; a later folder wins). Each `pointman-<arch>-<os>`, with the commit it was built from beside it
# in `.commit` when that isn't core's own.
BINARIES = [Path(d) for d in (env("NODE_BINARIES", "/app/node-dist:/app/node-bin") or "").split(":") if d]
PLATFORM = re.compile(r"(aarch64|x86_64)-(linux|macos)")


def node_binaries() -> dict[str, Path]:
    """The pointman binaries core has, by platform (`aarch64-macos`, `x86_64-linux`, …)."""
    found: dict[str, Path] = {}
    for folder in BINARIES:
        for path in folder.glob("pointman-*"):
            platform = path.name.removeprefix("pointman-")
            if PLATFORM.fullmatch(platform) and path.is_file():
                found[platform] = path
    return found


@router.get("/node/binary/{platform}", include_in_schema=False)
def node_binary(platform: str, p=Depends(node)):
    """`pointman` for a node's platform (MB-191), as `pointman-<arch>-<os>`: `pointman upgrade` installs it
    beside the Python node. `X-MB-SHA256` is its hash for the node to check, and `X-MB-Version` the
    commit it was built from."""
    found = node_binaries()
    path = found.get(platform)
    if path is None:
        have = ", ".join(sorted(found)) or "none"
        raise ApiError(404, "not_found", f"core has no pointman for {platform} (it has: {have})")
    return FileResponse(path, media_type="application/octet-stream", filename="pointman",
                        headers={"X-MB-SHA256": _sha256(path), "X-MB-Version": _binary_commit(path)})


def _binary_commit(path: Path) -> str:
    """The commit a `pointman` build was made from: its `.commit` beside it, else core's own ("" from a
    checkout)."""
    commit_file = path.with_name(path.name + ".commit")
    commit = commit_file.read_text().strip() if commit_file.is_file() else github_evidence.deployed_commit()
    return commit or ""


@router.get("/node/package", include_in_schema=False)
def node_package(p=Depends(node)):
    """The node package for this core (patchbay, thread 2255 [2670]; MB-107): a node updates from it rather
    than from git, with `pointman upgrade` or the Update button on Machines. The wheel's SHA-256 is in
    `X-MB-SHA256` for the node to check, and `X-MB-Version` is the commit core runs (its version from a
    checkout); the wheel carries the commit too (messageboard/DEPLOYED)."""
    found = node_wheel()
    if found is None:
        raise ApiError(404, "not_found", "this core runs from a checkout: only a deployed core has a node package")
    path, sha = found
    version = github_evidence.deployed_commit() or path.name.split("-")[1]
    return FileResponse(path, media_type="application/octet-stream", filename=path.name,
                        headers={"X-MB-SHA256": sha, "X-MB-Version": version})


@router.get("/node/otlp", include_in_schema=False)
def node_otlp(p=Depends(node)) -> dict:
    """Whether core passes nodes' telemetry on (MB-71): a node sends its own only when it does."""
    return {"on": otel.destination("traces") is not None}


OTLP_MAX = 8 << 20


@router.post("/node/otlp/v1/{signal}", include_in_schema=False)
async def node_otlp_send(signal: str, request: Request, p=Depends(node)):
    """A node's traces, metrics or logs over OTLP/HTTP (MB-71), passed on as they are to where core
    sends its own, with core's credentials: nodes never hold the Grafana key."""
    if signal not in otel.SIGNALS:
        raise ApiError(404, "not_found", f"OTLP signals are {', '.join(otel.SIGNALS)}")
    body = await request.body()
    if len(body) > OTLP_MAX:
        raise ApiError(413, "too_large", f"at most {OTLP_MAX >> 20} MB at once")
    status = await otel.forward(signal, body, request.headers.get("content-type"),
                                request.headers.get("content-encoding"))
    if status == 404:
        raise ApiError(404, "not_found", "core isn't sending telemetry anywhere")
    return Response(status_code=status)


@router.get("/workspaces/{ws}/health", response_model=list[NodeHealthOut], tags=["machines"])
def health(request: Request, machine: str | None = None, all: bool = False, w: Workspace = Depends(workspace),
           p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Each node's health: by default only what needs something (an update, a sign-in, a restart) or is
    failing; `all` for every part. `stale` when a node hasn't reported in over 3 hours."""
    out = node_health.nodes(c, w.id, catalogue(request, c, w.id), machine=machine, everything=all,
                            versions=extension_releases.versions(c, workspace_id=w.id))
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
                                              catalogue(request, c, w.id),
                                              extension_releases.versions(c, workspace_id=w.id)))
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
