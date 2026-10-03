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
"""

from __future__ import annotations

import re

from . import db

CLIENTS = ("claude", "codex", "gemini")
MCP_MODES = ("board", "all")
LIMITS = ("max_minutes", "max_budget_usd", "max_runs_per_hour")
FIELDS = ("machine", "folder", "client", "model", "mcp", "resident", "limits")
MODEL = re.compile(r"^[A-Za-z0-9._:\[\]/-]{1,100}$")
MACHINE = re.compile(r"^[^\x00-\x1f/]{1,64}$")

SCHEMA = """
CREATE TABLE IF NOT EXISTS agent_settings (     -- the agent registry (agent_registry.py)
    member_id INTEGER PRIMARY KEY REFERENCES members(id),
    workspace_id INTEGER NOT NULL,
    machine TEXT,                       -- the machine whose node runs it
    folder TEXT,                        -- its project folder there
    client TEXT NOT NULL DEFAULT 'claude',
    model TEXT,
    mcp TEXT NOT NULL DEFAULT 'board',
    resident INTEGER NOT NULL DEFAULT 0,
    limits TEXT,                        -- JSON: max_minutes, max_budget_usd, max_runs_per_hour (unset: the node's)
    source TEXT NOT NULL,               -- node: from its machine's wake.toml | core: edited here
    updated_at REAL NOT NULL,
    updated_by INTEGER                  -- who edited it (none: imported)
);
CREATE INDEX IF NOT EXISTS agent_settings_workspace ON agent_settings(workspace_id);
CREATE TRIGGER IF NOT EXISTS events_agent_settings_new AFTER INSERT ON agent_settings BEGIN
    INSERT INTO events (at, workspace_id, kind, subject) VALUES (unixepoch('subsec'), new.workspace_id,
                                                                  'agent.updated', new.member_id);
END;
CREATE TRIGGER IF NOT EXISTS events_agent_settings_changed AFTER UPDATE ON agent_settings
WHEN new.machine IS NOT old.machine OR new.folder IS NOT old.folder OR new.client IS NOT old.client
     OR new.model IS NOT old.model OR new.mcp IS NOT old.mcp OR new.resident IS NOT old.resident
     OR new.limits IS NOT old.limits BEGIN
    INSERT INTO events (at, workspace_id, kind, subject) VALUES (unixepoch('subsec'), new.workspace_id,
                                                                  'agent.updated', new.member_id);
END;
"""


def migrate(db_path) -> None:
    """SQLite's table and triggers (Postgres has them in pg.SCHEMA)."""
    conn = db.connect(db_path)
    try:
        if not db.is_postgres(conn):
            conn.executescript(SCHEMA)
    finally:
        conn.close()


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
        else:
            raise Invalid(f"{key}: not a setting")
        out[key] = value
    return out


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
                         "mcp": a.get("mcp") or "board", "resident": bool(a.get("resident"))})
        except Invalid:
            continue
        ws = conn.execute("SELECT workspace_id FROM workspace_members WHERE member_id = ? ORDER BY workspace_id "
                          "LIMIT 1", (m["id"],)).fetchone()
        changed += conn.execute(
            """INSERT INTO agent_settings (member_id, workspace_id, machine, folder, client, model, mcp, resident,
                                           source, updated_at)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'node', ?)
               ON CONFLICT(member_id) DO UPDATE SET machine = excluded.machine, folder = excluded.folder,
                   client = excluded.client, model = excluded.model, mcp = excluded.mcp, resident = excluded.resident,
                   updated_at = excluded.updated_at
               WHERE agent_settings.source = 'node' AND (agent_settings.machine IS DISTINCT FROM excluded.machine
                   OR agent_settings.folder IS DISTINCT FROM excluded.folder
                   OR agent_settings.client IS DISTINCT FROM excluded.client
                   OR agent_settings.model IS DISTINCT FROM excluded.model
                   OR agent_settings.mcp IS DISTINCT FROM excluded.mcp
                   OR agent_settings.resident IS DISTINCT FROM excluded.resident)""",
            (m["id"], ws[0] if ws else 1, row["machine"], row["folder"], row["client"], row["model"], row["mcp"],
             row["resident"], db.now())).rowcount
    return changed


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
