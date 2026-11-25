"""Usage and telemetry: tokens by agent, model, machine and day, time spent working, woken runs and
who wrote to whom (usage.py); and the telemetry board's panels, each a chart (telemetry.py). Their
shapes are the same as /api's, which the apps already draw."""

from __future__ import annotations

import sqlite3
from typing import Any, Literal

from fastapi import APIRouter, Depends, Query, Request, Response
from pydantic import BaseModel, Field

from .. import agent_log, ext_panels, telemetry, timings, usage
from .. import db as core_db
from .common import ApiError, Workspace, conn, decode, encode, iso, person, workspace
from .conversations import actor
from .models import Page

router = APIRouter()


class Layout(BaseModel):
    panels: list[dict] = Field([], max_length=60)


@router.get("/workspaces/{ws}/usage", response_model=dict, tags=["usage"])
def get_usage(days: int = Query(7, ge=1, le=90), tz: int = Query(0, ge=-840, le=840, description="minutes east of UTC"),
              w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Tokens by agent, model, machine and day, time spent working, woken runs, and who wrote to
    whom, over the last `days` days in your time zone."""
    return usage.summary(c, days=days, tz_minutes=tz)


def _extension_panels(request: Request, c, w: Workspace):
    """Extensions' panels for the board (ext_panels.py, MB-276): (those there are, the wanted ones' charts)."""
    registry = getattr(request.app.state.ctx, "registry", None)
    return lambda wanted: (ext_panels.available(registry, c, w.id), ext_panels.specs(registry, c, w.id, wanted))


@router.get("/workspaces/{ws}/telemetry", response_model=dict, tags=["usage"])
def get_telemetry(request: Request, days: int = Query(7, ge=1, le=90), tz: int = Query(0, ge=-840, le=840),
                  group_by: usage.GroupBy = Query("agent"),
                  w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """The telemetry board: its panels in order, each with a size and a chart, and every panel there is,
    extensions' among them (`rota/accounts@mac-m4`, MB-276)."""
    return telemetry.board(c, days=days, tz_minutes=tz, workspace_id=w.id, extensions=_extension_panels(request, c, w),
                           group_by=group_by)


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
    channel: str | None = Field(None, description="where it was spawned")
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
        channel = e.get("channel")
        out.append(TelemetryEventOut(at=iso(e["at"]), what=e["what"], agent=e["agent"], by=e["by"], how=e["how"],
                                     machine=e["machine"], folder=e["folder"], old=e["old"],
                                     channel=encode("channel", int(channel)) if str(channel or "").isdigit() else None))
    return out


@router.put("/workspaces/{ws}/telemetry/layout", response_model=dict, tags=["usage"])
def set_layout(body: Layout, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """Which panels the telemetry board shows, at what size, in what order ([] for the default)."""
    try:
        extra = ext_panels.available(getattr(request.app.state.ctx, "registry", None), c, w.id)
        return {"panels": telemetry.set_layout(c, body.panels, p.handle, extra)}
    except telemetry.LayoutError as e:
        raise ApiError(400, "invalid_request", str(e)) from None


class TimingsIn(BaseModel):
    """A batch of what an app timed (MB-199): sent about once a minute, or when the app goes to the
    background."""
    device: str = Field(max_length=200, examples=["James's iPhone"])
    app: Literal["ios", "mac"]
    build: str = Field(max_length=200, examples=["1.4 (212)"])
    items: list[Any] = Field(max_length=timings.MAX_ITEMS, description=(
        "each {name, ms, from, detail, at}: name channel | launch | send | inbox | needs-you | today; "
        "from (a channel's) cache | prefetched | cold | disk; at in ISO 8601. One that doesn't make sense is "
        "dropped, not refused, so the rest are kept"))


class TimingOut(BaseModel):
    id: str = Field(examples=["tim_42"])
    name: str = Field(examples=["channel"])
    ms: int
    from_: str | None = Field(None, alias="from", description="a channel's: cache | prefetched | cold | disk")
    detail: str = Field(examples=["50 posts"])
    at: str = Field(description="when the app timed it, by its clock")
    device: str
    app: str = Field(examples=["ios"])
    build: str
    member: str = Field(description="whose app (handle)")

    model_config = {"populate_by_name": True}


@router.post("/workspaces/{ws}/timings", status_code=204, tags=["usage"])
def add_timings(body: TimingsIn, w: Workspace = Depends(workspace), p=Depends(person),
                c: sqlite3.Connection = Depends(conn)):
    """What an app timed: how long you waited for a channel, the first screen, a post to send. Any
    person's app in the workspace sends them; the latency bench reads them back (MB-245)."""
    with core_db.transaction(c):
        timings.record(c, w.id, p.member_id, body.device, body.app, body.build, body.items)
    return Response(status_code=204)


@router.get("/workspaces/{ws}/timings", response_model=Page[TimingOut], response_model_by_alias=True,
            tags=["usage"])
def list_timings(name: str | None = Query(None, examples=["channel"]),
                 since: str | None = Query(None, description="ISO 8601: only those timed at or after it"),
                 after: str | None = None, limit: int = Query(500, ge=1, le=5000),
                 w: Workspace = Depends(workspace), p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """The apps' timings, newest first, for the workspace's owners and admins (the latency bench,
    MB-197): one `name`, and `since` a time. Kept 30 days."""
    if w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "the apps' timings are for the workspace's owners and admins")
    start = None
    if since is not None and (start := timings.when(since)) is None:
        raise ApiError(400, "invalid_request", "since: a time in ISO 8601, like 2026-10-06T14:00:00Z")
    rows = timings.read(c, w.id, name=name, since=start, before=decode("timing", after) if after else None,
                        limit=limit)
    more = len(rows) > limit
    rows = rows[:limit]
    items = [TimingOut(id=encode("timing", r["id"]), name=r["name"], ms=r["ms"], from_=r["origin"],
                       detail=r["detail"], at=iso(r["at"]), device=r["device"], app=r["app"], build=r["build"],
                       member=r["handle"]) for r in rows]
    return Page[TimingOut](items=items, next=encode("timing", rows[-1]["id"]) if more else None)
