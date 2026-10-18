"""Replies and side threads (docs/dev/replies.md; James, #board-eng thread 649 [12970], [13026]).

A post can answer another in its thread (`reply_to`, drawn as a one-line quote), and can sit in the side thread
of a main-stream post (`side_of`: one level deep), shown in the main stream too with `also_in_thread`. A root
keeps its side thread's count and newest reply (side_count, side_last_at, side_last_id). Members follow a side
thread when they start it, reply in it or are @mentioned in it (side_follows), and the inbox shows posts in the
ones they follow. Agents woken by a post in a side thread, or by a reply to their post, answer there by default
(answer_to).
"""

from __future__ import annotations

from . import db

QUOTE = 140          # characters of the quoted post a reply carries
PEOPLE = 5           # who replied, as a root's side line shows them
REASONS = ("started", "replied", "mentioned", "manual")


class Misplaced(ValueError):
    """Where a post was asked to go can't be (a 422 on the API)."""


def place(conn, root_id: int, reply_to: int | None, side_of: int | None, side: bool | None,
          also_in_thread: bool) -> tuple[int | None, int | None, bool]:
    """Where a new post in thread `root_id` goes, checked: (reply_to, side_of, also_in_thread). `side`: in
    reply_to's side thread, which is reply_to's own side_of, or reply_to itself when it's in the main stream."""
    target = None
    if reply_to is not None:
        target = conn.execute("SELECT id, thread_id, side_of, deleted FROM messages WHERE id = ?", (reply_to,)).fetchone()
        if target is None or (target["thread_id"] or target["id"]) != root_id:
            raise Misplaced(f"reply_to: post {reply_to} isn't in this thread")
        if target["deleted"]:
            raise Misplaced(f"reply_to: post {reply_to} was deleted")
    if side:
        if target is None:
            raise Misplaced("side: say which post's side thread with reply_to")
        own = target["side_of"] or target["id"]
        if side_of is not None and side_of != own:
            raise Misplaced(f"side_of: post {reply_to} is in post {own}'s side thread, not {side_of}'s")
        side_of = own
    if side_of is None:
        if also_in_thread:
            raise Misplaced("also_in_thread: only for a post in a side thread (side_of, or side with reply_to)")
        return reply_to, None, False
    root = conn.execute("SELECT id, thread_id, side_of, deleted FROM messages WHERE id = ?", (side_of,)).fetchone()
    if root is None or (root["thread_id"] or root["id"]) != root_id:
        raise Misplaced(f"side_of: post {side_of} isn't in this thread")
    if root["side_of"] is not None:
        raise Misplaced(f"side_of: post {side_of} is in post {root['side_of']}'s side thread, and side threads are one "
                        f"level deep: side_of={root['side_of']}")
    if root["deleted"]:
        raise Misplaced(f"side_of: post {side_of} was deleted")
    if target is not None and target["id"] != side_of and target["side_of"] != side_of:
        raise Misplaced(f"reply_to: post {reply_to} isn't in post {side_of}'s side thread")
    return reply_to, side_of, bool(also_in_thread)


def follow(conn, member_id: int, root_id: int, reason: str, at: float, read_to: int | None = None) -> None:
    """They follow the side thread (once: a follow keeps its first reason and when it began), read up to
    `read_to` (else up to its root, so all of it is new to them)."""
    conn.execute(f"""INSERT INTO side_follows (member_id, root_id, last_read_id, followed_at, reason)
                     VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT (member_id, root_id) DO UPDATE SET last_read_id =
                         {db.greatest("COALESCE(side_follows.last_read_id, 0)", "excluded.last_read_id")}""",
                 (member_id, root_id, read_to or root_id, at, reason))


def on_side_post(conn, post_id: int, root_id: int, author_id: int, at: float, mentioned: set[int]) -> None:
    """A post went into root_id's side thread: the root's count and newest reply, and who follows it now: the
    root's author when this starts it, the author (read up to here), and whoever it @mentions. Anyone else's
    done goes, since something new has come."""
    row = conn.execute("""UPDATE messages SET side_count = side_count + 1, side_last_at = ?, side_last_id = ?
                          WHERE id = ? RETURNING author_id, side_count""", (at, post_id, root_id)).fetchone()
    if row["side_count"] == 1 and row["author_id"] != author_id:
        follow(conn, row["author_id"], root_id, "started", at)
    follow(conn, author_id, root_id, "started" if row["author_id"] == author_id else "replied", at, post_id)
    for m in mentioned - {author_id}:
        follow(conn, m, root_id, "mentioned", at)
    conn.execute("UPDATE side_follows SET done_at = NULL WHERE root_id = ? AND member_id != ? AND done_at IS NOT NULL",
                 (root_id, author_id))


def recount(conn, root_id: int) -> None:
    """A root's side line again from what's left in it (a reply in it was deleted)."""
    conn.execute("""UPDATE messages SET
                        side_count = (SELECT COUNT(*) FROM messages s WHERE s.side_of = ? AND s.deleted = 0),
                        side_last_id = (SELECT MAX(s.id) FROM messages s WHERE s.side_of = ? AND s.deleted = 0),
                        side_last_at = (SELECT MAX(s.created_at) FROM messages s WHERE s.side_of = ? AND s.deleted = 0)
                    WHERE id = ?""", (root_id, root_id, root_id, root_id))


def quotes(conn, rows) -> dict[int, dict]:
    """{post id: {id, author_id, text}} for what each of these posts answers: its first QUOTE characters ("" once
    deleted), so a quote draws without another fetch."""
    ids = sorted({r["reply_to"] for r in rows if r["reply_to"]})
    if not ids:
        return {}
    found = {r["id"]: r for r in conn.execute(
        f"SELECT id, author_id, body, deleted FROM messages WHERE id IN ({','.join('?' * len(ids))})", ids)}
    out = {}
    for r in rows:
        q = found.get(r["reply_to"]) if r["reply_to"] else None
        if q is not None:
            out[r["id"]] = {"id": q["id"], "author_id": q["author_id"], "text": "" if q["deleted"] else clip(q["body"])}
    return out


def clip(text: str | None, n: int = QUOTE) -> str:
    text = " ".join((text or "").split())
    return text if len(text) <= n else text[:n - 1].rstrip() + "…"


def sides(conn, member_id: int, rows) -> dict[int, dict]:
    """{root id: {count, last_at, last_id, people, unread}} for the roots among these posts with a side thread.
    people: who replied there, the latest first, at most PEOPLE handles. unread, for member_id: replies by others
    past where they've read it to, when they follow it, else past where they've read the thread."""
    ids = [r["id"] for r in rows if r["side_count"]]
    if not ids:
        return {}
    marks = ",".join("?" * len(ids))
    people: dict[int, list[str]] = {}
    for r in conn.execute(f"""SELECT s.side_of, a.handle, MAX(s.id) AS last FROM messages s
                              JOIN members a ON a.id = s.author_id
                              WHERE s.side_of IN ({marks}) AND s.deleted = 0
                              GROUP BY s.side_of, a.handle ORDER BY last DESC""", ids):
        if len(people.setdefault(r["side_of"], [])) < PEOPLE:
            people[r["side_of"]].append(r["handle"])
    unread = {r[0]: r[1] for r in conn.execute(
        f"""SELECT s.side_of, COUNT(*) FROM messages s
            LEFT JOIN side_follows f ON f.root_id = s.side_of AND f.member_id = ?
            LEFT JOIN thread_reads tr ON tr.member_id = ? AND tr.thread_id = s.thread_id
            WHERE s.side_of IN ({marks}) AND s.deleted = 0 AND s.author_id != ?
              AND s.id > COALESCE(f.last_read_id, tr.last_read, 0)
            GROUP BY s.side_of""", (member_id, member_id, *ids, member_id))}
    return {r["id"]: {"count": r["side_count"], "last_at": r["side_last_at"], "last_id": r["side_last_id"],
                      "people": people.get(r["id"], []), "unread": unread.get(r["id"], 0)} for r in rows
            if r["side_count"]}


def side_root(conn, root_id: int, post_id: int) -> dict | None:
    """The main-stream post `post_id` of thread root_id, whose side thread it is; None if it isn't one."""
    row = conn.execute("SELECT * FROM messages WHERE id = ? AND deleted = 0", (post_id,)).fetchone()
    if row is None or (row["thread_id"] or row["id"]) != root_id or row["side_of"] is not None:
        return None
    return row


def read(conn, member_id: int, root_id: int, through: int | None = None) -> None:
    """They've read the side thread they follow up to `through` (default: all of it)."""
    conn.execute(f"""UPDATE side_follows SET last_read_id = {db.greatest("COALESCE(last_read_id, 0)", "CAST(? AS BIGINT)")}
                     WHERE member_id = ? AND root_id = ?""",
                 (through or side_last(conn, root_id), member_id, root_id))


def read_thread(conn, member_id: int, thread_id: int) -> None:
    """The whole thread read: every side thread in it they follow, up to its newest reply."""
    conn.execute(f"""UPDATE side_follows f SET last_read_id = {db.greatest("COALESCE(f.last_read_id, 0)", "r.side_last_id")}
                     FROM messages r WHERE f.member_id = ? AND r.id = f.root_id
                       AND (r.id = ? OR r.thread_id = ?) AND r.side_last_id IS NOT NULL
                       AND r.side_last_id > COALESCE(f.last_read_id, 0)""", (member_id, thread_id, thread_id))


def side_last(conn, root_id: int) -> int:
    row = conn.execute("SELECT COALESCE(side_last_id, id) FROM messages WHERE id = ?", (root_id,)).fetchone()
    return row[0] if row else root_id


def done(conn, member_id: int, root_id: int) -> bool:
    """Dealt with (and read), until something new comes. False if they don't follow it."""
    return conn.execute(f"""UPDATE side_follows SET done_at = ?,
                                last_read_id = {db.greatest("COALESCE(last_read_id, 0)", "CAST(? AS BIGINT)")}
                            WHERE member_id = ? AND root_id = ?""",
                        (db.now(), side_last(conn, root_id), member_id, root_id)).rowcount > 0


def unfollow(conn, member_id: int, root_id: int) -> None:
    conn.execute("DELETE FROM side_follows WHERE member_id = ? AND root_id = ?", (member_id, root_id))


FOLLOWS = """
    SELECT f.member_id, f.root_id, f.last_read_id, f.done_at, f.followed_at, f.reason,
           (SELECT COUNT(*) FROM messages s WHERE s.side_of = f.root_id AND s.deleted = 0 AND s.author_id != f.member_id
                AND s.id > COALESCE(f.last_read_id, 0)) AS unread
    FROM side_follows f JOIN messages r ON r.id = f.root_id JOIN channels c ON c.id = r.channel_id
    WHERE f.member_id = :me AND c.deleted_at IS NULL AND r.deleted = 0
      AND (CAST(:ws AS BIGINT) IS NULL OR c.workspace_id = :ws)
      AND (c.kind = 'channel' OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = :me))"""


def follows(conn, member_id: int, workspace_id: int | None = None, *, unread_only: bool = False,
            root_id: int | None = None, limit: int = 200) -> list[dict]:
    """The side threads they follow: unread first, then the rest, each newest reply first. Each is the follow
    with `unread` (replies by others past where they've read to)."""
    rows = conn.execute(f"""SELECT * FROM ({FOLLOWS} {"AND f.root_id = :root" if root_id else ""}) x
                            {"WHERE x.unread > 0" if unread_only else ""}
                            ORDER BY (x.unread > 0) DESC,
                                     (SELECT COALESCE(side_last_id, id) FROM messages WHERE id = x.root_id) DESC
                            LIMIT :limit""",
                        {"me": member_id, "ws": workspace_id, "root": root_id, "limit": limit}).fetchall()
    return [dict(r) for r in rows]


def answer_default(conn, member_id: int, thread_id: int) -> tuple[int | None, int | None]:
    """(reply_to, side_of) an agent's answer in this thread goes to unless it says otherwise: the post that last woke
    it here, when that was in a side thread or a reply to its post (docs/dev/replies.md, "Waking agents")."""
    row = conn.execute("SELECT reply_to, side_of FROM answer_to WHERE member_id = ? AND thread_id = ?",
                       (member_id, thread_id)).fetchone()
    return (row["reply_to"], row["side_of"]) if row else (None, None)


def handed(conn, member_id: int, post_ids) -> None:
    """These posts were handed to the agent (a wake, a prompt, its channel or check_inbox): for each thread, the
    newest of them there decides where its answer goes by default. One in a side thread: that side thread, replying
    to it; one replying to the agent's post: a reply to it; anything else: the main stream, replying to nothing."""
    ids = sorted(set(post_ids))
    if not ids:
        return
    newest: dict[int, dict] = {}
    for r in conn.execute(f"""SELECT m.id, COALESCE(m.thread_id, m.id) AS root, m.side_of,
                                     (q.author_id = ?) AS to_me
                              FROM messages m LEFT JOIN messages q ON q.id = m.reply_to
                              WHERE m.id IN ({','.join('?' * len(ids))}) ORDER BY m.id""", (member_id, *ids)):
        newest[r["root"]] = dict(r)
    t = db.now()
    for root, r in newest.items():
        if r["side_of"] is not None or r["to_me"]:
            conn.execute("""INSERT INTO answer_to (member_id, thread_id, post_id, reply_to, side_of, at)
                            VALUES (?, ?, ?, ?, ?, ?)
                            ON CONFLICT (member_id, thread_id) DO UPDATE SET post_id = excluded.post_id,
                                reply_to = excluded.reply_to, side_of = excluded.side_of, at = excluded.at""",
                         (member_id, root, r["id"], r["id"], r["side_of"], t))
        else:
            conn.execute("DELETE FROM answer_to WHERE member_id = ? AND thread_id = ?", (member_id, root))
