"""Posts agents are writing, relayed as they grow (MB-1206; docs/dev/stream.md "Drafts"): a node's `draft` frames, each
checked against the run, to the apps that show the place (`drafts_held`). In this process's memory only, as
call_relay.Relay is: never in the database or the event log, so a draft wakes nobody and counts as nothing.

Nothing here holds up a stream's real traffic. A node's frames are taken into `incoming`, the newest of each draft, and
checked by a task of their own, never in the node's receive loop. Each app has its own `View`, whose task sends one
frame at a time, the newest again, so a slow app gets fewer frames rather than a queue of old ones.

The swap is by id, and `end {post}` goes to an app before that post's event, always: create_post notes which call made
a post inside the post's own transaction (`Made`), so whoever can read the event can read the note, and the loop that
sends an app its events asks `before_post` first. That holds while one process both makes agents' posts and sends the
events, as Python's core does (a post with a request_id, which every node gives one, is always made here)."""

from __future__ import annotations

import asyncio
import contextvars
import logging
import threading
import time
from collections import OrderedDict
from dataclasses import dataclass, field
from types import SimpleNamespace

from ..typed import stream as wire
from . import board, db, names

log = logging.getLogger(__name__)

HELD = 50                   # channels, and threads, an app's drafts_held names at most (stream.proto)
MAX_TEXT = 32 << 10         # a draft's words, in bytes: its node stops at as much
MAX_OPEN = 32               # drafts a node may have open at once
SILENT = 30.0               # a draft with no frame for this long is gone (its node says it again every 10 s)
SWEEP = 5.0
KEPT = 2000                 # the calls remembered as over, and the posts by their calls

Key = tuple[int, str]       # a run's number and its create_post call's id

# the create_post being answered: (its call's id, the member it posts as), for `Made.note` in its transaction
making: contextvars.ContextVar[tuple[str, int] | None] = contextvars.ContextVar("making", default=None)


class Made:
    """Which call made which post. Written by the worker thread that posts, before its transaction commits, and read on
    the event loop."""

    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.posts: OrderedDict[int, tuple[str, int]] = OrderedDict()
        self.calls: OrderedDict[tuple[str, int], int] = OrderedDict()

    def note(self, post_id: int) -> None:
        if (call := making.get()) is None:
            return
        with self.lock:
            self.posts[post_id], self.calls[call] = call, post_id
            for d in (self.posts, self.calls):
                while len(d) > KEPT:
                    d.popitem(last=False)

    def undo(self, call: tuple[str, int]) -> None:
        """The call failed after all: its transaction was rolled back, so it made nothing."""
        with self.lock:
            if (post_id := self.calls.pop(call, None)) is not None:
                self.posts.pop(post_id, None)

    def by_post(self, post_id: int) -> tuple[str, int] | None:
        with self.lock:
            return self.posts.get(post_id)

    def by_call(self, call: tuple[str, int]) -> int | None:
        with self.lock:
            return self.calls.get(call)


@dataclass
class Draft:
    conn_id: str                # the node's stream it comes from
    channel_id: int
    root: int | None            # its thread's first post
    author_id: int
    frame: wire.Frame           # as it goes to apps
    seen: float


@dataclass
class View:
    """What one app shows, and what it's owed."""
    channels: set[int] = field(default_factory=set)
    threads: set[int] = field(default_factory=set)
    shown: set[Key] = field(default_factory=set)                    # the drafts it was sent, not yet ended
    due: OrderedDict[Key, wire.Frame | None] = field(default_factory=OrderedDict)   # None: its words; a frame: its end
    task: asyncio.Task | None = None

    def holds(self, d: Draft) -> bool:
        return d.root in self.threads if d.root is not None else d.channel_id in self.channels


def _number(ident: str, prefix: str) -> int | None:
    n = ident.removeprefix(prefix + "_")
    return int(n) if n != ident and n.isascii() and n.isdigit() and len(n) < 19 else None


def end_frame(key: Key, post_id: int | None = None) -> wire.Frame:
    f = wire.Frame()
    f.draft.run.id, f.draft.call = f"run_{key[0]}", key[1]
    f.draft.end.SetInParent()
    if post_id is not None:
        f.draft.end.post.id = f"post_{post_id}"
    return f


class Relay:
    def __init__(self, streams, db_path) -> None:
        self.streams = streams
        self.db_path = db_path
        self.made = Made()
        self.open: dict[Key, Draft] = {}
        self.over: OrderedDict[Key, None] = OrderedDict()       # ended: a late frame doesn't open one again
        self.incoming: OrderedDict[Key, tuple[object, wire.Frame]] = OrderedDict()
        self.worker: asyncio.Task | None = None
        self.sweeping = False

    # ---------------------------------------------------------------- from nodes

    def from_node(self, node, f: wire.Frame) -> None:
        """A node's frame, kept as the newest of its draft for the worker. Never waits: the node's calls come next."""
        d = f.draft
        rid, op = _number(d.run.id, "run"), d.WhichOneof("op")
        if rid is None or op is None or not node.bound or not node.machine or node.workspace_id is None or wire.check(f):
            return
        key = (rid, d.call)
        if key in self.over:
            return
        if op == "words" and sum(len(p.text.encode()) for p in d.words.parts) > MAX_TEXT:
            return
        if key not in self.incoming and sum(n is node for n, _ in self.incoming.values()) >= MAX_OPEN:
            return
        self.incoming[key] = (node, f)
        if self.worker is None or self.worker.done():
            self.worker = asyncio.create_task(self.work())

    async def work(self) -> None:
        while self.incoming:
            key, (node, f) = self.incoming.popitem(last=False)
            try:
                await self.take(key, node, f)
            except Exception:  # noqa: BLE001 - one bad frame mustn't stop the rest
                log.exception("drafts: a frame of run_%d from %s failed", key[0], node.name)

    async def take(self, key: Key, node, f: wire.Frame) -> None:
        had = self.open.get(key)
        if f.draft.WhichOneof("op") == "end":
            if had is not None and had.conn_id == node.conn_id:
                self.finish(key, self.made.by_call((key[1], had.author_id)))
            return
        if had is None and sum(d.conn_id == node.conn_id for d in self.open.values()) >= MAX_OPEN:
            return
        got = await asyncio.to_thread(self.check, node.machine, node.workspace_id, key[0], f.draft)
        if key in self.over or node.conn_id not in self.streams.nodes:      # ended, or its node went, meanwhile
            return
        if got is None or (had is not None and (had.channel_id, had.root) != got[:2]):
            if had is not None and had.conn_id == node.conn_id:
                self.finish(key)
            return
        channel_id, root, author_id, handle = got
        if had is None and self.made.by_call((key[1], author_id)) is not None:
            return                          # its post was made while this was checked: there's nothing left to show
        out = wire.Frame()
        out.draft.CopyFrom(f.draft)
        out.draft.channel.id = f"ch_{channel_id}"
        out.draft.ClearField("in_thread")
        if root is not None:
            out.draft.in_thread.id = f"post_{root}"
        out.draft.author.id, out.draft.author.name = f"mem_{author_id}", handle
        d = self.open[key] = Draft(node.conn_id, channel_id, root, author_id, out, time.monotonic())
        self.sweep_later()
        for app in list(self.streams.apps.values()):
            if app.drafts.holds(d):
                self.owe(app, key, None)

    def check(self, machine: str, workspace_id: int, rid: int, d) -> tuple[int, int | None, int, str] | None:
        """(channel, thread, author's id and handle) when the run is going, on this machine and in this workspace, and
        its agent may post there; else None."""
        from ..typed import traces

        conn = db.connect(self.db_path)
        try:
            row = conn.execute("""SELECT r.member_id, r.status, m.handle, m.despawned_at FROM agent_runs r
                                  JOIN channels c ON c.id = r.channel_id JOIN members m ON m.id = r.member_id
                                  WHERE r.id = ? AND c.workspace_id = ?""", (rid, workspace_id)).fetchone()
            if row is None or row["status"] != "running" or row["despawned_at"] is not None:
                return None
            run = traces.run_in(conn, SimpleNamespace(id=workspace_id), f"run_{rid}")
            if traces.machine_of(conn, run) != machine:
                return None
            root = None
            if d.HasField("in_thread"):
                if (post := _number(d.in_thread.id, "post")) is None:
                    return None
                at = conn.execute("SELECT channel_id, COALESCE(in_thread, id) AS root FROM messages WHERE id = ? "
                                  "AND deleted = 0", (post,)).fetchone()
                if at is None:
                    return None
                channel_id, root = at["channel_id"], at["root"]
            elif d.HasField("channel") and (n := _number(d.channel.id, "ch")) is not None:
                channel_id = n
            else:
                return None
            ch = conn.execute("SELECT * FROM channels WHERE id = ? AND workspace_id = ? AND archived_at IS NULL",
                              (channel_id, workspace_id)).fetchone()
            if ch is None or not board.may_post_in(conn, ch, row["member_id"]):
                return None
            return channel_id, root, row["member_id"], row["handle"]
        finally:
            conn.close()

    # ---------------------------------------------------------------- its end

    def finish(self, key: Key, post_id: int | None = None) -> None:
        """A draft is over: each app shown it is owed its end."""
        self.open.pop(key, None)
        self.over[key] = None
        while len(self.over) > KEPT:
            self.over.popitem(last=False)
        for app in list(self.streams.apps.values()):
            if key in app.drafts.shown:
                self.owe(app, key, end_frame(key, post_id))
            else:
                app.drafts.due.pop(key, None)

    def node_gone(self, conn_id: str) -> None:
        """Its node's stream dropped. The node says its open drafts again once it's back, so these may open again."""
        for key in [k for k, d in self.open.items() if d.conn_id == conn_id]:
            self.finish(key)
            self.over.pop(key, None)

    def sweep_later(self) -> None:
        if not self.sweeping:
            self.sweeping = True
            asyncio.get_running_loop().call_later(SWEEP, self.sweep)

    def sweep(self) -> None:
        self.sweeping = False
        now = time.monotonic()
        for key in [k for k, d in self.open.items() if now - d.seen > SILENT]:
            self.finish(key)
            self.over.pop(key, None)        # a node that was only slow may go on
        if self.open:
            self.sweep_later()

    async def before_post(self, app, post_id: int) -> None:
        """Called just before an app is sent a post's event: the end of the draft it was, if this app was shown it."""
        if (call := self.made.by_post(post_id)) is None:
            return
        for key in [k for k, d in self.open.items() if (k[1], d.author_id) == call]:
            self.finish(key, post_id)       # for every app; this one's goes now, not in its turn
        for key in [k for k in app.drafts.shown if k[1] == call[0] and k not in self.open]:
            app.drafts.shown.discard(key)
            app.drafts.due.pop(key, None)
            await app.send(end_frame(key, post_id))

    # ---------------------------------------------------------------- to apps

    def held(self, app, f) -> None:
        """What an app shows now (its drafts_held): it's owed the drafts there."""
        v = app.drafts
        v.channels = {n for c in f.channels[:HELD] if (n := _number(c.id, "ch")) is not None}
        v.threads = {n for t in f.threads[:HELD] if (n := _number(t.id, "post")) is not None}
        for key, d in self.open.items():
            if v.holds(d):
                self.owe(app, key, None)
            else:
                v.shown.discard(key)        # it has let the place go, and its drafts with it

    def owe(self, app, key: Key, end: wire.Frame | None) -> None:
        v = app.drafts
        if end is None and v.due.get(key) is not None:
            return                          # its end is on its way
        v.due[key] = end
        if v.task is None or v.task.done():
            v.task = asyncio.create_task(self.pump(app))

    async def pump(self, app) -> None:
        v = app.drafts
        while v.due:
            key, end = v.due.popitem(last=False)
            if end is None:
                d = self.open.get(key)
                if d is None:
                    continue
                may = await asyncio.to_thread(self.may_read, app.member_id, d.channel_id)
                if key in v.due or key not in self.open:
                    continue                # something newer, or it ended, meanwhile
                if may and v.holds(d):
                    v.shown.add(key)        # (nothing awaited from here to the send: an end can only come after)
                    await app.send(self.open[key].frame)
                    continue
                end = end_frame(key)        # they can't read it any more: the row goes
            if key in v.shown:
                v.shown.discard(key)
                await app.send(end)

    def may_read(self, member_id: int, channel_id: int) -> bool:
        """As events are read (v1/events.read): a channel is its workspace's, a DM its members'."""
        conn = db.connect(self.db_path)
        try:
            return conn.execute("""SELECT 1 FROM channels c JOIN workspace_members w ON w.workspace_id = c.workspace_id
                                   WHERE c.id = ? AND w.member_id = ? AND (c.kind = 'channel' OR EXISTS (
                                       SELECT 1 FROM channel_members cm WHERE cm.channel_id = c.id AND cm.member_id = ?))""",
                                (channel_id, member_id, member_id)).fetchone() is not None
        finally:
            conn.close()

    def app_gone(self, app) -> None:
        app.drafts.due.clear()
        if app.drafts.task is not None:
            app.drafts.task.cancel()
