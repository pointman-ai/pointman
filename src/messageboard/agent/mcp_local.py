"""`mb mcp`: the board's tools for one Claude Code session, served on its own machine (PRD step 1,
a prototype alongside the remote /mcp).

Claude Code starts it as a stdio MCP server. It knows its session without asking anyone: the
nearest Claude Code process above it has an entry in the session registry holding the session's
id, read on every call so /clear doesn't strand it. Each tool call
goes to core's /mcp with that id (X-MB-Session) and the machine's own credential (X-MB-Node, the
node's token from agent.toml), and core takes the id when that machine reported the session under
the caller's token: no transcript lookups, and the first call is as fast as the rest.

The tools, their instructions and their answers are core's: this server only relays them.

    claude mcp add --scope user message-board -- ~/.local/bin/mb mcp
"""

from __future__ import annotations

import itertools
import json
import logging
import os
import sys
import threading
import time
from pathlib import Path

from .. import __version__
from ..env import env
from .channel import board_server, claude_pid, session
from .sessions import REGISTRY

log = logging.getLogger("messageboard.mcp_local")

# the stdio revisions Claude Code negotiates (it speaks 2026-07-28 over HTTP only)
VERSIONS = ("2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05")
CORE_VERSION = "2025-11-25"


def node_token(path: Path | None = None) -> str | None:
    """This machine's own credential: the node's token in agent.toml (never an agent's folder)."""
    from .config import CONFIG_PATH

    try:
        import tomllib

        return tomllib.loads((path or CONFIG_PATH).read_text(encoding="utf-8")).get("token") or None
    except (OSError, ValueError):
        return None


# methods safe to send again when an answer doesn't come (a tool call might have been done already)
IDEMPOTENT = {"initialize", "tools/list"}
TRIES = 3


class LocalMCP:
    """One session's board tools. Every request runs on its own thread, so a long wait_for_inbox
    never holds up the session's other calls. A request that never reached core (no connection)
    is tried again; one that may have been done is reported instead, so a post isn't made twice.
    The tool list and instructions are kept on disk, so a session that starts while core can't be
    reached still has its tools, and the calls themselves wait for core."""

    def __init__(self, board: tuple[str, str], node: str | None, pid: int | None, registry: Path = REGISTRY,
                 out=None, http=None, session: str | None = None, machine: str | None = None,
                 cache: Path | None = None):
        import httpx

        self.url, self.token = board
        self.node, self.pid, self.registry = node, pid, registry
        self.fixed, self.machine, self.cache = session, machine, cache
        self.out = out or sys.stdout
        self.lock = threading.Lock()
        # a tool call may wait on core for up to 5 minutes (share_file's wait_seconds), so reads wait
        # longer than that; connecting, and the tool list, give up much sooner (core.timeout)
        self.http = http or httpx.Client(base_url=self.url, timeout=httpx.Timeout(330, connect=10))
        self.ids = itertools.count(1)
        self.refreshing: threading.Thread | None = None

    def session_id(self) -> str | None:
        if self.fixed:                    # a woken run: the Mac says which, for its whole life
            return self.fixed
        s = session(self.pid, self.registry) if self.pid else None
        return s["session_id"] if s else os.environ.get("CLAUDE_CODE_SESSION_ID")

    def core(self, method: str, params: dict | None = None, *, timeout: float | None = None,
             tries: int = TRIES) -> dict:
        """One JSON-RPC request to core's /mcp, as this session: its result, or {"error": ...}."""
        import httpx

        headers = {"Authorization": f"Bearer {self.token}", "Accept": "application/json, text/event-stream",
                   "Content-Type": "application/json", "MCP-Protocol-Version": CORE_VERSION}
        if sid := self.session_id():
            headers["X-MB-Session"] = sid
        if self.machine:
            headers["X-MB-Machine"] = self.machine
        if self.node:
            headers["X-MB-Node"] = self.node
        if tp := os.environ.get("TRACEPARENT"):
            headers["traceparent"] = tp              # a woken run's trace (agent/otel.py, MB-71)
        body = {"jsonrpc": "2.0", "id": next(self.ids), "method": method, "params": params or {}}
        last: Exception | None = None
        for attempt in range(tries):
            if attempt:
                time.sleep(attempt)
            try:
                r = self.http.post("/mcp", headers=headers, json=body, **({"timeout": timeout} if timeout else {}))
            except (httpx.ConnectError, httpx.ConnectTimeout) as e:     # never reached core: safe to repeat
                last = e
                continue
            except httpx.HTTPError as e:
                if method in IDEMPOTENT:
                    last = e
                    continue
                return {"error": {"code": -32000, "message": f"The board didn't answer ({type(e).__name__}). It may "
                                  "or may not have done it: check (read_thread) before trying again."}}
            try:
                d = r.json()
            except ValueError:
                return {"error": {"code": -32000, "message": f"the board answered {r.status_code}: {r.text[:200]}"}}
            return {"error": d["error"]} if "error" in d else {"result": d.get("result", {})}
        log.warning("%s: can't reach %s after %d tries: %s", method, self.url, tries, last)
        return {"error": {"code": -32000, "message": f"Can't reach the board at {self.url} ({last}). Try again "
                          "in a minute."}}

    def kept(self, name: str, value=None):
        """The last good copy of something core sent (the tool list, the instructions), on disk."""
        if self.cache is None:
            return value
        path = self.cache / f"mcp-{name}.json"
        if value is not None:
            try:
                self.cache.mkdir(parents=True, exist_ok=True)
                path.write_text(json.dumps(value), encoding="utf-8")
            except OSError:
                pass
            return value
        try:
            return json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None

    def fetch_instructions(self) -> str | None:
        core = self.core("initialize", {"protocolVersion": CORE_VERSION, "capabilities": {},
                                        "clientInfo": {"name": "mb-mcp", "version": __version__}}, timeout=5, tries=1)
        text = (core.get("result") or {}).get("instructions")
        return self.kept("instructions", text) if text else None

    def refresh_tools(self, kept: list) -> None:
        got = self.core("tools/list", {}, timeout=15).get("result") or {}
        if (tools := got.get("tools")) is not None and tools != kept:
            self.kept("tools", tools)
            self.send({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"})

    def send(self, msg: dict) -> None:
        with self.lock:
            self.out.write(json.dumps(msg) + "\n")
            self.out.flush()

    def answer(self, msg: dict) -> dict | None:
        method, mid = msg.get("method"), msg.get("id")
        if mid is None:
            return None                                   # notifications: nothing to say
        if method == "initialize":
            # at once from the last copy (core's are refreshed in the background for next time), so
            # the session has its board as it starts; the first time, ask core, briefly
            text = self.kept("instructions")
            if text:
                threading.Thread(target=self.fetch_instructions, daemon=True).start()
            else:
                text = self.fetch_instructions()
            asked = (msg.get("params") or {}).get("protocolVersion")
            return {"jsonrpc": "2.0", "id": mid, "result": {
                "protocolVersion": asked if asked in VERSIONS else VERSIONS[0],
                "capabilities": {"tools": {"listChanged": True}},
                "serverInfo": {"name": "message-board", "version": __version__},
                **({"instructions": text} if text else {})}}
        if method == "ping":
            return {"jsonrpc": "2.0", "id": mid, "result": {}}
        if method == "tools/list":
            # at once from the last copy too, and core's fetched behind it: Claude Code starts a woken run's
            # turn only once it has every server's tools, and asking core from Bali is a new connection to
            # Germany (0.8 s, MB-203). Core's list is the same for everyone and changes only with a
            # deploy; when it has, the session is told to ask again (listChanged)
            kept = None if (msg.get("params") or {}).get("cursor") else self.kept("tools")
            if kept is not None:
                self.refreshing = threading.Thread(target=self.refresh_tools, args=(kept,), daemon=True)
                self.refreshing.start()
                return {"jsonrpc": "2.0", "id": mid, "result": {"tools": kept}}
            got = self.core("tools/list", dict(msg.get("params") or {}), timeout=15)
            if "result" in got:
                self.kept("tools", got["result"].get("tools"))
            elif (tools := self.kept("tools")) is not None:
                got = {"result": {"tools": tools}}          # core unreachable: the last list, calls wait for it
            return {"jsonrpc": "2.0", "id": mid, **got}
        if method == "tools/call":
            return {"jsonrpc": "2.0", "id": mid, **self.core("tools/call", dict(msg.get("params") or {}))}
        return {"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"no method {method}"}}

    def reply(self, msg: dict) -> None:
        try:
            out = self.answer(msg)
        except Exception as e:  # noqa: BLE001
            log.exception("answering %s", msg.get("method"))
            out = {"jsonrpc": "2.0", "id": msg.get("id"), "error": {"code": -32603, "message": str(e)}}
        if out is not None:
            self.send(out)

    def serve(self, stdin, wait: bool = False) -> None:
        threads = []
        for line in stdin:
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            if msg.get("id") is None:
                continue
            t = threading.Thread(target=self.reply, args=(msg,), daemon=True)
            t.start()
            threads.append(t)
        if wait:                                          # tests: let every answer go out
            for t in threads:
                t.join()


def run() -> None:
    logging.basicConfig(level=logging.INFO, stream=sys.stderr, format="%(asctime)s %(name)s %(message)s")
    # the nearest Claude Code process above this one with a registry entry (woken `claude -p` runs
    # have one too). Not CLAUDE_PID: a session started from inside another one inherits that one's
    pid = claude_pid(os.getpid())
    s = session(pid, REGISTRY) if pid else None
    board = board_server(s["cwd"] if s else os.getcwd())
    if board is None:
        sys.exit("pointman mcp: no message-board server (a URL and token) to relay to")
    # a woken run: the Mac names its session and machine (MB_SESSION, MB_MACHINE)
    server = LocalMCP(board, node_token(), pid, session=env("SESSION") or None, machine=env("MACHINE") or None,
                      cache=Path(env("CACHE", "~/.cache/message-board")).expanduser())
    log.info("serving session %s (Claude pid %s) from %s", server.session_id(), pid, board[0])
    server.serve(sys.stdin)
