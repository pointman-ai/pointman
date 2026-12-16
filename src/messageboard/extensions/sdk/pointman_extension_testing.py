"""A stand-in node, for an extension's own tests outside core (MB-38). Standard library only, like
pointman_extension, so an extension's repo tests against it without the board's packages:

    from pointman_extension_testing import StandInNode

    def test_render(tmp_path):
        with StandInNode(".", secrets={"demo.key": "k"}, state_dir=tmp_path) as node:
            done = node.run("demo.render", {"frames": 10})
            assert done.result == {"frames": 10}
            assert done.outputs[0].kind == "video"

It starts the extension the way a node does (its extension.toml's [run] command, from its folder,
with pointman_extension on its path), says hello with the settings, sends commands and waits for them,
and answers what the extension asks: secrets only within its permissions, as the node does, from
the fakes it's given. It speaks protocol 2 (TYPES-9), each method's messages in protobuf's standard JSON,
and gives a test those messages as pointman_extension_types has them: a command's progress and outputs
are ProgressRequests and OutputRequests, a fake for one of the node's methods gets its request message
and returns its response message. What it doesn't do: the node's restarts, checkpoint files, params
checked against the manifest's schemas, or anything reaching the board.

Panes (docs/dev/panes.md) open as the node opens them, and keep their content as an app would, with
each set and edit applied (the node's rules: pointman_extension.apply_edits):

    view = node.open_pane("counter", target={"n": 1})
    view.input("tap", block="plus")              # raises InputRefused with the extension's reason
    assert view.block("count").chart.data.rows == [[1]]
    assert not view.problems                     # sets and edits that wouldn't apply, and why

It checks blocks only for names used once in the pane; the node checks them fully.
"""

from __future__ import annotations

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

import pointman_extension_types as types
from pointman_extension import _walk_all, apply_edits
from pointman_extension_types import METHOD_OF, METHODS, Block, Message, PaneContent

PROTOCOL = types.Protocol.PROTOCOL_TYPED
SDK = Path(__file__).resolve().parent         # where pointman_extension is, put on the extension's path
ENV_KEEP = ("PATH", "HOME", "USER", "LANG", "LC_ALL", "TMPDIR", "PYTHONUTF8")
FRAME_MAX = 1 << 20                            # a pane's frame, as the stream's limit: 1 MiB
MESSAGE_MAX = 900 << 10                        # a page pane's message's data, as JSON (EXT-220)


class ExtensionFailed(Exception):
    """A command failed: `retry` when the extension said it's worth trying again later, `code` its short word."""

    def __init__(self, message: str, *, retry: bool = False, cancelled: bool = False, code: str | None = None):
        super().__init__(message)
        self.retry = retry
        self.cancelled = cancelled
        self.code = code


@dataclass
class Done:
    """A finished command: what it returned, and what it reported on the way."""
    result: Any = None
    progress: list[types.ProgressRequest] = field(default_factory=list)      # each one sent
    outputs: list[types.OutputRequest] = field(default_factory=list)
    checkpoints: list[Any] = field(default_factory=list)


@dataclass
class _Run:
    done: threading.Event = field(default_factory=threading.Event)
    record: Done = field(default_factory=Done)
    error: ExtensionFailed | None = None


class InputRefused(Exception):
    """The extension turned a pane's input down; the message is its reason, as the app shows it."""


def block_problems(blocks: list[Block]) -> list[str]:
    """The little a stand-in checks: each block a Block, and a name used once in the pane."""
    problems, seen = [], set()
    for b in _walk_all(blocks):
        if not b.name:
            continue
        if b.name in seen:
            problems.append(f"the name {b.name!r} is used twice")
        seen.add(b.name)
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
    """A pane as an app sees it: the content, with every set and edit applied, and its inputs."""

    def __init__(self, node: StandInNode, pid: str, open_id: str):
        self._node = node
        self.id = pid
        self.open = open_id
        self.opened: types.PaneOpenResponse | None = None   # its open's answer: its page, video or call, too
        self.format: int = 0                                 # a types.PaneFormat
        self.title: str | None = None
        self.content: PaneContent | None = None              # a blocks or board pane's, as the app has it
        self.closed: str | None = None                       # why it closed, once it has
        self.frames: list[tuple[str, Message]] = []          # what the extension sent after opening
        self.problems: list[str] = []                        # what the node would have refused, and why
        self._seq = itertools.count(1)
        self._changed = threading.Condition()

    @property
    def blocks(self) -> list[Block] | None:
        return self.content.blocks if self.content is not None and self.content.board is None else None

    @property
    def board(self) -> dict | None:
        return self.content.board if self.content is not None else None

    @property
    def page(self) -> types.PaneOpenResponse.Page | None:
        return self.opened.page if self.opened else None

    def block(self, name: str) -> Block | None:
        """The block with this name, anywhere in the pane (inside stacks and tabs too)."""
        return next((b for b in _walk_all(self.blocks or []) if b.name == name), None)

    def item(self, iid: str) -> dict | None:
        """A board's item, by its id."""
        items = (self.board or {}).get("items")
        return next((it for it in items or [] if isinstance(it, dict) and it.get("id") == iid), None)

    def input(self, kind: str, *, timeout: float = 30, **fields) -> None:
        """Send an input, as the app does (`input("tap", block="plus")`, `input("move", item=…, to=…)`),
        and wait for the extension's answer: what it changed is applied by then. InputRefused if it said
        no."""
        req = types.PaneInputRequest(pane=types.PaneRef(id=self.id), seq=next(self._seq),
                                     event=types.PaneInput(kind=kind, fields=fields))
        try:
            self._node._request(req, timeout)
        except ExtensionFailed as e:
            raise InputRefused(str(e).removeprefix(f"{self._node.id}: ")) from None

    def look_at(self, context: types.PaneContext) -> None:
        """What the person is looking at changed: pane.context."""
        self._node.notify(types.PaneContextRequest(pane=types.PaneRef(id=self.id), context=context))

    def close(self, reason: str = "closed") -> None:
        """Close it from the node's side, as core does when the app goes."""
        self._node.notify(types.PaneCloseRequest(pane=types.PaneRef(id=self.id), reason=reason))
        self._took("closed", types.PaneClosedRequest(reason=reason), record=False)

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

    def _took(self, method: str, msg: Message, record: bool = True) -> None:
        with self._changed:
            if record:
                self.frames.append((method, msg))
            if self.opened is None and method != "opened":
                self.problems.append(f"{method} before the pane was open")
            elif self.closed is not None and method != "opened":
                pass                                  # in flight as it closed: the node drops it
            elif method == "opened":
                self.opened = msg
                self.format, self.title = msg.format, msg.title
                if msg.content is not None and self._check(msg.content):
                    self.content = msg.content
            elif method == "pane.set":
                content = msg.content or PaneContent()
                if self._check(content):
                    self.content = content
            elif method == "pane.edit":
                try:
                    self.content = apply_edits(self.content or PaneContent(), msg.edits)
                except ValueError as e:
                    self.problems.append(f"edit: {e}")
                else:
                    self._check(self.content)
            elif method == "pane.title":
                self.title = msg.title
            elif method == "pane.message":                   # as the node refuses them
                size = len(json.dumps(msg.data, separators=(",", ":")).encode())
                if self.format != types.PaneFormat.PANE_FORMAT_PAGE:
                    self.problems.append("pane.message for a pane that isn't a page")
                elif size > MESSAGE_MAX:
                    self.problems.append(f"a message of {size} bytes is over the {MESSAGE_MAX >> 10} KiB a message")
            elif method in ("pane.closed", "closed"):
                self.closed = msg.reason or "closed"
            self._changed.notify_all()

    def _check(self, content: PaneContent) -> bool:
        size = len(json.dumps(content.to_json(), separators=(",", ":")).encode())
        problems = [f"a set of {size} bytes is over the 1 MiB a frame"] if size > FRAME_MAX else []
        if self.format == types.PaneFormat.PANE_FORMAT_BOARD:
            problems += board_problems(content.board)
        else:
            problems += block_problems(content.blocks)
        self.problems.extend(problems)
        return not problems


def allows_secret(patterns: list[str], name: str) -> bool:
    """The node's rule: named outright, or under a prefix ending `.*` (`rota.*` covers rota.work)."""
    return any(p == name or (p.endswith(".*") and name.startswith(p[:-1]) and len(name) > len(p) - 1)
               for p in patterns)


def shares_client(manifest: dict, provider: str) -> bool:
    """Whether a sign-in form of the manifest names `provider` as its `shared_client` (MB-841): only then does the
    node take `oauth.shared_client` and `oauth.token` for it."""
    return bool(provider) and any(c.get("sign_in") and c.get("shared_client") == provider
                                  for c in manifest.get("credentials") or [])


class StandInNode:
    def __init__(self, root: str | Path = ".", *, settings: dict | None = None,
                 secrets: dict[str, str] | None = None, methods: dict[str, Callable[[Any], Any]] | None = None,
                 state_dir: str | Path | None = None, roots: list[str | Path] | None = None,
                 env: dict[str, str] | None = None, node: str = "stand-in", machine: str = "test-machine",
                 config_dir: str | Path | None = None):
        """root: the extension's folder (its extension.toml). secrets: the vault as the extension may see
        it, by name; secret.get and secret.list only reach the names its permissions cover. methods:
        anything more it may ask the node, by method: a fake gets its request message (an `oauth.load`'s
        OauthLoadRequest) and returns its response message; one that raises ExtensionFailed with a `code`
        (`invalid_grant`) is core's refusal, its code kept as the node keeps it. config_dir: its settings
        folder (a node's `~/.config/pointman/extensions/<id>`); one in the state folder's parent when not
        given."""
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
        self.asked: list[tuple[str, Any]] = []        # what the extension asked the node, in order: its messages
        self.info: types.InitializeResponse | None = None   # its answer to initialize
        self._proc: subprocess.Popen | None = None
        self._ids = itertools.count(1)
        self._pending: dict[int, list] = {}           # request id -> [Event, result, error, on_answer]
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

    def start(self, timeout: float = 20) -> types.InitializeResponse:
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
        threading.Thread(target=self._read, args=(self._proc,), daemon=True).start()
        threading.Thread(target=self._read_stderr, args=(self._proc,), daemon=True).start()
        self.info = self._request(types.InitializeRequest(
            protocol=PROTOCOL, node=self.node, machine=types.MachineRef(name=self.machine), settings=self.settings,
            work_dir=str(self.work_dir), state_dir=str(self.state_dir), config_dir=str(self.config_dir),
            roots=self.roots), timeout)
        if self.info.protocol != PROTOCOL:
            raise ExtensionFailed(f"{self.id} speaks protocol {int(self.info.protocol)}, nodes {int(PROTOCOL)}")
        return self.info

    def stop(self, timeout: float = 5, *, keep: bool = False) -> None:
        proc = self._proc
        if proc is not None and proc.poll() is None:
            try:
                self._request(types.ShutdownRequest(), timeout)
            except ExtensionFailed:
                pass
            try:
                proc.stdin.close()
                proc.wait(timeout)
            except (OSError, subprocess.TimeoutExpired):
                proc.kill()
                proc.wait()
        if self._tmp is not None and not keep:
            self._tmp.cleanup()

    def restart(self, settings: dict | None = None, timeout: float = 20) -> types.InitializeResponse:
        """Stop it and start it again (with new settings, if given), as a node does when its config.toml
        changes: there's no settings.changed."""
        self.stop(keep=True)
        if settings is not None:
            self.settings = settings
        return self.start(timeout)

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
        self._request(types.CommandStartRequest(command=types.CommandRef(id=cid), kind=kind, params=params or {},
                                                work=str(self.work_dir / cid), checkpoint=checkpoint))
        if not run.done.wait(timeout):
            raise ExtensionFailed(f"{kind} didn't finish in {timeout:.0f} s", retry=True)
        self._runs.pop(cid, None)
        if run.error:
            raise run.error
        return run.record

    def cancel(self, cid: str) -> types.CommandCancelResponse:
        return self._request(types.CommandCancelRequest(command=types.CommandRef(id=cid)))

    def call(self, method: str | Message, params: Any = None, *, timeout: float = 30) -> Any:
        """Ask it one of the node's requests (a request message: types.HealthCheckRequest(), answered with
        its response message), or one of its own methods by name, free-form: call("demo.refresh", {})."""
        if isinstance(method, Message):
            return self._request(method, timeout)
        m = METHODS.get(method)
        if m is not None:
            return self._request(params if isinstance(params, Message) else m.params.from_json(params or {}), timeout)
        return self._raw_request(method, params or {}, timeout)

    def notify(self, method: str | Message, params: Any = None) -> None:
        """Send it a notification (a message: a call's PaneMicRequest, a live session's AgentsTextRequest),
        or one of its own by name, free-form."""
        if isinstance(method, Message):
            method, params = METHOD_OF[type(method)], method
        self._send({"jsonrpc": "2.0", "method": method,
                    "params": params.to_json() if isinstance(params, Message) else params or {}})

    def open_pane(self, open_id: str, target: dict | None = None, *, context: types.PaneContext | None = None,
                  viewer: types.PaneViewer | None = None, timeout: float = 30) -> PaneView:
        """Open one of its [[panes]], as the node does for an app. ExtensionFailed if it won't."""
        view = PaneView(self, f"pane_{next(self._ids)}", open_id)
        self._panes[view.id] = view
        try:
            self._request(types.PaneOpenRequest(
                pane=types.PaneRef(id=view.id), open=open_id, target=target or {},
                context=context or types.PaneContext(),
                viewer=viewer or types.PaneViewer(person=types.MemberRef(name="james"))), timeout,
                on_answer=lambda answer: view._took("opened", answer, record=False))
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

    def _request(self, message: Message, timeout: float = 30,
                 on_answer: Callable[[Any], None] | None = None) -> Any:
        """A request message to the extension, answered with its response message. on_answer(it) runs on the
        reading thread, before anything the extension sent after it."""
        m = METHODS[METHOD_OF[type(message)]]
        if m.answers != "extension" or m.result is None:
            raise TypeError(f"{m.name} isn't a request the node makes")
        typed = None if on_answer is None else (lambda raw: on_answer(m.result.from_json(raw)))
        return m.result.from_json(self._raw_request(m.name, message.to_json(), timeout, typed))

    def _raw_request(self, method: str, params: dict, timeout: float = 30,
                     on_answer: Callable[[Any], None] | None = None) -> Any:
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

    def _read(self, proc: subprocess.Popen) -> None:
        for raw in proc.stdout:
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
                        try:
                            slot[3](slot[1])
                        except ValueError as e:
                            slot[2] = f"its answer isn't its message: {e}"
                    slot[0].set()
            elif "id" in msg:
                threading.Thread(target=self._answer, args=(msg,), daemon=True).start()
            else:
                self._notification(msg["method"], msg.get("params") or {})
        if proc is not self._proc:
            return
        for slot in list(self._pending.values()):       # it's gone: nobody waits forever
            if not slot[0].is_set():
                slot[2] = "stopped before answering"
                slot[0].set()
        for run in list(self._runs.values()):
            if not run.done.is_set():
                run.error = ExtensionFailed(f"{self.id} stopped:\n{self.log[-2000:]}", retry=True)
                run.done.set()

    def _read_stderr(self, proc: subprocess.Popen) -> None:
        for raw in proc.stderr:
            self._stderr.append(raw.decode("utf-8", "replace"))

    def _answer(self, msg: dict) -> None:
        method, p = msg["method"], msg.get("params") or {}
        m = METHODS.get(method)
        allowed = (self.manifest.get("permissions") or {}).get("secrets") or []
        try:
            if m is not None and m.answers != "node":
                raise ExtensionFailed(f"{method} is the node's to ask, not the extension's")
            req = m.params.from_json(p) if m is not None else p
            self.asked.append((method, req))
            if method in ("oauth.shared_client", "oauth.token") and not shares_client(self.manifest, req.provider):
                # as the node does, before anything is asked (MB-841)
                raise ExtensionFailed(f'{self.id} may not use a shared "{req.provider}" client: none of its sign-in '
                                      "forms names it")
            if method in self.methods:
                got = self.methods[method](req)
                if m is not None:
                    got = m.result() if got is None else got
                    if not isinstance(got, m.result):
                        raise TypeError(f"the fake for {method} must return a {m.result.__name__}")
                    got = got.to_json()
                reply = {"result": got}
            elif method == "secret.list":
                names = sorted(n for n in self.secrets if n.startswith(req.prefix) and allows_secret(allowed, n))
                reply = {"result": types.SecretListResponse(names=names).to_json()}
            elif method == "secret.get":
                name = req.secret.name if req.secret else ""
                if not name:
                    raise ExtensionFailed("which secret? the node checks a secret.get by its name")
                if not allows_secret(allowed, name):
                    raise ExtensionFailed(f"{self.id} may not use the secret {name!r}: it isn't in its permissions")
                if name not in self.secrets:
                    raise ExtensionFailed(f"no secret {name!r} in the vault")
                reply = {"result": types.SecretGetResponse(value=self.secrets[name]).to_json()}
            else:
                raise ExtensionFailed(f"no method {method}")
        except Exception as e:  # noqa: BLE001 - the extension gets the reason, as from a node
            reply = {"error": {"code": -32000, "message": str(e)}}
            code = getattr(e, "code", None)
            if isinstance(code, str) and code:     # a fake's ExtensionFailed(code=…): core's, as the node keeps it
                reply["error"]["data"] = {"code": code}
        try:
            self._send({"jsonrpc": "2.0", "id": msg["id"], **reply})
        except ExtensionFailed:
            pass

    def _notification(self, method: str, p: dict) -> None:
        m = METHODS.get(method)
        if m is None or m.answers != "node" or m.result is not None:
            return                                      # open: one it doesn't know is skipped
        try:
            msg = m.params.from_json(p)
        except ValueError as e:
            self._stderr.append(f"[{method}, not its message] {e}\n")
            return
        if method.startswith("pane."):
            view = self._panes.get(msg.pane.id if msg.pane else "")
            if view is not None:
                view._took(method, msg)
            return
        if method == "event":
            if msg.name.startswith(f"{self.id}."):
                self.events[msg.name] = msg.data or {}
            return
        run = self._runs.get(msg.command.id if getattr(msg, "command", None) else "")
        if run is None:
            return
        if method == "progress":
            run.record.progress.append(msg)
        elif method == "checkpoint":
            run.record.checkpoints.append(msg.state)
        elif method == "output":
            run.record.outputs.append(msg)
        elif method == "done":
            run.record.result = msg.result
            run.done.set()
        elif method == "failed":
            run.error = ExtensionFailed(msg.error or "failed", retry=msg.retry, cancelled=msg.cancelled, code=msg.code)
            run.done.set()
