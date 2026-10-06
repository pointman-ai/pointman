"""The old paths for extensions, from when integrations were a concept of their own (MB-237; James,
thread 2650 [3287]): they answer as they did until the apps and the CLI move to …/extensions
(extensions.py), and they're deprecated in the spec. The list's `kind` was extension | service | mcp:
the new list says `runs_in` and `sign_in` instead.
"""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Request
from pydantic import BaseModel, Field

from .. import db as core_db
from . import extensions
from .common import ApiError, Workspace, caller, conn, encode, person, workspace

router = APIRouter()


class SignIn(BaseModel):
    machine: str = Field(min_length=1, max_length=64, description="a machine whose node runs the integration")
    wait: float = Field(20, ge=0, le=30, description="seconds to wait for the node to make the link")


class SignInOut(BaseModel):
    request_id: int
    status: str = Field(description="queued | running | done | failed | cancelled")
    message: str | None = None
    url: str | None = Field(None, description="the link to open (once the node has made it)")


@router.post("/workspaces/{ws}/integrations/{extension}/sign-in", response_model=SignInOut, tags=["integrations"],
             deprecated=True)
async def sign_in(extension: str, body: SignIn, request: Request, w: Workspace = Depends(workspace), p=Depends(person)):
    """Sign in to an integration (Spacesheep) on a machine: its node makes the link, which comes back
    as `url` within `wait` seconds (or follow the request). Your own sign-in, for you alone. Now
    POST …/extensions/{id}/sign-in with no form."""
    import asyncio
    import time

    from .. import oauth

    db_path = request.app.state.ctx.db_path

    def queue() -> int:
        c = core_db.connect(db_path)
        try:
            oauth.check_extension(extension)
            t = core_db.now()
            with core_db.transaction(c):
                return c.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, workspace_id,
                                                          created_at, updated_at)
                                    VALUES ('oauth_start', ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                                 (core_db.dumps({"extension": extension, "person": p.handle, "started_by": p.handle}),
                                  p.handle, p.member_id, body.machine, w.id, t, t)).fetchone()[0]
        finally:
            c.close()

    def get(rid: int):
        c = core_db.connect(db_path)
        try:
            return c.execute("SELECT status, message, result FROM requests WHERE id = ?", (rid,)).fetchone()
        finally:
            c.close()

    try:
        rid = await asyncio.to_thread(queue)
    except oauth.OAuthError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    deadline = time.monotonic() + body.wait
    while True:
        req = await asyncio.to_thread(get, rid)
        if req["status"] in ("done", "failed", "cancelled") or time.monotonic() >= deadline:
            break
        await asyncio.sleep(0.25)
    return SignInOut(request_id=rid, status=req["status"], message=req["message"],
                     url=(core_db.loads(req["result"], {}) or {}).get("url"))


class IntegrationFilesOut(BaseModel):
    extensions: list[str] = Field(examples=[[".blend"]])
    open_with: str | None = Field(None, description="the app a Mac opens them in, when it has it")
    preview: str | None = Field(None, description="the command that makes something every app can show")


class IntegrationOnNodeOut(BaseModel):
    machine: str | None = None
    node: str | None = None
    via: str = Field(description="stream (the Rust node) | heartbeat (the Python node)")
    version: str | None = None
    state: str | None = Field(None, description="running | starting | failed | off")
    status: dict = Field({}, description="its latest status event, e.g. resolve.status or blender.status")


class IntegrationOut(BaseModel):
    id: str = Field(examples=["blender"])
    kind: str = Field(description="extension | service | login | mcp")
    name: str
    summary: str
    state: str = Field(description="ready (on a node, or connected) | available (nothing has it yet) | "
                                   "not_connected | unknown")
    nodes: list[IntegrationOnNodeOut] = Field([], description="extensions: the workspace's nodes that run it")
    could_add: list[str] = Field([], description="extensions: machines that have the app it drives (from its "
                                                  "manifest's detect) but don't run it: \"Blender is installed "
                                                  "here: add it?\"")
    outputs: list[str] = Field([], description="the kinds of output it makes, which every app already draws")
    files: list[IntegrationFilesOut] = Field([], description="file types it understands")
    detail: dict = Field({}, description="kind-specific: GitHub's follows and hook")


def _old(e, ws: str) -> IntegrationOut:
    """A new list's entry, as the old list said it."""
    nodes = [IntegrationOnNodeOut(**n.model_dump()) for n in e.nodes]
    if e.runs_in == "core":
        kind, detail = "service", e.detail
        connected = e.sign_in.signed_in if e.sign_in else True
        state = "not_connected" if not connected else "available" if e.id == "github" and not e.detail["follows"] \
            else "ready"
    else:
        kind = "mcp" if "server" in e.detail else "extension"
        state = "ready" if any(n.state == "running" for n in e.nodes) else "available"
        detail = {"version": e.version, "platforms": e.platforms, "settings": e.settings,
                  "commands": [c.kind for c in e.commands]}
        if e.source is not None:
            detail["source"] = e.source
        if "links" in e.detail:
            detail["links"] = e.detail["links"]
        if kind == "mcp":
            detail.update(server=e.detail["server"], sign_in=f"/v1/workspaces/{ws}/integrations/{e.id}/sign-in")
    return IntegrationOut(id=e.id, kind=kind, name=e.name, summary=e.summary or "", state=state, nodes=nodes,
                          could_add=e.could_add, outputs=e.outputs,
                          files=[IntegrationFilesOut(**f.model_dump()) for f in e.files], detail=detail)


@router.get("/workspaces/{ws}/integrations", response_model=list[IntegrationOut], tags=["integrations"],
            deprecated=True)
def list_integrations(request: Request, w: Workspace = Depends(workspace), p=Depends(caller),
                      c: sqlite3.Connection = Depends(conn)):
    """The workspace's extensions as the old list said them: now GET …/extensions."""
    ws = encode("workspace", w.id)
    return [_old(e, ws) for e in extensions.workspace_extensions(request, c, w, p)]


@router.post("/workspaces/{ws}/integrations/{ext}/install", status_code=202, tags=["integrations"], deprecated=True)
def install_integration(ext: str, body: extensions.MachineIn, request: Request, w: Workspace = Depends(workspace),
                        p=Depends(person), c: sqlite3.Connection = Depends(conn)) -> dict:
    """Now POST …/extensions/{id}/install."""
    return extensions.machine_request(request, c, w, p, ext, body.machine, "extension.install")


@router.post("/workspaces/{ws}/integrations/{ext}/remove", status_code=202, tags=["integrations"], deprecated=True)
def remove_extension(ext: str, body: extensions.MachineIn, request: Request, w: Workspace = Depends(workspace),
                     p=Depends(person), c: sqlite3.Connection = Depends(conn)) -> dict:
    """Now POST …/extensions/{id}/uninstall."""
    return extensions.machine_request(request, c, w, p, ext, body.machine, "extension.remove")
