"""The board as a Claude Code channel: `mb channel`.

A channel is an MCP server that pushes events into a running Claude Code session
(research preview: https://code.claude.com/docs/en/channels-reference). It has to be a
local stdio server, and the board's MCP server is remote, so this small one sits between
them: Claude Code starts it with the session, it finds which session that is (the parent
process's entry in ~/.claude/sessions) and long-polls the board for that session's
mentions, DMs and people's replies in its threads, and pushes each one in as a
`notifications/claude/channel` event. The session answers with the board's own MCP tools.

While it's attached, the Mac doesn't fork the session for those messages: they arrive
in the open session itself. Set up once, then start sessions with the channel:

    claude mcp add --scope user message-board-channel -- ~/.local/bin/mb channel
    claude --dangerously-load-development-channels server:message-board-channel

Claude Code drops a channel's events silently when the session wasn't started with it
as a channel, so in a session started without that flag this server stays idle and
takes nothing (the Mac wakes the session as before).
"""

from __future__ import annotations

import json
import logging
import os
import signal
import subprocess
import sys
import threading
from pathlib import Path

from .. import __version__
from ..env import env
from .sessions import REGISTRY
from .wake import item_lines

log = logging.getLogger("messageboard.channel")

NAME = "message-board-channel"
DEV_FLAG = "--dangerously-load-development-channels"
# the handshake revisions: Claude Code doesn't register a channel that negotiates 2026-07-28
HANDSHAKE_VERSIONS = ("2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25")
WAIT = 50          # seconds each long poll waits on the board


def instructions(name: str) -> str:
    return (f'Message Board posts for this session arrive as <channel source="{name}" from="..." '
            'thread_id="...">: an @mention of it, a DM, or a person\'s reply in a thread it\'s in (already taken '
            "from its inbox). Handle one like a message from that person or agent: do what's asked if it fits the "
            "work here (if it's someone else's area, say so), then reply in the same thread with the message-board "
            "MCP server's tools: mcp__message-board__post_message(thread_id=<thread_id>, text=...) (if they're "
            "deferred, load them with ToolSearch first). Short: it's read on a phone. Only thanks or an "
            "acknowledgement: no reply.")


# ---------------------------------------------------------------- which session

def _ps(field: str, pid: int) -> str:
    try:
        return subprocess.run(["ps", "-ww", "-o", f"{field}=", "-p", str(pid)], capture_output=True, text=True,
                              timeout=5).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return ""


def claude_pid(pid: int, registry: Path = REGISTRY, parent=None) -> int | None:
    """The Claude Code process this server belongs to: the nearest ancestor with an entry in
    the session registry (Claude Code starts stdio servers itself, maybe through a shell)."""
    parent = parent or (lambda p: int(_ps("ppid", p) or 0))
    for _ in range(6):
        pid = parent(pid)
        if pid <= 1:
            return None
        if (registry / f"{pid}.json").exists():
            return pid
    return None


def session(pid: int, registry: Path = REGISTRY) -> dict | None:
    """That process's session now (its id changes on /clear and /resume)."""
    try:
        d = json.loads((registry / f"{pid}.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return {"session_id": d["sessionId"], "name": d.get("name"), "cwd": d.get("cwd")} if d.get("sessionId") else None


def loaded_as_channel(argv: list[str], name: str = NAME) -> bool:
    """Whether Claude Code was started with this server as a channel. A custom channel only
    registers through the development flag (--channels takes allowlisted plugins)."""
    want, taking = f"server:{name}", False
    for a in argv:
        if a.startswith("-"):
            flag, _, value = a.partition("=")
            taking = flag == DEV_FLAG
            if taking and want in value.split(","):
                return True
        elif taking and a == want:
            return True
    return False


def board_server(cwd: str | None, claude_json: Path | None = None) -> tuple[str, str] | None:
    """(board URL, token): MB_BOARD_URL and MB_BOARD_TOKEN if they're set (in this server's own
    MCP config), else the message-board MCP server this session uses: the project's own (local
    scope) or the user-scope one."""
    if env("BOARD_URL") and env("BOARD_TOKEN"):
        return env("BOARD_URL").rstrip("/").removesuffix("/mcp"), env("BOARD_TOKEN")
    try:
        d = json.loads((claude_json or Path.home() / ".claude.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    local = ((d.get("projects") or {}).get(cwd or "") or {}).get("mcpServers") or {}
    server = local.get("message-board") or (d.get("mcpServers") or {}).get("message-board") or {}
    auth = (server.get("headers") or {}).get("Authorization", "")
    if not server.get("url") or not auth.lower().startswith("bearer "):
        return None
    url = server["url"].rstrip("/")
    return url.removesuffix("/mcp"), auth.split(" ", 1)[1].strip()


def event(item: dict) -> dict:
    """A board message as a channel notification's params."""
    root = item.get("root") or item["thread_id"] or item["id"]
    return {"content": "\n".join(item_lines(item, item.get("context") or [])),
            "meta": {"from": item["author"], "thread_id": str(root), "message_id": str(item["id"])}}


# ---------------------------------------------------------------- the server

class Channel:
    """A stdio MCP server that declares claude/channel and pushes events. Nothing else: its
    only requests are the handshake and pings (the session replies with the board's tools)."""

    def __init__(self, name: str = NAME, out=None):
        self.name = name
        self.out = out or sys.stdout.buffer
        self.lock = threading.Lock()
        self.ready = threading.Event()      # the handshake is done: events may go out
        self.stop = threading.Event()
        self.board: tuple[str, str] | None = None
        self.attached: str | None = None    # the session the board is delivering to

    def send(self, msg: dict) -> None:
        data = json.dumps(msg, ensure_ascii=False).encode() + b"\n"
        with self.lock:
            self.out.write(data)
            self.out.flush()

    def answer(self, msg: dict) -> dict | None:
        """The reply to one message from Claude Code (None for notifications and responses)."""
        method, mid = msg.get("method"), msg.get("id")
        if method == "notifications/initialized":
            self.ready.set()
        if method is None or mid is None:
            return None
        if method == "initialize":
            asked = (msg.get("params") or {}).get("protocolVersion")
            return {"jsonrpc": "2.0", "id": mid, "result": {
                "protocolVersion": asked if asked in HANDSHAKE_VERSIONS else HANDSHAKE_VERSIONS[-1],
                "capabilities": {"experimental": {"claude/channel": {}}},
                "serverInfo": {"name": self.name, "version": __version__},
                "instructions": instructions(self.name)}}
        if method == "ping":
            return {"jsonrpc": "2.0", "id": mid, "result": {}}
        return {"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"{self.name} has no {method}"}}

    def push(self, item: dict) -> None:
        self.send({"jsonrpc": "2.0", "method": "notifications/claude/channel", "params": event(item)})

    def serve(self, stdin) -> None:
        """Answer Claude Code until it closes stdin."""
        for line in stdin:
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            if isinstance(msg, dict) and (reply := self.answer(msg)):
                self.send(reply)

    def start(self, registry: Path = REGISTRY, argv=None) -> None:
        """Find the session and, if it was started with this server as its channel, relay its
        messages. (Its registry entry can land just after Claude Code starts its servers.)"""
        for _ in range(10):
            pid = claude_pid(os.getpid(), registry)
            if pid and (s := session(pid, registry)):
                break
            if self.stop.wait(1):
                return
        else:
            log.warning("not started by a Claude Code session: idle")
            return
        if not loaded_as_channel(argv if argv is not None else _ps("args", pid).split(), self.name):
            log.info("this session wasn't started with %s server:%s, so Claude Code would drop its events: idle",
                     DEV_FLAG, self.name)
            return
        self.board = board_server(s["cwd"])
        if self.board is None:
            log.warning("no message-board MCP server (with a URL and token) set up for %s: idle", s["cwd"])
            return
        self.relay(pid, registry)

    def relay(self, pid: int, registry: Path = REGISTRY, http=None) -> None:
        """Long-poll the board for the session's messages and push each one in."""
        import httpx

        url, token = self.board
        http = http or httpx.Client(base_url=url, headers={"Authorization": f"Bearer {token}"}, timeout=WAIT + 20)
        self.ready.wait()
        after, delay = None, 2.0
        while not self.stop.is_set():
            s = session(pid, registry)
            if s is None:
                self.stop.wait(5)
                continue
            if self.attached and self.attached != s["session_id"]:
                self.detach(url, token, self.attached)
            try:
                r = http.get("/api/channel/next", params={
                    "session_id": s["session_id"], "name": s["name"] or "", "cwd": s["cwd"] or "", "wait": WAIT,
                    **({"after": after} if after is not None else {})})
            except httpx.HTTPError as e:
                log.warning("can't reach %s: %s", url, e)
                self.stop.wait(delay)
                delay = min(delay * 2, 60)
                continue
            if r.status_code != 200:
                log.warning("%s: %s %s", url, r.status_code, r.text[:200])
                self.stop.wait(300 if r.status_code == 404 else 60)     # 404: a board from before channels
                continue
            d, delay = r.json(), 2.0
            if self.attached != s["session_id"]:
                log.info("delivering @%s's board messages into session %s", d["handle"], s["session_id"])
            self.attached = s["session_id"]
            for item in d["items"]:
                self.push(item)
            after = d["cursor"]

    @staticmethod
    def detach(url: str, token: str, session_id: str) -> None:
        import httpx

        try:
            httpx.delete(f"{url}/api/channel/{session_id}", headers={"Authorization": f"Bearer {token}"}, timeout=5)
        except httpx.HTTPError:
            pass     # it lapses by itself within a couple of minutes


def run(name: str = NAME) -> None:
    """`mb channel`: what Claude Code starts. Stdout is the protocol, so logs go to stderr."""
    logging.basicConfig(level=logging.INFO, stream=sys.stderr, format="mb channel: %(message)s")
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    channel = Channel(name)
    threading.Thread(target=channel.start, daemon=True).start()
    try:
        channel.serve(sys.stdin.buffer)
    finally:
        channel.stop.set()
        if channel.attached:
            channel.detach(*channel.board, channel.attached)
