"""Your token on this Mac, in the login Keychain behind a prompt (MB-270; James, thread 2800 [3968]).

Agents run as you, so a token in agent.toml is one any of them can read and act as you with. Kept in
the Keychain with no app trusted to read it, macOS asks you every time something does: click Allow,
never Always Allow (that would trust `security`, which any agent can run). The token goes in through
`security -i`'s input, never a command's arguments, which other processes can see.

Off a Mac there's no such prompt, so nothing is kept: a command that acts as you asks for the token.
"""

from __future__ import annotations

import re
import shutil
import subprocess
import sys

SERVICE = "ai.pointman.person"
ASK = "macOS will ask to let `security` read your Pointman token: click Allow if you ran this (never Always Allow)"
_SAFE = re.compile(r"[A-Za-z0-9_\-./:]+")      # tokens are url-safe; servers are URLs


def available() -> bool:
    return sys.platform == "darwin" and shutil.which("security") is not None


def _check(*values: str) -> None:
    for v in values:
        if not _SAFE.fullmatch(v):
            raise ValueError("a token or server with characters the Keychain step can't take")


def has(server: str, run=subprocess.run) -> bool:
    """Whether there's a token for `server`, without reading it (no prompt)."""
    return available() and run(["security", "find-generic-password", "-s", SERVICE, "-a", server],
                               capture_output=True).returncode == 0


def save(server: str, token: str, run=subprocess.run) -> None:
    """Keep `token` for `server`, replacing one kept before, readable by no app without asking you."""
    _check(server, token)
    run(["security", "delete-generic-password", "-s", SERVICE, "-a", server], capture_output=True)
    done = run(["security", "-i"], input=f'add-generic-password -s {SERVICE} -a {server} -T "" -w {token}\n',
               capture_output=True, text=True)
    if done.returncode != 0 or not has(server, run):
        raise RuntimeError("the Keychain didn't take the token")


def read(server: str, run=subprocess.run) -> str | None:
    """The token for `server`, after macOS asks you; None if there's none or you said no."""
    if not has(server, run):
        return None
    print(ASK, file=sys.stderr)
    got = run(["security", "find-generic-password", "-s", SERVICE, "-a", server, "-w"], capture_output=True, text=True)
    return (got.stdout.strip() or None) if got.returncode == 0 else None


def forget(server: str, run=subprocess.run) -> bool:
    return run(["security", "delete-generic-password", "-s", SERVICE, "-a", server],
               capture_output=True).returncode == 0
