"""The long-running agent.

Threads:
- watcher: file system events under `root` mark paths dirty
- main: stability checks, periodic full scans, the Mac file index, requests from the phone
- two workers: "heavy" (video, 3D) and "light" (images, audio, pages), so a long
  proxy doesn't hold up concept art
- resolve: every Resolve call (status, renders, stills, markers)
- heartbeat: tells the server the Mac is alive and what it's doing
"""

import hashlib
import json
import logging
import os
import platform
import queue
import shutil
import signal
import subprocess
import threading
import time
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path

import watchfiles

from .. import __version__
from . import pages, sequences
from .client import Client, ServerError
from .config import CACHE_DIR, STATE_DIR, AgentConfig, kind_of
from .publisher import Publisher
from .resolve import ResolveBridge, ResolveUnavailable
from .state import State

log = logging.getLogger("dailies.agent")

HEAVY = {"video", "model"}
SEQUENCE_WAIT = 3   # x stable_seconds: a render writing frames must pause this long
MAX_ATTEMPTS = 3


@dataclass
class Job:
    kind: str                       # file | sequence | resolve_render | resolve_still
    rel: str | None = None
    caption: str | None = None
    by: str | None = None
    request: dict | None = None
    params: dict = field(default_factory=dict)


class Agent:
    def __init__(self, cfg: AgentConfig, *, since: float | None = None):
        self.cfg = cfg
        self.client = Client(cfg.server, cfg.token)
        self.state = State(STATE_DIR / "state.db")
        self.publisher = Publisher(cfg, self.client, self.state)
        self.bridge = ResolveBridge() if cfg.resolve and ResolveBridge.installed() else None
        self.stop = threading.Event()
        self.lock = threading.Lock()
        self.dirty: set[str] = set()
        self.candidates: dict[str, tuple[int, float, float]] = {}
        self.queued: set[str] = set()
        self.heavy: queue.Queue[Job] = queue.Queue()
        self.light: queue.Queue[Job] = queue.Queue()
        self.resolve_q: queue.Queue[Job] = queue.Queue()
        self.active: dict[str, dict] = {}
        self.resolve_status: dict = {"connected": False, "reason": "not checked yet"}
        self.pending_markers: dict[int, dict] = {}
        self.last_scan = 0.0
        self.last_error: str | None = None
        self.scan_now = threading.Event()
        self._index_hash = ""
        self._caffeinate: subprocess.Popen | None = None
        if self.state.get("baseline") is None:
            self.state.set("baseline", time.time() - (since or 0))
        self.baseline = float(self.state.get("baseline"))
        self.pending_markers = {int(k): v for k, v in json.loads(self.state.get("pending_markers", "{}")).items()}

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

    def consider(self, rel: str, size: int, mtime: float, *, force: bool = False) -> None:
        """A new or changed file: wait for it to settle, then publish if the rules say so."""
        if not force and not self.cfg.auto_publish(rel):
            self.state.mark(rel, size, mtime, "skipped")
            return
        with self.lock:
            if rel in self.queued:
                return
            prev = self.candidates.get(rel)
            if prev is None or prev[:2] != (size, mtime):
                self.candidates[rel] = (size, mtime, time.time())

    def owned_by_page(self, rel: str) -> str | None:
        """Files an HTML page loads are published with the page, not on their own."""
        src = (self.cfg.root / rel).resolve()
        if kind_of(rel) == "page":
            return None
        for html in list(src.parent.glob("*.htm*")):
            if src in pages.owned_files(html):
                return html.name
        return None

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
        for rel, size, mtime, first in ready:
            owner = self.owned_by_page(rel)
            if owner:
                self.state.mark(rel, size, mtime, "skipped", error=f"part of {owner}")
                continue
            if sequences.key_for(rel):
                # a numbered frame: wait until the render has stopped writing frames, then
                # publish the sequence once (or the file alone if no sequence formed)
                seq = sequences.sequence_of(self.cfg.root, rel)
                newest = sequences.newest_mtime(self.cfg.root, seq) if seq else mtime
                if now - newest < self.cfg.stable_seconds * SEQUENCE_WAIT:
                    with self.lock:
                        self.candidates[rel] = (size, mtime, first)
                    continue
                if seq:
                    self.state.mark(rel, size, mtime, "skipped", error=f"frame of {seq}")
                    self.enqueue(Job("sequence", rel=seq))
                    continue
            self.enqueue(Job("file", rel=rel))

    def enqueue(self, job: Job) -> None:
        if job.kind in ("file", "sequence"):
            with self.lock:
                if job.rel in self.queued:
                    return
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
                                                      report=self.reporter(name, job.request))
                if out is None:
                    return
            else:
                out = self.publisher.publish_file(rel, caption=job.caption, by=job.by,
                                                  report=self.reporter(name, job.request))
        except Exception as e:  # noqa: BLE001 - one bad file mustn't stop the agent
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
        last_status = last_markers = 0.0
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

    def run_resolve_job(self, job: Job) -> None:
        req = job.request
        name = "resolve"
        self.active[name] = {"path": f"Resolve: {job.kind.replace('resolve_', '')}", "stage": "starting",
                             "progress": None, "started": time.time()}
        self.update_awake()
        report = self.reporter(name, req)
        work = self.publisher.workdir()
        try:
            if self.bridge is None:
                raise ResolveUnavailable("Resolve support is off or Resolve isn't installed")
            if job.kind == "resolve_render":
                self.publisher.check_disk()
                cancelled = lambda: req is not None and self._cancelled(req["id"])  # noqa: E731
                rendered, snap = self.bridge.render(
                    work, timeline=job.params.get("timeline"), height=int(job.params.get("height", 720)),
                    progress=lambda f: report("render", f), cancelled=cancelled)
                out = self.publisher.publish_render(rendered, snap, work, report, caption=job.params.get("caption"))
                message = f"Rendered {snap['name']}"
            else:
                png, info = self.bridge.still(work)
                out = self.publisher.publish_still(png, info, work, report)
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
        for nid, note in list(self.pending_markers.items()):
            asset = note.get("asset") or {}
            parts = asset.get("path", "").split("/", 2)
            if len(parts) < 3:
                self.pending_markers.pop(nid)
                continue
            try:
                info = self.bridge.apply_note(note, parts[1], parts[2])
            except ResolveUnavailable:
                return
            except Exception as e:  # noqa: BLE001
                info = {"marker": "failed", "error": str(e)}
            if info is None:
                continue   # its project isn't open in Resolve; try again later
            self.pending_markers.pop(nid)
            self.state.set_note_state(nid, note["updated_at"], json.dumps(info))
            try:
                self.client.note_synced(nid, info)
            except ServerError:
                pass
        self.state.set("pending_markers", json.dumps(self.pending_markers))

    # ------------------------------------------------------------ requests and notes

    def poll_requests(self) -> None:
        kinds = ["publish", "rescan"]
        if self.bridge and self.resolve_status.get("connected"):
            kinds += ["resolve_render", "resolve_still"]
        for _ in range(20):
            req = self.client.claim(kinds)
            if not req:
                return
            self.handle_request(req)

    def handle_request(self, req: dict) -> None:
        kind, params = req["kind"], req.get("params") or {}
        if kind == "rescan":
            self.scan_now.set()
            self._finish(req, "done", "Rescanning")
        elif kind == "publish":
            rel = str(params.get("path", "")).strip("/")
            target = (self.cfg.root / rel).resolve()
            if not rel or not target.is_relative_to(self.cfg.root.resolve()) or not target.exists():
                self._finish(req, "failed", f"{rel!r} isn't under {self.cfg.root}")
                return
            if target.is_dir():
                files = [r for r, _, _ in self.walk() if r.startswith(rel + "/") and not self.cfg.ignored(r)]
                for r in files:
                    self.enqueue(Job("file", rel=r, by=req.get("created_by")))
                self._finish(req, "done", f"Queued {len(files)} files")
            elif kind_of(rel) is None:
                self._finish(req, "failed", f"can't publish {target.suffix} files")
            else:
                self.enqueue(Job("file", rel=rel, caption=params.get("caption"), by=req.get("created_by"),
                                 request=req))
                self.client.update_request(req["id"], message="queued on the Mac")
        elif kind in ("resolve_render", "resolve_still"):
            self.client.update_request(req["id"], message="waiting for Resolve")
            self.enqueue(Job(kind, request=req, params=params))
        else:
            self._finish(req, "failed", f"unknown request {kind}")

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
        changed = self.client.notes_since(since)
        if not changed:
            return
        for n in changed:
            since = max(since, n["updated_at"])
            if (n.get("asset") or {}).get("kind") == "timeline" and n.get("timecode") is not None:
                if self.bridge:
                    self.pending_markers[n["id"]] = n
        self.state.set("notes_since", since)
        self.state.set("pending_markers", json.dumps(self.pending_markers))
        written = self.write_notes_files()
        for n in changed:
            if n["id"] not in self.pending_markers and not n.get("deleted") and not n.get("synced_at"):
                info = {"notes_file": written.get(n["asset"]["project"]["slug"])}
                try:
                    self.client.note_synced(n["id"], info)
                except ServerError:
                    pass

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
            "disk_free_gb": round(shutil.disk_usage(CACHE_DIR).free / 1e9, 1),
            "queue": {"waiting": len(self.candidates), "queued": self.heavy.qsize() + self.light.qsize()
                      + self.resolve_q.qsize(), "active": list(self.active.values()),
                      "published": counts.get("published", 0), "failed": counts.get("failed", 0)},
            "failures": self.state.failures(5),
            "resolve": self.resolve_status if self.bridge else {"connected": False, "reason": "off"},
            "last_scan": self.last_scan, "baseline": self.baseline, "last_error": self.last_error,
        }

    def heartbeat_loop(self) -> None:
        while not self.stop.is_set():
            try:
                self.client.heartbeat(self.info())
            except ServerError as e:
                log.warning("heartbeat failed: %s", e)
            self.stop.wait(10)

    def update_awake(self) -> None:
        busy = bool(self.active) or not self.heavy.empty() or not self.light.empty() or not self.resolve_q.empty()
        want = self.cfg.keep_awake == "always" or (self.cfg.keep_awake == "while_busy" and busy)
        running = self._caffeinate is not None and self._caffeinate.poll() is None
        if want and not running:
            self._caffeinate = subprocess.Popen(["caffeinate", "-i", "-w", str(os.getpid())])
        elif not want and running:
            self._caffeinate.terminate()
            self._caffeinate = None

    # ------------------------------------------------------------ main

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

    def run(self, *, once: bool = False) -> None:
        me = self.client.me()
        self.client_name = me["name"]
        if me["role"] not in ("agent", "admin"):
            raise SystemExit(f"token {me['name']!r} has role {me['role']!r}; the agent needs an agent token")
        log.info("agent %s -> %s, watching %s (publishing changes since %s)", me["name"], self.cfg.server,
                 self.cfg.root, datetime.fromtimestamp(self.baseline).isoformat(timespec="minutes"))
        self.requeue_stale()
        threads = [threading.Thread(target=self.worker, args=("heavy", self.heavy), daemon=True),
                   threading.Thread(target=self.worker, args=("light", self.light), daemon=True),
                   threading.Thread(target=self.resolve_loop, daemon=True),
                   threading.Thread(target=self.heartbeat_loop, daemon=True)]
        if not once:
            threads.append(threading.Thread(target=self.watch_loop, daemon=True))
        for t in threads:
            t.start()
        if once:
            self.cfg.stable_seconds = 0
        signal.signal(signal.SIGTERM, lambda *_: self.stop.set())
        last_requests = last_notes = 0.0
        self.full_scan()
        try:
            while not self.stop.is_set():
                if self.scan_now.is_set() or time.time() - self.last_scan > self.cfg.scan_interval:
                    self.scan_now.clear()
                    self.full_scan()
                self.settle()
                if time.time() - last_requests > 4:
                    last_requests = time.time()
                    try:
                        self.poll_requests()
                    except ServerError as e:
                        log.warning("requests: %s", e)
                if time.time() - last_notes > 15:
                    last_notes = time.time()
                    try:
                        self.sync_notes()
                    except ServerError as e:
                        log.warning("notes: %s", e)
                if once and not self.candidates and not self.active and not self.queued \
                        and self.resolve_q.empty():
                    break
                self.stop.wait(1)
        except KeyboardInterrupt:
            pass
        finally:
            self.stop.set()
            try:
                self.client.heartbeat(self.info())
            except ServerError:
                pass
            if self._caffeinate:
                self._caffeinate.terminate()


def _tc(seconds: float | None) -> str:
    if seconds is None:
        return ""
    s = int(seconds)
    return f"[{s // 3600}:{s % 3600 // 60:02d}:{s % 60:02d}] " if s >= 3600 else f"[{s // 60}:{s % 60:02d}] "


def render_notes(project: str, notes: list[dict]) -> str:
    open_ = [n for n in notes if not n["resolved"]]
    done = [n for n in notes if n["resolved"]]
    lines = [f"# Review notes: {project}", "",
             "Comments left in the dailies app. This file is rewritten by the dailies agent whenever",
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
