"""Your todos (docs/dev/today.md; James, thread 7945 [7946]): written in Today, kept in core, the same on every
device of yours. A todo is open or done (`done_at`); deleting one removes it, history too.

Nothing is copied from day to day. A day's list is a query: what was open at its end (made by then and not done
by then) and what was done in it, so yesterday's unfinished ones are simply still open today. Days are yours:
each read about a day takes an IANA zone, and its midnight is worked out there.

Order is `position`, lowest first: a new one goes after the last, and a move puts it halfway between its new
neighbours (all of them numbered again in one statement when the gap is too small to halve). Each change is a
`today.updated` for your apps (pg.SCHEMA's trigger on todos)."""

from __future__ import annotations

import bisect
from datetime import date, datetime, time, timedelta
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

from . import db

MOST_TEXT = 500             # characters in a todo
MOST_LINK = 2000
LINKS = ("messageboard://", "pointman://", "https://")
CLOSEST = 1e-6              # the smallest gap halved before they're numbered again


class Refused(Exception):
    """Why not: an HTTP status and words."""

    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status, self.message = status, message


def zone(tz: str) -> ZoneInfo:
    """An IANA zone (Europe/London), or 422."""
    try:
        if not tz or len(tz) > 64:
            raise ValueError(tz)
        return ZoneInfo(tz)
    except (ZoneInfoNotFoundError, ValueError, KeyError):
        raise Refused(422, f"tz: {tz!r} isn't a time zone; an IANA one, like Europe/London") from None


def day_of(value: str | None, z: ZoneInfo) -> date:
    """`YYYY-MM-DD`, or today where you are."""
    if value is None:
        return datetime.now(z).date()
    try:
        return date.fromisoformat(value)
    except ValueError:
        raise Refused(422, f"day: {value!r} isn't a day, like 2026-10-12") from None


def midnight(day: date, z: ZoneInfo) -> float:
    """When `day` starts where you are."""
    return datetime.combine(day, time(), tzinfo=z).timestamp()


def text_of(value: str) -> str:
    text = (value or "").strip()
    if not text or len(text) > MOST_TEXT or "\n" in text or "\r" in text:
        raise Refused(422, f"text: one line of 1 to {MOST_TEXT} characters")
    return text


def link_of(value: str | None) -> str | None:
    if value is None or value == "":
        return None
    if len(value) > MOST_LINK or not value.startswith(LINKS) or any(c.isspace() for c in value):
        raise Refused(422, "link: a messageboard:// link (a thread, post or task) or an https:// one")
    return value


def mine(conn, member_id: int, todo_id: int):
    row = conn.execute("SELECT * FROM todos WHERE id = ? AND member_id = ?", (todo_id, member_id)).fetchone()
    if row is None:
        raise Refused(404, "no such todo of yours")
    return row


def of_day(conn, member_id: int, day: date, z: ZoneInfo) -> tuple[list, list]:
    """(open, done) on `day`: those open at its end, then those done in it, each in their order. Today, that's
    every open one, whenever it was made, and those done today."""
    start, end = midnight(day, z), midnight(day + timedelta(days=1), z)
    rows = conn.execute("""SELECT * FROM todos WHERE member_id = ? AND created_at < ?
                           AND (done_at IS NULL OR done_at >= ?) ORDER BY position, id""",
                        (member_id, end, start)).fetchall()
    return ([r for r in rows if r["done_at"] is None or r["done_at"] >= end],
            [r for r in rows if r["done_at"] is not None and r["done_at"] < end])


def days(conn, member_id: int, z: ZoneInfo, before: date | None, limit: int) -> list[tuple[date, int, int]]:
    """(day, done, open) for the days before `before` (today's too, without it), newest first, leaving out days
    with nothing done and nothing open: the history's day picker."""
    rows = conn.execute("SELECT created_at, done_at FROM todos WHERE member_id = ?", (member_id,)).fetchall()
    if not rows:
        return []
    made = sorted(r["created_at"] for r in rows)
    done = sorted(r["done_at"] for r in rows if r["done_at"] is not None)
    first = datetime.fromtimestamp(made[0], z).date()
    today = datetime.now(z).date()
    day = min(before - timedelta(days=1), today) if before else today
    out = []
    while day >= first and len(out) < limit:
        start, end = midnight(day, z), midnight(day + timedelta(days=1), z)
        finished = bisect.bisect_left(done, end) - bisect.bisect_left(done, start)
        still = bisect.bisect_left(made, end) - bisect.bisect_left(done, end)       # made by its end, not done by it
        if finished or still:
            out.append((day, finished, still))
        day -= timedelta(days=1)
    return out


def _numbered(conn, member_id: int) -> list[tuple[int, float]]:
    return [(r["id"], r["position"]) for r in conn.execute(
        "SELECT id, position FROM todos WHERE member_id = ? ORDER BY position, id", (member_id,))]


def _place(conn, member_id: int, *, before: int | None = None, after: int | None = None,
           moving: int | None = None) -> float:
    """The position for one put before or after another of yours (else after the last), `moving` itself aside."""
    for _ in range(2):
        rows = [(i, p) for i, p in _numbered(conn, member_id) if i != moving]
        anchor = before if before is not None else after
        if anchor is None:
            return rows[-1][1] + 1 if rows else 1.0
        ids = [i for i, _ in rows]
        if anchor not in ids:
            which = "before" if before is not None else "after"
            raise Refused(422, f"{which}: not another of your todos")
        k = ids.index(anchor)
        if after is not None:
            lo = rows[k][1]
            hi = rows[k + 1][1] if k + 1 < len(rows) else lo + 2
        else:
            hi = rows[k][1]
            lo = rows[k - 1][1] if k > 0 else hi - 2
        if hi - lo > CLOSEST:
            return (lo + hi) / 2
        # halved too often: 1, 2, 3, … in their order (one statement, so one today.updated), then again
        conn.execute("""UPDATE todos t SET position = r.n FROM (
                            SELECT id, row_number() OVER (ORDER BY position, id) AS n FROM todos WHERE member_id = ?
                        ) r WHERE t.id = r.id""", (member_id,))
    raise Refused(422, "couldn't place it: try again")


def add(conn, member_id: int, text: str, link: str | None = None, after: int | None = None):
    text, link = text_of(text), link_of(link)
    with db.transaction(conn):
        position = _place(conn, member_id, after=after)
        row = conn.execute("""INSERT INTO todos (member_id, text, link, position, created_at)
                              VALUES (?, ?, ?, ?, ?) RETURNING *""",
                           (member_id, text, link, position, db.now())).fetchone()
    return row


def change(conn, member_id: int, todo_id: int, changes: dict):
    """Change what's in `changes`: text, link (None clears it), done (True ticks it, keeping when it was first
    ticked; False unticks it), and before or after another of yours (where it goes)."""
    if changes.get("before") is not None and changes.get("after") is not None:
        raise Refused(422, "before or after, not both")
    sets, args = [], []
    if "text" in changes:
        sets.append("text = ?")
        args.append(text_of(changes["text"]))
    if "link" in changes:
        sets.append("link = ?")
        args.append(link_of(changes["link"]))
    with db.transaction(conn):
        row = mine(conn, member_id, todo_id)
        if changes.get("done") is not None:
            sets.append("done_at = ?")
            args.append((row["done_at"] or db.now()) if changes["done"] else None)
        if changes.get("before") is not None or changes.get("after") is not None:
            if todo_id in (changes.get("before"), changes.get("after")):
                raise Refused(422, "a todo moves before or after another, not itself")
            sets.append("position = ?")
            args.append(_place(conn, member_id, before=changes.get("before"), after=changes.get("after"),
                               moving=todo_id))
        if sets:
            row = conn.execute(f"UPDATE todos SET {', '.join(sets)} WHERE id = ? RETURNING *",
                               (*args, todo_id)).fetchone()
    return row


def delete(conn, member_id: int, todo_id: int) -> None:
    with db.transaction(conn):
        mine(conn, member_id, todo_id)
        conn.execute("DELETE FROM todos WHERE id = ?", (todo_id,))
