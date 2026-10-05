"""Agents in a workspace: who's available to @mention (and whether they'd answer now), and their
runs: what each woken session is doing, and stopping one.

Runs are seen by whoever can see the channel they were woken in. Only a person (an app) stops a
run, and it's audited. Every run's start, change and finish is also an event (`run.updated`), so
the apps' "working" views follow it live.
"""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Query

from .. import agent_registry, audit, board
from .. import db as core_db
from .common import ApiError, Workspace, conn, decode, encode, iso, not_found, workspace
from .conversations import actor, thread_row, visible
from .models import (AgentChanges, AgentLimits, AgentOut, AuthorOut, AvailableOut, LastSeenOut, Page, RunActivityOut,
                     RunOut)

router = APIRouter()
RUN_SELECT = """SELECT r.*, m.handle, m.name, m.kind AS member_kind FROM agent_runs r
                JOIN members m ON m.id = r.member_id JOIN channels c ON c.id = r.channel_id"""


def runs_seen(w: Workspace, p) -> tuple[str, tuple]:
    return ("""c.workspace_id = ? AND (c.kind = 'channel'
               OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))""", (w.id, p.member_id))


def run_out(r: sqlite3.Row) -> RunOut:
    return RunOut(id=encode("run", r["id"]),
                  agent=AuthorOut(id=encode("member", r["member_id"]), handle=r["handle"], name=r["name"],
                                  kind=r["member_kind"]),
                  status=r["status"], channel=encode("channel", r["channel_id"]), thread=encode("thread", r["thread_id"]),
                  trigger=encode("post", r["trigger_message_id"]), started_at=iso(r["started_at"]),
                  finished_at=iso(r["finished_at"]), activity=r["activity"], steps=r["steps"], summary=r["summary"],
                  error=r["error"], cost_usd=r["cost_usd"])


def runs_by_id(c: sqlite3.Connection, ids: list[int]) -> dict[int, RunOut]:
    if not ids:
        return {}
    return {r["id"]: run_out(r) for r in c.execute(RUN_SELECT + f" WHERE r.id IN ({','.join('?' * len(ids))})", ids)}


def run_row(c: sqlite3.Connection, w: Workspace, p, run: str) -> sqlite3.Row:
    cond, args = runs_seen(w, p)
    row = c.execute(RUN_SELECT + f" WHERE r.id = ? AND {cond}", (decode("run", run), *args)).fetchone()
    if row is None:
        raise not_found("run")
    return row


@router.get("/workspaces/{ws}/available", response_model=list[AvailableOut], tags=["agents"])
def list_available(thread: str | None = None, channel: str | None = None, w: Workspace = Depends(workspace),
                   p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Everyone you could @mention, best first: whoever's in the thread (or channel) you name, then
    agents that would answer now (working, live, or woken by a node when mentioned), then the rest."""
    thread_id = thread_row(c, w, p, thread)["id"] if thread else None
    channel_id = visible(c, w, p, decode("channel", channel))["id"] if channel else None
    members = {r[0] for r in c.execute("SELECT member_id FROM workspace_members WHERE workspace_id = ?", (w.id,))}
    channels = {r[0] for r in c.execute("SELECT id FROM channels WHERE workspace_id = ? AND kind = 'channel'", (w.id,))}
    out = []
    for m in board.available_members(c, p.member_id, thread_id=thread_id, channel_id=channel_id):
        if m["id"] not in members:
            continue
        last = m.get("last_post")
        out.append(AvailableOut(
            member=AuthorOut(id=encode("member", m["id"]), handle=m["handle"], name=m["name"], kind=m["kind"]),
            status=m["status"], activity=m["activity"], description=m.get("description"),
            machine=m.get("machine") if m.get("session_id") else None, last_active_at=iso(m["last_active"]),
            in_thread_at=iso(m["last_in_thread"]), in_channel_at=iso(m["last_in_channel"]),
            last_post=LastSeenOut(channel=encode("channel", last["channel_id"]), thread=encode("thread", last["thread_id"]),
                                  title=last["title"], at=iso(last["at"]))
            if last and last["channel_id"] in channels else None))
    return out


@router.get("/workspaces/{ws}/runs", response_model=Page[RunOut], tags=["agents"])
def list_runs(active: bool = Query(False, description="only those running (or stopping)"),
              channel: str | None = None, agent: str | None = Query(None, description="a handle"),
              after: str | None = None, limit: int = Query(30, ge=1, le=100), w: Workspace = Depends(workspace),
              p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Agents' runs you can see, the newest first."""
    cond, args = runs_seen(w, p)
    where, params = [cond], list(args)
    if active:
        where.append("r.status IN ('running', 'cancelling')")
    if channel:
        where.append("r.channel_id = ?")
        params.append(visible(c, w, p, decode("channel", channel))["id"])
    if agent:
        where.append("m.handle = ?")
        params.append(agent.lstrip("@").lower())
    if after:
        where.append("r.id < ?")
        params.append(decode("run", after))
    rows = c.execute(RUN_SELECT + " WHERE " + " AND ".join(where) + " ORDER BY r.id DESC LIMIT ?",
                     (*params, limit + 1)).fetchall()
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[RunOut](items=[run_out(r) for r in rows], next=encode("run", rows[-1]["id"]) if more else None)


@router.get("/workspaces/{ws}/runs/{run}", response_model=RunOut, tags=["agents"])
def get_run(run: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    return run_out(run_row(c, w, p, run))


@router.get("/workspaces/{ws}/runs/{run}/activity", response_model=list[RunActivityOut], tags=["agents"])
def run_activity(run: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """What a run has been doing, oldest first: each change in its activity, with when (James, thread 2484
    [2725]: behind an agent's line in a thread's status, to see whether it's heading the right way)."""
    row = run_row(c, w, p, run)
    return [RunActivityOut(at=iso(r["at"]), activity=r["activity"], steps=r["steps"])
            for r in c.execute("SELECT at, activity, steps FROM run_activity WHERE run_id = ? ORDER BY at",
                               (row["id"],))]


@router.post("/workspaces/{ws}/runs/{run}/stop", response_model=RunOut, tags=["agents"])
def stop_run(run: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Stop a run: its node ends the session. People only (through an app), not guests; audited.
    Stopping one that's already stopping or done changes nothing."""
    if p.token_kind != "app" or w.role == "guest":
        raise ApiError(403, "forbidden", "only a person (not a guest) stops an agent's run")
    row = run_row(c, w, p, run)
    if c.execute("UPDATE agent_runs SET status = 'cancelling' WHERE id = ? AND status = 'running'",
                 (row["id"],)).rowcount:
        audit.by(c, p, "run.stop", encode("run", row["id"]), workspace_id=w.id)
    return run_out(run_row(c, w, p, run))


# ---------------------------------------------------------------- the registry (agent_registry.py)

AGENT_SELECT = """SELECT m.id, m.handle, m.name, m.description, m.wake, s.machine, s.folder, s.client, s.model, s.mcp,
                         s.resident, s.limits, s.behaviors, s.mcp_servers, s.source, s.updated_at,
                         e.handle AS editor
                  FROM members m LEFT JOIN agent_settings s ON s.member_id = m.id
                  LEFT JOIN members e ON e.id = s.updated_by"""


def agent_out(r: sqlite3.Row) -> AgentOut:
    return AgentOut(id=encode("member", r["id"]), handle=r["handle"], name=r["name"], description=r["description"],
                    machine=r["machine"], folder=r["folder"], client=r["client"] or "claude", model=r["model"],
                    mcp=r["mcp"] or "board", resident=bool(r["resident"]),
                    limits=AgentLimits(**(core_db.loads(r["limits"], {}) or {})),
                    behaviors=agent_registry.behaviors(r["behaviors"]),
                    mcp_servers=agent_registry.behaviors(r["mcp_servers"]), source=r["source"],
                    wakes=bool(r["wake"]), updated_at=iso(r["updated_at"]), updated_by=r["editor"])


def agents_by_id(c: sqlite3.Connection, ids: list[int]) -> dict[int, AgentOut]:
    if not ids:
        return {}
    return {r["id"]: agent_out(r) for r in c.execute(AGENT_SELECT + f" WHERE m.id IN ({','.join('?' * len(ids))})",
                                                     ids)}


def agent_row(c: sqlite3.Connection, w: Workspace, handle: str) -> sqlite3.Row:
    row = c.execute(AGENT_SELECT + """ WHERE m.handle = ? AND m.kind = 'agent' AND m.session_id IS NULL
                                      AND m.despawned_at IS NULL AND m.id IN
                                      (SELECT member_id FROM workspace_members WHERE workspace_id = ?)""",
                    (handle.lstrip("@").lower(), w.id)).fetchone()
    if row is None:
        raise not_found("agent")
    return row


@router.get("/workspaces/{ws}/agents", response_model=list[AgentOut], tags=["agents"])
def list_agents(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """The workspace's agents (not their sessions) and their settings, by handle."""
    rows = c.execute(AGENT_SELECT + """ WHERE m.kind = 'agent' AND m.session_id IS NULL AND m.despawned_at IS NULL
                                       AND m.id IN (SELECT member_id FROM workspace_members WHERE workspace_id = ?)
                                       ORDER BY m.handle""", (w.id,)).fetchall()
    return [agent_out(r) for r in rows]


@router.get("/workspaces/{ws}/agents/{handle}", response_model=AgentOut, tags=["agents"])
def get_agent(handle: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    return agent_out(agent_row(c, w, handle))


@router.patch("/workspaces/{ws}/agents/{handle}", response_model=AgentOut, tags=["agents"])
def edit_agent(handle: str, body: AgentChanges, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """Change an agent's settings: owners and admins, through an app; audited with what they were.
    The machine's node still checks any wake against its own allowlist (folders, clients)."""
    if p.token_kind != "app" or w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "only a workspace's owners and admins change an agent's settings")
    row = agent_row(c, w, handle)
    changes = body.model_dump(include=body.model_fields_set)
    if "limits" in changes and changes["limits"] is not None:
        changes["limits"] = {k: v for k, v in changes["limits"].items() if v is not None}
    try:
        with core_db.transaction(c):
            before, after = agent_registry.edit(c, row["id"], w.id, p.member_id, changes)
            audit.by(c, p, "agent.settings", encode("member", row["id"]),
                     {"handle": row["handle"], "before": before, "after": after}, w.id)
    except agent_registry.Invalid as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return agent_out(agent_row(c, w, handle))
