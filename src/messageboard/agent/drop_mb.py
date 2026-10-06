"""Dropping `mb` (James, thread 2318 [3240]): on start, the node moves the MCP entries that run `mb`
(or `dailies`) to `pointman`: Claude Code's, user and local scope, through Claude Code's own `claude
mcp` (every session rewrites ~/.claude.json, so only its writer changes it), and Codex's. Each keeps its
name, arguments and environment. The launchd job moves with `pointman launchd install --agent`, and a
hand-made systemd unit by hand. Once every machine's node has done this, `mb` leaves the package.
"""

from __future__ import annotations

import json
import logging
from pathlib import Path

from . import cli_path
from .mcp_move import FixError, _switch

log = logging.getLogger(__name__)


def old_entries(claude_json: Path, codex_toml: Path) -> list[dict]:
    """The MCP entries that run the old CLI: {client, name, scope, cwd, server, path, file}."""
    out = []
    try:
        data = json.loads(claude_json.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        data = {}
    for name, server in (data.get("mcpServers") or {}).items():
        if isinstance(server, dict) and cli_path.is_old(server.get("command")):
            out.append({"client": "claude", "name": name, "scope": "user", "cwd": Path.home(), "server": server})
    for folder, project in (data.get("projects") or {}).items():
        for name, server in ((project or {}).get("mcpServers") or {}).items():
            if isinstance(server, dict) and cli_path.is_old(server.get("command")) and Path(folder).is_dir():
                out.append({"client": "claude", "name": name, "scope": "local", "cwd": Path(folder),
                            "server": server})
    try:
        import tomllib

        codex = tomllib.loads(codex_toml.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        codex = {}
    for name, server in (codex.get("mcp_servers") or {}).items():
        if isinstance(server, dict) and cli_path.is_old(server.get("command")):
            out.append({"client": "codex", "name": name, "scope": "user", "cwd": Path.home(), "server": server,
                        "path": str(codex_toml), "file": str(codex_toml)})
    return out


def migrate(*, run, claude: str | None, claude_json: Path | None = None, codex_toml: Path | None = None) -> list[str]:
    """Move each to `pointman`. Returns what moved; one that fails is logged and left as it was."""
    claude_json = claude_json or Path.home() / ".claude.json"
    codex_toml = codex_toml or Path.home() / ".codex/config.toml"
    moved = []
    for s in old_entries(claude_json, codex_toml):
        if s["client"] == "claude" and not claude:
            continue
        new = {**s["server"], "command": cli_path.pointman()}
        try:
            _switch(s, new, run=run, claude=claude or "claude")
            moved.append(f"{s['client']} {s['scope']} {s['name']}")
        except (FixError, OSError) as e:
            log.warning("dropping mb: %s's entry %s stays on mb for now: %s", s["client"], s["name"], e)
    if moved:
        log.info("dropping mb: these MCP entries run pointman now: %s", ", ".join(moved))
    return moved
