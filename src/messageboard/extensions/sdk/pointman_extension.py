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

The node's own requests to an `@ext.method` (an answer wanted) each get a thread of their own. Its
notifications (no answer) come in streams: those for one `live` session, else one `pane`, else one
method, run in the order they came, on that stream's thread (a call's 50 mic frames a second, or an
agent's words as they stream, stay in order and cost one thread, not 50). An open pane's run on the
pane's own thread, in order with its inputs, context and close (a mute never overtakes the mic), and
one for a pane it has closed is dropped.

Panes (docs/dev/panes.md): an extension answers `pane.open` for each of its manifest's [[panes]],
then keeps the pane up to date. Each pane's open, inputs, context and close run in order on a thread
of its own. To keep one current, pane.show(blocks) (or show(board=…)) takes all of its content each
time and sends only what changed, as patches by id, so the apps animate rows and numbers in place.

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

import copy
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
STREAM_IDLE = 30.0          # seconds a notification stream's thread waits for more before it stops
CLOSED_KEPT = 1024          # closed panes remembered, so a late notification for one is dropped


def stream_key(method: str, params: Any) -> str:
    """Which stream a notification is in: its `live` session's, else its `pane`'s, else its method's."""
    if isinstance(params, dict):
        for field in ("live", "pane"):
            v = params.get(field)
            if isinstance(v, (str, int)) and not isinstance(v, bool) and v != "":
                return f"{field}:{v}"
    return f"method:{method}"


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


def changes(old: list, new: list) -> list[dict] | None:
    """What changed from one `blocks` content to the next, as patches by id: a block's changed fields
    are set, and a list that only grew gets its new entries added at the end (new comments slide in),
    so the apps keep their tab and their scroll. None when the blocks themselves changed (added, gone,
    moved or of another type): send all of it. Which tab is open is the person's, so `selected` never
    goes."""
    ops: list[dict] = []
    return ops if _same_blocks(old, new, ops) else None


def _same_blocks(old, new, ops: list[dict]) -> bool:
    if not isinstance(old, list) or not isinstance(new, list) or len(old) != len(new):
        return False
    pairs = list(zip(old, new))
    if not all(isinstance(a, dict) and isinstance(b, dict) and isinstance(b.get("id"), str)
               and a.get("id") == b["id"] and a.get("type") == b.get("type") for a, b in pairs):
        return False
    return all(_same_block(a, b, ops) for a, b in pairs)


def _same_block(a: dict, b: dict, ops: list[dict]) -> bool:
    bid = b["id"]
    for key in [*a, *(k for k in b if k not in a)]:
        before, after = a.get(key), b.get(key)
        if before == after or key == "selected":
            continue
        path = pointer("b", bid, key)
        if key == "children" and isinstance(before, list) and isinstance(after, list):
            if not _same_blocks(before, after, ops):
                return False
        elif key == "tabs" and isinstance(before, list) and isinstance(after, list):
            if len(before) != len(after) or any(s.get("id") != t.get("id") for s, t in zip(before, after)):
                return False
            for i, (s, t) in enumerate(zip(before, after)):
                if s.get("title") != t.get("title"):
                    ops.append({"op": "add", "path": pointer("b", bid, "tabs", i, "title"), "value": t.get("title")})
                if not _same_blocks(s.get("children") or [], t.get("children") or [], ops):
                    return False
        elif isinstance(before, list) and isinstance(after, list) and len(after) > len(before) \
                and after[:len(before)] == before:
            ops.extend({"op": "add", "path": f"{path}/-", "value": item} for item in after[len(before):])
        elif key in b:
            ops.append({"op": "add", "path": path, "value": after})
        else:
            ops.append({"op": "remove", "path": path})
    return True


def board_changes(old: dict, new: dict) -> list[dict]:
    """What changed from one `board` content to the next: items by id (their changed fields set, new
    ones added, gone ones removed; the apps order cards by `rank`), and the rest (`project`, `states`,
    `groups`) whole where it changed."""
    ops: list[dict] = []
    for key in [*old, *(k for k in new if k not in old)]:
        if key == "items":
            continue
        if key in new and old.get(key) != new[key]:
            ops.append({"op": "add", "path": pointer("board", key), "value": new[key]})
        elif key not in new:
            ops.append({"op": "remove", "path": pointer("board", key)})
    was = {it["id"]: it for it in old.get("items") or [] if isinstance(it, dict) and isinstance(it.get("id"), str)}
    now = [it for it in new.get("items") or [] if isinstance(it, dict) and isinstance(it.get("id"), str)]
    ids = {it["id"] for it in now}
    ops.extend({"op": "remove", "path": pointer("i", iid)} for iid in was if iid not in ids)
    for it in now:
        before = was.get(it["id"])
        if before is None:
            ops.append({"op": "add", "path": "/board/items/-", "value": it})
            continue
        for key in [*before, *(k for k in it if k not in before)]:
            if key in it and before.get(key) != it[key]:
                ops.append({"op": "add", "path": pointer("i", it["id"], key), "value": it[key]})
            elif key not in it:
                ops.append({"op": "remove", "path": pointer("i", it["id"], key)})
    return ops


def _find(content, kind: str, iid: str) -> dict | None:
    """The block (kind "b") or board item ("i") with this id, in content as the apps have it."""
    if kind == "i":
        items = content.get("items") if isinstance(content, dict) else None
        return next((it for it in items or [] if isinstance(it, dict) and it.get("id") == iid), None)
    for block in content if isinstance(content, list) else []:
        if not isinstance(block, dict):
            continue
        if block.get("id") == iid:
            return block
        lists = [block.get("children")] + [t.get("children") for t in block.get("tabs") or [] if isinstance(t, dict)]
        for children in lists:
            if (found := _find(children, "b", iid)) is not None:
                return found
    return None


_UNSET, _UNKNOWN = object(), object()     # what show compares with: nothing sent yet, or after a hand-made patch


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
        self._last: Any = _UNSET                       # what the apps have, for show
        self._shown = threading.Lock()

    def set(self, blocks: list | None = None, *, board: dict | None = None) -> None:
        """All of its content: blocks (v2) for a `blocks` pane, or a `board`."""
        if (blocks is None) == (board is None):
            raise ValueError("set takes blocks or a board")
        with self._shown:
            if board is None:
                self._notify("pane.set", blocks=blocks)
            else:
                self._notify("pane.set", board=board)
            self._last = copy.deepcopy(blocks if board is None else board)

    def show(self, blocks: list | None = None, *, board: dict | None = None) -> None:
        """All of its content as it is now: only what changed since the last goes out, as patches by id
        (changes, board_changes), or all of it when the blocks themselves changed. Nothing when nothing
        did."""
        if (blocks is None) == (board is None):
            raise ValueError("show takes blocks or a board")
        new = copy.deepcopy(blocks if board is None else board)
        with self._shown:
            last = self._last
            if last is _UNSET or last is _UNKNOWN:
                ops = None
            elif last == new:
                return
            else:
                ops = changes(last, new) if board is None else board_changes(last, new)
            if ops is None:
                self._notify("pane.set", **({"blocks": new} if board is None else {"board": new}))
            elif ops:
                self._notify("pane.patch", patch=ops)
            self._last = new

    def patch(self, ops: list[dict]) -> None:
        """RFC 6902 operations on its content (add, replace and remove). Paths go through ids,
        /b/<block>/… or /i/<item>/…, so a patch still lands when a list above it grows."""
        if ops:
            with self._shown:
                self._notify("pane.patch", patch=ops)
                self._last = _UNKNOWN

    def update(self, block: str, **fields) -> None:
        """Set some of one block's fields, there before or not: pane.update("count", value=3, tone="good")."""
        self._set_fields("b", block, fields)

    def update_item(self, item: str, **fields) -> None:
        """Set some of one board item's fields: pane.update_item("lin_9f2", state="Done", category="done")."""
        self._set_fields("i", item, fields)

    def _set_fields(self, kind: str, iid: str, fields: dict) -> None:
        """A patch of field sets, kept in what show compares with, so the next show sends only what
        changed after it."""
        if not fields:
            return
        with self._shown:
            self._notify("pane.patch", patch=[{"op": "add", "path": pointer(kind, iid, k), "value": v}
                                              for k, v in fields.items()])
            target = None if self._last is _UNSET or self._last is _UNKNOWN else _find(self._last, kind, iid)
            if target is None:
                self._last = _UNKNOWN
            else:
                target.update(copy.deepcopy(fields))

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
        self._streams: dict[str, queue.SimpleQueue] = {}    # a notification stream's key -> its queue
        self._streams_lock = threading.Lock()
        self._openers: dict[str, Callable[[Pane], dict]] = {}
        self._panes: dict[str, Pane] = {}
        self._panes_lock = threading.Lock()
        self._closed: dict[str, None] = {}    # ids of panes it opened and has closed, newest last (CLOSED_KEPT)

    # ------------------------------------------------------------ declaring

    def command(self, kind: str):
        if kind not in self.lanes:
            raise ValueError(f"{kind} isn't a command in extension.toml")

        def register(fn):
            self._handlers[kind] = fn
            return fn
        return register

    def method(self, name: str):
        """Answer one of the node's requests beyond commands (an `mcp` extension's `mcp.call_tool`), or
        take its notifications (`agents.text`, `pane.mic`). A request runs on a thread of its own, so a
        slow one never holds up the rest. Notifications run in order within their stream (`stream_key`):
        one stream's slow handler holds up only that stream. An open pane's run on the pane's thread, in
        order with its inputs, context and close."""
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
        """The panes open now (only one [[panes]] id's, if given), once their open is answered: for a
        task that keeps them current."""
        with self._panes_lock:
            panes = [p for p in self._panes.values() if open_id is None or p.open == open_id]
        return [p for p in panes if p._held is None and p.closed is None]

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
        or this extension's work, state and settings folders); otherwise PermissionError. The node
        decides the roots: the machine's dailies and its agents' project folders."""
        p = Path(path).expanduser().resolve()
        roots = [*(self.node.get("roots") or []), self.node.get("work_dir"), self.node.get("state_dir"),
                 self.node.get("config_dir")]
        for r in roots:
            if r and (p == Path(r).resolve() or Path(r).resolve() in p.parents):
                return p
        raise PermissionError(f"{path} is outside the folders this node lets extensions use")

    @property
    def config_dir(self) -> Path | None:
        """This extension's settings folder on the machine (`~/.config/pointman/extensions/<id>`): the
        node keeps its config.toml there, and the extension may keep its own files beside it."""
        d = self.node.get("config_dir")
        return Path(d) if d else None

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
        self.node = {k: p.get(k) for k in ("protocol", "node", "machine", "work_dir", "state_dir", "config_dir",
                                           "roots")}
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

    def _notified(self, method: str, fn: Callable[[dict], Any], params: Any) -> None:
        """A notification goes on its stream's queue, in the order it came; a stream with none waiting
        gets a thread, which stops once it has had nothing for STREAM_IDLE."""
        key = stream_key(method, params)
        if key.startswith("pane:"):
            pid = key[len("pane:"):]
            with self._panes_lock:
                pane, closed = self._panes.get(pid), pid in self._closed
            if pane is not None:        # an open pane's: in order with its inputs, context and close
                pane._q.put(("notify", (method, fn, params), None))
                return
            if closed:                  # one it opened and has closed: a late frame has nowhere to go
                return
        with self._streams_lock:
            q = self._streams.get(key)
            if q is None:
                q = self._streams[key] = queue.SimpleQueue()
                threading.Thread(target=self._stream, args=(key, q), name=f"stream-{key}", daemon=True).start()
            q.put((method, fn, params))

    def _stream(self, key: str, q: queue.SimpleQueue) -> None:
        while True:
            try:
                method, fn, params = q.get(timeout=STREAM_IDLE)
            except queue.Empty:
                with self._streams_lock:
                    if q.empty():       # nothing came while it waited: the next one starts a thread again
                        if self._streams.get(key) is q:
                            del self._streams[key]
                        return
                continue
            try:
                fn(params)
            except Exception:  # noqa: BLE001 - one bad notification mustn't stop its stream
                self.log(f"{method}: " + traceback.format_exc())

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
        with pane._shown:                    # what the apps have now, unless it showed more while opening
            if pane._last is _UNSET:
                content = answer.get("blocks", answer.get("board"))
                pane._last = copy.deepcopy(content) if content is not None else _UNKNOWN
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
            if kind == "notify":            # a notification carrying this pane (a call's pane.mic): no answer
                method, fn, params = value
                try:
                    fn(params)
                except Exception:  # noqa: BLE001 - one bad notification mustn't stop the pane
                    self.log(f"{method}: " + traceback.format_exc())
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
            self._closed[pane.id] = None
            while len(self._closed) > CLOSED_KEPT:
                del self._closed[next(iter(self._closed))]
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
                if rid is None:
                    self._notified(method, self._methods[method], msg.get("params") or {})
                else:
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
