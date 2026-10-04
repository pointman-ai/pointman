"""Mirrors: a board item's copies in outside tools (docs/dev/projects.md section 6; patchbay, thread 2065).

How a project is mirrored is its file's `[project.<tool>]` table (project_mirrors, projects.py) or its
team's `led_by` and `[team.<slug>.<tool>]` (teams). This module keeps what the syncs share:

- **mirror_items**: which outside thing each item is (a GitHub issue, a Linear issue), its URL, and the
  fields as last written there or read from there (`sent`). A change that only echoes what's in `sent`
  is no change, so neither side's own write comes back as an edit.
- **identities**: who a member is in each tool (a GitHub login, a Linear user), so owners and doers
  go across. The GitHub App's installer is known; anyone else is set by an owner or admin.
- **mirror_pending**: items a sync must still send, with the last error, retried on its next pass.
- **mirror_cursors**: how far each tool's sync has read core's event log.

Each tool's sync (github_mirror.py, linear_mirror.py) reads `changed_items` and writes back with
`link` and `remember`."""

from __future__ import annotations

import json

from . import db

SCHEMA = """
CREATE TABLE IF NOT EXISTS mirror_items (        -- an item's copy in an outside tool (mirrors.py)
    item_id INTEGER NOT NULL,
    tool TEXT NOT NULL,                          -- github | linear
    workspace_id INTEGER NOT NULL,
    remote_id TEXT NOT NULL,                     -- GitHub's issue id, Linear's issue id
    remote_key TEXT,                             -- owner/repo#12, ALA-1893
    url TEXT,
    sent TEXT,                                   -- JSON: the fields as last written there or read from there
    remote_updated TEXT,                         -- the remote's own updated time, as last seen
    synced_at REAL,
    PRIMARY KEY (item_id, tool),
    UNIQUE (tool, remote_id)
);
CREATE TABLE IF NOT EXISTS identities (          -- who a member is in an outside tool (mirrors.py)
    workspace_id INTEGER NOT NULL,
    tool TEXT NOT NULL,
    remote_id TEXT NOT NULL,                     -- a GitHub login (lowercase), a Linear user id
    member_id INTEGER NOT NULL,
    name TEXT,                                   -- as the tool shows it
    PRIMARY KEY (workspace_id, tool, remote_id)
);
CREATE INDEX IF NOT EXISTS identities_member ON identities(member_id, tool);
CREATE TABLE IF NOT EXISTS mirror_pending (      -- items a sync must still send (mirrors.py)
    item_id INTEGER NOT NULL,
    tool TEXT NOT NULL,
    tries INTEGER NOT NULL DEFAULT 0,
    error TEXT,
    at REAL NOT NULL,
    PRIMARY KEY (item_id, tool)
);
CREATE TABLE IF NOT EXISTS mirror_cursors (      -- the last core event each tool's sync has read
    tool TEXT PRIMARY KEY,
    event_id INTEGER NOT NULL
);
"""


MAX_TRIES = 8                                    # then it waits for the item's next change


def migrate(db_path) -> None:
    """SQLite's tables (Postgres has them in pg.SCHEMA)."""
    conn = db.connect(db_path)
    try:
        if not db.is_postgres(conn):
            conn.executescript(SCHEMA)
    finally:
        conn.close()


# ---------------------------------------------------------------- which items, and how they're mirrored


def project_mirror(conn, project_id: int | None, tool: str) -> dict | None:
    """A project's `[project.<tool>]` table, or None when it isn't mirrored there."""
    if project_id is None:
        return None
    row = conn.execute("SELECT spec FROM project_mirrors WHERE project_id = ? AND tool = ?",
                       (project_id, tool)).fetchone()
    return db.loads(row["spec"], {}) if row else None


def projects_mirrored(conn, tool: str, *, key: str, value: str) -> list[dict]:
    """The projects whose `[project.<tool>]` has key = value (a repo), case-insensitively."""
    out = []
    for r in conn.execute("""SELECT pm.project_id, pm.spec, i.workspace_id FROM project_mirrors pm
                             JOIN items i ON i.id = pm.project_id WHERE pm.tool = ?""", (tool,)):
        spec = db.loads(r["spec"], {}) or {}
        if str(spec.get(key) or "").lower() == value.lower():
            out.append({"project_id": r["project_id"], "workspace_id": r["workspace_id"], "spec": spec})
    return out


def team_spec(conn, workspace_id: int, team: str | None) -> dict:
    if not team:
        return {}
    row = conn.execute("SELECT spec FROM teams WHERE workspace_id = ? AND slug = ?", (workspace_id, team)).fetchone()
    return (db.loads(row["spec"], {}) or {}) if row else {}


def cursor(conn, tool: str) -> int | None:
    row = conn.execute("SELECT event_id FROM mirror_cursors WHERE tool = ?", (tool,)).fetchone()
    return row["event_id"] if row else None


def changed_items(conn, tool: str, limit: int = 200) -> tuple[list[int], int]:
    """Items changed since the tool's cursor (item.created, item.updated, item.moved), plus the ones
    still pending, and the event id to move the cursor to once they're sent. Reads only: on its first
    run a sync starts from now, not from the whole log."""
    after = cursor(conn, tool)
    if after is None:
        return [], conn.execute("SELECT COALESCE(MAX(id), 0) FROM events").fetchone()[0]
    ids: list[int] = []
    last = after
    for e in conn.execute("""SELECT id, kind, subject FROM events WHERE id > ? AND kind IN
                             ('item.created', 'item.updated', 'item.moved') ORDER BY id LIMIT ?""", (after, limit)):
        last = e["id"]
        if e["kind"] == "item.moved":
            m = conn.execute("SELECT item_id FROM item_moves WHERE id = ?", (e["subject"],)).fetchone()
            if m:
                ids.append(m["item_id"])
        else:
            ids.append(e["subject"])
    ids += [r["item_id"] for r in conn.execute(     # retried a minute later, then two, then three…
        "SELECT item_id FROM mirror_pending WHERE tool = ? AND tries < ? AND at < ? - 60 * tries ORDER BY at",
        (tool, MAX_TRIES, db.now()))]
    return list(dict.fromkeys(ids)), last


def advance(conn, tool: str, event_id: int) -> None:
    conn.execute("""INSERT INTO mirror_cursors (tool, event_id) VALUES (?, ?)
                    ON CONFLICT (tool) DO UPDATE SET event_id = excluded.event_id""", (tool, event_id))


def failed(conn, item_id: int, tool: str, error: str) -> None:
    conn.execute("""INSERT INTO mirror_pending (item_id, tool, tries, error, at) VALUES (?, ?, 1, ?, ?)
                    ON CONFLICT (item_id, tool) DO UPDATE SET tries = mirror_pending.tries + 1,
                    error = excluded.error, at = excluded.at""", (item_id, tool, error[:500], db.now()))


def done(conn, item_id: int, tool: str) -> None:
    conn.execute("DELETE FROM mirror_pending WHERE item_id = ? AND tool = ?", (item_id, tool))


# ---------------------------------------------------------------- the link between an item and its copy


def link_of(conn, item_id: int, tool: str) -> dict | None:
    row = conn.execute("SELECT * FROM mirror_items WHERE item_id = ? AND tool = ?", (item_id, tool)).fetchone()
    if row is None:
        return None
    out = dict(row)
    out["sent"] = db.loads(out.get("sent"), {}) or {}
    return out


def item_for(conn, tool: str, remote_id: str) -> dict | None:
    row = conn.execute("SELECT * FROM mirror_items WHERE tool = ? AND remote_id = ?", (tool, str(remote_id))).fetchone()
    if row is None:
        return None
    out = dict(row)
    out["sent"] = db.loads(out.get("sent"), {}) or {}
    return out


def link(conn, item: dict, tool: str, remote_id: str, *, key: str | None, url: str | None, sent: dict,
         remote_updated: str | None = None) -> None:
    conn.execute("""INSERT INTO mirror_items (item_id, tool, workspace_id, remote_id, remote_key, url, sent,
                                              remote_updated, synced_at)
                    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                    ON CONFLICT (item_id, tool) DO UPDATE SET remote_id = excluded.remote_id,
                    remote_key = excluded.remote_key, url = excluded.url, sent = excluded.sent,
                    remote_updated = excluded.remote_updated, synced_at = excluded.synced_at""",
                 (item["id"], tool, item["workspace_id"], str(remote_id), key, url,
                  json.dumps(sent, sort_keys=True), remote_updated, db.now()))


def remember(conn, item_id: int, tool: str, sent: dict, remote_updated: str | None = None) -> None:
    """The fields as they now are on both sides."""
    conn.execute("""UPDATE mirror_items SET sent = ?, remote_updated = COALESCE(?, remote_updated), synced_at = ?
                    WHERE item_id = ? AND tool = ?""",
                 (json.dumps(sent, sort_keys=True), remote_updated, db.now(), item_id, tool))


# ---------------------------------------------------------------- identities


def member_for(conn, workspace_id: int, tool: str, remote_id: str | None) -> int | None:
    if not remote_id:
        return None
    row = conn.execute("SELECT member_id FROM identities WHERE workspace_id = ? AND tool = ? AND remote_id = ?",
                       (workspace_id, tool, str(remote_id).lower())).fetchone()
    return row["member_id"] if row else None


def remote_for(conn, workspace_id: int, tool: str, member_id: int | None) -> str | None:
    if member_id is None:
        return None
    row = conn.execute("""SELECT remote_id FROM identities WHERE workspace_id = ? AND tool = ? AND member_id = ?
                          ORDER BY remote_id LIMIT 1""", (workspace_id, tool, member_id)).fetchone()
    return row["remote_id"] if row else None


def set_identity(conn, workspace_id: int, tool: str, remote_id: str, member_id: int, name: str | None = None) -> None:
    conn.execute("""INSERT INTO identities (workspace_id, tool, remote_id, member_id, name) VALUES (?, ?, ?, ?, ?)
                    ON CONFLICT (workspace_id, tool, remote_id) DO UPDATE SET member_id = excluded.member_id,
                    name = COALESCE(excluded.name, identities.name)""",
                 (workspace_id, tool, str(remote_id).lower(), member_id, name))
