"""The stream (docs/dev/stream.md, PRD step 4): one WebSocket per node or app, opened once and kept open.

A node says hello with what it will do; core sends it jobs from the request log as commands; and
everything the node asks of core is a `call` to core's own HTTP API, run here in the process with the
stream's token, so the stream is a transport and no endpoint has a second implementation. An app (a
person's token) gets the same calls, takes no commands, and is sent events instead: what happens in
its person's workspaces, from its cursor, then live (v1/events.py). Off unless core runs with
MB_STREAM=1, or on its own Postgres (settings.on, MB-1010).
"""

from __future__ import annotations

import asyncio
import contextlib
import hashlib
import hmac
import json
import logging
import secrets
import time
from collections.abc import Awaitable, Callable
from dataclasses import dataclass, field
from types import SimpleNamespace

import httpx
from fastapi import APIRouter, WebSocket, WebSocketDisconnect

from .. import __version__
from ..typed import jsonout, rust
from ..typed import stream as wire
from . import (audit, board, call_relay, db, drafts, ext_scope, names, node_binding, node_settings, node_streams, numbers, otel,
               panes, person_config, pg, terminals)
from .v1 import events as v1_events
from .v1 import jobs as v1_jobs
from .v1.common import decode
from .workflow_runs import RUN_KIND     # a workflow's run step: never sent to a node twice (FLOW-37)

log = logging.getLogger("messageboard.stream")

PROTOCOL = 2                       # stream.proto's frames in protobuf's standard JSON (TYPES-12); 1 was `{"t": …}`
ACCEPTS = {PROTOCOL}               # the switch is one release for every program: 1 isn't taken (TYPES-12)
# a hello in protocol 1's `{"t": …}` (a build from before the switch) is told once, in the shape it reads
OUTDATED_NODE = "this core speaks stream protocol 2, the typed frames: update this node (pointman upgrade)"
OUTDATED_APP = "Pointman needs an update to talk to this server."
PING_SECONDS = 20                  # what a node should ping at, and core's own (uvicorn's: keepalive below)
HELLO_SECONDS = 10                 # a node that doesn't say hello by then is closed
MAX_FRAME = 1 << 20                # a frame over 1 MiB is refused: big files go to the bucket, never here
ENDED_OVERLAP = 60.0               # push_ended looks this far back of its last look, for a commit that landed late
MAX_ENDED = 512 << 10              # a job's result bigger than this isn't put in a job_ended frame: its node asks GetJob
MAX_REPLY = 8 << 20                # an answer bigger than this comes back as 413, not through the stream
MAX_IN_FLIGHT = 512                # calls one stream may have running at once, so one node can't exhaust core
APP_IN_FLIGHT = 64                 # an app's: a person's screens, not a machine's sessions
EVENT_BATCH = 200                  # events read at once for an app
SEEN_SECONDS = 300                 # an open app keeps its person's last_seen at least this fresh (board.LIVE_SECONDS)
WORKSPACES_RECHECK = 300           # a node's workspaces read again at least this often, for its `notes` frames (VEL-9)
TRACES_HELD = 50                   # runs, and channels, an app's traces_held names at most (stream.proto)
FILE_PATHS = ("/media/", "/p/", "/api/blobs/")   # files are fetched over HTTPS, never through the stream
STREAMS_PER_TOKEN = 8              # one node or app needs one or two; more is a runaway or an attack
CALL_HEADERS = {"authorization", "x-mb-session", "x-mb-machine", "accept", "content-type",
                "mcp-protocol-version", "mcp-session-id"}


def keepalive(ping: float = PING_SECONDS) -> dict:
    """uvicorn's WebSocket pings, as core serves (cli.py's serve): one every `ping` seconds, and a stream whose node
    hasn't answered in `ping` more is closed. A node that stops answering (a Mac asleep, MB-577: the Air's stream was
    kept 31 minutes) is then off the stream within 40 s: offline in ListNodes, given no new jobs, and sent the ones
    it has again when it's back (push_commands). Set here, not left to uvicorn's defaults, which another server or
    version could change."""
    return {"ws_ping_interval": ping, "ws_ping_timeout": ping}


@dataclass
class Node:
    """A node on the stream, as ListNodes lists it."""
    conn_id: str
    name: str
    machine: str | None
    version: str
    protocol: int
    kinds: list[str]
    token_name: str
    extensions: list[dict] = field(default_factory=list)   # [{id, version, state}] (docs/dev/extensions.md)
    # the harnesses installed there, [{id, version, how}] (node/src/harnesses.rs): a protocol-2 node always says
    harnesses: list[dict] = field(default_factory=list)
    since: float = field(default_factory=db.now)
    last_seen: float = field(default_factory=db.now)
    send: Callable[[dict], Awaitable[None]] | None = field(default=None, repr=False)   # a frame to it (terminals)
    close: Callable[[], Awaitable[None]] | None = field(default=None, repr=False)   # its token's gone (MB-1134)
    token_id: int | None = None         # its token's id: deleted, the stream closes (MB-1134; names repeat)
    bound: bool = False                 # its token is bound to `machine` (node_binding.py): terminals need that
    workspace_id: int | None = None     # its token's workspace: a terminal's jobs go only to a node of the same
    serves: frozenset[str] = frozenset()    # what the Rust core sends it itself (X-MB-Stream-Serves): not sent here
    # its node.toml (NodeSettings), the file's version and its KeepAwakeStatus, as it last said them (MB-782): each
    # message's standard JSON, None until it says it; kept per machine too (node_settings.py), for when it's offline
    settings: dict | None = None
    settings_version: str | None = None
    awake: dict | None = None

    def out(self) -> dict:
        return {"node": self.name, "machine": self.machine, "version": self.version, "via": "stream",
                "protocol": self.protocol, "kinds": self.kinds, "extensions": self.extensions, "harnesses": self.harnesses,
                "online": True,
                "since": self.since, "last_seen": self.last_seen}


@dataclass
class App:
    """An app on the stream: a person's, signed in with its own token."""
    conn_id: str
    name: str
    member_id: int
    version: str
    token_name: str = ""
    since: float = field(default_factory=db.now)
    last_seen: float = field(default_factory=db.now)
    send: Callable[[dict], Awaitable[None]] | None = field(default=None, repr=False)
    close: Callable[[], Awaitable[None]] | None = field(default=None, repr=False)   # its token's gone (MB-1134)
    token_id: int | None = None         # which app it is: a terminal's frames go only to the app that opened it
    # the traces it shows now (traces_held, MB-669): run.events go to it only for these runs and channels' runs
    traces: tuple[list[int], list[int]] = field(default_factory=lambda: ([], []))
    drafts: drafts.View = field(default_factory=drafts.View, repr=False)    # and the places whose drafts it wants (MB-1206)


class Streams:
    """The nodes and apps connected now, by connection. Only nodes take jobs or count as nodes."""

    async def watch_jobs(self) -> None:          # set by router(): the job list's watcher
        return None

    async def watch_settings(self) -> None:      # set by router(): settings and themes changes to nodes
        return None

    async def watch_tokens(self) -> None:        # set by router(): streams whose token was deleted close
        return None

    def __init__(self) -> None:
        self.inflight: set[asyncio.Task] = set()      # every stream call running now, for drain()
        self.nodes: dict[str, Node] = {}
        self.apps: dict[str, App] = {}
        self.started = db.now()
        self.gone: dict[str, float] = {}                  # machine -> when its last node's stream went
        self.terminals: terminals.Relay | None = None     # set by router(): term frames between apps and nodes
        self.panes: panes.Relay | None = None             # and pane frames (panes.py)
        self.calls: call_relay.Relay | None = None        # and relayed agents' words in calls (call_relay.py)
        self.drafts: drafts.Relay | None = None           # and the posts agents are writing (drafts.py)

    async def revoked(self, ids: set[int]) -> int:
        """Close every stream, node or app, opened with one of these tokens (by id: two can share a name): deleted,
        so it's refused from now on (MB-1134). Its close code is 4401, as a stream that opened with it now would be.
        How many closed."""
        open_ = [s for s in [*self.nodes.values(), *self.apps.values()] if s.token_id in ids and s.close]
        for s in open_:
            with contextlib.suppress(Exception):     # one already going
                await s.close()
        return len(open_)

    def count(self, token_name: str) -> int:
        """Streams open now with this token (nodes and apps)."""
        return sum(1 for n in self.nodes.values() if n.token_name == token_name) + \
            sum(1 for a in self.apps.values() if a.token_name == token_name)

    async def drain(self, timeout: float) -> None:
        """Let calls in flight finish (core shutting down), at most `timeout` seconds."""
        if self.inflight:
            await asyncio.wait(set(self.inflight), timeout=timeout)

    def list(self) -> list[dict]:
        return [n.out() for n in sorted(self.nodes.values(), key=lambda n: (n.machine or "", n.name))]

    def takes(self, machine: str | None, kind: str, workspace_id: int) -> bool:
        """A node on this machine takes this kind of terminal job: bound to the machine, and the workspace's
        (security review 2026-10-07, B4 and B6)."""
        return any(n.machine == machine and n.bound and n.workspace_id == workspace_id and kind in n.kinds
                   for n in list(self.nodes.values()))

    def harnesses_on(self, machine: str | None) -> set[str] | None:
        """The harnesses the stream nodes on this machine have installed (node/src/harnesses.rs), or None when
        none is on the stream."""
        said = [n.harnesses for n in list(self.nodes.values()) if machine and n.machine == machine]
        return {c["id"] for cs in said for c in cs} if said else None

    def harnesses_of(self, machine: str | None) -> list[dict] | None:
        """harnesses_on, each as its node says it ({id, version, how}): None when none is on the stream."""
        said = [n.harnesses for n in list(self.nodes.values()) if machine and n.machine == machine]
        return [c for cs in said for c in cs] if said else None

    def kinds_on(self, machine: str | None) -> set[str]:
        """The request kinds a stream node on this machine has taken over: core gives those to it alone,
        so the Python node there stops claiming them (one job at a time, PRD step 4)."""
        return {k for n in self.nodes.values() if machine and n.machine == machine for k in n.kinds}

    def off_since(self, machine: str | None) -> float | None:
        """None while a node on this machine is on the stream; else when its last one went, or core's start for
        one not seen since (oauth.py: whether another machine takes on refreshing its people's tokens)."""
        if any(machine and n.machine == machine for n in list(self.nodes.values())):
            return None
        return self.gone.get(machine or "", self.started)


MAX_KINDS = 512        # the request kinds a node may take: core's own and every extension's commands
MAX_KIND = 64          # one kind's length


def _kinds(value) -> list[str]:
    """The kinds a node says it takes, as it said them: at most MAX_KINDS, each at most MAX_KIND characters. Core
    once kept only the first 64, so mac-m4's 65th and on (trace.live, trace.thread, docs.publish) sat queued for
    good (patchbay, thread 17979 [18586])."""
    return [k for k in value or [] if isinstance(k, str) and 0 < len(k) <= MAX_KIND][:MAX_KINDS]


RUN_STEP_LOST = "its node restarted; not run again"


def _job_number(value) -> int | None:
    """job_812's 812, as a hello names a job."""
    if isinstance(value, str) and value.startswith("job_") and value[4:].isdigit():
        return int(value[4:])
    return None


MAX_EXTENSIONS = 256   # the extensions a node says it runs (it once kept 64, as kinds did: patchbay, 17979 [18594])


def _extensions(value) -> list[dict]:
    return [{"id": str(e.get("id"))[:64], "version": str(e.get("version") or "")[:32],
             "state": str(e.get("state") or "")[:16], **({"today": t} if (t := _today(e.get("today"))) else {})}
            for e in (value or []) if isinstance(e, dict) and e.get("id")][:MAX_EXTENSIONS]


def _harnesses(value) -> list[dict]:
    """A node's harnesses as it said them: a protocol-2 hello and update always do, if only as none."""
    if not isinstance(value, list):
        return []
    return [{"id": str(c["id"])[:32], "version": str(c.get("version") or "")[:32], "how": str(c.get("how") or "")[:16]}
            for c in value if isinstance(c, dict) and c.get("id")][:16]


def _today(value) -> list[dict]:
    """An extension's sections for Today (docs/dev/today.md), as its node checked them from its `[[today]]`:
    {id, title, pane, target}, at most 8. One that doesn't check is left out, as the node leaves it out."""
    out, seen = [], set()
    for t in value if isinstance(value, list) else []:
        if not isinstance(t, dict):
            continue
        sid, title, pane, target = t.get("id"), t.get("title"), t.get("pane"), t.get("target", {})
        if (isinstance(sid, str) and panes.NAME.fullmatch(sid) and sid not in seen
                and isinstance(title, str) and 1 <= len(title) <= 60
                and isinstance(pane, str) and panes.NAME.fullmatch(pane)
                and isinstance(target, dict) and len(panes.compact(target)) <= panes.MAX_TARGET):
            seen.add(sid)
            out.append({"id": sid, "title": title, "pane": pane, "target": target})
    return out[:8]


def _settings(node: Node, msg: dict) -> bool:
    """What a hello or update says of its machine's node.toml, kept on the node: whether it said any of it (an older
    node says none, and what it said before stays)."""
    said = False
    for k in ("settings", "settings_version", "awake"):
        if msg.get(k) is not None:
            setattr(node, k, msg[k][:node_settings.MAX_VERSION] if k == "settings_version" else msg[k])
            said = True
    return said


def is_node(p) -> bool:
    """A node's own token: kind 'node' (db.migrate_workspaces), or, made before kinds, the daemon role."""
    return p.token_kind == "node" or (p.token_kind is None and p.role == "daemon")


def is_app(p) -> bool:
    """An app signed in as a person. (An agent's own token doesn't open the stream: its node does.)"""
    return p.token_kind == "app"


def refusal(e: numbers.Unbounded, *, to_node: bool) -> dict | None:
    """What's said of a frame dropped for a number out of bounds (numbers.py): a call is answered 400, so
    its caller isn't left waiting; a node is sent an `error` saying why (it logs it and goes on); an app
    hears nothing (its terminals end on an `error`)."""
    msg = e.value if isinstance(e.value, dict) else {}
    kind = next(iter(msg), "a") if len(msg) == 1 else "a"         # a Frame's one key is its kind
    if kind == "call" and isinstance(msg["call"], dict):
        cid = str(msg["call"].get("id") or "0")
        return {"t": "reply", "id": int(cid) if cid.isdigit() else 0, "status": 400, "body": {"detail": e.why}}
    if to_node:
        return {"t": "error", "error": f"{str(kind)[:32]} frame dropped: {e.why}"}
    return None


def _answer(raw: bytes) -> str | None:
    """A route's answer as a reply's body: its JSON text as the route wrote it, byte for byte; an answer that isn't
    JSON as a JSON string of its text; none for an empty one."""
    if not raw:
        return None
    try:
        json.loads(raw)
    except ValueError:
        return json.dumps(raw.decode("utf-8", "replace"))
    return raw.decode("utf-8", "replace")


def held_traces(f) -> tuple[list[int], list[int]]:
    """A traces_held frame's runs and channels, as core's numbers: at most TRACES_HELD of each, ids that aren't
    passed over."""
    def numbers(ids, prefix: str) -> list[int]:
        got = [int(n) for i in ids if (n := i.id.removeprefix(prefix + "_")) != i.id and n.isdigit()]
        return got[:TRACES_HELD]

    return numbers(f.runs, "run"), numbers(f.channels, "ch")


def read(text: str):
    """One frame taken from a node or an app, as stream.proto's Frame and as the dict the relays check (terminals.frame,
    panes.frame): (None, None) for one this core doesn't know (a kind or op from a later build: skipped, never
    refused) or that isn't a Frame. Raises numbers.Unbounded for a number out of bounds, as before."""
    numbers.loads(text)
    f = wire.loads(text)
    if f is None or f.WhichOneof("kind") is None:
        return None, None
    return f, wire.frame_dict(f)


TERMINAL_KINDS_SQL = terminals.CORE_KINDS_SQL
SERVES_SECONDS = 30                # X-MB-Stream-Serves is good for this long either side of its time, as X-MB-As is


def serves(header: str | None, key: bytes, token: str, kind: str) -> frozenset[str] | None:
    """The kinds the Rust core serves itself on this stream (MB-1075), from X-MB-Stream-Serves: `<kinds>.<unix
    time>.<hex HMAC-SHA256>` under derive("x-mb-stream-serves/v1"), signed by board-rs. No header: none (Caddy's way
    straight here, Rust down). None when it doesn't check or is over SERVES_SECONDS old: the handshake is refused."""
    if header is None:
        return frozenset()
    kinds, _, rest = header.partition(".")
    at, _, mac = rest.partition(".")
    if not (at.isascii() and at.isdigit()) or abs(time.time() - int(at)) > SERVES_SECONDS:
        return None
    said = "\n".join(("x-mb-stream/v1", hashlib.sha256(token.encode()).hexdigest(), kind, kinds, at))
    if not hmac.compare_digest(mac, hmac.new(key, said.encode(), hashlib.sha256).hexdigest()):
        return None
    return frozenset(kinds.split(",")) - {""}       # a kind this core doesn't know is never asked about: ignored


def _claim_sql(kinds: list[str], machine: str | None, workspace_id: int) -> tuple[str, list]:
    """The same choice POST /api/requests/claim makes: queued, of these kinds, of the node's workspace (MB-1022: two
    workspaces' nodes may share a machine's name), for this machine or any; a terminal's (terminals.CORE_KINDS) only
    for this machine."""
    where = f"status = 'queued' AND workspace_id = ? AND kind IN ({','.join('?' * len(kinds))})"
    args: list = [workspace_id, *kinds]
    if machine:
        where += f" AND (machine_id IS NULL OR {names.machine_is('machine_id')})"
        args.append(machine)
    else:
        where += " AND machine_id IS NULL"
    if any(k.startswith(terminals.CORE_KINDS) for k in kinds):
        where += f" AND (NOT {TERMINAL_KINDS_SQL} OR {names.machine_is('machine_id')})"
        args.append(machine)
    if node_settings.KIND in kinds:              # one settings change out at a time for a machine (MB-782)
        where += f" AND {node_settings.ONE_AT_A_TIME}"
        args += [node_settings.KIND, node_settings.KIND]
    return where, args


def _command(conn, row) -> tuple[dict, wire.Frame]:
    """A job as today's command (what core's relays read), and as the Frame its node gets: its params' references with
    both halves (TYPES-20), as the node reads a member's handle and a machine's name."""
    cmd = {"t": "command", "id": row["id"], "kind": row["kind"], "params": board.for_nodes(db.loads(row["params"]) or {}),
           "machine": row["machine"], "created_at": row["created_at"],
           # who asked: a node posts what an agent's share_file publishes as that agent
           "created_by": row["created_by"]}
    return cmd, wire.command_frame(conn, row["workspace_id"], cmd)


def router(app, *, db_path, changes, principal_for_token) -> tuple[APIRouter, Streams]:
    streams = Streams()
    streams.terminals = terminals.Relay(streams, db_path)
    streams.panes = panes.Relay(streams, db_path)
    streams.calls = call_relay.Relay(streams, db_path)
    streams.drafts = drafts.Relay(streams, db_path)
    r = APIRouter()
    conn = db.connect(db_path)
    try:
        node_streams.started(conn)          # what this process held before it last stopped
    finally:
        conn.close()

    async def copied(write, *args) -> None:
        """The stream's nodes as the Rust core reads them (node_streams.py): never in the stream's way."""
        def run() -> None:
            conn = db.connect(db_path)
            try:
                write(conn, *args)
            finally:
                conn.close()
        try:
            await asyncio.to_thread(run)
        except Exception:  # noqa: BLE001 - only the Rust core's copy is behind
            log.exception("stream: copying %s for the Rust core failed", write.__name__)

    async def settings_said(node: Node) -> None:
        """Its machine's node.toml as it just said it, kept for the machine (node_settings.py): the apps show an
        offline machine's from it. Before nodes_changed, so its node.updated has them."""
        if not node.machine or node.workspace_id is None:
            return

        def keep() -> None:
            conn = db.connect(db_path)
            try:
                with db.transaction(conn):
                    node_settings.keep(conn, node.workspace_id, node.machine, settings=node.settings,
                                       version=node.settings_version, awake=node.awake)
            finally:
                conn.close()
        try:
            await asyncio.to_thread(keep)
        except Exception:  # noqa: BLE001 - its next report keeps them
            log.exception("stream: keeping %s's settings failed", node.name)

    def nodes_changed(workspace_id: int | None) -> None:
        """A node came, went or changed what it runs: the workspace's nodes looked at again, beside the
        stream, so the apps get node.updated (v1/people.refresh_nodes) without asking for the list."""
        from .v1 import people

        task = asyncio.create_task(asyncio.to_thread(people.refresh_nodes_at, db_path, app.state.ctx,
                                                     [workspace_id] if workspace_id else None))
        streams.inflight.add(task)
        task.add_done_callback(streams.inflight.discard)

    # Nodes wait for the job list to change, not for any change at all: one cheap look per database
    # change, shared by every node, instead of each node's own claim query on every post and
    # heartbeat (James: built to scale, thread 868 [1812]).
    jobs = SimpleNamespace(version=0, cond=asyncio.Condition())

    def jobs_signature():
        conn = db.connect(db_path)
        try:
            return tuple(conn.execute("SELECT COUNT(*), MAX(updated_at) FROM requests").fetchone())
        finally:
            conn.close()

    async def watch_jobs() -> None:
        """Runs for core's whole life, started and stopped with it (app.py's lifespan), never from a
        connection: a task left running past shutdown can be mid-read in a worker thread when the
        process exits."""
        last = None
        try:
            while not changes.closing:
                seen = changes.jobs
                sig = await asyncio.to_thread(jobs_signature)
                if sig != last:
                    last = sig
                    async with jobs.cond:
                        jobs.version += 1
                        jobs.cond.notify_all()
                # the job list's own notifications (MB-164), not every change to the board
                await changes.until(lambda: changes.jobs > seen, 30)
        finally:
            async with jobs.cond:
                jobs.version += 1                # let every node's wait end (shutdown)
                jobs.cond.notify_all()

    streams.watch_jobs = watch_jobs

    def settings_changed(after: int | None) -> tuple[int, list[tuple[int, str, int]]]:
        """The newest event's id, and each person's settings and themes versions since `after` (person_config's
        and person_themes' triggers write config.updated and themes.updated, one for each of their workspaces):
        (member, kind, version), once each, oldest first. None: only the newest id, to start from."""
        conn = db.connect(db_path)
        try:
            newest = conn.execute("SELECT COALESCE(MAX(id), 0) FROM events").fetchone()[0]
            if after is None:
                return newest, []
            rows = conn.execute("""SELECT member_id, kind, subject FROM events
                                   WHERE id > ? AND id <= ? AND kind IN ('config.updated', 'themes.updated')
                                   GROUP BY member_id, kind, subject ORDER BY MIN(id)""", (after, newest)).fetchall()
            return newest, [(r[0], r[1], r[2]) for r in rows]
        finally:
            conn.close()

    def keeping(member_id: int, nodes: list[Node]) -> set[tuple[str, str]]:
        conn = db.connect(db_path)
        try:
            return person_config.nodes_of(conn, member_id, {(n.machine, n.token_name) for n in nodes})
        finally:
            conn.close()

    async def watch_settings() -> None:
        """A `config` or `themes` frame to the nodes that keep a person's app.toml and themes (person_config.nodes_of)
        each time theirs change: from the change feed, so a change any core or process wrote reaches them. Runs for
        core's whole life, as watch_jobs does."""
        last, _ = await asyncio.to_thread(settings_changed, None)
        while not changes.closing:
            seen = dict(changes.spaces)
            await changes.until(lambda: changes.spaces != seen, 30)
            if changes.closing:
                return
            try:
                last, changed = await asyncio.to_thread(settings_changed, last)
                for member_id, kind, version in changed:
                    nodes = [n for n in list(streams.nodes.values())
                             if n.send is not None and n.machine and "pushes" not in n.serves]
                    theirs = await asyncio.to_thread(keeping, member_id, nodes)
                    frame = {"t": kind.removesuffix(".updated"), "version": version}
                    for n in nodes:
                        if (n.machine, n.token_name) in theirs:
                            try:
                                await n.send(frame)
                            except Exception:  # noqa: BLE001 - a node that's gone reads them when it's back
                                pass
            except Exception:  # noqa: BLE001 - one bad pass mustn't stop it
                log.exception("stream: pushing settings and themes to nodes failed")

    streams.watch_settings = watch_settings

    async def watch_tokens() -> None:
        """Each token deleted, by any core or process (pg.TOKENS: a machine removed or replaced, an app signed out),
        closes the streams open with it at once, so nothing more is sent to it (MB-1134). Runs for core's whole
        life, as watch_jobs does."""
        while not changes.closing:
            seen = changes.tokens                # with the ids, before any await: none can slip between
            ids, changes.revoked = changes.revoked, set()
            if ids:
                try:
                    if n := await streams.revoked(ids):
                        log.info("stream: %d stream(s) closed, their token deleted", n)
                except Exception:  # noqa: BLE001 - one bad pass mustn't stop it
                    log.exception("stream: closing streams of deleted tokens failed")
            await changes.until(lambda: changes.tokens > seen, 30)

    streams.watch_tokens = watch_tokens

    async def kick_jobs() -> None:
        """Wake every node's claim at once, without waiting on the change feed's burst window: for a job
        someone is waiting on now (an agent's terminal.drive)."""
        async with jobs.cond:
            jobs.version += 1
            jobs.cond.notify_all()

    streams.kick_jobs = kick_jobs

    async def jobs_wait(seen: int, timeout: float) -> None:
        """Until the job list changes (watch_jobs), or the timeout: without the watcher, every timeout."""
        async with jobs.cond:
            try:
                await asyncio.wait_for(jobs.cond.wait_for(lambda: jobs.version > seen or changes.closing), timeout)
            except asyncio.TimeoutError:
                pass
    # calls go to this same app, in the process: the same routes, checks and answers as over HTTPS
    inner = httpx.AsyncClient(transport=httpx.ASGITransport(app=app), base_url="http://stream.internal",
                              timeout=None)

    def principal(token: str):
        conn = db.connect(db_path)
        try:
            return principal_for_token(conn, token)
        finally:
            conn.close()

    @r.websocket("/stream")
    async def stream(ws: WebSocket):
        auth = ws.headers.get("authorization") or ""
        token = auth.split(" ", 1)[1].strip() if auth.lower().startswith("bearer ") else ""
        p = await asyncio.to_thread(principal, token) if token else None
        if p is None or not (is_node(p) or is_app(p)):
            await ws.close(code=4401)            # before accepting: the handshake is refused (403)
            return
        if streams.count(p.name) >= STREAMS_PER_TOKEN:
            await ws.close(code=4429)            # too many streams for one token
            return
        rusts = serves(ws.headers.get("x-mb-stream-serves"), ws.app.state.ctx.derive("x-mb-stream-serves/v1"), token,
                       "node" if is_node(p) else "app")
        if rusts is None:
            await ws.close(code=4403)            # a Serves header that doesn't check: refused (403)
            return
        await ws.accept()
        conn_id = secrets.token_hex(6)
        # calls answer as if they'd come to the address the node connected to, so links in tool text
        # say delta.pointman.network, not this process's internal one
        client = {"x-forwarded-for": ws.headers["x-forwarded-for"]} if ws.headers.get("x-forwarded-for") else {}
        origin = {"x-forwarded-proto": ws.headers.get("x-forwarded-proto") or ("https" if ws.url.scheme == "wss" else "http"),
                  "x-forwarded-host": ws.headers.get("x-forwarded-host") or ws.headers.get("host") or "localhost"}
        send_lock = asyncio.Lock()
        gone = SimpleNamespace(closed=False)

        async def send(obj) -> None:
            """A frame to the node or app, as stream.proto's Frame in the standard JSON: a Frame, or a relay's frame
            dict made through the classes (typed/stream.py). Once it's gone, nothing (a call finishing after a
            disconnect)."""
            if gone.closed:
                return
            f = obj if isinstance(obj, wire.Frame) else wire.frame_pb(obj)
            if f is None:
                log.error("stream: a %s frame that isn't one of stream.proto's, not sent", obj.get("t"))
                return
            async with send_lock:
                try:
                    await ws.send_text(wire.dumps(f))
                except Exception:  # noqa: BLE001 - the other end went away mid-send
                    gone.closed = True

        async def revoke() -> None:
            """Its token was deleted (Streams.revoked): nothing more is sent, and the socket closes as a stream
            opened with it now would be (4401); its receive loop then ends as on any close."""
            gone.closed = True
            await ws.close(code=4401)

        try:
            first = await asyncio.wait_for(ws.receive(), HELLO_SECONDS)
            raw = numbers.loads(first.get("text") or "")
        except (asyncio.TimeoutError, ValueError, WebSocketDisconnect):
            await ws.close(code=4400)
            return
        if first.get("type") == "websocket.disconnect" or not isinstance(raw, dict):
            return
        if "t" in raw:
            # protocol 1's hello, from a build before the switch: the one frame core still writes in today's JSON,
            # so it says why it's closed rather than seeing nothing it can read
            with contextlib.suppress(Exception):
                await ws.send_text(json.dumps({"t": "error", "error": OUTDATED_APP if is_app(p) else OUTDATED_NODE}))
            await ws.close(code=4400)
            return
        f = wire.loads(first["text"])
        said = f.WhichOneof("kind") if f is not None else None
        if said not in ("node_hello", "app_hello") or getattr(f, said).protocol not in ACCEPTS:
            await send({"t": "error", "error": f"core speaks protocol {sorted(ACCEPTS)}; say hello with one of them"})
            await ws.close(code=4400)
            return
        hello = wire.frame_dict(f)
        calls: set[asyncio.Task] = set()

        async def run_call(call, name: str, vouch: bool) -> None:
            """One CallFrame, run in the process. vouch: a node's, so /mcp calls carry X-MB-Node; an app's never do. Its
            body goes on as the JSON text it came as, and the answer's comes back as the route wrote it."""
            cid = call.id
            t0 = time.perf_counter()
            path = call.path
            method = (call.method or "GET").upper()
            if not path.startswith("/") or path.startswith("/v1/stream") or "://" in path:
                await send({"t": "reply", "id": cid, "status": 400, "body": {"detail": "a path of core's API"}})
                return
            if path.startswith(FILE_PATHS):
                # a file's bytes would be held whole in core's memory: those go over HTTPS
                await send({"t": "reply", "id": cid, "status": 413, "body": {"detail": "fetch files over HTTPS"}})
                return
            headers = {k.lower(): str(v) for k, v in call.headers.items() if k.lower() in CALL_HEADERS}
            headers.setdefault("authorization", f"Bearer {token}")
            if vouch and (path == "/mcp" or path.startswith("/mcp/")):
                headers["x-mb-node"] = token     # the node vouches for the session, as `mb mcp` does over HTTPS
            # identify() caches a session's identity per client connection; every session shares this
            # one, so each gets its own key (Caddy sets this header for HTTPS callers)
            who = headers.get("x-mb-session") or hashlib.sha256(headers["authorization"].encode()).hexdigest()[:16]
            headers["x-mb-conn"] = f"stream:{conn_id}:{who}"
            headers.update(origin)
            content = None
            if call.HasField("body"):
                try:                                   # the body is text inside the frame: its numbers checked too
                    numbers.loads(call.body)
                except numbers.Unbounded as e:
                    where = f"body.{e.why}" if ": " in e.why and not e.why.startswith("[") else f"body{e.why}" \
                        if e.why.startswith("[") else f"body: {e.why}"
                    await send({"t": "reply", "id": cid, "status": 400, "body": {"detail": where}})
                    return
                except ValueError:
                    pass                               # not JSON: the route says so, as over HTTPS
                content = call.body.encode()           # its JSON text, byte for byte
                headers.setdefault("content-type", "application/json")
            query = jsonout.as_json(call.query) if call.HasField("query") else None
            core = ""                                  # which core answered, for the count (MB-1027)
            try:
                resp = await rust.relay(method, path, query, headers | client, content) or \
                    await inner.request(method, path, params=query or None, headers=headers, content=content)
                raw, core = resp.content, resp.headers.get("x-pointman-core", "")
                if len(raw) > MAX_REPLY:
                    status, body = 413, json.dumps({"detail": f"the answer is {len(raw):,} bytes; fetch it over HTTPS"})
                else:
                    status, body = resp.status_code, _answer(raw)
            except Exception as e:  # noqa: BLE001 - one call failing mustn't take the stream down
                log.exception("stream: %s %s %s failed", name, method, path)
                status, body = 500, json.dumps({"detail": f"core failed this call: {type(e).__name__}"})
            reply = wire.S.ReplyFrame(id=cid, status=status)
            if body is not None:
                reply.body = body
            await send(wire.Frame(reply=reply))
            took = time.perf_counter() - t0
            otel.stream_call("node" if vouch else "app", method, status, took)
            log.info("stream: %s %s %s %d %.0f ms %s", name, method, path, status, took * 1000, core)

        if not is_node(p):
            await serve_app(ws, p, hello, conn_id, send, revoke, run_call, calls, gone, rusts)
            return
        # a node's token speaks for one machine (node_binding.py): a hello naming another is audited,
        # and refused when enforcing
        if hello.get("machine"):
            def bound() -> str | None:
                conn = db.connect(db_path)
                try:
                    ws.app.state.ctx.speaks_for(conn, p, str(hello["machine"]))
                    return None
                except Exception as e:  # noqa: BLE001 - the 403 from speaks_for
                    return getattr(e, "detail", str(e))
                finally:
                    conn.close()
            if why := await asyncio.to_thread(bound):
                await send({"t": "error", "error": why})
                await ws.close(code=4403)
                return
        def standing() -> tuple[bool, int]:
            """Whether its token is bound to the machine it named, strictly (not MB_NODE_BINDING's log
            mode), and its workspace: what a node needs to be given a terminal's jobs."""
            conn = db.connect(db_path)
            try:
                bound = bool(hello.get("machine")) and \
                    node_binding.machine_of(conn, p.token_id) == str(hello["machine"])[:64]
                return bound, audit.workspace_of(conn, p.member_id)
            finally:
                conn.close()
        bound, workspace_id = await asyncio.to_thread(standing)
        node = Node(conn_id=conn_id, name=str(hello.get("node") or p.name)[:64],
                    machine=(str(hello["machine"])[:64] if hello.get("machine") else None),
                    version=str(hello.get("version") or "")[:32], protocol=hello["protocol"],
                    kinds=_kinds(hello.get("kinds")), token_name=p.name, extensions=_extensions(hello.get("extensions")),
                    harnesses=_harnesses(hello.get("harnesses")), send=send, close=revoke, token_id=p.token_id, bound=bound, workspace_id=workspace_id,
                    serves=rusts)
        if _settings(node, hello):
            await settings_said(node)
        streams.nodes[conn_id] = node
        await copied(node_streams.said, node)
        nodes_changed(workspace_id)         # node.updated for the apps
        streams.panes.node_back(node)       # its machine's waiting panes: claimed soon, or closed (panes.py)
        streams.terminals.node_back(node)   # and its terminals (terminals.py, Resume)
        otel.connected("node", 1)
        if "extension.install" in node.kinds:
            # the installs its workspace's extensions say it's missing (ext_scope.py), once per change of scope
            def missing_installs() -> list[int]:
                conn = db.connect(db_path)
                try:
                    has = {e["id"] for e in node.extensions} | {c["id"] for c in node.harnesses or []}
                    # one that drives an app goes where its last heartbeat said it's detected (none yet: on the next)
                    return ext_scope.connected(conn, workspace_id, node.machine, has,
                                               ext_scope.detected_on(conn, p.name))
                finally:
                    conn.close()
            try:
                if queued := await asyncio.to_thread(missing_installs):
                    log.info("stream: %s is missing %d extension(s): installs queued", node.name, len(queued))
            except Exception:  # noqa: BLE001 - its installs wait for the next connect
                log.exception("stream: queueing %s's missing installs failed", node.name)
        if node.bound and node.machine and "call.start" in node.kinds:
            # a node that hosts calls: its machine's calls it no longer reports end (SHUTDOWN; calls.md, VOICE-16)
            def calls_lost() -> int:
                from ..typed import calls

                conn = db.connect(db_path)
                try:
                    return calls.hello(conn, workspace_id, node.machine, [str(c) for c in hello.get("calls") or []],
                                       ws.app.state.ctx)
                finally:
                    conn.close()
            try:
                if lost := await asyncio.to_thread(calls_lost):
                    log.info("stream: %s came back without %d call(s): ended", node.name, lost)
            except Exception:  # noqa: BLE001 - the clock ends them once the node is gone 60 s
                log.exception("stream: ending %s's lost calls failed", node.name)
        if node.machine:
            # a run step it doesn't hold now went with a restart (a node keeps what it has taken only in memory): failed,
            # since a script mustn't run twice; one it holds goes on, and neither is sent again (FLOW-37)
            held = [n for j in hello.get("run_steps") or [] if (n := _job_number(j)) is not None]

            def steps_lost() -> int:
                conn = db.connect(db_path)
                try:
                    with db.transaction(conn):
                        return conn.execute(
                            f"""UPDATE requests SET status = 'failed', message = ?, updated_at = ?
                                WHERE kind = ? AND status = 'running' AND claimed_by = ?
                                      AND machine_id = (SELECT id FROM machines WHERE name = ?)
                                {f"AND id NOT IN ({','.join('?' * len(held))})" if held else ""}""",
                            (RUN_STEP_LOST, db.now(), RUN_KIND, p.name, node.machine, *held)).rowcount
                finally:
                    conn.close()
            try:
                if lost := await asyncio.to_thread(steps_lost):
                    log.info("stream: %s came back without %d run step(s): failed, not run again", node.name, lost)
            except Exception:  # noqa: BLE001 - they fail at their timeout instead, never sent again
                log.exception("stream: failing %s's lost run steps failed", node.name)
        if node.machine and workspace_id is not None and node.settings_version is None and not any(
                node_settings.KIND in n.kinds for n in streams.nodes.values() if n.machine == node.machine):
            # node.settings.update's jobs wait for a node of their machine that takes them (MB-782): one back from
            # before them (no settings_version said, nor the kind), with none here that takes them, fails the queued
            # ones now, as UpdateNodeSettings answers 422 up front for one online. A node of today without --reports
            # (not the kind, but its settings said) leaves them for the machine's node that has it
            def settings_too_old() -> int:
                conn = db.connect(db_path)
                try:
                    with db.transaction(conn):
                        return node_settings.too_old(conn, workspace_id, node.machine)
                finally:
                    conn.close()
            try:
                if failed := await asyncio.to_thread(settings_too_old):
                    log.info("stream: %s is too old for %s: %d queued failed", node.name, node_settings.KIND, failed)
            except Exception:  # noqa: BLE001 - they wait for a node that takes them
                log.exception("stream: failing %s's queued settings changes failed", node.name)
        # pane_resume: how long its panes wait for it to claim them back after a drop (panes.py), so a node
        # holds them only for a core that takes them back
        welcome = {"t": "welcome", "protocol": PROTOCOL, "core": __version__, "node": node.name,
                   "ping": PING_SECONDS, "pane_resume": panes.RESUME_SECONDS, "term_resume": terminals.RESUME_SECONDS}
        if node.machine:    # its machine with both halves, for its answers to name it by (TYPES-20)
            def machine_number() -> int:
                conn = db.connect(db_path)
                try:
                    return names.machine_number(conn, node.machine, make=True)
                finally:
                    conn.close()
            welcome["machine"] = {"id": names.ident("machine", await asyncio.to_thread(machine_number)),
                                  "name": node.machine}
        await send(welcome)
        log.info("stream: %s (%s, %s) connected as %s; takes %s", node.name, node.machine, node.version, p.name,
                 node.kinds or "nothing")

        sent: set[int] = set()          # commands this stream has been sent and that are still running
        poke = asyncio.Event()          # what it takes changed: look again now

        async def push_commands() -> None:
            """Jobs of the kinds this node takes: first the ones it already had (a reconnect, or kinds it
            takes again), then each new one as it's queued, claimed for it exactly as
            /api/requests/claim does; and a cancel for any of its jobs someone cancels."""

            def mine() -> list[tuple[dict, wire.Frame]]:
                if not node.kinds or "jobs" in rusts:
                    return []
                conn = db.connect(db_path)
                try:
                    rows = conn.execute(f"""{names.JOBS} WHERE status = 'running' AND claimed_by = ?
                                            AND kind IN ({','.join('?' * len(node.kinds))}) ORDER BY id""",
                                        [p.name, *node.kinds]).fetchall()
                    # a terminal is never opened again on a reconnect: the node closed it when its stream
                    # dropped, and core did too (terminals.py); nor is a run step sent again (steps_lost)
                    return [_command(conn, r) for r in rows if r["id"] not in sent
                            and r["kind"] not in (terminals.OPEN_KIND, panes.OPEN_KIND, RUN_KIND)]
                finally:
                    conn.close()

            def claim() -> tuple[dict, wire.Frame] | None:
                # a terminal's jobs only for a node whose token is bound to its machine (B4)
                kinds = [k for k in node.kinds if node.bound or not k.startswith(terminals.CORE_KINDS)]
                if "jobs" in rusts:      # Rust claims the rest; opening a terminal or pane stays here, with its relay
                    kinds = [k for k in kinds if k in (terminals.OPEN_KIND, panes.OPEN_KIND)]
                if not kinds:
                    return None
                where, args = _claim_sql(kinds, node.machine, node.workspace_id)
                conn = db.connect(db_path)
                try:
                    with db.transaction(conn):
                        row = conn.execute(f"{names.JOBS} WHERE {where} ORDER BY id LIMIT 1", args).fetchone()
                        if row is None:
                            return None
                        conn.execute("UPDATE requests SET status = 'running', claimed_by = ?, updated_at = ? "
                                     "WHERE id = ?", (p.name, db.now(), row["id"]))
                    return _command(conn, conn.execute(f"{names.JOBS} WHERE id = ?", (row["id"],)).fetchone())
                finally:
                    conn.close()

            def settled(ids: list[int]) -> list[tuple[int, str]]:
                conn = db.connect(db_path)
                try:
                    return [(r["id"], r["status"]) for r in conn.execute(
                        f"SELECT id, status FROM requests WHERE id IN ({','.join('?' * len(ids))}) AND status != 'running'",
                        ids)]
                finally:
                    conn.close()

            replay = True
            while True:
                seen = jobs.version
                if replay:
                    for cmd, frame in await asyncio.to_thread(mine):
                        sent.add(cmd["id"])
                        await send(frame)
                    replay = False
                if sent:
                    for rid, status in await asyncio.to_thread(settled, sorted(sent)):
                        sent.discard(rid)
                        if status == "cancelled":
                            await send({"t": "cancel", "id": rid})
                claimed = await asyncio.to_thread(claim)
                if claimed:
                    cmd, frame = claimed
                    sent.add(cmd["id"])
                    if cmd["kind"] == terminals.OPEN_KIND:
                        streams.terminals.took(cmd["params"], conn_id)     # this node holds it now
                    elif cmd["kind"] == panes.OPEN_KIND:
                        streams.panes.took(cmd["params"], conn_id)
                    await send(frame)
                    continue
                if changes.closing:
                    return
                waiter = asyncio.create_task(jobs_wait(seen, 25))
                poked = asyncio.create_task(poke.wait())
                done, pending = await asyncio.wait({waiter, poked}, return_when=asyncio.FIRST_COMPLETED)
                for task in pending:
                    task.cancel()
                if poke.is_set():
                    poke.clear()
                    replay = True

        async def push_ended() -> None:
            """A `job_ended` frame for each job an agent of this node's machine asked for that ended on another machine
            (EXT-238): as GetJob says it, so the tool call waiting on it there answers at once (agent_tools.rs). Whose
            the job is: its asker's machine, as permissions.machine_of finds it. Only to a node whose token is bound
            to the machine it names, as a terminal's jobs are (B4): the name a hello gives is otherwise only audited,
            and these are another machine's results. Only the jobs GetJob shows, ended since this stream opened: one
            from before, one too big for a frame, an asker with no machine or a node that isn't bound is the node's to
            ask GetJob for, as it does of a core that sends none."""
            if not node.bound or node.workspace_id is None:
                return
            since, told = db.now(), set()

            def ended(since: float) -> list[tuple[tuple[int, float], dict]]:
                conn = db.connect(db_path)
                try:
                    here = "(SELECT id FROM machines WHERE name = ?)"
                    rows = conn.execute(
                        f"""{names.JOBS} WHERE updated_at >= ? AND status IN ('done', 'failed', 'cancelled')
                            AND workspace_id = ? AND {v1_jobs.SHOWN}
                            AND (machine_id IS NULL OR machine_id NOT IN {here})
                            AND member_id IN (SELECT id FROM members WHERE
                                              COALESCE(wake_machine_id, spawned_machine_id, machine_id) IN {here})
                            ORDER BY updated_at, id""", (since, node.workspace_id, node.machine, node.machine)).fetchall()
                    out = []
                    for r in rows:
                        if (key := (r["id"], r["updated_at"])) in told or len(r["result"] or "") > MAX_ENDED:
                            continue
                        try:
                            out.append((key, {"t": "job_ended", "id": r["id"], "kind": r["kind"], "status": r["status"],
                                              "message": r["message"], "result": v1_jobs.job_out(r).result}))
                        except Exception:  # noqa: BLE001 - a row that can't be read is its node's to ask GetJob for
                            log.exception("stream: job %s's end couldn't be read for %s", r["id"], node.name)
                    return out
                finally:
                    conn.close()

            while not changes.closing:
                seen, began = jobs.version, db.now()
                try:
                    for key, e in await asyncio.to_thread(ended, since):
                        told.add(key)
                        await send(e)
                    # the next look starts where this one began, less an overlap for a commit that landed late
                    since = max(since, began - ENDED_OVERLAP)
                    told = {k for k in told if k[1] >= since}
                except Exception:  # noqa: BLE001 - one bad pass mustn't stop it: the node asks GetJob for what it missed
                    log.exception("stream: telling %s its agents' jobs ended failed", node.name)
                await jobs_wait(seen, 25)

        async def push_vault() -> None:
            """A `vault` frame each time its workspace's vault changes (pg.VAULT; MB-730): the node stops using what
            it keeps of the vault until it has asked which of it is stale (POST /v1/node/vault/sync). A change before
            this starts is caught by the sync the node makes on every connect."""
            ws = node.workspace_id
            if ws is None or "pushes" in rusts:
                return
            seen = changes.vault.get(ws, 0)
            while not changes.closing:
                await changes.until(lambda: changes.vault.get(ws, 0) != seen, 30)
                if (now := changes.vault.get(ws, 0)) != seen:
                    seen = now
                    await send({"t": "vault", "version": now})

        async def push_changes() -> None:
            """What its extensions read from core, pushed (VEL-9): a `notes` frame when a note on a file in one of its
            workspaces changes, a `syncs` frame when the syncs do (pg.NOTES, pg.SYNCS), so they read them then and
            never poll. Nothing at the welcome: the node tells its extensions itself each time its stream comes up,
            for what changed while it was away. Its workspaces are read again at each wake (WORKSPACES_RECHECK at the
            latest), and one it has joined since is a `notes` frame too: its notes are new to the node."""
            if "pushes" in rusts:
                return

            def workspaces() -> set[int]:
                conn = db.connect(db_path)
                try:
                    rows = conn.execute("SELECT workspace_id FROM workspace_members WHERE member_id = ?", (p.member_id,))
                    return {0, *(r[0] for r in rows)}          # 0: a note whose file's workspace is gone
                finally:
                    conn.close()

            mine = await asyncio.to_thread(workspaces)

            def noted() -> bool:
                return any(changes.notes.get(w, 0) > seen_notes.get(w, 0) for w in mine)

            seen_notes, seen_syncs = dict(changes.notes), changes.syncs
            while not changes.closing:
                await changes.until(lambda: noted() or changes.syncs > seen_syncs, WORKSPACES_RECHECK)
                if changes.closing:
                    return
                now = await asyncio.to_thread(workspaces)
                joined, mine = now - mine, now
                if joined or noted():
                    seen_notes = dict(changes.notes)
                    await send(wire.Frame(notes=wire.S.NotesFrame()))
                if changes.syncs > seen_syncs:
                    seen_syncs = changes.syncs
                    await send(wire.Frame(syncs=wire.S.SyncsFrame()))

        async def watch_move() -> None:
            """Its board moved (`pointman core move moved`): closed, so it connects again and its handshake hears where
            (app.Moved). Read as often as pg.move reads it, not on the node's frames: a quiet node sends none."""
            while (await asyncio.to_thread(pg.move, db.connect(db_path)) or ("",))[0] != "moved":   # (no close: db.moving)
                await asyncio.sleep(pg.MOVE_SECONDS)
            await ws.close(code=1012)

        pusher = asyncio.create_task(push_commands())
        mover = asyncio.create_task(watch_move())
        vault_pusher = asyncio.create_task(push_vault())
        pushed = asyncio.create_task(push_changes())
        ender = asyncio.create_task(push_ended())
        try:
            while True:
                message = await ws.receive()
                if message.get("type") == "websocket.disconnect":
                    break
                text = message.get("text")
                if text is None:
                    continue                     # text frames only
                node.last_seen = db.now()
                if len(text) > MAX_FRAME:
                    await send({"t": "error", "error": f"frames are at most {MAX_FRAME:,} bytes"})
                    await ws.close(code=1009)
                    return
                try:
                    f, msg = read(text)                   # NaN, Infinity, past ±2^53: no frame carries one
                except numbers.Unbounded as e:
                    log.info("stream: %s sent a frame with %s", node.name, e.why)
                    await send(refusal(e, to_node=True))
                    continue
                except (ValueError, RecursionError):     # not JSON, or nested past Python's limit: dropped
                    continue
                if f is None:
                    continue                             # a kind or op this core doesn't know: skipped
                if isinstance(msg, dict) and msg.get("t") in ("term", "term_ctl"):
                    await streams.terminals.from_node(node, msg)    # relayed, never opened (terminals.py)
                    continue
                if isinstance(msg, dict) and msg.get("t") in ("pane", "pane_ctl"):
                    try:
                        await streams.panes.from_node(node, msg)    # relayed to the person's apps (panes.py)
                    except Exception:  # noqa: BLE001 - one bad frame mustn't drop the node's stream
                        log.exception("stream: a pane frame from %s failed", node.name)
                    continue
                if isinstance(msg, dict) and msg.get("t") == "call_relay":
                    try:
                        await streams.calls.from_node(node, msg)   # an agent's words between machines (call_relay.py)
                    except Exception:  # noqa: BLE001 - one bad frame mustn't drop the node's stream
                        log.exception("stream: a call_relay frame from %s failed", node.name)
                    continue
                if f.WhichOneof("kind") == "draft":
                    streams.drafts.from_node(node, f)          # kept for its worker: nothing here waits (drafts.py)
                    continue
                if isinstance(msg, dict) and msg.get("t") == "update":
                    # what it takes changed (an extension started or stopped), without reconnecting
                    had = (node.extensions, node.harnesses, node.kinds)
                    if "kinds" in msg:
                        node.kinds = _kinds(msg.get("kinds"))
                    if "extensions" in msg:
                        node.extensions = _extensions(msg.get("extensions"))
                    if "harnesses" in msg:
                        node.harnesses = _harnesses(msg.get("harnesses"))
                    if _settings(node, msg):                 # its node.toml or keep-awake changed (MB-782)
                        await settings_said(node)
                    if (node.extensions, node.harnesses, node.kinds) != had:
                        await copied(node_streams.changed, node)
                    nodes_changed(node.workspace_id)
                    poke.set()
                    log.info("stream: %s now takes %s", node.name, node.kinds or "nothing")
                    continue
                if f.WhichOneof("kind") == "call":
                    if len(calls) >= MAX_IN_FLIGHT:
                        await send({"t": "reply", "id": f.call.id, "status": 429,
                                    "body": {"detail": f"at most {MAX_IN_FLIGHT} calls at once on one stream"}})
                        continue
                    task = asyncio.create_task(run_call(f.call, node.name, True))
                    calls.add(task)
                    task.add_done_callback(calls.discard)
                    streams.inflight.add(task)
                    task.add_done_callback(streams.inflight.discard)
        except WebSocketDisconnect:
            pass
        finally:
            gone.closed = True
            pusher.cancel()
            mover.cancel()
            vault_pusher.cancel()
            pushed.cancel()
            ender.cancel()
            # calls in flight finish, as they would over HTTPS, and their answers are dropped: cancelling
            # one mid-query can close its request's database connection while a worker thread still
            # reads it, which crashes the process (seen in tests: a segfault in sqlite)
            streams.nodes.pop(conn_id, None)
            # in the background, as nodes_changed: an await here, while the stream is cancelled, would skip the rest
            gone_copy = asyncio.create_task(copied(node_streams.gone, conn_id))
            streams.inflight.add(gone_copy)
            gone_copy.add_done_callback(streams.inflight.discard)
            if node.machine:
                streams.gone[node.machine] = db.now()
            nodes_changed(node.workspace_id)
            otel.connected("node", -1)
            log.info("stream: %s disconnected", node.name)
            try:
                await streams.terminals.node_gone(conn_id)      # the terminals it held close with it
                await streams.panes.node_gone(conn_id)          # and its panes, their snapshots kept
                await streams.calls.node_gone(node)             # and the calls' sessions relayed through it
                streams.drafts.node_gone(conn_id)               # and the drafts it was sending
            except Exception:  # noqa: BLE001 - shutting down
                log.exception("stream: closing %s's terminals and panes failed", node.name)

    async def serve_app(ws: WebSocket, p, hello: dict, conn_id: str, send, revoke, run_call, calls: set, gone,
                        rusts: frozenset[str]) -> None:
        """An app: its calls, as a node's (with its own token), and the events of its person's
        workspaces pushed from its cursor (`after`), then as they happen. Far behind: a `gap`, so it
        reloads rather than replay everything. No commands, whatever it says it takes."""
        app_conn = App(conn_id=conn_id, name=str(hello.get("app") or p.name)[:64], member_id=p.member_id, token_name=p.name,
                       version=str(hello.get("version") or "")[:32], send=send, close=revoke, token_id=p.token_id)

        spaces: list[int] = []               # its person's workspaces, as of the last batch

        def event_frames(outs) -> list:
            """The events as typed frames, as this person may see them (typed/events.py through stream.proto's
            EventFrame, with the summaries of what each names). One of a kind the .proto has no payload for is left
            out, as ListEvents leaves it out; its cursor is still passed."""
            conn = db.connect(db_path)
            try:
                frames = []
                for e in outs:
                    try:
                        w = SimpleNamespace(id=decode("workspace", e.workspace)) if e.workspace else None
                        f = wire.event_frame(SimpleNamespace(c=conn, p=p, ctx=ws.app.state.ctx, w=w), e)
                    except Exception:  # noqa: BLE001 - one event that won't convert mustn't stop the rest
                        log.exception("stream: event %s (%s) couldn't be made a frame", e.cursor, e.type)
                        continue
                    if f is not None:
                        frames.append(f)
                return frames
            finally:
                conn.close()

        def batch(after: int | None) -> tuple[list, int, bool]:
            conn = db.connect(db_path)
            try:
                spaces[:] = [r[0] for r in conn.execute("SELECT workspace_id FROM workspace_members WHERE member_id = ?",
                                                        (p.member_id,))]
                if not spaces:
                    return [], v1_events.newest(conn), False
                return v1_events.read(conn, ws.app.state.ctx, p.member_id, spaces, after, EVENT_BATCH, p.token_id,
                                      traces=app_conn.traces)
            finally:
                conn.close()

        try:
            after = v1_events.cursor_of(hello.get("after"))
        except Exception:  # noqa: BLE001 - a cursor that isn't one: start from now, after a gap
            after = -1
        _, start, _ = await asyncio.to_thread(batch, None)
        streams.apps[conn_id] = app_conn
        streams.terminals.app_back(p.token_id)       # its terminals have their app again
        streams.panes.app_back(p.member_id)          # and its person's panes
        otel.connected("app", 1)
        # keeps_shells: a shell stays open while no app looks, for its app to reattach (terminals.py)
        await send({"t": "welcome", "protocol": PROTOCOL, "core": __version__, "app": app_conn.name,
                    "cursor": f"evt_{start}", "ping": PING_SECONDS, "keeps_shells": True})
        log.info("stream: app %s (%s) connected as %s", app_conn.name, app_conn.version, p.name)

        async def push_events() -> None:
            if "events" in rusts:       # the Rust core sends them, from the same `after`
                return
            cursor = start if after is None else after
            while True:
                seen = dict(changes.spaces)
                events, last, gap = await asyncio.to_thread(batch, cursor)
                if gap:
                    await send({"t": "gap", "cursor": f"evt_{last}"})
                for f in await asyncio.to_thread(event_frames, events):
                    if (e := f.event.event).WhichOneof("payload") == "post_created":
                        # the draft it was ends first, naming it, so the app swaps the one for the other (MB-1206)
                        await streams.drafts.before_post(app_conn, decode("post", e.post_created.post.id))
                    await send(f)
                cursor = last
                if len(events) == EVENT_BATCH:
                    continue                 # more to come at once
                if changes.closing:
                    return
                # only events in its person's workspaces wake it (MB-164); one it has just joined is
                # looked at by the 25 s safety wake
                await changes.until(lambda: changes.events_since(seen, spaces), 25)

        def touch_seen() -> None:
            conn = db.connect(db_path)
            try:
                with db.transaction(conn):
                    board.touch(conn, p.member_id)
            finally:
                conn.close()

        async def keep_seen() -> None:
            """Its person is on the board while their app is open: their last_seen kept fresh, so a read of the table
            (the Rust core's Member.online) sees them as streams.apps does here. Connecting touched it already
            (principal_for_token), so the first touch waits."""
            while True:
                await asyncio.sleep(SEEN_SECONDS)
                try:
                    await asyncio.to_thread(touch_seen)
                except Exception:  # noqa: BLE001 - a missed touch: the next one is SEEN_SECONDS away
                    log.exception("stream: app %s's last_seen wasn't kept", app_conn.name)

        pusher = asyncio.create_task(push_events())
        seer = asyncio.create_task(keep_seen())
        try:
            while True:
                message = await ws.receive()
                if message.get("type") == "websocket.disconnect":
                    break
                text = message.get("text")
                if text is None:
                    continue
                app_conn.last_seen = db.now()
                if len(text) > MAX_FRAME:
                    await send({"t": "error", "error": f"frames are at most {MAX_FRAME:,} bytes"})
                    await ws.close(code=1009)
                    return
                try:
                    f, msg = read(text)                   # as a node's
                except numbers.Unbounded as e:
                    log.info("stream: app %s sent a frame with %s", app_conn.name, e.why)
                    if (said := refusal(e, to_node=False)) is not None:
                        await send(said)
                    continue
                except (ValueError, RecursionError):     # not JSON, or nested past Python's limit: dropped
                    continue
                if f is None:
                    continue
                if isinstance(msg, dict) and msg.get("t") in ("term", "term_ctl"):
                    await streams.terminals.from_app(app_conn, msg)  # relayed, never opened (terminals.py)
                    continue
                if isinstance(msg, dict) and msg.get("t") in ("pane", "pane_ctl"):
                    try:
                        await streams.panes.from_app(app_conn, msg)  # to the node that holds it (panes.py)
                    except Exception:  # noqa: BLE001 - one bad frame mustn't drop the app's stream
                        log.exception("stream: a pane frame from app %s failed", app_conn.name)
                    continue
                if f.WhichOneof("kind") == "traces_held":
                    app_conn.traces = held_traces(f.traces_held)
                    continue
                if f.WhichOneof("kind") == "drafts_held":
                    streams.drafts.held(app_conn, f.drafts_held)
                    continue
                if isinstance(msg, dict) and msg.get("t") == "panes_held":
                    try:
                        await streams.panes.held(app_conn, msg)      # the panes it lost close (panes.py)
                    except Exception:  # noqa: BLE001
                        log.exception("stream: panes_held from app %s failed", app_conn.name)
                    continue
                if f.WhichOneof("kind") == "call":
                    if len(calls) >= APP_IN_FLIGHT:
                        await send({"t": "reply", "id": f.call.id, "status": 429,
                                    "body": {"detail": f"at most {APP_IN_FLIGHT} calls at once on an app's stream"}})
                        continue
                    task = asyncio.create_task(run_call(f.call, app_conn.name, False))
                    calls.add(task)
                    task.add_done_callback(calls.discard)
                    streams.inflight.add(task)
                    task.add_done_callback(streams.inflight.discard)
        except WebSocketDisconnect:
            pass
        finally:
            gone.closed = True
            pusher.cancel()
            seer.cancel()
            streams.apps.pop(conn_id, None)          # its calls in flight finish, as a node's do
            streams.drafts.app_gone(app_conn)
            streams.terminals.app_left(p.token_id)   # its last stream gone: its terminals close soon
            streams.panes.app_left(p.member_id)      # the person's last app gone: their panes close soon
            otel.connected("app", -1)
            log.info("stream: app %s disconnected", app_conn.name)

    return r, streams
