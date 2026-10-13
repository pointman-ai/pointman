"""The engagement log and navboost counters (James, thread 9495: search and recsys): each time a person opens a
thread or a task, the apps log it (open), and when they leave it, how long they stayed and whether they read to
the end (close). A post of theirs in a thread while it's open marks it posted.

On close, the visit counts good or bad for the subject in nav_counters: overall (query_key '') and, when they came
from a search, for that query too. Each count decays with HALF_LIFE["nav"] (rank.py), so a thread's old visits
fade. A mention taken off Needs you (marked done) within a minute without the thread ever being opened counts bad
too. rank.nav_score turns a row's good and bad into a score."""

from __future__ import annotations

from . import db, rank, search

SOURCES = ("mention", "search", "list", "push", "link", "other")
KINDS = ("thread", "item")

GOOD_DWELL = 20.0        # seconds: a visit this long is good
MENTION_DWELL = 5.0      # seconds: opened from a mention and stayed this long is good
BAD_DWELL = 5.0          # seconds: a visit shorter than this, without posting, is bad
DONE_UNOPENED = 60.0     # seconds: a mention marked done this soon after it came, never opened, is bad
STILL_OPEN = 6 * 3600    # seconds: an open never closed stops counting a post as posted after this
QUERY_MAX = 500          # characters of a search query kept


def open_(conn, workspace_id: int, member_id: int, kind: str, subject_id: int, source: str,
          query: str | None = None) -> int:
    """Log a visit starting now; its id, for close."""
    if kind not in KINDS:
        raise ValueError(f"subject_kind: one of {', '.join(KINDS)}")
    if source not in SOURCES:
        raise ValueError(f"source: one of {', '.join(SOURCES)}")
    q = ((query or "").strip()[:QUERY_MAX] or None) if source == "search" else None
    return conn.execute("""INSERT INTO engagement (workspace_id, member_id, subject_kind, subject_id, source, query,
                           opened_at) VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (workspace_id, member_id, kind, subject_id, source, q, db.now())).fetchone()[0]


def verdict(source: str, dwell: float, read_to_end: bool, posted: bool) -> str | None:
    """'good', 'bad', or None (neither) for a closed visit."""
    if posted or dwell >= GOOD_DWELL or read_to_end or (source == "mention" and dwell >= MENTION_DWELL):
        return "good"
    if dwell < BAD_DWELL:
        return "bad"
    return None


def bump(conn, kind: str, subject_id: int, key: str, which: str, now: float) -> None:
    """One more good or bad for a subject (under a query, or '' overall), both counts decayed to now first."""
    row = conn.execute("SELECT good, bad, updated_at FROM nav_counters WHERE subject_kind = ? AND subject_id = ? "
                       "AND query_key = ?", (kind, subject_id, key)).fetchone()
    good, bad, at = (row["good"], row["bad"], row["updated_at"]) if row else (0.0, 0.0, now)
    good = rank.decay(good, at, now, rank.HALF_LIFE["nav"]) + (which == "good")
    bad = rank.decay(bad, at, now, rank.HALF_LIFE["nav"]) + (which == "bad")
    conn.execute("""INSERT INTO nav_counters (subject_kind, subject_id, query_key, good, bad, updated_at)
                    VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (subject_kind, subject_id, query_key) DO UPDATE SET
                    good = excluded.good, bad = excluded.bad, updated_at = excluded.updated_at""",
                 (kind, subject_id, key, good, bad, now))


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
        which = verdict(row["source"], dwell, bool(read_to_end), bool(row["posted"]))
        if which:
            bump(conn, row["subject_kind"], row["subject_id"], "", which, now)
            if row["source"] == "search" and (key := search.query_key(row["query"])):
                bump(conn, row["subject_kind"], row["subject_id"], key, which, now)
    return True


def on_post(conn, member_id: int, thread_id: int) -> None:
    """board.post: a post of theirs in a thread they have open marks that visit posted."""
    conn.execute("""UPDATE engagement SET posted = 1 WHERE member_id = ? AND subject_kind = 'thread'
                    AND subject_id = ? AND closed_at IS NULL AND posted = 0 AND opened_at > ?""",
                 (member_id, thread_id, db.now() - STILL_OPEN))


def on_done(conn, member_id: int, message_id: int) -> None:
    """decisions.mark_done: a mention of them taken off Needs you within DONE_UNOPENED of being posted, without
    their opening its thread since, is a bad for that thread."""
    m = conn.execute("""SELECT msg.id, msg.thread_id, msg.created_at FROM messages msg
                        JOIN mentions mn ON mn.message_id = msg.id AND mn.member_id = ? WHERE msg.id = ?""",
                     (member_id, message_id)).fetchone()
    now = db.now()
    if m is None or now - m["created_at"] > DONE_UNOPENED:
        return
    thread = m["thread_id"] or m["id"]
    if conn.execute("""SELECT 1 FROM engagement WHERE member_id = ? AND subject_kind = 'thread' AND subject_id = ?
                       AND opened_at >= ?""", (member_id, thread, m["created_at"])).fetchone():
        return
    bump(conn, "thread", thread, "", "bad", now)


def counters(conn, kind: str, subject_id: int, q: str | None = None) -> tuple[float, float]:
    """(good, bad) for a subject, overall or under a query, decayed to now."""
    row = conn.execute("SELECT good, bad, updated_at FROM nav_counters WHERE subject_kind = ? AND subject_id = ? "
                       "AND query_key = ?", (kind, subject_id, search.query_key(q))).fetchone()
    if row is None:
        return 0.0, 0.0
    now, h = db.now(), rank.HALF_LIFE["nav"]
    return rank.decay(row["good"], row["updated_at"], now, h), rank.decay(row["bad"], row["updated_at"], now, h)
