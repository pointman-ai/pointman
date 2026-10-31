"""Who did what: core's record, for a workspace's owners and admins (GET /v1/workspaces/{ws}/audit).

Kept for what matters to safety, not for every read or post (the board itself records posts):
- **edits and deletes**, from every surface (board.edit and board.delete call record): an edit keeps the
  text as it was, so a post can't be rewritten without trace (thread 619's learnings, gap 3), until the post
  is deleted; a delete keeps who and when, and takes the post's words out of its edits' rows too (MB-647:
  pointman.ai/privacy says deleted content goes);
- **apps signed out**, tokens made and revoked;
- **machines approved or rejected** for the vault, and secrets revoked or taken away;
- **a node reading as its machine's owner** (their Needs you and events, DMs among them: PT-16), once a machine an
  hour for each of what it reads;
- **agents spawned and despawned**, and runs stopped;
- **decisions answered**.
Each entry says who (member and, when known, the token and its kind), what, on what, and when.
"""

from __future__ import annotations

from . import db


def workspace_of(conn, member_id: int) -> int:
    row = conn.execute("SELECT workspace_id FROM workspace_members WHERE member_id = ? ORDER BY workspace_id LIMIT 1",
                       (member_id,)).fetchone()
    return row[0] if row else 1


def record(conn, member_id: int, action: str, target: str, detail: dict | None = None, *,
           token_id: int | None = None, token_kind: str | None = None, workspace_id: int | None = None) -> None:
    conn.execute("""INSERT INTO audit (at, workspace_id, member_id, token_id, token_kind, action, target, detail)
                    VALUES (?, ?, ?, ?, ?, ?, ?, ?)""",
                 (db.now(), workspace_id or workspace_of(conn, member_id), member_id, token_id, token_kind, action,
                  target, db.dumps(detail) if detail else None))


def by(conn, p, action: str, target: str, detail: dict | None = None, workspace_id: int | None = None) -> None:
    """record() for a request's principal (its member and token)."""
    record(conn, p.member_id, action, target, detail, token_id=getattr(p, "token_id", None),
           token_kind=getattr(p, "token_kind", None), workspace_id=workspace_id)
