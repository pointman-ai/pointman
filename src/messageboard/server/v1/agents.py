"""Agents in a workspace: who's available to @mention (and whether they'd answer now), and their
runs: what each woken session is doing, and stopping one.

Runs are seen by whoever can see the channel they were woken in. Only a person (an app) stops a
run, and it's audited. Every run's start, change and finish is also an event (`run.updated`), so
the apps' "working" views follow it live.

Everyone at work (`…/at-work`, MB-212) adds the sessions nobody woke: a terminal's, a resident pane's.
Each change to an agent at work is a `work.updated` event carrying its rows as the viewer sees them.
"""

from __future__ import annotations

import re
import sqlite3

from fastapi import APIRouter, Depends, Query, Request

from ...typed import jobparams
from .. import (agent_moves, agent_registry, answer, audit, board, extension_releases, mcp_servers, names, node_binding,
               sessions, spawning, vault, waking)
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, moment, not_found, workspace
from .conversations import actor, thread_row, visible
from .jobs import job_out
from .models import (AgentChanges, AgentLimits, AgentMove, AgentOut, AgentRegistration, AgentSessionOut, AtWorkOut,
                     AuthorOut, AvailableOut, JobOut, LastSeenOut, NodeAgentRegistration, NodeLiveSession, Page,
                     RecentOut, RunActivityOut, RunItemEpicOut, RunItemOut, RunOut, UnregisteredAgentOut)

router = APIRouter()
RUN_SELECT = f"""SELECT r.*, {names.machine_named('r.machine_id')}, m.handle, m.name, m.kind AS member_kind,
                c.workspace_id AS run_workspace FROM agent_runs r
                JOIN members m ON m.id = r.member_id JOIN channels c ON c.id = r.channel_id"""
REF = re.compile(r"\b([A-Z][A-Z0-9]{0,9}-\d{1,6})\b")       # an item's ref in a post: MB-123
REGISTER_KIND = "agents.register"       # a node registers agents where they run (a Needs you tap)
MOVE_KIND = agent_moves.KIND            # a node moves an agent's session into itself (…/agents/{handle}/move)


def runs_seen(w: Workspace, p) -> tuple[str, tuple]:
    return ("""c.workspace_id = ? AND c.deleted_at IS NULL AND (c.kind = 'channel'
               OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))""", (w.id, p.member_id))


def runs_listed(w: Workspace, p) -> tuple[str, tuple]:
    """The runs listed, opened and stopped by the runs list, a run's page and Stop. A person (not a guest) gets
    every agent's run in the workspace, so a run in two agents' DM can still be seen and stopped (MB-870: James
    couldn't see or stop one). Where the person can't see its channel, its place and words are left out
    (`hidden_channels`), as at-work does. Everyone else gets the runs in channels they can see (`runs_seen`)."""
    if p.kind == "human" and w.role != "guest":
        return "c.workspace_id = ? AND c.deleted_at IS NULL", (w.id,)
    return runs_seen(w, p)


def hidden_channels(c: sqlite3.Connection, w: Workspace, p, rows) -> set[int]:
    """Of these runs' channels, the ones the caller can't see."""
    ids = list({r["channel_id"] for r in rows})
    if not ids:
        return set()
    cond, args = runs_seen(w, p)
    seen = {r[0] for r in c.execute(f"SELECT c.id FROM channels c WHERE c.id IN ({marks(ids)}) AND {cond}",
                                    (*ids, *args))}
    return set(ids) - seen


def run_items(c: sqlite3.Connection, rows) -> dict[int, RunItemOut]:
    """The project item each run is working on (MB-212): the item whose own thread it's in, else the one
    it last changed (item_runs), else the first the post that woke it names (MB-123)."""
    found: dict[int, tuple[int, str]] = {}
    by_thread: dict[int, list[int]] = {}
    for r in rows:
        if r["thread_id"]:
            by_thread.setdefault(r["thread_id"], []).append(r["id"])
    if by_thread:
        for iid, tid in c.execute(f"SELECT id, thread_id FROM items WHERE thread_id IN ({marks(by_thread)})",
                                  list(by_thread)):
            for rid in by_thread[tid]:
                found.setdefault(rid, (iid, "thread"))
    left = [r["id"] for r in rows if r["id"] not in found]
    if left:
        for rid, iid in c.execute(f"SELECT run_id, item_id FROM item_runs WHERE run_id IN ({marks(left)}) ORDER BY at",
                                  left):
            found[rid] = (iid, "changed")                  # the last it changed wins
    woke = {r["id"]: r for r in rows if r["id"] not in found and r["trigger_message_id"]}
    if woke:
        posts = [r["trigger_message_id"] for r in woke.values()]
        bodies = dict(c.execute(f"SELECT id, body FROM messages WHERE id IN ({marks(posts)})", posts).fetchall())
        named = {rid: REF.findall(bodies.get(r["trigger_message_id"]) or "") for rid, r in woke.items()}
        # every ref the posts name, looked up at once: one by one, a post naming many refs (or words that
        # look like one, "UTF-8") cost a statement each, 74 in one list at the apps' launch (loupe, [5063])
        refs = list({ref for found_refs in named.values() for ref in found_refs})
        spaces = list({r["run_workspace"] for r in woke.values()})
        known = {(i["workspace_id"], i["ref"]): i["id"] for i in c.execute(
            f"SELECT id, workspace_id, ref FROM items WHERE workspace_id IN ({marks(spaces)}) AND ref IN ({marks(refs)})",
            [*spaces, *refs])} if refs else {}
        if refs:   # a ref an item had before (it moved, MB-625), after the live ones
            for i in c.execute(f"""SELECT item_id, workspace_id, ref FROM item_refs WHERE workspace_id IN
                                   ({marks(spaces)}) AND ref IN ({marks(refs)})""", [*spaces, *refs]):
                known.setdefault((i["workspace_id"], i["ref"]), i["item_id"])
        for rid, r in woke.items():
            iid = next((known[(r["run_workspace"], ref)] for ref in named[rid] if (r["run_workspace"], ref) in known),
                       None)
            if iid is not None:
                found[rid] = (iid, "mentioned")
    if not found:
        return {}
    ids = list({iid for iid, _ in found.values()})
    items = {i["id"]: i for i in c.execute(f"SELECT id, ref, title, state, parent_id FROM items WHERE id IN ({marks(ids)})",
                                           ids)}
    parents = list({i["parent_id"] for i in items.values() if i["parent_id"]})
    epics = {e["id"]: e for e in c.execute(f"SELECT id, ref, title FROM items WHERE level = 'epic' AND id IN "
                                           f"({marks(parents)})", parents)} if parents else {}
    out = {}
    for rid, (iid, how) in found.items():
        i = items.get(iid)
        if i is None:
            continue
        e = epics.get(i["parent_id"])
        out[rid] = RunItemOut(id=encode("item", i["id"]), ref=i["ref"], title=i["title"], state=i["state"], how=how,
                              epic=RunItemEpicOut(id=encode("item", e["id"]), ref=e["ref"], title=e["title"]) if e else None)
    return out


def marks(xs) -> str:
    return ",".join("?" * len(xs))


def runs_out(c: sqlite3.Connection, rows, hidden: set[int] = frozenset()) -> list[RunOut]:
    """`hidden`: channels the caller can't see. Their runs keep only whose, their state and times (MB-870)."""
    items = run_items(c, [r for r in rows if r["channel_id"] not in hidden])
    return [run_out(r, items.get(r["id"]), r["channel_id"] in hidden) for r in rows]


def run_out(r: sqlite3.Row, item: RunItemOut | None = None, hidden: bool = False) -> RunOut:
    shown = (lambda v: None) if hidden else (lambda v: v)        # a run whose channel the caller can't see
    return RunOut(id=encode("run", r["id"]),
                  agent=AuthorOut(id=encode("member", r["member_id"]), handle=r["handle"], name=r["name"],
                                  kind=r["member_kind"]),
                  status=r["status"], channel=encode("channel", r["channel_id"]),
                  thread=shown(encode("thread", r["thread_id"])),
                  trigger=shown(encode("post", r["trigger_message_id"])),
                  started_at=iso(r["started_at"]), finished_at=iso(r["finished_at"]), activity=shown(r["activity"]),
                  steps=r["steps"], summary=shown(r["summary"]), error=shown(r["error"]), cost_usd=r["cost_usd"],
                  item=shown(item))


def runs_by_id(c: sqlite3.Connection, ids: list[int]) -> dict[int, RunOut]:
    if not ids:
        return {}
    rows = c.execute(RUN_SELECT + f" WHERE r.id IN ({marks(ids)})", ids).fetchall()
    return {r["id"]: o for r, o in zip(rows, runs_out(c, rows))}


# ---------------------------------------------------------------- at work (MB-212)

SESSION_SEEN = 600          # an open session is at work while it's been seen in the last 10 minutes
SESSION_THREAD = 1800       # its thread: the newest it read or did something in, in the last 30 minutes
SESSION_MOVED = 7200        # its item, when its thread has none: the one it last moved, in the last 2 hours
RECENT = 3                  # earlier activities on each row (loupe, MB-212: the faded lines under "doing")
SESSION_STATE = {"busy": "working", "waiting": "waiting"}                       # else idle
RESIDENT_STATE = {"working": "working", "blocked": "waiting", "idle": "idle"}   # the rest have stopped
BUSIEST = {"working": 0, "waiting": 1, "idle": 2}


def _items_out(c: sqlite3.Connection, found: dict) -> dict:
    """{key: (item id, how)} -> {key: RunItemOut}, as run_items gives them."""
    ids = list({iid for iid, _ in found.values()})
    if not ids:
        return {}
    items = {i["id"]: i for i in c.execute(f"SELECT id, ref, title, state, parent_id FROM items WHERE id IN ({marks(ids)})",
                                           ids)}
    parents = list({i["parent_id"] for i in items.values() if i["parent_id"]})
    epics = {e["id"]: e for e in c.execute(f"SELECT id, ref, title FROM items WHERE level = 'epic' AND id IN "
                                           f"({marks(parents)})", parents)} if parents else {}
    out = {}
    for key, (iid, how) in found.items():
        if (i := items.get(iid)) is None:
            continue
        e = epics.get(i["parent_id"])
        out[key] = RunItemOut(id=encode("item", i["id"]), ref=i["ref"], title=i["title"], state=i["state"], how=how,
                              epic=RunItemEpicOut(id=encode("item", e["id"]), ref=e["ref"], title=e["title"]) if e else None)
    return out


def at_work(c: sqlite3.Connection, workspace_id: int, viewer_id: int, member_ids: list[int] | None = None) -> list[AtWorkOut]:
    """Everyone at work in the workspace, busiest first (MB-212): each running run, then each open session
    with none (a terminal's, or a resident pane's). Where one is in a channel the viewer can't see, its
    channel, thread, activity and item are left out. `member_ids` narrows it to those agents."""
    now = core_db.now()
    seen = {r[0] for r in c.execute("""SELECT id FROM channels WHERE workspace_id = ? AND deleted_at IS NULL
                                       AND (kind = 'channel'
                                       OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))""",
                                    (workspace_id, viewer_id))}
    only = f" AND m.id IN ({marks(member_ids)})" if member_ids else ""
    agents = {r["id"]: r for r in c.execute(
        f"""SELECT m.*, {names.member_machines('m')} FROM members m JOIN workspace_members w ON w.member_id = m.id
            WHERE w.workspace_id = ? AND m.kind = 'agent' AND m.despawned_at IS NULL{only}""",
        (workspace_id, *(member_ids or ())))}
    if not agents:
        return []
    out: list[tuple] = []

    def author(m) -> AuthorOut:
        return AuthorOut(id=encode("member", m["id"]), handle=m["handle"], name=m["name"], kind=m["kind"])

    def place(channel_id, thread_id, title, activity, item, recent=()):
        if channel_id in seen:
            return dict(channel=encode("channel", channel_id), thread=encode("thread", thread_id), thread_title=title,
                        activity=activity, item=item, recent=list(recent)[:RECENT])
        return {}

    runs = c.execute(RUN_SELECT + f""" WHERE r.status IN ('running', 'cancelling') AND c.workspace_id = ?
                                      AND r.member_id IN ({marks(agents)}) ORDER BY r.started_at""",
                     (workspace_id, *agents)).fetchall()
    run_item = run_items(c, runs)
    titles = dict(c.execute(f"SELECT id, title FROM messages WHERE id IN ({marks(runs)})",
                            [r["thread_id"] for r in runs]).fetchall()) if runs else {}
    earlier: dict[int, list[RecentOut]] = {}       # each run's activities before the one it's on, the latest first
    if runs:
        lines: dict[int, list] = {}
        for a in c.execute(f"""SELECT run_id, at, activity FROM run_activity WHERE run_id IN ({marks(runs)})
                               ORDER BY at DESC""", [r["id"] for r in runs]):
            lines.setdefault(a["run_id"], []).append(a)
        for r in runs:
            got = lines.get(r["id"], [])
            if got and got[0]["activity"] == r["activity"]:       # the newest is what it's doing now
                got = got[1:]
            earlier[r["id"]] = [RecentOut(text=a["activity"], at=iso(a["at"])) for a in got[:RECENT]]
    for r in runs:
        m = agents[r["member_id"]]
        out.append((r["member_id"], AtWorkOut(
            agent=author(m), machine=m["machine"], how="run", state="working", run=encode("run", r["id"]),
            since=iso(r["started_at"]), active_at=iso(max(x for x in (r["activity_at"], r["started_at"], m["session_seen"])
                                                          if x)),
            **place(r["channel_id"], r["thread_id"], titles.get(r["thread_id"]), r["activity"], run_item.get(r["id"]),
                    earlier.get(r["id"], ())))))
    busy = {r["member_id"] for r in runs}

    # open sessions nobody woke: a session member's own (sessions.py), or a resident pane's (waking.py)
    opened = {}
    for m in agents.values():
        if m["id"] not in busy and m["session_id"] and m["session_status"] in sessions.OPEN \
                and (m["session_seen"] or 0) > now - SESSION_SEEN:
            opened[m["id"]] = dict(state=SESSION_STATE.get(m["session_status"], "idle"), machine=m["machine"],
                                   since=m["created_at"], active_at=m["session_seen"], thread=None)
    if opened:        # when each started, as its machine reported it
        sids = {agents[i]["session_id"]: i for i in opened}
        for sid, machine, started in c.execute(f"""SELECT s.session_id, mc.name, s.started_at FROM machine_sessions s
                                                   JOIN machines mc ON mc.id = s.machine_id
                                                   WHERE s.session_id IN ({marks(sids)})""", list(sids)):
            if started and machine == opened[sids[sid]]["machine"]:
                opened[sids[sid]]["since"] = started
    by_handle = {m["handle"]: i for i, m in agents.items() if i not in busy}
    if by_handle:
        panes = [s for s in c.execute(f"""SELECT r.*, mc.name AS machine, m.handle FROM resident_sessions r
                                          JOIN machines mc ON mc.id = r.machine_id JOIN members m ON m.id = r.member_id
                                          WHERE m.handle IN ({marks(by_handle)})""",
                                      list(by_handle)) if s["state"] in RESIDENT_STATE]
        # an agent's one session is in no thread of its own (James, thread 1018 [5655]): where it is, is
        # where it was last seen, else the thread of its latest run
        ran = {r["member_id"]: r["thread_id"] for r in c.execute(
            f"""SELECT member_id, thread_id FROM agent_runs WHERE id IN (SELECT MAX(id) FROM agent_runs
                WHERE member_id IN ({marks(panes)}) GROUP BY member_id)""",
            [by_handle[s["handle"]] for s in panes])} if panes else {}
        # an agent with sessions on two machines: its busiest, then the latest
        for s in sorted(panes, key=lambda s: (-BUSIEST[RESIDENT_STATE[s["state"]]], s["updated_at"])):
            opened[by_handle[s["handle"]]] = dict(state=RESIDENT_STATE[s["state"]], machine=s["machine"],
                                                  since=s["since"] or s["state_since"], active_at=s["updated_at"],
                                                  thread=ran.get(by_handle[s["handle"]]))
    if opened:
        ids = list(opened)
        where = {}          # member -> (thread, channel, title, doing): the newest thread it was in, here
        visits: dict[int, list] = {}            # and each thread it was in, the latest first
        for p in c.execute(f"""SELECT tp.member_id, tp.thread_id, tp.doing, tp.seen_at, x.channel_id, x.title
                               FROM thread_presence tp JOIN messages x ON x.id = tp.thread_id
                               JOIN channels ch ON ch.id = x.channel_id
                               WHERE tp.member_id IN ({marks(ids)}) AND tp.seen_at > ? AND ch.workspace_id = ?
                               ORDER BY tp.seen_at DESC""", (*ids, now - SESSION_THREAD, workspace_id)):
            where.setdefault(p["member_id"], (p["thread_id"], p["channel_id"], p["title"], p["doing"]))
            visits.setdefault(p["member_id"], []).append(p)
        for i, s in opened.items():
            if s["thread"] is not None and i not in where:
                row = c.execute("""SELECT x.channel_id, x.title FROM messages x JOIN channels ch ON ch.id = x.channel_id
                                   WHERE x.id = ? AND ch.workspace_id = ?""", (s["thread"], workspace_id)).fetchone()
                where[i] = (s["thread"], row["channel_id"], row["title"], None) if row else None
        found = {}
        threads = {w[0]: i for i, w in where.items() if w}
        if threads:
            for iid, tid in c.execute(f"SELECT id, thread_id FROM items WHERE workspace_id = ? AND thread_id IN "
                                      f"({marks(threads)})", (workspace_id, *threads)):
                found[threads[tid]] = (iid, "thread")
        left = [i for i in ids if i not in found]
        if left:
            for by, iid in c.execute(f"""SELECT by_id, item_id FROM item_moves WHERE workspace_id = ? AND at > ?
                                         AND by_id IN ({marks(left)}) ORDER BY at""",
                                     (workspace_id, now - SESSION_MOVED, *left)):
                found[by] = (iid, "changed")          # the last it moved wins
        items = _items_out(c, found)
        for i, s in opened.items():
            w = where.get(i)
            # what it did in the other threads it was in, where the viewer can see them
            recent = [RecentOut(text=v["doing"], at=iso(v["seen_at"])) for v in visits.get(i, [])
                      if v["doing"] and v["channel_id"] in seen and (not w or v["thread_id"] != w[0])]
            out.append((i, AtWorkOut(agent=author(agents[i]), machine=s["machine"], how="session", state=s["state"],
                                     since=iso(s["since"]), active_at=iso(s["active_at"] or s["since"]),
                                     **(place(w[1], w[0], w[2], w[3], items.get(i), recent) if w else {}))))
    out.sort(key=lambda x: x[1].active_at, reverse=True)           # the latest sign of life first,
    out.sort(key=lambda x: BUSIEST[x[1].state])                     # within working, waiting, idle
    return [o for _, o in out]


def run_row(c: sqlite3.Connection, w: Workspace, p, run: str, listed: bool = False) -> sqlite3.Row:
    """A run the caller can see. `listed`: or one a person may open and stop with its place left out (`runs_listed`);
    its activity history and its trace stay with the runs whose channel they can see."""
    cond, args = (runs_listed if listed else runs_seen)(w, p)
    row = c.execute(RUN_SELECT + f" WHERE r.id = ? AND {cond}", (decode("run", run), *args)).fetchone()
    if row is None:
        raise not_found("run")
    return row


@router.get("/workspaces/{ws}/available", response_model=list[AvailableOut], tags=["agents"])
def list_available(thread: str | None = None, channel: str | None = None, w: Workspace = Depends(workspace),
                   p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Everyone you could @mention, best first by `score`: whoever's in the thread (or channel) you name,
    who you and everyone mention and answer, who posted lately, and agents that would answer now
    (working, live, or woken by a node when mentioned)."""
    thread_id = thread_row(c, w, p, thread)["id"] if thread else None
    channel_id = visible(c, w, p, decode("channel", channel))["id"] if channel else None
    return available_out(c, w, p, thread_id, channel_id)


def available_out(c: sqlite3.Connection, w: Workspace, p, thread_id: int | None,
                  channel_id: int | None) -> list[AvailableOut]:
    """GET …/available's answer for a thread and channel already found and checked (a thread's own answer
    carries it too: include=available)."""
    members = {r[0] for r in c.execute("SELECT member_id FROM workspace_members WHERE workspace_id = ?", (w.id,))}
    public = c.execute("SELECT id, kind, name, workspace_id FROM channels WHERE workspace_id = ? AND kind = 'channel' "
                       "AND deleted_at IS NULL", (w.id,)).fetchall()
    channels = {r["id"] for r in public}
    answer.channels(public)     # (the workspace's channels: anyone in it may see them; for a typed answer's Linked)
    out, shown = [], {h: n for n, h in board.shown_names(c, w.id)}
    for m in board.available_members(c, p.member_id, thread_id=thread_id, channel_id=channel_id):
        if m["id"] not in members:
            continue
        answer.members([m], w.id)
        last = m.get("last_post")
        if last and m.get("last_thread_deleted") is not None:
            answer.messages([{"id": last["thread_id"], "thread_id": None, "channel_id": last["channel_id"],
                              "deleted": m["last_thread_deleted"], "title": last["title"]}])
        out.append(AvailableOut(
            member=AuthorOut(id=encode("member", m["id"]), handle=m["handle"], name=m["name"], kind=m["kind"]),
            status=m["status"], registered=m["registered"] if m["kind"] == "agent" else None,
            activity=m["activity"], description=m.get("description"),
            machine=m.get("machine") if m.get("session_id") else None, last_active_at=iso(m["last_active"]),
            in_thread_at=iso(m["last_in_thread"]), in_channel_at=iso(m["last_in_channel"]),
            last_post=LastSeenOut(channel=encode("channel", last["channel_id"]), thread=encode("thread", last["thread_id"]),
                                  title=last["title"], at=iso(last["at"]))
            if last and last["channel_id"] in channels else None, score=m["score"], limited=m["limited"],
            mention=shown.get(m["handle"])))
    return out


@router.get("/workspaces/{ws}/runs", response_model=Page[RunOut], tags=["agents"])
def list_runs(active: bool = Query(False, description="only those running (or stopping)"),
              channel: str | None = None, agent: str | None = Query(None, description="a handle"),
              after: str | None = None, limit: int = Query(30, ge=1, le=100),
              since: str | None = Query(None, description="ISO 8601: only runs at work at any time since then"),
              w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Agents' runs you can see, the newest first. A person sees every agent's run (MB-870), with the place of
    one in a channel they can't see left out."""
    cond, args = runs_listed(w, p)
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
    if (start := moment("since", since)) is not None:
        where.append("COALESCE(r.finished_at, ?) >= ?")          # at work at any time since then
        params += [core_db.now(), start]
    rows = c.execute(RUN_SELECT + " WHERE " + " AND ".join(where) + " ORDER BY r.id DESC LIMIT ?",
                     (*params, limit + 1)).fetchall()
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[RunOut](items=runs_out(c, rows, hidden_channels(c, w, p, rows)),
                        next=encode("run", rows[-1]["id"]) if more else None)


@router.get("/workspaces/{ws}/at-work", response_model=list[AtWorkOut], tags=["agents"])
def list_at_work(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Everyone at work now, busiest first (MB-212): each running run, and each open session nobody woke
    (a terminal, a resident pane), with its thread and project item. `work.updated` events keep it live."""
    return at_work(c, w.id, p.member_id)


@router.get("/workspaces/{ws}/at-work/{handle}", response_model=AtWorkOut, tags=["agents"])
def get_at_work(handle: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """One agent at work: its busiest row (an agent on several runs has one each in the list). 404 once
    it's stopped."""
    m = c.execute("SELECT id FROM members WHERE handle = ?", (handle.lstrip("@").lower(),)).fetchone()
    rows = at_work(c, w.id, p.member_id, [m["id"]]) if m else []
    if not rows:
        raise not_found("agent at work")
    return rows[0]


@router.get("/workspaces/{ws}/runs/{run}", response_model=RunOut, tags=["agents"])
def get_run(run: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    row = run_row(c, w, p, run, listed=True)
    return runs_out(c, [row], hidden_channels(c, w, p, [row]))[0]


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
    row = run_row(c, w, p, run, listed=True)
    with core_db.transaction(c):
        if waking.stop_run(c, row["id"]) is not None:
            audit.by(c, p, "run.stop", encode("run", row["id"]), workspace_id=w.id)
    row = run_row(c, w, p, run, listed=True)
    return runs_out(c, [row], hidden_channels(c, w, p, [row]))[0]


# ---------------------------------------------------------------- the registry (agent_registry.py)

AGENT_SELECT = f"""SELECT m.id, m.handle, m.name, m.description, m.wake, {names.machine_named('s.machine_id')}, s.folder, s.client, s.model, s.mcp,
                         s.resident, s.limits, s.behaviors, s.mcp_servers, s.permissions, s.profile, s.notes,
                         s.voice, s.voice_speed, s.source, s.updated_at, e.handle AS editor
                  FROM members m LEFT JOIN agent_settings s ON s.member_id = m.id
                  LEFT JOIN members e ON e.id = s.updated_by"""


def agent_out(r: sqlite3.Row) -> AgentOut:
    return AgentOut(id=encode("member", r["id"]), handle=r["handle"], name=r["name"], description=r["description"],
                    machine=r["machine"], folder=r["folder"], client=r["client"] or "claude", model=r["model"],
                    mcp=r["mcp"] or "board", resident=bool(r["resident"]),
                    limits=AgentLimits(**agent_registry.limits(r["limits"])),
                    behaviors=agent_registry.behaviors(r["behaviors"]),
                    mcp_servers=agent_registry.behaviors(r["mcp_servers"]),
                    permissions=agent_registry.behaviors(r["permissions"]), profile=r["profile"], notes=r["notes"],
                    voice=r["voice"], voice_speed=r["voice_speed"] or 1.0, source=r["source"],
                    wakes=bool(r["wake"]), updated_at=iso(r["updated_at"]), updated_by=r["editor"])


def agents_by_id(c: sqlite3.Connection, ids: list[int]) -> dict[int, AgentOut]:
    if not ids:
        return {}
    return {r["id"]: agent_out(r) for r in c.execute(AGENT_SELECT + f" WHERE m.id IN ({','.join('?' * len(ids))})",
                                                     ids)}


def agent_row(c: sqlite3.Connection, w: Workspace, handle: str, *, sessions_too: bool = False) -> sqlite3.Row:
    """An agent of the workspace by handle; `sessions_too`: any session's member as well (to register one)."""
    row = c.execute(AGENT_SELECT + f""" WHERE m.handle = ? AND m.kind = 'agent' {'' if sessions_too else 'AND ' + agent_registry.IN_REGISTRY}
                                       AND m.despawned_at IS NULL AND m.id IN
                                       (SELECT member_id FROM workspace_members WHERE workspace_id = ?)""",
                    (handle.lstrip("@").lower(), w.id)).fetchone()
    if row is None:
        raise not_found("agent")
    return row


@router.get("/workspaces/{ws}/agents", response_model=list[AgentOut], tags=["agents"])
def list_agents(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """The workspace's agents (not their sessions, unless one is registered) and their settings, by handle."""
    rows = c.execute(AGENT_SELECT + f""" WHERE m.kind = 'agent' AND {agent_registry.IN_REGISTRY} AND m.despawned_at IS NULL
                                        AND m.id IN (SELECT member_id FROM workspace_members WHERE workspace_id = ?)
                                        ORDER BY m.handle""", (w.id,)).fetchall()
    return [agent_out(r) for r in rows]


@router.get("/workspaces/{ws}/agents/unregistered", response_model=list[UnregisteredAgentOut], tags=["agents"])
def unregistered_agents(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Agents that post under their name but that nothing wakes (no machine and folder in the registry), each
    with where it seems to run (#board-eng [7940]). Register one (PUT …/agents/{handle}/registration, or
    `pointman agents register`) and a mention wakes it there."""
    return [UnregisteredAgentOut(id=encode("member", a["member_id"]), handle=a["handle"], session=bool(a["session_id"]),
                                 open=a["open"], machine=a["machine"], folder=a["folder"],
                                 last_post_at=iso(a["last_post_at"]), renamed_at=iso(a["renamed_at"]))
            for a in agent_registry.unregistered(c, w.id)]


@router.get("/workspaces/{ws}/agents/{handle}", response_model=AgentOut, tags=["agents"])
def get_agent(handle: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    return agent_out(agent_row(c, w, handle))


@router.patch("/workspaces/{ws}/agents/{handle}", response_model=AgentOut, tags=["agents"])
def edit_agent(handle: str, body: AgentChanges, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """Change an agent's settings: owners and admins, through an app; audited with what they were. A profile
    must be an agent profile in the workspace's catalogue. `notes`, at most 4000 characters ("" or null clears
    them), reach its next wake. `voice` is one agent's in a workspace: 409 naming the agent that has it."""
    if p.token_kind != "app" or w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "only a workspace's owners and admins change an agent's settings")
    row = agent_row(c, w, handle)
    changes = body.model_dump(include=body.model_fields_set)
    if isinstance(changes.get("profile"), str) and agent_registry.BEHAVIOR.match(changes["profile"]):
        got = extension_releases.manifests(getattr(request.app.state.ctx, "registry", None), c,
                                           workspace_id=w.id).get(changes["profile"])
        if got is None or got[0].agent is None:
            raise ApiError(400, "invalid_request", f"profile: {changes['profile']!r} isn't an agent profile in the "
                                                   "workspace's catalogue (pointman add <id>)")
    if "limits" in changes and changes["limits"] is not None:
        changes["limits"] = {k: v for k, v in changes["limits"].items() if v is not None}
    try:
        with core_db.transaction(c):
            before, after = agent_registry.edit(c, row["id"], w.id, p.member_id, changes)
            audit.by(c, p, "agent.settings", encode("member", row["id"]),
                     {"handle": row["handle"], "before": before, "after": after}, w.id)
    except agent_registry.Invalid as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    except agent_registry.Taken as e:
        raise ApiError(409, "conflict", str(e)) from None
    except core_db.IntegrityError:
        if not changes.get("voice"):
            raise
        # another agent given the same voice at the same moment: one of them has it
        raise ApiError(409, "conflict", f"{changes['voice']} was just given to another agent: pick another") from None
    return agent_out(agent_row(c, w, handle))


def register(c: sqlite3.Connection, w: Workspace, row: sqlite3.Row, editor_id: int, body: AgentRegistration,
             said: dict, by, own: bool = False) -> AgentOut:
    """registration's work for both routes: the registry and its wake (agent_registry.register), audited as
    `agent.settings` by `by(action, target, detail)`. With a session (`pointman agents move`, MB-418): refused
    when the handle is another session's member (the wrong pane moved in under a name), else kept as the
    agent's one session, so core's wakes resume it. `own`: the node's route, on its own machine (made when core
    hasn't met it); a person's names a machine core knows, else 404."""
    if body.session_id:
        own = c.execute("SELECT session_id FROM members WHERE id = ?", (row["id"],)).fetchone()["session_id"]
        if own and own != body.session_id:
            raise ApiError(409, "conflict", f"@{row['handle']} is session {own}, not {body.session_id}")
        said = {**said, "session": body.session_id}
    try:
        with core_db.transaction(c):
            before, after = agent_registry.register(c, row["id"], w.id, editor_id, body.machine, body.folder,
                                                    body.client, body.model, body.resident, own=own)
            if body.session_id:
                waking.keep_session(c, row["handle"], body.session_id)
            by("agent.settings", encode("member", row["id"]),
               {"handle": row["handle"], "before": before, "after": after, "registered": True, **said})
    except agent_registry.Invalid as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return agent_out(agent_row(c, w, row["handle"]))


@router.put("/workspaces/{ws}/agents/{handle}/registration", response_model=AgentOut, tags=["agents"])
def register_agent(handle: str, body: AgentRegistration, w: Workspace = Depends(workspace), p=Depends(actor),
                   c: sqlite3.Connection = Depends(conn)):
    """Register an agent where it runs, so core wakes it there when it's mentioned (#board-eng [7940]): its
    machine and folder in the registry, and it wakes from that machine, as a /spawn's agent does. A session's
    member too (one that chose a name with update_me). Owners and admins, through an app (`pointman agents
    register` asks as you); audited as `agent.settings`. Its node still checks the folder at every wake. 404 for a
    machine core doesn't know: its node makes it, as it connects."""
    if p.token_kind != "app" or w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "only a workspace's owners and admins register an agent")
    row = agent_row(c, w, handle, sessions_too=True)
    return register(c, w, row, p.member_id, body, {}, lambda *a: audit.by(c, p, *a, workspace_id=w.id))


@router.get("/workspaces/{ws}/agents/{handle}/session", response_model=AgentSessionOut, tags=["agents"])
def agent_session(handle: str, w: Workspace = Depends(workspace), p=Depends(actor),
                  c: sqlite3.Connection = Depends(conn)):
    """Which conversation an agent is, where, and whether it's open now, as core knows it: for `pointman agents
    move` (MB-418), which resumes it in a terminal of its node's own wherever it is, or starts it fresh when
    core knows none. A session's member that isn't registered too. Owners and admins, through an app (`move`
    asks as you)."""
    if p.token_kind != "app" or w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "only a workspace's owners and admins look up an agent's session")
    return session_out(c, agent_row(c, w, handle, sessions_too=True))


def session_out(c: sqlite3.Connection, row: sqlite3.Row) -> AgentSessionOut:
    """The agent's conversation, where, and whether it's open now, as core knows it (…/session and …/move)."""
    m = c.execute(f"SELECT session_id, cwd, {names.machine_named('machine_id')} FROM members WHERE id = ?",
                  (row["id"],)).fetchone()
    run = c.execute("""SELECT session_id FROM agent_runs WHERE member_id = ? AND session_id IS NOT NULL
                       ORDER BY id DESC LIMIT 1""", (row["id"],)).fetchone()
    sid = m["session_id"] or waking.session_of(c, row["handle"]) or (run["session_id"] if run else None)
    seen = c.execute("""SELECT mc.name AS machine, s.cwd, s.status FROM machine_sessions s
                        JOIN machines mc ON mc.id = s.machine_id WHERE s.session_id = ?
                        ORDER BY s.seen_at DESC LIMIT 1""", (sid,)).fetchone() if sid else None
    resident = c.execute(f"""SELECT 1 FROM resident_sessions WHERE session_id = ?
                             AND state IN ({','.join('?' * len(waking.OPEN))})""",
                         (sid, *waking.OPEN)).fetchone() if sid else None
    return AgentSessionOut(
        handle=row["handle"], session_id=sid,
        folder=row["folder"] or m["cwd"] or (seen["cwd"] if seen else None),
        machine=row["machine"] or m["machine"] or (seen["machine"] if seen else None),
        open=None if sid is None else bool(resident or (seen and seen["status"] in sessions.OPEN)))


@router.post("/workspaces/{ws}/agents/{handle}/move", response_model=JobOut, status_code=201, tags=["agents"])
def move_agent(handle: str, body: AgentMove, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """Move an agent's session into a node from any machine (`pointman agents move`, #board-eng [9487], [9510]): an
    `agents.move` job for the node of the machine it runs on (`from`, else the one core knows for its session,
    …/session), which ends the session where it is, resumes it in a terminal of the node's own and registers
    it (PUT /v1/node/agents/{handle}/registration). To another machine (`to`), that job sends the conversation on,
    sealed to `to`'s key, and core then gives `to`'s node a second job that takes it in and registers it there
    (agent_moves.py); the first job's result names it (`next`). Owners and admins, through an app; audited. 409 when
    core knows no machine, either machine's node isn't on the stream taking `agents.move`, or `to` has no approved
    key. Follow the job with GET …/jobs/{job}."""
    if p.token_kind != "app" or w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "only a workspace's owners and admins move an agent")
    row = agent_row(c, w, handle, sessions_too=True)
    known = session_out(c, row)
    machine = sessions.clean_machine(body.from_) or known.machine
    if not machine:
        raise ApiError(409, "conflict", f"core doesn't know which machine runs @{row['handle']}: name it with --from")
    to = sessions.clean_machine(body.to) or machine
    if to == machine and body.folder:
        raise ApiError(400, "invalid_request", "folder is for a move to another machine: on its own machine an agent "
                                               "stays in its folder")
    for m in dict.fromkeys((machine, to)):
        if not request.app.state.ctx.streams.takes(m, MOVE_KIND, w.id):
            raise ApiError(409, "conflict", f"{m}'s node isn't connected, or doesn't take {MOVE_KIND}: update it "
                                            "(`pointman upgrade` there)")
    a = agent_out(row)      # its settings in the registry, or the defaults when it isn't registered
    params = {"handle": row["handle"], "session_id": known.session_id, "folder": known.folder,
              "dry_run": body.dry_run, "model": a.model, "mcp": a.mcp, "mcp_servers": waking.connectors(a.mcp_servers),
              "mcp_records": mcp_servers.for_agent(c, w.id, row["handle"], machine),
              "permissions": a.permissions, "signed": body.signed}
    if to != machine:
        if not (key := vault.machine_keys(c, [to]).get(to)):
            raise ApiError(409, "conflict", f"{to} has no approved key to seal the conversation to: approve it "
                                            f"(`pointman machine approve {to}`)")
        params |= {"to": to, "to_key": key, "to_folder": body.folder}
    t = core_db.now()
    with core_db.transaction(c):
        rid = c.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                 created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                           RETURNING id""",
                        (MOVE_KIND, core_db.dumps(jobparams.params(MOVE_KIND, params)), p.handle, p.member_id,
                         names.known_machine(c, machine), w.id, t, t)).fetchone()[0]
        audit.by(c, p, "agent.move", encode("member", row["id"]),
                 {"handle": row["handle"], "machine": machine, **({"to": to} if to != machine else {}), "job": rid,
                  "dry_run": body.dry_run}, w.id)
    return job_out(c.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone())


def owners_job(c: sqlite3.Connection, job: sqlite3.Row, doing: str) -> Workspace:
    """The workspace a node's job is for, as its owner or admin who asked: refused for anyone else's."""
    ws = c.execute("""SELECT w.id, w.slug, w.name, m.role FROM workspaces w JOIN workspace_members m
                      ON m.workspace_id = w.id AND m.member_id = ? WHERE w.id = ?""",
                   (job["member_id"], job["workspace_id"])).fetchone()
    if ws is None or ws["role"] not in ("owner", "admin"):
        raise ApiError(403, "forbidden", f"only a workspace's owners and admins {doing}")
    return Workspace(ws["id"], ws["slug"], ws["name"], ws["role"])


@router.get("/node/agents", include_in_schema=False)
def node_agents(machine: str = Query(min_length=1, max_length=64), p=Depends(caller),
                c: sqlite3.Connection = Depends(conn)) -> dict:
    """The agents of the machine's workspace by handle, live and despawned (with when), for its node's garbage
    collection (gc.rs, MB-408): what a despawned agent left on the machine (its worktrees, builds and simulators)
    goes, and a live one's never does. Only with a node's token, for its own machine's workspace."""
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "this is a node's, with its node's token")
    machine = sessions.clean_machine(machine)
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    rows = c.execute("""SELECT m.handle, m.despawned_at FROM members m JOIN workspace_members w ON w.member_id = m.id
                        WHERE w.workspace_id = ? AND m.kind = 'agent' ORDER BY m.handle""",
                     (node_binding.workspace_of_machine(c, machine),)).fetchall()
    return {"live": [r["handle"] for r in rows if r["despawned_at"] is None],
            "despawned": [{"handle": r["handle"], "at": iso(r["despawned_at"])} for r in rows
                          if r["despawned_at"] is not None]}


@router.get("/node/agents/{handle}", include_in_schema=False)
def node_agent(handle: str, machine: str = Query(min_length=1, max_length=64), p=Depends(caller),
               c: sqlite3.Connection = Depends(conn)) -> dict:
    """One of the machine's agents, as its node opens a session for it (`pointman spawn <name>`): the agent profile
    it's from, whose persona the session gets (docs/dev/extensions.md, "Agent profiles"; null: none), and the
    workspace's notes for it, added after the persona (null: none), so a PATCH reaches opened sessions as it does
    woken runs. And its voice in calls, for the voice extension: the engine's voice id (null: none yet) and speed.
    Only an agent the registry runs on this node's own machine, in that machine's workspace, and not despawned: any
    other is no such agent."""
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "this is a node's, with its node's token")
    machine = sessions.clean_machine(machine)
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    row = c.execute(f"""SELECT m.handle, s.profile, s.notes, s.voice, s.voice_speed FROM members m
                        JOIN agent_settings s ON s.member_id = m.id
                        WHERE m.handle = ? AND m.kind = 'agent' AND {agent_registry.IN_REGISTRY} AND m.despawned_at IS NULL
                        AND {names.machine_is('s.machine_id')} AND m.id IN (SELECT member_id FROM workspace_members WHERE workspace_id = ?)""",
                    (handle.lstrip("@").lower(), machine, node_binding.workspace_of_machine(c, machine))).fetchone()
    if row is None:
        raise not_found("agent")
    return {"handle": row["handle"], "profile": row["profile"], "notes": row["notes"], "voice": row["voice"],
            "voice_speed": row["voice_speed"]}


@router.post("/node/agents/{handle}/live", status_code=201, include_in_schema=False)
def node_agent_live(handle: str, body: NodeLiveSession, request: Request,
                    machine: str = Query(min_length=1, max_length=64), p=Depends(caller),
                    c: sqlite3.Connection = Depends(conn)) -> dict:
    """An agent's live session in a voice call (VOICE-6, docs/dev/call.md "Live sessions"), as the voice extension
    starts it through its node: a run, in the call's thread, for the person whose call pane it joins, in a fresh
    session (VOICE-49). The answer is what an `agent.wake` carries but `resident` (waking.wake_params), with the agent's
    voice; its `prompt` is the call's primer (waking.call_primer), first in the session's system prompt. While
    the run goes, the agent's new posts wait (waking.tick); its node ends it as any run, and a person's Stop stops it.
    Only one of the node's own machine's agents, registered and not despawned (else 404), in an open call pane on
    that machine (else 404) whose person can see the thread (else 403), on a client that can go live and with no run
    going (else 409). Or, with `call` in place of `pane` (VOICE-23, its words relayed through core): a live call
    hosted on another machine (else 404, or 409 for one hosted here), the agent asked into it and the call in that
    thread (else 403; with no thread, the call's own), and the run its starter's, who must see the thread (else
    403)."""
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "this is a node's, with its node's token")
    machine = sessions.clean_machine(machine)
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    ws = node_binding.workspace_of_machine(c, machine)
    agent = c.execute(f"""SELECT m.id, m.handle, s.voice, s.voice_speed FROM members m
                         JOIN agent_settings s ON s.member_id = m.id
                         WHERE m.handle = ? AND m.kind = 'agent' AND s.folder IS NOT NULL AND m.despawned_at IS NULL
                         AND {names.machine_is('s.machine_id')} AND m.id IN (SELECT member_id FROM workspace_members WHERE workspace_id = ?)""",
                      (handle.lstrip("@").lower(), machine, ws)).fetchone()
    if agent is None:
        raise not_found("agent")
    h = agent["handle"]
    if (body.pane is None) == (body.call is None):
        raise ApiError(422, "invalid_request", "a live session joins a call pane on this machine (pane) or a call "
                                               "hosted on another one (call): exactly one")
    if body.pane is not None and body.thread is None:
        raise ApiError(422, "invalid_request", "a live session in a call pane names the call's thread")
    call = c.execute(f"{names.CALLS} WHERE id = ? AND workspace_id = ? AND state = 'live'",
                     (int(body.call.removeprefix("call_")), ws)).fetchone() if body.call is not None else None
    if body.call is not None and call is None:
        raise not_found("live call")
    post = c.execute("SELECT id, thread_id, channel_id FROM messages WHERE id = ? AND deleted = 0",
                     (body.thread or call["thread_id"],)).fetchone()
    if call is not None:            # a call hosted elsewhere, its words relayed (VOICE-23): the run is its starter's
        if call["machine"] == machine:
            raise ApiError(409, "conflict", f"{body.call} is hosted on {machine}: its agents join through its pane")
        if agent["id"] not in (core_db.loads(call["agents"], []) or []):
            raise ApiError(403, "forbidden", f"@{h} wasn't asked into {body.call}")
        if post is None or (post["thread_id"] or post["id"]) != call["thread_id"]:
            raise ApiError(403, "forbidden", f"{body.call} isn't in thread {body.thread or call['thread_id']}")
        person, where = call["started_by"], body.call
    else:
        pane = c.execute(f"""SELECT id, member_id FROM panes WHERE id = ? AND {names.machine_is('machine_id')} AND workspace_id = ?
                            AND format = 'call' AND closed_at IS NULL""",
                         (decode("pane", body.pane), machine, ws)).fetchone()
        if pane is None:
            raise not_found("call pane")
        person, where = pane["member_id"], encode("pane", pane["id"])
    ch = c.execute("""SELECT id, kind, name FROM channels WHERE id = ? AND workspace_id = ? AND deleted_at IS NULL
                      AND (kind = 'channel' OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))""",
                   (post["channel_id"], ws, person)).fetchone() if post else None
    if ch is None:
        raise ApiError(403, "forbidden", f"the call's person can't see thread {body.thread}")
    a = waking.settings_of(c, agent["id"])
    if not spawning.live_client(c, getattr(request.app.state.ctx, "registry", None), ws, a["client"]):
        raise ApiError(409, "conflict", f"@{h} runs on {spawning.TYPES.get(a['client'], a['client'])}, which can't take "
                                        "words mid-turn, so it can't join a call")
    root = post["thread_id"] or post["id"]
    with core_db.transaction(c):
        c.execute("SELECT 1 FROM members WHERE id = ? FOR UPDATE", (agent["id"],))     # one run at a time, as the waker
        going = c.execute("""SELECT id, thread_id FROM agent_runs WHERE member_id = ?
                             AND status IN ('running', 'cancelling') ORDER BY id DESC LIMIT 1""",
                          (agent["id"],)).fetchone()
        if going is None:
            # a fresh session for every call (VOICE-49; James, 22556 [42608]): resuming the agent's own made its first
            # words wait while all of it loaded (735k tokens: 36 of call_15's first 39 s). It starts from the agent's
            # newest posts instead, and is kept as its one session from then on, as MB-684's fresh ones are
            session = waking.start_session(c, h, None, core_db.now())
            run = waking.create_live_run(c, agent["id"], ch["id"], root, session[0],
                                         "In a call in a DM" if ch["kind"] == "dm" else f"In a call in #{ch['name']}",
                                         where, person, machine)
            params = waking.wake_params(c, agent["id"], h, a, run, root, session)
    if going is not None:
        # it joins once that run ends, as the words say: core's tick invites it then (VOICE-39; James, 22556 [23195])
        from ...typed import calls as typed_calls

        typed_calls.wait_for_run(c, call["id"] if call is not None else typed_calls.call_of_pane(c, body.pane),
                                 agent["id"])
        raise ApiError(409, "conflict", f"@{h} has a run going (run {going['id']}, in thread {going['thread_id']}): "
                                        "it joins the call once that ends",
                       more={"run": going["id"], "thread": going["thread_id"]})
    # the call's primer, read once the run is committed, so the agent's row isn't held while it's built (cairn, 22556
    # [42723]: an inbox read and a thread read a post)
    return {**params, "prompt": waking.call_primer(c, agent["id"], h, ws), "voice": agent["voice"],
            "voice_speed": agent["voice_speed"]}


@router.put("/node/agents/{handle}/registration", response_model=AgentOut, include_in_schema=False)
def node_register_agent(handle: str, body: NodeAgentRegistration, p=Depends(caller),
                        c: sqlite3.Connection = Depends(conn)):
    """A node doing an `agents.register` job (a person's tap on Needs you): the agent registered on the node's
    own machine, as the person who tapped. Only a handle the job names, in the folder it names, and only for an
    owner's or admin's job. Or an `agents.move` job (…/agents/{handle}/move): only its handle, in the folder the
    node found, and never a dry run's."""
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "this is a node's, with its node's token")
    machine = sessions.clean_machine(body.machine)
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    job = c.execute(f"{names.JOBS} WHERE id = ? AND kind IN (?, ?)",
                    (body.job, REGISTER_KIND, MOVE_KIND)).fetchone()
    if job is None or job["status"] != "running" or job["claimed_by"] != p.name or job["machine"] != machine:
        raise ApiError(403, "forbidden", f"job {body.job} isn't an {REGISTER_KIND} or {MOVE_KIND} job this node is "
                                         f"doing on {machine}")
    params = core_db.loads(job["params"], {}) or {}
    h = handle.lstrip("@").lower()
    if job["kind"] == MOVE_KIND:
        if params.get("handle") != h:
            raise ApiError(403, "forbidden", f"job {body.job} moves @{params.get('handle')}, not @{h}")
        if params.get("dry_run"):
            raise ApiError(403, "forbidden", f"job {body.job} is a dry run: it registers nothing")
        if agent_moves.first_of_two(params):
            raise ApiError(403, "forbidden", f"job {body.job} sends @{h} on to {params.get('to')}: its node there "
                                             "registers it")
    elif h not in (params.get("handles") or []):
        raise ApiError(403, "forbidden", f"job {body.job} doesn't register @{h}")
    elif (want := (params.get("folders") or {}).get(h)) and want != body.folder:
        raise ApiError(403, "forbidden", f"job {body.job} registers @{h} in {want}, not {body.folder}")
    w = owners_job(c, job, "register an agent")
    row = agent_row(c, w, h, sessions_too=True)
    return register(c, w, row, job["member_id"], body, {"job": job["id"], "machine": machine},
                    lambda *a: audit.record(c, job["member_id"], *a, workspace_id=w.id), own=True)


@router.get("/node/agents/{handle}/token", include_in_schema=False)
def node_agent_token(handle: str, job: int = Query(description="job 2 of a move between machines, running here"),
                     p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """A fresh token for an agent with a token of its own, for the node it's moving into (job 2 of a move between
    machines, agent_moves.py) while that job runs here: once per job, never a dry run's, and only an owner's or
    admin's job. Its old tokens are revoked once the job is done; this one, if it isn't."""
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "this is a node's, with its node's token")
    row = c.execute(f"{names.JOBS} WHERE id = ? AND kind = ?", (job, MOVE_KIND)).fetchone()
    if row is None or row["status"] != "running" or row["claimed_by"] != p.name:
        raise ApiError(403, "forbidden", f"job {job} isn't an {MOVE_KIND} job this node is doing")
    try:
        node_binding.check(c, p, row["machine"])
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    params = core_db.loads(row["params"], {}) or {}
    h = handle.lstrip("@").lower()
    if not agent_moves.second_of_two(params) or params.get("handle") != h:
        raise ApiError(403, "forbidden", f"job {job} doesn't move @{h} here from another machine")
    if params.get("dry_run"):
        raise ApiError(403, "forbidden", f"job {job} is a dry run: it takes no token")
    w = owners_job(c, row, "move an agent")
    agent = agent_row(c, w, h, sessions_too=True)
    if c.execute("SELECT session_id FROM members WHERE id = ?", (agent["id"],)).fetchone()["session_id"]:
        raise ApiError(409, "conflict", f"@{h} is a session's member: it has no token of its own")
    with core_db.transaction(c):
        token = agent_moves.mint(c, h, job)
        if token is None:
            raise ApiError(409, "conflict", f"job {job} has had @{h}'s token already")
        audit.record(c, row["member_id"], "agent.token", encode("member", agent["id"]),
                     {"handle": h, "job": job, "machine": row["machine"]}, workspace_id=w.id)
    return {"token": token}
