"""Auto-sync: a folder or file on a machine, published into a thread whenever it changes; and the
machine's watched folders, to pick one from (the file list its node last sent)."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Query, Request, Response

from .. import board
from .. import db as core_db
from .common import ApiError, Workspace, conn, decode, encode, iso, not_found, workspace
from .conversations import actor, thread_row, visible
from .models import FolderEntryOut, FolderOut, NewSync, SyncItemOut

router = APIRouter()


def seen_syncs(c: sqlite3.Connection, w: Workspace, p) -> list[dict]:
    chans = {r[0] for r in c.execute("""SELECT id FROM channels WHERE workspace_id = ? AND deleted_at IS NULL
                                        AND (kind = 'channel'
                                        OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))""",
                                     (w.id, p.member_id))}
    return [s for s in board.syncs(c) if s["channel_id"] in chans]


def sync_out(s: dict) -> SyncItemOut:
    return SyncItemOut(id=encode("sync", s["id"]), path=s["path"], channel=encode("channel", s["channel_id"]),
                       thread=encode("thread", s["thread_id"]), thread_title=s["thread_title"],
                       created_by=s.get("created_by_handle"), created_at=iso(s["created_at"]),
                       include_existing=bool(s["include_existing"]), paused=bool(s["paused"]),
                       last_synced_at=iso(s["last_synced_at"]))


@router.get("/workspaces/{ws}/syncs", response_model=list[SyncItemOut], tags=["syncs"])
def list_syncs(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """What's synced, into threads you can see."""
    return [sync_out(s) for s in seen_syncs(c, w, p)]


@router.post("/workspaces/{ws}/syncs", response_model=SyncItemOut, status_code=201, tags=["syncs"])
def new_sync(body: NewSync, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Publish a folder or file into a thread whenever it changes: an existing thread, or a new one in
    a channel. Not for guests."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't sync folders")
    if body.thread:
        root = thread_row(c, w, p, body.thread)
        channel_id, thread_id = root["channel_id"], root["id"]
    elif body.channel:
        channel_id, thread_id = visible(c, w, p, decode("channel", body.channel))["id"], None
    else:
        raise ApiError(400, "invalid_request", "say where: a thread, or a channel (a new thread there)")
    with core_db.transaction(c):
        sid = board.add_sync(c, body.path, p.member_id, channel_id=channel_id, thread_id=thread_id, title=body.title,
                             include_existing=body.include_existing)
    return sync_out(next(s for s in board.syncs(c) if s["id"] == sid))


@router.delete("/workspaces/{ws}/syncs/{sync}", status_code=204, tags=["syncs"])
def delete_sync(sync: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Stop syncing (what it published stays)."""
    sid = decode("sync", sync)
    if not any(s["id"] == sid for s in seen_syncs(c, w, p)):
        raise not_found("sync")
    with core_db.transaction(c):
        board.remove_sync(c, sid, p.member_id)
    return Response(status_code=204)


@router.get("/workspaces/{ws}/folders", response_model=FolderOut, tags=["syncs"])
def browse(request: Request, path: str = Query("", max_length=1000), w: Workspace = Depends(workspace),
           p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """A folder of the machine's watched tree (from the file list its node last sent): folders first,
    then files, newest first, to pick one to sync."""
    out = request.app.state.ctx.browse_files(c, p, [w.id], path)
    return FolderOut(root=out["root"], path=out["path"], updated_at=iso(out["updated_at"]),
                     entries=[FolderEntryOut(name=e["name"], path=e["path"], dir=bool(e.get("dir")),
                                             size=e.get("size") or 0, mtime=e.get("mtime") or 0, count=e.get("count"),
                                             kind=e.get("kind"), file=encode("file", e.get("asset_id")))
                              for e in out["entries"]])
