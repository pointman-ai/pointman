"""Replies and threads (docs/dev/replies.md, docs/dev/flatter-board.md; James, #board-eng thread 649 [12970], [13026]).

A post can answer another (`reply_to`, drawn as a one-line quote), and can sit in the thread of a post in the
channel (`in_thread`: one level deep, named by its first post), shown in the channel too with `also_in_channel`. A
thread's first post keeps its count and newest reply (reply_count, last_reply_at, last_reply_id). Members follow a
thread when they start it, reply in it or are @mentioned in it (thread_follows), and the inbox shows posts in the
ones they follow.
"""

from __future__ import annotations

from . import answer, db

QUOTE = 140          # characters of the quoted post a reply carries
PEOPLE = 5           # who replied, as a thread's line shows them
REASONS = ("started", "replied", "mentioned", "manual")


class Misplaced(ValueError):
    """Where a post was asked to go can't be (a 422 on the API)."""


def place(conn, channel_id: int, in_thread: int | None, reply_to: int | None,
          also_in_channel: bool) -> tuple[int | None, int | None, bool]:
    """Where a new post in channel `channel_id` goes, checked: (in_thread, reply_to, also_in_channel). in_thread:
    a post whose thread it goes in (a reply's own id means the thread it's in); reply_to: the post it answers, in
    that thread, or in the channel for a post in the channel."""
    if in_thread is not None:
        first = conn.execute("SELECT id, channel_id, in_thread, deleted FROM messages WHERE id = ?",
                             (in_thread,)).fetchone()
        if first is None or first["channel_id"] != channel_id:
            raise Misplaced(f"in_thread: post {in_thread} isn't in this channel")
        if first["in_thread"] is not None:
            first = conn.execute("SELECT id, channel_id, in_thread, deleted FROM messages WHERE id = ?",
                                 (first["in_thread"],)).fetchone()
        if first["deleted"]:
            raise Misplaced(f"in_thread: post {first['id']} was deleted")
        in_thread = first["id"]
    elif also_in_channel:
        raise Misplaced("also_in_channel: only for a reply in a thread (in_thread)")
    if reply_to is not None:
        target = conn.execute("SELECT id, channel_id, in_thread, deleted FROM messages WHERE id = ?",
                              (reply_to,)).fetchone()
        if target is None or target["channel_id"] != channel_id:
            raise Misplaced(f"reply_to: post {reply_to} isn't in this channel")
        if target["deleted"]:
            raise Misplaced(f"reply_to: post {reply_to} was deleted")
        where = target["in_thread"] or (target["id"] if in_thread is not None else None)
        if where != in_thread:
            raise Misplaced(f"reply_to: post {reply_to} isn't in " + (f"post {in_thread}'s thread" if in_thread
                                                                      else "the channel itself"))
    return in_thread, reply_to, bool(also_in_channel)


def follow(conn, member_id: int, post_id: int, reason: str, at: float, read_to: int | None = None) -> None:
    """They follow post_id's thread (once: a follow keeps its first reason and when it began), read up to
    `read_to` (else up to its first post, so all of it is new to them)."""
    conn.execute(f"""INSERT INTO thread_follows (member_id, post_id, last_read_id, followed_at, reason)
                     VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT (member_id, post_id) DO UPDATE SET last_read_id =
                         {db.greatest("COALESCE(thread_follows.last_read_id, 0)", "excluded.last_read_id")}""",
                 (member_id, post_id, read_to or post_id, at, reason))


def on_reply(conn, reply_id: int, post_id: int, author_id: int, at: float, mentioned: set[int]) -> None:
    """A reply went into post_id's thread: the first post's count and newest reply, and who follows it now: the
    first post's author when this starts it, the author (read up to here), and whoever it @mentions. Anyone
    else's done goes, since something new has come."""
    row = conn.execute("""UPDATE messages SET reply_count = reply_count + 1, last_reply_at = ?, last_reply_id = ?
                          WHERE id = ? RETURNING author_id, reply_count""", (at, reply_id, post_id)).fetchone()
    if row["reply_count"] == 1 and row["author_id"] != author_id:
        follow(conn, row["author_id"], post_id, "started", at)
    follow(conn, author_id, post_id, "started" if row["author_id"] == author_id else "replied", at, reply_id)
    for m in mentioned - {author_id}:
        follow(conn, m, post_id, "mentioned", at)
    conn.execute("UPDATE thread_follows SET done_at = NULL WHERE post_id = ? AND member_id != ? AND done_at IS NOT NULL",
                 (post_id, author_id))


def recount(conn, post_id: int) -> None:
    """A thread's line again from what's left in it (a reply in it was deleted)."""
    conn.execute("""UPDATE messages SET
                        reply_count = (SELECT COUNT(*) FROM messages s WHERE s.in_thread = ? AND s.deleted = 0),
                        last_reply_id = (SELECT MAX(s.id) FROM messages s WHERE s.in_thread = ? AND s.deleted = 0),
                        last_reply_at = (SELECT MAX(s.created_at) FROM messages s WHERE s.in_thread = ? AND s.deleted = 0)
                    WHERE id = ?""", (post_id, post_id, post_id, post_id))


# the post a row answers, read with it (`q`, joined on the row's reply_to): quotes() takes it rather than reading it
QUOTED = ("q.id AS quote_id, q.in_thread AS quote_in_thread, q.channel_id AS quote_channel_id, "
          "q.author_id AS quote_author_id, q.body AS quote_body, q.deleted AS quote_deleted, "
          "q.created_at AS quote_created_at")


def quotes(conn, rows) -> dict[int, dict]:
    """{post id: {id, author_id, text}} for what each of these posts answers: its first QUOTE characters ("" once
    deleted), so a quote draws without another fetch. Rows read with QUOTED's columns bring it with them."""
    ids = sorted({r["reply_to"] for r in rows if r["reply_to"]})
    if not ids:
        return {}
    if all("quote_id" in r.keys() for r in rows):
        found = {r["quote_id"]: {k: r[f"quote_{k}"] for k in ("in_thread", "channel_id", "author_id", "body", "deleted",
                                                             "created_at")} | {"id": r["quote_id"]}
                 for r in rows if r["quote_id"] is not None}
    else:
        found = {r["id"]: r for r in conn.execute(
            f"SELECT id, in_thread, channel_id, author_id, body, deleted, created_at FROM messages "
            f"WHERE id IN ({','.join('?' * len(ids))})", ids)}
    answer.messages(found.values())       # (an answer's Linked takes them as read: answer.py)
    out = {}
    for r in rows:
        q = found.get(r["reply_to"]) if r["reply_to"] else None
        if q is not None:
            out[r["id"]] = {"id": q["id"], "author_id": q["author_id"], "text": "" if q["deleted"] else clip(q["body"])}
    return out


def clip(text: str | None, n: int = QUOTE) -> str:
    text = " ".join((text or "").split())
    return text if len(text) <= n else text[:n - 1].rstrip() + "…"


def threads(conn, member_id: int, rows) -> dict[int, dict]:
    """{post id: {count, last_at, last_id, people, unread, following, done_at}} for the posts among these with a
    thread. people: who replied there, the latest first, at most PEOPLE handles. unread, for member_id: replies by
    others past where they've read it to (all of them when they don't follow it)."""
    ids = [r["id"] for r in rows if r["reply_count"]]
    if not ids:
        return {}
    marks = ",".join("?" * len(ids))
    people: dict[int, list[str]] = {}
    for r in conn.execute(f"""SELECT s.in_thread, a.handle, MAX(s.id) AS last FROM messages s
                              JOIN members a ON a.id = s.author_id
                              WHERE s.in_thread IN ({marks}) AND s.deleted = 0
                              GROUP BY s.in_thread, a.handle ORDER BY last DESC""", ids):
        if len(people.setdefault(r["in_thread"], [])) < PEOPLE:
            people[r["in_thread"]].append(r["handle"])
    follows = {r["post_id"]: r for r in conn.execute(
        f"SELECT post_id, last_read_id, done_at FROM thread_follows WHERE member_id = ? AND post_id IN ({marks})",
        (member_id, *ids))}
    unread = {r[0]: r[1] for r in conn.execute(
        f"""SELECT s.in_thread, COUNT(*) FROM messages s
            LEFT JOIN thread_follows f ON f.post_id = s.in_thread AND f.member_id = ?
            WHERE s.in_thread IN ({marks}) AND s.deleted = 0 AND s.author_id != ?
              AND s.id > COALESCE(f.last_read_id, 0)
            GROUP BY s.in_thread""", (member_id, *ids, member_id))}
    return {r["id"]: {"count": r["reply_count"], "last_at": r["last_reply_at"], "last_id": r["last_reply_id"],
                      "people": people.get(r["id"], []), "unread": unread.get(r["id"], 0),
                      "following": r["id"] in follows,
                      "done_at": follows[r["id"]]["done_at"] if r["id"] in follows else None}
            for r in rows if r["reply_count"]}


def first_post(conn, post_id: int) -> dict | None:
    """The post whose thread post_id names: itself in the channel, or the first post of the thread it's a reply in."""
    row = conn.execute("SELECT * FROM messages WHERE id = ? AND deleted = 0", (post_id,)).fetchone()
    if row is not None and row["in_thread"] is not None:
        row = conn.execute("SELECT * FROM messages WHERE id = ? AND deleted = 0", (row["in_thread"],)).fetchone()
    return row


def read(conn, member_id: int, post_id: int, through: int | None = None) -> None:
    """They've read post_id's thread up to `through` (default: all of it), when they follow it."""
    conn.execute(f"""UPDATE thread_follows SET last_read_id = {db.greatest("COALESCE(last_read_id, 0)", "CAST(? AS BIGINT)")}
                     WHERE member_id = ? AND post_id = ?""",
                 (through or last_reply(conn, post_id), member_id, post_id))


def last_reply(conn, post_id: int) -> int:
    row = conn.execute("SELECT COALESCE(last_reply_id, id) FROM messages WHERE id = ?", (post_id,)).fetchone()
    return row[0] if row else post_id


def done(conn, member_id: int, post_id: int) -> bool:
    """Dealt with (and read), until something new comes. False if they don't follow it."""
    return conn.execute(f"""UPDATE thread_follows SET done_at = ?,
                                last_read_id = {db.greatest("COALESCE(last_read_id, 0)", "CAST(? AS BIGINT)")}
                            WHERE member_id = ? AND post_id = ?""",
                        (db.now(), last_reply(conn, post_id), member_id, post_id)).rowcount > 0


def unfollow(conn, member_id: int, post_id: int) -> None:
    conn.execute("DELETE FROM thread_follows WHERE member_id = ? AND post_id = ?", (member_id, post_id))


FOLLOWS = """
    SELECT f.member_id, f.post_id, f.last_read_id, f.done_at, f.followed_at, f.reason, c.id AS channel_id,
           (SELECT COUNT(*) FROM messages s WHERE s.in_thread = f.post_id AND s.deleted = 0 AND s.author_id != f.member_id
                AND s.id > COALESCE(f.last_read_id, 0)) AS unread
    FROM thread_follows f JOIN messages r ON r.id = f.post_id JOIN channels c ON c.id = r.channel_id
    WHERE f.member_id = :me AND r.deleted = 0
      AND (CAST(:ws AS BIGINT) IS NULL OR c.workspace_id = :ws)
      AND (c.kind = 'channel' OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = :me))"""


def follows(conn, member_id: int, workspace_id: int | None = None, *, unread_only: bool = False,
            post_id: int | None = None, limit: int = 200) -> list[dict]:
    """The threads they follow, Slack's Threads view: newest reply first (unread_only: those with replies past
    where they've read). Each is the follow with `unread` (replies by others past where they've read to)."""
    rows = conn.execute(f"""SELECT * FROM ({FOLLOWS} {"AND f.post_id = :post" if post_id else ""}) x
                            {"WHERE x.unread > 0" if unread_only else ""}
                            ORDER BY (SELECT COALESCE(last_reply_id, id) FROM messages WHERE id = x.post_id) DESC
                            LIMIT :limit""",
                        {"me": member_id, "ws": workspace_id, "post": post_id, "limit": limit}).fetchall()
    return [dict(r) for r in rows]
