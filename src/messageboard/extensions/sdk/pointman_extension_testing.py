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
"""

from __future__ import annotations

import itertools
import json
import os
import subprocess
import sys
import tempfile
import threading
import tomllib
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

PROTOCOL = 1
SDK = Path(__file__).resolve().parent         # where pointman_extension is, put on the extension's path
ENV_KEEP = ("PATH", "HOME", "USER", "LANG", "LC_ALL", "TMPDIR", "PYTHONUTF8")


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


def allows_secret(patterns: list[str], name: str) -> bool:
    """The node's rule: named outright, or under a prefix ending `.*` (`rota.*` covers rota.work)."""
    return any(p == name or (p.endswith(".*") and name.startswith(p[:-1]) and len(name) > len(p) - 1)
               for p in patterns)


class StandInNode:
    def __init__(self, root: str | Path = ".", *, settings: dict | None = None,
                 secrets: dict[str, str] | None = None, methods: dict[str, Callable[[dict], Any]] | None = None,
                 state_dir: str | Path | None = None, roots: list[str | Path] | None = None,
                 env: dict[str, str] | None = None, node: str = "stand-in", machine: str = "test-machine"):
        """root: the extension's folder (its extension.toml). secrets: the vault as the extension may see
        it, by name; secret.get and secret.list only reach the names its permissions cover. methods:
        anything more it may ask the node (an mcp extension's `oauth.load`), answered by these."""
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
        self._proc = subprocess.Popen(argv, cwd=self.root, env=env, stdin=subprocess.PIPE,
                                      stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        threading.Thread(target=self._read, daemon=True).start()
        threading.Thread(target=self._read_stderr, daemon=True).start()
        self.info = self._request("initialize", {
            "protocol": PROTOCOL, "node": self.node, "machine": self.machine, "settings": self.settings,
            "work_dir": str(self.work_dir), "state_dir": str(self.state_dir), "roots": self.roots}, timeout)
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

    def change_settings(self, settings: dict) -> None:
        self.settings = settings
        self._request("settings.changed", {"settings": settings})

    # ------------------------------------------------------------ talking

    def _send(self, obj: dict) -> None:
        proc = self._proc
        if proc is None or proc.poll() is not None:
            raise ExtensionFailed(f"{self.id} isn't running:\n{self.log[-2000:]}")
        with self._write:
            proc.stdin.write((json.dumps(obj, separators=(",", ":")) + "\n").encode())
            proc.stdin.flush()

    def _request(self, method: str, params: dict, timeout: float = 30) -> Any:
        rid = next(self._ids)
        slot = self._pending[rid] = [threading.Event(), None, None]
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
