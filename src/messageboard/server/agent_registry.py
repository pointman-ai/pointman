"""The agent registry (PRD step 2): each agent's settings in core, where the apps can see and edit
them. Which machine runs it, in which folder, with which client and model, its MCP mode, whether
it's resident, and its limits.

- **Seeded from the machines.** A node reports its `wake.toml` (PUT /api/wake/agents with `agents`),
  and each agent's row is filled from it (source `node`), but never over settings someone edited in
  core (source `core`). Until waking moves into core, the node still wakes from its own file.
- **Edited by owners and admins** (PATCH /v1/workspaces/{ws}/agents/{handle}), every change
  audited with what it was before.
- **The node has the last word.** The registry says what's wanted; the node checks a wake against
  its own allowlist (folder roots, clients) before running anything, so neither a compromised core
  nor a stolen admin app can make a machine run an agent in an arbitrary folder.
- **Behaviours** (docs/dev/behaviors.md) are extension ids switched on for the agent. Core sends them
  with each run it starts; the node adds only those it has installed and allowed to the wake prompt.
- **MCP servers** (`mcp_servers`, mcp_access.py) are servers from its machine's Claude Code config
  that its runs get besides the board, granted by a person: core sends them with each run too.
- **Permissions** (`permissions`, mcp_access.py's request_permission) are Claude Code permission rules
  ("Bash(gh pr merge:*)") a person granted it: its node adds them to its runs' allowed tools, unless its
  node-allow.toml turns grants off. Nothing too broad (`rule_problem`).
"""

from __future__ import annotations

import re

from . import db

CLIENTS = ("claude", "codex", "gemini")
MCP_MODES = ("board", "all")
LIMITS = ("max_minutes", "max_budget_usd", "max_runs_per_hour")
FIELDS = ("machine", "folder", "client", "model", "mcp", "resident", "limits", "behaviors", "mcp_servers",
          "permissions")
MODEL = re.compile(r"^[A-Za-z0-9._:\[\]/-]{1,100}$")
MACHINE = re.compile(r"^[^\x00-\x1f/]{1,64}$")
BEHAVIOR = re.compile(r"^[a-z][a-z0-9_]{1,31}$")    # an extension's id (extensions/manifest.py)
MAX_BEHAVIORS = 16
# an MCP server's name in a Claude Code config, or a claude.ai connector as Claude Code lists it ("claude.ai Google
# Drive", agent/connectors.py; James, thread 1018 [4229])
SERVER = re.compile(r"^(?:[A-Za-z0-9][A-Za-z0-9_.-]{0,63}|claude\.ai [A-Za-z0-9][A-Za-z0-9 ._-]{0,60})$")
MAX_SERVERS = 20
MAX_PERMISSIONS = 30
# a Claude Code permission rule: a tool, or a tool and what it may do ("Bash(gh pr merge:*)", "Edit(src/**)")
RULE = re.compile(r"^(?P<tool>[A-Za-z][A-Za-z0-9_-]*(?:__[A-Za-z0-9_.-]+){0,2})(?:\((?P<arg>[^()\n\x00]{1,200})\))?$")
TOOLS = ("Bash", "Edit", "MultiEdit", "Write", "NotebookEdit", "Read", "Glob", "Grep", "WebFetch", "WebSearch")
NEEDS_ARG = ("Bash", "Edit", "MultiEdit", "Write", "NotebookEdit")       # bare, each lets it do anything of that kind
POINTMAN = ("pointman", "pm", "mb", "pointman-node", "mb-node")


def rule_problem(rule) -> str | None:
    """Why a permission rule can't be granted, or None: a known tool (or an MCP server's), never one so
    broad it's every command or every file, nor Pointman's own commands (those that act as a person
    stay with the person) or the board's tools (every run has them)."""
    if not isinstance(rule, str) or not (m := RULE.match(rule.strip())):
        return "a Claude Code permission rule, like Bash(gh pr merge:*) or Edit(src/**)"
    tool, arg = m["tool"], (m["arg"] or "").strip()
    if tool.startswith("mcp__"):
        if tool.split("__")[1] in ("pointman", "message-board"):
            return "the board's tools are every run's already"
        return None
    if tool not in TOOLS:
        return f"{tool} isn't a tool a rule can name ({', '.join(TOOLS)}, or mcp__<server>__<tool>)"
    if tool in NEEDS_ARG and (not arg or not arg.strip("*: /~.")):
        return f"{tool} on its own (or with only wildcards) is every {'command' if tool == 'Bash' else 'file'}: name what"
    if tool == "Bash":
        first = arg.split()[0].rstrip(":*") if arg.split() else ""
        if first in POINTMAN:
            return "Pointman's own commands: the ones agents may run are theirs already, and the rest act as a person"
        if first in ("sudo", "su", "doas"):
            return "nothing as another user"
    return None

class Invalid(ValueError):
    pass


def check(changes: dict) -> dict:
    """Settings as core stores them, or Invalid saying which one and why."""
    out = {}
    for key, value in changes.items():
        if key == "machine":
            if value is not None and not MACHINE.match(str(value)):
                raise Invalid("machine: a machine's name (no slashes, at most 64 characters)")
        elif key == "folder":
            if value is not None:
                value = str(value)
                if not (value.startswith("/") or value.startswith("~/")) or "\x00" in value or "\n" in value \
                        or len(value) > 500 or "/../" in value + "/":
                    raise Invalid("folder: an absolute path (or ~/…), without ..")
        elif key == "client":
            if value not in CLIENTS:
                raise Invalid(f"client: one of {', '.join(CLIENTS)}")
        elif key == "model":
            if value is not None and not MODEL.match(str(value)):
                raise Invalid("model: a model's name")
        elif key == "mcp":
            if value not in MCP_MODES:
                raise Invalid(f"mcp: one of {', '.join(MCP_MODES)}")
        elif key == "resident":
            value = 1 if value else 0
        elif key == "limits":
            if value is not None:
                if not isinstance(value, dict) or set(value) - set(LIMITS):
                    raise Invalid(f"limits: any of {', '.join(LIMITS)}")
                for k, v in value.items():
                    if v is not None and (not isinstance(v, (int, float)) or v < 0):
                        raise Invalid(f"limits.{k}: a number, 0 or more")
                value = db.dumps({k: v for k, v in value.items() if v is not None}) or None
        elif key == "behaviors":
            if value is not None:
                if not isinstance(value, list) or len(value) > MAX_BEHAVIORS \
                        or not all(isinstance(b, str) and BEHAVIOR.match(b) for b in value):
                    raise Invalid(f"behaviors: up to {MAX_BEHAVIORS} extension ids (a-z, 0-9 and _)")
                value = db.dumps(list(dict.fromkeys(value))) if value else None
        elif key == "mcp_servers":
            if value is not None:
                if not isinstance(value, list) or len(value) > MAX_SERVERS \
                        or not all(isinstance(s, str) and SERVER.match(s) and s not in ("message-board", "pointman")
                                   for s in value):
                    raise Invalid(f"mcp_servers: up to {MAX_SERVERS} MCP servers' names, as in the machine's "
                                  "Claude Code config")
                value = db.dumps(list(dict.fromkeys(value))) if value else None
        elif key == "permissions":
            if value is not None:
                if not isinstance(value, list) or len(value) > MAX_PERMISSIONS:
                    raise Invalid(f"permissions: up to {MAX_PERMISSIONS} Claude Code permission rules")
                for r in value:
                    if why := rule_problem(r):
                        raise Invalid(f"permissions: {r!r}: {why}")
                value = db.dumps(list(dict.fromkeys(r.strip() for r in value))) if value else None
        else:
            raise Invalid(f"{key}: not a setting")
        out[key] = value
    return out


def behaviors(value: str | None) -> list[str]:
    """A row's behaviours, as a list."""
    return db.loads(value, []) or []


def behaviors_of(conn, member_id: int) -> list[str]:
    row = conn.execute("SELECT behaviors FROM agent_settings WHERE member_id = ?", (member_id,)).fetchone()
    return behaviors(row["behaviors"]) if row else []


def mcp_servers_of(conn, member_id: int) -> list[str]:
    row = conn.execute("SELECT mcp_servers FROM agent_settings WHERE member_id = ?", (member_id,)).fetchone()
    return behaviors(row["mcp_servers"]) if row else []


def permissions_of(conn, member_id: int) -> list[str]:
    row = conn.execute("SELECT permissions FROM agent_settings WHERE member_id = ?", (member_id,)).fetchone()
    return behaviors(row["permissions"]) if row else []


def import_from_node(conn, machine: str | None, agents: list[dict]) -> int:
    """A machine's wake.toml, as its node reports it: each agent's row, unless edited in core.
    Returns how many rows changed."""
    changed = 0
    for a in agents:
        handle = str(a.get("handle") or "").lstrip("@").lower()
        m = conn.execute("SELECT id FROM members WHERE handle = ? AND kind = 'agent'", (handle,)).fetchone()
        if m is None:
            continue
        try:
            row = check({"machine": machine, "folder": a.get("dir") or a.get("folder"),
                         "client": a.get("type") or a.get("client") or "claude", "model": a.get("model"),
                         "mcp": a.get("mcp") or "board", "resident": bool(a.get("resident")),
                         "behaviors": a.get("behaviors") or None, "mcp_servers": a.get("mcp_servers") or None})
        except Invalid:
            continue
        ws = conn.execute("SELECT workspace_id FROM workspace_members WHERE member_id = ? ORDER BY workspace_id "
                          "LIMIT 1", (m["id"],)).fetchone()
        changed += conn.execute(
            """INSERT INTO agent_settings (member_id, workspace_id, machine, folder, client, model, mcp, resident,
                                           behaviors, mcp_servers, source, updated_at)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'node', ?)
               ON CONFLICT(member_id) DO UPDATE SET machine = excluded.machine, folder = excluded.folder,
                   client = excluded.client, model = excluded.model, mcp = excluded.mcp, resident = excluded.resident,
                   behaviors = excluded.behaviors, mcp_servers = excluded.mcp_servers,
                   updated_at = excluded.updated_at
               WHERE agent_settings.source = 'node' AND (agent_settings.machine IS DISTINCT FROM excluded.machine
                   OR agent_settings.folder IS DISTINCT FROM excluded.folder
                   OR agent_settings.client IS DISTINCT FROM excluded.client
                   OR agent_settings.model IS DISTINCT FROM excluded.model
                   OR agent_settings.mcp IS DISTINCT FROM excluded.mcp
                   OR agent_settings.resident IS DISTINCT FROM excluded.resident
                   OR agent_settings.behaviors IS DISTINCT FROM excluded.behaviors
                   OR agent_settings.mcp_servers IS DISTINCT FROM excluded.mcp_servers)""",
            (m["id"], ws[0] if ws else 1, row["machine"], row["folder"], row["client"], row["model"], row["mcp"],
             row["resident"], row["behaviors"], row["mcp_servers"], db.now())).rowcount
    return changed


def from_spawn(conn, member_id: int, machine: str, folder: str, client: str, model: str | None) -> None:
    """A spawned agent its machine has set up (spawning.ready): its machine, folder, client and model as the
    /spawn gave them, as a node's wake.toml would have said (source `node`, so never over settings edited in
    core; its other settings as they were). The Rust node keeps no wake.toml (MB-349): core's wakes learn
    them here."""
    try:
        row = check({"machine": machine, "folder": folder, "client": client, "model": model})
    except Invalid:
        return
    ws = conn.execute("SELECT workspace_id FROM workspace_members WHERE member_id = ? ORDER BY workspace_id "
                      "LIMIT 1", (member_id,)).fetchone()
    conn.execute("""INSERT INTO agent_settings (member_id, workspace_id, machine, folder, client, model, source,
                                                updated_at)
                    VALUES (?, ?, ?, ?, ?, ?, 'node', ?)
                    ON CONFLICT(member_id) DO UPDATE SET machine = excluded.machine, folder = excluded.folder,
                        client = excluded.client, model = excluded.model, updated_at = excluded.updated_at
                    WHERE agent_settings.source = 'node'""",
                 (member_id, ws[0] if ws else 1, row["machine"], row["folder"], row["client"], row["model"],
                  db.now()))


def edit(conn, member_id: int, workspace_id: int, editor_id: int, changes: dict) -> tuple[dict, dict]:
    """Change an agent's settings (checked first). Returns (before, after), for the audit."""
    changes = check(changes)
    old = conn.execute("SELECT * FROM agent_settings WHERE member_id = ?", (member_id,)).fetchone()
    before = {k: old[k] for k in FIELDS} if old else {}
    if old is None:
        conn.execute("""INSERT INTO agent_settings (member_id, workspace_id, source, updated_at, updated_by)
                        VALUES (?, ?, 'core', ?, ?)""", (member_id, workspace_id, db.now(), editor_id))
    if changes:
        sets = ", ".join(f"{k} = ?" for k in changes)
        conn.execute(f"UPDATE agent_settings SET {sets}, source = 'core', updated_at = ?, updated_by = ? "
                     f"WHERE member_id = ?", (*changes.values(), db.now(), editor_id, member_id))
    new = conn.execute("SELECT * FROM agent_settings WHERE member_id = ?", (member_id,)).fetchone()
    return before, {k: new[k] for k in FIELDS}
