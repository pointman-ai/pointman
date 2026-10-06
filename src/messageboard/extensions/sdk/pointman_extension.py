"""The extension side of the node's extension protocol (docs/dev/extensions.md, "Running an
extension"). Standard library only: the node puts this module on a Python extension's path, so an
extension's own environment never needs the board's packages.

    from pointman_extension import Extension, Retry

    ext = Extension()

    @ext.command("demo.render")
    def render(job):
        job.progress(0.5, "rendering")
        job.output(job.work / "out.mp4", kind="video")
        return {"frames": 250}

    ext.every(10, poll_status, lane="demo")
    ext.run()

Commands in the same lane run one at a time, on the lane's own thread, with its periodic tasks
between them (Resolve's API must only ever be driven from one thread). A command with no lane gets
a thread of its own.
"""

from __future__ import annotations

import itertools
import json
import queue
import sys
import threading
import time
import tomllib
import traceback
from collections.abc import Callable
from pathlib import Path
from typing import Any

PROTOCOL = 1


class Retry(Exception):
    """Fail this command, but say it's worth trying again later (the app isn't open, say)."""


class Cancelled(Exception):
    pass


class Job:
    def __init__(self, ext: Extension, cid: str, kind: str, params: dict, work: Path, checkpoint: Any):
        self._ext = ext
        self.id = cid
        self.kind = kind
        self.params = params
        self.work = work
        self.checkpoint = checkpoint     # the last state saved, when resuming after a restart
        self._cancel = threading.Event()

    @property
    def cancelled(self) -> bool:
        return self._cancel.is_set()

    def check(self) -> None:
        """Stop here if the command was cancelled."""
        if self._cancel.is_set():
            raise Cancelled("cancelled")

    def progress(self, fraction: float | None, stage: str | None = None, **detail) -> None:
        self._ext.notify("progress", id=self.id, fraction=fraction, stage=stage, detail=detail)

    def save(self, state: Any) -> None:
        """A checkpoint: given back as `job.checkpoint` if the command restarts."""
        self._ext.notify("checkpoint", id=self.id, state=state)

    def output(self, path: str | Path, *, kind: str, role: str = "main", meta: dict | None = None) -> None:
        self._ext.notify("output", id=self.id, path=str(path), kind=kind, role=role, meta=meta or {})


class Extension:
    def __init__(self, manifest: str | Path | None = None):
        root = Path(manifest) if manifest else Path(sys.modules["__main__"].__file__).resolve().parents[1]
        if root.is_dir():
            root = root / "extension.toml"
        self.manifest = tomllib.loads(root.read_text(encoding="utf-8"))
        self.id = self.manifest["extension"]["id"]
        self.lanes = {c["kind"]: c.get("lane") for c in self.manifest.get("commands", [])}
        self.settings: dict = {}
        self.node: dict = {}
        self._handlers: dict[str, Callable[[Job], Any]] = {}
        self._methods: dict[str, Callable[[dict], Any]] = {}
        self._on_start: list[Callable[[], None]] = []
        self._on_settings: list[Callable[[dict], None]] = []
        self._periodic: dict[str, list[list]] = {}     # lane -> [[interval, fn, next_due], ...]
        self._lane_q: dict[str, queue.Queue] = {}
        self._jobs: dict[str, Job] = {}
        self._events: dict[str, str] = {}
        self._out = threading.Lock()
        self._stop = threading.Event()
        self._calls = itertools.count(1)
        self._answers: dict[str, list] = {}       # our request id -> [Event, result, error]

    # ------------------------------------------------------------ declaring

    def command(self, kind: str):
        if kind not in self.lanes:
            raise ValueError(f"{kind} isn't a command in extension.toml")

        def register(fn):
            self._handlers[kind] = fn
            return fn
        return register

    def method(self, name: str):
        """Answer one of the node's requests beyond commands (an `mcp` extension's `mcp.call_tool`).
        Each runs on a thread of its own, so a slow one never holds up the rest."""
        def register(fn):
            self._methods[name] = fn
            return fn
        return register

    def on_start(self, fn):
        """Called once, after the node has said hello and given the settings."""
        self._on_start.append(fn)
        return fn

    def on_settings(self, fn):
        self._on_settings.append(fn)
        return fn

    def every(self, seconds: float, fn: Callable[[], None], *, lane: str) -> None:
        """Run `fn` every so often on a lane's thread, between its commands."""
        self._periodic.setdefault(lane, []).append([seconds, fn, 0.0])

    # ------------------------------------------------------------ talking to the node

    def _send(self, obj: dict) -> None:
        line = json.dumps(obj, separators=(",", ":"), default=str)
        with self._out:
            sys.stdout.write(line + "\n")
            sys.stdout.flush()

    def notify(self, method: str, **params) -> None:
        self._send({"jsonrpc": "2.0", "method": method, "params": params})

    def event(self, name: str, data: dict) -> None:
        """Report status. Sent only when it changed since the last time."""
        if not name.startswith(f"{self.id}."):
            raise ValueError(f"event {name} must start with {self.id}.")
        key = json.dumps(data, sort_keys=True, default=str)
        if self._events.get(name) == key:
            return
        self._events[name] = key
        self.notify("event", name=name, data=data)

    def secret(self, name: str, timeout: float = 30) -> str:
        """A vault secret this extension may use (one of permissions.secrets), opened by the node
        when it's needed. Never kept in settings or on disk."""
        return self._call("secret.get", {"name": name}, timeout)["value"]

    def request(self, method: str, params: dict, timeout: float = 30) -> dict:
        """Ask the node something (`oauth.load`); raises RuntimeError with its reason."""
        return self._call(method, params, timeout)

    def _call(self, method: str, params: dict, timeout: float) -> dict:
        rid = f"x{next(self._calls)}"
        slot = self._answers[rid] = [threading.Event(), None, None]
        try:
            self._send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
            if not slot[0].wait(timeout):
                raise RuntimeError(f"the node didn't answer {method}")
        finally:
            self._answers.pop(rid, None)
        if slot[2] is not None:
            raise RuntimeError(slot[2])
        return slot[1] or {}

    def allowed(self, path: str | Path) -> Path:
        """A path a command was given, resolved, if it's inside a folder the node allows (its roots,
        or this extension's work and state folders); otherwise PermissionError. The node decides
        the roots: the machine's dailies and its agents' project folders."""
        p = Path(path).expanduser().resolve()
        roots = [*(self.node.get("roots") or []), self.node.get("work_dir"), self.node.get("state_dir")]
        for r in roots:
            if r and (p == Path(r).resolve() or Path(r).resolve() in p.parents):
                return p
        raise PermissionError(f"{path} is outside the folders this node lets extensions use")

    def log(self, *args) -> None:
        print(*args, file=sys.stderr, flush=True)

    # ------------------------------------------------------------ running commands

    def _lane(self, lane: str) -> queue.Queue:
        q = self._lane_q.get(lane)
        if q is None:
            q = self._lane_q[lane] = queue.Queue()
            threading.Thread(target=self._lane_loop, args=(lane, q), name=f"lane-{lane}", daemon=True).start()
        return q

    def _lane_loop(self, lane: str, q: queue.Queue) -> None:
        tasks = self._periodic.get(lane, [])
        while not self._stop.is_set():
            now = time.monotonic()
            for task in tasks:
                if now >= task[2]:
                    task[2] = now + task[0]
                    try:
                        task[1]()
                    except Exception:  # noqa: BLE001 - a status check mustn't stop the lane
                        self.log(traceback.format_exc())
            due = min((t[2] for t in tasks), default=now + 1) - time.monotonic()
            try:
                job = q.get(timeout=max(0.05, min(due, 1.0)))
            except queue.Empty:
                continue
            self._execute(job)

    def _execute(self, job: Job) -> None:
        try:
            if job.cancelled:
                raise Cancelled("cancelled")
            result = self._handlers[job.kind](job)
            self.notify("done", id=job.id, result=result)
        except Cancelled:
            self.notify("failed", id=job.id, error="cancelled", retry=False, cancelled=True)
        except Retry as e:
            self.notify("failed", id=job.id, error=str(e) or "try again later", retry=True)
        except Exception as e:  # noqa: BLE001
            self.log(traceback.format_exc())
            self.notify("failed", id=job.id, error=str(e) or type(e).__name__, retry=False)
        finally:
            self._jobs.pop(job.id, None)

    # ------------------------------------------------------------ requests from the node

    def _initialize(self, p: dict) -> dict:
        self.node = {k: p.get(k) for k in ("protocol", "node", "machine", "work_dir", "state_dir", "roots")}
        self.settings = self._with_defaults(p.get("settings") or {})
        for lane in {*self._periodic}:
            self._lane(lane)
        threading.Thread(target=self._started, daemon=True).start()
        return {"protocol": PROTOCOL, "id": self.id, "version": self.manifest["extension"]["version"]}

    def _started(self) -> None:
        for fn in self._on_start:
            try:
                fn()
            except Exception:  # noqa: BLE001
                self.log(traceback.format_exc())

    def _with_defaults(self, given: dict) -> dict:
        props = (self.manifest.get("settings") or {}).get("properties") or {}
        out = {k: v["default"] for k, v in props.items() if "default" in v}
        out.update(given)
        return out

    def _start(self, p: dict) -> dict:
        kind = p["kind"]
        if kind not in self._handlers:
            raise ValueError(f"{kind} isn't a command of {self.id}")
        cid = str(p["id"])
        if cid in self._jobs:
            return {"accepted": True, "already": True}
        work = Path(p.get("work") or self.node.get("work_dir") or ".")
        work.mkdir(parents=True, exist_ok=True)
        job = self._jobs[cid] = Job(self, cid, kind, p.get("params") or {}, work, p.get("checkpoint"))
        lane = self.lanes.get(kind)
        if lane:
            self._lane(lane).put(job)
        else:
            threading.Thread(target=self._execute, args=(job,), name=f"cmd-{cid}", daemon=True).start()
        return {"accepted": True}

    def _cancel(self, p: dict) -> dict:
        job = self._jobs.get(str(p["id"]))
        if job:
            job._cancel.set()
        return {"found": job is not None}

    def _settings_changed(self, p: dict) -> dict:
        self.settings = self._with_defaults(p.get("settings") or {})
        for fn in self._on_settings:
            fn(self.settings)
        return {}

    def _answer(self, fn: Callable[[dict], Any], params: dict, rid) -> None:
        try:
            result = fn(params)
            if rid is not None:
                self._send({"jsonrpc": "2.0", "id": rid, "result": result})
        except Exception as e:  # noqa: BLE001
            if rid is not None:
                self._send({"jsonrpc": "2.0", "id": rid, "error": {"code": -32000, "message": str(e)}})

    def run(self) -> None:
        """Answer the node until it says shutdown or closes stdin."""
        methods = {"initialize": self._initialize, "command.start": self._start, "command.cancel": self._cancel,
                   "settings.changed": self._settings_changed, "shutdown": lambda p: {}}
        for line in sys.stdin:
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                self.log(f"not JSON: {line[:200]}")
                continue
            method, rid = msg.get("method"), msg.get("id")
            if method is None:            # the node answering one of ours
                slot = self._answers.get(str(rid))
                if slot:
                    slot[1] = msg.get("result")
                    slot[2] = (msg.get("error") or {}).get("message") if "error" in msg else None
                    slot[0].set()
                continue
            if method in self._methods:
                threading.Thread(target=self._answer, args=(self._methods[method], msg.get("params") or {}, rid),
                                 name=f"method-{method}", daemon=True).start()
                continue
            fn = methods.get(method)
            if fn is None:
                if rid is not None:
                    self._send({"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": f"no method {method}"}})
                continue
            try:
                result = fn(msg.get("params") or {})
                if rid is not None:
                    self._send({"jsonrpc": "2.0", "id": rid, "result": result})
            except Exception as e:  # noqa: BLE001
                if rid is not None:
                    self._send({"jsonrpc": "2.0", "id": rid, "error": {"code": -32000, "message": str(e)}})
            if method == "shutdown":
                break
        self._stop.set()
