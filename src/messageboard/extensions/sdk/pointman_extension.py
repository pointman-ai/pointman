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

Panes (docs/dev/panes.md): an extension answers `pane.open` for each of its manifest's [[panes]],
then keeps the pane up to date. Each pane's open, inputs, context and close run in order on a thread
of its own.

    @ext.pane("counter")
    def counter(pane):
        n = 0

        @pane.on_input
        def tap(event):
            nonlocal n
            if event["block"] != "plus":
                raise Refused("only + works")
            n += 1
            pane.update("count", value=n)          # a patch: /b/count/value

        return {"title": "Counter", "blocks": [{"type": "stat", "id": "count", "label": "Taps", "value": 0},
                                               {"type": "actions", "id": "plus", "buttons": [...]}]}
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


class Refused(Exception):
    """Turn down a pane's input: the app undoes what it showed early (a card snaps back) and shows
    why, as `raise Refused("Linear decides when parents close")`."""


def pointer(*parts) -> str:
    """A patch path from its parts, each escaped (RFC 6901): pointer("b", "files", 2) is /b/files/2."""
    return "".join("/" + str(part).replace("~", "~0").replace("/", "~1") for part in parts)


class Pane:
    """One open pane: what opened it, and the line to the person's apps showing it. Given to the
    extension's @ext.pane handler, which returns its first content; set and patch change it after."""

    def __init__(self, ext: Extension, pid: str, params: dict):
        self._ext = ext
        self.id = pid
        self.open = str(params.get("open") or "")     # which of the manifest's [[panes]]
        self.target = params.get("target") or {}       # what to show: {"url": …}, {"item": "MB-286"}
        self.context = params.get("context") or {}     # what the person is looking at: thread, item, agent, post, file
        self.viewer = params.get("viewer") or {}       # who: {person, device}
        self.closed: str | None = None                 # why it closed, once it has
        self._input: Callable[[dict], Any] | None = None
        self._on_context: list[Callable[[dict], Any]] = []
        self._on_close: list[Callable[[str], Any]] = []
        self._q: queue.Queue = queue.Queue()
        self._lock = threading.Lock()
        self._held: list[dict] | None = []             # what it sent before its open was answered

    def set(self, blocks: list | None = None, *, board: dict | None = None) -> None:
        """All of its content: blocks (v2) for a `blocks` pane, or a `board`."""
        if (blocks is None) == (board is None):
            raise ValueError("set takes blocks or a board")
        if board is None:
            self._notify("pane.set", blocks=blocks)
        else:
            self._notify("pane.set", board=board)

    def patch(self, ops: list[dict]) -> None:
        """RFC 6902 operations on its content. Paths go through ids, /b/<block>/… or /i/<item>/…,
        so a patch still lands when a list above it grows."""
        if ops:
            self._notify("pane.patch", patch=ops)

    def update(self, block: str, **fields) -> None:
        """Set some of one block's fields, there before or not: pane.update("count", value=3, tone="good")."""
        self.patch([{"op": "add", "path": pointer("b", block, k), "value": v} for k, v in fields.items()])

    def update_item(self, item: str, **fields) -> None:
        """Set some of one board item's fields: pane.update_item("lin_9f2", state="Done", category="done")."""
        self.patch([{"op": "add", "path": pointer("i", item, k), "value": v} for k, v in fields.items()])

    def set_title(self, title: str) -> None:
        self._notify("pane.title", title=title)

    def close(self, reason: str = "closed") -> None:
        """Close it from the extension's side: what it showed is gone, say."""
        if self._ext._drop_pane(self, reason):
            self._ext.notify("pane.closed", pane=self.id, reason=reason)

    def on_input(self, fn: Callable[[dict], Any]):
        """fn(event) for each tap, submit, select, scroll_end, resize or board gesture
        ({kind, block, value} or {kind, item, to}). Change the pane to answer it; raise Refused to
        turn it down. A pane with no handler refuses every input."""
        self._input = fn
        return fn

    def on_context(self, fn: Callable[[dict], Any]):
        """fn(context) when what the person is looking at changes (pane.context has it too)."""
        self._on_context.append(fn)
        return fn

    def on_close(self, fn: Callable[[str], Any]):
        """fn(reason) once it's closed, by either side: stop what feeds it."""
        self._on_close.append(fn)
        return fn

    def _notify(self, method: str, **params) -> None:
        msg = {"jsonrpc": "2.0", "method": method, "params": {"pane": self.id, **params}}
        with self._lock:
            if self.closed is not None:
                return
            if self._held is not None:
                self._held.append(msg)
                return
            self._ext._send(msg)


class Extension:
    def __init__(self, manifest: str | Path | None = None):
        root = Path(manifest) if manifest else Path(sys.modules["__main__"].__file__).resolve().parents[1]
        if root.is_dir():
            root = root / "extension.toml"
        self.manifest = tomllib.loads(root.read_text(encoding="utf-8"))
        self.id = self.manifest["extension"]["id"]
        self.lanes = {c["kind"]: c.get("lane") for c in self.manifest.get("commands", [])}
        self.pane_formats = {p["id"]: p.get("format") for p in self.manifest.get("panes", [])}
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
        self._openers: dict[str, Callable[[Pane], dict]] = {}
        self._panes: dict[str, Pane] = {}
        self._panes_lock = threading.Lock()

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

    def pane(self, open_id: str):
        """Open one of the manifest's [[panes]]: fn(pane) returns its first content, {"title": …,
        "blocks": […]} (or "board": {…}, or a page's "path"), and the format comes from the manifest.
        An error is the node's answer, and the pane doesn't open."""
        if open_id not in self.pane_formats:
            raise ValueError(f"{open_id} isn't a pane in extension.toml")

        def register(fn):
            self._openers[open_id] = fn
            return fn
        return register

    def panes(self, open_id: str | None = None) -> list[Pane]:
        """The panes open now (only one [[panes]] id's, if given), for a task that keeps them current."""
        with self._panes_lock:
            return [p for p in self._panes.values() if open_id is None or p.open == open_id]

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

    # ------------------------------------------------------------ panes

    def _pane_message(self, method: str, p: dict, rid) -> None:
        pid = str(p.get("pane") or "")
        if method == "pane.open":
            opener = self._openers.get(str(p.get("open") or ""))
            with self._panes_lock:
                if opener is None:
                    why = f"{p.get('open')} isn't a pane of {self.id}"
                elif not pid or pid in self._panes:
                    why = f"pane {pid!r} is already open" if pid else "pane.open has no pane"
                else:
                    why = None
                    pane = self._panes[pid] = Pane(self, pid, p)
            if why:
                self._reply_error(rid, why)
                return
            threading.Thread(target=self._pane_loop, args=(pane, opener, rid), name=f"pane-{pid}",
                             daemon=True).start()
            return
        with self._panes_lock:
            pane = self._panes.get(pid)
        if pane is None:
            self._reply_error(rid, f"no pane {pid} is open")
        elif method == "pane.close":
            self._drop_pane(pane, str(p.get("reason") or "closed"))
        elif method == "pane.context":
            pane._q.put(("context", p.get("context") or {}, rid))
        else:
            pane._q.put(("input", p.get("event") or {}, rid))

    def _pane_loop(self, pane: Pane, opener: Callable[[Pane], dict], rid) -> None:
        try:
            answer = self._opened(pane, opener(pane))
        except Exception as e:  # noqa: BLE001 - the node's answer says why it didn't open
            self.log(traceback.format_exc())
            self._drop_pane(pane, "failed")
            self._reply_error(rid, str(e) or type(e).__name__)
            return
        with pane._lock:                     # the answer first, then what it sent while opening
            self._send({"jsonrpc": "2.0", "id": rid, "result": answer})
            held, pane._held = pane._held or [], None
            for msg in held:
                self._send(msg)
        while True:
            kind, value, rid = pane._q.get()
            if kind == "close":
                for fn in pane._on_close:
                    self._guarded(fn, value)
                return
            if kind == "context":
                pane.context = value
                for fn in pane._on_context:
                    self._guarded(fn, value)
                continue
            try:
                if pane._input is None:
                    raise Refused("this pane takes no input")
                pane._input(value)
                result = {"jsonrpc": "2.0", "id": rid, "result": {}}
            except Refused as e:
                result = {"jsonrpc": "2.0", "id": rid, "error": {"code": -32000, "message": str(e) or "refused"}}
            except Exception as e:  # noqa: BLE001 - an input that broke is refused, with why
                self.log(traceback.format_exc())
                result = {"jsonrpc": "2.0", "id": rid, "error": {"code": -32000, "message": str(e) or type(e).__name__}}
            if rid is not None:
                self._send(result)

    def _opened(self, pane: Pane, answer: Any) -> dict:
        if not isinstance(answer, dict):
            raise TypeError(f"the {pane.open} pane's handler must return a dict, not {type(answer).__name__}")
        answer = {"format": self.pane_formats.get(pane.open), **answer}
        fmt = answer["format"]
        need = {"blocks": ("blocks", list, "an array"), "board": ("board", dict, "an object"),
                "page": ("path", str, "a string")}.get(fmt)
        if need is None:
            raise ValueError(f"the {pane.open} pane has no format (blocks, board or page) in extension.toml")
        if not isinstance(answer.get(need[0]), need[1]):
            raise TypeError(f"a {fmt} pane opens with its {need[0]}, {need[2]}")
        return answer

    def _drop_pane(self, pane: Pane, reason: str) -> bool:
        """It's closed: no more sending, and its on_close handlers run after what's queued. False if
        it already was."""
        with pane._lock:
            if pane.closed is not None:
                return False
            pane.closed = reason
        with self._panes_lock:
            if self._panes.get(pane.id) is pane:
                del self._panes[pane.id]
        pane._q.put(("close", reason, None))
        return True

    def _guarded(self, fn: Callable, *args) -> None:
        try:
            fn(*args)
        except Exception:  # noqa: BLE001 - one handler mustn't stop the pane
            self.log(traceback.format_exc())

    def _reply_error(self, rid, message: str) -> None:
        if rid is not None:
            self._send({"jsonrpc": "2.0", "id": rid, "error": {"code": -32000, "message": message}})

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
            if method in ("pane.open", "pane.input", "pane.context", "pane.close"):
                self._pane_message(method, msg.get("params") or {}, rid)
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
