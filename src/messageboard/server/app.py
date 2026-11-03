"""The review server: the Mac agent publishes here, the iPhone app reads from here.

Everything under /api needs `Authorization: Bearer <token>` (see `mb token`).
Media and pages use signed URLs instead, so AVPlayer, web views and Quick Look
can load them without headers.
"""

import asyncio
import gzip
import hashlib
import hmac
import json
import logging
import re
import secrets
import signal
import sqlite3
import threading
import time
import uuid
from contextlib import asynccontextmanager, contextmanager
from dataclasses import dataclass
from types import SimpleNamespace
from pathlib import Path
from typing import Any, Literal
from urllib.parse import quote

import httpx
from fastapi import Depends, FastAPI, Header, HTTPException, Query, Request
from fastapi.routing import APIRoute
from fastapi.responses import (FileResponse, HTMLResponse, JSONResponse, PlainTextResponse, RedirectResponse,
                               StreamingResponse)
from mcp.server.transport_security import TransportSecuritySettings
from starlette.routing import Mount
from pydantic import BaseModel, Field, field_validator

from .. import __version__
from ..env import env
from ..typed import jobparams
from . import projects as pj
from . import admin, agent_moves, api_usage, audit, avatars, board, commands, db, decisions, deliveries, dependencies, design, devices, docs, engage, ext_commands, ext_scope, ext_panels, extension_releases, github_app, github_evidence, github_links, github_mirror, github_watch, idle, linear_mirror, mcp_tools, memory, names, needs, node_binding, node_settings, notes, numbers, oauth, otel, panes, permissions, pg, pins, project_auto, push, registry, relays, routing, schema, search, sessions, settings, sign_ins, skill, spawning, splits, stream, telemetry, terminals, thread_status, unheard, upgrades, usage, v1, vault, waking, workflow_runs
from .v1 import people as v1_people
from .v1.files import has_bytes, seen_files, sees_file
from .admin import hash_token
from .renditions import RESIZABLE, Renditions, snap
from .storage import BlobCache, from_env

log = logging.getLogger("messageboard.server")

# member: people and AI agents (read, post, upload attachments); daemon: the Mac agent
# (publishes dailies, takes requests); admin. v1 names are kept as aliases.
ROLES = {"member": 0, "viewer": 0, "daemon": 1, "agent": 1, "admin": 2}
KINDS = {"video", "image", "audio", "page", "model", "document", "timeline", "other"}
REQUEST_KINDS = {"publish", "resolve_render", "resolve_still", "rescan", "node_ping"}   # node_ping: a stream node answers (docs/dev/stream.md)
ENDED_JOB = ("done", "failed", "cancelled")      # a job that has ended never opens again (PATCH /api/requests)
ONLINE_SECONDS = 90
HEARTBEAT_WRITE_SECONDS = 30   # a machine's unchanged heartbeat is stored at most this often


def plain_image(kind: str, roles: list[str], mimes: list[str | None]) -> bool:
    """One image file sent as it is (share_file as_is, kind 'other', role 'file'): still an image,
    which the apps can only draw when it's marked as one."""
    return kind == "other" and roles == ["file"] and (mimes[0] or "") in RESIZABLE


def default_data_dir() -> Path:
    if data := env("DATA"):
        return Path(data).expanduser()
    return Path.home() / "Library" / "Application Support" / "message-board" / "server"




def load_secret(data_dir: Path) -> bytes:
    if secret := env("SECRET"):
        return secret.encode()
    path = data_dir / "secret"
    if not path.exists():
        path.write_text(secrets.token_hex(32), encoding="utf-8")
        path.chmod(0o600)
    return path.read_text(encoding="utf-8").strip().encode()


@dataclass
class Principal:
    name: str            # the token's name (a device or session)
    role: str
    member_id: int
    handle: str
    kind: str            # human | agent | robot (a node's token: its machine's own member, EXT-83)
    member_name: str
    token_id: int | None = None
    token_kind: str | None = None   # app | node | agent (db.migrate_workspaces); read, a read card's (approvals.py)
    reads_for: str | None = None    # the machine whose node reads as its owner (v1/common.py reads_as_owner, PT-6)

    @property
    def admin(self) -> bool:
        return self.role == "admin"


# ---------------------------------------------------------------- request bodies


class FileIn(BaseModel):
    role: str
    sha256: str
    name: str
    path: str | None = None
    mime: str | None = None
    size: int | None = None
    width: int | None = None
    height: int | None = None
    duration: float | None = None

    @field_validator("width", "height", "duration", mode="before")
    @classmethod
    def measured(cls, value, info):
        """Measured from the file (ffprobe, the image), so one out of bounds is left out and logged: the file
        still publishes, and the apps never size a frame from 5e18 (iobugs, thread 7376)."""
        if why := board.media_problem(info.field_name, value):
            log.warning("publish: %s %.40r left out: %s", info.field_name, value, why)
            return None
        return value


class PublishIn(BaseModel):
    project: dict[str, str]
    asset: dict[str, str]
    caption: str | None = None
    source: dict[str, Any] | None = None
    meta: dict[str, Any] | None = None
    files: list[FileIn]
    by: str | None = None
    force_new_version: bool = False
    post: dict[str, Any] | None = None    # {"request_id": n}: post it where the requester asked


class UploadIn(BaseModel):
    sha256: str = Field(pattern=r"^[0-9a-f]{64}$")
    size: int = Field(ge=0)
    mime: str | None = None
    # the client can PUT parts straight to the bucket (S3 storage only; otherwise chunks come here)
    direct: bool = False
    part_size: int | None = None


MiB = 1 << 20
STREAM_TTL = 12 * 3600           # direct bucket links in API responses (an asset left open for hours)
PART_URL_TTL = 12 * 3600          # a slow link can take hours over a big file; resuming gets fresh URLs
STALE_UPLOAD = 7 * 24 * 3600


def choose_part_size(size: int, wanted: int | None) -> int:
    """S3 wants parts of 5 MiB or more (except the last) and at most 10,000 of them."""
    part = min(max(wanted or 8 * MiB, 5 * MiB), 1024 * MiB)
    return max(part, -(-size // (10_000 * MiB)) * MiB)


class NoteIn(BaseModel):
    body: str
    version_id: int | None = None
    timecode: float | None = None
    x: float | None = None
    y: float | None = None


class NotePatch(BaseModel):
    body: str | None = None
    resolved: bool | None = None


class NoteSynced(BaseModel):
    info: dict[str, Any] | None = None


class RelayIn(BaseModel):
    """An iroh endpoint registering for our relays (relays.py): a node's, as it asks for the list."""
    endpoint_id: str = Field(min_length=64, max_length=64)


class DeliveryIn(BaseModel):
    """A file node to node (deliveries.py): `pointman push <file> --to @editor` on the sending machine."""
    path: str = Field(min_length=1, max_length=4096)
    to: str = Field(min_length=1, max_length=64)
    into: str | None = Field(None, max_length=1024)
    thread_id: int | None = None
    channel_id: int | None = None
    title: str | None = Field(None, max_length=200)
    text: str | None = Field(None, max_length=4000)
    by: str | None = Field(None, max_length=64)


class RequestIn(BaseModel):
    kind: str
    params: dict[str, Any] = {}


class RequestPatch(BaseModel):
    status: Literal["queued", "running", "done", "failed", "cancelled"] | None = None
    progress: float | None = None
    message: str | None = None
    result: dict[str, Any] | None = None


class AvatarIn(BaseModel):
    description: str


class ClaimIn(BaseModel):
    kinds: list[str] | None = None
    machine: str | None = None       # the claimer's computer: requests only it can do are its alone


class MachineKeyIn(BaseModel):
    machine: str
    public_key: str
    opens: list[str] = []                    # sealed formats its agent opens; none said = v1 only


class SecretSealsIn(BaseModel):
    seals: dict[str, str]
    info: dict = {}


class VaultRedeemIn(BaseModel):
    ticket: str
    machine: str
    command: str = ""


class OAuthPersonIn(BaseModel):
    token: str


class OAuthStateIn(BaseModel):
    state: str
    extension: str
    person: str
    machine: str
    started_by: str | None = None


class OAuthCodeIn(BaseModel):
    state: str
    machine: str


class OAuthTokensIn(BaseModel):
    extension: str
    person: str
    machine: str
    state: str | None = None        # a sign-in's (its code taken here): this machine refreshes them from now on


class SignInIn(BaseModel):
    machine: str
    wait: float = Field(20, ge=0, le=30)


class _NoOAuthCodes(logging.Filter):
    """Access log lines for pages a sign-in comes back to (/oauth/callback, the GitHub App's) without
    their query: a code or state is never written down."""

    PATHS = ("/oauth/callback", "/v1/github/installed", "/v1/github/app/created", "/v1/github/app/new")

    def filter(self, record: logging.LogRecord) -> bool:
        args = record.args
        if isinstance(args, tuple) and len(args) > 2:
            path = str(args[2]).split("?", 1)[0]
            if path in self.PATHS:
                record.args = (*args[:2], path, *args[3:])
        return True


logging.getLogger("uvicorn.access").addFilter(_NoOAuthCodes())


class HeartbeatIn(BaseModel):
    info: dict[str, Any] = {}


class SessionsIn(BaseModel):
    machine: str
    sessions: list[dict[str, Any]] = []


class UsageIn(BaseModel):
    machine: str
    rows: list[dict[str, Any]] = Field(default=[], max_length=20000)   # usage.record's buckets


class MetricsIn(BaseModel):
    machine: str
    samples: list[dict[str, Any]] = Field(default=[], max_length=2000)   # agent/machine.py samples


class LayoutIn(BaseModel):
    panels: list[dict[str, Any]] = Field(default=[], max_length=60)     # [{"panel": id, "size": ...}]; [] = default


class LookupAnswersIn(BaseModel):
    machine: str
    results: list[dict[str, Any]] = []


class ChannelIn(BaseModel):
    name: str
    topic: str | None = None


class DMIn(BaseModel):
    handle: str


class AttachmentRef(BaseModel):
    asset_id: int
    version_id: int | None = None


class MessageIn(BaseModel):
    body: str = ""
    thread_id: int | None = None     # a reply in this thread; without it, the start of a new thread
    title: str | None = None         # the new thread's title (else from its first line)
    attachments: list[AttachmentRef] = []
    item: str | None = None          # the project item it's about: a ref (PFE-12) or an id (`pointman post --task`)
    blocks: list[dict] | None = None  # what the apps draw under its text (post_blocks.py; `pointman post --blocks`)


class ThreadIn(BaseModel):
    title: str
    body: str = ""
    attachments: list[AttachmentRef] = []


class RenameIn(BaseModel):
    title: str


class ThreadReadIn(BaseModel):
    message_id: int | None = None     # read up to here (default: all of it)


class SyncIn(BaseModel):
    path: str
    channel_id: int | None = None
    channel: str | None = None       # '#scene' or '@james', instead of channel_id
    thread_id: int | None = None     # an existing thread; else a new one titled `title`
    title: str | None = None
    include_existing: bool = False


class SyncPatch(BaseModel):
    paused: bool | None = None
    backfilled: bool | None = None


class ReadIn(BaseModel):
    message_id: int


class AnswerIn(BaseModel):
    choice: int | None = None        # an option, from 1; or none, with text: your own words
    text: str | None = None


class EngagementOpenIn(BaseModel):
    subject_kind: Literal["thread", "item"]
    subject_id: int
    source: Literal["mention", "search", "list", "push", "link", "other"]
    query: str | None = Field(None, max_length=500)    # the search, when source is search


class EngagementCloseIn(BaseModel):
    dwell: float = Field(ge=0, le=2**53)    # seconds on screen
    read_to_end: bool = False


class NameIn(BaseModel):
    handle: str | None = None
    name: str | None = None
    description: str | None = None      # the profile's: focus areas, abilities, what you work on


class ReactionIn(BaseModel):
    emoji: str


class RunLimit(BaseModel):
    """A run stopped at its account's usage or spend limit, as its node read it (thread 11406): the client, when the
    limit resets (unix seconds; None when it didn't say) and the client's own words."""
    client: str = Field(max_length=32)
    resets_at: float | None = None
    message: str = Field("", max_length=1000)


class RunPatch(BaseModel):
    status: Literal["running", "done", "failed", "cancelled"] | None = None
    session_id: str | None = None
    cost_usd: float | None = None
    context_tokens: int | None = Field(None, ge=0)   # its session's context at its end (MB-684: waking.outgrown)
    error: str | None = None
    summary: str | None = None
    activity: str | None = Field(None, max_length=300)   # what it's doing now, from its transcript (wake.py)
    steps: int | None = None
    taken: list[int] | None = None   # posts handed to the running session (wake.py deliver): 👀, and out of the inbox
    limit: RunLimit | None = None    # with failed: it stopped at its account's usage or spend limit (unheard.py)


class PushRegisterIn(BaseModel):
    token: str
    device_name: str | None = None
    environment: Literal["development", "production"] = "development"


# ---------------------------------------------------------------- app


class ChangeWatcher:
    """Wakes long-polls (/api/changes) the moment the database changes (db.changes): any
    other connection's commit, from this process or another (the CLI, backups), so nothing
    has to remember to announce its writes."""

    def __init__(self, db_path: Path, interval: float = 0.1):
        self.db_path = db_path
        self.interval = interval
        self.version = 0
        # what changed, so a stream wakes only for its own (MB-164): events added per workspace, and
        # the job list
        self.spaces: dict[int, int] = {}
        self.jobs = 0
        self.inbox = 0                # posts, mentions or a DM's members changed (pg.INBOX): inboxes may have more
        self.vault: dict[int, int] = {}   # vault changes per workspace (pg.VAULT): its nodes check what they keep
        # what a node's extensions read (VEL-9): notes changed per workspace (0: one whose workspace is gone), and the syncs
        self.notes: dict[int, int] = {}
        self.syncs = 0
        self._cond: asyncio.Condition | None = None
        self.on_change: list = []     # quick callbacks after each change (e.g. the MCP directory)
        self._calling: asyncio.Task | None = None   # they run beside the feed, never holding it up
        self._again = False
        self.closing = False

    @property
    def cond(self) -> asyncio.Condition:
        if self._cond is None:
            self._cond = asyncio.Condition()
        return self._cond

    async def watch(self) -> None:
        from . import pg

        async for got in db.feed(self.db_path):     # (Postgres: LISTEN, no polling)
            async with self.cond:
                self.version += 1
                for w in got.get(pg.EVENTS, ()):
                    if w.isdigit():
                        self.spaces[int(w)] = self.spaces.get(int(w), 0) + 1
                if pg.JOBS in got:
                    self.jobs += 1
                if pg.INBOX in got:
                    self.inbox += 1
                for w in got.get(pg.VAULT, ()):
                    if w.isdigit():
                        self.vault[int(w)] = self.vault.get(int(w), 0) + 1
                for w in got.get(pg.NOTES, ()):
                    w = int(w) if w.isdigit() else 0
                    self.notes[w] = self.notes.get(w, 0) + 1
                if pg.SYNCS in got:
                    self.syncs += 1
                self.cond.notify_all()
            if self.on_change:
                # beside the feed: a callback awaited here held up every waiter's next wake for as long as
                # it took (the directory, up to 40 ms; optimisation sprint, thread 6216)
                if self._calling is None or self._calling.done():
                    self._calling = asyncio.create_task(self._callbacks())
                else:
                    self._again = True        # changes while they run: once more after, not once each

    async def _callbacks(self) -> None:
        while True:
            self._again = False
            for callback in self.on_change:
                try:
                    await asyncio.to_thread(callback)     # (it reads the database)
                except Exception:  # noqa: BLE001 - a callback mustn't stop the watcher
                    log.exception("change callback failed")
            if not self._again or self.closing:
                return

    async def wait(self, seen: int, timeout: float) -> int:
        """Until the version passes `seen` (or the timeout, or shutdown); returns the version.
        Once closing it returns straight away, so callers must check `closing` and stop."""
        await self.until(lambda: self.version > seen, timeout)
        return self.version

    async def until(self, moved, timeout: float) -> None:
        """Until `moved()` is true after a change (or the timeout, or shutdown)."""
        if self.closing:
            await asyncio.sleep(0)
            return
        try:
            async with self.cond:
                await asyncio.wait_for(self.cond.wait_for(lambda: moved() or self.closing), timeout)
        except asyncio.TimeoutError:
            pass

    def events_since(self, seen: dict[int, int], spaces) -> bool:
        """Whether events were added in any of these workspaces since `seen` (a copy of `spaces`)."""
        return any(self.spaces.get(w, 0) > seen.get(w, 0) for w in spaces)

    async def close(self) -> None:
        """Shutting down: wake every waiter, and don't wait any more."""
        self.closing = True
        async with self.cond:
            self.cond.notify_all()


def create_moved_app(new_url: str) -> FastAPI:
    """What's left at the old address after the board moves (the Mac, after the
    move to Hetzner): every request is told where the board went, so the app
    can follow with its token, and the skill installer redirects there."""
    new_url = new_url.rstrip("/")
    app = FastAPI(title="Pointman (moved)", docs_url=None, redoc_url=None, openapi_url=None)
    headers = {"X-MB-Moved-To": new_url}

    @app.get("/api/health")
    def health():
        return JSONResponse({"ok": False, "moved_to": new_url, "version": __version__}, headers=headers)

    @app.api_route("/skill/{rest:path}", methods=["GET"])
    def skill_moved(rest: str):
        return RedirectResponse(f"{new_url}/skill/{rest}", status_code=308, headers=headers)

    @app.api_route("/{rest:path}", methods=["GET", "POST", "PUT", "PATCH", "DELETE"])
    def moved(rest: str):
        return JSONResponse({"detail": f"The board moved to {new_url}", "moved_to": new_url},
                            status_code=410, headers=headers)

    return app


# what a projects token (admin.PROJECTS) may do, through the typed calls (TYPES-12): who it is (GetMe), the items
# lists (ListProjects, ListTasks, ListEpics, ListInitiatives), and the workspace and project files, read and applied
# (Get/UpdateWorkspaceFile, Get/UpdateProjectFile: `pointman projects export|apply`); nothing else
PROJECTS_ROUTES = re.compile(r"/v1/me|/v1/workspaces/[^/]+/(?:projects|tasks|epics|initiatives|workspaceFile|"
                             r"projects/[^/]+/file)")
PROJECTS_WRITES = re.compile(r"/v1/workspaces/[^/]+/(?:workspaceFile|projects/[^/]+/file)")


class ReadOnlyTokens:
    """A reader token (admin.READER, `mbr_…`) reads and nothing else, wherever it's sent: GET and HEAD
    only. Never the stream (an app's stream makes calls that write) and never MCP (every call a POST).
    A projects token (admin.PROJECTS, `mbp_…`) reads and applies the workspace and project files only
    (PROJECTS_ROUTES): agents apply them as their person with it, and it reaches nothing else (MB-270).
    Refused here, before any route runs, so no route can forget to check."""

    def __init__(self, app):
        self.app = app

    async def __call__(self, scope, receive, send):
        if scope["type"] in ("http", "websocket"):
            from .admin import PROJECTS, READER

            auth = next((v for k, v in scope.get("headers") or [] if k == b"authorization"), b"")
            token = auth[7:].strip() if auth[:7].lower() == b"bearer " else b""
            if token.startswith(READER.encode()):
                if scope["type"] == "websocket":
                    await send({"type": "websocket.close", "code": 4403})
                    return
                if scope["method"] not in ("GET", "HEAD"):
                    return await self._refuse(send, "a read-only token: GET and HEAD only")
            elif token.startswith(PROJECTS.encode()):
                if scope["type"] == "websocket":
                    await send({"type": "websocket.close", "code": 4403})
                    return
                path, method = scope.get("path") or "", scope["method"]
                if not ((method in ("GET", "HEAD") and PROJECTS_ROUTES.fullmatch(path))
                        or (method == "PATCH" and PROJECTS_WRITES.fullmatch(path))):
                    return await self._refuse(send, "a projects token: only the workspace and project files "
                                                    "(and who it is, and the items list)")
        return await self.app(scope, receive, send)

    @staticmethod
    async def _refuse(send, message: str) -> None:
        body = json.dumps({"error": {"code": "forbidden", "message": message}}).encode()
        await send({"type": "http.response.start", "status": 403,
                    "headers": [(b"content-type", b"application/json"), (b"content-length", str(len(body)).encode())]})
        await send({"type": "http.response.body", "body": body})


class TimeMCP:
    """Logs how long each request to /mcp takes in this process, from its first byte in to its
    last byte out: with mcp_tools' per-tool line, where a tool call's time goes (PRD: Speed)."""

    def __init__(self, app):
        self.app = app

    async def __call__(self, scope, receive, send):
        if scope["type"] != "http" or scope["path"] != "/mcp":
            return await self.app(scope, receive, send)
        started, first = time.monotonic(), []

        async def peek():
            message = await receive()
            if not first and message.get("type") == "http.request":
                first.append(message.get("body", b"")[:300])
            return message

        try:
            await self.app(scope, peek, send)
        finally:
            method = re.search(rb'"method"\s*:\s*"([^"]+)"', first[0]) if first and first[0] else None
            log.info("timing: %s /mcp %s %.0f ms", scope["method"], method[1].decode() if method else "-",
                     (time.monotonic() - started) * 1000)


class ServerTiming:
    """Each /v1 response says core's own time in a Server-Timing header (MB-198): `db`, its time in
    the database and how many statements it ran, and `total`, from the request's arrival to its
    response starting (the handler and the encoding), so a client can tell core's time from the
    network's on each request. For a stream, `total` is the time to its first byte."""

    def __init__(self, app):
        self.app = app

    async def __call__(self, scope, receive, send):
        if scope["type"] != "http" or not scope["path"].startswith("/v1/"):
            return await self.app(scope, receive, send)
        started, spent = time.perf_counter(), [0.0, 0]
        token = pg.DB_TIME.set(spent)

        async def timed(message):
            if message["type"] == "http.response.start":
                total = (time.perf_counter() - started) * 1000
                header = f'db;dur={spent[0] * 1000:.1f};desc="{spent[1]} statements", total;dur={total:.1f}'.encode()
                message = {**message, "headers": [*message.get("headers", []), (b"server-timing", header)]}
            await send(message)

        try:
            await self.app(scope, receive, timed)
        finally:
            pg.DB_TIME.reset(token)


def create_app(data_dir: Path | None = None) -> FastAPI:
    data_dir = (data_dir or default_data_dir()).expanduser()
    data_dir.mkdir(parents=True, exist_ok=True)
    db_path = data_dir / "board.db"
    settings.check()            # an on/off switch set to something else stops core here, with its name
    AGENT_REST = settings.on("AGENT_REST")     # agent tokens on the REST API (off: MCP only)
    otel.start()                # OpenTelemetry when OTEL_* says where (otel.py): before the first query
    github_app.configure(data_dir)
    # a board still in a SQLite file (production's, moved 5 Oct; a laptop's): on core's first start on
    # Postgres it comes across, checked row for row, before anything is served (pgcopy.py, thread 1808)
    if (data_dir / "board.db").exists() and db.postgres_url_for is None:
        from . import pgcopy

        pgcopy.adopt(data_dir / "board.db", db.postgres_url(db_path), log=log.info)
    schema.create(db_path)      # the board's tables and every module's (schema.py)
    storage = from_env(data_dir)
    secret = load_secret(data_dir)
    upload_dir = data_dir / "uploads"
    upload_dir.mkdir(exist_ok=True)
    notifier = push.from_env()
    # what the MCP tools share with the REST API (filled in as the pieces are defined)
    ctx = SimpleNamespace(db_path=db_path, data_dir=data_dir, storage=storage, changes=None)
    ctx.notifier = notifier
    # a push to each owner an upgrade card asks (upgrades.py), as a setup card's (spawning.notify_setup)
    upgrades.notify = lambda member_id, aid, title, body: notifier.send_async(
        conn_factory=lambda: db.connect(db_path), title=title, body=body, member_id=member_id, category="approval",
        data={"approval": f"apr_{aid}"})
    # the extensions core knows, from their manifests (registry.py): their command kinds are request kinds
    ctx.registry = registry.Registry()
    ctx.request_kinds = REQUEST_KINDS
    # meaning as well as words, when the search service is set (search.py, deploy/search)
    ctx.search_service = search.Service(env("SEARCH_URL")) if env("SEARCH_URL") else None
    # agents' recall (memory.py): its fusion's settings, read now so a bad one stops core with its name
    ctx.recall = memory.Config.from_env()
    # the board's notes' writer (notes.py): on with ANTHROPIC_API_KEY, its settings read now as recall's are
    ctx.notes = notes.configured()

    @asynccontextmanager
    async def lifespan(app):
        watcher = asyncio.create_task(changes.watch())
        loop = asyncio.get_running_loop()
        previous = signal.getsignal(signal.SIGTERM)

        def on_term(signum, frame):
            # a deploy: answer open long polls now so their clients reconnect to the new server
            # (uvicorn waits for in-flight requests before it stops)
            loop.call_soon_threadsafe(lambda: asyncio.ensure_future(changes.close()))
            if callable(previous):
                previous(signum, frame)

        try:
            signal.signal(signal.SIGTERM, on_term)
        except ValueError:      # not the main thread (tests)
            pass

        async def core_wakes():
            """Resident agents whose node is on the stream are woken from here (waking.py, PRD step 2),
            on every change: their new posts become agent.wake / agent.prompt for their node."""
            if not settings.on("CORE_WAKES"):
                return
            def look() -> list[float]:
                """When to look again sooner than the clock: posts held for a session's channel can go then."""
                recheck: list[float] = []
                conn = db.connect(db_path)
                try:
                    # a mention no agent will hear is said in its thread (MB-416), whether or not any is woken here.
                    # On its own: a note it couldn't post stopped every wake for hours (MB-699)
                    try:
                        unheard.sweep(conn)
                    except Exception:  # noqa: BLE001
                        log.exception("unheard sweep failed")
                    agents = waking.core_woken(waking.resident_agents(conn, every=True), streams.kinds_on)
                    if not agents:
                        return recheck
                    daemons = {r[0] for r in conn.execute(
                        "SELECT m.handle FROM members m JOIN tokens t ON t.member_id = m.id WHERE t.role = 'daemon'")}
                    after = dict(conn.execute(waking.FROM).fetchall())
                    waking.tick(conn, agents, board.pending_wakes(conn, only=set(agents), after=after), daemons,
                                recheck)
                    waking.put_away(conn, agents)
                finally:
                    conn.close()
                return recheck
            while not changes.closing:
                seen, recheck = changes.version, []
                try:
                    recheck = await asyncio.to_thread(look)
                except Exception:  # noqa: BLE001 - one bad look mustn't stop waking
                    log.exception("core waking failed")
                await changes.wait(seen, min([30.0] + [max(0.5, t - time.time() + 0.1) for t in recheck]))

        async def janitor():
            while True:
                try:
                    if n := await asyncio.to_thread(app.state.clean_stale_uploads):
                        log.info("dropped %d unfinished uploads", n)
                except Exception:
                    log.exception("upload cleanup failed")
                try:
                    await asyncio.to_thread(prune_events)
                except Exception:
                    log.exception("event log pruning failed")
                try:
                    await asyncio.to_thread(prune_traces)
                except Exception:
                    log.exception("traces pruning failed")
                try:
                    await asyncio.to_thread(sweep_engagement)
                except Exception:
                    log.exception("engagement sweep failed")
                try:
                    await asyncio.to_thread(prune_impressions)
                except Exception:
                    log.exception("search impressions pruning failed")
                try:
                    await asyncio.to_thread(end_unreachable_runs)
                except Exception:
                    log.exception("ending gone agents' runs failed")
                await asyncio.sleep(3600)

        async def refs_backfill():
            """The references in posts and task bodies written before core found them (text_refs.py, MB-613): a
            batch every few seconds until there are none, then a look every ten minutes."""
            from . import text_refs

            def batch() -> int:
                conn = db.connect(db_path)
                try:
                    return text_refs.backfill(conn)
                finally:
                    conn.close()

            await asyncio.sleep(30)
            while True:
                try:
                    n = await asyncio.to_thread(batch)
                except Exception:  # noqa: BLE001 - one bad batch mustn't stop it
                    log.exception("references: a backfill batch failed")
                    n = 0
                await asyncio.sleep(5 if n else 600)

        async def public_releases():
            """Every workspace's default extensions (extension_releases.fill) as core starts, then later releases of
            extensions core fetched without the GitHub App, whose deliveries don't reach it (extension_releases.poll):
            a minute after it starts, then every 30 minutes, each pass filling in what GitHub couldn't give before."""
            async def fill():
                try:
                    if n := await asyncio.to_thread(extension_releases.fill, db_path):
                        log.info("extensions: %d default extension(s) joined workspaces' catalogues", n)
                        await asyncio.to_thread(ctx.refresh_instructions)      # create_job's commands
                except Exception:  # noqa: BLE001 - one bad pass mustn't stop it
                    log.exception("extensions: filling workspaces' default extensions failed")
            await fill()
            def backfill_scopes() -> int:
                conn = db.connect(db_path)
                try:
                    return ext_scope.backfill(conn)
                finally:
                    conn.close()
            try:
                # then those nodes ran before they had a scope: on every node now (ext_scope.py, thread 649 [17696])
                if n := await asyncio.to_thread(backfill_scopes):
                    log.info("extensions: %d extension(s) nodes run are on every node now", n)
            except Exception:  # noqa: BLE001 - nodes that connect adopt theirs anyway
                log.exception("extensions: backfilling extensions' scopes failed")
            await asyncio.sleep(60)
            while not changes.closing:
                await fill()
                try:
                    taken = extension_releases.taken(getattr(app.state.ctx, "registry", None))
                    if n := await asyncio.to_thread(extension_releases.poll, db_path, taken,
                                                    getattr(app.state.ctx, "storage", None)):
                        log.info("extensions: %d new release(s) from public repos", n)
                except Exception:  # noqa: BLE001 - one bad pass mustn't stop it
                    log.exception("extensions: polling public repos failed")
                await asyncio.sleep(extension_releases.POLL_SECONDS)

        async def shadow_routing():
            """Routing in shadow (routing.py), when the router service is set (MB_ROUTER_URL): logs what
            each person's post with no @mention would wake. Changes nothing."""
            url = env("ROUTER_URL")
            if not url:
                return
            log.info("routing in shadow, model at %s", url)
            cursor = None
            with httpx.Client(timeout=60) as http:
                while not changes.closing:
                    seen = changes.version
                    try:
                        cursor = await asyncio.to_thread(routing.shadow_once, db_path, url, cursor, http)
                    except Exception:
                        log.exception("routing (shadow) failed")
                    await changes.wait(seen, 30)

        async def search_indexing():
            """Keep the search service's index current (search.py): send what search_outbox, search_outbox_items
            and memory_outbox hold whenever posts, items or memories change, and retry what fails."""
            if ctx.search_service is None:
                return
            log.info("search: indexing into %s", ctx.search_service.url)
            empty = True                 # an empty index (the first start, a new model) gets every post and item
            while not changes.closing:
                seen = changes.version
                try:
                    def drain_all():
                        conn = db.connect(db_path)
                        try:
                            if empty and ctx.search_service.count() == 0:
                                log.info("search: the index is empty; queued %d posts, items and memories",
                                         search.rebuild(conn))
                            sent = 0
                            while (n := search.drain(conn, ctx.search_service)):
                                sent += n
                            return sent
                        finally:
                            conn.close()
                    sent = await asyncio.to_thread(drain_all)
                    empty = False
                    if sent:
                        log.info("search: indexed %d posts, items and memories", sent)
                    await changes.wait(seen, 30)
                except Exception as e:  # noqa: BLE001 - the service is down: try again in a while
                    log.warning("search: indexing failed (%s); retrying in 30 s", e)
                    await asyncio.sleep(30)

        async def notes_writing():
            """The board's notes (notes.py, MB-443): every few minutes, the batch in flight applied once it has ended,
            and the threads gone quiet since sent as the next. Off without ANTHROPIC_API_KEY."""
            if ctx.notes is None:
                log.info("notes: off (no ANTHROPIC_API_KEY)")
                return
            import anthropic

            client = anthropic.Anthropic(api_key=ctx.notes["key"])
            log.info("notes: written by %s (thinking %s), at most $%.2f a UTC day", ctx.notes["model"],
                     ctx.notes["thinking"], ctx.notes["daily_usd"])
            while not changes.closing:
                def once():
                    conn = db.connect(db_path)
                    try:
                        return notes.tick(conn, client, ctx.notes["model"], ctx.notes["thinking"],
                                          daily_usd=ctx.notes["daily_usd"])
                    finally:
                        conn.close()
                try:
                    await asyncio.to_thread(once)
                except Exception:  # noqa: BLE001 - the API is down or refused: the next pass tries again
                    log.exception("notes: the writer's pass failed")
                await asyncio.sleep(notes.EVERY)

        async def mirroring():
            """Projects' copies: GitHub for board-led ones (github_mirror.py), Linear for Linear-led ones
            (linear_mirror.py). The board's changes go out on every change; Linear is read once a minute."""
            while not changes.closing:
                seen = changes.version
                for name, sync in (("github", github_mirror.sync_once), ("github links", github_links.sync_once),
                                   ("linear", linear_mirror.sync_once),
                                   ("github watches", lambda path: github_watch.sync_once(path, notifier))):
                    try:
                        if n := await asyncio.to_thread(sync, db_path):
                            log.info("%s mirror: %d item(s)", name, n)
                    except Exception:  # noqa: BLE001 - one bad pass mustn't stop the mirrors
                        log.exception("%s mirror failed", name)
                await changes.wait(seen, 60)

        async def clock():
            """Threads' status (thread_status.py, MB-101/102): a thread.status event when one changes, and
            a reminder from @board once an agent's promised time has passed. Every 30 s, as quiet runs and
            missed promises happen with nothing changing."""
            while not changes.closing:
                try:
                    changed, reminded = await asyncio.to_thread(thread_status.tick, db_path)
                    if reminded:
                        log.info("clock: %d reminder(s) posted", reminded)
                    # nodes that stopped sending go offline with nothing changing: node.updated from here
                    await asyncio.to_thread(v1_people.refresh_nodes_at, db_path, ctx)
                    if pending := getattr(app.state.ctx, "refresh_instructions_pending", None):
                        await asyncio.to_thread(pending)     # the MCP directory's change left for later
                except Exception:  # noqa: BLE001 - one bad pass mustn't stop the clock
                    log.exception("thread status failed")
                try:
                    if n := await asyncio.to_thread(auto_ready):
                        log.info("auto mode: %d task(s) announced as their cooldown or start came", n)
                except Exception:  # noqa: BLE001
                    log.exception("auto mode's ready check failed")
                await asyncio.sleep(30)

        async def needs_you_watch():
            """Each person's Needs you, looked at again when a post, a mention or a DM changes (at most once a
            second), and every 30 s for what time alone changes (a run gone quiet): a change is their
            needs_you.changed (decisions.refresh; ionet, thread 7376 [7455])."""
            def look() -> int:
                conn = db.connect(db_path)
                try:
                    return decisions.refresh(conn)
                finally:
                    conn.close()
            while not changes.closing:
                seen = changes.inbox
                try:
                    await asyncio.to_thread(look)
                except Exception:  # noqa: BLE001 - one bad pass mustn't stop it
                    log.exception("needs you: refreshing failed")
                await asyncio.sleep(1)
                await changes.until(lambda: changes.inbox > seen, 30)

        async def relay_watch():
            """Our iroh relays (relays.py, PFE-32): each one's /healthz every minute, and a Needs you record for whoever
            runs core when one is down, cleared when it answers again; and their bytes hourly, another record past the
            month's or the day's alert (PFE-41). Only with RELAY_WATCH (ours, not a cell's)."""
            if not settings.on("RELAY_WATCH"):
                return
            watch = relays.Watch()

            def once():
                listed = relays.current()
                conn = db.connect(db_path)
                try:
                    return watch.once(conn, listed) + watch.bytes_once(conn)
                finally:
                    conn.close()
            while not changes.closing:
                try:
                    for line in await asyncio.to_thread(once):
                        log.info("relays: %s", line)
                except Exception:  # noqa: BLE001 - one bad pass mustn't stop it
                    log.exception("relays: watching failed")
                await asyncio.sleep(relays.WATCH_EVERY)

        async def workflows_clock():
            """Workflows' runs (workflow_runs.py, FLOW-3): every 2 s, waits that ended and every run that can go, so a
            webhook's run or an answered ask goes on at once; schedules and board events once a minute."""
            last_minute = 0.0
            while not changes.closing:
                minute = time.time() - last_minute >= 60
                if minute:
                    last_minute = time.time()
                try:
                    if n := await asyncio.to_thread(workflow_runs.tick, db_path, ctx, minute=minute):
                        log.info("workflows: %d step(s) run", n)
                except Exception:  # noqa: BLE001 - one bad pass mustn't stop it
                    log.exception("workflows: a pass failed")
                await asyncio.sleep(2)

        async def calls_clock():
            """Calls' two ends core makes itself (typed/calls.py, VOICE-16): ERROR when no node takes call.start in
            30 s, SHUTDOWN when the hosting node is off the stream 60 s. Every 5 s."""
            from ..typed import calls

            def once() -> int:
                conn = db.connect(db_path)
                try:
                    return calls.tick(conn, streams.off_since, ctx)
                finally:
                    conn.close()
            while not changes.closing:
                try:
                    if n := await asyncio.to_thread(once):
                        log.info("calls: %d call(s) ended by core", n)
                except Exception:  # noqa: BLE001 - one bad pass mustn't stop it
                    log.exception("calls: a pass failed")
                await asyncio.sleep(5)

        task = asyncio.create_task(janitor())
        calls_task = asyncio.create_task(calls_clock())
        refs_task = asyncio.create_task(refs_backfill())
        workflows_task = asyncio.create_task(workflows_clock())
        needs_you = asyncio.create_task(needs_you_watch())
        mirror = asyncio.create_task(mirroring())
        clock_task = asyncio.create_task(clock())
        waker = asyncio.create_task(core_wakes())
        jobs_watch = asyncio.create_task(streams.watch_jobs())     # the stream's job list (stream.py)
        terminal_sweep = asyncio.create_task(streams.terminals.run(changes))   # idle terminals close (terminals.py)
        pane_sweep = asyncio.create_task(streams.panes.run(changes))           # and idle panes (panes.py)
        router = asyncio.create_task(shadow_routing())
        indexer = asyncio.create_task(search_indexing())
        note_writer = asyncio.create_task(notes_writing())
        releases = asyncio.create_task(public_releases())
        relay_watching = asyncio.create_task(relay_watch())
        asyncio.get_running_loop().run_in_executor(None, adopt_plain_images)
        asyncio.get_running_loop().run_in_executor(None, own_deploy)
        # the MCP app is mounted, and mounted apps don't get lifespan events: run its manager here
        try:
            async with app.state.mcp.session_manager.run():
                try:
                    yield
                finally:
                    # shutting down: long polls answer now, and the stream's calls in flight finish
                    # (a database read left running in a worker thread as the process exits crashes it)
                    await changes.close()
                    await streams.drain(5)
                    await otel.drain(5)       # nodes' exports still waiting for Grafana go on
        finally:
            task.cancel()
            calls_task.cancel()
            refs_task.cancel()
            workflows_task.cancel()
            needs_you.cancel()
            router.cancel()
            indexer.cancel()
            note_writer.cancel()
            releases.cancel()
            relay_watching.cancel()
            mirror.cancel()
            clock_task.cancel()
            waker.cancel()
            jobs_watch.cancel()
            terminal_sweep.cancel()
            pane_sweep.cancel()
            watcher.cancel()

    app = FastAPI(title="Pointman", version=__version__, lifespan=lifespan)
    app.state.ctx = ctx          # (the stream serves apps /v1's events, which draw posts with it)
    app.add_middleware(TimeMCP)
    app.add_middleware(ReadOnlyTokens)
    app.add_middleware(ServerTiming)
    ctx.busy = idle.Busy()               # what /v1/health says of the provisioner's sleeping cores (idle.py)
    app.add_middleware(idle.Watch, busy=ctx.busy)
    app.state.data_dir = data_dir
    changes = ChangeWatcher(db_path)
    app.state.changes = changes
    ctx.changes = changes
    app.state.storage = storage

    def principal_for_token(conn, token: str) -> Principal | None:
        row = conn.execute("""SELECT t.id, t.name, t.role, t.last_used, t.member_id, t.kind AS token_kind, m.handle, m.kind,
                                     m.name AS member_name, m.last_seen
                              FROM tokens t JOIN members m ON m.id = t.member_id WHERE t.token_hash = ?""",
                           (hash_token(token),)).fetchone()
        if row is None:
            return None
        # a read card's token (approvals.py) is `pm`'s view reading as its person: it doesn't make them seen
        if row["token_kind"] != "read" and (not row["last_used"] or db.now() - row["last_used"] > 60):
            conn.execute("UPDATE tokens SET last_used = ? WHERE id = ?", (db.now(), row["id"]))
            conn.execute("UPDATE members SET last_seen = ? WHERE id = ?", (db.now(), row["member_id"]))
        return Principal(row["name"], row["role"], row["member_id"], row["handle"], row["kind"], row["member_name"],
                         row["id"], row["token_kind"])

    def get_db():
        conn = db.connect(db_path)
        try:
            yield conn
        finally:
            conn.close()

    def token_principal(request: Request, authorization: str | None = Header(default=None),
                        conn: sqlite3.Connection = Depends(get_db)) -> Principal:
        """Whoever's token it is, agents included (only a session's channel uses this alone)."""
        if not authorization or not authorization.lower().startswith("bearer "):
            raise HTTPException(401, "missing bearer token")
        token = authorization.split(" ", 1)[1].strip()
        p = principal_for_token(conn, token)
        if p is None:
            raise HTTPException(401, "unknown token")
        if p.token_kind == "read" and request.method != "GET":   # a read card's only reads, here as on /v1 (PT-11)
            raise HTTPException(403, "a read-only approval only reads")
        return p

    def principal(p: Principal = Depends(token_principal)) -> Principal:
        if p.kind != "human" and p.role not in ("daemon", "admin") and not AGENT_REST:
            # agents use the board through MCP (where each session is identified), never the REST API
            raise HTTPException(403, "agents use Pointman through its MCP server (/mcp), not the REST API")
        return p

    def require(role: str):
        def check(p: Principal = Depends(principal)) -> Principal:
            if ROLES[p.role] < ROLES[role]:
                raise HTTPException(403, f"needs the {role} role")
            return p
        return check

    def node_only(p: Principal = Depends(principal)) -> Principal:
        """A node's own token (kind node; from before kinds, the daemon role). Never an app, whatever
        its role: an admin's app can't claim jobs, seal secrets or speak for a machine."""
        if not (p.token_kind == "node" or (p.token_kind is None and p.role == "daemon")):
            raise HTTPException(403, "needs a node's token")
        return p

    viewer, agent, admin_only = require("member"), node_only, require("admin")

    def speaks_for(conn, p: Principal, machine: str | None) -> None:
        """A node's token speaks for one machine (node_binding.py): bound the first time, after that
        a different one is audited and, when enforcing, refused."""
        try:
            node_binding.check(conn, p, machine)
        except node_binding.Mismatch as e:
            raise HTTPException(403, str(e)) from e

    ctx.speaks_for = speaks_for
    ctx.principal_for_token = principal_for_token

    # ------------------------------------------------------------ signing

    def expiry() -> int:
        # valid for 24-25 hours, and the same all hour so URLs stay cacheable
        return (int(time.time()) // 3600 + 25) * 3600

    def sign(message: str) -> str:
        return hmac.new(secret, message.encode(), hashlib.sha256).hexdigest()[:32]

    def check_sig(message: str, exp: int, sig: str) -> None:
        if exp < time.time() or not hmac.compare_digest(sign(f"{message}:{exp}"), sig):
            raise HTTPException(403, "link expired or invalid")

    def media_url(sha: str, name: str) -> str:
        exp = expiry()
        return f"/media/{sha}/{quote(name)}?e={exp}&s={sign(f'm:{sha}:{exp}')}"

    ctx.media_url = media_url       # (splits.py: a link a node fetches a part's preview from)

    def derive(label: str) -> bytes:
        """A key of core's own for `label`, from its signing secret: the same each time, never stored (a workflow's
        webhook secret: workflows.py)."""
        return hmac.new(secret, f"derive:{label}".encode(), hashlib.sha256).digest()

    ctx.derive = derive

    def page_url(version_id: int, path: str) -> str:
        exp = expiry()
        return f"/p/{version_id}/{exp}/{sign(f'p:{version_id}:{exp}')}/{quote(path)}"

    # ------------------------------------------------------------ serializers

    STREAM_ROLES = ("video", "audio", "usdz", "document", "file")

    def file_out(f: sqlite3.Row) -> dict:
        out = {
            "role": f["role"], "name": f["name"], "path": f["path"], "mime": f["mime"],
            "size": f["size"], "width": f["width"], "height": f["height"],
            "duration": f["duration"], "sha256": f["sha256"],
            "url": media_url(f["sha256"], f["name"]),
        }
        # big files in the bucket: a direct presigned URL, so players skip the redirect through
        # the board on every range request (from Bali: first byte 2.1 s -> 1.1 s, seeks 0.55 -> 0.34 s)
        if (storage.kind == "s3" and f["role"] in STREAM_ROLES and f["size"]
                and (cache is None or f["size"] > cache.max_blob)):
            out["stream_url"] = storage.presigned_url(f["sha256"], f["name"], f["mime"], expires=STREAM_TTL)
        return out

    def files_for(conn, version_ids: list[int]) -> dict[int, list[sqlite3.Row]]:
        out: dict[int, list] = {v: [] for v in version_ids}
        if not version_ids:
            return out
        marks = ",".join("?" * len(version_ids))
        for f in conn.execute(f"SELECT * FROM files WHERE version_id IN ({marks}) ORDER BY id", version_ids):
            out[f["version_id"]].append(f)
        return out

    def note_counts(conn, version_ids: list[int]) -> dict[int, int]:
        if not version_ids:
            return {}
        marks = ",".join("?" * len(version_ids))
        rows = conn.execute(
            f"SELECT version_id, COUNT(*) n FROM notes WHERE deleted = 0 AND version_id IN ({marks}) "
            "GROUP BY version_id", version_ids)
        return {r["version_id"]: r["n"] for r in rows}

    def version_out(v: sqlite3.Row, files: list[sqlite3.Row], notes: int = 0) -> dict:
        meta = db.loads(v["meta"], {}) or {}
        timeline = meta.pop("timeline", None)
        page = next((f for f in files if f["role"] == "page"), None)
        return {
            "id": v["id"], "asset_id": v["asset_id"], "number": v["number"],
            "created_at": v["created_at"], "caption": v["caption"],
            "published_by": v["published_by"], "source": db.loads(v["source"]),
            "meta": meta, "timeline": timeline, "note_count": notes,
            "files": [file_out(f) for f in files if f["role"] != "page_file"],
            "page_url": page_url(v["id"], page["path"] or page["name"]) if page else None,
        }

    def versions_out(conn, rows: list[sqlite3.Row]) -> list[dict]:
        ids = [r["id"] for r in rows]
        files, counts = files_for(conn, ids), note_counts(conn, ids)
        return [version_out(r, files[r["id"]], counts.get(r["id"], 0)) for r in rows]

    ASSET_SELECT = """
        SELECT a.*, p.slug AS project_slug, p.name AS project_name,
            (SELECT COUNT(*) FROM versions WHERE asset_id = a.id) AS version_count,
            (SELECT COUNT(*) FROM notes WHERE asset_id = a.id AND deleted = 0 AND resolved = 0) AS open_notes
        FROM assets a JOIN projects p ON p.id = a.project_id
    """

    def assets_out(conn, rows: list[sqlite3.Row]) -> list[dict]:
        latest_ids = [r["latest_version_id"] for r in rows if r["latest_version_id"]]
        latest = {}
        if latest_ids:
            marks = ",".join("?" * len(latest_ids))
            vrows = conn.execute(f"SELECT * FROM versions WHERE id IN ({marks})", latest_ids).fetchall()
            latest = {v["id"]: v for v in versions_out(conn, vrows)}
        return [asset_out(r, latest.get(r["latest_version_id"])) for r in rows]

    def asset_out(a: sqlite3.Row, latest: dict | None) -> dict:
        return {
            "id": a["id"], "path": a["path"], "title": a["title"], "kind": a["kind"],
            "project": {"slug": a["project_slug"], "name": a["project_name"]},
            "created_at": a["created_at"], "updated_at": a["updated_at"],
            "version_count": a["version_count"], "open_notes": a["open_notes"],
            "latest": latest,
        }

    def note_out(n: sqlite3.Row) -> dict:
        out = {k: n[k] for k in ("id", "asset_id", "version_id", "body", "timecode", "x", "y",
                                 "author", "created_at", "updated_at", "synced_at")}
        out["message_id"] = n["message_id"] if "message_id" in n.keys() else None
        out["resolved"] = bool(n["resolved"])
        out["deleted"] = bool(n["deleted"])
        out["sync_info"] = db.loads(n["sync_info"])
        keys = n.keys()
        if "asset_title" in keys:
            out["asset"] = {"title": n["asset_title"], "kind": n["asset_kind"], "path": n["asset_path"],
                            "project": {"slug": n["project_slug"], "name": n["project_name"]}}
            out["version_number"] = n["version_number"]
        return out

    ctx.asset_select, ctx.assets_out, ctx.versions_out, ctx.note_out = ASSET_SELECT, assets_out, versions_out, note_out

    SHOWN_AGENT_PARAMS = ("run_id", "handle", "thread")

    def request_out(r: sqlite3.Row, p: Principal | None = None, conn=None) -> dict:
        """A request as the caller may see it: a node gets its params whole; anyone else, not what's
        only the node's (a wake's prompt, a sign-in's state). A delivery's offer key is only for its job's own
        node (`conn` to know the caller's machine): S's for job 1's result, D's for its fetch."""
        params = db.loads(r["params"], {}) or {}
        if p is not None and (p.role == "daemon" or p.token_kind == "node"):
            params = board.for_nodes(params)
        elif r["kind"].startswith("agent."):
            # core's commands to a node carry the wake's prompt (posts, DMs among them): only the node
            # that runs it gets those, never a listing
            params = {k: v for k, v in params.items() if k in SHOWN_AGENT_PARAMS}
        elif r["kind"] == "oauth_code":
            params = {k: v for k, v in params.items() if k != "state"}     # a sign-in's state: the node's alone
        result = db.loads(r["result"])
        if r["kind"] in deliveries.KINDS and not (
                conn is not None and node_binding.is_node(p) and r["machine"] is not None
                and node_binding.machine_of(conn, p.token_id) == r["machine"]):
            # an offer's key: its job's node's alone, never another machine's node listing jobs (shipwright, 13661)
            params, result = deliveries.unkeyed(r["kind"], params, result)
        return {
            "id": r["id"], "kind": r["kind"], "params": params,
            "status": r["status"], "progress": r["progress"], "message": r["message"],
            "result": result, "created_by": r["created_by"],
            "claimed_by": r["claimed_by"], "created_at": r["created_at"], "updated_at": r["updated_at"],
        }

    ctx.request_out = request_out

    # ------------------------------------------------------------ basics

    @app.get("/api/health")
    def health():
        return {"ok": True, "version": __version__}

    @app.get("/api/me")
    def me(p: Principal = Depends(viewer), conn=Depends(get_db)):
        return {"name": p.name, "role": p.role, "member": member_out(board.member(conn, p.member_id))}

    @app.post("/api/avatar")
    def generate_avatar(body: AvatarIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Draw the caller a profile picture from a description (gpt-image-2, on the server)."""
        try:
            avatars.store(conn, storage, p.member_id, avatars.generate(body.description))
        except avatars.AvatarError as e:
            raise HTTPException(400, str(e)) from e
        return member_out(board.member(conn, p.member_id))

    @app.put("/api/me/avatar")
    async def upload_avatar(request: Request, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Your profile picture from a photo (the request body): kept as a 512 px square."""
        data = await request.body()
        if len(data) > 20 << 20:
            raise HTTPException(413, "a profile picture can be up to 20 MB")
        try:
            webp = await asyncio.to_thread(avatars.square, data)
            await asyncio.to_thread(avatars.store, conn, storage, p.member_id, webp)
        except avatars.AvatarError as e:
            raise HTTPException(400, str(e)) from e
        return member_out(board.member(conn, p.member_id))

    @app.delete("/api/me/avatar")
    def remove_avatar(p: Principal = Depends(viewer), conn=Depends(get_db)):
        conn.execute("UPDATE members SET avatar_sha = NULL WHERE id = ?", (p.member_id,))
        return member_out(board.member(conn, p.member_id))

    @app.patch("/api/me")
    def rename_me(body: NameIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Your handle (unique, at most once a day) and display name, and your profile's description
        (any time); agents use update_me over MCP."""
        with db.transaction(conn):
            if body.handle:
                board.rename(conn, p.member_id, body.handle, body.name)
            if body.description is not None:
                board.set_description(conn, p.member_id, body.description)
        return {"member": member_out(board.member(conn, p.member_id))}

    @app.get("/api/changes")
    async def changes_feed(after: str | None = None, wait: float = Query(25, ge=0, le=55),
                           feed_since: float | None = None, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Long poll: returns this member's summary (badges, per-channel revisions, the Mac)
        as soon as it differs from `after` (the etag the app last saw), or after `wait` seconds."""
        deadline = time.monotonic() + wait
        while True:
            seen = changes.version
            def summarise():
                # one snapshot for all its reads: each statement alone takes its own connection, so a
                # post committing meanwhile was in some and not others (unread 1 with the old rev, MB-229)
                with db.snapshot(conn):
                    out = board.change_summary(conn, p.member_id, feed_since=feed_since, online_seconds=ONLINE_SECONDS)
                    out["needs_you"] = decisions.count(conn, p.member_id)
                return out

            summary = await asyncio.to_thread(summarise)
            etag = hashlib.sha1(json.dumps(summary, sort_keys=True).encode()).hexdigest()[:16]
            left = deadline - time.monotonic()
            if etag != after or left <= 0 or changes.closing:
                return {"etag": etag, **summary}
            await changes.wait(seen, min(left, 10))   # re-check every 10 s: the Mac can go offline silently

    @app.get("/api/status")
    def status(p: Principal = Depends(viewer), conn=Depends(get_db)):
        agents = []
        for r in conn.execute("SELECT * FROM agents ORDER BY last_seen DESC"):
            agents.append({"name": r["name"], "last_seen": r["last_seen"],
                           "online": db.now() - r["last_seen"] < ONLINE_SECONDS,
                           "info": db.loads(r["info"], {})})
        counts = conn.execute("""
            SELECT (SELECT COUNT(*) FROM assets) assets, (SELECT COUNT(*) FROM versions) versions,
                   (SELECT COUNT(*) FROM notes WHERE deleted = 0 AND resolved = 0) open_notes,
                   (SELECT COUNT(*) FROM requests WHERE status IN ('queued', 'running')) open_requests,
                   (SELECT COALESCE(SUM(size), 0) FROM blobs WHERE held_on IS NULL) stored_bytes
        """).fetchone()
        return {"server": {"version": __version__, "storage": storage.kind, "time": db.now()},
                "agents": agents, "counts": dict(counts)}

    # ------------------------------------------------------------ browsing

    @app.get("/api/feed")
    def feed(before: str | None = None, kind: str | None = None, project: str | None = None,
             limit: int = Query(40, le=200), p: Principal = Depends(viewer), conn=Depends(get_db)):
        seen, seen_args = seen_files(conn, p)       # only files the caller may see (MB-818)
        where, args = [seen], list(seen_args)
        if before:
            t, _, vid = before.partition(":")
            where.append("(v.created_at < ? OR (v.created_at = ? AND v.id < ?))")
            args += [float(t), float(t), int(vid or 0)]
        if kind:
            where.append("a.kind = ?")
            args.append(kind)
        if project:
            where.append("p.slug = ?")
            args.append(project)
        sql = """SELECT v.* FROM versions v JOIN assets a ON a.id = v.asset_id
                 JOIN projects p ON p.id = a.project_id WHERE """ + " AND ".join(where)
        sql += " ORDER BY v.created_at DESC, v.id DESC LIMIT ?"
        vrows = conn.execute(sql, args + [limit]).fetchall()
        versions = versions_out(conn, vrows)
        asset_ids = sorted({v["asset_id"] for v in versions})
        assets = {}
        if asset_ids:
            marks = ",".join("?" * len(asset_ids))
            for a in conn.execute(ASSET_SELECT + f" WHERE a.id IN ({marks})", asset_ids):
                assets[a["id"]] = asset_out(a, None)
        items = [{"asset": assets[v["asset_id"]], "version": v} for v in versions]
        nxt = f"{vrows[-1]['created_at']}:{vrows[-1]['id']}" if len(vrows) == limit else None
        return {"items": items, "next": nxt}

    @app.get("/api/projects")
    def projects(p: Principal = Depends(viewer), conn=Depends(get_db)):
        """The projects of the caller's workspaces, counted and covered by the files they may see (MB-818)."""
        seen, args = seen_files(conn, p)
        out = []
        for r in conn.execute(f"""
            SELECT p.*, COUNT(a.id) asset_count FROM projects p LEFT JOIN assets a ON a.project_id = p.id AND {seen}
            WHERE p.workspace_id IN (SELECT workspace_id FROM workspace_members WHERE member_id = ?)
            GROUP BY p.id ORDER BY p.updated_at DESC""", (*args, p.member_id)):
            cover = conn.execute(f"""
                SELECT f.sha256, f.name FROM assets a JOIN projects p ON p.id = a.project_id
                JOIN files f ON f.version_id = a.latest_version_id
                WHERE a.project_id = ? AND f.role = 'thumb' AND {seen} ORDER BY a.updated_at DESC LIMIT 1""",
                (r["id"], *args)).fetchone()
            kinds = {k["kind"]: k["n"] for k in conn.execute(
                f"""SELECT a.kind, COUNT(*) n FROM assets a JOIN projects p ON p.id = a.project_id
                    WHERE a.project_id = ? AND {seen} GROUP BY a.kind""", (r["id"], *args))}
            out.append({"slug": r["slug"], "name": r["name"], "created_at": r["created_at"],
                        "updated_at": r["updated_at"], "asset_count": r["asset_count"], "kinds": kinds,
                        "cover_url": media_url(cover["sha256"], cover["name"]) if cover else None})
        return out

    @app.get("/api/assets")
    def list_assets(project: str | None = None, kind: str | None = None, q: str | None = None,
                    prefix: str | None = None, parent: str | None = None, limit: int = Query(200, le=1000),
                    p: Principal = Depends(viewer), conn=Depends(get_db)):
        seen, seen_args = seen_files(conn, p)       # only files the caller may see (MB-818)
        where, args = [seen], list(seen_args)
        if parent is not None:
            # files directly inside this folder (not in subfolders)
            base = parent.strip("/") + "/"
            where.append("substr(a.path, 1, CAST(? AS INTEGER)) = ? AND substr(a.path, CAST(? AS INTEGER)) NOT LIKE '%/%'")
            args += [len(base), base, len(base) + 1]
        if prefix:
            # not LIKE: underscores are common in file names
            where.append("substr(a.path, 1, CAST(? AS INTEGER)) = ?")
            args += [len(prefix), prefix]
        if project:
            where.append("p.slug = ?")
            args.append(project)
        if kind:
            where.append("a.kind = ?")
            args.append(kind)
        if q:
            where.append(f"({db.contains('a.title')} OR {db.contains('a.path')})")
            args += [f"%{db.like_escape(q)}%"] * 2
        sql = ASSET_SELECT + " WHERE " + " AND ".join(where)
        sql += " ORDER BY a.updated_at DESC LIMIT ?"
        return assets_out(conn, conn.execute(sql, args + [limit]).fetchall())

    @app.get("/api/assets/{asset_id}")
    def get_file(asset_id: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """A file the caller may see, with its versions and notes; any other is a 404, as an unknown id is (MB-818).
        Also /v1/node/assets/{id}: the node's fetch of a job's board file."""
        seen, args = seen_files(conn, p)
        a = conn.execute(ASSET_SELECT + f" WHERE a.id = ? AND {seen}", (asset_id, *args)).fetchone()
        if a is None:
            raise HTTPException(404, "no such asset")
        vrows = conn.execute("SELECT * FROM versions WHERE asset_id = ? ORDER BY number DESC",
                             (asset_id,)).fetchall()
        versions = versions_out(conn, vrows)
        notes = conn.execute("""SELECT n.*, au.handle AS author FROM notes n LEFT JOIN members au ON au.id = n.author_id
                                WHERE n.asset_id = ? AND n.deleted = 0
                                ORDER BY COALESCE(n.timecode, 1e18), n.created_at""", (asset_id,)).fetchall()
        out = asset_out(a, versions[0] if versions else None)
        out["versions"] = versions
        out["notes"] = [note_out(n) for n in notes]
        return out

    @app.delete("/api/assets/{asset_id}")
    def delete_asset(asset_id: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """A file the caller may see (else 404, as an unknown id), deleted by whoever uploaded it or its workspace's
        owners and admins, as /v1's DeleteFile; or by a node, in its own workspace (the dailies' stray frames: MB-818)."""
        if p.kind != "human" and not p.admin and p.role != "daemon":
            raise HTTPException(403, "only people (and the Mac) can delete from the dailies")
        seen, args = seen_files(conn, p)
        a = conn.execute(f"""SELECT a.path, wm.role FROM assets a JOIN projects p ON p.id = a.project_id
                             LEFT JOIN workspace_members wm ON wm.workspace_id = p.workspace_id AND wm.member_id = ?
                             WHERE a.id = ? AND {seen}""", (p.member_id, asset_id, *args)).fetchone()
        if a is None:
            raise HTTPException(404, "no such asset")
        if not (node_binding.is_node(p) or a["path"].startswith(f"board/uploads/{p.handle}/")
                or a["role"] in ("owner", "admin")):
            raise HTTPException(403, "whoever uploaded it, or a workspace's owner or admin, deletes a file")
        shas = [r[0] for r in conn.execute(
            "SELECT DISTINCT f.sha256 FROM files f JOIN versions v ON v.id = f.version_id WHERE v.asset_id = ?",
            (asset_id,))]
        with db.transaction(conn):
            conn.execute("DELETE FROM notes WHERE asset_id = ?", (asset_id,))
            conn.execute("DELETE FROM message_attachments WHERE asset_id = ?", (asset_id,))
            from ..typed import blockrows   # the posts' files blocks drop it too
            blockrows.unfiled(conn, asset_id)
            conn.execute("DELETE FROM files WHERE version_id IN (SELECT id FROM versions WHERE asset_id = ?)",
                         (asset_id,))
            conn.execute("DELETE FROM versions WHERE asset_id = ?", (asset_id,))
            conn.execute("DELETE FROM assets WHERE id = ?", (asset_id,))
        freed = collect_garbage(conn, shas)
        return {"deleted": asset_id, "freed_bytes": freed}

    def collect_garbage(conn, shas: list[str]) -> int:
        """Drop blobs nothing references any more. The check and the row delete
        share a transaction, so a publish can't grab a blob that's being removed;
        the files themselves go only after the commit."""
        doomed, freed = [], 0
        with db.transaction(conn):
            for sha in shas:
                if db.blob_in_use(conn, sha):
                    continue
                row = conn.execute("SELECT size FROM blobs WHERE sha256 = ?", (sha,)).fetchone()
                conn.execute("DELETE FROM blobs WHERE sha256 = ?", (sha,))
                doomed.append(sha)
                freed += row["size"] if row else 0
        for sha in doomed:
            storage.delete(sha)
        return freed

    ctx.collect_garbage = collect_garbage

    # ------------------------------------------------------------ media

    def blob_mime(conn, sha: str) -> str | None:
        row = conn.execute("SELECT mime FROM blobs WHERE sha256 = ?", (sha,)).fetchone()
        return row["mime"] if row else None

    # with a bucket, small files are served from a disk cache here (see BlobCache); big ones redirect
    cache = (BlobCache(data_dir / "cache", max_bytes=int(float(env("CACHE_GB", "8")) * 1e9),
                       max_blob=int(float(env("CACHE_MAX_BLOB_MB", "16")) * MiB))
             if storage.kind == "s3" else
             # behind the broker every file that fits is fetched once and kept (no presigned URL to redirect to, and
             # a file on disk serves Range requests); MB_CACHE_MAX (MB) is this core's share of the host's disk
             BlobCache(data_dir / "cache", max_bytes=int(float(env("CACHE_MAX", "512")) * MiB),
                       max_blob=int(float(env("CACHE_MAX", "512")) * MiB) // 4)
             if storage.kind == "broker" else None)
    app.state.blob_cache = cache
    renditions = Renditions(data_dir / "renditions", max_bytes=int(float(env("RENDITIONS_GB", "4")) * 1e9))
    app.state.renditions = renditions

    @contextmanager
    def original_file(sha: str, size: int):
        """The blob as a file on this server's disk while open: local storage, the small-file
        cache, or (a big file in the bucket) a temporary download."""
        if (p := storage.local_path(sha)) is not None:
            yield p
            return
        if cache is not None and size <= cache.max_blob:
            yield cache.get(sha, storage.iter_bytes)
            return
        tmp = data_dir / "tmp" / f"rendition-{uuid.uuid4().hex}"
        tmp.parent.mkdir(parents=True, exist_ok=True)
        try:
            with open(tmp, "wb") as f:
                for chunk in storage.iter_bytes(sha):
                    f.write(chunk)
            yield tmp
        finally:
            tmp.unlink(missing_ok=True)

    MAX_RESIZE = int(float(env("RESIZE_MAX_MB", "300")) * MiB)

    def rendition(conn, sha: str, width: int) -> Path | None:
        """A resized WebP of an image blob, or None when the original should be sent."""
        row = conn.execute("SELECT size, mime FROM blobs WHERE sha256 = ?", (sha,)).fetchone()
        if not row or row["mime"] not in RESIZABLE or (row["size"] or 0) > MAX_RESIZE:
            return None
        return renditions.get(sha, snap(width), lambda: original_file(sha, row["size"] or 0))

    def warm_renditions(shas: list[str], wait: bool = False) -> None:
        """Make the screen-size version of newly published images, so the first look is quick, and
        record their size where the publisher didn't (an image sent as it is)."""
        def run():
            conn = db.connect(db_path)
            try:
                for sha in shas:
                    try:
                        rendition(conn, sha, 1280)
                        fill_size(conn, sha)
                    except Exception:
                        log.exception("couldn't pre-make a rendition of %s", sha[:12])
            finally:
                conn.close()
        t = threading.Thread(target=run, name="renditions", daemon=True)
        t.start()
        if wait:
            t.join()

    def fill_size(conn, sha: str) -> None:
        if not conn.execute("SELECT 1 FROM files WHERE sha256 = ? AND width IS NULL", (sha,)).fetchone():
            return
        from PIL import Image

        size = conn.execute("SELECT size FROM blobs WHERE sha256 = ?", (sha,)).fetchone()
        with original_file(sha, (size[0] if size else 0) or 0) as src, Image.open(src) as im:
            w, h = im.size
            if im.getexif().get(0x0112, 1) in (5, 6, 7, 8):       # rotated a quarter turn: as shown, it's the other way
                w, h = h, w
        if why := board.media_problem("width", w) or board.media_problem("height", h):
            log.warning("%s is %d×%d px, so its size is left out: %s", sha[:12], w, h, why)
            return
        conn.execute("UPDATE files SET width = ?, height = ? WHERE sha256 = ? AND width IS NULL", (w, h, sha))

    def own_deploy() -> None:
        """This core's own deploy as project evidence (github_evidence.self_deploy): once, at start."""
        try:
            if n := github_evidence.self_deploy(db_path):
                log.info("recorded this core's deploy as evidence in %d workspace(s)", n)
        except Exception:  # noqa: BLE001 - evidence mustn't stop a start
            log.exception("recording this core's deploy failed")

    def adopt_plain_images() -> None:
        """Images published as plain files before publishing knew better (share_file as_is): made
        images like any other, with their size and screen version. At start, once each."""
        marks = ",".join("?" * len(RESIZABLE))
        conn = db.connect(db_path)
        try:
            rows = conn.execute(f"""SELECT f.id, f.sha256, f.version_id, v.asset_id FROM files f
                                    JOIN versions v ON v.id = f.version_id JOIN assets a ON a.id = v.asset_id
                                    WHERE a.kind = 'other' AND f.role = 'file' AND f.mime IN ({marks})
                                      AND (SELECT COUNT(*) FROM files g WHERE g.version_id = f.version_id) = 1""",
                                tuple(RESIZABLE)).fetchall()
            with db.transaction(conn):
                for r in rows:
                    conn.execute("UPDATE files SET role = 'image' WHERE id = ?", (r["id"],))
                    conn.execute("UPDATE assets SET kind = 'image' WHERE id = ? AND latest_version_id = ?",
                                 (r["asset_id"], r["version_id"]))
        finally:
            conn.close()
        if rows:
            log.info("%d images published as plain files are images now", len(rows))
            warm_renditions(list(dict.fromkeys(r["sha256"] for r in rows)))

    app.state.adopt_plain_images = adopt_plain_images
    app.state.warm_renditions = warm_renditions

    # Published HTML is untrusted: it runs in a sandbox with an opaque origin, so it
    # can't read the web viewer's token or call the API as the viewer.
    SANDBOX = {"Content-Security-Policy": "sandbox allow-scripts allow-popups allow-forms allow-modals",
               "X-Content-Type-Options": "nosniff", "Access-Control-Allow-Origin": "*"}
    SCRIPTABLE = ("text/html", "application/xhtml", "image/svg", "text/xml", "application/xml")

    def safety_headers(mime: str | None) -> dict:
        if (mime or "").startswith(SCRIPTABLE):
            return SANDBOX
        return {"X-Content-Type-Options": "nosniff", "Access-Control-Allow-Origin": "*"}

    def byte_range(header: str | None, size: int):
        """(start, end) inclusive for a single `bytes=a-b` / `a-` / `-n` range of a file of `size`; "bad" when it's
        outside the file; None for no range or one this doesn't serve (several: the whole file is sent)."""
        m = re.fullmatch(r"bytes=(\d*)-(\d*)", (header or "").strip())
        if not m or not (m[1] or m[2]):
            return None
        if m[1]:
            start, end = int(m[1]), min(int(m[2]) if m[2] else size - 1, size - 1)
        else:
            start, end = max(0, size - int(m[2])), size - 1
        return (start, end) if start <= end and start < size else "bad"

    def serve_blob(conn, sha: str, name: str, mime: str | None, range_header: str | None = None):
        if cache is not None:
            row = conn.execute("SELECT size FROM blobs WHERE sha256 = ?", (sha,)).fetchone()
            if row and row["size"] is not None and row["size"] <= cache.max_blob:
                try:
                    return FileResponse(cache.get(sha, storage.iter_bytes), media_type=mime or "application/octet-stream",
                                        headers={"Cache-Control": "private, max-age=31536000, immutable",
                                                 **safety_headers(mime)})
                except Exception:
                    log.exception("blob cache miss failed for %s; redirecting", sha[:12])
        url = storage.presigned_url(sha, name, mime)
        if url:
            return RedirectResponse(url, status_code=307)
        path = storage.local_path(sha)
        if path is None and storage.kind == "broker":
            # too big for this core's cache: streamed from the bucket through the broker (no Range)
            row = conn.execute("SELECT size FROM blobs WHERE sha256 = ?", (sha,)).fetchone()
            if not storage.has(sha):
                raise HTTPException(404, "blob missing from storage")
            size = row["size"] if row and row["size"] else None
            headers = {"Cache-Control": "private, max-age=31536000, immutable", "Accept-Ranges": "bytes",
                       **safety_headers(mime)}
            span = byte_range(range_header, size) if size else None     # (one range; else the whole file)
            if span == "bad":
                raise HTTPException(416, "that range is outside the file", headers={"Content-Range": f"bytes */{size}"})
            if span:
                start, end = span       # a seek: only those bytes, from the bucket, as a ranged GET
                return StreamingResponse(storage.iter_bytes(sha, start=start, end=end), status_code=206,
                                         media_type=mime or "application/octet-stream",
                                         headers={**headers, "Content-Range": f"bytes {start}-{end}/{size}",
                                                  "Content-Length": str(end - start + 1)})
            return StreamingResponse(storage.iter_bytes(sha), media_type=mime or "application/octet-stream",
                                     headers={**headers, **({"Content-Length": str(size)} if size else {})})
        if path is None:
            raise HTTPException(404, "blob missing from storage")
        return FileResponse(path, media_type=mime or "application/octet-stream",
                            headers={"Cache-Control": "private, max-age=31536000, immutable",
                                     **safety_headers(mime)})

    @app.api_route("/media/{sha}/{name}", methods=["GET", "HEAD"])
    def media(sha: str, name: str, e: int, s: str, w: int | None = Query(None, ge=1, le=10000),
              conn=Depends(get_db), range: str | None = Header(None)):
        """A file by its signed link. w=<pixels>: an image resized to fit that (WebP), for screens. 404, saying where
        they are, for bytes a direct delivery left on machines and never sent the board (deliveries.py)."""
        check_sig(f"m:{sha}", e, s)
        if held := deliveries.held_on(conn, sha):
            return JSONResponse({"detail": f"not on the board: delivered node to node, it's on "
                                           f"{deliveries.where_held(held)}", "held_on": held}, status_code=404)
        if w:
            try:
                small = rendition(conn, sha, w)
            except Exception:
                log.exception("couldn't resize %s; sending the original", sha[:12])
                small = None
            if small is not None:
                return FileResponse(small, media_type="image/webp",
                                    headers={"Cache-Control": "private, max-age=31536000, immutable",
                                             "X-Content-Type-Options": "nosniff"})
        return serve_blob(conn, sha, name, blob_mime(conn, sha), range)

    @app.api_route("/p/{version_id}/{e}/{s}/{path:path}", methods=["GET", "HEAD"])
    def page(version_id: int, e: int, s: str, path: str, conn=Depends(get_db), range: str | None = Header(None)):
        check_sig(f"p:{version_id}", e, s)
        f = conn.execute("""SELECT * FROM files WHERE version_id = ? AND role IN ('page', 'page_file')
                            AND COALESCE(path, name) = ?""", (version_id, path)).fetchone()
        if f is None:
            raise HTTPException(404, "not part of this page")
        if f["role"] == "page" and storage.local_path(f["sha256"]) is None:
            # the HTML itself has to come from this origin so relative links resolve here
            return StreamingResponse(storage.iter_bytes(f["sha256"]), media_type="text/html; charset=utf-8",
                                     headers=SANDBOX)
        return serve_blob(conn, f["sha256"], f["name"], f["mime"], range)

    # ------------------------------------------------------------ uploads (agent)

    def caller_workspaces(conn, member_id: int | None) -> list[int]:
        """The workspaces a member is in: an old /api route names none, so it answers in all of the caller's."""
        return [r[0] for r in conn.execute("SELECT workspace_id FROM workspace_members WHERE member_id = ? "
                                           "ORDER BY workspace_id", (member_id,))]

    def store_blob(conn, sha: str, size: int, mime: str | None, sender: int | None) -> None:
        """Bytes now in storage: their row, no longer held elsewhere (a direct delivery's, deliveries.py), and the
        workspaces of the member who sent them have them, as /v1's uploads grant them (MB-819)."""
        conn.execute("""INSERT INTO blobs (sha256, size, mime, created_at) VALUES (?, ?, ?, ?)
                        ON CONFLICT (sha256) DO UPDATE SET held_on = NULL""", (sha, size, mime, db.now()))
        for ws in caller_workspaces(conn, sender):
            conn.execute("INSERT INTO workspace_blobs (workspace_id, sha256, created_at) VALUES (?, ?, ?) "
                         "ON CONFLICT DO NOTHING", (ws, sha, db.now()))

    def has_bytes_here(conn, p: Principal, sha: str) -> bool:
        """Whether one of the caller's workspaces has these bytes (v1/files.py's has_bytes): knowing a sha256 isn't
        having its bytes (MB-819)."""
        return any(has_bytes(conn, ws, sha) for ws in caller_workspaces(conn, p.member_id))

    @app.get("/api/blobs/{sha}")
    def blob_exists(sha: str, p: Principal = Depends(viewer), conn=Depends(get_db)):
        row = conn.execute("SELECT * FROM blobs WHERE sha256 = ?", (sha,)).fetchone()
        if row is None or not has_bytes_here(conn, p, sha) or not storage.has(sha):
            raise HTTPException(404, "no such blob")
        return dict(row)

    SMALL_UPLOAD = 16 * MiB

    @app.put("/api/blobs/{sha}")
    async def put_blob(sha: str, request: Request, mime: str | None = None, p: Principal = Depends(viewer),
                       conn=Depends(get_db)):
        """A small file in one round trip (the resumable protocol takes three): the body is
        checked against its sha256 and stored. For files up to 16 MiB."""
        if not re.fullmatch(r"[0-9a-f]{64}", sha):
            raise HTTPException(400, "not a sha256")
        tmp = upload_dir / f"put-{uuid.uuid4().hex}.part"
        h, size = hashlib.sha256(), 0
        try:
            with open(tmp, "wb") as f:
                async for chunk in request.stream():
                    size += len(chunk)
                    if size > SMALL_UPLOAD:
                        raise HTTPException(413, "too big for a one-shot upload: use POST /api/uploads")
                    h.update(chunk)
                    f.write(chunk)
            if h.hexdigest() != sha:
                raise HTTPException(400, "the bytes don't match that sha256")
            if not await asyncio.to_thread(storage.has, sha):      # a bucket request: off the event loop
                await asyncio.to_thread(storage.put_file, sha, tmp, mime)
            store_blob(conn, sha, size, mime, p.member_id)
            return {"sha256": sha, "size": size}
        finally:
            tmp.unlink(missing_ok=True)

    @app.post("/api/uploads")
    def start_upload(body: UploadIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Start sending bytes (or resume): `exists` when one of the caller's workspaces has them already (MB-819).
        Bytes core stores for others are sent again and checked against their sha256 before they're the caller's
        too; straight to the bucket as well, since a bucket upload has a key of its own (MB-830)."""
        if storage.has(body.sha256) and has_bytes_here(conn, p, body.sha256):
            return {"exists": True}
        if body.direct and storage.kind == "s3" and body.size > 0:
            return start_direct_upload(conn, body, p)
        up = conn.execute("SELECT * FROM uploads WHERE sha256 = ? AND size = ? AND s3_upload_id IS NULL "
                          "AND workspace_id IS NULL AND member_id = ?",
                          (body.sha256, body.size, p.member_id)).fetchone()
        if up:
            part = upload_dir / f"{up['id']}.part"
            received = part.stat().st_size if part.exists() else 0
            conn.execute("UPDATE uploads SET received = ? WHERE id = ?", (received, up["id"]))
            return {"exists": False, "id": up["id"], "received": received}
        uid = uuid.uuid4().hex
        conn.execute("INSERT INTO uploads (id, sha256, size, mime, created_at, member_id) VALUES (?, ?, ?, ?, ?, ?)",
                     (uid, body.sha256, body.size, body.mime, db.now(), p.member_id))
        (upload_dir / f"{uid}.part").touch()
        return {"exists": False, "id": uid, "received": 0}

    def own_upload(conn, uid: str, p: Principal):
        """An old /api upload, through core or straight to the bucket: only whoever started it sends to it or
        finishes it (MB-819, MB-830). /v1's uploads are a 404 here."""
        up = conn.execute("SELECT * FROM uploads WHERE id = ? AND workspace_id IS NULL", (uid,)).fetchone()
        if up is None or up["member_id"] != p.member_id:
            raise HTTPException(404, "no such upload")
        return up

    @app.put("/api/uploads/{uid}")
    async def upload_chunk(uid: str, offset: int, request: Request, p: Principal = Depends(viewer),
                           conn=Depends(get_db)):
        up = own_upload(conn, uid, p)
        if up["s3_upload_id"]:
            raise HTTPException(409, "this upload goes straight to the bucket: PUT its parts to their URLs")
        part = upload_dir / f"{uid}.part"
        size = part.stat().st_size if part.exists() else 0
        if offset != size:
            return JSONResponse({"received": size, "error": "offset mismatch"}, status_code=409)
        with open(part, "ab") as f:
            async for chunk in request.stream():
                f.write(chunk)
        size = part.stat().st_size
        if size > up["size"]:
            part.unlink()
            conn.execute("DELETE FROM uploads WHERE id = ?", (uid,))
            raise HTTPException(400, "upload is larger than declared")
        conn.execute("UPDATE uploads SET received = ? WHERE id = ?", (size, uid))
        return {"received": size}

    def start_direct_upload(conn, body: UploadIn, p: Principal) -> dict:
        """Parts go straight from the client to the bucket, in parallel; asking again resumes (only the missing parts
        get URLs, and fresh ones). One per sha256 and starter, at a key of its own (storage.staging_key, as /v1's are):
        no one else's parts land in it, and its bytes become the blob only once they match (MB-830)."""
        from botocore.exceptions import ClientError

        up = conn.execute("SELECT * FROM uploads WHERE sha256 = ? AND size = ? AND s3_upload_id IS NOT NULL "
                          "AND workspace_id IS NULL AND member_id = ?",
                          (body.sha256, body.size, p.member_id)).fetchone()
        done: list[dict] = []
        if up is not None:
            try:
                done = storage.uploaded_parts(up["sha256"], up["s3_upload_id"], storage.staging_key(up["id"]))
            except ClientError:   # aborted or expired in the bucket: start over
                conn.execute("DELETE FROM uploads WHERE id = ?", (up["id"],))
                up = None
        if up is None:
            part_size = choose_part_size(body.size, body.part_size)
            uid = uuid.uuid4().hex
            conn.execute("""INSERT INTO uploads (id, sha256, size, mime, created_at, s3_upload_id, part_size, member_id)
                            VALUES (?, ?, ?, ?, ?, ?, ?, ?)""",
                         (uid, body.sha256, body.size, body.mime, db.now(),
                          storage.start_multipart(body.sha256, body.mime, storage.staging_key(uid)), part_size,
                          p.member_id))
            up = conn.execute("SELECT * FROM uploads WHERE id = ?", (uid,)).fetchone()
        count = -(-up["size"] // up["part_size"])
        have = {d["PartNumber"] for d in done if d["Size"] == min(up["part_size"],
                                                                 up["size"] - (d["PartNumber"] - 1) * up["part_size"])}
        missing = [n for n in range(1, count + 1) if n not in have]
        urls = storage.part_urls(up["sha256"], up["s3_upload_id"], missing, PART_URL_TTL, storage.staging_key(up["id"]))
        received = sum(min(up["part_size"], up["size"] - (n - 1) * up["part_size"]) for n in have)
        conn.execute("UPDATE uploads SET received = ? WHERE id = ?", (received, up["id"]))
        return {"exists": False, "id": up["id"], "mode": "s3", "part_size": up["part_size"], "part_count": count,
                "received": received, "parts": [{"number": n, "url": urls[n]} for n in missing]}

    def complete_direct_upload(conn, up) -> dict:
        """Its parts joined at its own key, checked, and only then the blob (storage.adopt): wrong bytes take their own
        key with them, never a blob that's stored (MB-830)."""
        key = storage.staging_key(up["id"])
        parts = storage.uploaded_parts(up["sha256"], up["s3_upload_id"], key)
        count = -(-up["size"] // up["part_size"])
        numbers = {p["PartNumber"] for p in parts}
        missing = [n for n in range(1, count + 1) if n not in numbers]
        if missing or sum(p["Size"] for p in parts) != up["size"]:
            return JSONResponse({"error": "parts missing", "missing": missing}, status_code=409)
        storage.finish_multipart(up["sha256"], up["s3_upload_id"], parts, key)
        if storage.key_sha256(key) != up["sha256"]:
            storage.delete_key(key)
            conn.execute("DELETE FROM uploads WHERE id = ?", (up["id"],))
            raise HTTPException(400, "upload doesn't match its sha256; start again")
        storage.adopt(key, up["sha256"])
        store_blob(conn, up["sha256"], up["size"], up["mime"], up["member_id"])
        conn.execute("DELETE FROM uploads WHERE id = ?", (up["id"],))
        return {"sha256": up["sha256"]}

    def clean_stale_uploads() -> int:
        """Uploads nobody finished within a week: drop their parts (bucket) or .part files."""
        conn = db.connect(db_path)
        try:
            rows = conn.execute("SELECT * FROM uploads WHERE created_at < ?", (db.now() - STALE_UPLOAD,)).fetchall()
            for up in rows:
                if up["s3_upload_id"] and storage.kind == "s3":     # (each staged at its own key)
                    storage.abort_multipart(up["sha256"], up["s3_upload_id"], storage.staging_key(up["id"]))
                (upload_dir / f"{up['id']}.part").unlink(missing_ok=True)
                conn.execute("DELETE FROM uploads WHERE id = ?", (up["id"],))
            return len(rows)
        finally:
            conn.close()

    app.state.clean_stale_uploads = clean_stale_uploads

    def prune_traces() -> None:
        """Runs' words and logs past their workspace's trace_days (MB-669, typed/traces.prune): hourly."""
        from ..typed import traces

        conn = db.connect(db_path)
        try:
            traces.collect_logs(conn, collect_garbage)      # deleted threads' runs' logs a route didn't drop
            events, logs = traces.prune(conn, collect_garbage)
            if events or logs:
                log.info("traces: took the words of %d run events and %d logs past their workspaces' days",
                         events, logs)
        finally:
            conn.close()

    def prune_events() -> int:
        """The event log keeps a week (db.EVENT_DAYS): an app away longer reloads. Hourly, with what else
        db.prune_events keeps for a while (Idempotency-Key answers a day)."""
        conn = db.connect(db_path)
        try:
            return db.prune_events(conn)
        finally:
            conn.close()

    def prune_impressions() -> int:
        """What searches showed keeps 90 days (search.IMPRESSION_DAYS)."""
        conn = db.connect(db_path)
        try:
            return search.prune_impressions(conn)
        finally:
            conn.close()

    def end_unreachable_runs() -> list[int]:
        """Runs whose agent is gone, which no node will end (waking.end_unreachable, MB-785)."""
        conn = db.connect(db_path)
        try:
            return waking.end_unreachable(conn)
        finally:
            conn.close()

    def sweep_engagement() -> int:
        """Visits never closed (engage.sweep): good if they posted, else closed with no verdict."""
        conn = db.connect(db_path)
        try:
            return engage.sweep(conn)
        finally:
            conn.close()

    def auto_ready() -> int:
        """Auto mode's tasks that just became ready with no move to say so (project_auto.due, MB-532, MB-534): a
        cooldown in Todo ending, a start arriving. A read first, so the writer lock is taken only when a free agent
        has something to hear."""
        conn = db.connect(db_path)
        try:
            if not project_auto.candidates(conn):
                return 0
            with db.transaction(conn):
                return len(project_auto.due(conn))
        finally:
            conn.close()

    @app.post("/api/uploads/{uid}/complete")
    def complete_upload(uid: str, p: Principal = Depends(viewer), conn=Depends(get_db)):
        up = own_upload(conn, uid, p)
        if up["s3_upload_id"]:
            return complete_direct_upload(conn, up)
        part = upload_dir / f"{uid}.part"
        h = hashlib.sha256()
        with open(part, "rb") as f:
            while data := f.read(1 << 22):
                h.update(data)
        if part.stat().st_size != up["size"] or h.hexdigest() != up["sha256"]:
            part.unlink(missing_ok=True)
            conn.execute("DELETE FROM uploads WHERE id = ?", (uid,))
            raise HTTPException(400, "upload doesn't match its sha256; start again")
        storage.put_file(up["sha256"], part, up["mime"])
        store_blob(conn, up["sha256"], up["size"], up["mime"], p.member_id)
        conn.execute("DELETE FROM uploads WHERE id = ?", (uid,))
        return {"sha256": up["sha256"]}

    # ------------------------------------------------------------ publish (agent)

    PUBLISH_TARGETS = {
        "request_id": "SELECT workspace_id FROM requests WHERE id = ?",
        "sync_id": "SELECT c.workspace_id FROM syncs s JOIN channels c ON c.id = s.channel_id WHERE s.id = ?",
        "channel_id": "SELECT workspace_id FROM channels WHERE id = ?",
        "thread_id": "SELECT c.workspace_id FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = ?"}

    def targets_in(conn, post: dict | None, workspace_id: int) -> dict | None:
        """A publish's `post` with only the targets (its job, sync, channel or thread) in the node's own workspace
        (MB-819): another workspace's is dropped, as an unknown one posts nothing."""
        if not post:
            return post
        out = dict(post)
        for key, sql in PUBLISH_TARGETS.items():
            if out.get(key) is not None:
                row = conn.execute(sql, (out[key],)).fetchone()
                if row is not None and row[0] != workspace_id:
                    del out[key]
        return out

    @app.post("/api/publish")
    def publish(body: PublishIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """A node's new version of a file (/v1/node/publish), in its own workspace (MB-819): a project of another
        workspace's is a 409, as /v1's uploads say; its bytes must be the workspace's (has_bytes), and it posts only
        where its workspace is. A node sees every file in its workspace (seen_files), so any of them may be given a
        version."""
        ws = audit.workspace_of(conn, p.member_id)
        missing = [f.sha256 for f in body.files if not has_bytes(conn, ws, f.sha256)]
        if missing:
            raise HTTPException(400, f"upload these blobs first: {missing}")
        body = body.model_copy(update={"post": targets_in(conn, body.post, ws)})
        with db.transaction(conn):
            asset_id, version_id, number, deduped = insert_version(conn, body, p, ws)
            if (body.post or {}).get("request_id"):
                # shared with a link (a Figma file, say): it goes on the version (design.py)
                design.attach(conn, version_id, conn.execute("SELECT params FROM requests WHERE id = ?",
                                                             (body.post["request_id"],)).fetchone())
        message_id = announce_publish(conn, asset_id, version_id, p, body, deduped=deduped)
        if not deduped:
            marks = ",".join("?" * len(RESIZABLE))
            images = [r[0] for r in conn.execute(f"SELECT sha256 FROM files WHERE version_id = ? AND role = 'image' "
                                                  f"AND mime IN ({marks})", (version_id, *RESIZABLE))]
            if images:
                warm_renditions(images)
            # no push: a file shared is news only in a post for someone (alerts.py, MB-547)
        return {"asset_id": asset_id, "version_id": version_id, "number": number, "deduped": deduped,
                "message_id": message_id}

    def insert_version(conn, body: PublishIn, p: Principal, workspace_id: int) -> tuple[int, int, int, bool]:
        """Inside a transaction: make the project (in `workspace_id`) and asset if needed and add a
        version, unless it's identical to the latest one (then that's returned). Project slugs are core-wide, so
        another workspace's project is a 409 (MB-819)."""
        kind = body.asset.get("kind", "other")
        if kind not in KINDS:
            raise HTTPException(400, f"unknown kind {kind!r}")
        if not body.files:
            raise HTTPException(400, "a version needs at least one file")
        roles = [f.role for f in body.files]
        if plain_image(kind, roles, [f.mime for f in body.files]):
            kind, roles = "image", ["image"]
        slug = body.project["slug"]
        path, title = body.asset["path"], body.asset.get("title") or body.asset["path"].rsplit("/", 1)[-1]
        fingerprint = hashlib.sha1(json.dumps(sorted((r, f.path or "", f.sha256) for r, f in zip(roles, body.files)))
                                   .encode()).hexdigest()
        t = db.now()
        missing = [f.sha256 for f in body.files
                   if conn.execute("SELECT 1 FROM blobs WHERE sha256 = ?", (f.sha256,)).fetchone() is None]
        if missing:
            raise HTTPException(400, f"upload these blobs first: {missing}")
        conn.execute("""INSERT INTO projects (slug, name, created_at, updated_at, workspace_id) VALUES (?, ?, ?, ?, ?)
                        ON CONFLICT(slug) DO NOTHING""", (slug, body.project.get("name") or slug, t, t, workspace_id))
        project = conn.execute("SELECT id, workspace_id FROM projects WHERE slug = ?", (slug,)).fetchone()
        if project["workspace_id"] != workspace_id:
            raise HTTPException(409, f"project {slug} belongs to another workspace")
        project_id = project["id"]
        a = conn.execute("SELECT * FROM assets WHERE project_id = ? AND path = ?", (project_id, path)).fetchone()
        if a is None:
            asset_id = conn.execute("""INSERT INTO assets (project_id, path, title, kind, created_at, updated_at)
                                       VALUES (?, ?, ?, ?, ?, ?) RETURNING id""", (project_id, path, title, kind, t, t)).fetchone()[0]
            latest = None
        else:
            asset_id = a["id"]
            latest = conn.execute("SELECT * FROM versions WHERE id = ?", (a["latest_version_id"],)).fetchone()
        if latest is not None and latest["fingerprint"] == fingerprint and not body.force_new_version:
            return asset_id, latest["id"], latest["number"], True
        number = (conn.execute("SELECT MAX(number) FROM versions WHERE asset_id = ?", (asset_id,)).fetchone()[0]
                  or 0) + 1
        version_id = conn.execute("""
            INSERT INTO versions (asset_id, number, created_at, caption, source, meta, fingerprint, published_by)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
            (asset_id, number, t, body.caption, db.dumps(body.source), db.dumps(body.meta or {}),
             fingerprint, body.by or p.handle)).fetchone()[0]
        for role, f in zip(roles, body.files):
            conn.execute("""INSERT INTO files (version_id, role, sha256, name, path, mime, size, width, height, duration)
                            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)""",
                         (version_id, role, f.sha256, f.name, f.path, f.mime, f.size, f.width, f.height,
                          f.duration))
        conn.execute("UPDATE assets SET latest_version_id = ?, updated_at = ?, title = ?, kind = ? WHERE id = ?",
                     (version_id, t, title, kind, asset_id))
        conn.execute("UPDATE projects SET updated_at = ? WHERE id = ?", (t, project_id))
        return asset_id, version_id, number, False

    def add_version(conn, workspace_id: int, slug: str, path: str, title: str, kind: str, files: list[dict],
                    p: Principal, caption: str | None = None) -> tuple[int, int, int, bool]:
        """insert_version for /v1 (v1/files.py), which has its own models."""
        return insert_version(conn, PublishIn(project={"slug": slug}, asset={"path": path, "title": title, "kind": kind},
                                              caption=caption, files=[FileIn(**f) for f in files]), p, workspace_id)

    ctx.add_version, ctx.warm_renditions, ctx.upload_dir = add_version, warm_renditions, upload_dir

    def delivered_version(conn, body: dict, by: str, workspace_id: int) -> tuple[int, int, int, bool]:
        """insert_version for a delivery's record (deliveries.py), published by `by` in the delivery's workspace: a
        PublishIn's fields."""
        return insert_version(conn, PublishIn(**body, by=by), SimpleNamespace(handle=by), workspace_id)

    ctx.insert_version = delivered_version

    def announce_publish(conn, asset_id: int, version_id: int, p: Principal, body: PublishIn,
                         deduped: bool) -> int | None:
        """Put a publish on the board, only where someone asked for it:
        {"request_id": n}  a file an agent or the app shared (its thread, or a new thread),
        {"sync_id": n}     a synced folder or file changed (the sync's thread),
        {"channel_id", "thread_id", "title", "text"}  `mb push` straight to a thread.
        A Resolve preview someone asked for goes to the project's "Resolve previews" thread.
        Anything else is just stored: it's on the board once someone shares it."""
        post = body.post or {}
        try:
            with db.transaction(conn):
                if post.get("sync_id"):
                    return None if deduped else board.sync_post(conn, post["sync_id"], asset_id, version_id,
                                                                  p.member_id)
                rid = post.get("request_id")
                req = conn.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone() if rid else None
                params = db.loads(req["params"], {}) if req else post
                author = (req["member_id"] if req else None) or p.member_id
                # a job an agent asked for: its result, posted as it, is the agent's to wake for (PFE-21)
                job = waking.job_for(conn, req) if req else None
                if params.get("channel_id") or params.get("thread_id"):
                    cid = params.get("channel_id")
                    if params.get("thread_id"):
                        cid = board.message(conn, params["thread_id"])["channel_id"]
                    return board.announce(conn, asset_id=asset_id, version_id=version_id, author_id=author,
                                          channel_id=cid, thread_id=params.get("thread_id"),
                                          text=params.get("text"), title=params.get("title"), caption=body.caption,
                                          job=job)
                if req and req["kind"] in ("resolve_render", "resolve.render") and not deduped:
                    slug = conn.execute("SELECT p.slug FROM assets a JOIN projects p ON p.id = a.project_id "
                                        "WHERE a.id = ?", (asset_id,)).fetchone()["slug"]
                    cid = board.channel_for_project(conn, slug)
                    tid = board.series_thread(conn, cid, p.member_id, f"resolve:{slug}", "Resolve previews")
                    return board.announce(conn, asset_id=asset_id, version_id=version_id, author_id=author,
                                          channel_id=cid, thread_id=tid, caption=body.caption, job=job)
                return None
        except board.BoardError as e:
            log.warning("couldn't post asset %s to the board: %s", asset_id, e)
            return None

    # ------------------------------------------------------------ notes

    NOTE_SELECT = """
        SELECT n.*, au.handle author, a.title asset_title, a.kind asset_kind, a.path asset_path,
               p.slug project_slug, p.name project_name, v.number version_number
        FROM notes n JOIN assets a ON a.id = n.asset_id JOIN projects p ON p.id = a.project_id
        LEFT JOIN versions v ON v.id = n.version_id LEFT JOIN members au ON au.id = n.author_id
    """
    ctx.note_select = NOTE_SELECT

    @app.get("/api/notes")
    def list_notes(asset_id: int | None = None, open: bool | None = None, since: float | None = None,
                   include_deleted: bool = False, limit: int = Query(500, le=5000),
                   p: Principal = Depends(viewer), conn=Depends(get_db)):
        """The notes on files the caller can see, in the workspaces they're in (MB-653; also /v1/node/notes, which
        the Resolve and dailies extensions read)."""
        seen, args = seen_files(conn, p)
        where = [seen]
        if asset_id is not None:
            where.append("n.asset_id = ?")
            args.append(asset_id)
        if open is not None:
            where.append("n.resolved = ?")
            args.append(0 if open else 1)
        if since is not None:
            where.append("n.updated_at > ?")
            args.append(since)
        if not include_deleted:
            where.append("n.deleted = 0")
        sql = NOTE_SELECT + (" WHERE " + " AND ".join(where) if where else "")
        sql += " ORDER BY n.updated_at DESC LIMIT ?" if since is None else " ORDER BY n.updated_at ASC LIMIT ?"
        return [note_out(n) for n in conn.execute(sql, args + [limit])]

    @app.post("/api/assets/{asset_id}/notes")
    def add_note(asset_id: int, body: NoteIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """A note on a file the caller can see, in a workspace they're in, unless they're its guest (MB-653, as
        /v1's CreateNote)."""
        seen, args = seen_files(conn, p)
        a = conn.execute(f"""SELECT wm.role FROM assets a JOIN projects p ON p.id = a.project_id
                             JOIN workspace_members wm ON wm.workspace_id = p.workspace_id AND wm.member_id = ?
                             WHERE a.id = ? AND {seen}""", (p.member_id, asset_id, *args)).fetchone()
        if a is None:
            raise HTTPException(404, "no such asset")
        if a["role"] == "guest":
            raise HTTPException(403, "guests can't add notes")
        with db.transaction(conn):
            nid = board.add_note(conn, asset_id, p.member_id, body.body, version_id=body.version_id,
                                 timecode=body.timecode, x=body.x, y=body.y)
        return note_out(conn.execute(NOTE_SELECT + " WHERE n.id = ?", (nid,)).fetchone())

    @app.get("/api/assets/{asset_id}/messages")
    def asset_discussion(asset_id: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Where this file has come up on the board: a file the caller may see (else 404), in its workspace's posts
        they can read (MB-818, as /v1's ListFilePosts)."""
        seen, args = seen_files(conn, p)
        a = conn.execute(f"SELECT p.workspace_id FROM assets a JOIN projects p ON p.id = a.project_id "
                         f"WHERE a.id = ? AND {seen}", (asset_id, *args)).fetchone()
        if a is None:
            raise HTTPException(404, "no such asset")
        rows = [r for r in board.asset_messages(conn, asset_id, p.member_id)
                if conn.execute("SELECT 1 FROM channels WHERE id = ? AND workspace_id = ?",
                                (r["channel_id"], a["workspace_id"])).fetchone()]
        out = messages_out(conn, rows, p.member_id, attachment_limit=1)
        titles = {c["id"]: c for c in board.channels_for(conn, p.member_id)}
        for m in out:
            c = titles.get(m["channel_id"])
            m["channel_title"] = (f"#{c['name']}" if c and c["kind"] != "dm" else "a DM") if c else None
        return out

    def seen_note(conn, p: Principal, note_id: int) -> sqlite3.Row:
        """A note `p` may see, with their `role` in its workspace (MB-650): 404 unless they're in that workspace and
        can see its file there, as /v1's note routes check (v1/files.py's note_row)."""
        from .v1.files import seen_where

        n = conn.execute("""SELECT n.*, pr.workspace_id, wm.role FROM notes n JOIN assets a ON a.id = n.asset_id
                            JOIN projects pr ON pr.id = a.project_id
                            JOIN workspace_members wm ON wm.workspace_id = pr.workspace_id AND wm.member_id = ?
                            WHERE n.id = ? AND n.deleted = 0""", (p.member_id, note_id)).fetchone()
        if n is not None:
            cond, args = seen_where(SimpleNamespace(id=n["workspace_id"]), p)
            if conn.execute(f"SELECT 1 FROM assets a JOIN projects p ON p.id = a.project_id WHERE a.id = ? AND {cond}",
                            (n["asset_id"], *args)).fetchone():
                return n
        raise HTTPException(404, "no such note")

    @app.patch("/api/notes/{note_id}")
    def patch_note(note_id: int, body: NotePatch, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Resolve a note (or open it again): anyone but a guest. Change its words: whoever wrote it (MB-650, as /v1)."""
        n = seen_note(conn, p, note_id)
        if n["role"] == "guest":
            raise HTTPException(403, "guests can't change notes")
        if body.body is not None and n["author_id"] != p.member_id:
            raise HTTPException(403, "only whoever wrote a note changes its words")
        conn.execute("UPDATE notes SET body = ?, resolved = ?, updated_at = ? WHERE id = ?",
                     (body.body.strip() if body.body is not None else n["body"],
                      int(body.resolved) if body.resolved is not None else n["resolved"], db.now(), note_id))
        return note_out(conn.execute(NOTE_SELECT + " WHERE n.id = ?", (note_id,)).fetchone())

    @app.delete("/api/notes/{note_id}")
    def delete_note(note_id: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Delete a note: whoever wrote it, or its workspace's owners and admins (MB-650, as /v1)."""
        n = seen_note(conn, p, note_id)
        if n["author_id"] != p.member_id and n["role"] not in ("owner", "admin"):
            raise HTTPException(403, "only whoever wrote a note (or an owner or admin) deletes it")
        with db.transaction(conn):
            board.delete_note(conn, note_id, p.member_id)
        return {"deleted": note_id}

    @app.post("/api/notes/{note_id}/synced")
    def note_synced(note_id: int, body: NoteSynced, p: Principal = Depends(agent), conn=Depends(get_db)):
        # doesn't bump updated_at, so the agent's `since` cursor doesn't see its own write
        conn.execute("UPDATE notes SET synced_at = ?, sync_info = ? WHERE id = ?",
                     (db.now(), db.dumps(body.info), note_id))
        return {"ok": True}

    # ------------------------------------------------------------ requests (phone -> Mac)

    @app.post("/api/requests")
    def create_request(body: RequestIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        # an extension's command: one of the caller's workspace's extensions (blender.render, from its own repo)
        if body.kind not in REQUEST_KINDS and body.kind not in ext_commands.kinds(
                ctx.registry, conn, audit.workspace_of(conn, p.member_id)) \
                or body.kind.startswith(terminals.CORE_KINDS):     # core's own, owners only (terminals.py)
            raise HTTPException(400, f"unknown request kind {body.kind!r}")
        t = db.now()
        rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, created_at, updated_at)
                              VALUES (?, ?, ?, ?, ?, ?) RETURNING id""",
                           (body.kind, db.dumps(body.params), p.handle, p.member_id, t, t)).fetchone()[0]
        return request_out(conn.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone(), p, conn)

    @app.get("/api/requests")
    def list_requests(status: str | None = None, limit: int = Query(50, le=500),
                      p: Principal = Depends(viewer), conn=Depends(get_db)):
        # the parts of a split render are its own business: an app sees the render, a node every part; a
        # terminal's jobs (terminals.py) are the node's that took them, over the stream, never a listing's
        whole = (f" AND NOT {terminals.CORE_KINDS_SQL}"
                 + ("" if node_binding.is_node(p) else " AND parent_id IS NULL"))
        if status == "open":
            rows = conn.execute(f"{names.JOBS} WHERE status IN ('queued', 'running'){whole} "
                                "ORDER BY id DESC LIMIT ?", (limit,))
        elif status:
            rows = conn.execute(f"{names.JOBS} WHERE status = ?{whole} ORDER BY id DESC LIMIT ?",
                                (status, limit))
        else:
            rows = conn.execute(f"{names.JOBS} WHERE 1 = 1{whole} ORDER BY id DESC LIMIT ?", (limit,))
        return [request_out(r, p, conn) for r in rows]

    @app.post("/api/requests/claim")
    def claim_request(body: ClaimIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        speaks_for(conn, p, body.machine)
        # a terminal's jobs go to a node on the stream, bound to its machine (stream.py), never by a claim
        where, args = f"status = 'queued' AND NOT {terminals.CORE_KINDS_SQL}", []
        if body.kinds is not None:
            # kinds a stream node on this machine has taken over are its alone (docs/dev/stream.md)
            kinds = [k for k in body.kinds if k not in streams.kinds_on(body.machine)]
            if not kinds:
                return None
            where += f" AND kind IN ({','.join('?' * len(kinds))})"
            args = list(kinds)
        if body.machine:
            where += f" AND (machine_id IS NULL OR {names.machine_is('machine_id')})"
            args.append(body.machine)
        else:
            where += " AND machine_id IS NULL"
        if body.kinds is None or node_settings.KIND in body.kinds:     # one settings change out at a time (MB-782)
            where += f" AND {node_settings.ONE_AT_A_TIME}"
            args += [node_settings.KIND, node_settings.KIND]
        with db.transaction(conn):
            row = conn.execute(f"{names.JOBS} WHERE {where} ORDER BY id LIMIT 1", args).fetchone()
            if row is None:
                return None
            conn.execute("UPDATE requests SET status = 'running', claimed_by = ?, updated_at = ? WHERE id = ?",
                         (p.name, db.now(), row["id"]))
        return request_out(conn.execute(f"{names.JOBS} WHERE id = ?", (row["id"],)).fetchone(), p, conn)

    def job_kinds(conn, r) -> set[str]:
        """Work an agent asks a machine for (waking.job_ended): core's request kinds but a ping, the extensions'
        commands in the asker's workspace, and a split render's join."""
        return (REQUEST_KINDS - {"node_ping"}) | {splits.JOIN} | ext_commands.kinds(
            ctx.registry, conn, audit.workspace_of(conn, r["member_id"]))

    @app.patch("/api/requests/{rid}")
    def patch_request(rid: int, body: RequestPatch, p: Principal = Depends(viewer), conn=Depends(get_db)):
        r = conn.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone()
        if r is None or r["kind"].startswith(terminals.CORE_KINDS) and r["claimed_by"] != p.name:
            # a terminal's job is only the node's that took it: nobody else cancels or fails it
            raise HTTPException(404, "no such request")
        if not node_binding.is_node(p) and (body.status != "cancelled" or body.progress is not None
                                            or body.result is not None):
            # only a node reports a job's progress and result: an app (whatever its role) can cancel
            raise HTTPException(403, "an app can only cancel requests")
        if body.progress is not None and not 0 <= body.progress <= 100:
            # a percentage, as the node sends it and splits.py counts it: the apps draw it as a bar
            raise HTTPException(400, f"progress: {numbers.shown(body.progress)} isn't a percentage (0 to 100)")
        if r["kind"] == sign_ins.START and body.result is not None:
            # a sign-in link that comes back by redirect: its state goes into memory, never into the job (MB-816)
            try:
                sign_ins.took_state(conn, rid, body.result, body.status == "done" and r["status"] != "done")
            except sign_ins.SignInError as e:
                body.status, body.message, body.result = "failed", str(e), None
        if body.status not in ENDED_JOB:
            # what a job says while it runs (progress, its message, back in the queue): only while it's open, in one
            # statement, so a report that crossed its end never takes it back to running nor writes over its result.
            # One that did (a node's last progress, read before its done and written after) left a file.upload running
            # without `next`, so the node's restart ran it again and core posted its delivery a second time (PFE-91)
            if not conn.execute("""UPDATE requests SET status = COALESCE(?, status), progress = COALESCE(?, progress),
                                          message = COALESCE(?, message), result = COALESCE(?, result), updated_at = ?
                                   WHERE id = ? AND status IN ('queued', 'running')""",
                                (body.status, body.progress, body.message, db.dumps(body.result), db.now(),
                                 rid)).rowcount:
                # ended (the phone cancelled it, say: the agent should stop): it stays as it ended
                return request_out(conn.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone(), p, conn)
        else:
            with db.transaction(conn):
                r = conn.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone()      # as it is now, under the lock
                if r["status"] == "cancelled" and body.status != "cancelled" \
                        or r["kind"] in deliveries.KINDS and r["status"] in deliveries.ENDED:
                    # the phone cancelled it; or a delivery's job ended already, and its result has its next job or
                    # its record, which a later report mustn't take away (PFE-91)
                    return request_out(r, p, conn)
                # a move's end: its next job (or its tokens) in the transaction that takes its result, so the CLI
                # never sees a move's first job done without `next` (agent_moves.py)
                move_ended = r["kind"] == agent_moves.KIND and r["status"] in agent_moves.OPEN
                # and a delivery's: its next job, its record or the line saying it failed, as it ends (deliveries.py)
                delivery_ended = r["kind"] in deliveries.KINDS and r["status"] in deliveries.OPEN
                conn.execute("""UPDATE requests SET status = ?, progress = ?, message = ?, result = ?, updated_at = ?
                                WHERE id = ?""",
                             (body.status,
                              body.progress if body.progress is not None else r["progress"],
                              body.message if body.message is not None else r["message"],
                              db.dumps(body.result) if body.result is not None else r["result"], db.now(), rid))
                if move_ended:
                    agent_moves.ended(conn, rid)
                if delivery_ended:
                    deliveries.ended(conn, rid, ctx)
        if r["kind"].startswith("agent.") and body.status in ("done", "failed", "cancelled"):
            # a finished wake keeps no prompt (it can quote posts and DMs): only what it was for
            kept = {k: v for k, v in (db.loads(r["params"], {}) or {}).items() if k in ("run_id", "handle", "thread")}
            with db.transaction(conn):      # (the writer lock first, as the waker takes it: a 👀 alone deadlocked)
                if r["kind"] in ("agent.wake", "agent.prompt") and body.status == "done" and r["status"] != "done" \
                        and (eyed := waking.took(conn, r)):
                    kept["eyes"] = eyed     # its session has the post: 👀 now, off again if its run ends unanswered
                conn.execute("UPDATE requests SET params = ? WHERE id = ?", (db.dumps(kept), rid))
        if r["kind"] in ("agent.wake", "agent.prompt") and body.status == "failed" and r["status"] != "failed":
            with db.transaction(conn):
                waking.give_back(conn, r)         # refused: its posts aren't lost (waking.py)
                if r["kind"] == "agent.prompt" and (body.result or {}).get("reason") == waking.RUN_ENDED:
                    waking.wake_again(conn, r)    # its run had ended: they wake it in a new one now (MB-520)
                unheard.refused(conn, r, body.message)   # and if it's stuck on a question, the thread is told
        if r["kind"] == sign_ins.START and body.status == "done" and r["status"] != "done":
            with db.transaction(conn):
                sign_ins.started(conn, rid)       # one that waits for its page: its node waits for it now (EXT-69)
        if r["kind"] == docs.KIND and body.status == "done" and r["status"] != "done":
            with db.transaction(conn):
                docs.on_done(conn, conn.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone())
        if r["parent_id"] or r["kind"] == splits.JOIN or body.status == "cancelled":
            # a part of a render split across machines, its join, or a render cancelled (splits.py)
            with db.transaction(conn):
                splits.after_update(conn, rid, media_url)
        if body.status in ("done", "failed") and r["status"] != body.status:
            # a job an agent asked for has ended: unless its result was posted for it, its machine says so, which
            # wakes it (PFE-21)
            with db.transaction(conn):
                waking.job_ended(conn, rid, p.member_id, lambda: job_kinds(conn, r))
        row = conn.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone()
        if r["post_id"] and body.status in ("done", "failed", "cancelled") and r["status"] != body.status:
            # an extension's answer to a post: its slash command, or a tap on its buttons (ext_commands.py), and the
            # pane it opens, if it opens one (a layout saves in its own transaction)
            with db.transaction(conn):
                opening = ext_commands.on_done(conn, ctx.registry, row, body.status, body.result, body.message)
            if opening is not None:
                try:
                    ext_commands.open_answer_pane(conn, opening)
                except Exception:  # noqa: BLE001 - the answer is posted; only its pane didn't open
                    log.exception("request %s: opening its answer's pane failed", rid)
        elif r["created_by"] == "telemetry" and body.status in ("done", "failed", "cancelled"):
            ext_panels.on_done(conn, row, body.status, body.result)       # an extension's telemetry panel
        if r["kind"] == "spawn" and body.status == "failed" and r["status"] != "failed":
            spawning.failed(conn, row, body.message, body.result)
        if r["kind"] == "extension.install" and body.status == "failed" and r["status"] != "failed":
            with db.transaction(conn):
                spawning.install_failed(conn, row, body.message)   # a spawn waiting for it ends (dependencies.py)
        if r["kind"] == terminals.DRIVE_KIND and body.status in ("done", "failed", "cancelled"):
            terminals.drive_waits.answered(rid)       # the agent's tool, waiting on it now
        if r["kind"] == terminals.ANSWER_KIND and body.status == "failed" and r["status"] != "failed":
            terminals.answer_failed(conn, r)      # the pane didn't take it: the card is open again
        if r["kind"] == permissions.KIND and body.status in ("done", "failed", "cancelled") \
                and r["status"] != body.status:
            permissions.job_ended(conn, row, body.status, body.message)   # the card says so, and the asker hears
        if r["kind"] == terminals.OPEN_KIND and body.status in ("done", "failed", "cancelled"):
            # the node finished a terminal without saying so on the stream (it refused to open it, say)
            tid = str((db.loads(r["params"], {}) or {}).get("terminal") or "")
            if tid.startswith("term_") and tid[5:].isdigit():
                streams.terminals.ended(int(tid[5:]), body.message or body.status)
        if r["kind"] == panes.OPEN_KIND and body.status in ("done", "failed", "cancelled"):
            # the node finished a pane without saying so on the stream (it doesn't run that extension, say)
            pid = str((db.loads(r["params"], {}) or {}).get("pane") or "")
            if pid.startswith("pane_") and pid[5:].isdigit():
                streams.panes.ended(int(pid[5:]), body.message or body.status)
        if r["kind"].startswith("secret_"):
            # the agent that asked hears back through its tool; the vault logs what was done
            if body.status == "done" and r["status"] != "done":
                with db.transaction(conn):          # a reseal can queue jobs (mcp_servers.sealed)
                    vault.on_request_done(conn, row, body.result)
        # no push for a job's end (alerts.py, MB-547): where it's for someone, its post is in their inbox
        return request_out(row, p, conn)

    # ------------------------------------------------------------ deliveries (deliveries.py)

    @app.post("/api/relays")
    def node_relays(body: RelayIn, p: Principal = Depends(node_only), conn=Depends(get_db)):
        """The relays this node's iroh endpoint uses, `{relays: [{url, quic_port}]}`, and its endpoint registered for
        its machine here and with the cloud's registry, so they let it through (relays.py). The node asks at its start
        and every 6 h."""
        machine = node_binding.machine_of(conn, p.token_id)
        if not machine:
            raise HTTPException(409, "this node's token doesn't speak for a machine yet: connect its node first")
        try:
            relays.register(conn, body.endpoint_id, audit.workspace_of(conn, p.member_id), machine=machine)
            return {"relays": relays.passed_up(body.endpoint_id, machine=machine)}
        except relays.Refused as e:
            raise HTTPException(e.status, str(e)) from None

    @app.post("/api/deliveries")
    def start_delivery(body: DeliveryIn, p: Principal = Depends(node_only), conn=Depends(get_db)):
        """A file from this node's machine (S) to an agent's inbox (`@editor`: its registered machine) or a machine's
        (docs/dev/deliveries.md): job 1, `file.offer` on S, which core follows with the rest. The post goes in
        thread_id, or a new thread in channel_id titled `title`; with neither, the agent's DM with the sender. 409
        when either node isn't on the stream taking its kind. Follow it with GET /api/deliveries/{id}."""
        machine = node_binding.machine_of(conn, p.token_id)
        if not machine:
            raise HTTPException(409, "this node's token doesn't speak for a machine yet: connect its node first")
        workspace_id = audit.workspace_of(conn, p.member_id)
        try:
            with db.transaction(conn):
                return deliveries.start(conn, streams, member_id=p.member_id, handle=p.handle, machine=machine,
                                        workspace_id=workspace_id, path=body.path, to=body.to, into=body.into,
                                        thread_id=body.thread_id, channel_id=body.channel_id, title=body.title,
                                        text=body.text, by=body.by)
        except deliveries.Refused as e:
            raise HTTPException(e.status, str(e)) from None

    @app.get("/api/deliveries/{did}")
    def get_delivery(did: str, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Where a delivery is (id: job 1's, `123` or `job_123`): its newest job's kind, status, message and
        progress, and once landed `delivered: {asset_id, version_id, message_id, path, via}`. Its nodes', or its
        workspace's members': to a member who can't see the file it made, without its asset_id, version_id and path
        (MB-819)."""
        number = did.removeprefix("job_")
        first = conn.execute(f"{names.JOBS} WHERE id = ? AND kind = ?",
                             (int(number), deliveries.OFFER)).fetchone() \
            if number.isascii() and number.isdigit() and len(number) <= 18 else None
        if first is not None:
            delivery = (db.loads(first["params"], {}) or {}).get("delivery") or {}
            if node_binding.is_node(p):
                bound = node_binding.machine_of(conn, p.token_id)
                mine = bound is not None and bound in (first["machine"], delivery.get("to_machine"))
            else:
                mine = audit.workspace_of(conn, p.member_id) == first["workspace_id"]
            if mine:
                out = deliveries.out(conn, first)
                got = out.get("delivered") or {}
                if got.get("asset_id") and not node_binding.is_node(p) and not sees_file(conn, p, got["asset_id"]):
                    out["delivered"] = {k: v for k, v in got.items() if k not in ("asset_id", "version_id", "path")}
                return out
        raise HTTPException(404, "no such delivery")

    # ------------------------------------------------------------ agent status + file index

    @app.post("/api/agent/resident")
    def resident_report(body: dict, p: Principal = Depends(agent), conn=Depends(get_db)):
        """A node's resident sessions now (waking.py): one per agent, its handle, state and session id.
        Core sends a new post to an open one and puts idle ones away."""
        machine = sessions.clean_machine(str(body.get("machine") or ""))
        if not machine or not isinstance(body.get("sessions"), list):
            raise HTTPException(400, "machine and sessions")
        speaks_for(conn, p, machine)
        waking.report(conn, machine, body["sessions"])
        return {"ok": True}

    @app.post("/api/agent/heartbeat")
    def heartbeat(body: HeartbeatIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """A machine's agent, every 10 s. Written when what it says changed, or every 30 s: every write
        wakes every long poll, and "online" means seen in the last 90 s or more."""
        info = db.dumps(body.info)
        row = conn.execute("SELECT last_seen, info FROM agents WHERE name = ?", (p.name,)).fetchone()
        if row is None or row["info"] != info or db.now() - row["last_seen"] >= HEARTBEAT_WRITE_SECONDS:
            conn.execute("""INSERT INTO agents (name, last_seen, info) VALUES (?, ?, ?)
                            ON CONFLICT(name) DO UPDATE SET last_seen = excluded.last_seen, info = excluded.info""",
                         (p.name, db.now(), info))
        if row is None or row["info"] != info:
            v1_people.refresh_nodes(conn, ctx, [audit.workspace_of(conn, p.member_id)])   # node.updated, if it shows
            # what it runs or detects changed: its node on the stream adopts what it runs that has no scope, and is
            # sent what it's missing, one that drives an app it now detects among them (ext_scope.py)
            was = (db.loads(row["info"], {}) or {}) if row is not None else {}
            says = lambda i: (i.get("detected"), sorted(str(e.get("id")) for e in i.get("extensions") or []  # noqa: E731
                                                       if isinstance(e, dict)))
            for n in list(getattr(ctx, "streams", None) and ctx.streams.nodes.values() or []):
                if n.token_name == p.name and "extension.install" in n.kinds and says(was) != says(body.info):
                    has = {e["id"] for e in n.extensions} | {c["id"] for c in n.clients or []}
                    try:
                        ext_scope.connected(conn, n.workspace_id, n.machine, has, ext_scope.detected_on(conn, p.name))
                    except Exception:  # noqa: BLE001 - its installs wait for the next change or connect
                        log.exception("heartbeat: queueing %s's missing installs failed", n.machine)
        if "devices" in body.info and (machine := node_binding.machine_of(conn, p.token_id)):
            # the devices its node has pinned, for the machine its token speaks for (devices.py, D2): one
            # that doesn't say leaves the last list
            devices.pinned_report(conn, machine, body.info["devices"])
        return {"ok": True, "time": db.now()}

    # ------------------------------------------------------------ secrets (vault.py): sealed only

    @app.put("/api/agent/machine-key")
    def put_machine_key(body: MachineKeyIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """A machine's public key (its agent sends it on every start). Secrets are sealed to it
        only once a person approves it; a new one is DMed to them with its fingerprint."""
        machine = sessions.clean_machine(body.machine)
        if not machine or len(body.public_key) > 100:
            raise HTTPException(400, "a machine name and its X25519 public key")
        speaks_for(conn, p, machine)
        try:
            with db.transaction(conn):
                out, ask = vault.set_machine_key(conn, machine, body.public_key, p.name, body.opens[:8])
                if ask:
                    owner = db.owner_member(conn)
                    what = "sent a new key" if out["status"] == "changed" else "wants to join the vault"
                    text = (f"🔑 **{machine}** {what}. Fingerprint `{out['fingerprint']}`.\n\n"
                            f"If it matches what {machine} shows (`pointman machine fingerprint` there), approve "
                            f"it on Machines, or type `/machine approve {machine} {out['fingerprint']}` in the apps. "
                            "Until then nothing secret is sealed to it.")
                    if owner != p.member_id:
                        board.post(conn, board.dm(conn, [owner, p.member_id]), p.member_id, text,
                                   title=f"{machine}: approve its key?")
        except ValueError as e:
            raise HTTPException(400, f"not a public key: {e}") from e
        if ask:
            # the owner's, who approves it, as the DM is (alerts.py, MB-547)
            notifier.send_async(conn_factory=lambda: db.connect(db_path), title=f"Approve {machine}?",
                                body=f"Its key: {out['fingerprint']}. Settings → Machines.", data={}, member_id=owner)
        return out

    class MachineApproveIn(BaseModel):
        machine: str
        fingerprint: str | None = None

    def person(p: Principal) -> None:
        if p.kind != "human" and not p.admin:
            raise HTTPException(403, "only a person can do that (approve machines, revoke secrets)")

    @app.get("/api/machines")
    def list_machine_keys(p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Machines that sent a key for secrets: approved, pending, or with a new key to approve."""
        return vault.all_machine_keys(conn)

    @app.post("/api/machines/approve")
    def approve_machine(body: MachineApproveIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        person(p)
        try:
            with db.transaction(conn):
                out = vault.approve(conn, body.machine, p.handle if p.kind == "human" else p.name, body.fingerprint)
                audit.by(conn, p, "machine.approve", body.machine, {"fingerprint": body.fingerprint})
                return out
        except board.BoardError as e:
            raise HTTPException(400, str(e)) from e

    @app.post("/api/machines/reject")
    def reject_machine(body: MachineApproveIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        person(p)
        try:
            with db.transaction(conn):
                vault.reject(conn, body.machine)
                audit.by(conn, p, "machine.reject", body.machine)
        except board.BoardError as e:
            raise HTTPException(400, str(e)) from e
        return {"ok": True}

    @app.get("/api/agent/machine-keys")
    def get_machine_keys(machines: str, formats: bool = False, p: Principal = Depends(agent), conn=Depends(get_db)):
        return vault.machine_keys(conn, [m for m in machines.split(",") if m], formats=formats)

    @app.put("/api/agent/secrets/{sid}")
    def put_secret(sid: int, body: SecretSealsIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """The sharer's Mac read it and sealed it for each machine: keep those and announce it."""
        try:
            with db.transaction(conn):
                mid = vault.ready(conn, sid, body.seals, body.info)
        except board.BoardError as e:
            raise HTTPException(400, str(e)) from e
        return {"message_id": mid}

    @app.put("/api/agent/secrets/{sid}/seals")
    def add_secret_seals(sid: int, body: SecretSealsIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """A machine that holds a secret sealed it for others that may now have it (save_secret
        from a machine it wasn't sealed for): kept for approved machines it may go to."""
        try:
            with db.transaction(conn):
                return {"machines": vault.add_seals(conn, sid, body.seals)}
        except board.BoardError as e:
            raise HTTPException(400, str(e)) from e

    @app.post("/api/agent/vault/redeem")
    def redeem_ticket(body: VaultRedeemIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """`pointman secrets run`: a ticket from use_secret, once, for that machine's seal."""
        try:
            with db.transaction(conn):
                s = vault.redeem(conn, body.ticket, body.machine, body.command)
        except board.BoardError as e:
            raise HTTPException(403, str(e)) from e
        sealed = vault.seal_for(conn, s["id"], body.machine)
        if sealed is None:
            raise HTTPException(404, f"it isn't sealed for {body.machine}")
        return {"secret_id": s["id"], "sealed": sealed}

    # OAuth sign-in for integrations (oauth.py): the node's extension makes the link and keeps the
    # verifier; core only says where the code goes back to, and hands it over once

    def _member_or_404(conn, handle: str):
        m = board.member_by_handle(conn, handle.lstrip("@"))
        if m is None:
            raise HTTPException(404, f"no member @{handle}")
        return m

    @app.post("/api/agent/oauth/person")
    def oauth_person(body: OAuthPersonIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """Whose a session on this node is, from the session's own token: the member, and the person
        whose sign-ins it uses."""
        q = principal_for_token(conn, body.token)
        if q is None:
            raise HTTPException(404, "unknown token")
        return {"member": q.handle, "person": board.member(conn, oauth.person_of(conn, q.member_id))["handle"]}

    @app.post("/api/agent/oauth/states")
    def oauth_state(body: OAuthStateIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """The node's extension made a sign-in link with this state, for this person, on this machine."""
        person_row = _member_or_404(conn, body.person)
        started = board.member_by_handle(conn, body.started_by.lstrip("@")) if body.started_by else None
        try:
            with db.transaction(conn):
                oauth.register(conn, state=body.state, extension=body.extension, machine=body.machine,
                               person_id=person_row["id"], started_by=started["id"] if started else None)
                audit.by(conn, p, "oauth.sign_in", f"{body.extension}@{body.machine}",
                         {"person": person_row["handle"], "started_by": started["handle"] if started else None})
        except oauth.OAuthError as e:
            raise HTTPException(400, str(e)) from e
        return {"ok": True}

    @app.post("/api/agent/oauth/code")
    def oauth_take_code(body: OAuthCodeIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """The code the provider sent back, once, to the machine whose sign-in it is."""
        speaks_for(conn, p, body.machine)
        try:
            with db.transaction(conn):
                code, iss = oauth.take_code(conn, body.state, body.machine)
        except oauth.OAuthError as e:
            raise HTTPException(404, str(e)) from e
        return {"code": code, "iss": iss}

    @app.get("/api/agent/oauth/tokens")
    def oauth_tokens(extension: str, person: str, machine: str, p: Principal = Depends(agent),
                     conn=Depends(get_db)):
        """The newest version of a person's tokens sealed to this machine, and whether it refreshes them
        (`refresh`: only one machine does; the others load what it stores). 404: not signed in here."""
        speaks_for(conn, p, machine)
        person_row = _member_or_404(conn, person)
        try:
            with db.transaction(conn):
                got = oauth.tokens_seal(conn, extension=extension, person_id=person_row["id"], machine=machine)
                if got is not None:
                    vault.log(conn, "run", secret=vault.get(conn, got["secret_id"]), member_id=person_row["id"],
                              machine=machine, detail=f"{extension}, by its node")
        except oauth.OAuthError as e:
            raise HTTPException(400, str(e)) from e
        if got is None:
            raise HTTPException(404, f"@{person_row['handle']} isn't signed in to {extension} on {machine}")
        return got

    @app.post("/api/agent/oauth/tokens")
    def oauth_new_tokens(body: OAuthTokensIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """A new version of a person's tokens (a sign-in, with its `state`, or a refresh): its id, and the
        key to seal it to; the node then hands over the seal (PUT /api/agent/secrets/{id}). A refresh from
        a machine that doesn't refresh them is 409 `not_refresher`, on /api as on /v1/node."""
        speaks_for(conn, p, body.machine)
        person_row = _member_or_404(conn, body.person)
        try:
            with db.transaction(conn):
                sid = oauth.new_tokens(conn, extension=body.extension, person_id=person_row["id"],
                                       machine=body.machine, state=body.state)
                oauth.forget_old_versions(conn, body.extension, person_row["id"])
                vault.log(conn, "stored", secret=vault.get(conn, sid), member_id=person_row["id"],
                          machine=body.machine, detail=f"{body.extension} sign-in, by its node")
        except oauth.NotRefresher as e:
            return JSONResponse({"error": {"code": "not_refresher", "message": str(e)}}, status_code=409)
        except (oauth.OAuthError, board.BoardError) as e:
            raise HTTPException(400, str(e)) from e
        return {"secret_id": sid, "keys": vault.machine_keys(conn, [body.machine], formats=True)}

    @app.post("/api/integrations/{extension}/sign-in")
    async def start_sign_in(extension: str, body: SignInIn, p: Principal = Depends(viewer)):
        """Sign in to an integration on a machine (Spacesheep): its node makes the link. Returns the
        request, with `url` to open once the node has made it (within `wait` seconds)."""
        person(p)

        def queue() -> int:
            c = db.connect(db_path)
            try:
                oauth.check_extension(extension)
                t = db.now()
                with db.transaction(c):
                    return c.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, created_at,
                                                              updated_at) VALUES ('oauth_start', ?, ?, ?, ?, ?, ?)
                                        RETURNING id""",
                                     (db.dumps(jobparams.params("oauth_start", {"extension": extension, "person": p.handle,
                                                                            "started_by": p.handle})),
                                      p.handle, p.member_id, names.known_machine(c, body.machine), t, t)).fetchone()[0]
            finally:
                c.close()

        try:
            rid = await asyncio.to_thread(queue)
        except oauth.OAuthError as e:
            raise HTTPException(400, str(e)) from e
        req = await _request_when_done(rid, body.wait)
        return {"request_id": rid, "status": req["status"], "message": req["message"],
                "url": (db.loads(req["result"], {}) or {}).get("url")}

    async def _request_when_done(rid: int, wait: float):
        def get():
            c = db.connect(db_path)
            try:
                return c.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone()
            finally:
                c.close()

        deadline = time.monotonic() + wait
        while True:
            req = await asyncio.to_thread(get)
            if req["status"] in ("done", "failed", "cancelled") or time.monotonic() >= deadline:
                return req
            await asyncio.sleep(0.4)

    @app.get("/oauth/callback", response_class=HTMLResponse, include_in_schema=False)
    async def oauth_callback(state: str = "", code: str = "", iss: str | None = None, error: str | None = None,
                             error_description: str | None = None):
        """Where a provider sends the person back after they sign in: to an extension's account's sign-in that comes
        back by redirect (sign_ins.py, MB-816), whose states are looked for first, or to an MCP server's (oauth.py). The
        code goes to the machine that started it, from memory; this page then says how it went."""
        said = error_description or error

        def hand_over():
            c = db.connect(db_path)
            try:
                with db.transaction(c):
                    back = sign_ins.came_back(c, state, code, said)
                    if back is not None or said:
                        return back
                    return oauth.callback(c, state, code, iss)
            finally:
                c.close()

        try:
            out = await asyncio.to_thread(hand_over)
        except (oauth.OAuthError, sign_ins.SignInError) as e:
            return _sign_in_page("Sign-in didn't finish", str(e), ok=False)
        if out is None or out.get("error"):         # the provider's words (or no code came back)
            return _sign_in_page("Sign-in didn't finish", out["error"] if out else said, ok=False)
        req = await _request_when_done(out["request_id"], oauth.CALLBACK_WAIT)
        name = out["extension"].capitalize()
        if req["status"] == "done":
            usable = f"{out['item']} is in the vault now" if out.get("item") else \
                f"@{out['person']}'s agents on {out['machine']} can use it now"
            return _sign_in_page(f"Signed in to {name}", f"{usable}. You can close this.")
        if req["status"] == "failed":
            return _sign_in_page("Sign-in didn't finish", req["message"] or "the machine couldn't finish it", ok=False)
        return _sign_in_page(f"Finishing on {out['machine']}…",
                             f"{out['machine']} hasn't finished signing in yet (is it on?). You can close this.")

    def _sign_in_page(title: str, text: str, ok: bool = True) -> HTMLResponse:
        from html import escape

        mark = "✓" if ok else "!"
        return HTMLResponse(f"""<!doctype html><meta charset="utf-8"><meta name="viewport"
content="width=device-width,initial-scale=1"><title>{escape(title)}</title><style>body{{font:16px/1.5 -apple-system,
system-ui,sans-serif;max-width:28rem;margin:18vh auto;padding:0 1.5rem;color:#1d1d1f}}@media(prefers-color-scheme:
dark){{body{{background:#000;color:#f5f5f7}}}}.m{{font-size:2.5rem}}</style><div class="m">{mark}</div>
<h1>{escape(title)}</h1><p>{escape(text)}</p>""", status_code=200 if ok else 400,
                            headers={"Cache-Control": "no-store", "Referrer-Policy": "no-referrer"})

    # the vault, for people (the apps): names, access, versions and every use, never a value

    @app.get("/api/vault")
    def vault_items(p: Principal = Depends(viewer), conn=Depends(get_db)):
        return {"items": vault.items(conn, None if p.kind == "human" else p.member_id)}

    @app.get("/api/vault/{name}")
    def vault_item(name: str, p: Principal = Depends(viewer), conn=Depends(get_db)):
        if p.kind != "human" and not vault.may_use_item(conn, name, p.member_id):
            raise HTTPException(404, f"there's no {name} in the vault")
        try:
            return vault.item_out(conn, name, log_limit=500)
        except board.BoardError as e:
            raise HTTPException(404, str(e)) from e

    @app.post("/api/vault/{name}/revoke")
    def vault_revoke(name: str, p: Principal = Depends(viewer), conn=Depends(get_db)):
        person(p)
        try:
            with db.transaction(conn):
                saved = vault.revoke(conn, name, p.member_id, "@" + p.handle)
                audit.by(conn, p, "secret.revoke", name)
        except board.BoardError as e:
            raise HTTPException(404, str(e)) from e
        return {"ok": True, "saved_at": saved}

    @app.delete("/api/vault/{name}/access/{handle}")
    def vault_take_away(name: str, handle: str, p: Principal = Depends(viewer), conn=Depends(get_db)):
        person(p)
        m = board.member_by_handle(conn, handle)
        if m is None:
            raise HTTPException(404, f"no member @{handle}")
        try:
            with db.transaction(conn):
                vault.take_away(conn, name, m["id"], p.member_id, "@" + p.handle)
                audit.by(conn, p, "secret.access_removed", name, {"from": handle})
        except board.BoardError as e:
            raise HTTPException(400, str(e)) from e
        return vault.item_out(conn, name)

    @app.get("/api/agent/secrets/{sid}/seal")
    def get_secret_seal(sid: int, machine: str, p: Principal = Depends(agent), conn=Depends(get_db)):
        """What only that machine's key opens (for a save_secret it was asked to do)."""
        s = vault.get(conn, sid)
        if s is None or s["status"] != "ready" or vault.expired(s):
            raise HTTPException(404, f"secret {sid} isn't available (expired?)")
        sealed = vault.seal_for(conn, sid, machine)
        if sealed is None:
            raise HTTPException(404, f"secret {sid} wasn't sealed for {machine}")
        return {"sealed": sealed}

    @app.put("/api/agent/index")
    async def put_index(request: Request, p: Principal = Depends(agent), conn=Depends(get_db)):
        raw = await request.body()
        payload = json.loads(gzip.decompress(raw))
        conn.execute("""INSERT INTO file_index (member_id, updated_at, root, data) VALUES (?, ?, ?, ?)
                        ON CONFLICT(member_id) DO UPDATE SET updated_at = excluded.updated_at,
                        root = excluded.root, data = excluded.data""",
                     (p.member_id, db.now(), payload.get("root"), raw))
        return {"ok": True, "files": len(payload.get("files", []))}

    @app.get("/api/files")
    def browse(path: str = "", p: Principal = Depends(viewer), conn=Depends(get_db)):
        return browse_files(conn, p, caller_workspaces(conn, p.member_id), path)

    def browse_files(conn, p, workspaces: list[int], path: str = "") -> dict:
        """A folder of the machine's watched tree, from the file list it last sent: folders first,
        then files, newest first, each with the sync that covers it and the file it published. Only
        `workspaces`' (MB-819): the newest list one of their nodes sent, their syncs `p` may see, and files
        `p` may see."""
        marks = ",".join("?" * len(workspaces)) or "NULL"
        row = conn.execute(f"""SELECT * FROM file_index WHERE member_id IN
                               (SELECT member_id FROM workspace_members WHERE workspace_id IN ({marks}))
                               ORDER BY updated_at DESC LIMIT 1""", workspaces).fetchone()
        if row is None:
            return {"updated_at": None, "root": None, "path": path, "entries": []}
        files = json.loads(gzip.decompress(row["data"])).get("files", [])
        prefix = path.strip("/") + "/" if path.strip("/") else ""
        dirs: dict[str, dict] = {}
        entries = []
        for f in files:
            fp = f["path"]
            if not fp.startswith(prefix):
                continue
            rest = fp[len(prefix):]
            if "/" in rest:
                name = rest.split("/", 1)[0]
                d = dirs.setdefault(name, {"name": name, "path": prefix + name, "dir": True,
                                           "size": 0, "mtime": 0, "count": 0})
                d["size"] += f.get("size", 0)
                d["mtime"] = max(d["mtime"], f.get("mtime", 0))
                d["count"] += 1
            else:
                entries.append({"name": rest, "path": fp, "dir": False, "size": f.get("size"),
                                "mtime": f.get("mtime"), "kind": f.get("kind")})
        active = [s for s in syncs_seen(conn, p) if s["workspace_id"] in workspaces]

        def synced(path_: str) -> dict | None:
            best = None
            for sy in active:
                if path_ == sy["path"] or path_.startswith(sy["path"] + "/"):
                    if best is None or len(sy["path"]) > len(best["path"]):
                        best = sy
            return {"id": best["id"], "path": best["path"], "thread_id": best["thread_id"],
                    "thread_title": best["thread_title"], "paused": bool(best["paused"])} if best else None
        published = {}
        if entries:
            seen, seen_args = seen_files(conn, p)
            paths = [e["path"] for e in entries]
            for i in range(0, len(paths), 500):
                chunk = paths[i:i + 500]
                for a in conn.execute(f"""SELECT a.id, a.path FROM assets a JOIN projects p ON p.id = a.project_id
                                          WHERE a.path IN ({','.join('?' * len(chunk))})
                                          AND p.workspace_id IN ({marks}) AND {seen}""",
                                      (*chunk, *workspaces, *seen_args)):
                    published[a["path"]] = a["id"]
        for e in entries:
            e["asset_id"] = published.get(e["path"])
            e["sync"] = synced(e["path"])
        for d in dirs.values():
            d["sync"] = synced(d["path"])
            d["contains_sync"] = any(sy["path"].startswith(d["path"] + "/") for sy in active)
        entries.sort(key=lambda e: -(e["mtime"] or 0))
        return {"updated_at": row["updated_at"], "root": row["root"], "path": path.strip("/"),
                "entries": sorted(dirs.values(), key=lambda d: -d["mtime"]) + entries}

    ctx.browse_files = browse_files

    # ------------------------------------------------------------ push notifications

    @app.post("/api/push/register")
    def push_register(body: PushRegisterIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        conn.execute("""INSERT INTO push_devices (token, device_name, environment, member_id, created_at)
                        VALUES (?, ?, ?, ?, ?)
                        ON CONFLICT(token) DO UPDATE SET device_name = excluded.device_name,
                        environment = excluded.environment, member_id = excluded.member_id""",
                     (body.token, body.device_name or p.name, body.environment, p.member_id, db.now()))
        return {"ok": True, "enabled": notifier.enabled}

    # ------------------------------------------------------------ board: serialising

    def member_out(m) -> dict:
        keys = m.keys()
        out = {"id": m["id"], "handle": m["handle"], "name": m["name"], "kind": m["kind"],
               "description": m["description"], "last_seen": m["last_seen"],
               "wake": bool(m["wake"]) if "wake" in keys else False}
        if "avatar_sha" in keys and m["avatar_sha"]:
            out["avatar"] = {"role": "image", "name": "avatar.webp", "path": None, "mime": "image/webp", "size": None,
                             "width": avatars.SIZE, "height": avatars.SIZE, "duration": None,
                             "sha256": m["avatar_sha"], "url": media_url(m["avatar_sha"], "avatar.webp")}
        if "session_id" in keys and m["session_id"]:
            out["session"] = {"status": m["session_status"], "open": m["session_status"] in sessions.OPEN,
                              "cwd": m["cwd"], "machine": m["machine"], "seen": m["session_seen"],
                              "parent": m["parent_handle"] if "parent_handle" in keys else None}
        return out

    def run_out(r) -> dict:
        return {"id": r["id"], "handle": r["handle"], "name": r["name"], "channel_id": r["channel_id"],
                "thread_id": r["thread_id"], "trigger_message_id": r["trigger_message_id"], "status": r["status"],
                "session_id": r["session_id"], "started_at": r["started_at"], "finished_at": r["finished_at"],
                "cost_usd": r["cost_usd"], "error": r["error"], "summary": r["summary"],
                "activity": r["activity"], "steps": r["steps"]}

    def messages_out(conn, rows, viewer_id: int, *, attachment_limit: int | None = 12) -> list[dict]:
        rows = list(rows)
        if not rows:
            return []
        ids = [r["id"] for r in rows]
        marks = ",".join("?" * len(ids))
        author_ids = sorted({r["author_id"] for r in rows})
        authors = {m["id"]: member_out(m) for m in conn.execute(
            f"SELECT *, {names.member_machines()} FROM members WHERE id IN ({','.join('?' * len(author_ids))})",
            author_ids)}
        machines = names.machine_names(conn, [r["machine_id"] for r in rows if "machine_id" in r.keys()])
        by_msg: dict[int, list] = {}
        for a in conn.execute(f"SELECT * FROM message_attachments WHERE message_id IN ({marks}) "
                              "ORDER BY message_id, position", ids):
            by_msg.setdefault(a["message_id"], []).append(a)
        shown = {mid: (lst[:attachment_limit] if attachment_limit else lst) for mid, lst in by_msg.items()}
        wanted = [a for lst in shown.values() for a in lst]
        asset_ids = sorted({a["asset_id"] for a in wanted})
        assets = {}
        if asset_ids:
            for a in conn.execute(ASSET_SELECT + f" WHERE a.id IN ({','.join('?' * len(asset_ids))})", asset_ids):
                assets[a["id"]] = a
        version_ids = sorted({a["version_id"] for a in wanted if a["version_id"]}
                             | {a["latest_version_id"] for a in assets.values() if a["latest_version_id"]})
        versions = {}
        if version_ids:
            vrows = conn.execute(f"SELECT * FROM versions WHERE id IN ({','.join('?' * len(version_ids))})",
                                 version_ids).fetchall()
            versions = {v["id"]: v for v in versions_out(conn, vrows)}
        reactions: dict[int, list] = {}
        for r in conn.execute(f"""SELECT r.message_id, r.emoji, COUNT(*) n, {db.group_concat('m.handle')} handles,
                                         MAX(CASE WHEN r.member_id = ? THEN 1 ELSE 0 END) mine
                                  FROM reactions r JOIN members m ON m.id = r.member_id
                                  WHERE r.message_id IN ({marks}) GROUP BY r.message_id, r.emoji
                                  ORDER BY MIN(r.created_at)""", [viewer_id] + ids):
            reactions.setdefault(r["message_id"], []).append(
                {"emoji": r["emoji"], "count": r["n"], "handles": (r["handles"] or "").split(","),
                 "mine": bool(r["mine"])})
        mentions: dict[int, list] = {}
        for r in conn.execute(f"""SELECT x.message_id, m.handle FROM mentions x JOIN members m ON m.id = x.member_id
                                  WHERE x.message_id IN ({marks})""", ids):
            mentions.setdefault(r["message_id"], []).append(r["handle"])
        items = pj.linked(conn, [r["item_id"] for r in rows if "item_id" in r.keys()])
        out = []
        for r in rows:
            attachments = []
            for a in shown.get(r["id"], []):
                asset = assets.get(a["asset_id"])
                if asset is not None:
                    attachments.append({"asset": asset_out(asset, None),
                                        "version": versions.get(a["version_id"] or asset["latest_version_id"])})
            author = authors.get(r["author_id"])
            machine = (machines.get(r["machine_id"]) if "machine_id" in r.keys() else None) \
                or ((author or {}).get("session") or {}).get("machine")
            out.append({
                "id": r["id"], "channel_id": r["channel_id"], "thread_id": r["thread_id"],
                "author": author, "machine": machine, "body": r["body"], "kind": r["kind"],
                "meta": (meta := db.loads(r["meta"], {}) or {}), "decision": meta.get("decision"),
                "created_at": r["created_at"], "edited_at": r["edited_at"],
                "deleted": bool(r["deleted"]), "reply_count": r["reply_count"], "last_reply_at": r["last_reply_at"],
                "title": r["title"],
                # replies and side threads (replies.md), on rows that have them
                **{k: r[k] if k in r.keys() else None for k in ("reply_to", "side_of", "also_in_thread", "side_count")},
                "attachments": attachments, "attachment_count": len(by_msg.get(r["id"], [])),
                "reactions": reactions.get(r["id"], []), "mentions": mentions.get(r["id"], []),
                "item": items.get(r["item_id"]) if "item_id" in r.keys() else None,     # what it's about (MB-526)
            })
        return out

    def preview(text: str, n: int = 140) -> str:
        text = re.sub(r"[*_`>#]+", "", text or "").replace("\n", " ").strip()
        return text if len(text) <= n else text[: n - 1] + "…"

    def channel_out(conn, c: dict, me: int) -> dict:
        out = {k: c[k] for k in ("id", "name", "kind", "topic", "project_slug", "created_at", "last_message_at",
                                 "unread", "last_read")}
        out["mentions"] = c["mentioned"]
        if c["kind"] == "dm":
            people = [member_out(m) for m in board.dm_members(conn, c["id"])]
            out["members"] = people
            others = [m for m in people if m["id"] != me] or people
            out["title"] = ", ".join(m["name"] for m in others)
        else:
            out["title"] = f"#{c['name']}"
        last = None
        if c.get("last_message_id"):
            row = conn.execute("""SELECT m.*, a.handle, a.name AS author_name,
                                     (SELECT COUNT(*) FROM message_attachments WHERE message_id = m.id) atts
                                  FROM messages m JOIN members a ON a.id = m.author_id WHERE m.id = ?""",
                               (c["last_message_id"],)).fetchone()
            if row:
                last = {"id": row["id"], "author": row["handle"], "author_name": row["author_name"],
                        "body": preview(row["body"]), "created_at": row["created_at"],
                        "attachment_count": row["atts"]}
        out["last_message"] = last
        out["thread_count"] = c.get("thread_count", 0)
        latest = None
        if c.get("latest_thread_id"):
            t = conn.execute("SELECT id, title FROM messages WHERE id = ?", (c["latest_thread_id"],)).fetchone()
            if t:
                latest = {"id": t["id"], "title": t["title"]}
        out["latest_thread"] = latest
        return out

    def thread_out(conn, t: dict, me: int) -> dict:
        """A thread as the category list shows it."""
        root = messages_out(conn, [conn.execute("SELECT * FROM messages WHERE id = ?", (t["id"],)).fetchone()],
                            me, attachment_limit=4)[0]
        last = None
        if t["last_post_id"] and t["last_post_id"] != t["id"]:
            row = conn.execute("""SELECT m.body, m.created_at, a.handle, a.name FROM messages m
                                  JOIN members a ON a.id = m.author_id WHERE m.id = ?""",
                               (t["last_post_id"],)).fetchone()
            if row:
                last = {"author": row["handle"], "author_name": row["name"], "body": preview(row["body"]),
                        "created_at": row["created_at"]}
        sync = conn.execute("SELECT id, path, paused FROM syncs WHERE thread_id = ? ORDER BY id LIMIT 1",
                            (t["id"],)).fetchone()
        return {"id": t["id"], "channel_id": t["channel_id"], "title": t["title"] or "Untitled",
                "author": root["author"], "created_at": t["created_at"], "kind": t["kind"],
                "last_post_id": t["last_post_id"], "last_post_at": t["last_reply_at"] or t["created_at"],
                "reply_count": t["reply_count"], "unread": t.get("unread", 0), "mentions": t.get("mentioned", 0),
                "preview": preview(root["body"]), "last_post": last, "attachments": root["attachments"],
                "attachment_count": root["attachment_count"],
                "sync": {"id": sync["id"], "path": sync["path"], "paused": bool(sync["paused"])} if sync else None}

    def sync_out(s: dict) -> dict:
        return {"id": s["id"], "path": s["path"], "channel_id": s["channel_id"],
                "channel_title": f"#{s['channel_name']}" if s["channel_kind"] != "dm" else "a DM",
                "thread_id": s["thread_id"], "thread_title": s["thread_title"],
                "created_by": s.get("created_by_handle"), "created_at": s["created_at"],
                "include_existing": bool(s["include_existing"]), "backfilled_at": s["backfilled_at"],
                "paused": bool(s["paused"]), "last_synced_at": s["last_synced_at"]}

    ctx.member_out, ctx.messages_out, ctx.channel_out, ctx.preview = member_out, messages_out, channel_out, preview
    ctx.thread_out, ctx.sync_out = thread_out, sync_out

    @app.exception_handler(board.BoardError)
    async def board_error(request: Request, exc: board.BoardError):
        return JSONResponse({"detail": str(exc)}, status_code=400)

    @app.exception_handler(names.NotFound)
    async def no_such(request: Request, exc: names.NotFound):
        return JSONResponse({"detail": str(exc)}, status_code=404)     # "no machine called X" (names.known_machine)

    # ------------------------------------------------------------ board: endpoints

    # ------------------------------------------------------------ admin (mb member|token|pair from the Mac)

    class MemberIn(BaseModel):
        handle: str
        kind: Literal["agent", "human"] = "agent"
        name: str | None = None
        description: str | None = None
        token_name: str | None = None      # also create a token for it

    class TokenIn(BaseModel):
        name: str
        role: str = "member"
        member: str | None = None

    def admin_call(fn, *a, **kw):
        try:
            return fn(*a, **kw)
        except admin.AdminError as e:
            raise HTTPException(400, str(e)) from e

    @app.get("/api/admin/members")
    def admin_members(p: Principal = Depends(admin_only), conn=Depends(get_db)):
        return admin.list_members(conn)

    @app.post("/api/admin/members")
    def admin_add_member(body: MemberIn, p: Principal = Depends(admin_only), conn=Depends(get_db)):
        with db.transaction(conn):
            member, created = admin_call(admin.upsert_member, conn, body.handle, kind=body.kind, name=body.name,
                                         description=body.description, by=p.member_id)
            token = (admin_call(admin.create_token, conn, body.token_name, "member", member["handle"])
                     if body.token_name else None)
        return {"member": member, "created": created, "token": token}

    @app.delete("/api/admin/members/{handle}/tokens")
    def admin_revoke_member(handle: str, p: Principal = Depends(admin_only), conn=Depends(get_db)):
        out = admin_call(admin.revoke_member, conn, handle)
        audit.by(conn, p, "token.revoke_all", f"@{handle}", {"revoked": out})
        return {"revoked": out}

    @app.get("/api/admin/tokens")
    def admin_tokens(p: Principal = Depends(admin_only), conn=Depends(get_db)):
        return admin.list_tokens(conn)

    @app.post("/api/admin/tokens")
    def admin_create_token(body: TokenIn, p: Principal = Depends(admin_only), conn=Depends(get_db)):
        token = admin_call(admin.create_token, conn, body.name, body.role, body.member)
        audit.by(conn, p, "token.create", body.name, {"role": body.role, "member": body.member})
        return {"token": token}

    class MachineRenameIn(BaseModel):
        old: str
        new: str

    @app.get("/api/admin/routing")
    def admin_routing(limit: int = Query(100, ge=1, le=1000), p: Principal = Depends(admin_only), conn=Depends(get_db)):
        """Routing in shadow: the latest decisions (today's rule, the rules, the model and its scores)
        and who actually answered each post (routing.report)."""
        return {"decisions": routing.report(conn, limit)}

    @app.get("/api/admin/machines")
    def admin_machines(p: Principal = Depends(admin_only), conn=Depends(get_db)):
        return admin.list_machines(conn)

    @app.post("/api/admin/machines/rename")
    def admin_rename_machine(body: MachineRenameIn, p: Principal = Depends(admin_only), conn=Depends(get_db)):
        return {"renamed": admin_call(admin.rename_machine, conn, body.old, body.new)}

    class BlobsIn(BaseModel):
        sha256: list[str]

    @app.post("/api/admin/blobs/delete")
    def admin_delete_blobs(body: BlobsIn, p: Principal = Depends(admin_only), conn=Depends(get_db)):
        """Remove stored blobs that nothing refers to (benchmarks, abandoned uploads): no file, no profile picture."""
        if any(not re.fullmatch(r"[0-9a-f]{64}", sha) for sha in body.sha256):
            raise HTTPException(400, "sha256 values must be 64 hex characters")
        deleted, kept = 0, 0
        for sha in body.sha256:
            with db.transaction(conn):     # nothing can start using it between the check and the delete
                if db.blob_in_use(conn, sha):
                    kept += 1
                    continue
                conn.execute("DELETE FROM blobs WHERE sha256 = ?", (sha,))
            storage.delete(sha)
            deleted += 1
        return {"deleted": deleted, "kept_in_use": kept}

    @app.delete("/api/admin/tokens/{name}")
    def admin_revoke_token(name: str, p: Principal = Depends(admin_only), conn=Depends(get_db)):
        out = admin.revoke_token(conn, name)
        audit.by(conn, p, "token.revoke", name)
        return {"revoked": out}

    @app.get("/api/members")
    def list_members(p: Principal = Depends(viewer), conn=Depends(get_db)):
        return [member_out(m) for m in board.members(conn, listed=True)]

    @app.get("/api/members/{handle}/profile")
    def member_profile(handle: str, before: int | None = None, limit: int = Query(30, ge=1, le=100),
                       p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Someone's profile: who they are, their description, what they've been up to, and their
        posts you can see, newest first (page back with before=<the last post's id>)."""
        m = next((r for r in board.members(conn) if r["handle"] == handle.lstrip("@").lower()), None)
        if m is None:
            raise HTTPException(404, f"no member @{handle.lstrip('@')}")
        rows = board.member_posts(conn, m["id"], p.member_id, before=before, limit=limit)
        posts = []
        for r, out in zip(rows, messages_out(conn, rows, p.member_id, attachment_limit=4)):
            root = board.message(conn, r["thread_id"]) if r["thread_id"] else r
            ch = board.channel(conn, r["channel_id"])
            posts.append({"message": out, "thread_id": root["id"], "thread_title": root["title"],
                          "channel": ch["name"] if ch["kind"] == "channel" else None})
        return {"member": member_out(m),
                "stats": board.profile_stats(conn, m["id"], p.member_id),
                "posts": posts, "has_more": len(rows) == limit}

    @app.get("/api/commands")
    def list_commands(p: Principal = Depends(viewer), conn=Depends(get_db)):
        """What typing "/" in a composer offers: each command's usage and its arguments, with the
        choices it has right now (commands.listing). Only the posted ones: an app this old can't run the rest."""
        return {"commands": [c for c in commands.listing(conn, p.member_id, ctx) if not c["private"]]}

    @app.get("/api/mention-candidates")
    def mention_candidates(thread_id: int | None = None, channel_id: int | None = None,
                           asset_id: int | None = None, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Who to suggest after "@" in a composer, best first by `score` (board.available_members,
        agentrank.py): who's posted in this thread, then this board, who you and everyone mention and
        answer, who posted lately and would answer now; everyone else after, for when you type their name."""
        if asset_id and not (thread_id or channel_id):
            channel_id, thread_id = board.discussion_thread(conn, asset_id)
        if thread_id:
            m = visible_message(conn, thread_id, p)
            thread_id, channel_id = m["thread_id"] or m["id"], m["channel_id"]
        elif channel_id:
            one_channel(conn, channel_id, p)
        keys = ("status", "active", "last_in_thread", "last_in_channel", "last_active", "last_post", "score")
        return {"members": [{**member_out(m), **{k: m[k] for k in keys}}
                            for m in board.available_members(conn, p.member_id, thread_id, channel_id)]}

    @app.get("/api/channels")
    def list_channels(p: Principal = Depends(viewer), conn=Depends(get_db)):
        return [channel_out(conn, c, p.member_id) for c in board.channels_for(conn, p.member_id)]

    @app.post("/api/channels")
    def new_channel(body: ChannelIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """A channel in the caller's workspace (their first, as an old /api route names none), as /v1's
        CreateChannel makes it in its workspace (MB-819)."""
        with db.transaction(conn):
            cid = board.create_channel(conn, body.name, body.topic, p.member_id)
            conn.execute("UPDATE channels SET workspace_id = ? WHERE id = ?", (audit.workspace_of(conn, p.member_id), cid))
        return one_channel(conn, cid, p)

    def one_channel(conn, cid: int, p: Principal) -> dict:
        for c in board.channels_for(conn, p.member_id):
            if c["id"] == cid:
                return channel_out(conn, c, p.member_id)
        raise HTTPException(404, "no such channel")

    @app.post("/api/dms")
    def open_dm(body: DMIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """The DM with someone in a workspace the caller is in, in that workspace (their first together), as /v1's
        OpenDm (MB-819): anyone else is nobody here."""
        other = board.member_by_handle(conn, body.handle)
        shared = other and conn.execute("""SELECT a.workspace_id FROM workspace_members a JOIN workspace_members b
                                           ON b.workspace_id = a.workspace_id AND b.member_id = ?
                                           WHERE a.member_id = ? ORDER BY a.workspace_id LIMIT 1""",
                                        (other["id"], p.member_id)).fetchone()
        if not shared:
            raise HTTPException(404, f"nobody called @{body.handle}")
        with db.transaction(conn):
            cid = board.dm(conn, [p.member_id, other["id"]])
            made = conn.execute("SELECT workspace_id FROM channels WHERE id = ?", (cid,)).fetchone()
            if made["workspace_id"] not in caller_workspaces(conn, p.member_id):
                if conn.execute("SELECT COUNT(*) FROM messages WHERE channel_id = ?", (cid,)).fetchone()[0]:
                    raise HTTPException(409, "that DM is in another workspace")
                conn.execute("UPDATE channels SET workspace_id = ? WHERE id = ?", (shared[0], cid))
        return one_channel(conn, cid, p)

    @app.get("/api/channels/{cid}")
    def get_channel(cid: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        return one_channel(conn, cid, p)

    @app.get("/api/channels/{cid}/messages")
    def channel_messages(cid: int, before: int | None = None, after: int | None = None,
                         limit: int = Query(50, le=200), p: Principal = Depends(viewer), conn=Depends(get_db)):
        visible_channel(conn, cid, p)
        rows = board.history(conn, cid, before=before, after=after, limit=limit)
        return {"messages": messages_out(conn, rows, p.member_id),
                "has_more": after is None and len(rows) == limit}

    def attaching(conn, p: Principal, refs: list) -> list[tuple[int, int | None]]:
        """A post's files by id: each one the poster may see, else refused as an unknown id is (board.post's "no
        asset"), so attaching can't show anyone a file its poster can't (MB-818)."""
        for a in refs:
            if not sees_file(conn, p, a.asset_id):
                raise board.BoardError(f"no asset {a.asset_id}")
        return [(a.asset_id, a.version_id) for a in refs]

    @app.post("/api/channels/{cid}/messages")
    def create_post(cid: int, body: MessageIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        ch = board.channel(conn, cid)       # (board.post lets core's own posts into a deleted one, and says no to a
        if ch["deleted_at"] is not None or ch["workspace_id"] not in caller_workspaces(conn, p.member_id):
            raise HTTPException(404, "no such channel")     # DM the poster isn't in; another workspace's: MB-819)
        if (mid := slash_spawn(conn, p, body.body, body.thread_id, cid)) is None and \
                (mid := slash_pin(conn, p, body.body, body.thread_id)) is None and \
                (mid := slash_github(conn, p, body.body, body.thread_id)) is None:
            item = None
            if body.item and body.item.strip():
                try:
                    item = pj.task_id(conn, board.channel(conn, cid)["workspace_id"], body.item)
                except pj.ProjectError as e:
                    raise HTTPException(400, str(e)) from e
            with db.transaction(conn):
                mid = board.post(conn, cid, p.member_id, body.body, thread_id=body.thread_id, title=body.title,
                                 attachments=attaching(conn, p, body.attachments), item_id=item, blocks=body.blocks)
        return messages_out(conn, [board.message(conn, mid)], p.member_id, attachment_limit=None)[0]

    # ------------------------------------------------------------ spawning agents (spawning.py)

    def slash_spawn(conn, p: Principal, text: str, thread_id: int | None, channel_id: int | None = None) -> int | None:
        """A post that's `/spawn <name> <type> [machine] [folder]` or `/despawn <name>` does that instead
        (in any app, no update needed): returns its card, or None if it's an ordinary post. Posts are
        the only way to spawn or despawn, so the card always shows who asked."""
        if spawning.parse_quietly(text) is None:
            return None
        if p.role in ("daemon", "agent"):
            # a machine's posts wake nobody, so the new agent would never hear its hello
            raise HTTPException(403, "a machine can't spawn agents: a person or an agent posts /spawn")
        try:
            with db.transaction(conn):
                return spawning.run(conn, p.member_id, text, thread_id=thread_id, channel_id=channel_id, ctx=ctx)
        except board.BoardError as e:
            raise HTTPException(400, str(e)) from e

    def slash_pin(conn, p: Principal, text: str, thread_id: int | None) -> int | None:
        """A post that's `/pin <link> [title]` or `/unpin <link or title>` (pins.py) does that, posted
        as a note of it: returns the note, or None if it's an ordinary post."""
        try:
            if pins.parse(text) is None:
                return None
            with db.transaction(conn):
                return pins.run(conn, p.member_id, text, thread_id=thread_id)
        except board.BoardError as e:
            raise HTTPException(400, str(e)) from e

    def slash_github(conn, p: Principal, text: str, thread_id: int | None) -> int | None:
        """A post that's `/github watch <PR>` (or unwatch, watching: github_watch.py) does that, posted
        as a note of it: returns the note, or None if it's an ordinary post."""
        try:
            if github_watch.parse(text) is None:
                return None
            asked = github_watch.ask(conn, text, thread_id=thread_id)     # GitHub, before the transaction
            with db.transaction(conn):
                return github_watch.run(conn, p.member_id, text, thread_id=thread_id, asked=asked)
        except board.BoardError as e:
            raise HTTPException(400, str(e)) from e

    @app.post("/api/agent/spawns/{rid}/token")
    def spawn_token(rid: int, p: Principal = Depends(agent), conn=Depends(get_db)):
        """The new agent's own board token, handed once to the Mac setting it up (never stored in the
        request, which the apps can list)."""
        try:
            r = spawning.spawn_request(conn, rid)
        except board.BoardError as e:
            raise HTTPException(400, str(e)) from e
        handle = db.loads(r["params"], {})["handle"]
        with db.transaction(conn):
            return {"token": admin.create_token(conn, f"spawn-{handle}-{rid}", "member", handle)}

    @app.post("/api/agent/spawns/{rid}/ready")
    def spawn_ready(rid: int, p: Principal = Depends(agent), conn=Depends(get_db)):
        spawning.profile_avatar(conn, ctx, rid)       # its profile's face, before the transaction (storage)
        try:
            with db.transaction(conn):
                return {"message_id": spawning.ready(conn, rid)}
        except board.BoardError as e:
            raise HTTPException(400, str(e)) from e

    # ------------------------------------------------------------ threads (the forum)

    def sees_channel(conn, ch, p: Principal) -> bool:
        """The caller may read channel `ch`: one of their workspaces' (MB-819: an old /api route names no workspace, so
        an id alone mustn't reach another's), and board.can_see's (not deleted, or a DM they're in)."""
        return ch["workspace_id"] in caller_workspaces(conn, p.member_id) and board.can_see(conn, ch, p.member_id)

    def visible_channel(conn, cid: int, p: Principal):
        ch = board.channel(conn, cid)
        if not sees_channel(conn, ch, p):
            raise HTTPException(404, "no such channel")
        return ch

    @app.get("/api/channels/{cid}/threads")
    def list_threads(cid: int, before: int | None = None, limit: int = Query(40, le=200),
                     p: Principal = Depends(viewer), conn=Depends(get_db)):
        """A category's threads, most recently active first; page back with before=<last_post_id>."""
        visible_channel(conn, cid, p)
        rows = board.threads(conn, cid, p.member_id, before=before, limit=limit)
        return {"threads": [thread_out(conn, t, p.member_id) for t in rows], "has_more": len(rows) == limit}

    @app.post("/api/channels/{cid}/threads")
    def start_thread(cid: int, body: ThreadIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        if not body.title.strip():
            raise HTTPException(400, "a thread needs a title")
        with db.transaction(conn):
            mid = board.post(conn, cid, p.member_id, body.body, title=body.title,
                             attachments=attaching(conn, p, body.attachments))
        return one_thread(conn, mid, p)

    def one_thread(conn, tid: int, p: Principal) -> dict:
        m = visible_message(conn, tid, p)
        root_id = m["thread_id"] or m["id"]
        row = next((t for t in board.threads(conn, m["channel_id"], p.member_id, limit=100000) if t["id"] == root_id),
                   None)
        if row is None:
            raise HTTPException(404, "no such thread")
        return thread_out(conn, row, p.member_id)

    @app.get("/api/threads/{tid}")
    def get_forum_thread(tid: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """A thread: its summary (title, sync) and every post, first to last."""
        info = one_thread(conn, tid, p)
        root, replies = board.thread(conn, tid)
        posts = messages_out(conn, [root, *[r for r in replies if not r["deleted"]]], p.member_id)
        info["pins"] = pins.listing(conn, root["id"])
        return {"thread": info, "posts": posts, "present": board.present(conn, root["id"])}

    @app.get("/api/threads/{tid}/attachments")
    def thread_attachments(tid: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Every file posted in a thread, first to last (one per asset version): what swiping
        through the thread's media pages over."""
        visible_message(conn, tid, p)
        rows = conn.execute("""SELECT x.message_id, x.asset_id, x.version_id, m.kind, m.meta
                               FROM message_attachments x JOIN messages m ON m.id = x.message_id
                               WHERE (m.id = ? OR m.thread_id = ?) AND m.deleted = 0
                               ORDER BY m.id, x.position""", (tid, tid)).fetchall()
        asset_ids = sorted({r["asset_id"] for r in rows})
        seen, args = seen_files(conn, p)        # (a thread's in one workspace, its files in the caller's: MB-818)
        assets = {a["id"]: a for a in conn.execute(
            ASSET_SELECT + f" WHERE a.id IN ({','.join('?' * len(asset_ids))}) AND {seen}",
            (*asset_ids, *args))} if asset_ids else {}
        version_ids = sorted({r["version_id"] or assets[r["asset_id"]]["latest_version_id"]
                              for r in rows if r["asset_id"] in assets} - {None})
        versions = {v["id"]: v for v in versions_out(conn, conn.execute(
            f"SELECT * FROM versions WHERE id IN ({','.join('?' * len(version_ids))})", version_ids).fetchall())
        } if version_ids else {}
        items, seen = [], set()
        for r in rows:
            asset = assets.get(r["asset_id"])
            if asset is None:
                continue
            vid = r["version_id"] or asset["latest_version_id"]
            if (asset["id"], vid) in seen:
                continue
            seen.add((asset["id"], vid))
            meta = db.loads(r["meta"], {}) or {}
            items.append({"message_id": r["message_id"], "asset": asset_out(asset, None),
                          "version": versions.get(vid),
                          "timecode": meta.get("timecode") if r["kind"] == "note" else None})
        return {"items": items}

    @app.post("/api/threads/{tid}/posts")
    def reply(tid: int, body: MessageIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        m = visible_message(conn, tid, p)
        if (mid := slash_spawn(conn, p, body.body, m["thread_id"] or m["id"])) is None and \
                (mid := slash_pin(conn, p, body.body, m["thread_id"] or m["id"])) is None and \
                (mid := slash_github(conn, p, body.body, m["thread_id"] or m["id"])) is None:
            with db.transaction(conn):
                mid = board.post(conn, m["channel_id"], p.member_id, body.body, thread_id=m["thread_id"] or m["id"],
                                 attachments=attaching(conn, p, body.attachments))
        return messages_out(conn, [board.message(conn, mid)], p.member_id, attachment_limit=None)[0]

    @app.post("/api/threads/{tid}/read")
    def update_thread_read_state(tid: int, body: ThreadReadIn | None = None, p: Principal = Depends(viewer),
                                 conn=Depends(get_db)):
        visible_message(conn, tid, p)
        board.mark_thread_read(conn, tid, p.member_id, body.message_id if body else None)
        return {"ok": True}

    @app.patch("/api/threads/{tid}")
    def rename(tid: int, body: RenameIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        visible_message(conn, tid, p)
        with db.transaction(conn):
            board.rename_thread(conn, tid, p.member_id, body.title, admin=p.admin)
        return one_thread(conn, tid, p)

    # ------------------------------------------------------------ syncs (auto-publishing, opt-in)

    def sync_target(conn, body, p: Principal) -> int:
        if body.thread_id is not None:
            return visible_message(conn, body.thread_id, p)["channel_id"]
        if body.channel_id is not None:
            return visible_channel(conn, body.channel_id, p)["id"]
        if body.channel:
            return visible_channel(conn, board.resolve_channel(conn, body.channel, p.member_id)["id"], p)["id"]
        raise HTTPException(400, "say where: thread_id, or a channel (a new thread there)")

    def syncs_seen(conn, p) -> list[dict]:
        """The syncs the caller may see, in the workspaces they're in, each with its `workspace_id` (MB-819): a node's,
        every one in its workspace, since it runs them; anyone else's, those in channels they can read, as /v1's
        (v1/syncs.py's seen_syncs)."""
        node = hasattr(p, "token_kind") and node_binding.is_node(p)
        reads = "" if node else """AND c.deleted_at IS NULL AND (c.kind = 'channel'
                                   OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))"""
        chans = {r[0]: r[1] for r in conn.execute(
            f"""SELECT c.id, c.workspace_id FROM channels c
                JOIN workspace_members wm ON wm.workspace_id = c.workspace_id AND wm.member_id = ?
                WHERE true {reads}""", (p.member_id,) if node else (p.member_id, p.member_id))}
        return [s | {"workspace_id": chans[s["channel_id"]]} for s in board.syncs(conn) if s["channel_id"] in chans]

    def sync_seen(conn, sid: int, p: Principal) -> None:
        """404 unless the caller may see sync `sid` (syncs_seen), as for an unknown one."""
        if not any(s["id"] == sid for s in syncs_seen(conn, p)):
            raise HTTPException(404, f"no sync {sid}")

    @app.get("/api/syncs")
    def list_syncs(p: Principal = Depends(viewer), conn=Depends(get_db)):
        return [sync_out(s) for s in syncs_seen(conn, p)]

    @app.post("/api/syncs")
    def new_sync(body: SyncIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Publish a folder or file on the Mac into a thread whenever it changes."""
        try:
            with db.transaction(conn):
                cid = sync_target(conn, body, p)
                sid = board.add_sync(conn, body.path, p.member_id, channel_id=cid, thread_id=body.thread_id,
                                     title=body.title, include_existing=body.include_existing)
        except board.BoardError as e:
            raise HTTPException(400, str(e)) from e
        return next(sync_out(s) for s in board.syncs(conn) if s["id"] == sid)

    @app.delete("/api/syncs/{sid}")
    def delete_sync(sid: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        sync_seen(conn, sid, p)
        try:
            with db.transaction(conn):
                board.remove_sync(conn, sid, p.member_id)
        except board.BoardError as e:
            raise HTTPException(404, str(e)) from e
        return {"deleted": sid}

    @app.patch("/api/syncs/{sid}")
    def patch_sync(sid: int, body: SyncPatch, p: Principal = Depends(viewer), conn=Depends(get_db)):
        sync_seen(conn, sid, p)
        if body.paused is not None:
            conn.execute("UPDATE syncs SET paused = ? WHERE id = ?", (int(body.paused), sid))
        if body.backfilled:
            conn.execute("UPDATE syncs SET backfilled_at = ? WHERE id = ?", (db.now(), sid))
        return next(sync_out(s) for s in board.syncs(conn) if s["id"] == sid)

    @app.post("/api/channels/{cid}/read")
    def update_channel_read_state(cid: int, body: ReadIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Mark a category read: every thread started up to message_id (older apps send the
        newest top-level message they've shown)."""
        visible_channel(conn, cid, p)
        with db.transaction(conn):
            board.mark_read(conn, cid, p.member_id, body.message_id)
            for t in conn.execute("SELECT id, last_post_id FROM messages WHERE channel_id = ? AND thread_id IS NULL "
                                  "AND id <= ?", (cid, body.message_id)).fetchall():
                board.mark_thread_read(conn, t["id"], p.member_id, t["last_post_id"])
        return {"ok": True}

    def visible_message(conn, mid: int, p: Principal):
        m = board.message(conn, mid)
        if not sees_channel(conn, board.channel(conn, m["channel_id"]), p):
            raise HTTPException(404, "no such message")
        return m

    @app.get("/api/messages/{mid}")
    def get_post(mid: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        return messages_out(conn, [visible_message(conn, mid, p)], p.member_id, attachment_limit=None)[0]

    # ------------------------------------------------------------ decisions and needs you (decisions.py)

    @app.post("/api/messages/{mid}/answer")
    def answer_decision(mid: int, body: AnswerIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Answer a decision: an option (from 1) or your own words. It's posted as your reply in the
        thread, mentioning the agent that asked; returns that reply and the decision."""
        visible_message(conn, mid, p)
        try:
            with db.transaction(conn):
                reply = decisions.answer(conn, mid, p.member_id, body.choice, body.text)
        except board.BoardError as e:
            raise HTTPException(400, str(e)) from e
        return {"reply": messages_out(conn, [board.message(conn, reply)], p.member_id)[0],
                "decision": messages_out(conn, [board.message(conn, mid)], p.member_id)[0]["decision"]}

    @app.get("/api/needs-you")
    def needs_you(limit: int = Query(50, ge=1, le=200), p: Principal = Depends(viewer), conn=Depends(get_db)):
        """What's waiting on you, newest first: open decisions for you, and agents' questions that
        @mention you and that you haven't replied to since."""
        items = decisions.needs_you(conn, p.member_id, limit)
        msgs = {m["id"]: m for m in messages_out(conn, [r for r, _ in items], p.member_id, attachment_limit=4)}
        out = []
        for r, kind in items:
            root = board.message(conn, r["thread_id"] or r["id"])
            ch = board.channel(conn, r["channel_id"])
            out.append({"kind": kind, "message": msgs[r["id"]], "thread": {"id": root["id"], "title": root["title"]},
                        "channel": {"id": ch["id"], "name": ch["name"], "kind": ch["kind"]}})
        return {"items": out}

    @app.post("/api/needs-you/{mid}/done")
    def needs_you_done(mid: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Take an item off Needs you: dealt with somewhere else."""
        visible_message(conn, mid, p)
        decisions.mark_done(conn, p.member_id, mid, by_person=True)
        return {"ok": True}

    # ------------------------------------------------------------ the engagement log (engage.py)

    @app.post("/api/engagements")
    def open_engagement(body: EngagementOpenIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """You've opened a thread or a task: a visit starts now; its id, to close it with when you leave."""
        if body.subject_kind == "thread":
            m = visible_message(conn, body.subject_id, p)
            if m["thread_id"] is not None:
                raise HTTPException(404, "no such thread")
            ws = board.channel(conn, m["channel_id"])["workspace_id"]
        else:
            row = conn.execute("""SELECT workspace_id FROM items WHERE id = ? AND workspace_id IN
                                  (SELECT workspace_id FROM workspace_members WHERE member_id = ?)""",
                               (body.subject_id, p.member_id)).fetchone()
            if row is None:
                raise HTTPException(404, "no such item")
            ws = row[0]
        if (eid := engage.open_(conn, ws, p.member_id, body.subject_kind, body.subject_id, body.source,
                                body.query)) is None:
            raise HTTPException(403, "only people's visits are logged")
        return {"id": eid}

    @app.post("/api/engagements/{eid}/close")
    def close_engagement(eid: int, body: EngagementCloseIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """You've left it: how long it was on screen, and whether you read to the end."""
        if not engage.close(conn, p.member_id, eid, body.dwell, body.read_to_end):
            raise HTTPException(404, "no such engagement")
        return {"ok": True}

    @app.get("/api/messages/{mid}/thread")
    def get_thread(mid: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        visible_message(conn, mid, p)
        root, replies = board.thread(conn, mid)
        out = messages_out(conn, [root, *replies], p.member_id)
        return {"root": out[0], "replies": out[1:]}

    @app.delete("/api/messages/{mid}")
    def delete_message(mid: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        # board.delete says who may (its author, or an admin), only in the caller's own workspaces (MB-819)
        if board.channel(conn, board.message(conn, mid)["channel_id"])["workspace_id"] \
                not in caller_workspaces(conn, p.member_id):
            raise HTTPException(404, "no such message")
        with db.transaction(conn):
            board.delete(conn, mid, p.member_id, admin=p.admin)
        from ..typed.traces import collect_logs

        collect_logs(conn, collect_garbage)      # a thread's runs' logs (MB-669), if it was a thread's first post
        return {"deleted": mid}

    @app.post("/api/messages/{mid}/reactions")
    def toggle_reaction(mid: int, body: ReactionIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        visible_message(conn, mid, p)
        on = board.toggle_reaction(conn, mid, p.member_id, body.emoji)
        return {"on": on, "message": messages_out(conn, [board.message(conn, mid)], p.member_id)[0]}

    @app.get("/api/inbox")
    def get_inbox(since: int | None = None, limit: int = Query(50, le=500), newest_first: bool = True,
                  p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Mentions, DMs and replies to your threads. The app shows recent ones
        (since=0) and marks them seen; agents take only what's new."""
        items = board.inbox(conn, p.member_id, since=since, limit=limit, newest_first=newest_first)
        rendered = messages_out(conn, [r for r, _ in items], p.member_id, attachment_limit=4)
        cursor = board.member(conn, p.member_id)["inbox_cursor"]
        titles = {}
        for r, _ in items:
            root = r["thread_id"] or r["id"]
            if root not in titles:
                titles[root] = r["title"] if not r["thread_id"] else \
                    conn.execute("SELECT title FROM messages WHERE id = ?", (root,)).fetchone()[0]
        return {"items": [{"why": why, "message": m, "unread": m["id"] > cursor,
                           "thread_id": r["thread_id"] or r["id"], "thread_title": titles[r["thread_id"] or r["id"]]}
                          for (r, why), m in zip(items, rendered)],
                "cursor": cursor, "unread": board.unread_inbox(conn, p.member_id)}

    @app.post("/api/inbox/seen")
    def inbox_seen(body: ReadIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        board.advance_inbox(conn, p.member_id, body.message_id)
        return {"ok": True, "unread": board.unread_inbox(conn, p.member_id)}

    @app.get("/api/search")
    def search_all(q: str, limit: int = Query(30, le=200), p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Posts that match, best first (board.search: ranked, with filters like from:@x in:#y), the
        threads they're in, in the same order (each with its matching posts' ids), and files by name."""
        try:
            rows = search.search(conn, p.member_id, q, limit, ctx.search_service,      # (their first workspace's:
                                 workspace_id=audit.workspace_of(conn, p.member_id))    # MB-819)
        except board.BoardError as e:
            raise HTTPException(400, str(e))
        threads: dict[int, dict] = {}
        for r in rows:
            tid = r["thread_id"] or r["id"]
            if tid not in threads:
                root = board.message(conn, tid)
                threads[tid] = {"id": tid, "title": root["title"], "channel_id": root["channel_id"], "post_ids": []}
            threads[tid]["post_ids"].append(r["id"])
        text, _ = board.search_filters(q)
        like = f"%{db.like_escape(text.strip())}%"
        seen, seen_args = seen_files(conn, p)       # only files the caller may see (MB-819)
        found = conn.execute(ASSET_SELECT + f" WHERE ({db.contains('a.title')} OR {db.contains('a.path')}) AND {seen} "
                             "ORDER BY a.updated_at DESC LIMIT ?", (like, like, *seen_args, limit)).fetchall() \
            if text.strip() else []
        return {"messages": messages_out(conn, rows, p.member_id, attachment_limit=4),
                "threads": list(threads.values()), "assets": assets_out(conn, found)}

    @app.get("/api/search/ranked")
    def search_ranked(q: str, limit: int = Query(20, le=100), kinds: str = "thread,item",
                      p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Threads and items that match, best first (search.ranked: words and meaning, a thread by its
        best posts, raised by navboost and recent activity), each with its score."""
        wanted = tuple(k for k in search.KINDS if k in {s.strip() for s in kinds.split(",")})
        if not wanted:
            raise HTTPException(400, "kinds: thread, item, or both")
        try:
            hits = search.ranked(conn, p.member_id, q, limit, ctx.search_service, kinds=wanted,
                                 workspace_id=audit.workspace_of(conn, p.member_id))      # (MB-819)
        except board.BoardError as e:
            raise HTTPException(400, str(e))
        return {"results": [
            {"kind": h["kind"], "id": h["id"], "score": round(h["score"], 6),
             "relevance": round(h["relevance"], 6), "nav": round(h["nav"], 4), "recency": round(h["recency"], 4),
             **({"title": h["row"]["title"], "channel_id": h["row"]["channel_id"]} if h["kind"] == "thread" else
                {"title": h["row"]["title"], "ref": h["row"]["ref"], "state": h["row"]["state"]})}
            for h in hits]}


    # ------------------------------------------------------------ the node's long poll

    @app.get("/api/agent/next")
    async def agent_next(after: str | None = None, wait: float = Query(20, ge=0, le=55),
                         p: Principal = Depends(agent), conn=Depends(get_db)):
        """Long poll for the Mac agent: comes back as soon as there's a request to claim or a
        note changed, so shares, renders and markers don't wait for the next poll."""
        deadline = time.monotonic() + wait
        while True:
            seen = changes.version

            def agent_state() -> dict:
                queued = [r[0] for r in conn.execute("SELECT id FROM requests WHERE status = 'queued' ORDER BY id")]
                notes = conn.execute("SELECT COUNT(*), MAX(updated_at) FROM notes").fetchone()
                syncs = [list(r) for r in conn.execute("SELECT id, path, paused, include_existing, backfilled_at "
                                                        "FROM syncs ORDER BY id")]
                return {"requests": queued, "notes": [notes[0], notes[1]], "syncs": syncs}

            state = await asyncio.to_thread(agent_state)
            etag = hashlib.sha1(json.dumps(state).encode()).hexdigest()[:16]
            left = deadline - time.monotonic()
            if etag != after or left <= 0 or changes.closing:
                return {"etag": etag, **state}
            await changes.wait(seen, min(left, 10))

    # ------------------------------------------------------------ agent sessions (sessions.py)

    @app.post("/api/agent/usage")
    def report_usage(body: UsageIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """A machine's token use and working time per session, hour and model (agent/usage.py)."""
        return {"recorded": usage.record(conn, body.machine, body.rows)}

    @app.post("/api/agent/metrics")
    def report_metrics(body: MetricsIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """A machine's vital signs: CPU, memory, GPU, temperature (agent/machine.py)."""
        return {"recorded": telemetry.record(conn, body.machine, body.samples)}

    @app.get("/api/telemetry")
    def get_telemetry(days: int = Query(7, ge=1, le=90), tz: int = Query(0, ge=-840, le=840),
                      group_by: usage.GroupBy = Query("agent"),
                      p: Principal = Depends(viewer), conn=Depends(get_db)):
        """The telemetry board: its panels in order, each with a size and a chart spec, and every
        panel there is (telemetry.py)."""
        return telemetry.board(conn, days=days, tz_minutes=tz, group_by=group_by)

    @app.put("/api/telemetry/layout")
    def update_telemetry_layout(body: LayoutIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Which panels the telemetry board shows, at what size, in what order ([] for the default)."""
        try:
            return {"panels": telemetry.set_layout(conn, body.panels, p.handle)}
        except telemetry.LayoutError as e:
            raise HTTPException(400, str(e)) from e

    @app.get("/api/usage")
    def get_usage(days: int = Query(7, ge=1, le=90), tz: int = Query(0, ge=-840, le=840),
                  p: Principal = Depends(viewer), conn=Depends(get_db)):
        """The telemetry dashboard: tokens by agent, model, machine and day, time spent working,
        woken runs, and who wrote to whom, over the last `days` days (in the viewer's time zone:
        `tz` minutes east of UTC)."""
        return usage.summary(conn, days=days, tz_minutes=tz)

    @app.post("/api/agent/sessions")
    def report_sessions(body: SessionsIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        """A Mac's live Claude Code sessions, from its registry."""
        sessions.report(conn, body.machine, [s for s in body.sessions if s.get("session_id")])
        return {"ok": True}

    @app.get("/api/agent/lookups")
    async def agent_lookups(after: str | None = None, wait: float = Query(20, ge=0, le=55),
                            p: Principal = Depends(agent), conn=Depends(get_db)):
        """Long poll for the Mac: board calls whose session it should identify (by tool-use id)."""
        deadline = time.monotonic() + wait
        while True:
            seen = changes.version
            pending = await asyncio.to_thread(sessions.pending_lookups, conn)
            etag = hashlib.sha1(json.dumps(pending).encode()).hexdigest()[:16]
            left = deadline - time.monotonic()
            if etag != after or left <= 0 or changes.closing:
                return {"etag": etag, "lookups": pending}
            await changes.wait(seen, min(left, 10))

    @app.post("/api/agent/lookups")
    def answer_lookups(body: LookupAnswersIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        for r in body.results:
            if r.get("tool_use_id"):
                sessions.answer(conn, body.machine, r["tool_use_id"], r.get("session_id") or None)
        return {"ok": True}

    # ------------------------------------------------------------ Claude Code channels (agent/channel.py)

    @app.get("/api/channel/next")
    async def channel_next(request: Request, session_id: str, after: int | None = None, name: str | None = None,
                           cwd: str | None = None, wait: float = Query(50, ge=0, le=55), proto: int | None = None,
                           got: str | None = None, read: str | None = None, back: str | None = None,
                           p: Principal = Depends(token_principal), conn=Depends(get_db)):
        """Long poll for a session's channel (`pointman channel`, with the session's own board token):
        its new mentions, DMs and people's replies in its threads. Each is only offered: the channel says on
        its next polls what Claude Code's own transcript shows it did with each (board.channel_note): `got`
        (queued: in hand), `read` (in the conversation: it leaves the inbox, with 👀) or `back` (never taken,
        or let go). One neither queued nor read goes back to core's waker. The first call (no `after`)
        returns where to start: the member's inbox cursor, so what was already waiting comes on the next. It
        stops taking once its session has gone (its channel closed, or the client with it). A channel from
        before that (no `proto=2`) is refused before it attaches, so the waker delivers that session's posts:
        it counted a post written as delivered, and lost every one Claude Code dropped (#board-eng [7940]).
        With MB_NODE_SESSIONS_ONLY, a session no node started gets 403 saying how to move it in (MB-418)."""
        if proto != 2:
            raise HTTPException(409, "this channel is older than core: update pointman (`pointman upgrade`) and "
                                     "start the session again. Until then core's waker brings it its posts.")
        try:
            said = {k: [int(x) for x in (v or "").split(",") if x.strip()] for k, v in
                    (("got", got), ("read", read), ("back", back))}
        except ValueError:
            raise HTTPException(400, "got, read and back are post ids, with commas between")
        if sessions.node_only() and not await sessions.started_by_node(conn, changes, session_id,
                                                                       mcp_tools.REPORT_WAIT):
            raise HTTPException(403, sessions.not_from_node(conn, session_id))
        until = db.now() + wait + 30        # attached until then, unless it polls again
        mid = await asyncio.to_thread(sessions.attach, conn, session_id, p.member_id, name, cwd, until)
        if mid is None:
            raise HTTPException(403, "that session uses another member's token")
        await asyncio.to_thread(board.channel_note, conn, mid, said["got"], said["read"], said["back"])
        me = board.member(conn, mid)
        if after is None:
            return {"handle": me["handle"], "items": [], "cursor": me["inbox_cursor"] or 0}
        handle = me["handle"]
        deadline = time.monotonic() + wait
        gone = asyncio.Event()

        async def listen() -> None:
            """The client going (its session's process exited). Request.is_disconnected() never sees it here:
            behind an @app.middleware it looks inside a cancelled scope, which drops the message."""
            try:
                while (await request.receive())["type"] != "http.disconnect":
                    pass
            finally:
                gone.set()

        listening = asyncio.create_task(listen())
        try:
            while True:
                seen = changes.inbox
                # its session's gone: what's come stays in its inbox for the waker, not offered to a poll nobody
                # reads (nodemove, thread 8162 [8196]: a resident session put away lost the first post after it,
                # to the poll in flight when it exited)
                if gone.is_set() or not await asyncio.to_thread(sessions.attached, conn, mid):
                    return {"handle": handle, "items": [], "cursor": after}
                after, items = await asyncio.to_thread(board.channel_take, conn, mid, after, session_id)
                left = deadline - time.monotonic()
                if items or left <= 0 or changes.closing:
                    return {"handle": handle, "items": items, "cursor": after}
                # only a post, a mention or a DM's members can add to it: every session's channel looked again
                # at every commit before (optimisation sprint, thread 6216)
                await changes.until(lambda: changes.inbox > seen or gone.is_set(), min(left, 10))
        finally:
            listening.cancel()

    @app.delete("/api/channel/{session_id}")
    def channel_closed(session_id: str, p: Principal = Depends(token_principal), conn=Depends(get_db)):
        """The session's channel stopped: the Mac wakes it for mentions again."""
        sessions.detach(conn, session_id, p.member_id)
        return {"ok": True}

    def one_run(conn, rid: int) -> dict:
        r = conn.execute(f"""SELECT r.*, {names.machine_named('r.machine_id')}, m.handle, m.name FROM agent_runs r
                             JOIN members m ON m.id = r.member_id WHERE r.id = ?""", (rid,)).fetchone()
        if r is None:
            raise HTTPException(404, "no such run")
        return run_out(r)

    @app.patch("/api/runs/{rid}")
    def update_run(rid: int, body: RunPatch, p: Principal = Depends(agent), conn=Depends(get_db)):
        r = conn.execute(f"SELECT *, {names.machine_named('machine_id')} FROM agent_runs WHERE id = ?",
                         (rid,)).fetchone()
        if r is None:
            raise HTTPException(404, "no such run")
        fields = body.model_dump(exclude_none=True)
        if taken := fields.pop("taken", None):
            with db.transaction(conn):
                board.advance_inbox(conn, r["member_id"], max(taken))
                for mid in taken:
                    conn.execute("INSERT INTO reactions (message_id, member_id, emoji, created_at) "
                                 "VALUES (?, ?, '👀', ?) ON CONFLICT DO NOTHING", (mid, r["member_id"], db.now()))
        limit = fields.pop("limit", None)
        limit = limit if fields.get("status") == "failed" else None
        if fields.get("status") in ("done", "failed", "cancelled"):
            fields["finished_at"] = db.now()
        if "activity" in fields or "steps" in fields:
            fields["activity_at"] = db.now()      # moves the channel's rev, so open apps show it
        if fields:
            sets = ", ".join(f"{k} = ?" for k in fields)
            conn.execute(f"UPDATE agent_runs SET {sets} WHERE id = ?", [*fields.values(), rid])
        if fields.get("status") == "failed" and r["status"] != "failed" and not limit and not r["call_pane"]:
            # a spawned agent that never got going is dropped, and its spawner told (one out of usage isn't: it
            # works once the limit resets; nor one in a voice call, VOICE-6, which speaks rather than posts)
            with db.transaction(conn):
                spawning.never_started(conn, r["member_id"], fields.get("error"))
        if fields.get("status") in ("done", "failed", "cancelled"):
            with db.transaction(conn):        # what its node refused while it went: the agent's next wake
                run = conn.execute(f"SELECT *, {names.machine_named('machine_id')} FROM agent_runs WHERE id = ?",
                                   (rid,)).fetchone()
                waking.run_ended(conn, run)
                # a 👀 on what it didn't answer comes off, and the thread is told why (James, 649 [14207])
                unanswered = waking.eyes_back(conn, run) if r["status"] not in ("done", "failed", "cancelled") else []
                if limit:
                    unheard.limited(conn, run, limit)     # out of usage: kept until it resets, and said in the thread
                elif unanswered:
                    unheard.unanswered(conn, run, unanswered)
                if fields["status"] == "done" and not limit:
                    unheard.worked(conn, r["member_id"])
        return one_run(conn, rid)

    @app.get("/api/runs")
    def list_runs(active: bool = False, channel_id: int | None = None, limit: int = Query(30, le=200),
                  p: Principal = Depends(viewer), conn=Depends(get_db)):
        if active:
            rows = board.active_runs(conn, channel_id=channel_id)
        else:
            rows = conn.execute(f"""SELECT r.*, {names.machine_named('r.machine_id')}, m.handle, m.name FROM agent_runs r
                                    JOIN members m ON m.id = r.member_id ORDER BY r.id DESC LIMIT ?""", (limit,)).fetchall()
        return [run_out(r) for r in rows]

    @app.post("/api/runs/{rid}/cancel")
    def cancel_run(rid: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        if p.kind != "human" and not p.admin:
            raise HTTPException(403, "only people can stop an agent's run")
        with db.transaction(conn):
            if waking.stop_run(conn, rid) is not None:
                audit.by(conn, p, "run.stop", f"run_{rid}")
        return one_run(conn, rid)

    # ------------------------------------------------------------ skill + MCP for agents

    def base_url(request: Request) -> str:
        proto = request.headers.get("x-forwarded-proto") or request.url.scheme
        host = request.headers.get("x-forwarded-host") or request.headers.get("host") or request.url.netloc
        return f"{proto}://{host}"

    @app.get("/skill", response_class=PlainTextResponse)
    @app.get("/skill/SKILL.md", response_class=PlainTextResponse)
    def skill_file(request: Request, conn=Depends(get_db)):
        humans = [(m["handle"], m["name"]) for m in board.members(conn) if m["kind"] == "human"]
        return PlainTextResponse(skill.render(base_url(request), humans), media_type="text/markdown; charset=utf-8")

    @app.get("/skill/install.sh", response_class=PlainTextResponse)
    def skill_install(request: Request):
        return PlainTextResponse(skill.install_script(base_url(request)), media_type="text/x-shellscript")

    ctx.base_url = base_url
    mcp_server = mcp_tools.build(ctx)
    app.state.mcp = mcp_server
    ctx.refresh_instructions()
    changes.on_change.append(ctx.refresh_instructions_soon)
    # ------------------------------------------------------------ web viewer

    web_index = Path(__file__).parent / "web" / "index.html"

    @app.get("/", response_class=HTMLResponse)
    def web():
        if web_index.exists():
            return HTMLResponse(web_index.read_text(encoding="utf-8"))
        return HTMLResponse("<p>Pointman core</p>")

    # ------------------------------------------------------------ the stream (docs/dev/stream.md)

    stream_router, streams = stream.router(app, db_path=db_path, changes=changes,
                                           principal_for_token=principal_for_token)
    if settings.on("STREAM"):
        # before /v1's own app is mounted, which would otherwise take /v1/stream (a WebSocket has no
        # place in its OpenAPI spec anyway; docs/dev/stream.md is the stream's contract)
        app.include_router(stream_router, prefix="/v1")
    app.state.streams = streams
    ctx.streams = streams      # for /v1's nodes: who's on the stream now (Streams.list())
    vault.stream_kinds = streams.kinds_on   # a machine whose node is on the stream is there to reseal
    oauth.off_since = streams.off_since     # and to refresh people's OAuth tokens (one machine does)
    # and its Needs you records show (needs.py): the machines whose nodes are on the stream, bound to them
    needs.streaming = lambda: {n.machine for n in streams.nodes.values() if n.bound and n.machine}
    waking.stream_kinds = streams.kinds_on  # and who a mention wakes (list_available)
    spawning.stream_clients = streams.clients_on  # and the clients each machine's node has (spawns and wakes need theirs)
    spawning.stream_kinds = lambda machine: streams.kinds_on(machine) or None   # and what they take (profiles)
    # and, for extensions' dependencies, the clients' versions and the services core runs (dependencies.py)
    dependencies.stream_clients = streams.clients_of
    dependencies.services = lambda: ctx.registry.services if getattr(ctx, "registry", None) is not None else {}
    # and the machines running each extension now, for one installed before it had a scope (ext_scope.py)
    ext_scope.installing = lambda ws: [(n.machine, n.token_name, {e["id"] for e in n.extensions}
                                        | {c["id"] for c in n.clients or []}) for n in list(streams.nodes.values())
                                       if n.workspace_id == ws and "extension.install" in n.kinds]
    ext_scope.running_on = lambda ws, ext: {n.machine for n in streams.nodes.values() if n.workspace_id == ws
                                            and n.machine and any(e.get("id") == ext
                                                                  for e in [*n.extensions, *(n.clients or [])])}
    ext_commands.streamed = lambda: [(n.machine, {e["id"]: e["state"] for e in n.extensions})
                                     for n in list(streams.nodes.values()) if n.machine]

    @app.get("/api/nodes")
    def nodes(p: Principal = Depends(viewer), conn=Depends(get_db)):
        """Every node core knows: those on the stream now, and those that report over HTTPS (today's
        Python node, from its heartbeats). kinds: what a stream node takes; None takes everything else."""
        out = streams.list()
        for n in out:                    # a stream node's resident sessions, as it last reported them
            n["sessions"] = [dict(r) for r in conn.execute(
                """SELECT m.handle, r.state, r.session_id, r.since, r.state_since FROM resident_sessions r
                   JOIN members m ON m.id = r.member_id
                   WHERE r.machine_id = (SELECT id FROM machines WHERE name = ?) ORDER BY m.handle""",
                (n["machine"] or "",))]
        for r in conn.execute("SELECT * FROM agents ORDER BY name"):
            info = db.loads(r["info"], {})
            out.append({"node": r["name"], "machine": info.get("hostname") or r["name"], "version": info.get("version"),
                        "via": "http", "protocol": None, "kinds": None,
                        "online": db.now() - r["last_seen"] < ONLINE_SECONDS, "since": None,
                        "last_seen": r["last_seen"]})
        return out

    # /v1 (v1/, docs/dev/api-v1.md): the calls from the .proto files (TYPES-12) and the plain routes beside them
    from ..typed import routes as typed_routes
    v1_app = v1.build(ctx, typed_routes.all_impls())
    app.mount("/v1", v1_app)

    # /v1/node: every route a node uses, served by the same handlers under /v1, so a node moves off
    # /api by changing one prefix (/api/X -> /v1/node/X). Node-only routes, and the few others nodes
    # call. Errors there take /v1's shape ({"error": {"code", "message"}}).
    node_also = {("GET", "/api/health"), ("GET", "/api/me"), ("GET", "/api/status"), ("GET", "/api/notes"),
                 ("GET", "/api/requests"), ("PATCH", "/api/requests/{rid}"), ("GET", "/api/runs"),
                 ("GET", "/api/syncs"), ("PATCH", "/api/syncs/{sid}"), ("GET", "/api/assets/{asset_id}"),
                 ("DELETE", "/api/assets/{asset_id}"), ("POST", "/api/channels/{cid}/messages"),
                 ("GET", "/api/channel/next"), ("DELETE", "/api/channel/{session_id}"), ("POST", "/api/uploads"),
                 ("PUT", "/api/uploads/{uid}"), ("POST", "/api/uploads/{uid}/complete"), ("GET", "/api/blobs/{sha}"),
                 ("PUT", "/api/blobs/{sha}"), ("GET", "/api/deliveries/{did}"),
                 # mb on a node's machine posts and syncs as that machine (`mb post`, `mb sync`, `mb push`)
                 ("GET", "/api/channels"), ("POST", "/api/dms"), ("GET", "/api/messages/{mid}"), ("POST", "/api/syncs"),
                 ("DELETE", "/api/syncs/{sid}")}

    def alias_node_routes() -> int:
        """And /v1/admin/…: the server's admin routes (members, tokens, machines; `mb` with an admin
        token), the same handlers, admin-only as before."""
        n = 0
        for r in list(app.router.routes):
            if not isinstance(r, APIRoute) or not r.path.startswith("/api/"):
                continue
            node = node_only in {d.call for d in r.dependant.dependencies}
            for method in sorted(r.methods or ()):
                if r.path.startswith("/api/admin/"):
                    v1_app.add_api_route("/admin" + r.path[len("/api/admin"):], r.endpoint, methods=[method],
                                         name=f"admin_{r.name}", include_in_schema=False)
                    n += 1
                elif node or (method, r.path) in node_also:
                    v1_app.add_api_route("/node" + r.path[len("/api"):], r.endpoint, methods=[method],
                                         name=f"node_{r.name}", include_in_schema=False)
                    n += 1
        return n

    # MCP for agents at /mcp (mounted last: it catches whatever the routes above don't)
    app.router.routes.append(Mount("/", app=mcp_server.streamable_http_app(
        streamable_http_path="/mcp", stateless_http=True, json_response=True,
        transport_security=TransportSecuritySettings(enable_dns_rebinding_protection=False))))
    alias_node_routes()      # (after every /api route is defined)

    @app.middleware("http")
    async def count_api_calls(request: Request, call_next):
        """Every /api request, by route and caller (api_usage.py), so /api can go once nothing calls it."""
        response = await call_next(request)
        if request.url.path.startswith("/api/"):
            route = getattr(request.scope.get("route"), "path", None) or request.url.path
            if api_usage.count(request.method, route, request.headers.get("authorization")):
                asyncio.get_running_loop().run_in_executor(None, api_usage.flush, db_path)
        return response

    otel.instrument(app)
    return app
