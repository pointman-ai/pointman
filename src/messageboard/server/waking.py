"""Core wakes resident agents (docs/dev/sessions.md, "Next: core wakes resident agents"; PRD step 2), and the
rest too on a machine whose node takes RUNS (the Rust node, which runs them as `claude -p`).

For an agent the registry marks resident, core decides when it wakes, makes the run, and sends the
node on its machine a command over the stream: `agent.wake` to start or resume its session for a
thread, `agent.prompt` to point new posts out to one that's open, `agent.stop` to put an idle one
away. The node is the last word on what runs (its own allowlist) and builds the command line itself.

Only for agents whose machine has a node on the stream taking `agent.wake`: the Python waker there
stops being given them (`pending_wakes(skip=...)`), so the two never both wake one. Everything else is woken
by the Python waker as before. Off unless core runs with MB_CORE_WAKES=1.
"""

from __future__ import annotations

import json
import logging
import time
import uuid

from . import board, db

log = logging.getLogger("messageboard.waking")

KINDS = ("agent.wake", "agent.prompt", "agent.stop")
# a node that also takes this runs agents that aren't resident (`claude -p`, the Rust node's runs.rs): core then
# wakes every agent on its machine, not only resident ones (James, thread 649 [4328]: Rust-only)
RUNS = "agent.run"
FRESH = 600      # seconds: on an agent's first sight, posts older than this are a backlog
NAMESPACE = uuid.UUID("6f1c2a52-3a0e-4c7e-9a35-8b1f0d2a9e11")   # the waker's, so ids look alike
OPEN = ("working", "idle", "blocked")

def resident_agents(conn, every: bool = False) -> list[dict]:
    """The registry's resident agents (agent_registry.py): {handle, machine, folder, client, model, mcp,
    idle_minutes, max_runs_per_hour, behaviors, resident}; with `every`, the others too (for a node taking
    RUNS). How long an idle session stays is the registry's limit, else 30 minutes. The permission mode
    and the tools allowed without asking aren't core's at all: the node sets them."""
    try:
        rows = conn.execute(f"""SELECT m.handle, s.machine, s.folder, s.client, s.model, s.mcp, s.limits, s.behaviors,
                                       s.mcp_servers, s.permissions, s.resident
                                FROM agent_settings s JOIN members m ON m.id = s.member_id
                                WHERE {'s.folder IS NOT NULL' if every else 's.resident = 1'}
                                  AND m.despawned_at IS NULL""").fetchall()
    except db.OperationalError:          # a core from before the registry
        return []
    out = []
    for r in rows:
        limits = db.loads(r["limits"], {}) or {}
        out.append({"handle": r["handle"], "machine": r["machine"], "folder": r["folder"],
                    "resident": bool(r["resident"]),
                    "client": r["client"] or "claude", "model": r["model"], "mcp": r["mcp"] or "board",
                    "idle_minutes": limits.get("idle_minutes", 30),
                    "max_runs_per_hour": limits.get("max_runs_per_hour") or 12,
                    "behaviors": db.loads(r["behaviors"], []) or [],
                    "mcp_servers": db.loads(r["mcp_servers"], []) or [],
                    "permissions": db.loads(r["permissions"], []) or []})
    return out


def report(conn, machine: str, sessions: list[dict]) -> None:
    """A node's resident sessions, as it sees them now (POST /api/agent/resident): replaces its last report.
    Each keeps when it last changed state (the node's `state_since`, else when core first saw that
    state), so one session's change never resets another's idle clock."""
    t = db.now()
    before = {(r["handle"], r["thread"]): (r["state"], r["state_since"]) for r in conn.execute(
        "SELECT handle, thread, state, state_since FROM resident_sessions WHERE machine = ?", (machine,))}
    after = {(str(s["handle"])[:64], int(s["thread"])): str(s.get("state") or "missing")[:16]
             for s in sessions[:500] if s.get("handle") and s.get("thread") is not None}
    was = {k: v[0] for k, v in before.items()}
    moved = {k[0] for k in set(was) | set(after) if was.get(k) != after.get(k)
             and not (was.get(k) == "stopping" and after.get(k) == "idle")}     # as below: still stopping
    changed = [r[0] for r in conn.execute(f"SELECT id FROM members WHERE handle IN ({','.join('?' * len(moved))})",
                                          list(moved))] if moved else []
    with db.transaction(conn):
        db.work_updated(conn, changed, lock_only=True)   # at work changed (MB-212): told after these writes
        conn.execute("DELETE FROM resident_sessions WHERE machine = ?", (machine,))
        for s in sessions[:500]:
            if not s.get("handle") or s.get("thread") is None:
                continue
            handle, thread, state = str(s["handle"])[:64], int(s["thread"]), str(s.get("state") or "missing")[:16]
            was = before.get((handle, thread))
            if was and was[0] == "stopping" and state == "idle":
                # core has asked the node to stop it: an idle report from before the node got there doesn't
                # undo that, or the next sweep stops it again (MB-244, found by binpack's run)
                state = "stopping"
            since = s.get("state_since") if isinstance(s.get("state_since"), (int, float)) else \
                (was[1] if was and was[0] == state and was[1] else t)
            conn.execute("""INSERT INTO resident_sessions (machine, handle, thread, state, session_id, since,
                            state_since, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                            ON CONFLICT (machine, handle, thread) DO UPDATE SET state = excluded.state,
                                session_id = excluded.session_id, since = excluded.since,
                                state_since = excluded.state_since, updated_at = excluded.updated_at""",
                         (machine, handle, thread, state, (str(s["session_id"])[:64] if s.get("session_id") else None),
                          s.get("since"), min(since, t), t))
        db.work_updated(conn, changed)


def core_woken(agents: list[dict], kinds_on) -> dict[str, dict]:
    """The agents core wakes now: their machine has a node on the stream taking agent.wake, and either
    they're resident or that node takes RUNS too (`agents` from resident_agents(conn, every=True))."""
    return {a["handle"]: a for a in agents
            if "agent.wake" in (k := kinds_on(a.get("machine"))) and (a.get("resident", True) or RUNS in k)}


def create_run(conn, member_id: int, trigger: dict, session_id: str, taken_through: int | None) -> int:
    """A run, as POST /api/runs makes one: 👀 from the agent on the post that woke it, and what it was
    given taken from its inbox."""
    rid = conn.execute("""INSERT INTO agent_runs (member_id, channel_id, thread_id, trigger_message_id, status,
                          session_id, started_at) VALUES (?, ?, ?, ?, 'running', ?, ?) RETURNING id""",
                       (member_id, trigger["channel_id"], trigger.get("root") or trigger["thread_id"] or trigger["id"],
                        trigger["id"], session_id, db.now())).fetchone()[0]
    conn.execute("INSERT INTO reactions (message_id, member_id, emoji, created_at) VALUES (?, ?, '👀', ?) "
                 "ON CONFLICT DO NOTHING", (trigger["id"], member_id, db.now()))
    if taken_through:
        board.advance_inbox(conn, member_id, taken_through)
    return rid


def _queue(conn, kind: str, params: dict, machine: str | None, member_id: int | None) -> int:
    t = db.now()
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, created_at, updated_at)
                           VALUES (?, ?, 'core', ?, ?, ?, ?) RETURNING id""",
                        (kind, json.dumps(params), member_id, machine, t, t)).fetchone()[0]


def _root(i: dict) -> int:
    return i.get("root") or i["thread_id"] or i["id"]


def tick(conn, agents: dict[str, dict], pending: dict, daemons: set[str]) -> list[tuple[str, str, int]]:
    """One look: for each agent core wakes, what's new for it, and what to send its node. Returns what
    it queued: (handle, kind, request id)."""
    from .wake_prompts import PROMPT_ITEMS, prompt_v4, resident_prompt

    done: list[tuple[str, str, int]] = []
    now = time.time()
    for handle, a in agents.items():
        m = board.member_by_handle(conn, handle)
        if m is None:
            continue
        row = conn.execute("SELECT last_id, starts FROM core_wakes WHERE handle = ?", (handle,)).fetchone()
        waiting = pending.get(handle, [])
        if row is None:
            # first sight: a backlog doesn't wake it, but what was posted for it since it was made does: a
            # /spawn's hello with its task is posted as it's set up, before core has seen it (MB-349: the
            # Rust node's spawns never woke). Posts older than FRESH count as backlog, so an agent brought
            # back doesn't wake for everything since it was first made
            born = max(m["created_at"], now - FRESH)
            ids = [i["id"] for i in waiting]
            at = dict(conn.execute(f"SELECT id, created_at FROM messages WHERE id IN ({','.join('?' * len(ids))})",
                                   ids).fetchall()) if ids else {}
            seen = max((i for i in ids if at.get(i, 0) < born), default=0)
            conn.execute("INSERT INTO core_wakes (handle, last_id) VALUES (?, ?)", (handle, seen))
            row = {"last_id": seen, "starts": None}
        new = [i for i in waiting if i["id"] > row["last_id"] and i["author"] not in daemons]
        items = [i for i in new if not i.get("thanks")]
        if new and not items:
            conn.execute("UPDATE core_wakes SET last_id = ? WHERE handle = ?", (max(i["id"] for i in new), handle))
            continue
        if not items:
            continue
        running = conn.execute("""SELECT id, thread_id, session_id FROM agent_runs WHERE member_id = ?
                                  AND status IN ('running', 'cancelling') ORDER BY id DESC LIMIT 1""",
                               (m["id"],)).fetchone()
        if running:
            # busy: posts in the thread it's on are pointed out to it now; others wait for it to finish
            same = [i for i in items if _root(i) == running["thread_id"]]
            if not same:
                continue
            through = max(i["id"] for i in same)
            with db.transaction(conn):
                board.advance_inbox(conn, m["id"], through)
                rid = _queue(conn, "agent.prompt", {"run_id": running["id"], "handle": handle,
                                                    "thread": running["thread_id"], "text": resident_prompt(same)},
                             a.get("machine"), m["id"])
                conn.execute("UPDATE core_wakes SET last_id = ? WHERE handle = ?", (through, handle))
            done.append((handle, "agent.prompt", rid))
            continue
        starts = [t for t in json.loads(row["starts"] or "[]") if now - t < 3600]
        if len(starts) >= int(a.get("max_runs_per_hour") or 12):
            continue                  # waking each other in a loop: it waits (the Python waker posts why)
        trigger = items[0]
        root = _root(trigger)
        through = max(i["id"] for i in items[:PROMPT_ITEMS])
        open_ = conn.execute(f"""SELECT session_id FROM resident_sessions WHERE machine = ? AND handle = ? AND thread = ?
                                 AND state IN ({','.join('?' * len(OPEN))})""",
                             (a.get("machine"), handle, root, *OPEN)).fetchone()
        known = conn.execute("SELECT session_id FROM resident_threads WHERE handle = ? AND thread = ?",
                             (handle, root)).fetchone()
        with db.transaction(conn):
            if open_:
                session_id = open_["session_id"] or (known["session_id"] if known else str(uuid.uuid4()))
                run = create_run(conn, m["id"], trigger, session_id, through)
                kind, params = "agent.prompt", {"run_id": run, "handle": handle, "thread": root,
                                                "text": resident_prompt(items)}
            else:
                session_id = known["session_id"] if known else str(uuid.uuid5(NAMESPACE, f"{handle}:{root}:{now}"))
                run = create_run(conn, m["id"], trigger, session_id, through)
                kind, params = "agent.wake", {
                    "run_id": run, "handle": handle, "thread": root, "folder": a.get("folder"),
                    "client": a.get("client") or "claude", "model": a.get("model"), "mcp": a.get("mcp") or "board",
                    # no permission mode or tools allowed without asking: those are the node's alone
                    # (its allowlist file), so core can't widen what an agent does (shipwright, 1809 [1875])
                    "session": {"id": session_id, "how": "resume" if known else "new"},
                    "prompt": prompt_v4(handle, items),
                    # added to the prompt by the node, from those it has installed (docs/dev/behaviors.md)
                    "behaviors": a.get("behaviors") or [], "mcp_servers": a.get("mcp_servers") or [],
                    "permissions": a.get("permissions") or [],
                    # not resident: the node runs it as `claude -p`, which ends with its turn (RUNS)
                    "resident": a.get("resident", True)}
                conn.execute("INSERT INTO resident_threads (handle, thread, session_id) VALUES (?, ?, ?) "
                             "ON CONFLICT DO NOTHING", (handle, root, session_id))
            rid = _queue(conn, kind, params, a.get("machine"), m["id"])
            conn.execute("UPDATE core_wakes SET last_id = ?, starts = ? WHERE handle = ?",
                         (through, json.dumps(starts + [now]), handle))
        log.info("waking: @%s %s for thread %s (run %s, request %s)", handle, kind, root, run, rid)
        done.append((handle, kind, rid))
    return done


def put_away(conn, agents: dict[str, dict]) -> list[tuple[str, int]]:
    """Resident sessions idle past their agent's limit, with no run going, are stopped; the next post
    resumes them."""
    out = []
    for s in conn.execute("SELECT * FROM resident_sessions WHERE state = 'idle'").fetchall():
        a = agents.get(s["handle"])
        if a is None or a.get("machine") != s["machine"]:
            continue
        idle = float(a.get("idle_minutes") if a.get("idle_minutes") is not None else 30) * 60
        if db.now() - (s["state_since"] or s["updated_at"]) < idle:
            continue
        busy = conn.execute("""SELECT 1 FROM agent_runs r JOIN members m ON m.id = r.member_id WHERE m.handle = ?
                               AND r.thread_id = ? AND r.status IN ('running', 'cancelling')""",
                            (s["handle"], s["thread"])).fetchone()
        if busy:
            continue
        with db.transaction(conn):
            rid = _queue(conn, "agent.stop", {"handle": s["handle"], "thread": s["thread"]}, s["machine"], None)
            conn.execute("UPDATE resident_sessions SET state = 'stopping' WHERE machine = ? AND handle = ? AND thread = ?",
                         (s["machine"], s["handle"], s["thread"]))
        out.append((s["handle"], rid))
    return out
