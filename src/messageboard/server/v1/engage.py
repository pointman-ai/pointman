"""The engagement log over /v1 (engage.py; thread 9495): the apps say when a person opens a thread or a task and
from where, and when they leave it, how long they stayed. What it counts ranks search and suggestions."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Response

from .. import engage
from .common import ApiError, Workspace, conn, decode, encode, not_found, person, workspace
from .conversations import channel_row
from .items import item_row
from .models import EngagementClose, EngagementOpen, EngagementOpened

router = APIRouter()


@router.post("/workspaces/{ws}/engagements", response_model=EngagementOpened, status_code=201, tags=["attention"])
def open_engagement(body: EngagementOpen, w: Workspace = Depends(workspace), p=Depends(person),
                    c: sqlite3.Connection = Depends(conn)):
    """You've opened a channel or a task: a visit starts now. Close it with its id when you leave."""
    if body.subject.startswith("ch_"):
        kind, sid = "channel", channel_row(c, w, p, body.subject)["id"]
    else:
        kind, sid = "item", item_row(c, w, body.subject)["id"]
    if (eid := engage.open_(c, w.id, p.member_id, kind, sid, body.source, body.query)) is None:
        raise ApiError(403, "forbidden", "only people's visits are logged")
    return EngagementOpened(id=encode("engagement", eid))


@router.post("/workspaces/{ws}/engagements/{eng}/close", status_code=204, tags=["attention"])
def close_engagement(eng: str, body: EngagementClose, w: Workspace = Depends(workspace), p=Depends(person),
                     c: sqlite3.Connection = Depends(conn)):
    """You've left it: how long it was on screen, and whether you read to the end. Closing twice is fine."""
    if not engage.close(c, p.member_id, decode("engagement", eng), body.dwell, body.read_to_end):
        raise not_found("engagement")
    return Response(status_code=204)
