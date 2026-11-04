"""Events: what happened in a workspace, in order, for apps to follow live (docs/dev/core.md).

The database writes the log itself (db.migrate_events), so posts made through /api, /v1, MCP or the
CLI all show up. Who sees an event is decided here, when it's read: the channel's viewers (a DM's
members), and a `thread.read` only its reader. Each event carries the post as it is now, so an app
applies it without fetching.

Start without a cursor: no events, and the cursor to follow from (load what you show first). An app
too far behind (more than GAP_AFTER events, or past what the log keeps) gets `gap`: reload, then
follow from `next`. The same events go to apps on the stream (stream.py) as `event` frames.
"""

from __future__ import annotations

import asyncio
import sqlite3
from types import SimpleNamespace

from fastapi import APIRouter, Depends, Query, Request

from .. import board, decisions, replies
from .. import needs as needs_records
from .. import db as core_db
from .common import ApiError, Workspace, conn, decode, encode, iso, workspace
from .conversations import (actor, follows_out, list_channels, posts_out, present_out, side_out,
                            status_out, threads_out, waiting_items)
from .models import EventCounts, EventOut, EventPage, PaneControl, ThemesVersion, TodayUpdated
from .needs import records_out

router = APIRouter()
GAP_AFTER = 5000      # (runs' progress makes many events: an hour away mustn't mean a reload)
MAX_KINDS = 32        # in `except` and in `batch`
POSTS = {"thread.created", "post.created", "post.edited", "reaction.changed", "question.updated",
         "permission.updated"}
COUNTED = {"thread.created", "post.created", "post.deleted", "thread.read"}       # they change your badges
MEMBERS = ("member.created", "member.updated")
CHANNELS = ("channel.updated", "channel.deleted", "channel.restored")
THREADS = ("thread.archived", "thread.restored")
CALLS = ("call.started", "call.updated", "call.ended")       # a call in a thread (VOICE-16): its subject the call
# a run's node sent more of its events (MB-669): its subject the run, the events those run_event_batches names. Each
# running agent's node sends about one a second, so they don't count towards GAP_AFTER: an app that was away isn't
# made to reload for live traces it wasn't showing (one that never shows them skips run_events)
RUN_EVENTS = "run.events"
PROJECTS = ("project.updated", "project.archived", "project.restored")
TODAY_BITS = {"rings": 1, "needs_you": 2, "todos": 4, "done": 8, "pinned": 16}   # a today.updated's subject


def cursor_of(value: str | None) -> int | None:
    if value is None:
        return None
    prefix, _, n = value.partition("_")
    if prefix != "evt" or not n.isdigit():
        raise ApiError(400, "invalid_request", "after: pass the `next` (or an event's `cursor`) you were given")
    return int(n)


def newest(c: sqlite3.Connection) -> int:
    """The last event id ever given (it never goes back, even once the log is pruned)."""
    return core_db.last_event_id(c)


def read(c: sqlite3.Connection, ctx, member_id: int, workspace_ids: list[int], after: int | None,
         limit: int = 100, token_id: int | None = None, skip: frozenset[str] = frozenset(),
         traces: tuple[list[int], list[int]] | None = None) -> tuple[list[EventOut], int, bool]:
    """(events, next cursor, gap) after `after`, as `member_id` may see them through `token_id`, in one
    snapshot. A layout.updated is only for the apps whose device uses that layout (its subject: the device's
    id, or 0 for the shared one, which a token with no device reads). A run.events only for a stream holding its
    trace: `traces`, the (runs, threads) its traces_held names (MB-669), and never a long poll's. Kinds in `skip`
    are left out, and the cursor moves past them as past those the reader can't see."""
    with core_db.snapshot(c):
        last = newest(c)
        if after is None:
            return [], last, False
        oldest = c.execute("SELECT MIN(id) FROM events").fetchone()[0]
        pruned = after < last and (oldest is None or after < oldest - 1)
        behind = c.execute("SELECT COUNT(*) FROM (SELECT 1 FROM events WHERE id > ? AND kind <> ? LIMIT ?) AS e",
                           (after, RUN_EVENTS, GAP_AFTER + 1)).fetchone()[0]
        if after > last or pruned or behind > GAP_AFTER:
            return [], last, True
        marks = ",".join("?" * len(workspace_ids))
        runs, threads = traces or ([], [])
        held = " OR ".join(
            ([f"e.subject IN ({','.join('?' * len(runs))})"] if runs else [])
            + ([f"""e.subject IN (SELECT id FROM agent_runs WHERE thread_id IN ({','.join('?' * len(threads))}))
                   OR e.subject IN (SELECT run_id FROM run_events WHERE thread_id IN ({','.join('?' * len(threads))}))"""]
               if threads else [])) or "false"
        # an event in a channel is its viewers'; one without (an agent's settings) is the workspace's. A deleted
        # channel's are no one's but its going and coming back: core's own posts still land in it (board.post)
        rows = c.execute(f"""SELECT e.* FROM events e LEFT JOIN channels ch ON ch.id = e.channel_id
                             WHERE e.id > ? AND e.workspace_id IN ({marks})
                               AND (e.member_id IS NULL OR e.member_id = ?)
                               AND (e.channel_id IS NULL OR ch.kind = 'channel'
                                    OR ch.id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))
                               AND (e.channel_id IS NULL OR ch.deleted_at IS NULL
                                    OR e.kind IN ('channel.deleted', 'channel.restored'))
                               AND (e.kind <> 'layout.updated' OR e.subject = COALESCE(
                                    (SELECT CASE WHEN d.share_panes THEN 0 ELSE d.id END FROM devices d
                                     WHERE d.member_id = ? AND d.token_id = ? ORDER BY d.id DESC LIMIT 1), 0))
                               AND (e.kind <> ? OR {held})
                               {f"AND e.kind NOT IN ({','.join('?' * len(skip))})" if skip else ""}
                             ORDER BY e.id LIMIT ?""",
                         (after, *workspace_ids, member_id, member_id, member_id, token_id, RUN_EVENTS, *runs,
                          *threads, *threads, *sorted(skip), limit)).fetchall()
        events = render(c, ctx, member_id, rows, token_id)
        return events, rows[-1]["id"] if len(rows) == limit else last, False


def render(c: sqlite3.Connection, ctx, member_id: int, rows: list[sqlite3.Row],
           token_id: int | None = None) -> list[EventOut]:
    """In one query each for the posts and the read marks, however many events."""
    ids = list({r["subject"] for r in rows if r["kind"] in POSTS})
    posts = {}
    if ids:
        found = c.execute(f"SELECT * FROM messages WHERE id IN ({','.join('?' * len(ids))}) AND deleted = 0",
                          ids).fetchall()
        posts = {int(p.id[5:]): p for p in posts_out(c, ctx, member_id, found)}
    threads = {r["subject"] for r in rows if r["kind"] == "thread.read"}
    reads = {}
    if threads:
        reads = {r["thread_id"]: r["last_read"] for r in c.execute(
            f"SELECT thread_id, last_read FROM thread_reads WHERE member_id = ? AND thread_id IN "
            f"({','.join('?' * len(threads))})", (member_id, *threads))}
    from .agents import agents_by_id, runs_by_id
    from .jobs import jobs_by_id

    runs = runs_by_id(c, list({r["subject"] for r in rows if r["kind"] == "run.updated"}))
    agents = agents_by_id(c, list({r["subject"] for r in rows if r["kind"] == "agent.updated"}))
    jobs = jobs_by_id(c, list({r["subject"] for r in rows if r["kind"] == "job.updated"}))
    present = {t: present_out(c, ctx, t) for t in {r["subject"] for r in rows if r["kind"] == "thread.present"}}
    status = {t: status_out(c, ctx, t) for t in {r["subject"] for r in rows if r["kind"] == "thread.status"}}
    # thread.archived and thread.restored: each thread as the reader's list has it now
    archived = list({r["subject"] for r in rows if r["kind"] in THREADS})
    thread_infos = {decode("thread", t.id): t for t in threads_out(c, ctx, member_id, c.execute(
        f"SELECT * FROM messages WHERE id IN ({','.join('?' * len(archived))})", archived).fetchall())} \
        if archived else {}
    calls = list({r["subject"] for r in rows if r["kind"] in CALLS})     # each call's thread
    call_threads = {r[0]: r[1] for r in c.execute(
        f"SELECT id, thread_id FROM calls WHERE id IN ({','.join('?' * len(calls))})", calls)} if calls else {}
    traced = list({r["subject"] for r in rows if r["kind"] == RUN_EVENTS})     # each run's thread
    run_threads = {r[0]: r[1] for r in c.execute(
        f"SELECT id, thread_id FROM agent_runs WHERE id IN ({','.join('?' * len(traced))})", traced)} if traced else {}
    from .items import items_by_id, moves_by_id

    moves = moves_by_id(c, list({r["subject"] for r in rows if r["kind"] == "item.moved"}))
    from .agents import at_work

    work = {}           # (workspace, agent) -> its rows at work now, as this viewer sees them
    for ws in {r["workspace_id"] for r in rows if r["kind"] == "work.updated"}:
        who = list({r["subject"] for r in rows if r["kind"] == "work.updated" and r["workspace_id"] == ws})
        for i in who:
            work[(ws, i)] = []
        for row in at_work(c, ws, member_id, who):
            work[(ws, decode("member", row.agent.id))].append(row)
    items = items_by_id(c, list({r["subject"] for r in rows if r["kind"] in ("item.created", "item.updated",
                                                                            "project.archived", "project.restored")}
                                | {int(m.item[5:]) for m in moves.values()}))
    # side.updated and follow.updated: each root's side thread, and the reader's follow, as they are now
    side_ids = list({r["subject"] for r in rows if r["kind"] in ("side.updated", "follow.updated")})
    side_rows = {r["id"]: r for r in c.execute(f"SELECT * FROM messages WHERE id IN ({','.join('?' * len(side_ids))})",
                                               side_ids)} if side_ids else {}
    sides = replies.sides(c, member_id, list(side_rows.values()))
    controls = {}       # pane.controlled: who controls each pane now, as its row keeps it
    if pane_ids := list({r["subject"] for r in rows if r["kind"] == "pane.controlled"}):
        controls = {r["id"]: core_db.loads(r["control"], None) for r in c.execute(
            f"SELECT id, control FROM panes WHERE id IN ({','.join('?' * len(pane_ids))})", pane_ids)}
    followed = {}
    if wanted := [i for i in {r["subject"] for r in rows if r["kind"] == "follow.updated"}]:
        found = [f for i in wanted for f in replies.follows(c, member_id, root_id=i)]
        followed = {decode("post", o.root.id): o for o in follows_out(c, ctx, member_id, found)}
    pins = {}           # each pin.added's pin as it is now (yours only: member_id), by workspace and post
    for ws in {r["workspace_id"] for r in rows if r["kind"] == "pin.added"}:
        from .. import post_pins
        from .pins import post_pins_out

        found = [x for i in {r["subject"] for r in rows if r["kind"] == "pin.added" and r["workspace_id"] == ws}
                 if (x := post_pins.one(c, member_id, ws, i)) is not None]
        pins |= {(ws, x["post_id"]): o for x, o in zip(found, post_pins_out(c, ws, member_id, found))}
    roots = {}
    for r in rows:      # deleted posts' threads, which their post no longer gives; and pins' posts'
        if r["kind"] in ("post.deleted", "pin.added", "pin.removed"):
            roots[r["subject"]] = c.execute("SELECT COALESCE(thread_id, id) FROM messages WHERE id = ?",
                                            (r["subject"],)).fetchone()
    # the reader's badges after anything that changes them, once per channel and once for the inbox
    counted = {r["id"]: r["channel_id"] or channel_of(c, r["subject"]) for r in rows if r["kind"] in COUNTED}
    badges = board.channel_counts(c, member_id, [ch for ch in set(counted.values()) if ch])
    inbox = board.inbox_count(c, member_id) if counted else 0
    # Needs you's count alone: what's asked of you isn't a badge (MB-849)
    waiting = {ws: len(found[0]) for ws, found in decisions.by_workspace(c, member_id).items()} if counted else {}
    layouts = {}        # the reader's device's layout in each workspace a layout.updated is for (only its own reach it)
    spaces = list({r["workspace_id"] for r in rows if r["kind"] == "layout.updated"})
    if spaces:
        from .. import panes
        from .panes import layout_out

        device = panes.device_of(c, member_id, token_id)
        layouts = {ws: layout_out(c, panes.layout_of(c, member_id, ws, device), device) for ws in spaces}
    config = None       # the reader's own settings, for a config.updated (only theirs reach them)
    if any(r["kind"] == "config.updated" for r in rows):
        from .. import person_config
        from .config import config_out

        config = config_out(person_config.get(c, member_id, device=person_config.device_of(c, member_id, token_id)))
    from .people import members_by_id, nodes_out

    channels = {}       # (workspace, channel) -> the channel as the reader's list has it, for a channel.updated
    for ws in {r["workspace_id"] for r in rows if r["kind"] in ("channel.updated", "channel.restored")}:
        listed = list_channels(SimpleNamespace(id=ws), SimpleNamespace(member_id=member_id), c, ctx)
        channels |= {(ws, decode("channel", ch.id)): ch for ch in listed}
    members = {}        # (workspace, member) -> them as the workspace's list has them, for member.*
    for ws in {r["workspace_id"] for r in rows if r["kind"] in MEMBERS}:
        who = list({r["subject"] for r in rows if r["kind"] in MEMBERS and r["workspace_id"] == ws})
        members |= {(ws, i): m for i, m in members_by_id(c, ctx, ws, who).items()}
    waits = {ws: waiting_items(c, ctx, member_id, ws)       # the reader's, for a needs_you.changed (only theirs reach them)
             for ws in {r["workspace_id"] for r in rows if r["kind"] == "needs_you.changed"}}
    needs = {ws: found[0] for ws, found in waits.items()}
    asks = {ws: found[1] for ws, found in waits.items()}
    records = {ws: records_out(c, ws, needs_records.for_member(c, member_id, ws)) for ws in needs}
    extensions = {}     # each extension.updated's extension and how it changed (extension_changes)
    if changes := list({r["subject"] for r in rows if r["kind"] == "extension.updated"}):
        from .models import ExtensionChange

        extensions = {r["id"]: ExtensionChange(id=r["extension"], change=r["change"], by=r["handle"]) for r in c.execute(
            f"""SELECT x.id, x.extension, x.change, m.handle FROM extension_changes x
                LEFT JOIN members m ON m.id = x.by_member WHERE x.id IN ({','.join('?' * len(changes))})""",
            changes)}
    approvals_ = {}     # each approval.created / approval.updated's approval as it is now (yours only: member_id)
    if asked := list({r["subject"] for r in rows if r["kind"] in ("approval.created", "approval.updated")}):
        from .. import approvals as approvals_mod
        from .approvals import out as approval_out

        for aid in asked:
            if (a := approvals_mod.get(c, aid)) is not None:
                approvals_[aid] = approval_out(c, a)
    nodes = {}          # (workspace, node) -> it as the workspace's list has it, for a node.updated
    for ws in {r["workspace_id"] for r in rows if r["kind"] == "node.updated"}:
        nodes |= {(ws, decode("node", n.id)): n for n in nodes_out(c, ctx, ws)}
    projects = {}       # each workspace's projects, for a project.updated (MB-376), archived or restored (MB-537)
    spaces = list({r["workspace_id"] for r in rows if r["kind"] in PROJECTS})
    if spaces:
        from .. import project_sources
        from .project_files import project_out

        projects = {ws: [project_out(p) for p in project_sources.listing(c, ws)] for ws in spaces}
    out = []
    for r in rows:
        post = posts.get(r["subject"]) if r["kind"] in POSTS else None
        ch = counted.get(r["id"])
        counts = EventCounts(unread=badges[ch][0], mentions=badges[ch][1], inbox=inbox,
                             needs_you=waiting.get(r["workspace_id"], 0)) if ch in badges else None
        run = runs.get(r["subject"]) if r["kind"] == "run.updated" else None
        if r["kind"] in ("thread.read", "thread.present", "thread.status", *THREADS):
            thread = r["subject"]
        elif r["kind"] in CALLS:
            thread = call_threads.get(r["subject"])
        elif r["kind"] == RUN_EVENTS:
            thread = run_threads.get(r["subject"])
        elif r["kind"] == "run.updated":
            thread = decode("thread", run.thread) if run and run.thread else None
        elif post is not None:
            thread = int(post.thread[4:])
        elif r["kind"] in ("post.deleted", "pin.added", "pin.removed") and roots.get(r["subject"]):
            thread = roots[r["subject"]][0]
        elif r["subject"] in side_rows and r["kind"] in ("side.updated", "follow.updated"):
            thread = side_rows[r["subject"]]["thread_id"] or r["subject"]
        else:
            thread = None
        out.append(EventOut(cursor=encode("event", r["id"]), type=r["kind"], at=iso(r["at"]),
                            workspace=encode("workspace", r["workspace_id"]), channel=encode("channel", r["channel_id"]),
                            thread=encode("thread", thread), post=post,
                            post_id=None if r["kind"] in ("thread.read", "thread.present", "thread.status", *THREADS, *CALLS,
                                                          "run.updated", RUN_EVENTS, "agent.updated", "job.updated",
                                                          "work.updated", "layout.updated", "config.updated",
                                                          "themes.updated", *PROJECTS, *CHANNELS,
                                                          "node.updated", "needs_you.changed", "device.updated",
                                                          "today.updated", "extension.updated", "approval.created",
                                                          "approval.updated", "pane.controlled", *MEMBERS)
                            or r["kind"].startswith("item.")
                            else encode("post", r["subject"]),
                            run=run, agent=agents.get(r["subject"]) if r["kind"] == "agent.updated" else None,
                            job=jobs.get(r["subject"]) if r["kind"] == "job.updated" else None,
                            present=present.get(r["subject"]) if r["kind"] == "thread.present" else None,
                            status=status.get(r["subject"]) if r["kind"] == "thread.status" else None,
                            item=(items.get(r["subject"]) if r["kind"] in ("item.created", "item.updated",
                                                                           "project.archived", "project.restored") else
                                  items.get(int(moves[r["subject"]].item[5:])) if r["kind"] == "item.moved"
                                  and r["subject"] in moves else None),
                            move=moves.get(r["subject"]) if r["kind"] == "item.moved" else None,
                            work=work.get((r["workspace_id"], r["subject"])) if r["kind"] == "work.updated" else None,
                            question=post.question if post is not None and r["kind"] == "question.updated" else None,
                            permission=post.permission if post is not None and r["kind"] == "permission.updated"
                            else None,
                            read_through=encode("post", reads.get(r["subject"])) if r["kind"] == "thread.read"
                            else None, counts=counts,
                            layout=layouts.get(r["workspace_id"]) if r["kind"] == "layout.updated" else None,
                            config=config if r["kind"] == "config.updated" else None,
                            themes=ThemesVersion(version=r["subject"]) if r["kind"] == "themes.updated" else None,
                            projects=projects.get(r["workspace_id"]) if r["kind"] in PROJECTS else None,
                            channel_info=channels.get((r["workspace_id"], r["subject"]))
                            if r["kind"] in ("channel.updated", "channel.restored") else None,
                            thread_info=thread_infos.get(r["subject"]) if r["kind"] in THREADS else None,
                            member=members.get((r["workspace_id"], r["subject"])) if r["kind"] in MEMBERS else None,
                            node=nodes.get((r["workspace_id"], r["subject"])) if r["kind"] == "node.updated" else None,
                            extension=extensions.get(r["subject"]) if r["kind"] == "extension.updated" else None,
                            approval=approvals_.get(r["subject"]) if r["kind"] in ("approval.created",
                                                                                   "approval.updated") else None,
                            needs_you=needs.get(r["workspace_id"]) if r["kind"] == "needs_you.changed" else None,
                            needs_records=records.get(r["workspace_id"]) if r["kind"] == "needs_you.changed" else None,
                            asked=asks.get(r["workspace_id"]) if r["kind"] == "needs_you.changed" else None,
                            today=TodayUpdated(sections=[s for s, bit in TODAY_BITS.items() if r["subject"] & bit],
                                               version=r["id"]) if r["kind"] == "today.updated" else None,
                            root=encode("post", r["subject"]) if r["kind"] in ("side.updated", "follow.updated")
                            else None,
                            side=side_out(sides[r["subject"]]) if r["kind"] == "side.updated" and r["subject"] in sides
                            else None,
                            follow=followed.get(r["subject"]) if r["kind"] == "follow.updated" else None,
                            pane_control=PaneControl(**controls[r["subject"]])
                            if r["kind"] == "pane.controlled" and controls.get(r["subject"]) else None,
                            pin=pins.get((r["workspace_id"], r["subject"])) if r["kind"] == "pin.added" else None))
    return out


def channel_of(c: sqlite3.Connection, message_id: int) -> int | None:
    row = c.execute("SELECT channel_id FROM messages WHERE id = ?", (message_id,)).fetchone()
    return row[0] if row else None


def kinds(value: str | None, name: str) -> frozenset[str]:
    """`a.b,c.d` as a set of event kinds (at most MAX_KINDS)."""
    found = frozenset(k.strip() for k in (value or "").split(",") if k.strip())
    if len(found) > MAX_KINDS or any(len(k) > 64 for k in found):
        raise ApiError(400, "invalid_request", f"{name}: at most {MAX_KINDS} event kinds, comma-separated")
    return found


@router.get("/workspaces/{ws}/events", response_model=EventPage, tags=["events"])
async def list_events(request: Request, after: str | None = None,
                      wait: float = Query(0, ge=0, le=55, description="seconds to wait for something new"),
                      limit: int = Query(100, ge=1, le=500),
                      skip: str | None = Query(None, alias="except", description=(
                          "event kinds this app never wants, comma-separated (like work.updated): left out, and "
                          "the cursor moves past them")),
                      batch: str | None = Query(None, description=(
                          "event kinds that can wait, comma-separated (like thread.status,thread.present,"
                          "run.updated): with `wait`, they gather for up to `batch_wait` seconds and come as one "
                          "page, while any other kind (a post) answers at once with them")),
                      batch_wait: float = Query(5, ge=0, le=30, description="how long `batch` kinds gather"),
                      w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """What happened since `after`, oldest first. Without `after`: no events, just the cursor to
    follow from. With `wait`, a long poll: it answers as soon as there's something, or, when all there is
    are `batch` kinds, once they've gathered for `batch_wait` seconds (ionet, thread 7376 [7455]). Apps on
    the stream get the same events pushed (`event` frames)."""
    changes = request.app.state.ctx.changes
    skipped, batched = kinds(skip, "except"), kinds(batch, "batch")
    start = cursor_of(after)
    loop = asyncio.get_running_loop()
    deadline = loop.time() + wait
    gathered: list[EventOut] = []
    due = None              # when the batched kinds gathered so far go out
    while True:
        seen = dict(changes.spaces)
        events, last, gap = await asyncio.to_thread(read, c, request.app.state.ctx, p.member_id, [w.id], start,
                                                     limit - len(gathered), p.token_id, skipped)
        if gap:
            return EventPage(items=[], next=encode("event", last), gap=True)
        gathered += events
        now = loop.time()
        if gathered and due is None:
            due = now + batch_wait
        ready = gathered and (any(e.type not in batched for e in events) or len(gathered) >= limit or now >= due)
        if ready or start is None or now >= deadline or changes.closing:
            return EventPage(items=gathered, next=encode("event", last), gap=False)
        start = last          # invisible and skipped events move the cursor on too
        # woken by the next event in this workspace (not every change to the board), or when what's gathered is due
        await changes.until(lambda: changes.events_since(seen, [w.id]), min(deadline, due or deadline) - now)
