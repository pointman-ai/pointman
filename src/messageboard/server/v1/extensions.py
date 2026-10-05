"""Extensions: the catalogue core knows (registry.py, and a workspace's from their own repos,
extension_releases.py), and which of a workspace's nodes have each."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Request
from pydantic import BaseModel, Field

from .. import audit, extension_releases, github_app
from .. import db as core_db
from .common import CODES, ApiError, Workspace, caller, conn, encode, not_found, person, workspace
from .models import ExtensionCommandOut, ExtensionOut, ExtensionOnNodeOut, WorkspaceExtensionOut

router = APIRouter()


def extension_out(m, source: dict | None = None) -> ExtensionOut:
    e = m.extension
    return ExtensionOut(id=e.id, name=e.name, version=e.version, summary=e.summary, platforms=list(e.platforms),
                        commands=[ExtensionCommandOut(kind=c.kind, title=c.title, outputs=[str(o) for o in c.outputs],
                                                      cancellable=c.cancellable) for c in m.commands],
                        tools=[t.name for t in m.tools], settings=m.settings, source=source)


@router.get("/extensions", response_model=list[ExtensionOut], tags=["extensions"])
def list_extensions(request: Request, p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """Every extension the caller can install: what it adds (commands, tools for agents) and its
    settings, as a JSON Schema the apps draw as a form. Core's own, then those from their own repos
    in the caller's workspaces (MB-37), each with its `source`. `version` is the latest."""
    got = extension_releases.manifests(request.app.state.ctx.registry, c, member_id=p.member_id)
    return [extension_out(m, source) for m, source in got.values()]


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
    return [WorkspaceExtensionOut(**extension_out(m, source).model_dump(), nodes=on.get(i, []))
            for i, (m, source) in extension_releases.manifests(ctx.registry, c, workspace_id=w.id).items()]


# ---------------------------------------------------------------- from their own repos (MB-37)

class ReleaseIn(BaseModel):
    repo: str = Field(examples=["pointman-ai/mb-rota"], description="<owner>/mb-<id>, on an account the "
                                                                     "workspace installed the GitHub App on")
    tag: str | None = Field(None, examples=["v0.6.0"], description="a release's tag; left out, its newest release")


def _owner(w: Workspace) -> None:
    if w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "only the workspace's owners and admins change its catalogue of extensions")


@router.post("/workspaces/{ws}/extensions", status_code=201, response_model=ExtensionOut, tags=["extensions"])
def add_to_catalogue(body: ReleaseIn, request: Request, w: Workspace = Depends(workspace), p=Depends(person),
                      c: sqlite3.Connection = Depends(conn)):
    """Add an extension from its own repo to the workspace's catalogue (owners and admins): core fetches
    the release through the GitHub App, checks its extension.toml (the repo's id, the tag's version),
    packs it and keeps it. Later releases come in by themselves, from GitHub's release events. Nodes
    install it with `pointman node add <id>`, or from the apps."""
    _owner(w)
    taken = extension_releases.taken(request.app.state.ctx.registry)
    try:
        got = extension_releases.add(c, w.id, body.repo.strip(), body.tag, p, taken)
    except extension_releases.ReleaseError as e:
        raise ApiError(e.status, CODES.get(e.status, "unavailable"), str(e)) from None
    except github_app.GitHubError as e:
        raise ApiError(e.status, "unavailable", str(e)) from None
    return extension_out(got.manifest, got.source)


@router.delete("/workspaces/{ws}/extensions/{ext}", tags=["extensions"])
def remove_from_catalogue(ext: str, request: Request, w: Workspace = Depends(workspace), p=Depends(person),
                     c: sqlite3.Connection = Depends(conn)) -> dict:
    """Take an extension from its own repo out of the workspace's catalogue, every version (owners and
    admins). Nodes that have it keep it until it's removed there; GitHub's next release adds it again."""
    _owner(w)
    with core_db.transaction(c):
        n = extension_releases.remove(c, w.id, ext)
        if n:
            audit.by(c, p, "extension.unlisted", ext, {"versions": n}, w.id)
    if not n:
        raise not_found("extension")
    return {"removed": ext, "versions": n}
