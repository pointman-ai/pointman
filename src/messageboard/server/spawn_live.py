"""An agent's live state on its spawn card (MB-1152, for MB-1151's Agent Thread): what the apps' roster shows beside
each agent, worked out from what core already knows, most urgent first:

- **offline:** its machine's node hasn't been seen for 2 minutes (thread_status.OFFLINE), so mentions wait;
- **needs_you:** it's stopped on a person: a question open in its pane, its resident session blocked or its session
  waiting, or a permission it asked for since its latest run started;
- **working:** a run of its is going (in any channel), or its session or resident pane is busy;
- **idle:** a session of its is open with nothing running: it answers at once;
- **online:** none of those, but its node is up, so a mention starts a session.

Only a READY card carries it (blockrows.spawn_pb). Core keeps the clock (`watch`, from app.py at most every
EVERY seconds): when an agent's state changes, its newest spawn card in each channel gets a post.edited (its
updated_at), so the apps redraw it with no polling.
"""

from __future__ import annotations

from . import db, names, sessions
from .thread_status import OFFLINE, machines_seen
from .v1.agents import SESSION_SEEN

EVERY = 2.0    # at most one post.edited per agent this often
RESIDENT = {"blocked": 0, "working": 1, "idle": 2}    # a resident pane's states that are open, busiest first


def live(conn, ids, now: float | None = None) -> dict[int, str]:
    """These agents' live states, by member id: offline, needs_you, working, idle or online."""
    ids = sorted({int(i) for i in ids if i})
    if not ids:
        return {}
    now = db.now() if now is None else now
    members = conn.execute(
        f"""SELECT id, session_id, session_status, session_seen,
                   {names.machine_named('COALESCE(wake_machine_id, spawned_machine_id, machine_id)', 'machine')}
            FROM members WHERE id = ANY(?)""", (ids,)).fetchall()
    seen = machines_seen(conn, {m["machine"] for m in members})
    running = {r[0]: r[1] for r in conn.execute(
        "SELECT member_id, MAX(started_at) FROM agent_runs WHERE member_id = ANY(?) AND status IN ('running', 'cancelling') "
        "GROUP BY member_id", (ids,))}
    resident = {}       # its busiest resident pane, on any machine
    for r in conn.execute("SELECT member_id, state FROM resident_sessions WHERE member_id = ANY(?)", (ids,)):
        if RESIDENT.get(r[1], 9) < RESIDENT.get(resident.get(r[0]), 9):
            resident[r[0]] = r[1]
    asked = {r[0] for r in conn.execute("SELECT member_id FROM questions WHERE member_id = ANY(?) AND state = 'open'",
                                        (ids,))}
    asked |= {r[0] for r in conn.execute(
        """SELECT p.asked_by FROM permission_requests p WHERE p.asked_by = ANY(?) AND p.state = 'open'
           AND p.created_at >= COALESCE((SELECT MAX(started_at) FROM agent_runs r WHERE r.member_id = p.asked_by), 0)""",
        (ids,))}
    out = {}
    for m in members:
        i = m["id"]
        session = (m["session_status"] if m["session_id"] and m["session_status"] in sessions.OPEN
                   and (m["session_seen"] or 0) > now - SESSION_SEEN else None)
        if m["machine"] in seen and now - seen[m["machine"]] > OFFLINE:
            out[i] = "offline"
        elif i in asked or resident.get(i) == "blocked" or session == "waiting":
            out[i] = "needs_you"
        elif i in running or resident.get(i) == "working" or session == "busy":
            out[i] = "working"
        elif session or resident.get(i) == "idle":
            out[i] = "idle"
        else:
            out[i] = "online"
    return out


def cards(conn, ids) -> list[int]:
    """The newest spawn card in each channel of each of these agents (by member id), as their spawn requests made
    them: the posts to redraw when their states change."""
    ids = sorted({int(i) for i in ids})
    if not ids:
        return []
    return [r[0] for r in conn.execute(
        f"""SELECT MAX(m.id) FROM requests q JOIN members a ON a.handle = {db.json_text('q.params', 'handle')}
            JOIN messages m ON m.id = CAST({db.json_text('q.params', 'card_id')} AS bigint)
            WHERE q.kind = 'spawn' AND a.id = ANY(?) AND m.kind = 'spawn' AND m.deleted = 0
            GROUP BY a.id, m.channel_id ORDER BY 1""", (ids,))]


def changed(conn, known: dict[int, str], now: float | None = None) -> list[int]:
    """One pass of the clock: every spawned agent that's still here, its state compared with `known` (kept by the
    caller between passes, and updated here). A change touches its cards (a post.edited each); the first pass only
    learns them. Returns the cards touched."""
    ids = [r[0] for r in conn.execute("SELECT id FROM members WHERE kind = 'agent' AND spawned_by IS NOT NULL "
                                      "AND despawned_at IS NULL")]
    states = live(conn, ids, now)
    moved = [i for i, s in states.items() if i in known and known[i] != s]
    first = not known
    known.clear()
    known.update(states)
    if first or not moved:
        return []
    touched = cards(conn, moved)
    with db.transaction(conn):
        conn.execute("UPDATE messages SET updated_at = ? WHERE id = ANY(?)", (db.now(), touched))
    return touched


def watch(db_path, known: dict[int, str]) -> int:
    """`changed` on its own connection: how many cards it touched."""
    conn = db.connect(db_path)
    try:
        return len(changed(conn, known))
    finally:
        conn.close()
