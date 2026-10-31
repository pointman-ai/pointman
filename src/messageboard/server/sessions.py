"""Agent sessions as board members, with no setup.

Every Claude Code session already has a name (its folder and a short suffix, e.g.
message-board-56) in its machine's session registry (~/.claude/sessions), and every MCP call
it makes carries a unique tool-use id (_meta "claudecode/toolUseId") that also lands in its
transcript within ~150 ms. The Mac agent reports the registry and answers "which session
made this call?"; a session that uses the board becomes a member named after it, so people
can @mention that session and nobody else. Its parent is the member whose token it uses
(@claude, @scene, ...), and a plain @claude still starts a fresh session.

With MB_NODE_SESSIONS_ONLY (MB-418, #pm-agents thread 8162), only sessions a node started are taken
(node_started), and none is named automatically: one outside the node is moved in with `pointman agents
move`, under its agent's name.
"""

from __future__ import annotations

import json
import re
import time

from . import audit, db, names, settings

HANDLE_CHARS = re.compile(r"[^a-z0-9_-]+")
OPEN = ("busy", "idle", "shell", "open", "waiting")
NOT_FROM_NODE = ("This session wasn't started by a Pointman node, so the board doesn't take it: end it, then "
                 "run `pointman agents move {name}` on its machine to bring it in.")


def node_only() -> bool:
    """MB_NODE_SESSIONS_ONLY: off until the agents outside the node are moved in (James says when)."""
    return settings.on("NODE_SESSIONS_ONLY")


def node_started(conn, session_id: str | None) -> bool:
    """A session a node started: one its node reports as an agent's resident session (waking.report), or one
    core started an agent's run in."""
    return bool(session_id) and conn.execute(
        """SELECT 1 FROM resident_sessions WHERE session_id = ?
           UNION ALL SELECT 1 FROM agent_runs WHERE session_id = ? LIMIT 1""",
        (session_id, session_id)).fetchone() is not None


async def started_by_node(conn, changes, session_id: str | None, wait: float) -> bool:
    """node_started, waiting up to `wait` seconds for its node to say so: `pointman agents move` resumes a
    session that can call the board before its node's next resident report."""
    if not session_id:
        return False
    deadline = time.monotonic() + wait
    while True:
        seen = changes.version
        if node_started(conn, session_id):
            return True
        left = deadline - time.monotonic()
        if left <= 0 or changes.closing:
            return False
        await changes.wait(seen, min(left, 0.5))


def not_from_node(conn, session_id: str | None) -> str:
    """Why the board doesn't take a session, and how to bring it in: under its member's handle when it has one
    (it isn't looked up: a session that sent none is `<name>`)."""
    row = conn.execute("SELECT handle FROM members WHERE session_id = ?", (session_id,)).fetchone() \
        if session_id else None
    return NOT_FROM_NODE.format(name=row["handle"] if row else "<name>")


def clean_machine(name: str | None) -> str | None:
    """A computer's name as a client sends it (X-MB-Machine), fit to show beside a post's author."""
    name = " ".join((name or "").split())[:32]
    return name or None


# a machine's (and its node's) name from now on: letters, digits, - and _, so `--node` never needs quotes
# (James, thread 2255 [3306]); names from before keep working until they're renamed
MACHINE_NAME = re.compile(r"[A-Za-z0-9_-]{1,32}")


def rename_machine(conn, old: str, new: str) -> int:
    """Call a computer something else everywhere (e.g. "M4 Max MacBook Pro 128GB RAM" -> "mac-m4"): its one row of
    machines, as every table keeps it by its number (TYPES-19), and its sessions' descriptions. Its node must report
    under the new name too (agent.toml `name`), or its sessions stop updating and waking. A machine its node reported
    under the new name first, its key not approved yet, gives way: what's its becomes this one's (_merge_machine).
    Returns the sessions renamed."""
    new = clean_machine(new)
    if not new or not MACHINE_NAME.fullmatch(new):
        raise ValueError("a machine's name is letters, digits, - and _ (up to 32), like mac-m4")
    if names.id_shaped(new):
        raise ValueError(f"a machine's name can't look like an id ({new}): call it something like mac-m4")
    taken = conn.execute("SELECT approved_key FROM machine_keys WHERE machine_id = ?",
                         (names.machine_number(conn, new, make=False),)).fetchone()
    if taken is not None and taken["approved_key"]:
        raise ValueError(f"there's already a machine called {new}, with a key for secrets")
    with db.transaction(conn):
        number = names.machine_number(conn, old, make=False)
        if number is None:
            return 0
        n = conn.execute("UPDATE members SET description = REPLACE(description, ?, ?) WHERE machine_id = ?",
                         (f" on {old}", f" on {new}", number)).rowcount
        # what its node reports, it reports again under the new name
        conn.execute("DELETE FROM node_health WHERE machine_id = ?", (number,))
        there = names.machine_number(conn, new, make=False)
        if there is not None and there != number:
            _merge_machine(conn, number, there)
        conn.execute("UPDATE machines SET name = ? WHERE id = ?", (new, number))
    return n


def _merge_machine(conn, into: int, gone: int) -> None:
    """Machine `gone`'s rows become `into`'s, in every column that references machines (pg_constraint finds them,
    whoever's table), and then it goes. A row that would share a key with one of `into`'s (a primary key or a unique
    index) gives way: it's what a node reported under the new name before the rename."""
    import psycopg

    # usage holds a bucket's totals (session, quarter hour, model), each report replacing the last (usage.record): a
    # bucket under both names is one bucket reported twice, so the later report stays, never the two summed
    conn.execute("""DELETE FROM usage x USING usage y
                    WHERE x.session_id = y.session_id AND x.hour = y.hour AND x.model = y.model
                      AND ((x.machine_id = ? AND y.machine_id = ? AND x.updated_at < y.updated_at)
                           OR (x.machine_id = ? AND y.machine_id = ? AND x.updated_at <= y.updated_at))""",
                 (into, gone, gone, into))
    refs = conn.execute("""SELECT con.conrelid::regclass::text, a.attname FROM pg_constraint con
                           JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = con.conkey[1]
                           WHERE con.contype = 'f' AND con.confrelid = 'machines'::regclass
                           ORDER BY 1, 2""").fetchall()
    for table, col in refs:
        conn.execute("SAVEPOINT merge_machine")
        try:
            conn.execute(f'UPDATE {table} SET "{col}" = ? WHERE "{col}" = ?', (into, gone))
        except psycopg.errors.UniqueViolation:
            conn.execute("ROLLBACK TO SAVEPOINT merge_machine")
            for (row,) in conn.execute(f'SELECT ctid FROM {table} WHERE "{col}" = ?', (gone,)).fetchall():
                conn.execute("SAVEPOINT merge_row")
                try:
                    conn.execute(f'UPDATE {table} SET "{col}" = ? WHERE ctid = CAST(? AS tid)', (into, str(row)))
                except psycopg.errors.UniqueViolation:
                    conn.execute("ROLLBACK TO SAVEPOINT merge_row")
                    conn.execute(f"DELETE FROM {table} WHERE ctid = CAST(? AS tid)", (str(row),))
                conn.execute("RELEASE SAVEPOINT merge_row")
        conn.execute("RELEASE SAVEPOINT merge_machine")
    conn.execute("DELETE FROM machines WHERE id = ?", (gone,))


def handle_for(conn, name: str, session_id: str) -> str:
    """A free handle from the session's own name."""
    base = HANDLE_CHARS.sub("-", (name or "").lower()).strip("-")[:40] or f"session-{session_id[:6]}"
    if names.id_shaped(base):       # a session called mem_5 is @mem-5: no handle reads as an id (TYPES-19)
        base = base.replace("_", "-")
    handle, n = base, 2
    while (row := conn.execute("SELECT session_id FROM members WHERE handle = ?", (handle,)).fetchone()) \
            and row["session_id"] != session_id:
        handle, n = f"{base}-{n}", n + 1
    return handle


HANDLE = re.compile(r"[a-z0-9][a-z0-9_-]{0,63}")


def usage(s: dict) -> tuple:
    """What a reported session uses (footprint.rs), as machine_sessions keeps it: which of the node's agents
    it is, its processes' memory (MB), how many, its biggest three by name, and its scratch folder (MB, and
    whether that walk stopped short, as 1 or 0: the db layer sends a bool as a number). Anything malformed is
    left out, never refused: the report's the session list first."""
    def number(v, most: float) -> float | None:
        return float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) and 0 <= v <= most else None
    handle = s.get("handle") if isinstance(s.get("handle"), str) and HANDLE.fullmatch(s["handle"]) else None
    procs = s.get("procs") if isinstance(s.get("procs"), int) and not isinstance(s.get("procs"), bool) \
        and 0 <= s["procs"] <= 1_000_000 else None
    top = [[n[:64], number(m, 1e7)] for n, m in (t for t in s.get("top") or [] if isinstance(t, list) and len(t) == 2)
           if isinstance(n, str) and number(m, 1e7) is not None][:3] if isinstance(s.get("top"), list) else []
    return (handle, number(s.get("ram_mb"), 1e7), procs, json.dumps(top) if top else None,
            number(s.get("scratch_mb"), 1e9), int(s.get("scratch_partial") is True))


def report(conn, machine: str, sessions: list[dict]) -> None:
    """A machine's live sessions (from its registry): kept for lookups and the dashboard. Each
    one that can reach the board (the Mac sends the hash of the board token it's set up with)
    is a member, so it can be @mentioned before it has posted (not with MB_NODE_SESSIONS_ONLY: no session is
    named automatically); the others' status follows."""
    t, named = db.now(), not node_only()
    for s in sessions:
        if named and s.get("token_hash") and not is_run(conn, s) \
                and not conn.execute("SELECT 1 FROM members WHERE session_id = ?", (s["session_id"],)).fetchone():
            owner = conn.execute("SELECT member_id FROM tokens WHERE token_hash = ?", (s["token_hash"],)).fetchone()
            if owner and owner["member_id"]:
                create(conn, s["session_id"], owner["member_id"], s.get("name"), s.get("cwd"), machine,
                       s.get("status") or "open")
    with db.transaction(conn):
        live = {s["session_id"]: s for s in sessions}
        ids = list(live)
        # a session gone from the registry takes its channel with it (attach's lease ends now, not up to 80 s
        # on): a session's own member, or the agent whose one session it was (#board-eng [7940])
        mc = names.machine_number(conn, machine, make=True)
        gone = [r[0] for r in conn.execute("SELECT session_id FROM machine_sessions WHERE machine_id = ?", (mc,))
                if r[0] not in live]
        if gone:
            end_leases(conn, "(session_id = ANY(?) OR id IN (SELECT member_id FROM agent_sessions "
                             "WHERE session_id = ANY(?)))", (gone, gone))
        conn.execute("DELETE FROM machine_sessions WHERE machine_id = ?", (mc,))
        for s in sessions:
            handle, *u = usage(s)
            conn.execute("""INSERT INTO machine_sessions
                            (machine_id, session_id, name, cwd, pid, status, kind, version, started_at, seen_at,
                             member_id, ram_mb, procs, top, scratch_mb, scratch_partial)
                            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ? = 1)
                            ON CONFLICT (machine_id, session_id) DO UPDATE SET name = excluded.name,
                                cwd = excluded.cwd, pid = excluded.pid, status = excluded.status, kind = excluded.kind,
                                version = excluded.version, started_at = excluded.started_at,
                                seen_at = excluded.seen_at, member_id = excluded.member_id, ram_mb = excluded.ram_mb,
                                procs = excluded.procs, top = excluded.top, scratch_mb = excluded.scratch_mb,
                                scratch_partial = excluded.scratch_partial""",
                         (mc, s["session_id"], s.get("name"), s.get("cwd"), s.get("pid"), s.get("status"),
                          s.get("kind"), s.get("version"), s.get("started_at"), t, names.member_number(conn, handle),
                          *u))
        # only the members this report touches: its live sessions, and those not closed yet. Every session a
        # machine ever had is a member (4,653 on mac-m4 by 9 Oct), and writing each of them on every report
        # held the writer lock for seconds (optimisation sprint, thread 6216)
        number = names.machine_number(conn, machine, make=True)
        rows = conn.execute("""SELECT id, session_id, session_status FROM members WHERE session_id IS NOT NULL AND
                               machine_id = ? AND (session_status IS DISTINCT FROM 'closed' OR session_id = ANY(?))""",
                            (number, ids)).fetchall()
        # whose status changes: at work started, changed or stopped (MB-212), told after these writes
        changed = [m["id"] for m in rows
                   if ((live[m["session_id"]].get("status") or "open") if m["session_id"] in live else "closed")
                   != m["session_status"]]
        db.work_updated(conn, changed, lock_only=True)
        if ids:                 # made by its channel (attach) before this Mac reported it
            conn.execute("UPDATE members SET machine_id = ? WHERE session_id = ANY(?) AND machine_id IS NULL",
                         (number, ids))
        for m in rows:
            s = live.get(m["session_id"])
            if s:
                conn.execute("UPDATE members SET session_status = ?, session_seen = ? WHERE id = ?",
                             (s.get("status") or "open", t, m["id"]))
        # gone from the registry: closed (session_seen keeps when it was last open), in one statement
        conn.execute("""UPDATE members SET session_status = 'closed' WHERE session_id IS NOT NULL AND machine_id = ?
                        AND session_status IS DISTINCT FROM 'closed' AND NOT (session_id = ANY(?))""", (number, ids))
        db.work_updated(conn, changed)


RUN_NAME = "board @"     # how the Mac names a session it starts for a mention (wake.py: --name "board @x thread N")


def is_run(conn, s: dict) -> bool:
    """A session a machine started for an agent: a woken run, or the agent's resident session (its node
    reports it, or it's the session `pointman agents move` registered for the agent before the node resumed
    it). It speaks as that agent, so it never becomes a member of its own. (They did: 225 members like
    @board-kerning-thread-1229, which then got woken in their own right and did the agent's work twice,
    thread 649 [1660].)"""
    return (s.get("name") or "").startswith(RUN_NAME) or conn.execute(
        """SELECT 1 FROM agent_runs WHERE session_id = ? UNION ALL SELECT 1 FROM resident_sessions WHERE session_id = ?
           UNION ALL SELECT 1 FROM agent_sessions WHERE session_id = ? LIMIT 1""",
        (s["session_id"],) * 3).fetchone() is not None


def run_member(conn, session_id: str) -> int | None:
    """A session the Mac started for someone (a woken run) speaks as that member."""
    row = conn.execute("""SELECT member_id FROM agent_runs WHERE session_id = ?
                          ORDER BY id DESC LIMIT 1""", (session_id,)).fetchone()
    return row["member_id"] if row else None


def resident_member(conn, session_id: str, token_member: int) -> int | None:
    """A session a node reports as an agent's resident session speaks as that agent, when its token is the
    agent's own or its parent's (a session's member on a shared token, as spark-triage is). A session
    `pointman agents move` resumed has no run, so this is how core knows it's the agent's (MB-418)."""
    row = conn.execute("""SELECT m.id, m.parent_id FROM resident_sessions r JOIN members m ON m.id = r.member_id
                          WHERE r.session_id = ? AND m.despawned_at IS NULL ORDER BY r.updated_at DESC LIMIT 1""",
                       (session_id,)).fetchone()
    return row["id"] if row and token_member in (row["id"], row["parent_id"]) else None


def member_for(conn, session_id: str, parent_id: int, machine: str | None) -> int | None:
    """The member a session speaks as: the one it was woken for, the agent its node runs it as (resident), or
    its own (made the first time it uses the board, but not with MB_NODE_SESSIONS_ONLY). None if it belongs
    to someone else's token."""
    if (mid := run_member(conn, session_id)) is not None:
        return mid
    if (mid := resident_member(conn, session_id, parent_id)) is not None:
        return mid
    row = conn.execute("SELECT id, parent_id FROM members WHERE session_id = ?", (session_id,)).fetchone()
    if row:
        return row["id"] if row["parent_id"] == parent_id else None
    if node_only():
        return None
    s = conn.execute("""SELECT s.*, mc.name AS machine FROM machine_sessions s JOIN machines mc ON mc.id = s.machine_id
                        WHERE s.session_id = ? ORDER BY s.seen_at DESC LIMIT 1""", (session_id,)).fetchone()
    return create(conn, session_id, parent_id, s["name"] if s else None, s["cwd"] if s else None,
                  (s["machine"] if s else None) or machine, (s["status"] if s else None) or "open")


def create(conn, session_id: str, parent_id: int, name: str | None, cwd: str | None, machine: str | None,
           status: str) -> int:
    """The member for a session (made once): named after the session, under its token's member."""
    parent = conn.execute("SELECT handle, name FROM members WHERE id = ?", (parent_id,)).fetchone()
    with db.transaction(conn):
        again = conn.execute("SELECT id FROM members WHERE session_id = ?", (session_id,)).fetchone()
        if again:
            return again["id"]
        handle = handle_for(conn, name or f"{parent['handle']}-{session_id[:4]}", session_id)
        where = f" in {cwd}" if cwd else ""
        on = f" on {machine}" if machine else ""
        mid = conn.execute(
            """INSERT INTO members (handle, name, kind, description, created_at, wake, session_id, parent_id, cwd,
                                    machine_id, session_status, session_seen)
               VALUES (?, ?, 'agent', ?, ?, 1, ?, ?, ?, ?, ?, ?) RETURNING id""",
            (handle, name or handle, f"A {parent['name']} session{where}{on}", db.now(), session_id, parent_id, cwd,
             names.machine_number(conn, machine, make=True), status, db.now())).fetchone()[0]
        # a new agent, however it arrives, is in the audit (thread 649 [2270]: the @message-board-xx and
        # @project-xx agents had come from nowhere)
        audit.record(conn, parent_id, "agent.join", f"@{handle}",
                     {"how": "session", "machine": machine, "folder": cwd, "session": session_id[:8]})
        return mid


def ask(conn, tool_use_id: str, member_id: int) -> None:
    """Queue the question "which session made this call?" for the Macs."""
    t = db.now()
    conn.execute("DELETE FROM session_lookups WHERE created_at < ?", (t - 3600,))
    conn.execute("INSERT INTO session_lookups (tool_use_id, member_id, created_at) VALUES (?, ?, ?) "
                 "ON CONFLICT DO NOTHING", (tool_use_id, member_id, t))


def answer(conn, machine: str, tool_use_id: str, session_id: str | None) -> None:
    if session_id:
        conn.execute("""UPDATE session_lookups SET session_id = ?, machine_id = ?, answered_at = ?
                        WHERE tool_use_id = ? AND session_id IS NULL""",
                     (session_id, names.machine_number(conn, machine, make=True), db.now(), tool_use_id))
    else:
        conn.execute("UPDATE session_lookups SET misses = misses + 1 WHERE tool_use_id = ? AND session_id IS NULL",
                     (tool_use_id,))


def online_machines(conn) -> int:
    return conn.execute("SELECT COUNT(*) FROM agents WHERE last_seen > ?", (db.now() - 120,)).fetchone()[0]


def pending_lookups(conn) -> list[str]:
    return [r[0] for r in conn.execute("""SELECT tool_use_id FROM session_lookups WHERE session_id IS NULL
                                          AND created_at > ? ORDER BY created_at""", (db.now() - 30,))]


def looked_up(conn, tool_use_id: str) -> tuple[bool, str | None, str | None]:
    """(settled, session id, machine): settled once found, or every online Mac said no."""
    row = conn.execute(f"SELECT session_id, {names.machine_named('machine_id')}, misses FROM session_lookups "
                       "WHERE tool_use_id = ?", (tool_use_id,)).fetchone()
    if row is None:
        return True, None, None
    if row["session_id"]:
        return True, row["session_id"], row["machine"]
    return row["misses"] >= max(1, online_machines(conn)), None, None


def agents_own(conn, session_id: str, member_id: int) -> bool:
    """The session is this agent's one session (James, thread 1018 [5655]): the one core keeps for it
    (agent_sessions), or one core started a run of it in."""
    return conn.execute("SELECT 1 FROM agent_sessions WHERE member_id = ? AND session_id = ?",
                        (member_id, session_id)).fetchone() is not None \
        or run_member(conn, session_id) == member_id


def attach(conn, session_id: str, parent_id: int, name: str | None, cwd: str | None, until: float) -> int | None:
    """A session with the board's Claude Code channel (pointman-channel): its member, marked as getting
    its messages live until `until`, so nobody starts a copy of it for them. An agent's own session, on
    its own token, is the agent itself (core's waker sends it nothing meanwhile: the channel reads its
    inbox), as is its resident session on its token or its parent's; any other is a member of its own (made
    the first time, named after the session, but not with MB_NODE_SESSIONS_ONLY). None if it's another
    token's session, or has no member then."""
    if agents_own(conn, session_id, parent_id):
        conn.execute("UPDATE members SET channel_until = ? WHERE id = ?", (until, parent_id))
        return parent_id
    if (mid := resident_member(conn, session_id, parent_id)) is not None:
        conn.execute("UPDATE members SET channel_until = ? WHERE id = ?", (until, mid))
        return mid
    row = conn.execute("SELECT id, parent_id FROM members WHERE session_id = ?", (session_id,)).fetchone()
    if row is None and node_only():
        return None
    if row is None:
        s = conn.execute("""SELECT mc.name AS machine FROM machine_sessions s JOIN machines mc ON mc.id = s.machine_id
                            WHERE s.session_id = ? ORDER BY s.seen_at DESC LIMIT 1""", (session_id,)).fetchone()
        mid = create(conn, session_id, parent_id, name, cwd, s["machine"] if s else None, "open")
    elif row["parent_id"] != parent_id:
        return None
    else:
        mid = row["id"]
    conn.execute("UPDATE members SET channel_until = ? WHERE id = ?", (until, mid))
    return mid


def attached(conn, member_id: int) -> bool:
    """Its channel's still attached: not closed (detach), nor run out (attach's `until`)."""
    row = conn.execute("SELECT channel_until FROM members WHERE id = ?", (member_id,)).fetchone()
    return bool(row and row["channel_until"] and row["channel_until"] > db.now())


def detach(conn, session_id: str, parent_id: int) -> None:
    """The session's channel closed: it's woken for mentions again."""
    if agents_own(conn, session_id, parent_id):
        end_leases(conn, "id = ?", (parent_id,))
        return
    if (mid := resident_member(conn, session_id, parent_id)) is not None:
        end_leases(conn, "id = ?", (mid,))
        return
    end_leases(conn, "session_id = ? AND parent_id = ?", (session_id, parent_id))


def end_leases(conn, where: str, args: tuple) -> list[int]:
    """Channels gone (detached, or their session is): the members `where` picks aren't attached any more, and
    what their channels were offered and never confirmed goes back to core's waker now (board.channel_take),
    not OFFER_SECONDS on. Returns whose lease ended."""
    ids = [r[0] for r in conn.execute(f"UPDATE members SET channel_until = NULL WHERE channel_until IS NOT NULL "
                                      f"AND {where} RETURNING id", args)]
    if ids:     # kept, gone back: the inbox doesn't move past them until the waker delivers them
        conn.execute("UPDATE channel_offers SET back_at = ? WHERE member_id = ANY(?) AND confirmed_at IS NULL "
                     "AND back_at IS NULL", (db.now(), ids))
    return ids
