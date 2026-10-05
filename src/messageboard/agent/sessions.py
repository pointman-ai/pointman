"""This Mac's Claude Code sessions, for the board (see server/sessions.py).

Claude Code keeps a registry of running sessions (~/.claude/sessions/<pid>.json: name,
session id, folder, busy/idle) and writes each session's transcript to
~/.claude/projects/<folder>/<session id>.jsonl, where a tool call's id lands within ~150 ms
of the call. So the agent can tell the board which sessions are open, and which one made a
board call (the call carries the same id), without anyone setting anything up.
"""

from __future__ import annotations

import hashlib
import json
import os
import time
from pathlib import Path

REGISTRY = Path("~/.claude/sessions").expanduser()
PROJECTS = Path("~/.claude/projects").expanduser()
TAIL = 4 * 1024 * 1024          # a tool call is near the end of its transcript


def alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


# the board's MCP server in a Claude Code config, by its old name and its new one (MB-115): either is
# found, so a machine can rename its entry to `pointman` before every node writes that name itself
BOARD_NAMES = ("message-board", "pointman")


def board_entry(servers: dict | None) -> dict | None:
    """The board's server among a config's mcpServers, under either name."""
    servers = servers or {}
    return next((servers[n] for n in BOARD_NAMES if n in servers), None)


def board_of(server: dict | None) -> tuple[str, str] | None:
    """(board address, token) from a message-board MCP server entry in either form: the remote
    /mcp (its url and Authorization header) or `mb mcp` on this machine (MB_BOARD_URL and
    MB_BOARD_TOKEN in its env). The address is "" when the entry doesn't give one."""
    server = server or {}
    auth = (server.get("headers") or {}).get("Authorization", "")
    if auth.lower().startswith("bearer "):
        return (server.get("url") or "").rstrip("/").removesuffix("/mcp"), auth.split(" ", 1)[1].strip()
    e = server.get("env") or {}
    if e.get("MB_BOARD_TOKEN"):
        return (e.get("MB_BOARD_URL") or "").rstrip("/").removesuffix("/mcp"), e["MB_BOARD_TOKEN"]
    return None


def board_tokens(claude_json: Path | None = None) -> tuple[str | None, dict[str, str]]:
    """Hashes of the board tokens Claude Code sessions here use: the user-scope one, and each
    project folder's own (local scope). The board matches a hash to its member, so it knows
    whose session each one is without the token leaving the Mac."""
    try:
        d = json.loads((claude_json or Path.home() / ".claude.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None, {}

    def hashed(server) -> str | None:
        board = board_of(server)
        return hashlib.sha256(board[1].encode()).hexdigest() if board else None
    user = hashed(board_entry(d.get("mcpServers")))
    local = {}
    for path, proj in (d.get("projects") or {}).items():
        if h := hashed(board_entry((proj or {}).get("mcpServers"))):
            local[path] = h
    return user, local


def live_sessions(registry: Path = REGISTRY, claude_json: Path | None = None) -> list[dict]:
    """Open sessions: the registry's entries whose process is still running, each with the
    hash of the board token it's set up with (if any)."""
    user, local = board_tokens(claude_json)
    out = []
    for f in registry.glob("*.json"):
        try:
            d = json.loads(f.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        pid, sid = d.get("pid"), d.get("sessionId")
        if not (isinstance(pid, int) and sid and alive(pid)):
            continue
        out.append({"session_id": sid, "name": d.get("name"), "cwd": d.get("cwd"), "pid": pid,
                    "status": d.get("status"), "kind": d.get("kind"), "version": d.get("version"),
                    "started_at": (d.get("startedAt") or 0) / 1000 or None,
                    "token_hash": local.get(d.get("cwd") or "") or user})
    return sorted(out, key=lambda s: s["session_id"])


def _tail_has(path: Path, needle: bytes) -> bool:
    try:
        with open(path, "rb") as f:
            size = f.seek(0, os.SEEK_END)
            f.seek(max(0, size - TAIL))
            return needle in f.read()
    except OSError:
        return False


def resolve(tool_use_ids: list[str], waits=(0, 0.15, 0.4, 0.8, 1.4, 2.2)) -> dict[str, str | None]:
    """Finder().resolve, to run in a process of its own: in the Mac agent, a look's hundreds of
    small file reads each wait their turn for the interpreter behind ~20 busy threads, so a look
    that takes 0.1 s on its own took minutes there."""
    return Finder().resolve(tool_use_ids, waits=waits)


class Finder:
    """Which session's transcript holds a tool call."""

    def __init__(self, projects: Path = PROJECTS, registry: Path = REGISTRY):
        self.projects, self.registry = projects, registry
        self._paths: dict[str, Path] = {}
        self.reading: Path | None = None        # the transcript it's reading (for a look that stalls)

    def transcript(self, session_id: str) -> Path | None:
        p = self._paths.get(session_id)
        if p is None or not p.exists():
            p = next(self.projects.glob(f"*/{session_id}.jsonl"), None)
            if p is not None:
                self._paths[session_id] = p
        return p

    def find(self, tool_use_id: str) -> str | None:
        needle = tool_use_id.encode()
        seen: set[Path] = set()
        for s in live_sessions(self.registry):
            p = self.transcript(s["session_id"])
            if p is not None:
                seen.add(p)
                self.reading = p
                if _tail_has(p, needle):
                    return s["session_id"]
        # anything written in the last couple of minutes (a session the registry doesn't list)
        now = time.time()
        for p in self.projects.glob("*/*.jsonl"):
            try:
                if p in seen or now - p.stat().st_mtime > 120:
                    continue
            except OSError:
                continue
            self.reading = p
            if _tail_has(p, needle):
                return p.stem
        return None

    def resolve(self, tool_use_ids: list[str], waits=(0, 0.15, 0.4, 0.8, 1.4, 2.2)) -> dict[str, str | None]:
        """Each call's session, looking again a few times: the transcript line can land just after."""
        out: dict[str, str | None] = {t: None for t in tool_use_ids}
        start = time.monotonic()
        for w in waits:
            time.sleep(max(0.0, start + w - time.monotonic()))
            for t in [t for t, s in out.items() if s is None]:
                out[t] = self.find(t)
            if all(out.values()):
                break
        return out
