"""Auto-sync: a folder or file on a machine, published into a channel (or a thread in it) whenever it changes; and the
machine's watched folders, to pick one from (the file list its node last sent)."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Query, Request, Response

from .. import board, replies
from .. import db as core_db
from .common import ApiError, Workspace, conn, decode, encode, iso, not_found, workspace
from .conversations import actor, visible
from .models import FolderEntryOut, FolderOut, NewSync, SyncItemOut

router = APIRouter()


def seen_syncs(c: sqlite3.Connection, w: Workspace, p) -> list[dict]:
    syncs = board.syncs(c)
    ids = sorted({s["channel_id"] for s in syncs})
    chans = {r[0] for r in c.execute(f"""SELECT k.id FROM channels k WHERE k.id IN ({",".join("?" * len(ids))})
                                         AND k.workspace_id = ? AND {board.visible_sql("k", p.member_id)}""",
                                     (*ids, w.id))} if ids else set()
    return [s for s in syncs if s["channel_id"] in chans]


def sync_out(s: dict) -> SyncItemOut:
    return SyncItemOut(id=encode("sync", s["id"]), path=s["path"], channel=encode("channel", s["channel_id"]),
                       in_thread=encode("post", s["in_thread"]),
                       created_by=s.get("created_by_handle"), created_at=iso(s["created_at"]),
                       include_existing=bool(s["include_existing"]), paused=bool(s["paused"]),
                       last_synced_at=iso(s["last_synced_at"]))


@router.get("/workspaces/{ws}/syncs", response_model=list[SyncItemOut], tags=["syncs"])
def list_syncs(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """What's synced, into channels you can see."""
    return [sync_out(s) for s in seen_syncs(c, w, p)]


@router.post("/workspaces/{ws}/syncs", response_model=SyncItemOut, status_code=201, tags=["syncs"])
def new_sync(body: NewSync, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Publish a folder or file into a channel, or a thread in it, whenever it changes. It makes no channel. Not for
    guests."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't sync folders")
    channel_id = visible(c, w, p, decode("channel", body.channel))["id"]
    in_thread = decode("post", body.in_thread) if body.in_thread else None
    try:
        with core_db.transaction(c):
            sid = board.add_sync(c, body.path, p.member_id, channel_id=channel_id, in_thread=in_thread,
                                 include_existing=body.include_existing)
    except replies.Misplaced as e:
        raise ApiError(422, "invalid_request", str(e)) from None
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
