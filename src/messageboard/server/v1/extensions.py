"""Extensions: the catalogue core knows (registry.py), and which of a workspace's nodes have each."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Request

from .common import Workspace, caller, conn, encode, workspace
from .models import ExtensionCommandOut, ExtensionOut, ExtensionOnNodeOut, WorkspaceExtensionOut

router = APIRouter()


def extension_out(m) -> ExtensionOut:
    e = m.extension
    return ExtensionOut(id=e.id, name=e.name, version=e.version, summary=e.summary, platforms=list(e.platforms),
                        commands=[ExtensionCommandOut(kind=c.kind, title=c.title, outputs=[str(o) for o in c.outputs],
                                                      cancellable=c.cancellable) for c in m.commands],
                        tools=[t.name for t in m.tools], settings=m.settings)


@router.get("/extensions", response_model=list[ExtensionOut], tags=["extensions"])
def list_extensions(request: Request, p=Depends(caller)):
    """Every extension core knows: what it adds (commands, tools for agents) and its settings, as a
    JSON Schema the apps draw as a form."""
    return [extension_out(m) for m in request.app.state.ctx.registry.manifests.values()]


@router.get("/workspaces/{ws}/extensions", response_model=list[WorkspaceExtensionOut], tags=["extensions"])
def list_workspace_extensions(request: Request, w: Workspace = Depends(workspace),
                              c: sqlite3.Connection = Depends(conn)):
    """Each extension and the workspace's nodes that have it, with its state on each. An app shows
    an extension's results if any node has it (Settings › Integrations)."""
    ctx = request.app.state.ctx
    tokens = {r["name"]: r["id"] for r in c.execute(
        """SELECT t.id, t.name FROM tokens t JOIN workspace_members m ON m.member_id = t.member_id
           AND m.workspace_id = ? WHERE t.kind = 'node'""", (w.id,))}
    on: dict[str, list[ExtensionOnNodeOut]] = {}
    streams = getattr(ctx, "streams", None)
    for n in (streams.nodes.values() if streams is not None else []):
        if n.token_name not in tokens:
            continue
        for e in n.extensions:
            on.setdefault(e["id"], []).append(ExtensionOnNodeOut(node=encode("node", tokens[n.token_name]),
                                                                 machine=n.machine, version=e.get("version"),
                                                                 state=e.get("state")))
    return [WorkspaceExtensionOut(**extension_out(m).model_dump(), nodes=on.get(i, []))
            for i, m in ctx.registry.manifests.items()]
