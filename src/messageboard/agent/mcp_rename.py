"""The board's MCP server is `pointman` (MB-115, stage 3; James, thread 2650 [2703]; docs/dev/agents-mcp.md
§11): on start, the node moves this machine's own config over. Woken runs already get `pointman` (stage 2).

- **Entries:** Claude Code's `message-board` (user and local scope) becomes `pointman`, through Claude Code's
  own `claude mcp` (every session rewrites ~/.claude.json, so only its writer changes it); Codex's in
  ~/.codex/config.toml too. Each keeps its command, arguments and environment.
- **The channel:** `message-board-channel` becomes `pointman-channel`, but only once no shell startup file
  names `server:message-board-channel` any more: sessions load the channel by that name, so moving it first
  would stop posts arriving in them. The node says what to change instead.
- **Saved permissions:** each rule for `mcp__message-board…` in Claude Code's settings files (the user's, and
  each project's it knows of) gets its `mcp__pointman…` twin beside it, so nothing asks again. The old
  rules stay; they match nothing once every session has restarted.

Running sessions keep the old names until they restart; resumed ones see the new names and carry on.
"""

from __future__ import annotations

import json
import logging
import os
import re
from pathlib import Path

from .health import FixError, _write

log = logging.getLogger(__name__)

RENAMES = {"message-board": "pointman", "message-board-channel": "pointman-channel"}
CHANNEL_FLAG = "server:message-board-channel"
SHELL_FILES = (".zshrc", ".zprofile", ".bashrc", ".bash_profile", ".profile", ".config/fish/config.fish")
RULE = re.compile(r"^mcp__message-board(-channel)?(?=__|$|\()")


def shells_name_old_channel(home: Path) -> list[str]:
    """The shell startup files that still load the channel by its old name."""
    out = []
    for f in SHELL_FILES:
        try:
            if CHANNEL_FLAG in (home / f).read_text(encoding="utf-8", errors="replace"):
                out.append(f"~/{f}")
        except OSError:
            continue
    return out


def entries(claude_json: Path, codex_toml: Path) -> list[dict]:
    """The board's entries under their old names: {client, name, new, scope, cwd, server[, path, file]}."""
    out = []
    try:
        data = json.loads(claude_json.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        data = {}
    user = data.get("mcpServers") or {}
    for name, server in user.items():
        if name in RENAMES and isinstance(server, dict):
            out.append({"client": "claude", "name": name, "new": RENAMES[name], "scope": "user", "cwd": Path.home(),
                        "server": server, "taken": RENAMES[name] in user})
    for folder, project in (data.get("projects") or {}).items():
        local = (project or {}).get("mcpServers") or {}
        for name, server in local.items():
            if name in RENAMES and isinstance(server, dict) and Path(folder).is_dir():
                out.append({"client": "claude", "name": name, "new": RENAMES[name], "scope": "local",
                            "cwd": Path(folder), "server": server, "taken": RENAMES[name] in local})
    try:
        import tomllib

        codex = (tomllib.loads(codex_toml.read_text(encoding="utf-8")).get("mcp_servers") or {})
    except (OSError, ValueError):
        codex = {}
    for name, server in codex.items():
        if name in RENAMES and isinstance(server, dict):
            out.append({"client": "codex", "name": name, "new": RENAMES[name], "scope": "user", "cwd": Path.home(),
                        "server": server, "path": str(codex_toml), "file": str(codex_toml),
                        "taken": RENAMES[name] in codex})
    return out


def _renamed(s: dict, *, run, claude: str) -> None:
    """`s` under its new name, then gone from its old one (a new name already there is left as it is)."""
    new = dict(s["server"])
    if s["new"] == "pointman-channel":      # the channel says its own name in what it tells the session
        args = [a for a in new.get("args") or ["channel"] if a not in ("--name", "message-board-channel")]
        new["args"] = [*args, "--name", "pointman-channel"]
    if s["client"] == "claude":
        if not s["taken"]:
            r = run([claude, "mcp", "add-json", s["new"], json.dumps(new), "-s", s["scope"]], timeout=60, cwd=s["cwd"])
            if r.returncode != 0:
                raise FixError(f"`claude mcp add-json` failed: {(r.stderr or r.stdout or '').strip()[-300:]}")
        r = run([claude, "mcp", "remove", s["name"], "-s", s["scope"]], timeout=60, cwd=s["cwd"])
        if r.returncode != 0:
            raise FixError(f"`claude mcp remove` failed: {(r.stderr or r.stdout or '').strip()[-300:]}")
        return
    import tomlkit

    path = Path(s["path"])
    doc = tomlkit.parse(path.read_text(encoding="utf-8"))
    servers = doc.get("mcp_servers")
    if servers is None or s["name"] not in servers:
        raise FixError(f"{s['name']} isn't in {s['file']} any more")
    if s["new"] not in servers:
        fresh = tomlkit.table()
        for k, v in new.items():
            fresh[k] = v
        servers[s["new"]] = fresh
    del servers[s["name"]]
    _write(path, tomlkit.dumps(doc))


def settings_files(claude_json: Path, home: Path) -> list[Path]:
    """Claude Code's settings files here: the user's, and those of each project it has opened."""
    files = [home / ".claude/settings.json", home / ".claude/settings.local.json"]
    try:
        projects = json.loads(claude_json.read_text(encoding="utf-8")).get("projects") or {}
    except (OSError, ValueError):
        projects = {}
    for folder in projects:
        files += [Path(folder) / ".claude/settings.json", Path(folder) / ".claude/settings.local.json"]
    return [f for f in dict.fromkeys(files) if f.is_file()]


def twin_rules(path: Path) -> int:
    """Each `mcp__message-board…` permission rule in `path` gets its `mcp__pointman…` twin beside it, in the
    same list. Returns how many were added; a file it can't read or parse is left alone."""
    try:
        doc = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return 0
    perms = doc.get("permissions") if isinstance(doc, dict) else None
    if not isinstance(perms, dict):
        return 0
    added = 0
    for key in ("allow", "ask", "deny"):
        rules = perms.get(key)
        if not isinstance(rules, list):
            continue
        out = []
        for r in rules:
            out.append(r)
            if isinstance(r, str) and RULE.match(r):
                twin = RULE.sub(lambda m: "mcp__pointman" + (m.group(1) or ""), r, count=1)
                if twin not in rules and twin not in out:
                    out.append(twin)
                    added += 1
        perms[key] = out
    if added:
        _write(path, json.dumps(doc, indent=2) + "\n")
    return added


def migrate(*, run, claude: str | None, home: Path | None = None, claude_json: Path | None = None,
            codex_toml: Path | None = None) -> list[str]:
    """Move this machine's config to `pointman`. Returns what changed; what fails is logged and left."""
    home = home or Path(os.path.expanduser("~"))
    claude_json = claude_json or home / ".claude.json"
    codex_toml = codex_toml or home / ".codex/config.toml"
    done = []
    for f in settings_files(claude_json, home):        # permissions first: the new names are allowed already
        if n := twin_rules(f):
            done.append(f"{n} permission rule(s) in {f}")
    old_flag = shells_name_old_channel(home)
    for s in entries(claude_json, codex_toml):
        if s["client"] == "claude" and not claude:
            continue
        if s["new"] == "pointman-channel" and old_flag:
            log.warning("MCP rename: %s still load the channel as %s; change it to server:pointman-channel there, "
                        "and the node moves the channel's entry on its next start", ", ".join(old_flag), CHANNEL_FLAG)
            continue
        try:
            _renamed(s, run=run, claude=claude or "claude")
            done.append(f"{s['client']} {s['scope']} {s['name']} -> {s['new']}")
        except (FixError, OSError) as e:
            log.warning("MCP rename: %s's %s stays as it is for now: %s", s["client"], s["name"], e)
    if done:
        log.info("MCP rename (MB-115): %s", "; ".join(done))
    return done
