"""A workspace's integrations, all four kinds in one list (docs/dev/extensions.md): what the apps'
Settings › Integrations shows, and what tells an app how to show a file (loupe, thread 868 [1763]).

- **extension** (Resolve, Blender): every one in core's catalogue, with the nodes that run it, from
  the stream and from the Python nodes' heartbeats, and each node's latest status.
- **service** (GitHub): connected to core or not, and which repos the workspace's channels follow.
- **login** (Claude Design): comes with a person's claude.ai login; nothing to install.
- **mcp** (Spacesheep): an MCP server a node runs as an extension for its sessions, signed in once
  per person (docs/dev/extensions.md, "MCP servers through the node").
"""

from __future__ import annotations

import hashlib
import io
import sqlite3
import tarfile
from functools import lru_cache
from pathlib import Path

from fastapi import APIRouter, Depends, Request, Response
from pydantic import BaseModel, Field

from ...extensions import manifest
from .. import audit
from .. import db as core_db
from .. import github, github_app
from .common import ApiError, Workspace, caller, conn, encode, iso, not_found, person, workspace

router = APIRouter()


class SignIn(BaseModel):
    machine: str = Field(min_length=1, max_length=64, description="a machine whose node runs the integration")
    wait: float = Field(20, ge=0, le=30, description="seconds to wait for the node to make the link")


class SignInOut(BaseModel):
    request_id: int
    status: str = Field(description="queued | running | done | failed | cancelled")
    message: str | None = None
    url: str | None = Field(None, description="the link to open (once the node has made it)")


@router.post("/workspaces/{ws}/integrations/{extension}/sign-in", response_model=SignInOut, tags=["integrations"])
async def sign_in(extension: str, body: SignIn, request: Request, w: Workspace = Depends(workspace), p=Depends(person)):
    """Sign in to an integration (Spacesheep) on a machine: its node makes the link, which comes back
    as `url` within `wait` seconds (or follow the request). Your own sign-in, for you alone."""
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
ONLINE = 120          # seconds since a Python node's last heartbeat for it to count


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
    detail: dict = Field({}, description="kind-specific: GitHub's follows and hook, Claude Design's needs")


def _python_nodes(c: sqlite3.Connection, w: Workspace) -> list[dict]:
    """Python nodes heard from lately whose token belongs to the workspace, with their heartbeat."""
    out = []
    for r in c.execute("""SELECT a.name, a.info FROM agents a JOIN tokens t ON t.name = a.name
                          JOIN workspace_members m ON m.member_id = t.member_id AND m.workspace_id = ?
                          WHERE a.last_seen > ?""", (w.id, core_db.now() - ONLINE)):
        out.append({"token": r["name"], "info": core_db.loads(r["info"], {}) or {}})
    return out


def _extension_nodes(request: Request, c: sqlite3.Connection, w: Workspace, ext_id: str) -> list[IntegrationOnNodeOut]:
    nodes = []
    tokens = {r["name"] for r in c.execute(
        """SELECT t.name FROM tokens t JOIN workspace_members m ON m.member_id = t.member_id
           AND m.workspace_id = ? WHERE t.kind = 'node'""", (w.id,))}
    streams = getattr(request.app.state.ctx, "streams", None)
    for n in (streams.nodes.values() if streams is not None else []):
        if n.token_name not in tokens:
            continue
        for e in n.extensions:
            if e.get("id") == ext_id:
                nodes.append(IntegrationOnNodeOut(machine=n.machine, node=n.name, via="stream",
                                                  version=e.get("version"), state=e.get("state")))
    for pn in _python_nodes(c, w):
        info = pn["info"]
        machine = info.get("hostname")
        for e in info.get("extensions") or []:
            if e.get("id") == ext_id:
                nodes.append(IntegrationOnNodeOut(machine=machine, via="heartbeat", version=e.get("version"),
                                                  state=e.get("state"),
                                                  status=(e.get("events") or {}).get(f"{ext_id}.status") or {}))
        resolve = info.get("resolve") or {}
        if ext_id == "resolve" and resolve.get("connected") is not None and resolve.get("reason") != "off" \
                and not any(n.machine == machine and n.via == "heartbeat" for n in nodes):
            # the Python node's built-in bridge, until the extension takes over
            nodes.append(IntegrationOnNodeOut(machine=machine, via="heartbeat", state="running", status=resolve))
    return nodes


@router.get("/workspaces/{ws}/integrations", response_model=list[IntegrationOut], tags=["integrations"])
def list_integrations(request: Request, w: Workspace = Depends(workspace), c: sqlite3.Connection = Depends(conn)):
    """Every integration the workspace can use, and its state: extensions with the nodes that run
    them, GitHub, Claude Design and Spacesheep. An app shows an extension's results whenever any
    node has it; `files` says which file types each understands and what opens them."""
    out = []
    registry = getattr(request.app.state.ctx, "registry", None)
    for m in (registry.manifests.values() if registry else []):
        e = m.extension
        nodes = _extension_nodes(request, c, w, e.id)
        outputs = sorted({str(o) for cmd in m.commands for o in cmd.outputs})
        running = {n.machine for n in nodes if n.state == "running"}
        could_add = sorted({pn["info"].get("hostname") for pn in _python_nodes(c, w)
                            if e.id in (pn["info"].get("detected") or [])} - running - {None})
        detail = {"version": e.version, "platforms": list(e.platforms), "settings": m.settings,
                  "commands": [cmd.kind for cmd in m.commands]}
        if m.mcp is not None:
            # signed in once per person, on a machine whose node runs it: the link comes back from
            # POST /v1/workspaces/{ws}/integrations/{id}/sign-in {"machine": …}
            detail.update(server=m.mcp.url,
                          sign_in=f"/v1/workspaces/{encode('workspace', w.id)}/integrations/{e.id}/sign-in")
        out.append(IntegrationOut(
            id=e.id, kind="mcp" if m.mcp is not None else "extension", name=e.name, summary=e.summary,
            state="ready" if running else "available", nodes=nodes, could_add=could_add,
            outputs=outputs, files=[IntegrationFilesOut(**f.model_dump()) for f in m.files], detail=detail))

    gh_app = github_app.app()
    installs = [{"id": f"ghi_{r['id']}", "account": r["account"], "repos": r["repos"],
                 "suspended": r["suspended_at"] is not None} for r in github_app.installations(c, w.id)]
    # connected: core takes deliveries (a repo webhook's secret, or the App's) and, with the App, this
    # workspace has installed it somewhere
    connected = bool(github_app.webhook_secrets()) and (gh_app is None or bool(installs) or bool(github.webhook_secret()))
    follows = [{"repo": r["repo"], "channel": encode("channel", r["channel_id"]), "since": iso(r["created_at"])}
               for r in c.execute("SELECT * FROM github_follows WHERE workspace_id = ? ORDER BY id", (w.id,))]
    out.append(IntegrationOut(
        id="github", kind="service", name="GitHub",
        summary="PRs, reviews, CI, issues and releases from the repos a channel follows, a thread per PR.",
        state="ready" if connected and follows else "not_connected" if not connected else "available",
        detail={"connected": connected, "hook_url": f"{str(request.base_url).rstrip('/')}/v1/hooks/github",
                "follows": follows, "installations": installs,
                # what each kind of GitHub link shows as its pill, in order (extensions/github/extension.toml)
                "links": [x.model_dump() for x in (registry.services["github"].links
                                                   if registry and "github" in registry.services else [])],
                # the App: install links from POST …/github/installations, repos to follow from …/github/repos
                "app": {"slug": gh_app.slug, "owner": gh_app.owner, "url": gh_app.html_url} if gh_app else None}))
    # agents that can make designs: resident Claude Code ones (the agent registry), which live in an
    # interactive session with claude.ai's design tools; headless runs don't have them
    designers = [(r["handle"], r["machine"]) for r in c.execute(
        """SELECT m.handle, s.machine FROM agent_settings s JOIN members m ON m.id = s.member_id
           WHERE s.workspace_id = ? AND s.resident = 1 AND s.client = 'claude' ORDER BY m.handle""", (w.id,))]
    out.append(IntegrationOut(
        id="claude_design", kind="login", name="Claude Design",
        summary="Designs, decks and prototypes, made by agents signed in to claude.ai; each posted as a "
                "file card with Open in Claude.",
        state="ready" if designers else "unknown", outputs=["image"],
        detail={"agents": [{"handle": h, "machine": m} for h, m in designers],
                "needs": "an interactive Claude Code session signed in to claude.ai: resident agents have "
                         "one; headless runs can't make designs",
                "design_system": "the apps' tokens, once someone runs /design-sync"}))
    return out


# ---------------------------------------------------------------- installing one on a machine

def _folder(request: Request, ext: str) -> tuple[object, Path]:
    registry = getattr(request.app.state.ctx, "registry", None)
    m = registry.manifests.get(ext) if registry else None
    if m is None or registry.path is None:
        raise not_found("extension")
    for f in sorted(Path(registry.path).glob("*/extension.toml")):
        try:
            if manifest.load(f).extension.id == ext:
                return m, f.parent
        except (manifest.ManifestError, OSError):
            continue
    raise not_found("extension")


@lru_cache(maxsize=16)
def _pack(folder: str, version: str) -> tuple[bytes, str]:
    """The extension's folder as a .tar.gz, the same bytes every time for the same files (sorted, no
    times or owners), so its SHA-256 names it. Caches and environments are left out."""
    buf = io.BytesIO()
    root = Path(folder)
    with tarfile.open(fileobj=buf, mode="w:gz", compresslevel=6) as tar:
        tar.mtime = 0
        for path in sorted(root.rglob("*")):
            rel = path.relative_to(root)
            if any(part in ("__pycache__", ".venv", ".git") or part.startswith(".") for part in rel.parts):
                continue
            if not path.is_file():
                continue
            info = tarfile.TarInfo(rel.as_posix())
            data = path.read_bytes()
            info.size, info.mtime, info.mode = len(data), 0, 0o644
            tar.addfile(info, io.BytesIO(data))
    data = buf.getvalue()
    return data, hashlib.sha256(data).hexdigest()


@router.get("/extensions/{ext}/package", tags=["integrations"], response_class=Response,
            responses={200: {"content": {"application/gzip": {}}}})
def extension_package(ext: str, request: Request, p=Depends(caller)):
    """An extension's package as core ships it: its folder as a .tar.gz, its SHA-256 in `X-MB-SHA256`
    and version in `X-MB-Version`. A node installs from it, after checking the hash."""
    m, folder = _folder(request, ext)
    data, sha = _pack(str(folder), m.extension.version)
    return Response(data, media_type="application/gzip", headers={
        "X-MB-SHA256": sha, "X-MB-Version": m.extension.version,
        "Content-Disposition": f'attachment; filename="{ext}-{m.extension.version}.tar.gz"'})


@router.get("/extensions/detect", tags=["integrations"])
def extensions_detect(request: Request, p=Depends(caller)) -> dict:
    """For nodes: each extension's detect paths by platform, so a node can say what it could add."""
    registry = getattr(request.app.state.ctx, "registry", None)
    return {i: m.detect.model_dump() for i, m in (registry.manifests.items() if registry else [])}


class MachineIn(BaseModel):
    machine: str = Field(examples=["M4 Max MacBook Pro 128GB RAM"])


def _machine_request(request: Request, c: sqlite3.Connection, w: Workspace, p, ext: str, machine: str,
                     kind: str) -> dict:
    if w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "only the workspace's owners and admins add or remove extensions")
    m, _ = _folder(request, ext)
    machines = {pn["info"].get("hostname") for pn in _python_nodes(c, w)}
    if machine not in machines:
        raise ApiError(404, "not_found", f"no machine called {machine!r} is online")
    with core_db.transaction(c):
        t = core_db.now()
        rid = c.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, created_at, updated_at)
                           VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (kind, core_db.dumps({"id": ext, "version": m.extension.version}), p.handle, p.member_id,
                         machine, t, t)).fetchone()[0]
        audit.by(c, p, kind, ext, {"machine": machine, "request": rid}, w.id)
    return {"request": rid, "kind": kind, "extension": ext, "machine": machine}


@router.post("/workspaces/{ws}/integrations/{ext}/install", status_code=202, tags=["integrations"])
def install_extension(ext: str, body: MachineIn, request: Request, w: Workspace = Depends(workspace),
                      p=Depends(person), c: sqlite3.Connection = Depends(conn)) -> dict:
    """Add an extension to a machine (owners and admins): its node fetches the package from core,
    checks it, installs it in its own folder and starts it. Follow the returned request."""
    return _machine_request(request, c, w, p, ext, body.machine, "extension.install")


@router.post("/workspaces/{ws}/integrations/{ext}/remove", status_code=202, tags=["integrations"])
def remove_extension(ext: str, body: MachineIn, request: Request, w: Workspace = Depends(workspace),
                     p=Depends(person), c: sqlite3.Connection = Depends(conn)) -> dict:
    """Stop an extension on a machine and turn it off there (owners and admins)."""
    return _machine_request(request, c, w, p, ext, body.machine, "extension.remove")

