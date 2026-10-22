"""A stand-in node, for an extension's own tests outside core (MB-38). Standard library only, like
pointman_extension, so an extension's repo tests against it without the board's packages:

    from pointman_extension_testing import StandInNode

    def test_render(tmp_path):
        with StandInNode(".", secrets={"demo.key": "k"}, state_dir=tmp_path) as node:
            done = node.run("demo.render", {"frames": 10})
            assert done.result == {"frames": 10}
            assert done.outputs[0]["kind"] == "video"

It starts the extension the way a node does (its extension.toml's [run] command, from its folder,
with pointman_extension on its path), says hello with the settings, sends commands and waits for them,
and answers what the extension asks: secrets only within its permissions, as the node does, from
the fakes it's given. What it doesn't do: the node's restarts, checkpoint files, params checked
against the manifest's schemas, or anything reaching the board.

Panes (docs/dev/panes.md) open as the node opens them, and keep their content as an app would, with
each set and patch applied:

    view = node.open_pane("counter", target={"n": 1})
    view.input("tap", block="plus")              # raises InputRefused with the extension's reason
    assert view.block("count")["value"] == 1
    assert not view.problems                     # sets and patches that wouldn't apply, and why

It checks blocks only for an id each, unique in the pane, and a type; the node checks them fully.
"""

from __future__ import annotations

import copy
import itertools
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

PROTOCOL = 1
SDK = Path(__file__).resolve().parent         # where pointman_extension is, put on the extension's path
ENV_KEEP = ("PATH", "HOME", "USER", "LANG", "LC_ALL", "TMPDIR", "PYTHONUTF8")
FRAME_MAX = 1 << 20                            # a pane's frame, as the stream's limit: 1 MiB


class ExtensionFailed(Exception):
    """A command failed: `retry` when the extension said it's worth trying again later."""

    def __init__(self, message: str, *, retry: bool = False, cancelled: bool = False):
        super().__init__(message)
        self.retry = retry
        self.cancelled = cancelled


@dataclass
class Done:
    """A finished command: what it returned, and what it reported on the way."""
    result: Any = None
    progress: list[dict] = field(default_factory=list)      # {fraction, stage, detail}, each one sent
    outputs: list[dict] = field(default_factory=list)       # {path, kind, role, meta}
    checkpoints: list[Any] = field(default_factory=list)


@dataclass
class _Run:
    done: threading.Event = field(default_factory=threading.Event)
    record: Done = field(default_factory=Done)
    error: ExtensionFailed | None = None


class InputRefused(Exception):
    """The extension turned a pane's input down; the message is its reason, as the app shows it."""


class PatchError(ValueError):
    pass


def _unescape(token: str) -> str:
    return token.replace("~1", "/").replace("~0", "~")


def _find_block(blocks: list, bid: str) -> tuple[list, int] | None:
    """Where the block with this id is, anywhere in the tree: its list and its index there."""
    for i, block in enumerate(blocks):
        if not isinstance(block, dict):
            continue
        if block.get("id") == bid:
            return blocks, i
        lists = [block.get("children")] + [t.get("children") for t in block.get("tabs") or [] if isinstance(t, dict)]
        for children in lists:
            if isinstance(children, list) and (found := _find_block(children, bid)):
                return found
    return None


def _locate(content: list | dict, path: str) -> tuple[Any, str | int]:
    """A patch path's parent and its last key. Paths go through ids, /b/<block>/… or /i/<item>/…, or
    are plain pointers from the top of the content as a set sends it: /blocks/… or /board/…"""
    tokens = [_unescape(t) for t in path.split("/")[1:]] if path.startswith("/") else []
    top = "blocks" if isinstance(content, list) else "board"
    if len(tokens) >= 2 and tokens[0] == top:
        parent, key = content, tokens[1]
        for token in tokens[2:]:
            parent, key = _child(parent, key, path), token
        if isinstance(parent, list) and key != "-":
            if not str(key).isdigit():
                raise PatchError(f"{path!r}: {key!r} isn't an index")
            key = int(key)
        return parent, key
    if len(tokens) < 2 or tokens[0] not in ("b", "i"):
        raise PatchError(f"{path!r}: a pane's patch paths start /b/<block id> or /i/<item id>, or /{top}/ from the top")
    if tokens[0] == "b":
        found = _find_block(content, tokens[1]) if isinstance(content, list) else None
    else:
        items = content.get("items") if isinstance(content, dict) else None
        found = next(((items, i) for i, it in enumerate(items or []) if isinstance(it, dict)
                      and it.get("id") == tokens[1]), None)
    if found is None:
        raise PatchError(f"{path!r}: no {'block' if tokens[0] == 'b' else 'item'} {tokens[1]!r}")
    parent, key = found
    for token in tokens[2:]:
        parent, key = _child(parent, key, path), token
    if isinstance(parent, list) and key != "-":
        if not str(key).isdigit():
            raise PatchError(f"{path!r}: {key!r} isn't an index")
        key = int(key)
    return parent, key


def _child(parent: Any, key: str | int, path: str) -> Any:
    try:
        return parent[int(key) if isinstance(parent, list) else key]
    except (KeyError, IndexError, ValueError, TypeError):
        raise PatchError(f"{path!r}: nothing at {key!r}") from None


def _add(content, path, value):
    parent, key = _locate(content, path)
    if isinstance(parent, list):
        if key == "-":
            parent.append(value)
        elif 0 <= key <= len(parent):
            parent.insert(key, value)
        else:
            raise PatchError(f"{path!r}: {key} is past the end")
    elif isinstance(parent, dict):
        parent[key] = value
    else:
        raise PatchError(f"{path!r}: can't add inside {type(parent).__name__}")


def _remove(content, path):
    parent, key = _locate(content, path)
    _child(parent, key, path)
    del parent[key]


def _replace(content, path, value):
    parent, key = _locate(content, path)
    _child(parent, key, path)
    parent[key] = value


def apply_patch(content: list | dict, ops: list[dict]) -> list | dict:
    """A pane's patch, as the node applies it: RFC 6902's add, replace and remove (a patch with any
    other op is dropped whole). The content with every operation applied, or PatchError and the
    content as it was. /b/<id> alone is the block itself: replace swaps it, remove takes it out, add
    puts one before it."""
    out = copy.deepcopy(content)
    for op in ops:
        kind, path = op.get("op"), str(op.get("path", ""))
        if kind == "add":
            _add(out, path, copy.deepcopy(op.get("value")))
        elif kind == "remove":
            _remove(out, path)
        elif kind == "replace":
            _replace(out, path, copy.deepcopy(op.get("value")))
        else:
            raise PatchError(f"{kind!r} isn't one of add, replace and remove, which is all a pane's patch takes")
    return out


def block_problems(blocks: Any) -> list[str]:
    """The little a stand-in checks: each block has a type and an id, unique in the pane."""
    if not isinstance(blocks, list):
        return ["blocks must be a list"]
    problems, seen = [], set()

    def walk(items, where):
        for i, b in enumerate(items):
            here = f"{where}[{i}]"
            if not isinstance(b, dict) or not b.get("type"):
                problems.append(f"{here} has no type")
                continue
            bid = b.get("id")
            if not isinstance(bid, str) or not bid:
                problems.append(f"{here} ({b['type']}) has no id")
            elif bid in seen:
                problems.append(f"{here}: the id {bid!r} is used twice")
            seen.add(bid)
            if isinstance(b.get("children"), list):
                walk(b["children"], f"{here}.children")
            for t, tab in enumerate(b.get("tabs") or []):
                if isinstance(tab, dict) and isinstance(tab.get("children"), list):
                    walk(tab["children"], f"{here}.tabs[{t}].children")
    walk(blocks, "blocks")
    return problems


CATEGORIES = ("triage", "backlog", "todo", "active", "review", "done", "dropped")   # projects.md's seven


def board_problems(board: Any) -> list[str]:
    """The little a stand-in checks of a board: items with an id each, used once, and every state's
    and item's category one of the seven."""
    if not isinstance(board, dict) or not isinstance(board.get("items"), list):
        return ["a board is an object with items"]
    problems, seen = [], set()
    seven = ", ".join(CATEGORIES)
    for i, state in enumerate(board.get("states") or []):
        if not isinstance(state, dict) or state.get("category") not in CATEGORIES:
            name = state.get("name") if isinstance(state, dict) else None
            problems.append(f"states[{i}] ({name!r}): {state.get('category') if isinstance(state, dict) else None!r} "
                            f"isn't one of {seven}")
    for i, item in enumerate(board["items"]):
        iid = item.get("id") if isinstance(item, dict) else None
        if not isinstance(iid, str) or not iid:
            problems.append(f"items[{i}] has no id")
        elif iid in seen:
            problems.append(f"items[{i}]: the id {iid!r} is used twice")
        seen.add(iid)
        if isinstance(item, dict) and "category" in item and item["category"] not in CATEGORIES:
            problems.append(f"items[{i}] ({iid!r}): {item['category']!r} isn't one of {seven}")
    return problems


class PaneView:
    """A pane as an app sees it: the content, with every set and patch applied, and its inputs."""

    def __init__(self, node: StandInNode, pid: str, open_id: str):
        self._node = node
        self.id = pid
        self.open = open_id
        self.format: str | None = None
        self.title: str | None = None
        self.content: list | dict | None = None     # blocks (a list) or a board (a dict)
        self.path: str | None = None                 # a page's
        self.closed: str | None = None               # why it closed, once it has
        self.frames: list[tuple[str, dict]] = []     # what the extension sent after opening: (method, params)
        self.problems: list[str] = []                # what the node would have refused, and why
        self._opened = False
        self._changed = threading.Condition()

    @property
    def blocks(self) -> list | None:
        return self.content if self.format == "blocks" else None

    @property
    def board(self) -> dict | None:
        return self.content if self.format == "board" else None

    def block(self, bid: str) -> dict | None:
        found = _find_block(self.content, bid) if isinstance(self.content, list) else None
        return found[0][found[1]] if found else None

    def item(self, iid: str) -> dict | None:
        items = self.content.get("items") if isinstance(self.content, dict) else None
        return next((it for it in items or [] if isinstance(it, dict) and it.get("id") == iid), None)

    def input(self, kind: str, *, timeout: float = 30, **event) -> None:
        """Send an input, as the app does (`input("tap", block="plus")`, `input("move", item=…, to=…)`),
        and wait for the extension's answer: its patch is applied by then. InputRefused if it said no."""
        try:
            self._node._request("pane.input", {"pane": self.id, "event": {"kind": kind, **event}}, timeout)
        except ExtensionFailed as e:
            raise InputRefused(str(e).removeprefix(f"{self._node.id}: ")) from None

    def look_at(self, context: dict) -> None:
        """What the person is looking at changed: pane.context."""
        self._node._send({"jsonrpc": "2.0", "method": "pane.context", "params": {"pane": self.id, "context": context}})

    def close(self, reason: str = "closed") -> None:
        """Close it from the node's side, as core does when the app goes."""
        self._node._send({"jsonrpc": "2.0", "method": "pane.close", "params": {"pane": self.id, "reason": reason}})
        self._took("closed", {"reason": reason}, record=False)

    def wait(self, test: Callable[[PaneView], bool], timeout: float = 10) -> PaneView:
        """Wait until test(view) holds: for what a periodic task changes."""
        deadline = time.monotonic() + timeout
        with self._changed:
            while not test(self):
                left = deadline - time.monotonic()
                if left <= 0:
                    raise AssertionError(f"pane {self.id} didn't get there in {timeout:.1f} s: {self.content!r}")
                self._changed.wait(left)
        return self

    def _took(self, method: str, p: dict, record: bool = True) -> None:
        with self._changed:
            if record:
                self.frames.append((method, p))
            if not self._opened and method != "opened":
                self.problems.append(f"{method} before the pane was open")
            elif self.closed is not None and method != "opened":
                pass                                  # in flight as it closed: the node drops it
            elif method == "opened":
                self._opened = True
                self.format, self.title = p.get("format"), p.get("title")
                self.path = p.get("path")
                self.content = p.get("blocks") if self.format == "blocks" else p.get("board")
                self._check_set(self.content)
            elif method == "pane.set":
                content = p.get("blocks") if self.format == "blocks" else p.get("board")
                if self._check_set(content):
                    self.content = content
            elif method == "pane.patch":
                try:
                    self.content = apply_patch(self.content, p.get("patch") or [])
                except PatchError as e:
                    self.problems.append(f"patch: {e}")
                else:
                    if self.format == "blocks":
                        self.problems.extend(block_problems(self.content))
                    elif self.format == "board":
                        self.problems.extend(board_problems(self.content))
            elif method == "pane.title":
                self.title = p.get("title")
            elif method in ("pane.closed", "closed"):
                self.closed = str(p.get("reason") or "closed")
            self._changed.notify_all()

    def _check_set(self, content) -> bool:
        if self.format == "page":
            return True
        size = len(json.dumps(content, separators=(",", ":")).encode())
        problems = [f"a set of {size} bytes is over the 1 MiB a frame"] if size > FRAME_MAX else []
        if self.format == "blocks":
            problems += block_problems(content)
        else:
            problems += board_problems(content)
        self.problems.extend(problems)
        return not problems


def allows_secret(patterns: list[str], name: str) -> bool:
    """The node's rule: named outright, or under a prefix ending `.*` (`rota.*` covers rota.work)."""
    return any(p == name or (p.endswith(".*") and name.startswith(p[:-1]) and len(name) > len(p) - 1)
               for p in patterns)


class StandInNode:
    def __init__(self, root: str | Path = ".", *, settings: dict | None = None,
                 secrets: dict[str, str] | None = None, methods: dict[str, Callable[[dict], Any]] | None = None,
                 state_dir: str | Path | None = None, roots: list[str | Path] | None = None,
                 env: dict[str, str] | None = None, node: str = "stand-in", machine: str = "test-machine",
                 config_dir: str | Path | None = None):
        """root: the extension's folder (its extension.toml). secrets: the vault as the extension may see
        it, by name; secret.get and secret.list only reach the names its permissions cover. methods:
        anything more it may ask the node (an mcp extension's `oauth.load`), answered by these.
        config_dir: its settings folder (a node's `~/.config/pointman/extensions/<id>`); one in the
        state folder's parent when not given."""
        self.root = Path(root).resolve()
        self.manifest = tomllib.loads((self.root / "extension.toml").read_text(encoding="utf-8"))
        self.id = self.manifest["extension"]["id"]
        if "run" not in self.manifest:
            raise ValueError(f"{self.id} has no [run]: nothing to start")
        self.settings = settings or {}
        self.secrets = dict(secrets or {})
        self.methods = dict(methods or {})
        self._tmp = None if state_dir else tempfile.TemporaryDirectory(prefix=f"{self.id}-")
        self.state_dir = Path(state_dir or self._tmp.name) / "extensions" / self.id
        self.work_dir = self.state_dir / "work"
        self.config_dir = Path(config_dir) if config_dir else self.state_dir.parent.parent / "config" / self.id
        self.roots = [str(Path(r).expanduser().resolve()) for r in (roots or [])]
        self.extra_env = env or {}
        self.node, self.machine = node, machine
        self.events: dict[str, dict] = {}            # each event's latest data, by name
        self.asked: list[tuple[str, dict]] = []       # what the extension asked the node, in order
        self.info: dict = {}                          # its answer to initialize: protocol, id, version
        self._proc: subprocess.Popen | None = None
        self._ids = itertools.count(1)
        self._pending: dict[int, list] = {}           # request id -> [Event, result, error]
        self._runs: dict[str, _Run] = {}
        self._panes: dict[str, PaneView] = {}
        self._write = threading.Lock()
        self._stderr: list[str] = []

    # ------------------------------------------------------------ the process

    def __enter__(self) -> StandInNode:
        self.start()
        return self

    def __exit__(self, *exc) -> None:
        self.stop()

    def start(self, timeout: float = 20) -> dict:
        """Start it and say hello; returns its answer (protocol, id, version)."""
        argv = list(self.manifest["run"]["command"])
        if str(self.manifest["run"].get("runtime", "")).startswith("python") and argv[0] in ("python", "python3"):
            argv[0] = sys.executable
        env = {k: os.environ[k] for k in ENV_KEEP if k in os.environ}
        env["PYTHONUNBUFFERED"] = "1"
        env["PYTHONPATH"] = os.pathsep.join([str(self.root), str(SDK)])
        env.update(self.extra_env)
        self.work_dir.mkdir(parents=True, exist_ok=True)
        self.config_dir.mkdir(parents=True, exist_ok=True)
        self._proc = subprocess.Popen(argv, cwd=self.root, env=env, stdin=subprocess.PIPE,
                                      stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        threading.Thread(target=self._read, daemon=True).start()
        threading.Thread(target=self._read_stderr, daemon=True).start()
        self.info = self._request("initialize", {
            "protocol": PROTOCOL, "node": self.node, "machine": self.machine, "settings": self.settings,
            "work_dir": str(self.work_dir), "state_dir": str(self.state_dir), "config_dir": str(self.config_dir),
            "roots": self.roots}, timeout)
        if self.info.get("protocol") != PROTOCOL:
            raise ExtensionFailed(f"{self.id} speaks protocol {self.info.get('protocol')}, nodes {PROTOCOL}")
        return self.info

    def stop(self, timeout: float = 5) -> None:
        proc = self._proc
        if proc is not None and proc.poll() is None:
            try:
                self._request("shutdown", {}, timeout)
            except ExtensionFailed:
                pass
            try:
                proc.stdin.close()
                proc.wait(timeout)
            except (OSError, subprocess.TimeoutExpired):
                proc.kill()
                proc.wait()
        if self._tmp is not None:
            self._tmp.cleanup()

    @property
    def log(self) -> str:
        """What it wrote to stderr (its log), so far."""
        return "".join(self._stderr)

    # ------------------------------------------------------------ what a test does

    def run(self, kind: str, params: dict | None = None, *, timeout: float = 30, cid: str | None = None,
            checkpoint: Any = None) -> Done:
        """Start one command and wait for it. Raises ExtensionFailed if it fails."""
        cid = cid or f"cmd-{next(self._ids)}"
        run = self._runs[cid] = _Run()
        self._request("command.start", {"id": cid, "kind": kind, "params": params or {},
                                        "work": str(self.work_dir / cid), "checkpoint": checkpoint})
        if not run.done.wait(timeout):
            raise ExtensionFailed(f"{kind} didn't finish in {timeout:.0f} s", retry=True)
        self._runs.pop(cid, None)
        if run.error:
            raise run.error
        return run.record

    def cancel(self, cid: str) -> dict:
        return self._request("command.cancel", {"id": cid})

    def call(self, method: str, params: dict | None = None, *, timeout: float = 30) -> Any:
        """Ask it one of its own methods (`@ext.method`), as the node does for an mcp extension."""
        return self._request(method, params or {}, timeout)

    def notify(self, method: str, params: dict | None = None) -> None:
        """Send it a notification for one of its `@ext.method`s (no answer), as the node sends a call's
        `pane.mic` frames or a live session's `agents.text`."""
        self._send({"jsonrpc": "2.0", "method": method, "params": params or {}})

    def change_settings(self, settings: dict) -> None:
        self.settings = settings
        self._request("settings.changed", {"settings": settings})

    def open_pane(self, open_id: str, target: dict | None = None, *, context: dict | None = None,
                  viewer: dict | None = None, timeout: float = 30) -> PaneView:
        """Open one of its [[panes]], as the node does for an app. ExtensionFailed if it won't."""
        view = PaneView(self, f"pane_{next(self._ids)}", open_id)
        self._panes[view.id] = view
        try:
            self._request("pane.open", {
                "pane": view.id, "open": open_id, "target": target or {}, "context": context or {},
                "viewer": viewer or {"person": "james", "device": "test-device"}}, timeout,
                on_answer=lambda answer: view._took("opened", answer or {}, record=False))
        except ExtensionFailed:
            self._panes.pop(view.id, None)
            raise
        return view

    # ------------------------------------------------------------ talking

    def _send(self, obj: dict) -> None:
        proc = self._proc
        if proc is None or proc.poll() is not None:
            raise ExtensionFailed(f"{self.id} isn't running:\n{self.log[-2000:]}")
        with self._write:
            proc.stdin.write((json.dumps(obj, separators=(",", ":")) + "\n").encode())
            proc.stdin.flush()

    def _request(self, method: str, params: dict, timeout: float = 30,
                 on_answer: Callable[[Any], None] | None = None) -> Any:
        """on_answer(result) runs on the reading thread, before anything the extension sent after it."""
        rid = next(self._ids)
        slot = self._pending[rid] = [threading.Event(), None, None, on_answer]
        try:
            self._send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
            if not slot[0].wait(timeout):
                raise ExtensionFailed(f"{self.id} didn't answer {method} in {timeout:.0f} s:\n{self.log[-2000:]}")
        finally:
            self._pending.pop(rid, None)
        if slot[2] is not None:
            raise ExtensionFailed(f"{self.id}: {slot[2]}")
        return slot[1]

    def _read(self) -> None:
        for raw in self._proc.stdout:
            try:
                msg = json.loads(raw)
            except json.JSONDecodeError:
                self._stderr.append(f"[stdout, not JSON] {raw[:200]!r}\n")
                continue
            if "method" not in msg:
                slot = self._pending.get(msg.get("id"))
                if slot:
                    slot[1] = msg.get("result")
                    slot[2] = (msg.get("error") or {}).get("message") if "error" in msg else None
                    if slot[3] is not None and slot[2] is None:
                        slot[3](slot[1])
                    slot[0].set()
            elif "id" in msg:
                threading.Thread(target=self._answer, args=(msg,), daemon=True).start()
            else:
                self._notification(msg["method"], msg.get("params") or {})
        for slot in list(self._pending.values()):       # it's gone: nobody waits forever
            if not slot[0].is_set():
                slot[2] = "stopped before answering"
                slot[0].set()
        for run in list(self._runs.values()):
            if not run.done.is_set():
                run.error = ExtensionFailed(f"{self.id} stopped:\n{self.log[-2000:]}", retry=True)
                run.done.set()

    def _read_stderr(self) -> None:
        for raw in self._proc.stderr:
            self._stderr.append(raw.decode("utf-8", "replace"))

    def _answer(self, msg: dict) -> None:
        method, p = msg["method"], msg.get("params") or {}
        self.asked.append((method, p))
        allowed = (self.manifest.get("permissions") or {}).get("secrets") or []
        try:
            if method in self.methods:
                reply = {"result": self.methods[method](p)}
            elif method == "secret.list":
                prefix = str(p.get("prefix") or "")
                names = sorted(n for n in self.secrets if n.startswith(prefix) and allows_secret(allowed, n))
                reply = {"result": {"names": names}}
            elif method == "secret.get":
                name = str(p.get("name", ""))
                if not allows_secret(allowed, name):
                    raise ExtensionFailed(f"{self.id} may not use the secret {name!r}: it isn't in its permissions")
                if name not in self.secrets:
                    raise ExtensionFailed(f"no secret {name!r} in the vault")
                reply = {"result": {"value": self.secrets[name]}}
            else:
                raise ExtensionFailed(f"no method {method}")
        except Exception as e:  # noqa: BLE001 - the extension gets the reason, as from a node
            reply = {"error": {"code": -32000, "message": str(e)}}
        try:
            self._send({"jsonrpc": "2.0", "id": msg["id"], **reply})
        except ExtensionFailed:
            pass

    def _notification(self, method: str, p: dict) -> None:
        if method.startswith("pane."):
            view = self._panes.get(str(p.get("pane")))
            if view is not None:
                view._took(method, p)
            return
        if method == "event":
            name = str(p.get("name", ""))
            if name.startswith(f"{self.id}."):
                self.events[name] = p.get("data") or {}
            return
        run = self._runs.get(str(p.get("id")))
        if run is None:
            return
        if method == "progress":
            run.record.progress.append({k: p.get(k) for k in ("fraction", "stage", "detail")})
        elif method == "checkpoint":
            run.record.checkpoints.append(p.get("state"))
        elif method == "output":
            run.record.outputs.append({k: p.get(k) for k in ("path", "kind", "role", "meta")})
        elif method == "done":
            run.record.result = p.get("result")
            run.done.set()
        elif method == "failed":
            run.error = ExtensionFailed(p.get("error") or "failed", retry=bool(p.get("retry")),
                                        cancelled=bool(p.get("cancelled")))
            run.done.set()
