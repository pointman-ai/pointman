"""The long-running agent.

Threads:
- watcher: file system events under `root` mark paths dirty
- main: stability checks, periodic full scans, the Mac file index, requests from the phone
- two workers: "heavy" (video, 3D) and "light" (images, audio, pages), so a long
  proxy doesn't hold up concept art
- resolve: every Resolve call (status, renders, stills, markers)
- heartbeat: tells the server the Mac is alive and what it's doing
"""

import fcntl
import hashlib
import json
import logging
import os
import platform
import queue
import shutil
import signal
import subprocess
import tempfile
import threading
import time
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor
from concurrent.futures import TimeoutError as FutureTimeout
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path

import watchfiles

from .. import __version__
from ..extensions.host import ExtensionError
from . import otel, pages, sequences, sign_in, vault
from . import machine as agent_machine
from . import sessions as agent_sessions
from . import usage as agent_usage
from .client import Client, ServerError
from .config import CACHE_DIR, MAC, STATE_DIR, AgentConfig, kind_of, moved
from .extensions import NodeExtensions, ResolveViaExtension, wanted
from .health import Health
from .integrations import McpIntegrations
from .publisher import Publisher
from .resolve import ResolveBridge, ResolveUnavailable, hid_idle_seconds, snapshot_digest
from .state import State
from . import wake
from .wake import Waker

log = logging.getLogger("messageboard.agent")

HEAVY = {"video", "model"}
SEQUENCE_WAIT = 3   # x stable_seconds: a render writing frames must pause at least this long
SEQUENCE_MIN_INTERVAL = 600   # republish a growing sequence at most every 10 minutes
MAX_ATTEMPTS = 3
LATE_WAITS = (0.5, 1.5, 3, 5, 8, 12)   # after the quick look: when to look again for a call it missed
LOOKUP_BUDGET = 3.0     # the board waits 3.5 s for an answer: past this, answer "not found yet" and keep looking
LOOKUP_EXECUTOR = ProcessPoolExecutor   # looks run outside the agent's process (see sessions.resolve)
# Stopping (a restart, a takeover): the main loop finishes its step and cleans up, but Python then
# waits for every worker (a stuck lookup process, a pool's queued parts, a long scan), so an agent
# told to stop could hang for minutes holding the lock, and the new one never started. Past this
# many seconds it exits regardless: everything it was doing resumes in the next agent.
STOP_GRACE = 10.0
# A takeover waits this long for the old agent to let go of the lock, then kills it.
TAKEOVER_WAIT = 20.0


@dataclass
class Job:
    kind: str                       # file | sequence | resolve_render | resolve_still
    rel: str | None = None
    caption: str | None = None
    by: str | None = None
    request: dict | None = None
    params: dict = field(default_factory=dict)
    sync_id: int | None = None      # published because this sync covers it: posted in its thread


class Agent:
    def __init__(self, cfg: AgentConfig, *, since: float | None = None):
        self.cfg = cfg
        if not cfg.dailies or not MAC:      # Resolve and keeping awake (caffeinate) are the Mac's dailies
            cfg.resolve = False
            cfg.keep_awake = "never"
        # the dailies' watching and publishing, unless the Rust node's dailies extension does them now
        # (agent.toml's `moved`): Resolve and the notes its markers come from stay here either way
        self.publishing = cfg.dailies and not moved(cfg, "dailies")
        self.client = Client(cfg.server, cfg.token, parallel=cfg.upload_parallel,
                             part_size=cfg.upload_part_mb << 20)
        STATE_DIR.mkdir(parents=True, exist_ok=True)
        self.state = State(STATE_DIR / "state.db")
        self.publisher = Publisher(cfg, self.client, self.state)
        self.bridge = ResolveBridge() if cfg.resolve and ResolveBridge.installed() else None
        if cfg.resolve and "resolve" in wanted(cfg, STATE_DIR):
            try:
                self.bridge = ResolveViaExtension(cfg, STATE_DIR)
            except (ExtensionError, ValueError) as e:     # not installed, or a bad manifest
                log.warning("the Resolve extension can't start (%s): using the built-in bridge", e)
        self.secret_key = None          # this machine's key for secrets (setup_secrets)
        # extensions that bring an MCP server (spacesheep): sessions reach them through this node
        self.integrations = McpIntegrations(cfg, STATE_DIR, self.client, key=lambda: self.secret_key)
        # runs granted one of these get it through this node (MB-256)
        from . import wake as _wake
        _wake.SERVED = lambda: {s["id"] for s in self.integrations.status() if s.get("state") == "running"}
        self.stop = threading.Event()
        self.lock = threading.Lock()
        self.dirty: set[str] = set()
        self.candidates: dict[str, tuple[int, float, float]] = {}
        self.queued: set[str] = set()
        # set by events_loop when the board has something for us (see there)
        self.kick = threading.Event()
        # folders/files published into threads when they change (from the board; see refresh_syncs)
        self.syncs: list[dict] = []
        self._syncs_lock = threading.Lock()
        self.want_requests = False
        self.want_notes = False
        self.live_events = True
        self.heavy: queue.Queue[Job] = queue.Queue()
        self.light: queue.Queue[Job] = queue.Queue()
        self.resolve_q: queue.Queue[Job] = queue.Queue()
        self.active: dict[str, dict] = {}
        self.resolve_status: dict = {"connected": False, "reason": "not checked yet"}
        self.pending_markers: dict[int, dict] = {}
        self._timeline_seen: dict[str, tuple[str, float]] = {}
        self.last_scan = 0.0
        self.last_error: str | None = None
        self.scan_now = threading.Event()
        self._index_hash = ""
        self._caffeinate: subprocess.Popen | None = None
        self._awake_lock = threading.Lock()
        if self.state.get("baseline") is None:
            self.state.set("baseline", time.time() - (since or 0))
        self.baseline = float(self.state.get("baseline"))
        self.pending_markers = {int(k): v for k, v in json.loads(self.state.get("pending_markers", "{}")).items()}
        self.waker = Waker(self.client, self.state)
        self.waker.machine = self.cfg.name
        self.waker.extensions_dir = self.cfg.extensions_dir     # where behaviours are installed (thread 2484)
        wake.BOARD_URL = self.client.server       # agents spawned from the board connect here
        # the other extensions (blender…): their kinds come in as requests. They may use files in the
        # dailies folder and this machine's agents' project folders, nowhere else
        self.ext_jobs = NodeExtensions(cfg, STATE_DIR, self.client, self.publisher, finish=self._finish,
                                       cancelled=self._cancelled, key=lambda: self.secret_key,
                                       roots=lambda: [a.dir for a in wake.load(self.waker.path).agents])
        self._credentials_at = 0.0
        self.waker.run_hooks = self.ext_jobs       # rota and the like pick each run's account ([sessions])
        self.sign_ins = sign_in.SignIns(self.ext_jobs, self.client, cfg.name, self._finish,
                                        counted=lambda: self.health.now.set())
        # node health: what this node runs and what each part needs; fixes when asked (thread 2255)
        self.health = Health(cfg, self.client, ext_jobs=self.ext_jobs, integrations=self.integrations,
                             state_dir=STATE_DIR, folders=lambda: [a.dir for a in wake.load(self.waker.path).agents],
                             busy=self._busy, restart_node=self._restart_node, finish=self._finish,
                             missing_behaviors=lambda: self.waker.missing_behaviors,
                             renew_sessions=self.waker.renew_resident)

    # ------------------------------------------------------------ scanning

    def walk(self):
        root = self.cfg.root
        stack = [root]
        while stack:
            d = stack.pop()
            try:
                it = os.scandir(d)
            except OSError:
                continue
            with it:
                for e in it:
                    rel = Path(e.path).relative_to(root).as_posix()
                    if self.cfg.ignored(e.name):
                        continue
                    try:
                        if e.is_dir(follow_symlinks=False):
                            stack.append(e.path)
                            continue
                        if not e.is_file(follow_symlinks=False) or kind_of(e.name) is None:
                            continue
                        st = e.stat()
                    except OSError:
                        continue
                    yield rel, st.st_size, st.st_mtime

    def full_scan(self) -> None:
        t0 = time.time()
        known = self.state.all_files()
        seen, index = [], []
        for rel, size, mtime in self.walk():
            index.append({"path": rel, "size": size, "mtime": round(mtime, 3), "kind": kind_of(rel)})
            row = known.get(rel)
            if row is None:
                if mtime < self.baseline:
                    seen.append((rel, size, mtime))
                else:
                    self.consider(rel, size, mtime)
            elif (row["size"], row["mtime"]) != (size, mtime):
                self.consider(rel, size, mtime)
            elif row["status"] == "failed" and row["attempts"] < MAX_ATTEMPTS \
                    and time.time() - row["updated_at"] > 600 * row["attempts"]:
                self.consider(rel, size, mtime, force=True)
            elif row["status"] in ("queued", "processing") and rel not in self.queued:
                self.consider(rel, size, mtime, force=True)   # interrupted by a restart
        if seen:
            self.state.mark_many_seen(seen)
        self.last_scan = time.time()
        log.info("scan: %d files in %.1fs, %d waiting to settle", len(index), time.time() - t0, len(self.candidates))
        self.upload_index(index)

    def upload_index(self, index: list[dict]) -> None:
        digest = hashlib.sha1(json.dumps(index, sort_keys=True).encode()).hexdigest()
        if digest == self._index_hash:
            return
        try:
            self.client.put_index(str(self.cfg.root), index)
            self._index_hash = digest
        except ServerError as e:
            log.warning("couldn't upload the file index: %s", e)

    # ------------------------------------------------------------ syncs

    def refresh_syncs(self) -> None:
        """Fetch the board's syncs; post what's there now for new ones that ask for it."""
        syncs = self.client._call("GET", "/v1/node/syncs") or []
        with self._syncs_lock:
            self.syncs = [s for s in syncs if not s["paused"]]
        for s in self.syncs:
            if s["include_existing"] and not s["backfilled_at"]:
                self.backfill_sync(s)

    def sync_for(self, rel: str) -> dict | None:
        """The most specific active sync covering a file (or a frame sequence's key)."""
        best = None
        with self._syncs_lock:
            for s in self.syncs:
                if rel == s["path"] or rel.startswith(s["path"] + "/"):
                    if best is None or len(s["path"]) > len(best["path"]):
                        best = s
        return best

    def backfill_sync(self, sync: dict) -> None:
        """A new sync that asked for what's already there: queue those files once."""
        base = self.cfg.root / sync["path"]
        files = [base] if base.is_file() else (sorted(p for p in base.rglob("*") if p.is_file()) if base.is_dir() else [])
        n = 0
        for f in files:
            rel = f.relative_to(self.cfg.root).as_posix()
            if not self.cfg.publishable(rel):
                continue
            st = f.stat()
            self.consider(rel, st.st_size, st.st_mtime, force=True)
            n += 1
        try:
            self.client._call("PATCH", f"/v1/node/syncs/{sync['id']}", json={"backfilled": True})
        except ServerError as e:
            log.warning("sync %s: %s", sync["id"], e)
        log.info("sync %s: queued %d existing files under %s", sync["id"], n, sync["path"])

    def consider(self, rel: str, size: int, mtime: float, *, force: bool = False) -> None:
        """A new or changed file: wait for it to settle, then publish it if a sync covers it."""
        if not force and not (self.cfg.publishable(rel) and self.sync_for(rel)):
            self.state.mark(rel, size, mtime, "skipped")
            return
        with self.lock:
            if rel in self.queued:
                return
            prev = self.candidates.get(rel)
            if prev is None or prev[:2] != (size, mtime):
                self.candidates[rel] = (size, mtime, time.time())

    def owned_by_page(self, rel: str, cache: dict | None = None) -> str | None:
        """Files an HTML page loads are published with the page, not on their own."""
        src = (self.cfg.root / rel).resolve()
        if kind_of(rel) == "page":
            return None
        cache = {} if cache is None else cache
        if src.parent not in cache:
            owned = {}
            for html in src.parent.glob("*.htm*"):
                for f in pages.owned_files(html):
                    owned.setdefault(f, html.name)
            cache[src.parent] = owned
        return cache[src.parent].get(src)

    def settle(self) -> None:
        now = time.time()
        with self.lock:
            dirty, self.dirty = self.dirty, set()
        for rel in dirty:
            try:
                st = (self.cfg.root / rel).stat()
            except OSError:
                continue
            row = self.state.file(rel)
            if row is None or (row["size"], row["mtime"]) != (st.st_size, st.st_mtime):
                self.consider(rel, st.st_size, st.st_mtime)
        ready = []
        with self.lock:
            for rel, (size, mtime, first) in list(self.candidates.items()):
                try:
                    st = (self.cfg.root / rel).stat()
                except OSError:
                    del self.candidates[rel]
                    continue
                if (st.st_size, st.st_mtime) != (size, mtime):
                    self.candidates[rel] = (st.st_size, st.st_mtime, now)
                elif now - first >= self.cfg.stable_seconds and now - mtime >= self.cfg.stable_seconds:
                    del self.candidates[rel]
                    ready.append((rel, size, mtime, first))
        if not ready:
            return
        # one directory listing and one page scan per folder per tick, however many files are ready
        owned_cache: dict = {}
        listings: dict[Path, list[Path]] = {}

        def listing(folder: Path) -> list[Path]:
            if folder not in listings:
                try:
                    listings[folder] = list(folder.iterdir())
                except OSError:
                    listings[folder] = []
            return listings[folder]

        frames_by_key: dict[str, list[tuple]] = {}
        for item in ready:
            rel, size, mtime, first = item
            owner = self.owned_by_page(rel, owned_cache)
            if owner:
                self.state.mark(rel, size, mtime, "skipped", error=f"part of {owner}")
                continue
            k = sequences.key_for(rel)
            if k:
                frames_by_key.setdefault(k[0], []).append(item)
            else:
                sync = self.sync_for(rel)
                self.enqueue(Job("file", rel=rel, sync_id=sync["id"] if sync else None))
        minimum = self.cfg.stable_seconds * SEQUENCE_WAIT
        for key, items in frames_by_key.items():
            folder = self.cfg.root / key.rpartition("/")[0]
            frames = sequences.frames(self.cfg.root, key, listing(folder))
            mtimes = []
            for f in frames:
                try:
                    mtimes.append(f.stat().st_mtime)
                except OSError:
                    pass
            newest = max(mtimes, default=0.0)
            wait = now - newest < sequences.quiet_window(mtimes, minimum)
            is_sequence = len(frames) >= sequences.MIN_FRAMES
            if is_sequence and not wait:
                last = float(self.state.get(f"sequence_published:{key}", "0"))
                wait = now - last < SEQUENCE_MIN_INTERVAL
            if wait:
                # a render may still be writing frames: look again later
                with self.lock:
                    for rel, size, mtime, first in items:
                        self.candidates[rel] = (size, mtime, first)
                continue
            if is_sequence:
                for rel, size, mtime, _ in items:
                    self.state.mark(rel, size, mtime, "skipped", error=f"frame of {key}")
                sync = self.sync_for(key)
                self.enqueue(Job("sequence", rel=key, sync_id=sync["id"] if sync else None))
            else:
                for rel, *_ in items:
                    self.enqueue(Job("file", rel=rel))

    def enqueue(self, job: Job) -> bool:
        """Queue a job; False if the same file or sequence is already queued."""
        if job.kind in ("file", "sequence"):
            with self.lock:
                if job.rel in self.queued:
                    return False
                self.queued.add(job.rel)
            if job.kind == "file":
                try:
                    st = (self.cfg.root / job.rel).stat()
                    self.state.mark(job.rel, st.st_size, st.st_mtime, "queued")
                except OSError:
                    pass
            heavy = job.kind == "sequence" or kind_of(job.rel) in HEAVY
            (self.heavy if heavy else self.light).put(job)
        else:
            self.resolve_q.put(job)
        self.update_awake()
        return True

    # ------------------------------------------------------------ workers

    def worker(self, name: str, q: queue.Queue) -> None:
        while not self.stop.is_set():
            try:
                job = q.get(timeout=1)
            except queue.Empty:
                continue
            self.active[name] = {"path": job.rel, "stage": "starting", "progress": None, "started": time.time()}
            self.update_awake()
            try:
                self.run_file_job(name, job)
            finally:
                self.active.pop(name, None)
                with self.lock:
                    self.queued.discard(job.rel)
                self.update_awake()

    def reporter(self, name: str, request: dict | None):
        last = [0.0]

        def report(stage: str, frac: float | None) -> None:
            if name in self.active:
                self.active[name].update(stage=stage, progress=frac)
            if request and time.time() - last[0] > 2:
                last[0] = time.time()
                try:
                    self.client.update_request(request["id"], progress=round((frac or 0) * 100, 1),
                                               message=stage)
                except ServerError:
                    pass
        return report

    def run_file_job(self, name: str, job: Job) -> None:
        rel = job.rel
        log.info("publishing %s", rel)
        try:
            if job.kind == "sequence":
                out = self.publisher.publish_sequence(rel, caption=job.caption, by=job.by,
                                                      report=self.reporter(name, job.request),
                                                      post={"sync_id": job.sync_id} if job.sync_id else None)
                self.state.set(f"sequence_published:{rel}", time.time())
                if out is None:
                    return
            else:
                params = (job.request or {}).get("params") or {}
                share = job.request and (params.get("channel_id") or params.get("thread_id"))
                post = ({"request_id": job.request["id"]} if share
                        else {"sync_id": job.sync_id} if job.sync_id else None)
                out = self.publisher.publish_file(rel, caption=job.caption, by=job.by,
                                                  report=self.reporter(name, job.request), post=post,
                                                  as_is=bool(params.get("as_is")))
        except Exception as e:  # noqa: BLE001 - one bad file mustn't stop the agent
            if self.stop.is_set():
                # stopped mid-upload: a request stays running, so the next start queues it again
                # (requeue_stale) and the upload resumes from the parts already sent
                log.info("stopped while publishing %s; it resumes next time", rel)
                return
            log.exception("failed: %s", rel)
            self.last_error = f"{rel}: {e}"
            if job.request:
                self._finish(job.request, "failed", str(e))
            return
        log.info("published %s as asset %s v%s%s", rel, out["asset_id"], out["number"],
                 " (unchanged)" if out.get("deduped") else "")
        if job.request:
            self._finish(job.request, "done", f"Published {Path(rel).name}", out)

    def _finish(self, request: dict, status: str, message: str, result: dict | None = None) -> None:
        try:
            self.client.update_request(request["id"], status=status, message=message[:500],
                                       progress=100 if status == "done" else None, result=result)
        except ServerError as e:
            log.warning("couldn't report request %s: %s", request["id"], e)

    # ------------------------------------------------------------ Resolve thread

    def resolve_loop(self) -> None:
        last_status = last_markers = last_auto = 0.0
        while not self.stop.is_set():
            try:
                job = self.resolve_q.get(timeout=2)
            except queue.Empty:
                job = None
            if job is not None:
                self.run_resolve_job(job)
            if self.bridge and time.time() - last_status > 10:
                last_status = time.time()
                try:
                    self.resolve_status = self.bridge.status()
                except Exception as e:  # noqa: BLE001
                    self.resolve_status = {"connected": False, "reason": str(e)}
            if self.bridge and self.pending_markers and time.time() - last_markers > 15:
                last_markers = time.time()
                self.apply_markers()
            if (self.bridge and self.cfg.auto_render_idle_minutes > 0 and self.resolve_status.get("connected")
                    and time.time() - last_auto > 60):
                last_auto = time.time()
                try:
                    self.maybe_auto_render()
                except Exception as e:  # noqa: BLE001 - never let this take the Resolve thread down
                    log.warning("auto render check failed: %s", e)

    def maybe_auto_render(self) -> None:
        """Queue a preview render when the open timeline has changed since the last
        render and neither it nor the Mac's keyboard/mouse has been touched for
        `auto_render_idle_minutes`."""
        sig = self.bridge.signature()
        if sig is None:
            return
        project, timeline, digest = sig
        key = f"{project}/{timeline}"
        now = time.time()
        seen = self._timeline_seen.get(key)
        if seen is None or seen[0] != digest:
            self._timeline_seen[key] = (digest, now)
            return
        idle = self.cfg.auto_render_idle_minutes * 60
        if self.state.get(f"rendered:{key}") == digest or now - seen[1] < idle:
            return
        if self.resolve_status.get("rendering") or not self.resolve_q.empty() or "resolve" in self.active:
            return
        if hid_idle_seconds() < idle:
            return
        log.info("auto render: %s changed and the Mac has been idle", key)
        self.enqueue(Job("resolve_render", params={
            "timeline": timeline, "auto": True,
            "caption": f"Automatic preview: the edit changed and the Mac was idle for {self.cfg.auto_render_idle_minutes}+ min"}))

    def run_resolve_job(self, job: Job) -> None:
        req = job.request
        name = "resolve"
        self.active[name] = {"path": f"Resolve: {job.kind.replace('resolve_', '')}", "stage": "starting",
                             "progress": None, "started": time.time()}
        self.update_awake()
        report = self.reporter(name, req)
        work = self.publisher.workdir()
        # asked for: the board posts it where it was asked (a render: the project's "Resolve previews" thread)
        post = {"request_id": req["id"]} if req else None
        try:
            if self.bridge is None:
                raise ResolveUnavailable("Resolve support is off or Resolve isn't installed")
            if job.kind == "resolve_render":
                self.publisher.check_disk()
                cancelled = lambda: req is not None and self._cancelled(req["id"])  # noqa: E731
                rendered, snap = self.bridge.render(
                    work, timeline=job.params.get("timeline"), height=int(job.params.get("height", 720)),
                    progress=lambda f: report("render", f), cancelled=cancelled)
                out = self.publisher.publish_render(rendered, snap, work, report, caption=job.params.get("caption"),
                                                    post=post)
                self.state.set(f"rendered:{snap['project']}/{snap['name']}", snapshot_digest(snap))
                message = f"Rendered {snap['name']}"
            else:
                png, info = self.bridge.still(work)
                out = self.publisher.publish_still(png, info, work, report, post=post)
                message = f"Frame at {info['timecode']}"
            if req:
                self._finish(req, "done", message, out)
        except Exception as e:  # noqa: BLE001
            log.exception("resolve job failed")
            if req:
                self._finish(req, "failed", str(e))
        finally:
            shutil.rmtree(work, ignore_errors=True)
            self.active.pop(name, None)
            self.update_awake()

    def _cancelled(self, rid: int) -> bool:
        try:
            return any(r["id"] == rid and r["status"] == "cancelled" for r in self.client.requests("cancelled"))
        except ServerError:
            return False

    def apply_markers(self) -> None:
        with self.lock:
            pending = list(self.pending_markers.items())
        for nid, note in pending:
            asset = note.get("asset") or {}
            parts = asset.get("path", "").split("/", 2)
            if len(parts) < 3:
                with self.lock:
                    self.pending_markers.pop(nid, None)
                continue
            try:
                info = self.bridge.apply_note(note, parts[1], parts[2])
            except ResolveUnavailable:
                return
            except Exception as e:  # noqa: BLE001
                info = {"marker": "failed", "error": str(e)}
            if info is None:
                continue   # its project isn't open in Resolve; try again later
            with self.lock:
                # a newer edit of the note may have arrived meanwhile: keep that one pending
                if self.pending_markers.get(nid) is note:
                    self.pending_markers.pop(nid)
            self.state.set_note_state(nid, note["updated_at"], json.dumps(info))
            try:
                self.client.note_synced(nid, info)
            except ServerError:
                pass
        with self.lock:
            self.state.set("pending_markers", json.dumps(self.pending_markers))

    # ------------------------------------------------------------ requests and notes

    def poll_requests(self) -> None:
        kinds = ["publish", "rescan"] if self.publishing else []
        if self.bridge and self.resolve_status.get("connected"):
            # the apps' kinds, and the Resolve extension's own (its manifest's, as agents' tools ask)
            kinds += ["resolve_render", "resolve_still", "resolve.render", "resolve.still"]
        if self.secret_key is not None:
            kinds += ["secret_read", "secret_save", "secret_reseal"]
        kinds += ["spawn", "despawn", "rename_agent"]
        kinds += self.ext_jobs.kinds()
        if not moved(self.cfg, "extensions"):          # else the Rust node installs and removes them
            kinds += ["extension.install", "extension.remove"]
        kinds += self.integrations.kinds()
        kinds += ["health.check", "health.fix"]
        if any(c.sign_in for h in self.ext_jobs.hosts.values() for c in h.manifest.credentials):
            kinds += sign_in.KINDS                 # an extension that signs accounts in itself (MB-216)
        for _ in range(20):
            req = self.client.claim(kinds, machine=self.cfg.name)
            if not req:
                return
            try:
                self.handle_request(req)
            except Exception as e:  # noqa: BLE001 - a bad request mustn't take the agent down
                log.exception("request %s failed", req.get("id"))
                self._finish(req, "failed", f"couldn't handle this request: {e}")

    def handle_request(self, req: dict) -> None:
        kind, params = req["kind"], req.get("params") or {}
        if kind == "rescan":
            self.scan_now.set()
            self._finish(req, "done", "Rescanning")
        elif kind == "publish":
            rel = str(params.get("path", "")).strip()
            root = str(self.cfg.root.resolve())
            if rel.startswith(root + "/"):          # absolute paths under the watched folder are fine
                rel = rel[len(root) + 1:]
            rel = rel.strip("/")
            target = (self.cfg.root / rel).resolve()
            if not rel or not target.is_relative_to(self.cfg.root.resolve()) or not target.exists():
                self._finish(req, "failed", f"{rel!r} isn't under {self.cfg.root}")
                return
            if target.is_dir() and params.get("channel_id"):
                self._finish(req, "failed", "share one file at a time (or a folder from the app's Mac tab)")
            elif target.is_dir():
                # through the usual settling, so sequences and page bundles are grouped
                count = 0
                for r, size, mtime in self.walk():
                    if r.startswith(rel + "/"):
                        self.consider(r, size, mtime, force=True)
                        count += 1
                self._finish(req, "done", f"Queued {count} files")
            elif kind_of(rel) is None and not params.get("as_is"):
                self._finish(req, "failed", f"can't publish {target.suffix} files (share_file as_is=True sends "
                                            "any file as it is)")
            elif self.enqueue(Job("file", rel=rel, caption=params.get("caption"), by=req.get("created_by"),
                                  request=req)):
                self.client.update_request(req["id"], message="queued on the Mac")
            else:
                self._finish(req, "done", "Already being published; it'll show up on the board shortly")
        elif kind in ("resolve_render", "resolve_still", "resolve.render", "resolve.still"):
            self.client.update_request(req["id"], message="waiting for Resolve")
            self.enqueue(Job(kind.replace(".", "_"), request=req, params=params))
        elif kind in ("secret_read", "secret_save", "secret_reseal"):
            self.handle_secret(req)
        elif kind == "spawn":
            self.handle_spawn(req)
        elif kind == "despawn":
            self.handle_despawn(req)
        elif kind == "rename_agent":
            self.handle_rename(req)
        elif kind in ("extension.install", "extension.remove"):
            self.ext_jobs.manage(req)
        elif kind in ("health.check", "health.fix"):
            self.health.handle(req)
        elif self.ext_jobs.host_for(kind) is not None or kind in self.ext_jobs.kinds():
            self.ext_jobs.submit(req)          # an extension's command, or joining a split render's parts
        elif kind in sign_in.KINDS:            # waits on the extension and the person: not on this thread
            threading.Thread(target=self.sign_ins.handle, args=(req,), daemon=True).start()
        elif kind in ("oauth_start", "oauth_code", "docs.publish"):   # a sign-in, or the docs: not on this thread
            threading.Thread(target=self.integrations.handle, args=(req, self._finish), daemon=True).start()
        else:
            self._finish(req, "failed", f"unknown request {kind}")

    def handle_spawn(self, req: dict) -> None:
        """A new agent from the board (a /spawn post): its folder, its own board token,
        and a place in wake.toml, so a mention starts its CLI here. Then the board says hello to it."""
        params = req.get("params") or {}
        handle, kind = params["handle"], params.get("type", "claude")
        cfg = wake.load(self.waker.path)
        cli = {"claude": cfg.claude, "codex": cfg.codex, "gemini": cfg.gemini}.get(kind)
        if not cli or not Path(cli).exists():
            self._finish(req, "failed", f"{wake.AGENT_TYPES.get(kind, kind)} isn't installed on this Mac")
            return
        folder = Path(params["dir"]).expanduser()
        if not folder.resolve().is_relative_to(Path.home().resolve()):
            self._finish(req, "failed", f"{folder} isn't under the home folder")
            return
        folder.mkdir(parents=True, exist_ok=True)
        token = self.client._call("POST", f"/v1/node/agent/spawns/{req['id']}/token")["token"]
        wake.save_token(handle, token)
        known = cfg.agent(handle)
        if known is None:
            cfg.agents.append(wake.WakeAgent(handle, folder, type=kind, model=params.get("model")))
            wake.save(cfg, self.waker.path)
        elif params.get("model") and known.model != params["model"]:
            known.model = params["model"]          # brought back on another model (`/spawn x claude:haiku`)
            wake.save(cfg, self.waker.path)
        self.waker.reload()          # the board knows it wakes before anyone mentions it
        # what's waiting for it already counts as seen, before the hello exists: otherwise the waker's
        # first look at a new agent can take the hello (with its task) for an old backlog and skip it
        # (gtm, thread 1018 [2734]: @docs-guides never started)
        waiting = self.client._call("GET", "/v1/node/wake/pending").get(handle, [])
        seen = max([int(self.waker.state.get(f"wake_last:{handle}") or 0), *(i["id"] for i in waiting)])
        self.waker.state.set(f"wake_last:{handle}", seen)
        self.client._call("POST", f"/v1/node/agent/spawns/{req['id']}/ready")
        log.info("spawn: @%s, %s in %s", handle, wake.AGENT_TYPES.get(kind, kind), folder)

    def handle_rename(self, req: dict) -> None:
        """An agent on this machine's wake list renamed itself on the board (set_name): its wake.toml
        entry and token file follow, so a mention of its new name wakes it here."""
        params = req.get("params") or {}
        old, new = params.get("old", ""), params.get("new", "")
        cfg = wake.load(self.waker.path)
        agent = cfg.agent(old)
        if agent is not None and cfg.agent(new) is None:
            agent.handle = new
            wake.save(cfg, self.waker.path)
        token = wake.TOKENS_DIR / f"{old}.token"
        if token.exists() and not (wake.TOKENS_DIR / f"{new}.token").exists():
            token.rename(wake.TOKENS_DIR / f"{new}.token")
        (wake.MCP_DIR / f"{old}.json").unlink(missing_ok=True)      # remade under the new name at its next run
        self.waker.reload()
        self._finish(req, "done", f"@{old} is @{new} in the wake list" if agent else f"no @{old} in the wake list")
        log.info("rename: @%s -> @%s", old, new)

    def handle_despawn(self, req: dict) -> None:
        """An agent taken away on the board (a /despawn post): out of wake.toml, so
        no session starts for it, and its token file gone (the board has revoked it). Its folder stays."""
        handle = (req.get("params") or {}).get("handle", "")
        cfg = wake.load(self.waker.path)
        if (gone := cfg.agent(handle)) is not None:
            cfg.agents.remove(gone)
            wake.save(cfg, self.waker.path)
        (wake.TOKENS_DIR / f"{handle}.token").unlink(missing_ok=True)
        self.waker.reload()
        self._finish(req, "done", f"@{handle} despawned" + (f"; its folder {gone.dir} stays" if gone else ""))
        log.info("despawn: @%s", handle)

    def setup_secrets(self) -> None:
        """This machine's key for secrets (made on first run), its public half on the board."""
        try:
            key = vault.load_key(STATE_DIR / "secret.key")
            out = self.client.put_machine_key(self.cfg.name, vault.public_key(key), vault.opens())
            self.secret_key = key
        except ServerError as e:
            log.warning("secrets: %s", e)
            return
        fp = vault.fingerprint(vault.public_key(key))
        if out.get("status") == "approved":
            log.info("secrets: this machine's key %s is approved", fp)
        else:
            log.warning("secrets: this machine's key %s is waiting for approval: on Machines in the apps, or "
                        "`/machine approve %s %s` in a thread", fp, self.cfg.name, fp)

    def handle_secret(self, req: dict) -> None:
        """share_secret / store_secret: read the file and seal it for each machine that may open it.
        save_secret: open this machine's seal and write it. reseal: open this machine's seal and seal
        it for other machines that may now have it. None of them says a value, even in an error."""
        params, sid = req.get("params") or {}, (req.get("params") or {}).get("secret_id")
        try:
            vault.check_id(sid)  # before any file is read or seal asked for
            if req["kind"] == "secret_read":
                path = vault.resolve(str(params.get("path", "")), params.get("cwd"))
                payload, info = vault.read(path, params.get("keys") or None)
                keys = self.client.machine_keys(params.get("machines") or [self.cfg.name])
                seals = {m: vault.seal(payload, k["key"], sid, age="age" in k["opens"]) for m, k in keys.items()}
                posted = self.client.put_secret(sid, seals, info)
                self._finish(req, "done", f"Shared {info['name']}", {"message_id": posted.get("message_id")})
            elif req["kind"] == "secret_reseal":
                payload = vault.unseal(self.client.secret_seal(sid, self.cfg.name)["sealed"], self.secret_key, sid)
                keys = self.client.machine_keys([m for m in params.get("machines") or [] if m != self.cfg.name])
                if not keys:
                    raise vault.SecretError("none of those machines is approved for secrets")
                kept = self.client.add_seals(sid, {m: vault.seal(payload, k["key"], sid, age="age" in k["opens"])
                                                   for m, k in keys.items()})
                self._finish(req, "done", "Sealed for " + ", ".join(kept.get("machines") or []))
            else:
                path = vault.resolve(str(params.get("path", "")), params.get("cwd"))
                payload = vault.unseal(self.client.secret_seal(sid, self.cfg.name)["sealed"], self.secret_key, sid)
                where = vault.destination(payload, path)
                self._finish(req, "done", vault.write(payload, path, overwrite=bool(params.get("overwrite"))),
                             {"path": str(where)})
        except vault.SecretError as e:
            self._finish(req, "failed", str(e))
        except ServerError as e:
            self._finish(req, "failed", f"the board: {e}")
        except Exception:  # noqa: BLE001 - whatever it was, its text could hold part of the secret
            log.exception("secret request %s failed", req.get("id"))
            self._finish(req, "failed", "couldn't handle the secret (the Mac's log has why)")

    def requeue_stale(self) -> None:
        """Requests this agent claimed before a restart go back in the queue."""
        try:
            for r in self.client.requests("running"):
                if r.get("claimed_by") == self.client_name:
                    self.client.update_request(r["id"], status="queued", message="Mac agent restarted")
        except ServerError:
            pass

    def sync_notes(self) -> None:
        since = float(self.state.get("notes_since", "0"))
        # re-read a little overlap: server timestamps are taken before commit, so a note
        # can land with a time just below a cursor we already moved past
        changed = self.client.notes_since(max(0.0, since - 30))
        changed = [n for n in changed
                   if not ((st := self.state.note_state(n["id"])) and st["updated_at"] == n["updated_at"])
                   or n["updated_at"] > since]
        if not changed:
            return
        for n in changed:
            since = max(since, n["updated_at"])
            if (n.get("asset") or {}).get("kind") == "timeline" and n.get("timecode") is not None:
                if self.bridge:
                    with self.lock:
                        self.pending_markers[n["id"]] = n
        self.state.set("notes_since", since)
        with self.lock:
            self.state.set("pending_markers", json.dumps(self.pending_markers))
        # review-notes.md is the dailies' (the extension's once they've moved): here only Resolve's markers
        written = self.write_notes_files() if self.publishing else None
        for n in changed:
            if written is not None and n["id"] not in self.pending_markers and not n.get("deleted") \
                    and not n.get("synced_at"):
                info = {"notes_file": written.get(n["asset"]["project"]["slug"])}
                try:
                    self.client.note_synced(n["id"], info)
                except ServerError:
                    pass
            if n["id"] not in self.pending_markers:
                self.state.set_note_state(n["id"], n["updated_at"], None)

    def write_notes_files(self) -> dict[str, str]:
        """Every project's comments, as <project>/review-notes.md for Claude sessions to read."""
        if not self.cfg.notes_file:
            return {}
        notes = self.client.all_notes()
        by_project: dict[str, list[dict]] = {}
        for n in notes:
            by_project.setdefault(n["asset"]["project"]["slug"], []).append(n)
        written = {}
        for folder in self.cfg.root.iterdir():
            if not folder.is_dir() or self.cfg.ignored(folder.name):
                continue
            path = folder / self.cfg.notes_file
            ns = by_project.get(folder.name, [])
            if not ns and not path.exists():
                continue
            text = render_notes(folder.name, ns)
            if not path.exists() or path.read_text(encoding="utf-8") != text:
                path.write_text(text, encoding="utf-8")
            written[folder.name] = str(path.relative_to(self.cfg.root))
        return written

    # ------------------------------------------------------------ heartbeat and power

    def info(self) -> dict:
        counts = self.state.counts()
        return {
            "hostname": self.cfg.name, "version": __version__, "platform": platform.platform(terse=True),
            "root": str(self.cfg.root),
            "disk_free_gb": round(shutil.disk_usage(CACHE_DIR if CACHE_DIR.exists() else Path.home()).free / 1e9, 1),
            "dailies": self.cfg.dailies, "moved": list(self.cfg.moved),
            "queue": {"waiting": len(self.candidates), "queued": self.heavy.qsize() + self.light.qsize()
                      + self.resolve_q.qsize(), "active": list(self.active.values()),
                      "published": counts.get("published", 0), "failed": counts.get("failed", 0)},
            "failures": self.state.failures(5),
            "resolve": self.resolve_status if self.bridge else {"connected": False, "reason": "off"},
            "extensions": self.ext_jobs.status() + self.integrations.status() + self.moved_extensions(),
            "detected": self.ext_jobs.detected(),
            "last_scan": self.last_scan, "baseline": self.baseline, "last_error": self.last_error,
            "wake": {"agents": [a.handle for a in self.waker.cfg.agents],
                     "running": [{"handle": r.handle, "run_id": r.run_id, "started": r.started}
                                 for r in list(self.waker.runs.values())]},
            "devices": pinned_devices(),
        }

    def moved_extensions(self) -> list[dict]:
        """The status of the extensions the Rust node runs (agent.toml's `moved`, MB-191): rota's accounts
        and its credentials form. Both nodes have the machine's one token and core keeps one heartbeat per
        token, so theirs go in this one: it answers `node.extensions` on its socket (1018 [4458])."""
        if not self.cfg.moved or not wake.NODE_SOCKET.exists():
            return []
        try:
            got = wake.node_op("node.extensions", timeout=5)
        except wake.NodeError as e:
            log.debug("heartbeat: the Rust node didn't say its extensions: %s", e)
            return []
        return [e for e in got.get("extensions") or [] if isinstance(e, dict) and moved(self.cfg, str(e.get("id")))]

    def heartbeat_loop(self) -> None:
        while not self.stop.is_set():
            try:
                self.client.heartbeat(self.info())
            except ServerError as e:
                log.warning("heartbeat failed: %s", e)
            self.stop.wait(10)

    def follow_extensions(self) -> None:
        done = self.ext_jobs.follow()
        for what in done:
            log.info("extensions: %s", what)
        if done:
            self.health.now.set()       # core opens an extension's vault items once a report has it installed
        if time.time() - self._credentials_at > 60:
            self._credentials_at = time.time()
            if self.ext_jobs.refresh_credentials():
                self.health.now.set()   # one was added (or taken away): the alert follows at once

    def _busy(self) -> str:
        """What a restart would interrupt, said simply ("2 agent runs, 1 extension job"), or ""."""
        def n(count: int, what: str) -> str:
            return f"{count} {what}{'' if count == 1 else 's'}" if count else ""
        return ", ".join(x for x in (n(len(self.waker.runs), "agent run"), n(len(self.ext_jobs.running), "extension job"),
                                     n(len(self.active), "file being published")) if x)

    def _restart_node(self) -> None:
        """Stop, so launchd (KeepAlive) or systemd (Restart=always) starts the node again."""
        log.warning("restarting, as asked (node health)")
        self.stop.set()
        self.kick.set()
        exit_after(STOP_GRACE)

    def update_awake(self) -> None:
        busy = bool(self.active) or not self.heavy.empty() or not self.light.empty() or not self.resolve_q.empty()
        want = self.cfg.keep_awake == "always" or (self.cfg.keep_awake == "while_busy" and busy)
        with self._awake_lock:
            running = self._caffeinate is not None and self._caffeinate.poll() is None
            if want and not running:
                self._caffeinate = subprocess.Popen(["caffeinate", "-i", "-w", str(os.getpid())])
            elif not want and running:
                self._caffeinate.terminate()
                self._caffeinate = None

    # ------------------------------------------------------------ main

    def _step(self, name: str, fn) -> None:
        """Run one part of the main loop; log failures instead of dying (launchd
        would just restart us into the same problem)."""
        try:
            fn()
        except ServerError as e:
            log.warning("%s: %s", name, e)
        except Exception as e:  # noqa: BLE001
            log.exception("%s failed", name)
            self.last_error = f"{name}: {e}"

    def events_loop(self) -> None:
        """Long-polls the board (/v1/node/agent/next) and wakes the main loop the moment there's
        a request to claim or a note changed. Without it (an older server) the main loop
        polls every few seconds as before."""
        etag, syncs = None, None
        while not self.stop.is_set():
            try:
                r = self.client._call("GET", "/v1/node/agent/next", params={"after": etag, "wait": 20},
                                      timeout=40, retries=1)
            except ServerError as e:
                if "-> 404" in str(e):
                    self.live_events = False
                    return
                self.stop.wait(5)
                continue
            if r["etag"] != etag:
                if etag is not None:
                    self.want_requests = bool(r["requests"]) or self.want_requests
                    self.want_notes = True
                    self.kick.set()
                if self.publishing and r.get("syncs") != syncs:   # a sync was added, changed or stopped
                    syncs = r.get("syncs")
                    try:
                        self.refresh_syncs()
                    except ServerError as e:
                        log.warning("syncs: %s", e)
                etag = r["etag"]

    def sessions_loop(self) -> None:
        """Tell the board which Claude Code sessions are open on this Mac (agent/sessions.py):
        within a few seconds of one opening, closing or going busy/idle."""
        last, sent = None, 0.0
        while not self.stop.is_set():
            live = [s for s in agent_sessions.live_sessions() if _board_session(s.get("cwd"))]
            key = json.dumps([(s["session_id"], s["status"], s["name"], s["token_hash"]) for s in live])
            if key != last or time.time() - sent > 60:
                try:
                    self.client._call("POST", "/v1/node/agent/sessions", json={"machine": self.cfg.name, "sessions": live},
                                      retries=1)
                    last, sent = key, time.time()
                except ServerError as e:
                    if "-> 404" in str(e):
                        return               # an older server
                    log.warning("sessions: %s", e)
            self.stop.wait(3)

    def metrics_loop(self) -> None:
        """This machine's vital signs for the board's telemetry, a sample a minute (agent/machine.py)."""
        while not self.stop.is_set():
            try:
                self.client._call("POST", "/v1/node/agent/metrics", json={"machine": self.cfg.name,
                                                                       "samples": [agent_machine.sample()]}, retries=1)
            except ServerError as e:
                if "-> 404" in str(e):
                    return                   # a board from before machine telemetry
                log.warning("metrics: %s", e)
            except Exception as e:  # noqa: BLE001 - a failed reading mustn't stop the samples
                log.warning("metrics: %s", e)
            self.stop.wait(60)

    def usage_loop(self) -> None:
        """Report this machine's token use and working time (agent/usage.py) every minute: the
        buckets that changed, as totals, so a report that's sent twice counts once."""
        scanner, pending = agent_usage.Scanner(), {}
        while not self.stop.is_set():
            try:
                for r in scanner.scan():
                    pending[(r["session_id"], r["hour"], r["model"])] = r
            except Exception as e:  # noqa: BLE001 - one unreadable transcript mustn't stop the reports
                log.warning("usage: %s", e)
            rows = list(pending.values())
            for i in range(0, len(rows), 2000):
                batch = rows[i:i + 2000]
                try:
                    self.client._call("POST", "/v1/node/agent/usage", json={"machine": self.cfg.name, "rows": batch},
                                      retries=1)
                except ServerError as e:
                    if "-> 404" in str(e):
                        return               # a board from before usage tracking
                    log.warning("usage: %s", e)
                    break
                for r in batch:
                    pending.pop((r["session_id"], r["hour"], r["model"]), None)
            self.stop.wait(60)

    def lookups_loop(self) -> None:
        """Answer the board's "which session made this call?" (a long poll): the call's
        tool-use id is in exactly one session's transcript on this Mac, or none. Looks run in
        processes of their own (sessions.resolve), and one that stalls mustn't stop the loop, or
        no session is identified: after LOOKUP_BUDGET its calls are answered "not found yet",
        the loop goes on, and the look carries on and answers late if it finds them."""
        etag, answered = None, []
        self.lookups = LOOKUP_EXECUTOR(max_workers=2)
        pool = ThreadPoolExecutor(max_workers=4, thread_name_prefix="lookup")     # late looks wait in these
        while not self.stop.is_set():
            try:
                # a session's call waits on this answer (30 s at most), so a poll stuck on a stalled
                # connection gives up soon after the board's 25 s, and says so
                r = self.client._call("GET", "/v1/node/agent/lookups", params={"after": etag, "wait": 25},
                                      timeout=33, retries=1)
            except ServerError as e:
                if "-> 404" in str(e):
                    return
                log.warning("lookups: couldn't ask the board (%s); trying again", e)
                self.stop.wait(3)
                continue
            etag = r["etag"]
            todo = [t for t in r["lookups"] if t not in answered]
            if not todo:
                continue
            started = time.monotonic()
            job = self.lookups.submit(agent_sessions.resolve, todo)
            try:
                found = job.result(timeout=LOOKUP_BUDGET)
            except FutureTimeout:
                log.warning("lookups: still looking for %d call(s) after %.0f s: answering not found for now",
                            len(todo), LOOKUP_BUDGET)
                found = {t: None for t in todo}
                job.add_done_callback(lambda f, started=started: self.post_late(f, started))
            except Exception as e:  # noqa: BLE001 - a look's process died: start a new pool, answer not found
                log.warning("lookups: a look failed (%s); starting a new lookup process", e)
                self.lookups = LOOKUP_EXECUTOR(max_workers=2)
                found = {t: None for t in todo}
            try:
                self.client._call("POST", "/v1/node/agent/lookups", json={"machine": self.cfg.name, "results": [
                    {"tool_use_id": t, "session_id": s} for t, s in found.items()]}, retries=1)
                answered = (answered + todo)[-500:]
                for t, s in found.items():
                    log.info("sessions: call %s came from %s (%.1fs)", t[-8:], s or "no session here yet",
                             time.monotonic() - started)
            except ServerError as e:
                log.warning("lookups: %s", e)
            if job.done():
                for t in [t for t, s in found.items() if not s]:
                    pool.submit(self.late_lookup, t, started)

    def post_late(self, job, started: float) -> None:
        """A stalled look that finished after all: tell the board what it found."""
        if job.exception():
            log.warning("lookups: a stalled look failed: %s", job.exception())
            return
        hits = {t: s for t, s in job.result().items() if s}
        if not hits:
            return
        try:
            self.client._call("POST", "/v1/node/agent/lookups", json={"machine": self.cfg.name, "results": [
                {"tool_use_id": t, "session_id": s} for t, s in hits.items()]}, retries=1)
            for t, s in hits.items():
                log.info("sessions: call %s came from %s (found late, %.1fs)", t[-8:], s, time.monotonic() - started)
        except ServerError as e:
            log.warning("lookups: %s", e)

    def late_lookup(self, tool_use_id: str, started: float) -> None:
        """Keep looking for a call the quick look missed: its transcript line can land after that
        (even after the call returns). The board uses a late answer from the session's next call."""
        try:
            session_id = self.lookups.submit(agent_sessions.resolve, [tool_use_id], LATE_WAITS).result()[tool_use_id]
        except Exception as e:  # noqa: BLE001 - a late look is best effort
            log.warning("lookups: a late look failed: %s", e)
            return
        if not session_id:
            return
        try:
            self.client._call("POST", "/v1/node/agent/lookups", json={"machine": self.cfg.name, "results": [
                {"tool_use_id": tool_use_id, "session_id": session_id}]}, retries=1)
            log.info("sessions: call %s came from %s (found late, %.1fs)", tool_use_id[-8:], session_id,
                     time.monotonic() - started)
        except ServerError as e:
            log.warning("lookups: %s", e)

    def wake_loop(self) -> None:
        """Start Claude Code sessions for agents that were mentioned (see wake.py). Between
        ticks it long-polls the board, so a mention starts its agent within a second; while
        sessions run it comes back every few seconds to see if they've finished."""
        while not self.stop.is_set():
            self._step("wake", self.waker.tick)
            waited = []
            self._step("wake wait", lambda: waited.append(self.waker.wait_for_work(5 if self.waker.runs else 20)))
            if not (waited and waited[0]):
                self.stop.wait(5)

    def watch_loop(self) -> None:
        root = str(self.cfg.root)
        for changes in watchfiles.watch(root, stop_event=self.stop, debounce=1500, step=250,
                                        watch_filter=None, raise_interrupt=False, ignore_permission_denied=True):
            with self.lock:
                for _, path in changes:
                    try:
                        rel = Path(path).relative_to(root).as_posix()
                    except ValueError:
                        continue
                    if kind_of(rel) and not self.cfg.ignored(rel):
                        self.dirty.add(rel)

    def acquire_lock(self, takeover: bool) -> None:
        """One agent at a time. The launchd agent passes takeover=True and stops an
        agent that was started by hand (e.g. from a terminal) instead of waiting."""
        STATE_DIR.mkdir(parents=True, exist_ok=True)
        self._lock = open(STATE_DIR / "agent.lock", "a+")
        try:
            fcntl.flock(self._lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            self._lock.seek(0)
            holder = self._lock.read().strip()
            if takeover and holder.isdigit():
                log.info("taking over from the agent already running (pid %s)", holder)
                try:
                    os.kill(int(holder), signal.SIGTERM)
                except ProcessLookupError:
                    pass
                if not self._wait_for_lock(TAKEOVER_WAIT) and is_agent(int(holder)):
                    log.warning("the agent before (pid %s) didn't stop within %.0f s: killing it", holder,
                                TAKEOVER_WAIT)
                    try:
                        os.kill(int(holder), signal.SIGKILL)
                    except ProcessLookupError:
                        pass
            else:
                log.info("another agent (pid %s) is running; waiting for it to stop", holder)
            fcntl.flock(self._lock, fcntl.LOCK_EX)
        self._lock.seek(0)
        self._lock.truncate()
        self._lock.write(str(os.getpid()))
        self._lock.flush()

    def _wait_for_lock(self, seconds: float) -> bool:
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            try:
                fcntl.flock(self._lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return True
            except BlockingIOError:
                time.sleep(0.25)
        return False

    def _on_term(self, *_) -> None:
        """SIGTERM: finish up, and if that's still going after STOP_GRACE, exit anyway."""
        self.stop.set()
        self.kick.set()
        exit_after(STOP_GRACE)

    def run(self, *, once: bool = False, takeover: bool = False) -> None:
        signal.signal(signal.SIGTERM, self._on_term)
        self.acquire_lock(takeover)
        me = self.client.me()
        self.client_name = me["name"]
        if me["role"] not in ("daemon", "agent", "admin"):
            raise SystemExit(f"token {me['name']!r} has role {me['role']!r}; the agent needs an agent token")
        if self.publishing:
            log.info("agent %s -> %s, watching %s (publishing changes since %s)", me["name"], self.cfg.server,
                     self.cfg.root, datetime.fromtimestamp(self.baseline).isoformat(timespec="minutes"))
        elif self.cfg.dailies:
            log.info("agent %s -> %s: the Rust node publishes the dailies (moved = %s); Resolve stays here",
                     me["name"], self.cfg.server, self.cfg.moved)
        else:
            log.info("agent %s -> %s on %s: no dailies (sessions, waking, spawning and secrets)", me["name"],
                     self.cfg.server, self.cfg.name)
        self.requeue_stale()
        self.setup_secrets()
        otel.setup(self.client, self.cfg.name)      # woken runs traced through core, when it passes it on (MB-71)
        try:                                         # `mb` is dropped: MCP entries that run it move to pointman
            from . import drop_mb
            from .wake import find_claude
            drop_mb.migrate(run=subprocess.run, claude=find_claude())
        except Exception as e:  # noqa: BLE001 - never stops the node: they're moved next start
            log.warning("dropping mb: %s", e)
        try:                                         # the board's MCP server is `pointman` here too (MB-115)
            from . import mcp_rename
            from .wake import find_claude
            mcp_rename.migrate(run=subprocess.run, claude=find_claude())
        except Exception as e:  # noqa: BLE001 - never stops the node: it tries again next start
            log.warning("MCP rename: %s", e)
        threads = [threading.Thread(target=self.heartbeat_loop, daemon=True)]
        if self.publishing:
            threads += [threading.Thread(target=self.worker, args=("heavy", self.heavy), daemon=True),
                        *[threading.Thread(target=self.worker, args=(f"light-{i + 1}" if i else "light", self.light),
                                           daemon=True) for i in range(max(1, self.cfg.light_workers))]]
        if self.cfg.dailies:
            threads.append(threading.Thread(target=self.resolve_loop, daemon=True))
        if not once:
            if self.publishing:
                threads.append(threading.Thread(target=self.watch_loop, daemon=True))
            threads.append(threading.Thread(target=self.wake_loop, daemon=True))
            threads.append(threading.Thread(target=self.events_loop, daemon=True))
            threads.append(threading.Thread(target=self.sessions_loop, daemon=True))
            threads.append(threading.Thread(target=self.lookups_loop, daemon=True))
            threads.append(threading.Thread(target=self.usage_loop, daemon=True))
            threads.append(threading.Thread(target=self.health.loop, args=(self.stop,), name="health", daemon=True))
            threads.append(threading.Thread(target=self.metrics_loop, daemon=True))
        for t in threads:
            t.start()
        self.ext_jobs.start()
        self.integrations.start()
        if once:
            self.cfg.stable_seconds = 0
            self.live_events = False
        last_requests = last_notes = 0.0
        last_extensions = time.time()
        if self.publishing:
            self._step("syncs", self.refresh_syncs)     # what to publish by itself, before the first scan
            self._step("scan", self.full_scan)
        try:
            while not self.stop.is_set():
                if self.publishing:
                    if self.scan_now.is_set() or time.time() - self.last_scan > self.cfg.scan_interval:
                        self.scan_now.clear()
                        self._step("scan", self.full_scan)
                        self.last_scan = time.time()
                    self._step("settle", self.settle)
                # with live events, the board says when to look; the timers are a safety net
                if time.time() - last_extensions > 10:      # `pointman node add|upgrade` while it runs (MB-105)
                    last_extensions = time.time()
                    self._step("extensions", self.follow_extensions)
                if self.want_requests or time.time() - last_requests > (30 if self.live_events else 4):
                    self.want_requests = False
                    last_requests = time.time()
                    self._step("requests", self.poll_requests)
                if self.cfg.dailies and (self.want_notes or time.time() - last_notes > (60 if self.live_events else 15)):
                    self.want_notes = False
                    last_notes = time.time()
                    self._step("notes", self.sync_notes)
                if once and not self.candidates and not self.active and not self.queued \
                        and self.resolve_q.empty():
                    break
                self.kick.wait(1)
                self.kick.clear()
        except KeyboardInterrupt:
            pass
        finally:
            self.stop.set()
            self.client.stopping.set()     # an upload in progress mustn't hold up the exit (or a takeover)
            try:
                self.client.heartbeat(self.info())
            except ServerError:
                pass
            if self._caffeinate:
                self._caffeinate.terminate()
            if hasattr(self.bridge, "close"):
                self.bridge.close()
            self.ext_jobs.stop()
            self.integrations.stop()


# where scratch sessions run: bench/agents trials, tests, a quick `claude -p` (shipwright, thread 2484 [2580])
SCRATCH = (Path(tempfile.gettempdir()), Path("/tmp"), Path("/var/tmp"))


def _board_session(cwd: str | None) -> bool:
    """Whether an open session is one for the board to know about. Not one an extension runs (Open
    Design's designs are its own), and not a scratch one in a temp folder: each would otherwise become
    a member of the real board (agent-00…, mbspawn-…), though it talks only to its own scratch board."""
    return not _inside(cwd, STATE_DIR / "extensions") and not any(_inside(cwd, t) for t in SCRATCH)


def _inside(path: str | None, folder: Path) -> bool:
    try:
        return bool(path) and Path(path).resolve().is_relative_to(folder.resolve())
    except OSError:
        return False


def exit_after(seconds: float) -> threading.Timer:
    """End this process in `seconds` whatever its threads are doing (they can't keep a stopping
    agent alive: anything unfinished resumes in the next one)."""
    def now() -> None:
        log.warning("still stopping after %.0f s (busy workers): exiting now", seconds)
        logging.shutdown()
        os._exit(0)

    t = threading.Timer(seconds, now)
    t.daemon = True
    t.start()
    return t


def is_agent(pid: int) -> bool:
    """That pid is still an `mb agent run` (not a pid reused by something else)."""
    try:
        cmd = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True,
                             timeout=5).stdout
    except (OSError, subprocess.SubprocessError):
        return False
    return "agent run" in cmd


def _tc(seconds: float | None) -> str:
    if seconds is None:
        return ""
    s = int(seconds)
    return f"[{s // 3600}:{s % 3600 // 60:02d}:{s % 60:02d}] " if s >= 3600 else f"[{s // 60}:{s % 60:02d}] "


def render_notes(project: str, notes: list[dict]) -> str:
    open_ = [n for n in notes if not n["resolved"]]
    done = [n for n in notes if n["resolved"]]
    lines = [f"# Review notes: {project}", "",
             "Notes left in the Message Board app. This file is rewritten by the Mac agent whenever",
             "a note changes, so don't edit it here; resolve or reply in the app instead.", "",
             f"Open: {len(open_)} · Resolved: {len(done)}", ""]
    for title, group in (("Open", open_), ("Resolved", done)):
        if not group:
            continue
        lines += [f"## {title}", ""]
        by_asset: dict[str, list[dict]] = {}
        for n in group:
            by_asset.setdefault(n["asset"]["path"], []).append(n)
        for path, ns in by_asset.items():
            kind = ns[0]["asset"]["kind"]
            lines.append(f"### {path} ({kind})")
            lines.append("")
            for n in sorted(ns, key=lambda n: (n["timecode"] is None, n["timecode"] or 0, n["created_at"])):
                when = datetime.fromtimestamp(n["created_at"]).strftime("%d %b %H:%M")
                ver = f"v{n['version_number']}, " if n.get("version_number") else ""
                body = n["body"].replace("\n", "\n  ")
                lines.append(f"- {_tc(n['timecode'])}{body}  \n  _{ver}{n['author']}, {when}_")
            lines.append("")
    return "\n".join(lines).rstrip() + "\n"


def pinned_devices() -> list[str]:
    """The devices this machine trusts (node-allow.toml, which only the machine and its trusted devices
    change), as fingerprints: how core shows where each device is trusted, and the app offers to trust
    it on the others (D1 of "Approving a device", docs/dev/terminals-signing.md)."""
    import tomllib

    from .extensions import allow_file

    try:
        got = tomllib.loads(allow_file().read_text(encoding="utf-8")).get("devices") or []
    except (OSError, tomllib.TOMLDecodeError):
        return []
    return [d["fingerprint"] for d in got if isinstance(d, dict) and isinstance(d.get("fingerprint"), str)]
