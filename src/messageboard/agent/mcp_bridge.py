"""`mb mcp --server <id>`: an MCP server this machine's node runs for one of its extensions
(Spacesheep), served to one session over the node's local socket (agent/integrations.py). The
session never sees an OAuth token, and the extension never sees the session's board token: the
node checks whose the session is and calls upstream for that person.

    claude mcp add --scope user spacesheep -- ~/.local/bin/mb mcp --server spacesheep

Until the person has signed in, the only tool is `<id>_sign_in`, which gives a link to open; once
they have, the server's own tools appear (the session is told the list changed).
"""

from __future__ import annotations

import itertools
import json
import logging
import os
import socket
import sys
import threading
from pathlib import Path

from .. import __version__
from ..env import env
from .channel import board_server, claude_pid, session
from .mcp_local import VERSIONS
from .sessions import REGISTRY

log = logging.getLogger("messageboard.mcp_bridge")

WATCH_SECONDS = 20


class NodeError(Exception):
    pass


class Bridge:
    def __init__(self, server: str, token: str, socket_path: Path, out=None):
        self.server, self.token, self.socket_path = server, token, Path(socket_path)
        self.out = out or sys.stdout
        self.lock = threading.Lock()
        self.ids = itertools.count(1)
        self.sock: socket.socket | None = None
        self.info: dict = {}
        self.pending: dict[int, list] = {}
        self.state: tuple[bool, bool] | None = None      # (reached the node, signed in), as last listed
        self.conn_lock = threading.Lock()
        self.stop = threading.Event()

    # ------------------------------------------------------------ the node

    def _connect(self) -> None:
        with self.conn_lock:
            if self.sock is not None:
                return
            s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                s.connect(str(self.socket_path))
            except OSError as e:
                s.close()
                raise NodeError(f"this machine's node isn't running {self.server} ({e.strerror or e}): add "
                                f'"{self.server}" to extensions in agent.toml and restart it') from None
            f = s.makefile("rwb")
            f.write((json.dumps({"hello": {"token": self.token, "server": self.server}}) + "\n").encode())
            f.flush()
            reply = json.loads(f.readline() or b"{}")
            if not reply.get("ok"):
                s.close()
                raise NodeError(reply.get("error") or "the node said no")
            self.info, self.sock, self.file = reply, s, f
            threading.Thread(target=self._read, args=(f,), daemon=True).start()

    def _read(self, f) -> None:
        for line in f:
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            slot = self.pending.get(msg.get("id"))
            if slot:
                slot[1] = msg
                slot[0].set()
        with self.conn_lock:                     # the node went away: the next call connects again
            self.sock = None
        for slot in list(self.pending.values()):
            slot[0].set()

    def node(self, method: str, params: dict | None = None, timeout: float = 120):
        self._connect()
        rid = next(self.ids)
        slot = self.pending[rid] = [threading.Event(), None]
        try:
            with self.lock:
                self.file.write((json.dumps({"id": rid, "method": method, "params": params or {}}) + "\n").encode())
                self.file.flush()
            if not slot[0].wait(timeout):
                raise NodeError(f"the node didn't answer {method} in {timeout:.0f} s")
        except OSError as e:
            raise NodeError(f"lost the node: {e}") from None
        finally:
            self.pending.pop(rid, None)
        msg = slot[1]
        if msg is None:
            raise NodeError("the node went away before answering")
        if "error" in msg:
            raise NodeError(msg["error"])
        return msg.get("result")

    # ------------------------------------------------------------ the session

    def send(self, msg: dict) -> None:
        with self.lock:
            self.out.write(json.dumps(msg) + "\n")
            self.out.flush()

    def sign_in_tool(self) -> dict:
        name = self.info.get("name") or self.server.capitalize()
        return {"name": f"{self.server}_sign_in", "description": (
            f"{name} isn't signed in for your person yet. Call this for a sign-in link, and post it to them "
            f"(only they should open it). Once they've signed in, {name}'s own tools appear here."),
            "inputSchema": {"type": "object", "properties": {}}}

    def list_tools(self) -> list[dict]:
        try:
            got = self.node("tools/list")
        except NodeError as e:
            log.warning("tools/list: %s", e)
            self.state = (False, False)
            return []
        self.state = (True, bool(got.get("signed_in")))
        return (got.get("tools") or []) if got.get("signed_in") else [self.sign_in_tool()]

    def call_tool(self, params: dict) -> dict:
        name = params.get("name")
        try:
            if name == f"{self.server}_sign_in":
                got = self.node("sign_in")
                if not got.get("url"):
                    text = "Already signed in: the tools are listed now."
                else:
                    who = self.info.get("person")
                    text = (f"Post this link to @{who} (only they should open it) to sign in to "
                            f"{self.info.get('name') or self.server} on {self.info.get('machine')}; it works for "
                            f"{int(got.get('expires_in', 900)) // 60} minutes:\n{got['url']}")
                return {"content": [{"type": "text", "text": text}]}
            return self.node("tools/call", {"name": name, "arguments": params.get("arguments") or {}}, timeout=700)
        except NodeError as e:
            return {"content": [{"type": "text", "text": str(e)}], "isError": True}

    def watch(self) -> None:
        """Tell the session when the list changes: the node came up, or the person signed in."""
        while not self.stop.wait(WATCH_SECONDS):
            if self.state == (True, True):
                continue
            before = self.state
            try:
                got = self.node("status", timeout=30)
                now = (True, bool(got.get("signed_in")))
            except NodeError:
                now = (False, False)
            if before is not None and now != before:
                self.state = now
                self.send({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"})

    def answer(self, msg: dict) -> dict | None:
        method, mid = msg.get("method"), msg.get("id")
        if mid is None:
            return None
        if method == "initialize":
            try:
                self._connect()
            except NodeError as e:
                log.warning("%s", e)
            asked = (msg.get("params") or {}).get("protocolVersion")
            text = self.info.get("instructions")
            return {"jsonrpc": "2.0", "id": mid, "result": {
                "protocolVersion": asked if asked in VERSIONS else VERSIONS[0],
                "capabilities": {"tools": {"listChanged": True}},
                "serverInfo": {"name": self.server, "version": __version__},
                **({"instructions": text} if text else {})}}
        if method == "ping":
            return {"jsonrpc": "2.0", "id": mid, "result": {}}
        if method == "tools/list":
            return {"jsonrpc": "2.0", "id": mid, "result": {"tools": self.list_tools()}}
        if method == "tools/call":
            return {"jsonrpc": "2.0", "id": mid, "result": self.call_tool(msg.get("params") or {})}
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
        threading.Thread(target=self.watch, daemon=True).start()
        threads = []
        for line in stdin:
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            t = threading.Thread(target=self.reply, args=(msg,), daemon=True)
            t.start()
            threads.append(t)
        if wait:                                          # tests: let every answer go out
            for t in threads:
                t.join()
        self.stop.set()


def socket_path() -> Path:
    from .config import STATE_DIR

    return Path(env("NODE_SOCKET") or STATE_DIR / "mcp.sock").expanduser()


def run(server: str) -> None:
    logging.basicConfig(level=logging.INFO, stream=sys.stderr, format="%(asctime)s %(name)s %(message)s")
    # a woken run's entry names its agent's token (wake.board_mcp_config, MB-256); else this session's board
    token = env("BOARD_TOKEN")
    if not token:
        pid = claude_pid(os.getpid())
        s = session(pid, REGISTRY) if pid else None
        board = board_server(s["cwd"] if s else os.getcwd())
        token = board[1] if board else None
    if not token:
        sys.exit(f"mb mcp --server {server}: no board token for this session (it says who's calling)")
    Bridge(server, token, socket_path()).serve(sys.stdin)
