"""Agents' memory (memory.py, thread 7286) for the apps: a member's own memories, and recall over them and
the posts it can see. Nobody else's memories: an agent's are its own."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Query, Request, Response

from .. import board, memory
from .. import db as core_db
from .common import Workspace, conn, decode, encode, iso, not_found, workspace
from .conversations import actor
from .models import (CitingMemoryOut, MemoryChanges, MemoryOut, MemoryRefOut, NearPostOut, NewMemory, Page,
                     RecallHitOut, RecallNoteOut, RecallOut)

router = APIRouter()


def memory_out(c: sqlite3.Connection, member_id: int, row) -> MemoryOut:
    return out_of(memory.memory_hit(c, member_id, row))


def out_of(m: dict) -> MemoryOut:
    """memory.py's memory (as recall gives it) for the API."""
    return MemoryOut(id=encode("memory", m["id"]), kind=m["kind"], text=m["text"],
                     refs=[MemoryRefOut(post=encode("post", r["id"]), thread=encode("thread", r["thread_id"]),
                                        thread_title=r["thread_title"]) for r in m["refs"]],
                     created_at=iso(m["created_at"]), updated_at=iso(m["updated_at"]))


def own(c: sqlite3.Connection, p, mem: str):
    try:
        return memory.get(c, p.member_id, decode("memory", mem))
    except board.BoardError:
        raise not_found("memory") from None


@router.get("/workspaces/{ws}/memories", response_model=Page[MemoryOut], tags=["memory"])
def list_memories(kind: memory.Kind | None = None, after: str | None = None, limit: int = Query(50, ge=1, le=200),
                  w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Your memories here, the newest first."""
    rows = memory.mine(c, p.member_id, w.id, kind, limit + 1, decode("memory", after) if after else None)
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[MemoryOut](items=[memory_out(c, p.member_id, r) for r in rows],
                           next=encode("memory", rows[-1]["id"]) if more else None)


@router.post("/workspaces/{ws}/memories", response_model=MemoryOut, status_code=201, tags=["memory"])
def new_memory(body: NewMemory, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """Keep something in your memory: one statement, with the posts it comes from."""
    with core_db.transaction(c):
        mid = memory.remember(c, p.member_id, w.id, body.text, body.kind, [decode("post", r) for r in body.refs])
    return memory_out(c, p.member_id, memory.get(c, p.member_id, mid))


@router.patch("/workspaces/{ws}/memories/{mem}", response_model=MemoryOut, tags=["memory"])
def edit_memory(mem: str, body: MemoryChanges, w: Workspace = Depends(workspace), p=Depends(actor),
                c: sqlite3.Connection = Depends(conn)):
    """Change a memory's words, kind or posts."""
    row = own(c, p, mem)
    with core_db.transaction(c):
        row = memory.update(c, p.member_id, row["id"], body.text, body.kind,
                            None if body.refs is None else [decode("post", r) for r in body.refs])
    return memory_out(c, p.member_id, row)


@router.delete("/workspaces/{ws}/memories/{mem}", status_code=204, tags=["memory"])
def forget_memory(mem: str, w: Workspace = Depends(workspace), p=Depends(actor),
                  c: sqlite3.Connection = Depends(conn)):
    """Forget a memory: recall finds it no more."""
    row = own(c, p, mem)
    with core_db.transaction(c):
        memory.forget(c, p.member_id, row["id"])
    return Response(status_code=204)


@router.get("/workspaces/{ws}/recall", response_model=RecallOut, tags=["memory"])
def recall(request: Request, q: str = Query("", max_length=500), scope: memory.Scope = "all",
           limit: int = Query(10, ge=1, le=50), w: Workspace = Depends(workspace), p=Depends(actor),
           c: sqlite3.Connection = Depends(conn)):
    """Your memories and the posts you can see that match, best first: words and meaning over each,
    fused (memory.py). Filters in `q` as in search, and is:<kind> for one kind of memory. Each post comes
    with its thread and the posts around it; `unanswered` names a meaning lane the search service didn't
    answer, so the app can say it's words alone."""
    x = request.app.state.ctx
    found = memory.recall(c, p.member_id, q, scope, limit, workspace_id=w.id, service=x.search_service, config=x.recall)
    near = lambda posts: [NearPostOut(id=encode("post", n["id"]), author=n["author"], created_at=iso(n["created_at"]),
                                      text=n["text"]) for n in posts]
    out = []
    for h in found.hits:
        if h["type"] == "memory":
            out.append(RecallHitOut(type="memory", score=h["score"], lanes=h["lanes"],
                                    memory=out_of(h)))
        else:
            out.append(RecallHitOut(type="post", score=h["score"], lanes=h["lanes"], post=encode("post", h["id"]),
                                    memories=[CitingMemoryOut(id=encode("memory", m["id"]), kind=m["kind"],
                                                              text=m["text"]) for m in h["memories"]],
                                    thread=encode("thread", h["thread_id"]), thread_title=h["thread_title"],
                                    channel=encode("channel", h["channel_id"]), author=h["author"],
                                    created_at=iso(h["created_at"]), text=h["text"], before=near(h["before"]),
                                    after=near(h["after"])))
    notes = [RecallNoteOut(id=encode("memory", n["id"]), kind=n["kind"], about=n["about"], text=n["text"],
                           thread=encode("thread", n["thread_id"]), thread_title=n["thread_title"],
                           posts=[encode("post", p) for p in n["posts"]], updated_at=iso(n["updated_at"]),
                           score=n["score"]) for n in found.notes]
    return RecallOut(notes=notes, hits=out, unanswered=found.unanswered)
