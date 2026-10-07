"""claude.ai connectors in agents' runs (James, thread 1018 [4229]: "we need to improve mcp interface and
authentication"). A connector (Google Drive, Claude Docs, …) is one the person connected on claude.ai; Claude
Code loads them for the account it's signed in as, and lists them as `claude.ai <Name>`.

`--strict-mcp-config`, which runs used so they'd get only the board and their granted servers, also drops
every connector, whatever else is set. So a run is instead given settings: `allowedMcpServers` names its
own servers (the board, its project's, those granted), which alone admits no connector; when it's been
granted a connector, every remote server is allowed by URL (connectors only match that way) and each one
it wasn't granted is denied by name, along with the machine's other servers. Tested on the Mac, 7 Oct
(thread 1018 [4233]). An agent asks for one with request_access("claude.ai Google Drive").

Connectors come only with the machine's own Claude login: a run rota puts on another account signs in with
that account's setup token (`CLAUDE_CODE_OAUTH_TOKEN`), which loads none (thread 4175 [4258]).
"""

from __future__ import annotations

import json
import logging
import re
import subprocess
import threading
import time
from pathlib import Path

log = logging.getLogger(__name__)

PREFIX = "claude.ai "
NAME = re.compile(r"^claude\.ai [A-Za-z0-9][A-Za-z0-9 ._-]{0,60}$")
REFRESH = 300                     # `claude mcp list` checks every server's health: not on every run
_cache: dict = {"at": 0.0, "names": None}
_lock = threading.Lock()


def _run(argv: list[str], *, timeout: float = 90, cwd: Path | None = None) -> subprocess.CompletedProcess:
    return subprocess.run(argv, capture_output=True, text=True, timeout=timeout, cwd=cwd, stdin=subprocess.DEVNULL)


def is_connector(name: str) -> bool:
    return bool(NAME.match(name or ""))


def read_states(text: str) -> dict[str, bool]:
    """The connectors in `claude mcp list`'s output, and whether each is connected: lines like
    `claude.ai Google Drive: https://… - ✓ Connected` (or `! Needs authentication`)."""
    out: dict[str, bool] = {}
    for line in (text or "").splitlines():
        name = line.split(":", 1)[0].strip()
        if is_connector(name) and name not in out:
            out[name] = "✓" in line
    return out


def read_list(text: str) -> list[str]:
    return list(read_states(text))


def listed(claude: str | None, run=_run, now=time.time) -> list[str] | None:
    """The account's connectors as Claude Code lists them here, kept REFRESH seconds; None if it can't say."""
    got = states(claude, run=run, now=now)
    return None if got is None else list(got)


def states(claude: str | None, run=_run, now=time.time) -> dict[str, bool] | None:
    """Each connector and whether it's connected (node health reports them, so core knows them)."""
    with _lock:
        if _cache["names"] is not None and now() - _cache["at"] < REFRESH:
            return dict(_cache["names"])
    if not claude:
        return None
    try:
        r = run([claude, "mcp", "list"], timeout=90, cwd=Path.home())
    except (OSError, subprocess.SubprocessError) as e:
        log.warning("connectors: `claude mcp list` failed: %s", e)
        return None
    if r.returncode != 0:
        log.warning("connectors: `claude mcp list` exited %s", r.returncode)
        return None
    found = read_states(r.stdout)
    with _lock:
        _cache.update(at=now(), names=found)
    return dict(found)


def _listed(claude):
    return listed(claude)            # looked up when called, so a test's stand-in is the one used


def forget() -> None:
    """Read the list again next time (a grant, or a test)."""
    with _lock:
        _cache.update(at=0.0, names=None)


def off_note(granted, env: dict | None) -> str:
    """A line for a run's prompt when the connectors it was granted can't load: rota put the run on another
    account, whose setup token (`CLAUDE_CODE_OAUTH_TOKEN`) loads none (thread 4175 [4262]). Empty otherwise."""
    names = [g[len(PREFIX):] for g in granted or () if is_connector(g)]
    if not names or not (env or {}).get("CLAUDE_CODE_OAUTH_TOKEN"):
        return ""
    return (f"\n\n(From your node: {', '.join(names)} isn't in this run. It's a claude.ai connector, which only this "
            "machine's own Claude login loads, and this run is on another account. Your runs get it again when they "
            "start on that login. If you need it now, say so in the thread; don't ask anyone to set it up.)")


def run_settings(own: list[str], granted: list[str], connectors: list[str] | None, machine_servers: list[str],
                 own_urls: list[str] = ()) -> dict:
    """What a run may load, as Claude Code's settings: its own servers by name (those in its --mcp-config),
    and the connectors it was granted. `connectors` is the account's (None if unknown: then a granted
    connector can't be told from the rest, so none is let in); `machine_servers` are the names in this
    machine's own config (user scope and the folder's), denied unless the run has them."""
    allowed = [{"serverName": n} for n in dict.fromkeys(own)]
    wanted = [c for c in dict.fromkeys(granted) if is_connector(c)]
    if not wanted or connectors is None:
        if wanted:
            log.warning("connectors: couldn't list the account's connectors, so %s stay out of this run",
                        ", ".join(wanted))
        return {"allowedMcpServers": allowed}
    denied = [c for c in connectors if c not in wanted] + [n for n in dict.fromkeys(machine_servers) if n not in own]
    # with a URL rule, Claude Code matches remote servers by URL alone: the run's own each by its own (one on
    # http://localhost, like spark-local, isn't https://*), so none of them is lost (thread 4175 [4258])
    urls = [{"serverUrl": u} for u in dict.fromkeys(own_urls) if not u.startswith("https://")]
    return {"allowedMcpServers": allowed + [{"serverUrl": "https://*"}] + urls,
            "deniedMcpServers": [{"serverName": n} for n in dict.fromkeys(denied)]}


def run_flags(mcp: Path, granted: list[str], claude: str | None, machine_servers: list[str]) -> list[str]:
    """In place of `--strict-mcp-config --mcp-config <mcp>`: the same config, and settings that keep
    the run to it and its granted connectors."""
    try:
        servers = json.loads(Path(mcp).read_text(encoding="utf-8")).get("mcpServers") or {}
    except (OSError, ValueError):
        servers = {}
    own = list(servers)
    urls = [s["url"] for s in servers.values() if isinstance(s, dict) and isinstance(s.get("url"), str)]
    needs_list = any(is_connector(c) for c in granted)
    settings = run_settings(own, granted, _listed(claude) if needs_list else [], machine_servers, urls)
    return ["--mcp-config", str(mcp), "--settings", json.dumps(settings, separators=(",", ":"))]
