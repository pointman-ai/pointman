"""Usage and telemetry: tokens by agent, model, machine and day, time spent working, woken runs and
who wrote to whom (usage.py); and the telemetry board's panels, each a chart (telemetry.py). Their
shapes are the same as /api's, which the apps already draw."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Query
from pydantic import BaseModel, Field

from .. import telemetry, usage
from .common import ApiError, Workspace, conn, workspace
from .conversations import actor

router = APIRouter()


class Layout(BaseModel):
    panels: list[dict] = Field([], max_length=60)


@router.get("/workspaces/{ws}/usage", response_model=dict, tags=["usage"])
def get_usage(days: int = Query(7, ge=1, le=90), tz: int = Query(0, ge=-840, le=840, description="minutes east of UTC"),
              w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Tokens by agent, model, machine and day, time spent working, woken runs, and who wrote to
    whom, over the last `days` days in your time zone."""
    return usage.summary(c, days=days, tz_minutes=tz)


@router.get("/workspaces/{ws}/telemetry", response_model=dict, tags=["usage"])
def get_telemetry(days: int = Query(7, ge=1, le=90), tz: int = Query(0, ge=-840, le=840),
                  w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """The telemetry board: its panels in order, each with a size and a chart, and every panel there is."""
    return telemetry.board(c, days=days, tz_minutes=tz)


@router.put("/workspaces/{ws}/telemetry/layout", response_model=dict, tags=["usage"])
def set_layout(body: Layout, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Which panels the telemetry board shows, at what size, in what order ([] for the default)."""
    try:
        return {"panels": telemetry.set_layout(c, body.panels, p.handle)}
    except telemetry.LayoutError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
