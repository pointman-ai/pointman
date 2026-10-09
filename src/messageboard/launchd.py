"""The server's background job with launchd (the local phase: core on this Mac), and the macOS privacy
rules around it.

macOS doesn't let background jobs read ~/Documents unless the user allows it, so the server runs from
a `uv tool install` copy of message-board (outside Documents) and keeps its data in ~/Library/Application
Support: no permission needed. The node's own job is the Rust `pointman`'s (`pointman node service
install`, node/src/cli/setup.rs), with its helper app for ~/Documents.
"""

import os
import plistlib
import subprocess
import sys
import time
from pathlib import Path

LAUNCH_AGENTS = Path.home() / "Library" / "LaunchAgents"
LOG_DIR = Path.home() / "Library" / "Logs" / "message-board"
LABEL = "ai.aurelio.messageboard.server"


def mb_executable() -> Path:
    """The installed `pointman` command (the Python one; `mb` is dropped). Refuses copies inside
    ~/Documents, which launchd jobs can't read."""
    candidates = [Path(sys.executable).with_name("pointman"), Path.home() / ".local" / "bin" / "pointman",
                  Path(sys.argv[0]).resolve()]
    documents = (Path.home() / "Documents").resolve()
    for c in candidates:
        if c.exists() and not c.resolve().is_relative_to(documents):
            return c
    raise SystemExit(
        "launchd can't run mb from inside ~/Documents (macOS privacy rules).\n"
        "Install a copy first, then run this again from it:\n\n"
        "  uv tool install --python 3.12 --with boto3 ~/Documents/message-board\n"
        "  ~/.local/bin/pointman launchd install\n\n"
        "After changing the code: uv tool install --reinstall ~/Documents/message-board")


def plist(label: str, argv: list[str], log: Path, *, background: bool, env: dict[str, str] | None = None) -> bytes:
    return plistlib.dumps({
        "Label": label,
        "ProgramArguments": argv,
        "RunAtLoad": True,
        "KeepAlive": True,
        "ThrottleInterval": 10,
        "ProcessType": "Background" if background else "Standard",
        "EnvironmentVariables": {"PATH": "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
                                 "PYTHONUNBUFFERED": "1", "PYTHONUTF8": "1", "LANG": "en_US.UTF-8",
                                 **(env or {})},
        "StandardOutPath": str(log),
        "StandardErrorPath": str(log),
    })


def install(*, port: int, moved_to: str | None = None) -> None:
    exe = mb_executable()
    LAUNCH_AGENTS.mkdir(parents=True, exist_ok=True)
    LOG_DIR.mkdir(parents=True, exist_ok=True)
    argv = [str(exe), "core", "serve", "--port", str(port)] + (["--moved-to", moved_to] if moved_to else ["--keep-awake"])
    path = LAUNCH_AGENTS / f"{LABEL}.plist"
    _bootout(LABEL)
    path.write_bytes(plist(LABEL, argv, LOG_DIR / "server.log", background=False))
    for attempt in range(3):
        r = subprocess.run(["launchctl", "bootstrap", f"gui/{os.getuid()}", str(path)], capture_output=True,
                           text=True, encoding="utf-8", errors="replace")
        if r.returncode == 0:
            break
        time.sleep(2)   # "Input/output error" while the old job is still shutting down
    print(f"{LABEL}: {'started' if r.returncode == 0 else 'failed: ' + r.stderr.strip()}")
    print(f"logs: {LOG_DIR}")


def uninstall() -> None:
    _bootout(LABEL)
    (LAUNCH_AGENTS / f"{LABEL}.plist").unlink(missing_ok=True)
    print(f"{LABEL}: removed")


def _bootout(label: str) -> None:
    target = f"gui/{os.getuid()}/{label}"
    subprocess.run(["launchctl", "bootout", target], capture_output=True)
    for _ in range(20):   # wait until launchd has really let go of it
        if subprocess.run(["launchctl", "print", target], capture_output=True).returncode != 0:
            return
        time.sleep(0.25)
