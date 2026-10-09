"""A spawn's folder on /v1 (spawn_folders.py; James, thread 1018 [6064]): the card an owner allows, signed by
their device's key through a device's own app (as a permission rule's), or says not now to. Either way the
agent starts: in the folder once its node has added it, else in ~/agents."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Request

from .. import spawn_folders, terminals
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, not_found, workspace
from .conversations import visible
from .models import FolderApproval, SpawnFolder
from .terminals import checked, owner, refused

router = APIRouter()


def folder_out(r, asked_by: str | None, decided_by: str | None) -> SpawnFolder:
    return SpawnFolder(id=spawn_folders.ref(r["id"]), machine=r["machine"], folder=r["folder"], agent=r["handle"],
                       asked_by=asked_by, state=r["state"], deadline=iso(r["deadline"]),
                       instead=spawn_folders.home(r["handle"]), decided_by=decided_by, device=r["device"],
                       result=r["result"])


def folders_out(c: sqlite3.Connection, message_ids: list[int]) -> dict[int, SpawnFolder]:
    """The cards these posts are, by post: one query, however many."""
    if not message_ids:
        return {}
    rows = c.execute(f"""SELECT r.*, a.handle AS asker, d.handle AS decider FROM spawn_folders r
                         JOIN members a ON a.id = r.asked_by LEFT JOIN members d ON d.id = r.decided_by
                         WHERE r.message_id IN ({','.join('?' * len(message_ids))})""", message_ids).fetchall()
    return {r["message_id"]: folder_out(r, r["asker"], r["decider"]) for r in rows}


def one(c: sqlite3.Connection, fid: int) -> SpawnFolder:
    r = c.execute("SELECT message_id FROM spawn_folders WHERE id = ?", (fid,)).fetchone()
    return folders_out(c, [r["message_id"]])[r["message_id"]]


def row(c: sqlite3.Connection, w: Workspace, p, fold: str):
    """A card in this workspace, in a channel the caller sees."""
    r = c.execute("SELECT * FROM spawn_folders WHERE id = ? AND workspace_id = ?",
                  (decode("folder", fold), w.id)).fetchone()
    if r is None:
        raise not_found("folder card")
    try:
        visible(c, w, p, r["channel_id"])
    except ApiError:
        raise not_found("folder card") from None
    return r


@router.get("/workspaces/{ws}/folders/{fold}", response_model=SpawnFolder, tags=["spawning"])
def get_folder(fold: str, w: Workspace = Depends(workspace), p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """A spawn's folder card as it is now (the same as its post's `folder`)."""
    return one(c, row(c, w, p, fold)["id"])


@router.post("/workspaces/{ws}/folders/{fold}/allow", response_model=SpawnFolder, tags=["spawning"])
def allow_folder(fold: str, body: FolderApproval, request: Request, w: Workspace = Depends(workspace),
                 p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """Allow it, signed by your device: its machine's node is sent `folder.allow` with the signature, checks it
    against the devices pinned there, makes the folder and adds it, and the agent starts there. Owners only,
    through a device's app; audited. 409 once it isn't open, or while the node isn't on the stream taking it."""
    owner(c, w, p)
    r = row(c, w, p, fold)
    if r["state"] != "open":
        raise ApiError(409, "conflict", "that card isn't open any more")
    if not request.app.state.ctx.streams.takes(r["machine"], spawn_folders.KIND, w.id):
        raise ApiError(409, "conflict", f"{r['machine']}'s node isn't on the stream taking folders: try again when "
                                        "it's back")
    device = checked(c, p, body.signed, {"op": spawn_folders.KIND, "ws": encode("workspace", w.id),
                                         "machine": r["machine"], "request": spawn_folders.ref(r["id"]),
                                         "folder": r["folder"]})
    try:
        spawn_folders.approve(c, r, p, w.id, body.signed.model_dump(), device)
    except terminals.Refused as e:
        raise refused(e) from None
    return one(c, r["id"])


@router.post("/workspaces/{ws}/folders/{fold}/decline", response_model=SpawnFolder, tags=["spawning"])
def decline_folder(fold: str, w: Workspace = Depends(workspace), p=Depends(caller),
                   c: sqlite3.Connection = Depends(conn)):
    """Not now: the agent starts in ~/agents/<name> on that machine instead. Owners only, unsigned; audited.
    409 once it isn't open."""
    if p.token_kind != "app" or w.role != "owner":
        raise ApiError(403, "forbidden", "only the workspace's owners answer folder cards, through an app")
    r = row(c, w, p, fold)
    try:
        spawn_folders.decline(c, r, p, w.id)
    except terminals.Refused as e:
        raise refused(e) from None
    return one(c, r["id"])
