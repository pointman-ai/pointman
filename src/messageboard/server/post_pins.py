"""Posts you pinned (docs/dev/pins.md, MB-624; James, thread 649 [19387]): yours alone, like a bookmark, one per
post, and only one you can see. `side` pins it with its side thread. Not a thread's pinned links (pins.py).

- **Hidden, never dropped:** a pin whose channel you can no longer see (a DM you left) isn't listed, and comes back if
  you see it again. A post deleted since stays listed, as a missing Ref with no excerpt.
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


def pin(conn, member_id: int, post_id: int, workspace_id: int, side: bool) -> None:
    """Pin it (again: only `side` changes, and when it was pinned stays)."""
    conn.execute("""INSERT INTO post_pins (member_id, post_id, workspace_id, side, pinned_at)
                    VALUES (?, ?, ?, CAST(? AS BIGINT) <> 0, ?)
                    ON CONFLICT (member_id, post_id) DO UPDATE SET side = excluded.side""",
                 (member_id, post_id, workspace_id, bool(side), db.now()))


def unpin(conn, member_id: int, post_id: int, workspace_id: int) -> bool:
    """False if it wasn't pinned."""
    return conn.execute("DELETE FROM post_pins WHERE member_id = ? AND post_id = ? AND workspace_id = ? RETURNING id",
                        (member_id, post_id, workspace_id)).fetchone() is not None


SEEN = """SELECT p.id, p.post_id, p.side, p.pinned_at, m.author_id, m.body, m.deleted, m.channel_id,
                 COALESCE(m.thread_id, m.id) AS thread_id, ch.deleted_at AS channel_deleted, m.created_at,
                 m.side_count, m.side_last_at, m.side_last_id
          FROM post_pins p JOIN messages m ON m.id = p.post_id JOIN channels ch ON ch.id = m.channel_id
          WHERE p.member_id = ? AND p.workspace_id = ? AND ch.workspace_id = p.workspace_id
            AND (ch.kind = 'channel'
                 OR ch.id IN (SELECT channel_id FROM channel_members WHERE member_id = p.member_id))"""


def mine(conn, member_id: int, workspace_id: int, limit: int, before: int | None = None) -> list:
    """Your pins here that you can see, newest first (a deleted post's and a deleted channel's too)."""
    return conn.execute(f"{SEEN} AND (CAST(? AS BIGINT) IS NULL OR p.id < ?) ORDER BY p.id DESC LIMIT ?",
                        (member_id, workspace_id, before, before, limit)).fetchall()


def one(conn, member_id: int, workspace_id: int, post_id: int):
    """Your pin of this post, if you can see it."""
    return conn.execute(f"{SEEN} AND p.post_id = ?", (member_id, workspace_id, post_id)).fetchone()


def pinned(conn, member_id: int, post_ids: list[int]) -> dict[int, str]:
    """Which of these posts you pinned: post id -> "post" or "side" (PostOut.pinned)."""
    if not post_ids:
        return {}
    return {r["post_id"]: "side" if r["side"] else "post" for r in conn.execute(
        f"SELECT post_id, side FROM post_pins WHERE member_id = ? AND post_id IN ({refs_.marks(post_ids)})",
        (member_id, *post_ids))}


def link(row) -> str:
    """Where a pin opens: its post in its thread, or its side thread for a side pin."""
    return f"pointman://thread/{row['thread_id']}?post={row['post_id']}" + ("&side=1" if row["side"] else "")


def gone(row) -> bool:
    return bool(row["deleted"]) or row["channel_deleted"] is not None


def out(conn, workspace_id: int, reader: int, rows: list) -> list[dict]:
    """Each pin as PostPinOut has it, its Refs resolved for the reader in one batch. `active_at` and `unread` are its
    side thread's (replies.sides): what the Inbox's Pinned sorts by, and its "N new" (MB-849)."""
    sides = replies.sides(conn, reader, [{"id": row["post_id"], "side_count": row["side_count"],
                                          "side_last_at": row["side_last_at"], "side_last_id": row["side_last_id"]}
                                         for row in rows if not gone(row)])
    r = refs_.Refs(conn, workspace_id, reader)
    for row in rows:
        r.want_post(row["post_id"])
        r.want_thread(row["thread_id"])
        r.want_channel(row["channel_id"])
        r.want_member(row["author_id"])
    r.resolve()
    found = []
    for row in rows:
        post, thread = r.post(row["post_id"]), r.thread(row["thread_id"])
        if gone(row):       # deleted since (or its channel): missing, not "not yours"
            post = refs_.ref("post", f"post_{row['post_id']}", f"[{row['post_id']}]", "", "missing")
            if thread["state"] == "no_access":
                thread = refs_.ref("thread", f"thr_{row['thread_id']}", f"thread {row['thread_id']}", "", "missing")
        found.append({"post": post, "thread": thread, "channel": r.channel(row["channel_id"]),
                      "side": bool(row["side"]), "pinned_at": row["pinned_at"], "author": r.member(row["author_id"]),
                      "excerpt": "" if gone(row) else excerpt(row["body"]),
                      "active_at": (sides.get(row["post_id"]) or {}).get("last_at") or row["created_at"],
                      "unread": (sides.get(row["post_id"]) or {}).get("unread", 0)})
    return found
