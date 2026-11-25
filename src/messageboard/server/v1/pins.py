"""Posts you pinned (post_pins.py, docs/dev/pins.md, MB-624): yours alone, like a bookmark. Pin one you can see (with
its thread, `with_thread`), unpin it, and list yours, newest first. Each change is a `pin.added` or `pin.removed` to
your other apps, and moves Pinned in Today."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Query, Response

from .. import db as core_db, post_pins
from .common import Workspace, conn, decode, encode, iso, not_found, workspace
from .conversations import actor, post_row
from .models import NewPostPin, Page, PostPinOut

router = APIRouter()


def post_pins_out(c: sqlite3.Connection, workspace_id: int, member_id: int, rows: list) -> list[PostPinOut]:
    """Pins as their pinner sees them (GET …/pins, and pin.added)."""
    return [PostPinOut(**{**o, "pinned_at": iso(o["pinned_at"]), "active_at": iso(o["active_at"])})
            for o in post_pins.out(c, workspace_id, member_id, rows)]


@router.get("/workspaces/{ws}/pins", response_model=Page[PostPinOut], tags=["pins"])
def list_post_pins(after: str | None = None, limit: int = Query(50, ge=1, le=200), w: Workspace = Depends(workspace),
                   p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Your pinned posts here, the newest pin first. One whose post was deleted since stays, as a missing Ref; one in
    a channel you can no longer see is left out until you can."""
    rows = post_pins.mine(c, p.member_id, w.id, limit + 1, decode("pin", after) if after else None)
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[PostPinOut](items=post_pins_out(c, w.id, p.member_id, rows),
                            next=encode("pin", rows[-1]["id"]) if more else None)


@router.put("/workspaces/{ws}/pins/{post}", response_model=PostPinOut, tags=["pins"])
def pin_post(post: str, body: NewPostPin | None = None, w: Workspace = Depends(workspace), p=Depends(actor),
             c: sqlite3.Connection = Depends(conn)):
    """Pin a post you can see, with its thread if `with_thread`. Again: only `with_thread` changes. 404 for one you can't
    see."""
    row = post_row(c, w, p, post)
    with core_db.transaction(c):
        post_pins.pin(c, p.member_id, row["id"], w.id, (body or NewPostPin()).with_thread)
    return post_pins_out(c, w.id, p.member_id, [post_pins.one(c, p.member_id, w.id, row["id"])])[0]


@router.delete("/workspaces/{ws}/pins/{post}", status_code=204, tags=["pins"])
def unpin_post(post: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Unpin it: 404 if you hadn't pinned it."""
    with core_db.transaction(c):
        if not post_pins.unpin(c, p.member_id, decode("post", post), w.id):
            raise not_found("pin")
    return Response(status_code=204)
