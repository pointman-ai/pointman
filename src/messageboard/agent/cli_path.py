"""Where this machine's `pointman` is, for what the node writes for other programs to run: woken runs'
MCP config, Claude Code's and Codex's MCP entries, the launchd job (James, thread 2318 [3240]: `mb` is
dropped, so nothing the node writes may run it).

The Python `pointman` beside the Python running the node (the uv tool's own bin), so it's the one
whose `node run` and `mcp` are this node's even where the Rust binary is installed too
(`pointman-node`, node_update.install_binary)."""

from __future__ import annotations

import shutil
import sys
from pathlib import Path

OLD = ("mb", "dailies")


def pointman() -> str:
    here = Path(sys.executable).with_name("pointman")
    if here.exists():
        return str(here)
    return shutil.which("pointman") or str(Path.home() / ".local/bin/pointman")


def is_old(command: str | None) -> bool:
    """A command that runs the old CLI: `mb` or `dailies`, by any path."""
    return Path(str(command or "")).name in OLD
