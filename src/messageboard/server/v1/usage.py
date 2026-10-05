"""Usage and telemetry: tokens by agent, model, machine and day, time spent working, woken runs and
who wrote to whom (usage.py); and the telemetry board's panels, each a chart (telemetry.py). Their
shapes are the same as /api's, which the apps already draw."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Query
from pydantic import BaseModel, Field

from .. import agent_log, telemetry, usage
from .common import ApiError, Workspace, conn, encode, iso, workspace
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
    return telemetry.board(c, days=days, tz_minutes=tz, workspace_id=w.id)


class TelemetryEventOut(BaseModel):
    """One event behind a panel's point (agent_log.py): for "agents", an agent that joined (a session
    registering itself, `mb member add`), was spawned, despawned or renamed."""
    at: str
    what: str = Field(examples=["joined"], description="joined | spawned | despawned | renamed")
    agent: str = Field(description="its handle")
    by: str | None = Field(None, description="who brought it in, or renamed it (handle)")
    how: str | None = Field(None, examples=["session", "/spawn", "member add"])
    machine: str | None = None
    folder: str | None = None
    thread: str | None = Field(None, description="where it was spawned")
    old: str | None = Field(None, description="renamed: its handle before")


@router.get("/workspaces/{ws}/telemetry/events", response_model=list[TelemetryEventOut], tags=["usage"])
def telemetry_events(events: str = Query(..., examples=["agents"]),
                     from_: str = Query(..., alias="from", examples=["2026-10-05"]),
                     to: str = Query(..., examples=["2026-10-05"]), tz: int = Query(0, ge=-840, le=840),
                     w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """The events behind a telemetry panel's points (its `drill`): from day `from` to day `to`, in
    your time zone, newest first."""
    try:
        rows = agent_log.events(c, w.id, events, from_, to, tz)
    except ValueError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    out = []
    for e in rows:
        thread = e.get("thread")
        out.append(TelemetryEventOut(at=iso(e["at"]), what=e["what"], agent=e["agent"], by=e["by"], how=e["how"],
                                     machine=e["machine"], folder=e["folder"], old=e["old"],
                                     thread=encode("thread", int(thread)) if str(thread or "").isdigit() else None))
    return out


@router.put("/workspaces/{ws}/telemetry/layout", response_model=dict, tags=["usage"])
def set_layout(body: Layout, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Which panels the telemetry board shows, at what size, in what order ([] for the default)."""
    try:
        return {"panels": telemetry.set_layout(c, body.panels, p.handle)}
    except telemetry.LayoutError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
