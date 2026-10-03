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

import sqlite3

from fastapi import APIRouter, Depends, Request
from pydantic import BaseModel, Field

from .. import db as core_db
from .. import github
from .common import Workspace, conn, encode, iso, workspace

router = APIRouter()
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
        detail = {"version": e.version, "platforms": list(e.platforms), "settings": m.settings,
                  "commands": [cmd.kind for cmd in m.commands]}
        if m.mcp is not None:
            # signed in once per person, on a machine whose node runs it: the link comes back from
            # POST /api/integrations/{id}/sign-in {"machine": …}
            detail.update(server=m.mcp.url, sign_in=f"/api/integrations/{e.id}/sign-in")
        out.append(IntegrationOut(
            id=e.id, kind="mcp" if m.mcp is not None else "extension", name=e.name, summary=e.summary,
            state="ready" if any(n.state == "running" for n in nodes) else "available", nodes=nodes,
            outputs=outputs,
            files=[IntegrationFilesOut(**f.model_dump()) for f in m.files], detail=detail))

    connected = bool(github.webhook_secret())
    follows = [{"repo": r["repo"], "channel": encode("channel", r["channel_id"]), "since": iso(r["created_at"])}
               for r in c.execute("SELECT * FROM github_follows WHERE workspace_id = ? ORDER BY id", (w.id,))]
    out.append(IntegrationOut(
        id="github", kind="service", name="GitHub",
        summary="PRs, reviews, CI, issues and releases from the repos a channel follows, a thread per PR.",
        state="ready" if connected and follows else "not_connected" if not connected else "available",
        detail={"connected": connected, "hook_url": f"{str(request.base_url).rstrip('/')}/v1/hooks/github",
                "follows": follows}))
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
