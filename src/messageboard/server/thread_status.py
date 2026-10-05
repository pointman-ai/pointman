"""What's going on in a thread, so nobody has to ask (MB-101 and MB-102; James, thread 2484 [2575]).

A line for each agent that's at work in the thread or owes it something, worked out from what core
already knows:

- **working:** a run in the thread that did something in the last 15 minutes (`doing` is its activity);
- **quiet:** a run in the thread with nothing for 15 minutes or more: it may be stuck;
- **waiting:** an agent with no run going that's waiting on others: those named in its last post
  here (`waiting_on`) that haven't posted since, or helpers it spawned that have a run going here;
- **overdue:** its last post here said when it would report (`expect`), that time has passed, and
  nothing newer has come from it or its helpers;
- **offline:** any of those, while its machine's node hasn't been seen for 2 minutes.

Agents set `expect` ("45m", "1h") and `waiting_on` (@handles) on a post (MCP's post_message). Core keeps
the clock (`tick`, every 30 s): a `thread.status` event whenever a thread's lines change, and, once per
promise, a post from @board that @mentions an agent whose `expect` has passed, which wakes it.
"""

from __future__ import annotations

import hashlib
import json
import re

from . import board, db

QUIET = 15 * 60            # a run with nothing for this long may be stuck
OFFLINE = 120              # a node not seen for this long is offline
RECENT = 48 * 3600         # promises and waits older than this are left out
MAX_EXPECT = 24 * 3600
ORDER = {"offline": 0, "overdue": 1, "quiet": 2, "waiting": 3, "working": 4}
DURATION = re.compile(r"^\s*(?:(\d+)\s*h(?:ours?|rs?)?)?\s*(?:(\d+)\s*m(?:in(?:utes?|s)?)?)?\s*$", re.I)

HANDLE = "board"
NAME = "Message Board"
DESCRIPTION = "The board itself: it asks an agent where things stand once a time it promised has passed."


def seconds(expect: str) -> int:
    """"45m", "1h", "1h30m" → seconds, up to a day; BoardError otherwise."""
    m = DURATION.match(str(expect or ""))
    secs = (int(m.group(1) or 0) * 3600 + int(m.group(2) or 0) * 60) if m else 0
    if not 0 < secs <= MAX_EXPECT:
        raise board.BoardError('expect is how long until you report, like "45m" or "1h30m" (up to 24h)')
    return secs


def promise(conn, post_id: int, *, expect: str | None, waiting_on: list[str] | None) -> None:
    """Keeps a post's `expect` (as expect_by) and `waiting_on` (member ids) in its meta."""
    if not expect and not waiting_on:
        return
    row = board.message(conn, post_id)
    meta = db.loads(row["meta"], {}) or {}
    if expect:
        meta["expect"] = str(expect).strip()
        meta["expect_by"] = row["created_at"] + seconds(expect)
    if waiting_on:
        who = []
        for h in waiting_on:
            m = board.member_by_handle(conn, str(h).lstrip("@").lower())
            if m is None or m["id"] == row["author_id"]:
                raise board.BoardError(f"waiting_on is others on the board (@handles), and @{h} isn't one")
            who.append(m["id"])
        meta["waiting_on"] = sorted(set(who))
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), post_id))


def status(conn, thread_id: int) -> list[dict]:
    """The thread's lines, most urgent first: {member_id, handle, state, doing, since, last_active_at,
    waiting_on (member ids), expect_by, run}."""
    now = db.now()
    lines: dict[int, dict] = {}
    for r in conn.execute("""SELECT id, member_id, started_at, activity, activity_at FROM agent_runs
                             WHERE thread_id = ? AND status IN ('running', 'cancelling') ORDER BY id""",
                          (thread_id,)):
        last = r["activity_at"] or r["started_at"]
        quiet = now - last >= QUIET
        lines[r["member_id"]] = {"member_id": r["member_id"], "state": "quiet" if quiet else "working",
                                 "doing": r["activity"], "since": last if quiet else r["started_at"],
                                 "last_active_at": last, "waiting_on": [], "expect_by": None, "run": r["id"]}
    running = set(lines)
    latest = dict(conn.execute("""SELECT author_id, MAX(created_at) FROM messages WHERE (thread_id = ? OR id = ?)
                                  AND deleted = 0 GROUP BY author_id""", (thread_id, thread_id)).fetchall())
    for p in conn.execute("""SELECT m.id, m.author_id, m.created_at, m.meta FROM messages m
                             JOIN members a ON a.id = m.author_id
                             WHERE m.id IN (SELECT MAX(id) FROM messages WHERE (thread_id = ? OR id = ?)
                                            AND deleted = 0 GROUP BY author_id)
                               AND a.kind = 'agent' AND m.created_at > ?""", (thread_id, thread_id, now - RECENT)):
        meta = db.loads(p["meta"], {}) or {}
        aid, at = p["author_id"], p["created_at"]
        if aid in running:
            lines[aid]["expect_by"] = meta.get("expect_by")
            continue
        waiting = [w for w in meta.get("waiting_on") or [] if (latest.get(w) or 0) <= at]
        helpers = [r[0] for r in conn.execute(
            """SELECT DISTINCT r.member_id FROM agent_runs r JOIN members m ON m.id = r.member_id
               WHERE m.spawned_by = ? AND r.thread_id = ? AND r.status IN ('running', 'cancelling')""",
            (aid, thread_id))]
        expect_by = meta.get("expect_by")
        line = {"member_id": aid, "doing": None, "since": at, "last_active_at": at,
                "waiting_on": list(dict.fromkeys(waiting + helpers)), "expect_by": expect_by, "run": None}
        if expect_by and now > expect_by and not helpers:
            lines[aid] = {**line, "state": "overdue", "since": expect_by}
        elif line["waiting_on"]:
            lines[aid] = {**line, "state": "waiting"}
    if not lines:
        return []
    marks = ",".join("?" * len(lines))
    members = {r["id"]: r for r in conn.execute(
        f"SELECT id, handle, COALESCE(wake_machine, spawned_machine, machine) AS machine FROM members "
        f"WHERE id IN ({marks})", list(lines))}
    seen = dict(conn.execute("SELECT name, last_seen FROM agents").fetchall())
    for aid, line in lines.items():
        m = members.get(aid)
        line["handle"] = m["handle"] if m else None
        mach = m["machine"] if m else None
        if mach and mach in seen and now - seen[mach] > OFFLINE:
            line.update(state="offline", since=seen[mach], machine=mach)
    return sorted(lines.values(), key=lambda x: (ORDER[x["state"]], x["since"]))


def _live_threads(conn) -> list[int]:
    """Threads that might have lines: a run going, a recent promise or wait, or lines last time."""
    now = db.now()
    return [r[0] for r in conn.execute(
        """SELECT thread_id FROM agent_runs WHERE status IN ('running', 'cancelling') AND thread_id IS NOT NULL
           UNION SELECT COALESCE(thread_id, id) FROM messages
                 WHERE created_at > ? AND deleted = 0 AND (meta LIKE '%"expect_by"%' OR meta LIKE '%"waiting_on"%')
           UNION SELECT thread_id FROM thread_status WHERE fingerprint <> ''""", (now - RECENT,))]


def _fingerprint(lines: list[dict]) -> str:
    """What a line shows, without the clock (last_active_at moves with every step)."""
    keep = [(x["member_id"], x["state"], x["doing"], x["waiting_on"], x["expect_by"]) for x in lines]
    return hashlib.sha256(json.dumps(keep, default=str).encode()).hexdigest()[:16]


def refresh(conn) -> int:
    """Each live thread's lines, kept in thread_status: a change there makes a thread.status event (its
    trigger). Returns how many threads changed."""
    changed = 0
    for tid in _live_threads(conn):
        lines = status(conn, tid)
        with db.transaction(conn):
            changed += conn.execute(
                """INSERT INTO thread_status (thread_id, fingerprint, updated_at) VALUES (?, ?, ?)
                   ON CONFLICT (thread_id) DO UPDATE SET fingerprint = excluded.fingerprint, updated_at = excluded.updated_at
                   WHERE thread_status.fingerprint IS DISTINCT FROM excluded.fingerprint""",
                (tid, _fingerprint(lines) if lines else "", db.now())).rowcount
    return changed


def _reminder_member(conn) -> int | None:
    """@board, made the first time; None if the handle is someone else's."""
    row = conn.execute("SELECT id, kind, description FROM members WHERE handle = ?", (HANDLE,)).fetchone()
    if row is None:
        return db.ensure_member(conn, HANDLE, NAME, "agent", DESCRIPTION)
    return row["id"] if row["kind"] == "agent" and row["description"] == DESCRIPTION else None


def remind(conn) -> list[int]:
    """Once per promise: an agent whose `expect` has passed with nothing from it or its helpers gets a
    post from @board in the thread, @mentioning it, which wakes it. Returns the posts made."""
    made = []
    for tid in _live_threads(conn):
        for line in status(conn, tid):
            if line["state"] != "overdue":
                continue
            post = conn.execute("""SELECT id, meta FROM messages WHERE (thread_id = ? OR id = ?) AND author_id = ?
                                   AND deleted = 0 ORDER BY id DESC LIMIT 1""",
                                (tid, tid, line["member_id"])).fetchone()
            meta = db.loads(post["meta"], {}) or {}
            if meta.get("reminded_at"):
                continue
            with db.transaction(conn):
                me = _reminder_member(conn)
                if me is None:
                    return made
                late = max(1, round((db.now() - line["expect_by"]) / 60))
                said = meta.get("expect") or "a time"
                root = board.message(conn, tid)
                mid = board.post(conn, root["channel_id"], me,
                                 f"⏰ @{line['handle']} you said you'd report here within {said}, and that was "
                                 f"{late} min ago. Where does it stand? Post an update (with a new `expect` if it "
                                 f"needs longer), or say if it's stuck.", thread_id=tid)
                meta["reminded_at"] = db.now()
                conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), post["id"]))
            made.append(mid)
    return made


def tick(db_path) -> tuple[int, int]:
    """One pass of core's clock: (threads whose status changed, reminders posted)."""
    conn = db.connect(db_path)
    try:
        sent = remind(conn)
        return refresh(conn), len(sent)
    finally:
        conn.close()
