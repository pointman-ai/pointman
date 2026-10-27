"""Members and tokens: shared by the `mb member|token|pair` commands (straight on
the database where the server runs) and the admin API they use from another
machine once the server lives elsewhere (Hetzner)."""

import re
import secrets
import sqlite3
import time

from . import db, names

HANDLE = re.compile(r"[a-z0-9][a-z0-9_-]{0,31}")


class AdminError(ValueError):
    pass


def hash_token(token: str) -> str:
    import hashlib

    return hashlib.sha256(token.encode()).hexdigest()


def list_members(conn: sqlite3.Connection) -> list[dict]:
    rows = conn.execute("""SELECT m.handle, m.name, m.kind, m.description, m.wake, COUNT(t.id) AS tokens,
                                  MAX(t.last_used) AS last_used
                           FROM members m LEFT JOIN tokens t ON t.member_id = m.id
                           GROUP BY m.id ORDER BY m.kind DESC, m.handle""").fetchall()
    return [dict(r) for r in rows]


def upsert_member(conn, handle: str, *, kind: str = "agent", name: str | None = None,
                  description: str | None = None, by: int | None = None) -> tuple[dict, bool]:
    """(member, created). A new one is in the audit (`by`: the admin who added it)."""
    handle = handle.lstrip("@").lower()
    if not HANDLE.fullmatch(handle):
        raise AdminError("handles are lowercase letters, numbers, - and _ (e.g. scene, editor, thumbnails)")
    row = conn.execute("SELECT * FROM members WHERE handle = ?", (handle,)).fetchone()
    if row is None and names.id_shaped(handle):
        raise AdminError(names.shaped(f"@{handle}"))
    if row is None:
        conn.execute("INSERT INTO members (handle, name, kind, description, created_at) VALUES (?, ?, ?, ?, ?)",
                     (handle, name or handle.replace("-", " ").title(), kind, description, time.time()))
    elif name or description:
        conn.execute("UPDATE members SET name = COALESCE(?, name), description = COALESCE(?, description) "
                     "WHERE handle = ?", (name, description, handle))
    member = dict(conn.execute("SELECT id, handle, name, kind, description FROM members WHERE handle = ?",
                               (handle,)).fetchone())
    if row is None:
        from . import audit
        audit.record(conn, by or member["id"], "agent.join" if kind == "agent" else "member.join", f"@{handle}",
                     {"how": "member add"})
    member.pop("id")
    return member, row is None


def revoke_member(conn, handle: str) -> int:
    handle = handle.lstrip("@").lower()
    row = conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()
    if row is None:
        raise AdminError(f"no member @{handle}")
    return conn.execute("DELETE FROM tokens WHERE member_id = ?", (row["id"],)).rowcount


# A read-only token's prefix (James, thread 2255 [3539]: cairn's latency bench reads as him). The prefix
# is the whole mark, so app.ReadOnlyTokens can refuse a write before any route runs or looks it up.
READER = "mbr_"
# A projects token's (James, thread 2800 [3968], MB-270): a member's that only reads and applies the
# workspace and project files, for agents that apply them as that person. app.ScopedTokens refuses it
# every other route, by its prefix too.
PROJECTS = "mbp_"


def create_token(conn, name: str, role: str, member: str | None = None) -> str:
    """A new token for `member` (a handle; default: the Mac for daemon tokens, the owner otherwise). A
    `reader` token is a member's that only reads (READER: core refuses it anything but GET and HEAD); a
    `projects` token only reads and applies the workspace and project files (PROJECTS)."""
    prefix = {"reader": READER, "projects": PROJECTS}.get(role, "mb_")
    role = {"viewer": "member", "agent": "daemon", "reader": "member", "projects": "member"}.get(role, role)
    if role not in ("member", "daemon", "admin"):
        raise AdminError(f"unknown role {role!r}")
    if member:
        row = conn.execute("SELECT id, extension FROM members WHERE handle = ?",
                           (member.lstrip("@").lower(),)).fetchone()
        if row is None:
            raise AdminError(f"no member @{member}; add it first: `/member add {member}` in the apps, or `pointman member add {member}`")
        if row["extension"]:
            raise AdminError(f"@{member.lstrip('@')} is the {row['extension']} extension's own account: it holds no "
                             "token, and posts what the extension sends through its node")
        member_id = row["id"]
    elif role == "daemon":
        member_id = db.ensure_member(conn, "mac", "Mac", "robot",
                                     "The Mac: publishes new work from ~/Documents/youtube and renders Resolve previews.")
    else:
        member_id = db.owner_member(conn)
    token = f"{prefix}{secrets.token_urlsafe(24)}"
    conn.execute("INSERT INTO tokens (name, role, token_hash, member_id, created_at) VALUES (?, ?, ?, ?, ?)",
                 (name, role, hash_token(token), member_id, time.time()))
    return token


def list_tokens(conn) -> list[dict]:
    return [dict(r) for r in conn.execute("""SELECT t.name, t.role, t.last_used, t.created_at, m.handle
                                             FROM tokens t LEFT JOIN members m ON m.id = t.member_id ORDER BY t.id""")]


def revoke_token(conn, name: str) -> int:
    """Every token called `name`, with what's bound to it: a node token's machine binding (node_machines,
    which refused the delete before: the Mac's old node token, 2026-10-07)."""
    ids = [r[0] for r in conn.execute("SELECT id FROM tokens WHERE name = ?", (name,))]
    if not ids:
        return 0
    marks = ",".join("?" * len(ids))
    conn.execute(f"DELETE FROM node_machines WHERE token_id IN ({marks})", ids)
    return conn.execute(f"DELETE FROM tokens WHERE id IN ({marks})", ids).rowcount


def list_machines(conn) -> list[dict]:
    """The computers agent sessions run on, and how many sessions each has had."""
    return [dict(r) for r in conn.execute("""SELECT mc.name, COUNT(*) AS sessions, MAX(m.session_seen) AS seen
                                             FROM members m JOIN machines mc ON mc.id = m.machine_id
                                             GROUP BY mc.id, mc.name ORDER BY seen DESC NULLS LAST""")]


def rename_machine(conn, old: str, new: str) -> int:
    from . import sessions

    if not conn.execute(f"SELECT 1 FROM members WHERE {names.machine_is('machine_id')}", (old,)).fetchone():
        raise AdminError(f"no sessions on a machine called {old!r} (/machine list shows them)")
    try:
        return sessions.rename_machine(conn, old, new)
    except ValueError as e:
        raise AdminError(str(e)) from e
