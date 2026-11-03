"""The engagement log and navboost counters (James, thread 9495: search and recsys): each time a person opens a
thread or a task, the apps log it (open), and when they leave it, how long they stayed and whether they read to
the end (close). A post of theirs in a thread while it's open marks it posted. People only: agents' and sessions'
visits aren't logged.

On close, the visit counts good or bad for the subject in nav_counters: overall (query_key '') and, when they came
from a search, for that query too. Each count decays with HALF_LIFE["nav"] (rank.py), so a thread's old visits
fade, and each person adds at most one good and one bad to a row a day (nav_votes), so the counts are of people,
not clicks. A mention swiped Done without its thread opened since counts bad too. An open never closed is closed by
the janitor's sweep after STILL_OPEN: good if they posted, else no verdict. rank.nav_score turns a row's good and
bad into a score."""

from __future__ import annotations

from . import db, rank, search

SOURCES = ("mention", "search", "list", "push", "link", "other")
KINDS = ("channel", "item")

GOOD_DWELL = 20.0        # seconds: a visit this long is good
MENTION_DWELL = 5.0      # seconds: opened from a mention and stayed this long is good
BAD_DWELL = 5.0          # seconds: shorter than this, without posting, is bad (from a mention, push or search, or
                         # with unread posts at open); read to the end counts good only from this long
STILL_OPEN = 6 * 3600    # seconds: an open never closed is swept closed after this
VOTE_EVERY = 86400       # seconds: one good and one bad per person, subject and query in this long
BAD_SOURCES = ("mention", "push", "search")    # sent there, so leaving at once says it wasn't worth it
QUERY_MAX = 500          # characters of a search query kept
LOGS_WITHIN = 7 * 86400   # seconds: a Done counts only from someone whose app logged a visit this recently (an older
                         # app, or the CLI, opens threads without logging them, so every Done would look unopened)


def person(conn, member_id: int) -> bool:
    row = conn.execute("SELECT kind FROM members WHERE id = ?", (member_id,)).fetchone()
    return row is not None and row["kind"] == "human"


def unread(conn, member_id: int, channel_id: int) -> bool:
    """Has the channel posts they haven't read (channel_members.last_read)?"""
    row = conn.execute("""SELECT c.last_post_id, r.last_read FROM channels c LEFT JOIN channel_members r
                          ON r.channel_id = c.id AND r.member_id = ? WHERE c.id = ?""", (member_id, channel_id)).fetchone()
    return row is not None and (row["last_read"] is None or (row["last_post_id"] or 0) > row["last_read"])


def open_(conn, workspace_id: int, member_id: int, kind: str, subject_id: int, source: str,
          query: str | None = None) -> int | None:
    """Log a visit starting now; its id, for close. None for an agent's: people only."""
    if not person(conn, member_id):
        return None
    if kind not in KINDS:
        raise ValueError(f"subject_kind: one of {', '.join(KINDS)}")
    if source not in SOURCES:
        raise ValueError(f"source: one of {', '.join(SOURCES)}")
    q = ((query or "").strip()[:QUERY_MAX] or None) if source == "search" else None
    had_unread = kind == "channel" and unread(conn, member_id, subject_id)
    return conn.execute("""INSERT INTO engagement (workspace_id, member_id, subject_kind, subject_id, source, query,
                           opened_at, had_unread) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (workspace_id, member_id, kind, subject_id, source, q, db.now(), int(had_unread))).fetchone()[0]


def verdict(source: str, dwell: float, read_to_end: bool, posted: bool, had_unread: bool = False) -> str | None:
    """'good', 'bad', or None (neither) for a closed visit. A quick look at a thread they'd read, from a list or a
    link, to see the latest, isn't bad."""
    if (posted or dwell >= GOOD_DWELL or (read_to_end and dwell >= BAD_DWELL)
            or (source == "mention" and dwell >= MENTION_DWELL)):
        return "good"
    if dwell < BAD_DWELL and (source in BAD_SOURCES or had_unread):
        return "bad"
    return None


def bump(conn, member_id: int, kind: str, subject_id: int, key: str, which: str, now: float) -> bool:
    """One more good or bad for a subject (under a query, or '' overall), both counts decayed to now first; none
    when this member gave it one already in the last VOTE_EVERY. Whether it counted."""
    if conn.execute("""SELECT 1 FROM nav_votes WHERE member_id = ? AND subject_kind = ? AND subject_id = ?
                       AND query_key = ? AND which = ? AND at > ?""",
                    (member_id, kind, subject_id, key, which, now - VOTE_EVERY)).fetchone():
        return False
    conn.execute("""INSERT INTO nav_votes (member_id, subject_kind, subject_id, query_key, which, at)
                    VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (member_id, subject_kind, subject_id, query_key, which)
                    DO UPDATE SET at = excluded.at""", (member_id, kind, subject_id, key, which, now))
    row = conn.execute("SELECT good, bad, updated_at FROM nav_counters WHERE subject_kind = ? AND subject_id = ? "
                       "AND query_key = ?", (kind, subject_id, key)).fetchone()
    good, bad, at = (row["good"], row["bad"], row["updated_at"]) if row else (0.0, 0.0, now)
    good = rank.decay(good, at, now, rank.HALF_LIFE["nav"]) + (which == "good")
    bad = rank.decay(bad, at, now, rank.HALF_LIFE["nav"]) + (which == "bad")
    conn.execute("""INSERT INTO nav_counters (subject_kind, subject_id, query_key, good, bad, updated_at)
                    VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (subject_kind, subject_id, query_key) DO UPDATE SET
                    good = excluded.good, bad = excluded.bad, updated_at = excluded.updated_at""",
                 (kind, subject_id, key, good, bad, now))
    return True


def count(conn, row, which: str | None, now: float) -> None:
    """A closed visit's verdict into its rows: '' and, from a search, its query's."""
    if not which:
        return
    bump(conn, row["member_id"], row["subject_kind"], row["subject_id"], "", which, now)
    if row["source"] == "search" and (key := search.query_key(row["query"])):
        bump(conn, row["member_id"], row["subject_kind"], row["subject_id"], key, which, now)


def close(conn, member_id: int, engagement_id: int, dwell: float, read_to_end: bool) -> bool:
    """End a visit of this member's and count it. False when there's no such visit of theirs; closing one twice
    counts it once."""
    with db.transaction(conn):
        row = conn.execute("SELECT * FROM engagement WHERE id = ? AND member_id = ?",
                           (engagement_id, member_id)).fetchone()
        if row is None:
            return False
        if row["closed_at"] is not None:
            return True
        now = db.now()
        dwell = max(0.0, min(float(dwell), now - row["opened_at"]))     # no longer than it was open
        conn.execute("UPDATE engagement SET closed_at = ?, dwell = ?, read_to_end = ? WHERE id = ?",
                     (now, dwell, int(bool(read_to_end)), engagement_id))
        count(conn, row, verdict(row["source"], dwell, bool(read_to_end), bool(row["posted"]),
                                 bool(row["had_unread"])), now)
    return True


def sweep(conn) -> int:
    """The janitor: opens older than STILL_OPEN that never closed (the app was killed, the phone died) close now,
    good if they posted while open, else with no verdict. How many."""
    now = db.now()
    with db.transaction(conn):
        rows = conn.execute("SELECT * FROM engagement WHERE closed_at IS NULL AND opened_at < ?",
                            (now - STILL_OPEN,)).fetchall()
        for row in rows:
            conn.execute("UPDATE engagement SET closed_at = ? WHERE id = ?", (now, row["id"]))
            count(conn, row, "good" if row["posted"] else None, now)
    return len(rows)


def on_post(conn, member_id: int, channel_id: int) -> None:
    """board.post: a post of theirs in a channel they have open marks that visit posted."""
    conn.execute("""UPDATE engagement SET posted = 1 WHERE member_id = ? AND subject_kind = 'channel'
                    AND subject_id = ? AND closed_at IS NULL AND posted = 0 AND opened_at > ?""",
                 (member_id, channel_id, db.now() - STILL_OPEN))


def on_done(conn, member_id: int, message_id: int) -> None:
    """decisions.mark_done: a mention of theirs swiped Done without their opening its channel since it came is a bad
    for that channel, once their app is known to log visits (one in LOGS_WITHIN)."""
    if not person(conn, member_id):
        return
    m = conn.execute("""SELECT msg.id, msg.channel_id, msg.created_at FROM messages msg
                        JOIN mentions mn ON mn.message_id = msg.id AND mn.member_id = ? WHERE msg.id = ?""",
                     (member_id, message_id)).fetchone()
    if m is None:
        return
    if not conn.execute("SELECT 1 FROM engagement WHERE member_id = ? AND opened_at >= ?",
                        (member_id, db.now() - LOGS_WITHIN)).fetchone():
        return
    if conn.execute("""SELECT 1 FROM engagement WHERE member_id = ? AND subject_kind = 'channel' AND subject_id = ?
                       AND opened_at >= ?""", (member_id, m["channel_id"], m["created_at"])).fetchone():
        return
    bump(conn, member_id, "channel", m["channel_id"], "", "bad", db.now())


def counters(conn, kind: str, subject_id: int, q: str | None = None) -> tuple[float, float]:
    """(good, bad) for a subject, overall or under a query, decayed to now."""
    row = conn.execute("SELECT good, bad, updated_at FROM nav_counters WHERE subject_kind = ? AND subject_id = ? "
                       "AND query_key = ?", (kind, subject_id, search.query_key(q))).fetchone()
    if row is None:
        return 0.0, 0.0
    now, h = db.now(), rank.HALF_LIFE["nav"]
    return rank.decay(row["good"], row["updated_at"], now, h), rank.decay(row["bad"], row["updated_at"], now, h)
