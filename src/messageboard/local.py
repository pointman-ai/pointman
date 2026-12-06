"""What the Python `pointman` reads on this machine (MB-328 part 3): agent.toml's server and tokens, and
your token in the Keychain. Copied out of agent/config.py and agent/keychain.py, so cli.py needs nothing
from agent/, which goes with the Python node (MB-283).

Your token on a Mac (MB-270; James, thread 2800 [3968]) is in the login Keychain behind a prompt. Agents
run as you, so a token in agent.toml is one any of them can read and act as you with. Kept in the
Keychain with no app trusted to read it, macOS asks you every time something does: click Allow, never
Always Allow (that would trust `security`, which any agent can run). The token goes in through
`security -i`'s input, never a command's arguments, which other processes can see. Off a Mac there's
no such prompt, so nothing is kept: a command that acts as you asks for the token.
"""

from __future__ import annotations

import re
import shutil
import subprocess
import sys
import tomllib
from dataclasses import dataclass
from pathlib import Path

from .env import env

CONFIG_PATH = Path(env("AGENT_CONFIG", "~/.config/pointman/agent.toml")).expanduser()


@dataclass
class Config:
    """agent.toml's keys these commands read: where core is, this machine's token, and your token if
    it's still kept there (`pointman core token keep` moves it into the Keychain)."""
    server: str
    token: str
    admin_token: str = ""


def load(path: Path | None = None) -> Config:
    """agent.toml (CONFIG_PATH as it is when called, so tests can move it)."""
    path = path or CONFIG_PATH
    if not path.exists():
        raise SystemExit(f"No agent config at {path}. Run `pointman init`, or `pointman up` for a board on this machine.")
    d = tomllib.loads(path.read_text(encoding="utf-8"))
    return Config(server=d["server"].rstrip("/"), token=d["token"], admin_token=d.get("admin_token", ""))


# ---------------------------------------------------------------- the Keychain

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
