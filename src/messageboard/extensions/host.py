"""The node's side of an extension (docs/dev/extensions.md, "Running an extension"): start its
process, speak JSON-RPC to it over stdio, run commands, keep its latest events, and start it again
if it dies.

The Rust node (node/src/extensions/) runs extensions on machines; this, the Python node's host before it
went (MB-355), runs them in the extensions' own tests, over the same protocol: protocol 2 (TYPES-9), each
method's messages (proto/pointman/extension/v1/protocol.proto) in protobuf's standard JSON, read and written
here with core's own classes (messageboard.extensions.protocol).
"""

from __future__ import annotations

import itertools
import json
import logging
import os
import subprocess
import sys
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from google.protobuf import json_format, message
from jsonschema import Draft202012Validator

from pointman.extension.v1 import protocol_pb2 as pb
from pointman.v1 import refs_pb2

from ..typed.jsonout import as_json
from .manifest import Manifest, load
from .protocol import METHODS, PROTOCOL, read

log = logging.getLogger(__name__)

SDK = Path(__file__).with_name("sdk")
# what an extension's process inherits from the node; never the board's tokens
ENV_KEEP = ("PATH", "HOME", "USER", "LANG", "LC_ALL", "TMPDIR", "PYTHONUTF8")
LOG_MAX = 5 << 20


class ExtensionError(RuntimeError):
    def __init__(self, message: str, *, retry: bool = False, cancelled: bool = False, code: str | None = None):
        super().__init__(message)
        self.retry = retry
        self.cancelled = cancelled
        self.code = code


def role_name(role: int) -> str:
    """An OutputRequest.Role as the host has it: main, proxy, poster, thumb, contact_sheet."""
    if role in (pb.OutputRequest.ROLE_UNSPECIFIED, pb.OutputRequest.ROLE_MAIN):
        return "main"
    name = pb.OutputRequest.Role.Name(role) if role in pb.OutputRequest.Role.values() else "ROLE_MAIN"
    return name.removeprefix("ROLE_").lower()


@dataclass
class Output:
    path: Path
    kind: str
    role: str = "main"
    meta: dict = field(default_factory=dict)


@dataclass
class Result:
    outputs: list[Output]
    result: Any

    def main(self, kind: str | None = None) -> Output:
        for o in self.outputs:
            if o.role == "main" and (kind is None or o.kind == kind):
                return o
        raise ExtensionError(f"the extension made no {kind or 'main'} output")


@dataclass
class _Run:
    id: str
    progress: Callable[[float | None, str | None, dict], None] | None
    outputs: list[Output] = field(default_factory=list)
    done: threading.Event = field(default_factory=threading.Event)
    result: Any = None
    error: ExtensionError | None = None
    last_progress: float = 0.0


def version_key(version: str) -> tuple:
    """Orders versions: 0.10.0 after 0.9.2, and a pre-release (0.6.0-rc1) before its release."""
    main, _, pre = version.partition("+")[0].partition("-")
    return [int(x) if x.isdigit() else 0 for x in main.split(".")], not pre, pre


def versions(extensions_dir: Path, ext_id: str) -> list[str]:
    """The versions installed in `<dir>/<id>/<version>`, oldest first (an install's `.partial` left out)."""
    base = Path(extensions_dir).expanduser() / ext_id
    return sorted((p.name for p in base.glob("*") if not p.name.startswith(".") and (p / "extension.toml").exists()),
                  key=version_key)


def find(extensions_dir: Path, ext_id: str, skip=()) -> Path:
    """The installed extension's folder: `<dir>/<id>` holding extension.toml, or the newest
    `<dir>/<id>/<version>` that isn't in `skip` (versions that didn't start here, MB-230)."""
    base = Path(extensions_dir).expanduser() / ext_id
    if (base / "extension.toml").exists():
        return base
    ok = [v for v in versions(extensions_dir, ext_id) if v not in skip]
    if not ok:
        raise ExtensionError(f"extension {ext_id} isn't installed in {base.parent}")
    return base / ok[-1]


class ExtensionHost:
    def __init__(self, root: Path, *, node: str, machine: str, state_dir: Path, settings: dict | None = None,
                 env: dict[str, str] | None = None, on_event: Callable[[str, dict], None] | None = None,
                 secrets: Callable[[str], str] | None = None, node_version: str = "0.1.0",
                 methods: dict[str, Callable[[Any], Any]] | None = None, roots: list[Path] | None = None,
                 secret_names: Callable[[str], list[str]] | None = None):
        self.root = Path(root)
        # the folders it may read and write files in, besides its own work and state folders: the
        # machine's dailies and its agents' project folders. An extension given a path outside
        # them refuses it, so no one can have a node touch files anywhere through one
        self.roots = [str(Path(r).expanduser().resolve()) for r in (roots or [])]
        self.manifest: Manifest = load(self.root)
        self.id = self.manifest.extension.id
        if not self.manifest.works_with(node_version):
            raise ExtensionError(f"{self.id} needs node {self.manifest.extension.node}, this is {node_version}")
        self.node, self.machine = node, machine
        self.state_dir = Path(state_dir) / "extensions" / self.id
        self.state_dir.mkdir(parents=True, exist_ok=True)
        self.work_dir = self.state_dir / "work"
        self.settings = settings or {}
        self.extra_env = env or {}
        self.on_event = on_event
        self.secrets = secrets           # opens a vault secret by name (the node's vault)
        self.secret_names = secret_names  # the vault names this machine holds, under a prefix
        # more the extension may ask the node (an mcp extension's oauth.load): each gets its request message and
        # returns its response message (or that as a dict)
        self.methods = methods or {}
        self.events: dict[str, dict] = {}
        self.state = "off"           # off | starting | running | failed
        self.error: str | None = None
        self._proc: subprocess.Popen | None = None
        self._ids = itertools.count(1)
        self._pending: dict[int, list] = {}      # request id -> [Event, result, error, stopped]
        self._runs: dict[str, _Run] = {}
        self._write = threading.Lock()
        self._stop = threading.Event()
        self._started = threading.Event()
        self._checkpoints_path = self.state_dir / "checkpoints.json"
        self._supervisor: threading.Thread | None = None
        self._reader: threading.Thread | None = None

    # ------------------------------------------------------------ the process

    def _argv(self) -> list[str]:
        argv = list(self.manifest.run.command)
        if self.manifest.run.runtime.startswith("python") and argv[0] in ("python", "python3"):
            argv[0] = sys.executable
        elif self.manifest.binary:          # bin/<id>, the package's own build, never one on PATH
            argv[0] = str(self.root.resolve() / argv[0])
        return argv

    def _env(self) -> dict[str, str]:
        env = {k: os.environ[k] for k in ENV_KEEP if k in os.environ}
        env["PYTHONUNBUFFERED"] = "1"
        env["PYTHONPATH"] = os.pathsep.join([str(self.root), str(SDK)])
        env.update(self.extra_env)
        return env

    def _log_file(self):
        path = self.state_dir / "extension.log"
        if path.exists() and path.stat().st_size > LOG_MAX:
            path.replace(path.with_suffix(".log.1"))
        return open(path, "ab")

    def start(self) -> None:
        """Start the process and keep it running until stop()."""
        if self._supervisor is None:
            self._supervisor = threading.Thread(target=self._supervise, name=f"ext-{self.id}", daemon=True)
            self._supervisor.start()

    def wait_ready(self, timeout: float = 20) -> bool:
        return self._started.wait(timeout)

    def _spawn(self) -> subprocess.Popen:
        self.state = "starting"
        with self._log_file() as errlog:
            proc = subprocess.Popen(self._argv(), cwd=self.root, env=self._env(), stdin=subprocess.PIPE,
                                    stdout=subprocess.PIPE, stderr=errlog)
        self._proc = proc
        self._reader = threading.Thread(target=self._read, args=(proc,), name=f"ext-{self.id}-read", daemon=True)
        self._reader.start()
        req = pb.InitializeRequest(protocol=PROTOCOL, node=self.node, machine=refs_pb2.MachineRef(name=self.machine),
                                   work_dir=str(self.work_dir), state_dir=str(self.state_dir), roots=self.roots)
        req.settings.update(self.settings)
        info = self._request(req, timeout=20)
        if info.protocol != PROTOCOL:
            raise ExtensionError(f"{self.id} speaks protocol {info.protocol}, the node {PROTOCOL}")
        self.state, self.error = "running", None
        self._started.set()
        log.info("extension %s %s running (pid %s)", self.id, info.version, proc.pid)
        return proc

    def _supervise(self) -> None:
        delay = 1.0
        while not self._stop.is_set():
            started = time.monotonic()
            try:
                proc = self._spawn()
                proc.wait()
                self._reader.join(5)      # what it said last (a checkpoint, done) is read before anything fails
                if self._stop.is_set():
                    break
                self.error = f"exited with code {proc.returncode}"
            except Exception as e:  # noqa: BLE001 - try again after a pause
                self.error = str(e)
                if self._proc and self._proc.poll() is None:
                    self._proc.kill()
            self.state = "failed"
            self._started.clear()
            self._fail_all(ExtensionError(f"{self.id} stopped: {self.error}", retry=True))
            log.warning("extension %s stopped (%s); starting it again in %.0f s", self.id, self.error, delay)
            delay = 1.0 if time.monotonic() - started > 60 else min(delay * 2, 60.0)
            self._stop.wait(delay)
        self.state = "off"

    def stop(self, timeout: float = 5) -> None:
        self._stop.set()
        proc = self._proc
        if proc and proc.poll() is None:
            try:
                self._request(pb.ShutdownRequest(), timeout=2)
            except ExtensionError:
                pass
            try:
                proc.stdin.close()
                proc.wait(timeout)
            except (OSError, subprocess.TimeoutExpired):
                proc.kill()
        self._fail_all(ExtensionError(f"{self.id} was stopped", retry=True))

    # ------------------------------------------------------------ JSON-RPC

    def _send(self, obj: dict) -> None:
        proc = self._proc
        if proc is None or proc.poll() is not None:
            raise ExtensionError(f"{self.id} isn't running", retry=True)
        data = (json.dumps(obj, separators=(",", ":")) + "\n").encode()
        with self._write:
            try:
                proc.stdin.write(data)
                proc.stdin.flush()
            except OSError as e:
                raise ExtensionError(f"{self.id} isn't running: {e}", retry=True) from None

    def _request(self, params: message.Message, timeout: float = 30) -> message.Message:
        """A request to the extension, by its params' message; its answer's message."""
        m = next(m for m in METHODS.values() if m.params is type(params))
        return read(m.result, self._raw_request(m.name, as_json(params), timeout))

    def _raw_request(self, method: str, params: dict, timeout: float = 30) -> Any:
        rid = next(self._ids)
        slot = self._pending[rid] = [threading.Event(), None, None, False]
        try:
            self._send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
            if not slot[0].wait(timeout):
                raise ExtensionError(f"{self.id} didn't answer {method} in {timeout:.0f} s", retry=True)
        finally:
            self._pending.pop(rid, None)
        if slot[3]:
            raise ExtensionError(f"{self.id} stopped before answering {method}", retry=True)
        if slot[2] is not None:
            raise ExtensionError(f"{self.id}: {slot[2]}")
        return slot[1]

    def _read(self, proc: subprocess.Popen) -> None:
        for raw in proc.stdout:
            try:
                msg = json.loads(raw)
            except json.JSONDecodeError:
                log.warning("extension %s wrote something that isn't JSON: %r", self.id, raw[:200])
                continue
            if "method" not in msg:
                slot = self._pending.get(msg.get("id"))
                if slot:
                    slot[1] = msg.get("result")
                    slot[2] = (msg.get("error") or {}).get("message") if "error" in msg else None
                    slot[0].set()
                continue
            if "id" in msg:              # the extension asking the node something
                threading.Thread(target=self._answer, args=(msg,), daemon=True).start()
                continue
            try:
                self._notification(msg["method"], msg.get("params") or {})
            except Exception:  # noqa: BLE001 - one bad message mustn't stop the reader
                log.exception("extension %s: bad %s", self.id, msg.get("method"))
        # gone: nothing more is sent to it, and run() waits for the restart
        self._started.clear()
        if not self._stop.is_set():
            self.state = "failed"
        for slot in list(self._pending.values()):
            slot[3] = True
            slot[0].set()

    def _answer(self, msg: dict) -> None:
        method, p = msg["method"], msg.get("params") or {}
        m = METHODS.get(method)
        try:
            if m is None or m.answers != "node" or m.result is None:
                raise ExtensionError(f"no method {method}")
            req = read(m.params, p)
            if method in self.methods:
                got = self.methods[method](req)
                got = m.result() if got is None else read(m.result, got) if isinstance(got, dict) else got
                reply = {"result": as_json(got)}
            elif method == "secret.list":
                # only the names its permissions cover, so it learns nothing of the rest of the vault
                if self.secret_names is None:
                    raise ExtensionError("this node can't list secrets for extensions")
                names = [n for n in self.secret_names(req.prefix) if n.startswith(req.prefix)
                         and self.manifest.permissions.allows_secret(n)]
                reply = {"result": as_json(pb.SecretListResponse(names=sorted(set(names))))}
            elif method != "secret.get":
                raise ExtensionError(f"no method {method}")
            else:
                name = req.secret.name           # a vault item by its name: its id isn't known on a node
                if not name:
                    raise ExtensionError(f"{self.id} asked for a secret by its id alone: name it")
                if not self.manifest.permissions.allows_secret(name):
                    raise ExtensionError(f"{self.id} may not use the secret {name!r}: it isn't in its permissions")
                if self.secrets is None:
                    raise ExtensionError("this node can't open secrets for extensions")
                reply = {"result": as_json(pb.SecretGetResponse(value=self.secrets(name)))}
                log.info("extension %s used the secret %s", self.id, name)
        except Exception as e:  # noqa: BLE001 - the extension gets the reason, never a value
            reply = {"error": {"code": -32000, "message": str(e)}}
        try:
            self._send({"jsonrpc": "2.0", "id": msg["id"], **reply})
        except ExtensionError:
            pass

    def _notification(self, method: str, p: dict) -> None:
        m = METHODS.get(method)
        if m is None or m.answers != "node" or m.result is not None:
            return                      # open: a notification this host doesn't know is skipped
        n = read(m.params, p)
        if method == "event":
            if not n.name.startswith(f"{self.id}."):
                return
            self.events[n.name] = as_json(n.data)
            if self.on_event:
                self.on_event(n.name, self.events[n.name])
            return
        if method == "checkpoint":      # kept even if no one's waiting: the command resumes from it
            self._save_checkpoint(n.command.id, as_json(n).get("state"))
            return
        if method not in ("progress", "output", "done", "failed"):
            return
        run = self._runs.get(n.command.id)
        if run is None:
            return
        if method == "progress":
            now = time.monotonic()
            if run.progress and now - run.last_progress >= 1.0:
                run.last_progress = now
                run.progress(n.fraction if n.HasField("fraction") else None, n.stage if n.HasField("stage") else None,
                             as_json(n.detail))
        elif method == "output":
            run.outputs.append(Output(Path(n.path), n.kind, role_name(n.role), as_json(n.meta)))
        elif method == "done":
            run.result = as_json(n).get("result")
            run.done.set()
        elif method == "failed":
            run.error = ExtensionError(n.error or "failed", retry=n.retry, cancelled=n.cancelled,
                                       code=n.code if n.HasField("code") else None)
            run.done.set()

    def _fail_all(self, error: ExtensionError) -> None:
        for run in list(self._runs.values()):
            if not run.done.is_set():
                run.error = error
                run.done.set()

    # ------------------------------------------------------------ checkpoints

    def _checkpoints(self) -> dict:
        try:
            return json.loads(self._checkpoints_path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return {}

    def _save_checkpoint(self, cid: str, state: Any) -> None:
        with self._write:
            cps = self._checkpoints()
            if state is None:
                cps.pop(cid, None)
            else:
                cps[cid] = state
            tmp = self._checkpoints_path.with_suffix(".tmp")
            tmp.write_text(json.dumps(cps), encoding="utf-8")
            tmp.replace(self._checkpoints_path)

    # ------------------------------------------------------------ commands

    def run(self, kind: str, params: dict | None = None, *, work: Path | None = None, cid: str | None = None,
            progress: Callable[[float | None, str | None, dict], None] | None = None,
            cancelled: Callable[[], bool] | None = None, timeout: float | None = None,
            start_timeout: float = 30) -> Result:
        """Run one command and wait for it. Raises ExtensionError (with `retry` when it's worth
        asking again later, `cancelled` when it was)."""
        command = self.manifest.command(kind)
        if command is None:
            raise ExtensionError(f"{kind} isn't a command of {self.id}")
        problem = next(Draft202012Validator(command.params).iter_errors(params or {}), None)
        if problem is not None:
            raise ExtensionError(f"{kind}: {problem.message}")
        if not self.wait_ready(start_timeout):
            raise ExtensionError(f"{self.id} isn't running: {self.error or 'starting'}", retry=True)
        cid = cid or f"local-{time.time_ns()}"
        work = Path(work) if work else self.work_dir / cid
        run = self._runs[cid] = _Run(cid, progress)
        checkpoint = self._checkpoints().get(cid)
        deadline = time.monotonic() + timeout if timeout else None
        def start() -> pb.CommandStartRequest:
            req = pb.CommandStartRequest(command=refs_pb2.CommandRef(id=cid), kind=kind, work=str(work))
            req.params.update(params or {})
            if checkpoint is not None:
                json_format.ParseDict(checkpoint, req.checkpoint)
            return req
        try:
            try:
                self._request(start())
            except ExtensionError as e:
                # it died before saying it had the command: once it's back, ask again (the id makes a
                # repeat harmless), from wherever it got to. The old attempt died with the old
                # process, so it gets a new one, unless it finished before dying
                finished = run.done.is_set() and run.error is None
                if not e.retry or finished or not self._restarted(start_timeout):
                    if finished:
                        return self._result(cid, run)
                    raise
                run = self._runs[cid] = _Run(cid, progress)
                checkpoint = self._checkpoints().get(cid)
                self._request(start())
            asked_cancel = False
            while not run.done.wait(1.0):
                if not asked_cancel and cancelled and cancelled():
                    asked_cancel = True
                    self._request(pb.CommandCancelRequest(command=refs_pb2.CommandRef(id=cid)), timeout=10)
                if deadline and time.monotonic() > deadline:
                    self._request(pb.CommandCancelRequest(command=refs_pb2.CommandRef(id=cid)), timeout=10)
                    raise ExtensionError(f"{kind} took longer than {timeout:.0f} s", retry=True)
        finally:
            self._runs.pop(cid, None)
        return self._result(cid, run)

    def _result(self, cid: str, run: _Run) -> Result:
        if run.error is not None:
            if not run.error.retry:
                self._save_checkpoint(cid, None)
            raise run.error
        self._save_checkpoint(cid, None)
        return Result(run.outputs, run.result)

    def _restarted(self, timeout: float) -> bool:
        end = time.monotonic() + timeout
        while time.monotonic() < end and not self._stop.is_set():
            proc = self._proc
            if self._started.is_set() and proc is not None and proc.poll() is None:
                return True
            time.sleep(0.05)
        return False

    def call(self, method: str, params: Any, *, timeout: float = 30, start_timeout: float = 30) -> Any:
        """One of the node's requests beyond commands (an mcp extension's `mcp.call_tool`): its params as a
        message or that as a dict, answered with its response message. One of the extension's own methods
        (not the protocol's) is free-form, a dict each way."""
        if not self.wait_ready(start_timeout):
            raise ExtensionError(f"{self.id} isn't running: {self.error or 'starting'}", retry=True)
        m = METHODS.get(method)
        if m is None:
            return self._raw_request(method, params, timeout=timeout)
        if m.answers != "extension" or m.result is None:
            raise ExtensionError(f"{method} isn't a request the node makes of an extension")
        return self._request(params if isinstance(params, message.Message) else read(m.params, params),
                             timeout=timeout)

    def change_settings(self, settings: dict) -> None:
        """New settings: as the node does when config.toml changes, the extension starts again with them (there's
        no settings.changed)."""
        self.settings = settings
        proc = self._proc
        if self.state == "running" and proc is not None and proc.poll() is None:
            try:
                self._request(pb.ShutdownRequest(), timeout=2)
            except ExtensionError:
                pass
            try:
                proc.stdin.close()
                proc.wait(5)
            except (OSError, subprocess.TimeoutExpired):
                proc.kill()

    def status(self) -> dict:
        """What the node reports for it: in `hello` and under the machine in the apps."""
        return {"id": self.id, "version": self.manifest.extension.version, "state": self.state,
                "error": self.error, "events": self.events}
