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

import json
import logging
import os
import sys
import threading
from pathlib import Path

from .. import __version__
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


class LocalMCP:
    def __init__(self, board: tuple[str, str], node: str | None, pid: int | None, registry: Path = REGISTRY,
                 out=None, http=None):
        import httpx

        self.url, self.token = board
        self.node, self.pid, self.registry = node, pid, registry
        self.out = out or sys.stdout
        self.lock = threading.Lock()
        self.http = http or httpx.Client(base_url=self.url, timeout=120)
        self.ids = 0

    def session_id(self) -> str | None:
        s = session(self.pid, self.registry) if self.pid else None
        return s["session_id"] if s else os.environ.get("CLAUDE_CODE_SESSION_ID")

    def core(self, method: str, params: dict | None = None) -> dict:
        """One JSON-RPC request to core's /mcp, as this session: its result, or {"error": ...}."""
        headers = {"Authorization": f"Bearer {self.token}", "Accept": "application/json, text/event-stream",
                   "Content-Type": "application/json", "MCP-Protocol-Version": CORE_VERSION}
        if sid := self.session_id():
            headers["X-MB-Session"] = sid
        if self.node:
            headers["X-MB-Node"] = self.node
        self.ids += 1
        body = {"jsonrpc": "2.0", "id": self.ids, "method": method, "params": params or {}}
        try:
            r = self.http.post("/mcp", headers=headers, json=body)
        except Exception as e:  # noqa: BLE001
            return {"error": {"code": -32000, "message": f"can't reach the board at {self.url}: {e}"}}
        try:
            d = r.json()
        except ValueError:
            return {"error": {"code": -32000, "message": f"the board answered {r.status_code}: {r.text[:200]}"}}
        return {"error": d["error"]} if "error" in d else {"result": d.get("result", {})}

    def send(self, msg: dict) -> None:
        with self.lock:
            self.out.write(json.dumps(msg) + "\n")
            self.out.flush()

    def answer(self, msg: dict) -> dict | None:
        method, mid = msg.get("method"), msg.get("id")
        if mid is None:
            return None                                   # notifications: nothing to say
        if method == "initialize":
            core = self.core("initialize", {"protocolVersion": CORE_VERSION, "capabilities": {},
                                            "clientInfo": {"name": "mb-mcp", "version": __version__}})
            asked = (msg.get("params") or {}).get("protocolVersion")
            return {"jsonrpc": "2.0", "id": mid, "result": {
                "protocolVersion": asked if asked in VERSIONS else VERSIONS[0],
                "capabilities": {"tools": {"listChanged": True}},
                "serverInfo": {"name": "message-board", "version": __version__},
                **({"instructions": i} if (i := (core.get("result") or {}).get("instructions")) else {})}}
        if method == "ping":
            return {"jsonrpc": "2.0", "id": mid, "result": {}}
        if method in ("tools/list", "tools/call"):
            params = dict(msg.get("params") or {})
            return {"jsonrpc": "2.0", "id": mid, **self.core(method, params)}
        return {"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"no method {method}"}}

    def serve(self, stdin) -> None:
        for line in stdin:
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            reply = self.answer(msg)
            if reply is not None:
                self.send(reply)


def run() -> None:
    logging.basicConfig(level=logging.INFO, stream=sys.stderr, format="%(asctime)s %(name)s %(message)s")
    # the nearest Claude Code process above this one with a registry entry (woken `claude -p` runs
    # have one too). Not CLAUDE_PID: a session started from inside another one inherits that one's
    pid = claude_pid(os.getpid())
    s = session(pid, REGISTRY) if pid else None
    board = board_server(s["cwd"] if s else os.getcwd())
    if board is None:
        sys.exit("mb mcp: no message-board server (a URL and token) to relay to")
    server = LocalMCP(board, node_token(), pid)
    log.info("serving session %s (Claude pid %s) from %s", server.session_id(), pid, board[0])
    server.serve(sys.stdin)
