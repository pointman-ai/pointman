"""Posts you pinned (docs/dev/pins.md, MB-624; James, thread 649 [19387]): yours alone, like a bookmark, one per
post, and only one you can see. `with_thread` pins it with its thread. Not a channel's pinned links (pins.py).

- **Hidden, never dropped:** a pin whose channel you can no longer see isn't listed, and comes back if you see it
  again. A post deleted since stays listed, as a missing Ref with no excerpt.
- **Events** (pg.SCHEMA's events_pin): `pin.added` and `pin.removed`, to you alone, and Pinned in Today.
"""

from __future__ import annotations

from . import db, refs as refs_, replies

EXCERPT = 200        # characters, on one line
TODAY = 10           # Pinned in Today: the newest this many


def excerpt(body: str | None) -> str:
    """The post's text on one line, at most EXCERPT characters."""
    line = " ".join((body or "").split())
    return line if len(line) <= EXCERPT else line[:EXCERPT - 1].rstrip() + "…"


def pin(conn, member_id: int, post_id: int, workspace_id: int, with_thread: bool) -> None:
    """Pin it (again: only `with_thread` changes, and when it was pinned stays)."""
    conn.execute("""INSERT INTO post_pins (member_id, post_id, workspace_id, with_thread, pinned_at)
                    VALUES (?, ?, ?, CAST(? AS BIGINT) <> 0, ?)
                    ON CONFLICT (member_id, post_id) DO UPDATE SET with_thread = excluded.with_thread""",
                 (member_id, post_id, workspace_id, bool(with_thread), db.now()))


def unpin(conn, member_id: int, post_id: int, workspace_id: int) -> bool:
    """False if it wasn't pinned."""
    return conn.execute("DELETE FROM post_pins WHERE member_id = ? AND post_id = ? AND workspace_id = ? RETURNING id",
                        (member_id, post_id, workspace_id)).fetchone() is not None


SEEN = """SELECT p.id, p.post_id, p.with_thread, p.pinned_at, m.author_id, m.body, m.deleted, m.channel_id,
                 m.in_thread, m.created_at, m.reply_count, m.last_reply_at, m.last_reply_id
          FROM post_pins p JOIN messages m ON m.id = p.post_id JOIN channels ch ON ch.id = m.channel_id
          WHERE p.member_id = ? AND p.workspace_id = ? AND ch.workspace_id = p.workspace_id
            AND (ch.kind = 'channel'
                 OR ch.id IN (SELECT channel_id FROM channel_members WHERE member_id = p.member_id))"""


def mine(conn, member_id: int, workspace_id: int, limit: int, before: int | None = None) -> list:
    """Your pins here that you can see, newest first (a deleted post's too)."""
    return conn.execute(f"{SEEN} AND (CAST(? AS BIGINT) IS NULL OR p.id < ?) ORDER BY p.id DESC LIMIT ?",
                        (member_id, workspace_id, before, before, limit)).fetchall()


def one(conn, member_id: int, workspace_id: int, post_id: int):
    """Your pin of this post, if you can see it."""
    return conn.execute(f"{SEEN} AND p.post_id = ?", (member_id, workspace_id, post_id)).fetchone()


def pinned(conn, member_id: int, post_ids: list[int]) -> dict[int, str]:
    """Which of these posts you pinned: post id -> "post" or "thread" (PostOut.pinned)."""
    if not post_ids:
        return {}
    return {r["post_id"]: "thread" if r["with_thread"] else "post" for r in conn.execute(
        f"SELECT post_id, with_thread FROM post_pins WHERE member_id = ? AND post_id IN ({refs_.marks(post_ids)})",
        (member_id, *post_ids))}


def link(row) -> str:
    """Where a pin opens: its post in its channel, a reply in its thread, and a pin with its thread with that thread
    open (flatter-board.md "Links and refs")."""
    thread = row["in_thread"] or (row["post_id"] if row["with_thread"] else None)
    return (f"pointman://channel/{row['channel_id']}?" + (f"thread={thread}&" if thread else "")
            + f"post={row['post_id']}")


def gone(row) -> bool:
    return bool(row["deleted"])


def out(conn, workspace_id: int, reader: int, rows: list) -> list[dict]:
    """Each pin as PostPinOut has it, its Refs resolved for the reader in one batch. `active_at` and `unread` are its
    thread's (replies.threads): what the Inbox's Pinned sorts by, and its "N new" (MB-849)."""
    threads = replies.threads(conn, reader, [{**row, "id": row["post_id"]} for row in rows if not gone(row)])
    r = refs_.Refs(conn, workspace_id, reader)
    for row in rows:
        r.want_post(row["post_id"])
        r.want_channel(row["channel_id"])
        r.want_member(row["author_id"])
    r.resolve()
    found = []
    for row in rows:
        post = r.post(row["post_id"])
        if gone(row):       # deleted since: missing, not "not yours"
            post = refs_.ref("post", f"post_{row['post_id']}", f"[{row['post_id']}]", "", "missing")
        found.append({"post": post, "channel": r.channel(row["channel_id"]),
                      "in_thread": f"post_{row['in_thread']}" if row["in_thread"] else None,
                      "with_thread": bool(row["with_thread"]), "pinned_at": row["pinned_at"],
                      "author": r.member(row["author_id"]), "excerpt": "" if gone(row) else excerpt(row["body"]),
                      "active_at": (threads.get(row["post_id"]) or {}).get("last_at") or row["created_at"],
                      "unread": (threads.get(row["post_id"]) or {}).get("unread", 0)})
    return found
