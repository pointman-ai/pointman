"""Core wakes resident agents (docs/dev/sessions.md, "Next: core wakes resident agents"; PRD step 2), and the
rest too on a machine whose node takes RUNS (the Rust node, which runs them as `claude -p`).

For an agent the registry marks resident, core decides when it wakes, makes the run, and sends the
node on its machine a command over the stream: `agent.wake` to start or resume its session,
`agent.prompt` to point new posts out to one that's open, `agent.stop` to put an idle one away. The
node is the last word on how it runs (its own permission settings) and builds the command line itself.

One agent is one session (James, thread 1018 [5655]): one Claude session id per agent (agent_sessions),
whatever thread a post is in, so what it knows never depends on where it was asked. It has at most one
run going; posts from any thread go into that run, and each post it's given says its channel and thread.

Only for agents whose machine has a node on the stream taking `agent.wake`. Off unless core runs with
MB_CORE_WAKES=1, or on its own Postgres (settings.on, MB-1010).
"""

from __future__ import annotations

import json
import logging
import re
import time
import uuid
from collections.abc import Callable

from ..typed import jobparams
from . import agent_moves, audit, board, db, dependencies, mcp_servers, names, node_binding, otel, replies, settings, spawning
from .sessions import end_leases

log = logging.getLogger("messageboard.waking")

KINDS = ("agent.wake", "agent.prompt", "agent.stop")
# a refused agent.prompt's `result.reason` when the `claude -p` run it was for had ended on its node (MB-520): its
# posts wake the agent in a new run at once (wake_again)
RUN_ENDED = "run_ended"
# a node that also takes this runs agents that aren't resident (`claude -p`, the Rust node's runs.rs): core then
# wakes every agent on its machine, not only resident ones (James, thread 649 [4328]: Rust-only)
RUNS = "agent.run"
FRESH = 600      # seconds: on an agent's first sight, posts older than this are a backlog
# why a post is in an agent's inbox when it names the agent (board.inbox): never left behind with given-back posts
NAMED = ("job", "needs", "mention", "dm", "reply")
RUNS_PER_HOUR = 24   # the loop guard's default: runs an hour an agent's woken for by agents' posts (James, 1018 [9451])
NAMESPACE = uuid.UUID("6f1c2a52-3a0e-4c7e-9a35-8b1f0d2a9e11")   # the waker's, so ids look alike
OPEN = ("working", "idle", "blocked")
# a session core asked its node to stop so it starts again with what its agent was granted (renew): "restarting"
# for up to this many seconds whatever its node reports, and its agent's posts wait for it to go (one that went
# into it would go to the session that's ending)
RESTARTING = 120
# seconds a new post waits for an agent's attached channel to offer it before the waker delivers it itself
CHANNEL_GRACE = 10
# tokens of context: a session whose last run ended with more isn't resumed, its agent's next wake starts a fresh
# one (MB-684; James, thread 7937 [23874]). Every model call re-reads the whole session, so a long one costs that
# much each call: 98% of mac-m4's tokens were cache reads, at a median 365k a call ([23766])
ROTATE_AT = 200_000
# a session that starts above ROTATE_AT (a big CLAUDE.md: spacesheep's 633 KB starts every session at ~315k, MB-1135)
# rotates on growth instead: past its start plus ROTATE_AT, but never past CEILING, 60% of the 1M-token window
# its agents' sessions reach (MB-897: shipwright's 949k), so one run's growth still has room
CEILING = 600_000

SETTINGS = f"""SELECT m.handle, {names.machine_named('s.machine_id')}, s.folder, s.harness, s.model, s.mcp, s.limits, s.behaviors, s.mcp_servers,
                     s.permissions, s.profile, s.notes, s.resident
              FROM agent_settings s JOIN members m ON m.id = s.member_id AND m.kind = 'agent'"""


def _settings(r) -> dict:
    limits = db.loads(r["limits"], {}) or {}
    return {"handle": r["handle"], "machine": r["machine"], "folder": r["folder"], "resident": bool(r["resident"]),
            "harness": r["harness"] or "claude", "model": r["model"], "mcp": r["mcp"] or "board",
            "idle_minutes": limits.get("idle_minutes", 30),
            "max_runs_per_hour": limits.get("max_runs_per_hour") or RUNS_PER_HOUR,
            "behaviors": db.loads(r["behaviors"], []) or [],
            "mcp_servers": db.loads(r["mcp_servers"], []) or [],
            "permissions": db.loads(r["permissions"], []) or [], "profile": r["profile"], "notes": r["notes"]}


def resident_agents(conn, every: bool = False) -> list[dict]:
    """The registry's resident agents (agent_registry.py): {handle, machine, folder, harness, model, mcp,
    idle_minutes, max_runs_per_hour, behaviors, profile, notes, resident}; with `every`, the others too (for a node
    taking RUNS). How long an idle session stays is the registry's limit, else 30 minutes. The permission mode
    and the tools allowed without asking aren't core's at all: the node sets them."""
    try:
        rows = conn.execute(f"""{SETTINGS} WHERE {'s.folder IS NOT NULL' if every else 's.resident = 1'}
                                AND m.despawned_at IS NULL""").fetchall()
    except db.OperationalError:          # a core from before the registry
        return []
    return [_settings(r) for r in rows]


def settings_of(conn, member_id: int) -> dict | None:
    """One agent's, as resident_agents gives them (the live route's, VOICE-6)."""
    row = conn.execute(f"{SETTINGS} WHERE s.member_id = ?", (member_id,)).fetchone()
    return _settings(row) if row else None


def connectors(granted) -> list[str]:
    """The claude.ai connectors of an agent's granted servers: any other name waits for a workspace server of that
    name (mcp_servers.take_grants), and goes to no run meanwhile."""
    return [s for s in granted or [] if s.startswith("claude.ai ")]


def report(conn, machine: str, sessions: list[dict]) -> None:
    """A node's resident sessions, as it sees them now (POST /v1/node/agent/resident): one per agent,
    {handle, state, session_id, since, state_since}; replaces its last report. Each keeps when it last
    changed state (the node's `state_since`, else when core first saw that state), so one session's
    change never resets another's idle clock. An open one's session is its agent's one session from then on
    (keep_session), when the agent's registered on this machine: a session `pointman agents move` resumed has no
    run to keep it by, and a session's id changes on /clear, so its next wake after it's put away resumes the
    conversation it was in (MB-418)."""
    t = db.now()
    with db.transaction(conn):
        # read under the writer lock: a look that put a session away (put_away: 'stopping') between this read and
        # the writes below would see it reported idle again, and the next look would stop it a second time
        before = {r["handle"]: (r["state"], r["state_since"]) for r in conn.execute(
            """SELECT m.handle, r.state, r.state_since FROM resident_sessions r JOIN members m ON m.id = r.member_id
               WHERE r.machine_id = (SELECT id FROM machines WHERE name = ?)""", (machine,))}
        here = {r[0] for r in conn.execute(f"""SELECT m.handle FROM agent_settings s JOIN members m ON m.id = s.member_id
                                              WHERE {names.machine_is('s.machine_id')} AND m.despawned_at IS NULL""", (machine,))}
        after = {str(s["handle"])[:64]: str(s.get("state") or "missing")[:16] for s in sessions[:500] if s.get("handle")}
        was = {k: v[0] for k, v in before.items()}
        moved = {k for k in set(was) | set(after) if was.get(k) != after.get(k)
                 and not (was.get(k) == "stopping" and after.get(k) == "idle")}     # as below: still stopping
        changed = [r[0] for r in conn.execute(f"SELECT id FROM members WHERE handle IN ({','.join('?' * len(moved))})",
                                              list(moved))] if moved else []
        # a session that's gone takes its channel with it: the lease ends now, not up to 80 s on (the waker
        # delivers its posts as usual meanwhile; #board-eng [7940])
        gone = [h for h in was if h not in after] + [h for h, s in after.items() if s in ("exited", "missing")]
        db.work_updated(conn, changed, lock_only=True)   # at work changed (MB-212): told after these writes
        if gone:
            end_leases(conn, "handle = ANY(?)", (gone,))
        conn.execute("DELETE FROM resident_sessions WHERE machine_id = (SELECT id FROM machines WHERE name = ?)",
                     (machine,))
        mc = names.machine_number(conn, machine, make=True)
        for s in sessions[:500]:
            if not s.get("handle"):
                continue
            handle, state = str(s["handle"])[:64], str(s.get("state") or "missing")[:16]
            who = names.member_number(conn, handle)
            if who is None:
                continue                    # no member has that handle: nothing to keep it by
            was = before.get(handle)
            if was and was[0] == "stopping" and state == "idle":
                # core has asked the node to stop it: an idle report from before the node got there doesn't
                # undo that, or the next sweep stops it again (MB-244, found by binpack's run)
                state = "stopping"
            if was and was[0] == "restarting" and state in OPEN and t - (was[1] or t) < RESTARTING:
                state = "restarting"        # (renew stops it mid-turn: no report from before the node got there undoes it)
            since = s.get("state_since") if isinstance(s.get("state_since"), (int, float)) else \
                (was[1] if was and was[0] == state and was[1] else t)
            conn.execute("""INSERT INTO resident_sessions (machine_id, member_id, state, session_id, since,
                            state_since, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)
                            ON CONFLICT (machine_id, member_id) DO UPDATE SET state = excluded.state,
                                session_id = excluded.session_id, since = excluded.since,
                                state_since = excluded.state_since, updated_at = excluded.updated_at""",
                         (mc, who, state, (str(s["session_id"])[:64] if s.get("session_id") else None),
                          s.get("since"), min(since, t), t))
            if s.get("session_id") and state in OPEN and handle in here:
                keep_session(conn, handle, str(s["session_id"])[:64])
        db.work_updated(conn, changed)


def core_woken(agents: list[dict], kinds_on) -> dict[str, dict]:
    """The agents core wakes now: their machine has a node on the stream taking agent.wake, either they're
    resident or that node takes RUNS too, and it has their harness installed (spawning.missing_harness; an agent
    whose harness isn't there keeps its posts until it is, and unheard.py says why). `agents` from
    resident_agents(conn, every=True)."""
    return {a["handle"]: a for a in agents
            if "agent.wake" in (k := kinds_on(a.get("machine"))) and (a.get("resident", True) or RUNS in k)
            and not spawning.missing_harness(a.get("machine"), a.get("harness"))}


# the request kinds the stream nodes on a machine take now (app.py sets it to Streams.kinds_on), for wakeable()
stream_kinds = lambda machine: set()  # noqa: E731


def wakeable(conn) -> tuple[set[str], set[str]]:
    """(registered, woken now), as handles, for list_available: the agents in the registry with a folder, and
    those a mention wakes now ("wakes when mentioned"), which core wakes (MB_CORE_WAKES) and core_woken() has, so
    their machine's node is on the stream taking their wakes. Nothing else wakes an agent (#board-eng [7940]:
    unregistered agents were shown as waking, and their posts waited unread). One query."""
    agents = resident_agents(conn, every=True)
    woken = set(core_woken(agents, stream_kinds)) if settings.on("CORE_WAKES") else set()
    return {a["handle"] for a in agents}, woken


def create_run(conn, member_id: int, trigger: dict, session_id: str, taken_through: int | None,
               machine: str | None = None) -> int:
    """A run on `machine`, and what it was given taken from its inbox. Its 👀 comes once its node says the session has
    the post (took), not now: a queued run that failed or hit a limit left one on posts nobody answered (James, 649
    [14207])."""
    rid = conn.execute("""INSERT INTO agent_runs (member_id, channel_id, trigger_message_id, status,
                          session_id, started_at, machine_id) VALUES (?, ?, ?, 'running', ?, ?, ?) RETURNING id""",
                       (member_id, trigger["channel_id"], trigger["id"], session_id, db.now(),
                        names.machine_number(conn, machine, make=True))).fetchone()[0]
    if taken_through:
        board.advance_inbox(conn, member_id, taken_through)
    return rid


def create_live_run(conn, member_id: int, channel_id: int, session_id: str, activity: str, pane: str,
                    person: int, machine: str | None = None) -> int:
    """A live session's run, in a voice call (VOICE-6), on its node's `machine`: no post woke it, so none is taken
    from its inbox. While it runs, the agent's new posts wait (tick), and its node ends it as any run (PATCH
    …/runs/{id})."""
    return conn.execute("""INSERT INTO agent_runs (member_id, channel_id, status, session_id, started_at,
                                                   activity, activity_at, call_pane, asked_by, machine_id)
                           VALUES (?, ?, 'running', ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (member_id, channel_id, session_id, db.now(), activity, db.now(), pane,
                         person, names.machine_number(conn, machine, make=True))).fetchone()[0]


def start_session(conn, handle: str, known: str | None, now: float) -> tuple[str, str]:
    """The session a run starts its agent in, kept as its one session, and how: the one it has (resume), else a
    new one."""
    session_id = known or str(uuid.uuid5(NAMESPACE, f"{handle}:{now}"))
    keep_session(conn, handle, session_id)
    return session_id, "resume" if known else "new"


def outgrown(conn, session_id: str | None) -> bool:
    """Whether a session has grown past ROTATE_AT: the last of its runs that said its context (its node, at the run's
    end) ended above it (MB-684), or, for one that started above it, ROTATE_AT past its start, up to CEILING (MB-1135).
    A `claude -p` run says it, and a resident session's run since MB-897 (its node reads its transcript); a session
    whose harness doesn't carries on as before."""
    if not session_id:
        return False
    row = conn.execute("""SELECT context_tokens FROM agent_runs WHERE session_id = ? AND context_tokens IS NOT NULL
                          ORDER BY finished_at DESC NULLS LAST, id DESC LIMIT 1""", (session_id,)).fetchone()
    # its start: its first model call's context, as a node said it (MB-1135). None said (an old node, another
    # harness): ROTATE_AT, as before
    start = conn.execute("""SELECT start_tokens FROM agent_runs WHERE session_id = ? AND start_tokens IS NOT NULL
                            ORDER BY id LIMIT 1""", (session_id,)).fetchone()
    limit = ROTATE_AT if start is None or start[0] <= ROTATE_AT else min(start[0] + ROTATE_AT, CEILING)
    return row is not None and row["context_tokens"] > limit


def wake_params(conn, member_id: int, handle: str, a: dict, run: int, channel: int, session: tuple[str, str],
                person: str | None = None) -> dict:
    """agent.wake's params but the waker's own (its prompt, and `resident`): what a live session starts with too
    (POST /v1/node/agents/{handle}/live, VOICE-6), from this one place, so the two can't drift. `a`: the agent's
    settings (resident_agents); `session`: (id, how), start_session's; `person`: the handle of the person whose
    post started the run (MB-727: the node puts it in the run's MB_RUN_PERSON), None when none did."""
    workspace = audit.workspace_of(conn, member_id)
    return ({"person": person} if person else {}) | {
        "run_id": run, "handle": handle, "channel": channel, "folder": a.get("folder"),
        "harness": a.get("harness") or "claude", "model": a.get("model"), "mcp": a.get("mcp") or "board",
        # no permission mode or tools allowed without asking: those are the node's alone
        # (its allowlist file), so core can't widen what an agent does (shipwright, 1809 [1875])
        "session": {"id": session[0], "how": session[1]},
        # added to the prompt by the node, from those it has installed (docs/dev/behaviors.md)
        "behaviors": a.get("behaviors") or [],
        # its claude.ai connectors, and the workspace's MCP servers it has there (mcp_servers.py), the
        # only ones besides the board's and its node's extensions: never its machine's Claude Code config
        "mcp_servers": connectors(a.get("mcp_servers")),
        "mcp_records": mcp_servers.for_agent(conn, workspace, handle, a.get("machine")),
        "permissions": a.get("permissions") or [],
        # the agent profile it's from: the node adds its persona after this prompt, before the
        # behaviours (docs/dev/extensions.md, "Agent profiles")
        "profile": a.get("profile"),
        # the workspace's notes for it (agent_registry.py): the node adds them after the persona, under
        # "Notes from your workspace" (AP6, MB-404)
        "notes": a.get("notes"),
        # its profile's optional dependencies not in place on its machine, {id, why, how}: the node
        # adds a line saying how to ask for them (dependencies.py)
        "missing": dependencies.missing(conn, workspace, a.get("profile"), a.get("machine"), handle)}


# how far back a call's primer looks for the agent's newest posts: the last this many posts on the board (about four
# days of them), so finding them stays quick however long the agent has been here
PRIMER_WINDOW = 5000


def call_primer(conn, member_id: int, handle: str, workspace_id: int) -> str:
    """What a call's fresh session starts from (VOICE-49; James, thread 22556 [42608]: "a session for the call should
    load in the latest 10 messages for that agent"): its newest posts, as its inbox has them (mentions, DMs, replies to
    it, threads it follows, what needs it), each with what came before it, and where the rest of what it knows is.
    Thanks alone are left out."""
    from .wake_prompts import CALL_ITEMS, call_primer as primer

    top = conn.execute("SELECT COALESCE(MAX(id), 0) FROM messages").fetchone()[0]
    rows = board.inbox(conn, member_id, since=max(0, top - PRIMER_WINDOW), limit=CALL_ITEMS * 2, newest_first=True,
                       workspace_id=workspace_id)
    items = [i for r, why in rows if (i := board.wake_item(conn, r, why)) and not i.get("thanks")][:CALL_ITEMS]
    return primer(handle, items[::-1])


def person_of(post: dict) -> str | None:
    """The handle of the person whose post this is, None for an agent's or a machine's (MB-727): who a run, or a turn
    typed into a session, is for. The node keeps it where the session reads it (MB_RUN_PERSON, MB_RUN_PERSON_FILE)."""
    return post["author"] if post.get("author_kind") == "human" else None


def _queue(conn, kind: str, params: dict, machine: str | None, member_id: int | None, first: int | None = None) -> int:
    """A job for the agent's node. `first`: the first post it carries (post_id), for give_back."""
    t = db.now()
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id, post_id,
                                                 created_at, updated_at)
                           VALUES (?, ?, 'core', ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (kind, json.dumps(jobparams.params(kind, params)), member_id, names.known_machine(conn, machine),
                         node_binding.workspace_for(conn, machine, member_id), first, t, t)).fetchone()[0]


# where each agent's waking reads its inbox from: where it has got to. Posts given back from before that are read
# on their own, when something new wakes it (tick): read from before them, a window of 50 old posts hid every new
# one, and @rtx-render didn't wake for two days after one refused wake (James, thread 1018 [10709])
FROM = "SELECT m.handle, w.last_id FROM core_wakes w JOIN members m ON m.id = w.member_id"

# a post this old can't become a wake any more for an agent it didn't wake: its router has answered (routing.LIMIT)
# and it was committed long before the look that read past it
SETTLED_AFTER = 60.0
# a quiet agent's place moves on once it's this many posts behind (one write for every such agent, not one a look)
CATCH_UP_BEHIND = 200


def settled(conn, now: float | None = None) -> int:
    """The newest post no look can find a new wake in any more (SETTLED_AFTER old), read before the look's own
    reads (board.pending_wakes): the look has seen every post up to it. Newest first by id, so it reads only the
    last minute's posts."""
    row = conn.execute("SELECT id FROM messages WHERE created_at < ? ORDER BY id DESC LIMIT 1",
                       ((now or db.now()) - SETTLED_AFTER,)).fetchone()
    return row[0] if row else 0


def catch_up(conn, quiet: list[str], through: int) -> int:
    """Agents a look found nothing for (board.pending_wakes: empty) move their place to `through` (settled(), read
    before that look): nothing up to it wakes them, and the next look reads only what's after it. An agent with
    nothing new kept the place of its last wake for good, and core's look read every post since the oldest of
    them, on every look (MB-1125: from post 0, all 100k posts). One that was given posts back keeps its place
    (run_ended puts it before them). Returns how many moved."""
    if not quiet or not through:
        return 0
    with db.transaction(conn):
        return conn.execute("""UPDATE core_wakes w SET last_id = ? FROM members m
                               WHERE m.id = w.member_id AND m.handle = ANY(?) AND w.given_back IS NULL
                                 AND w.last_id < ?""", (through, quiet, through - CATCH_UP_BEHIND)).rowcount


def give_back(conn, request) -> None:
    """A wake or prompt its node refused (it never reached the session: a run still going, say): the posts it
    carried are the agent's to read again, as its inbox moved past them when the job was queued. They have no 👀:
    that comes only once the session has them (took). Core doesn't wake it for them again (core_wakes keeps its
    place), so a node that keeps refusing isn't asked over and over (patchbay's run 1964, thread 6216 [6324])."""
    if not request["post_id"] or not request["member_id"]:
        return
    conn.execute("UPDATE members SET inbox_cursor = LEAST(COALESCE(inbox_cursor, 0), ?) WHERE id = ?",
                 (request["post_id"] - 1, request["member_id"]))
    conn.execute("""UPDATE core_wakes SET given_back = LEAST(COALESCE(given_back, ?), ?)
                    WHERE member_id = ?""",
                 (request["post_id"], request["post_id"], request["member_id"]))


def took(conn, request) -> int | None:
    """An agent.wake or agent.prompt its node reports done: it started the run with its posts, or typed them into
    the session going, so the agent has them and will answer. Only now does its 👀 go on the post that woke it: the
    run's trigger when this started the run (its first post can be one given back from before that: tick), else, a
    prompt into a run going, the first it carried. At queue time it stayed on posts whose runs then failed, hit a
    limit, or ended without a word (James, 649 [14207]). Only while its run goes (one whose end came first says
    nothing). The post, when core put the 👀 there (not one the agent had put itself), for eyes_back. Inside the
    caller's transaction."""
    run = (json.loads(request["params"] or "{}") or {}).get("run_id")
    going = conn.execute("SELECT trigger_message_id FROM agent_runs WHERE id = ? AND status = 'running'",
                         (run,)).fetchone() if run else None
    if going is None or not request["post_id"] or not request["member_id"]:
        return None
    trigger = going["trigger_message_id"]
    post = trigger if trigger and trigger >= request["post_id"] else request["post_id"]
    made = conn.execute("""INSERT INTO reactions (message_id, member_id, emoji, created_at) VALUES (?, ?, '👀', ?)
                           ON CONFLICT DO NOTHING RETURNING message_id""",
                        (post, request["member_id"], db.now())).fetchone()
    return post if made else None


def _took(conn, run) -> list[tuple[dict, int]]:
    """The run's wakes and prompts that put a 👀 on a post (took), each with that post."""
    out = []
    for r in conn.execute("""SELECT * FROM requests WHERE member_id = ? AND status = 'done'
                             AND kind IN ('agent.wake', 'agent.prompt') AND created_at >= ?""",
                          (run["member_id"], (run["started_at"] or 0) - 1)):
        p = json.loads(r["params"] or "{}") or {}
        if p.get("run_id") == run["id"] and p.get("eyes"):
            out.append((r, p["eyes"]))
    return out


def eyes_back(conn, run) -> list[int]:
    """A run of the agent's ended (done, failed, cancelled: a limit is a failed one): each 👀 core put on a post
    for it (took) comes off when the agent didn't answer it, with nothing posted in that post's thread after it
    (its side threads too) and no ✅ on it, so a 👀 still there means it answered. A run that ended done chose not
    to (a thanks, an FYI): its 👀 becomes a 👍, "seen, nothing to say" (James, 649 [14448]). The posts it came off."""
    eyed = {post for _, post in _took(conn, run)}
    gone = []
    for post in sorted(eyed):
        m = conn.execute("SELECT id, channel_id FROM messages WHERE id = ?", (post,)).fetchone()
        if m is None:
            continue
        answered = conn.execute("""SELECT 1 FROM messages WHERE author_id = ? AND channel_id = ? AND id > ?
                                   AND deleted = 0
                                   UNION ALL SELECT 1 FROM reactions WHERE message_id = ? AND member_id = ?
                                   AND emoji = '✅' LIMIT 1""",
                                (run["member_id"], m["channel_id"], post, post, run["member_id"])).fetchone()
        if answered is None and conn.execute(
                "DELETE FROM reactions WHERE message_id = ? AND member_id = ? AND emoji = '👀'",
                (post, run["member_id"])).rowcount:
            gone.append(post)
            if run["status"] == "done":
                conn.execute("""INSERT INTO reactions (message_id, member_id, emoji, created_at) VALUES (?, ?, '👍', ?)
                                ON CONFLICT DO NOTHING""", (post, run["member_id"], db.now()))
    return gone


def give_back_run(conn, run, posts: list[int]) -> list[int]:
    """A run its node ended as hung (MB-941): its session went quiet mid-turn, so never read what it was given, and its
    node put it away first. So it isn't taken as open from now on, nor its channel as there: what wakes the agent next
    starts it again, resumed, rather than going into a session that's gone before its node's next report says so.
    Each wake and prompt that carried one of `posts` (what it didn't answer: eyes_back's) is given back, as a refused
    one is, and they wake the agent in a new run now, as wake_again's do. Once: a post a hung run gave back before
    isn't again (core_wakes.hung_through), so an agent that hangs every time isn't woken for it every half hour.
    Inside the caller's transaction. The posts given back."""
    conn.execute("DELETE FROM resident_sessions WHERE member_id = ? AND machine_id = ?",
                 (run["member_id"], run["machine_id"]))
    end_leases(conn, "id = ?", (run["member_id"],))
    row = conn.execute("SELECT hung_through FROM core_wakes WHERE member_id = ?", (run["member_id"],)).fetchone()
    back = [(r, post) for r, post in _took(conn, run) if post in posts and post > ((row and row["hung_through"]) or 0)]
    for r, _ in back:
        give_back(conn, r)
    if back:
        wake_again(conn, back[-1][0])
        conn.execute("UPDATE core_wakes SET hung_through = ? WHERE member_id = ?",
                     (max(post for _, post in back), run["member_id"]))
    return [post for _, post in back]


def run_ended(conn, run) -> None:
    """A run of the agent's ended: posts given back while it went (its node refused them: a run still
    winding down) wake the agent now, once (patchbay, thread 6216 [6425]). Only a run that did something
    counts: a wake its node refused ends a run too, and waking again for that would ask the same node over
    and over while the old run winds down."""
    if run["activity"] is None and run["steps"] is None:
        return
    conn.execute("""UPDATE core_wakes SET last_id = LEAST(last_id, given_back - 1), given_back = NULL
                    WHERE member_id = ? AND given_back IS NOT NULL""",
                 (run["member_id"],))


def wake_again(conn, request) -> None:
    """An agent.prompt its node refused because the run it was for had ended there (`run_ended`, MB-520), after
    give_back: those posts wake the agent in a new run now, and the waker doesn't point them at that run again, which
    core may still have as running until its end comes in. Before, they waited for the agent's next new post: the
    run's end had reached core first, so run_ended() had nothing to wake it for (upnode's AP6 end to end, thread
    7431 [13486]). Inside the caller's transaction."""
    run = (json.loads(request["params"] or "{}") or {}).get("run_id")
    conn.execute("""UPDATE core_wakes SET last_id = LEAST(last_id, given_back - 1), given_back = NULL, ended_run = ?
                    WHERE member_id = ? AND given_back IS NOT NULL""",
                 (run, request["member_id"]))


FOLDERS = "health/folders"      # a node's record of agents' folders that don't answer (node/src/guarded.rs)


def folders_answer(conn, machine: str) -> list[str]:
    """The agents' folders on `machine` answer again: its node's set left out `<machine>/health/folders` (MB-612;
    James, thread 1018 [19036]). A wake it refused while an agent's folder didn't answer (macOS asking, with nobody
    there to click) gave its posts back, and they waited for that agent's next new post. Now they wake it, once, as
    run_ended does. Inside the caller's transaction. The agents it wakes."""
    handles = [a["handle"] for a in resident_agents(conn, every=True) if a["machine"] == machine]
    if not handles:
        return []
    marks = ",".join("?" * len(handles))
    return [r[0] for r in conn.execute(f"""UPDATE core_wakes w SET last_id = LEAST(w.last_id, w.given_back - 1),
                                                   given_back = NULL FROM members m
                                           WHERE m.id = w.member_id AND w.given_back IS NOT NULL
                                           AND m.handle IN ({marks}) RETURNING m.handle""",
                                       handles).fetchall()]


def session_of(conn, handle: str) -> str | None:
    """The agent's one Claude session, once it has had one (agent_sessions)."""
    row = conn.execute("""SELECT s.session_id FROM agent_sessions s JOIN members m ON m.id = s.member_id
                          WHERE m.handle = ?""", (handle,)).fetchone()
    return row["session_id"] if row else None


def keep_session(conn, handle: str, session_id: str) -> None:
    """The agent's session from now on: the one core starts it with, or the one its node says is open."""
    who = names.member_number(conn, handle)
    if who is None:
        return
    conn.execute("""INSERT INTO agent_sessions (member_id, session_id, created_at) VALUES (?, ?, ?)
                    ON CONFLICT (member_id) DO UPDATE SET session_id = excluded.session_id,
                    created_at = excluded.created_at
                    WHERE agent_sessions.session_id != excluded.session_id""", (who, session_id, db.now()))


def hold(conn, handle: str, woke: dict, since: float) -> None:
    """The loop guard holds an agent's wake, its hour's runs counted from `since`: said where the post it holds is, by
    @board, naming the agent without waking it (a mention would only be held too), and once an hour at most: each
    start that aged out let one run go and the next post was held and said again (MB-858). Logged each time."""
    until = since + 3600
    log.info("waking: @%s held by the loop guard until %s (post %s)", handle,
             time.strftime("%H:%M:%S", time.gmtime(until)), woke["id"])
    row = conn.execute("""SELECT w.held_at FROM core_wakes w JOIN members m ON m.id = w.member_id
                          WHERE m.handle = ?""", (handle,)).fetchone()
    if row is not None and row["held_at"] is not None and row["held_at"] > db.now() - 3600:
        return                  # said already, within the hour
    from . import thread_status

    with db.transaction(conn):
        me = thread_status.board_member(conn)
        if me is None:
            return
        held = board.message(conn, woke["id"])
        board.post(conn, held["channel_id"], me,
                   f"⏸ `@{handle}` has started its most runs an hour from other agents' posts (the loop guard), so this "
                   f"waits until {time.strftime('%H:%M', time.gmtime(until))} UTC. A person's post wakes it now.",
                   in_thread=held["in_thread"], meta={"held": handle})
        conn.execute("UPDATE core_wakes SET held_at = ? WHERE member_id = (SELECT id FROM members WHERE handle = ?)",
                     (db.now(), handle))


def held(waiting: list[dict], offered: dict[int, tuple[float, float | None, float | None]], lease: bool,
         now: float) -> tuple[int | None, float]:
    """Where the waker stops for an agent whose session has a channel (sessions.attach, board.channel_take):
    at the first post it would deliver that the channel has in hand (offered and not read: queued in its
    session, or not yet past OFFER_SECONDS) or, while the channel's lease is live, one too new for the channel
    to have offered yet (CHANNEL_GRACE). Posts after it wait too, so the inbox never moves past one the channel
    may still lose. Returns where (an index into `waiting`, or None) and when to look again. Before, a live
    lease skipped the agent outright, and every post Claude Code dropped was lost (#board-eng [7940]). It stops at a
    post whose router may still answer (board.wake_item's `held`, routing.wakes) too, whatever the agent's session,
    until its answer comes (a commit, which looks again) or its time is up."""
    for n, i in enumerate(waiting):
        if i.get("held"):
            return n, i["held"]
        if i.get("skip") or i.get("thanks"):
            continue        # not delivered anyway
        if i["id"] in offered:
            offered_at, enqueued_at, read_at = offered[i["id"]]
            if read_at is not None:
                continue    # read: the channel delivered it
            if enqueued_at is not None:
                return n, now + CHANNEL_GRACE     # queued in its session: in hand until read or its session ends
            return n, offered_at + board.OFFER_SECONDS
        if lease and (i.get("posted") or 0) > now - CHANNEL_GRACE:
            return n, i["posted"] + CHANNEL_GRACE
    return None, 0.0


def _claim(conn, member_id: int, items: list[dict]) -> bool:
    """The waker takes these posts, inside its transaction: under the member's row lock, as the channel's take
    is, and only if none is in its channel's hand meanwhile, so a post never goes both ways (shipwright,
    #board-eng [7940])."""
    conn.execute("SELECT 1 FROM members WHERE id = ? FOR UPDATE", (member_id,))
    return not board.channel_in_hand(conn, member_id, [i["id"] for i in items])


def tags_in_call(conn, member_id: int, run: int, items: list[dict]) -> list[dict]:
    """Those of an agent's waiting posts its call's live session is told of (VOICE-55): ones that tag it, by a person
    who's in a live call with it now, each once. They stay in its inbox, as all its posts do until the call ends."""
    people = {r[0] for r in conn.execute("""SELECT p.handle FROM call_members a JOIN calls c ON c.id = a.call_id
                                            JOIN call_members o ON o.call_id = c.id AND NOT o.agent
                                            JOIN members p ON p.id = o.member_id
                                            WHERE a.member_id = ? AND c.state = 'live'""", (member_id,))}
    tags = [i for i in items if i.get("why") == "mention" and i["author"] in people]
    told = {r[0] for r in conn.execute("""SELECT post_id FROM requests WHERE member_id = ? AND kind = 'agent.prompt'
                                          AND CAST(params AS json)->>'run_id' = ?""", (member_id, str(run)))} if tags else ()
    return [i for i in tags if i["id"] not in told]


def answered_in_call(conn, member_id: int, post: dict) -> bool:
    """Whether the agent was told of this tag in a call and has replied in its thread since: the end of the call doesn't
    wake it for that one again. A post elsewhere doesn't count: a tag never answered is worse than a second wake."""
    return conn.execute("""SELECT 1 FROM requests q JOIN messages t ON t.id = q.post_id
                           JOIN agent_runs r ON r.id = CAST(CAST(q.params AS json)->>'run_id' AS bigint)
                           WHERE q.member_id = ? AND q.post_id = ? AND q.kind = 'agent.prompt' AND q.status = 'done'
                           AND r.call_pane IS NOT NULL AND EXISTS (SELECT 1 FROM messages m WHERE m.author_id = q.member_id
                           AND m.in_thread = COALESCE(t.in_thread, t.id) AND m.id > t.id AND m.deleted = 0) LIMIT 1""",
                        (member_id, post["id"])).fetchone() is not None


def tick(conn, agents: dict[str, dict], pending: dict, daemons: set[str],
         recheck: list[float] | None = None) -> list[tuple[str, str, int]]:
    """One look: for each agent core wakes, what's new for it, and what to send its node. Returns what
    it queued: (handle, kind, request id). `recheck` gets when a post held for a channel (held) can go. `daemons`:
    the machines' own members (@mac, @linux: a node token's), whose posts wake as anyone's do and aren't counted
    by the loop guard. They were skipped: @editor never heard @linux's deliveries or @mac's job notices (PFE-20)."""
    from .wake_prompts import PROMPT_ITEMS, call_tag, prompt_v4, resident_prompt

    done: list[tuple[str, str, int]] = []
    now = time.time()
    moving = agent_moves.moving(conn)
    for handle, a in agents.items():
        m = board.member_by_handle(conn, handle)
        if m is None:
            continue
        if handle in moving:
            continue      # it's being moved (agent_moves.py): its posts wait, so no copy starts at either end
        row = conn.execute("SELECT last_id, starts, given_back, ended_run FROM core_wakes WHERE member_id = ?",
                           (m["id"],)).fetchone()
        waiting = pending.get(handle, [])
        # through its session's channel: what that has in hand waits on it, and what it has confirmed is done
        lease = (m["channel_until"] or 0) > now
        offered = board.channel_offered(conn, m["id"]) if waiting else {}
        cut, until = held(waiting, offered, lease, now)
        if cut is not None:
            waiting = waiting[:cut]
            if recheck is not None:
                recheck.append(until)
        waiting = [{**i, "skip": True} if i["id"] in offered else i for i in waiting]    # (only confirmed are left)
        waiting = [{**i, "skip": True} if i.get("why") == "mention" and answered_in_call(conn, m["id"], i) else i
                   for i in waiting]
        if row is None:
            # first sight: a backlog doesn't wake it, but what was posted for it since it was made does: a
            # /spawn's hello with its task is posted as it's set up, before core has seen it (MB-349: the
            # Rust node's spawns never woke). Posts older than FRESH count as backlog, so an agent brought
            # back doesn't wake for everything since it was first made
            born = max(m["created_at"], now - FRESH)
            # the whole backlog, not only what's in view (the oldest 50): the newest post from before then
            seen = conn.execute("SELECT COALESCE(MAX(id), 0) FROM messages WHERE created_at < ?", (born,)).fetchone()[0]
            conn.execute("INSERT INTO core_wakes (member_id, last_id) VALUES (?, ?)", (m["id"], seen))
            row = {"last_id": seen, "starts": None, "given_back": None, "ended_run": None}
        new = [i for i in waiting if i["id"] > row["last_id"]]
        items = [i for i in new if not i.get("thanks") and not i.get("skip")]
        if new and not items:
            conn.execute("UPDATE core_wakes SET last_id = ? WHERE member_id = ?", (max(i["id"] for i in new), m["id"]))
            continue
        if not items:
            continue
        woke = items[0]                 # what woke it: the run's channel
        if row["given_back"]:
            # what a refused wake or prompt gave back goes with what woke it now: it doesn't wake it alone
            # (run_ended does, once), but the inbox moves past it with this one. The newest of it fill what's left
            # of the prompt after what's new, what names the agent first (a busy thread's posts give way to it);
            # older ones leave the inbox, still in their threads. James's go-ahead [14209] left too soon (PFE-40): with
            # fewer given back than room for, a negative start dropped the oldest (8 with room for 9 kept 1)
            room = PROMPT_ITEMS - len(items)
            back = [i for r, why in board.inbox(conn, m["id"], since=row["given_back"] - 1, limit=200, wakes=True)
                    if r["id"] <= row["last_id"] and r["id"] not in offered   # a channel's has had it
                    and (i := board.wake_item(conn, r, why, handle))
                    and not i.get("thanks") and not i.get("skip") and not i.get("held")] if room > 0 else []
            named = [i for i in back if i.get("why") in NAMED]
            named = named[max(0, len(named) - room):]
            rest = [i for i in back if i.get("why") not in NAMED]
            spare = room - len(named)
            kept = named + (rest[max(0, len(rest) - spare):] if spare > 0 else [])
            items = sorted(kept, key=lambda i: i["id"]) + items
        # (not one its node said has ended, whose end hasn't reached core yet: wake_again)
        running = conn.execute("""SELECT id, status, call_pane FROM agent_runs WHERE member_id = ?
                                  AND status IN ('running', 'cancelling') AND id <> ? ORDER BY id DESC LIMIT 1""",
                               (m["id"], row["ended_run"] or 0)).fetchone()
        through = max(i["id"] for i in items[:PROMPT_ITEMS])      # the rest stay in its inbox (take_inbox)
        if running:
            # one run at a time: posts from every thread go into the one going. One being stopped gets
            # nothing more: what's new waits for its next run. Nor does a live session's, in a voice call
            # (VOICE-6; James, 17032 [17048]): the call is its person's, and what's new wakes it once the call ends
            # Only that someone in the call with it tagged it goes in, as one line (VOICE-55)
            if running["status"] == "running" and running["call_pane"]:
                for i in tags_in_call(conn, m["id"], running["id"], items):
                    # (its inbox and place don't move: a node that refuses it changes nothing)
                    rid = _queue(conn, "agent.prompt", {"run_id": running["id"], "handle": handle,
                                                        "channel": i["channel_id"], "text": call_tag(i),
                                                        "person": person_of(i)}, a.get("machine"), m["id"], i["id"])
                    done.append((handle, "agent.prompt", rid))
            if running["status"] != "running" or running["call_pane"]:
                continue
            with db.transaction(conn):
                if not _claim(conn, m["id"], items):
                    continue        # its channel took one meanwhile: next look
                board.advance_inbox(conn, m["id"], through)
                rid = _queue(conn, "agent.prompt", {"run_id": running["id"], "handle": handle,
                                                    "channel": woke["channel_id"], "text": resident_prompt(items),
                                                    "person": person_of(woke)},
                             a.get("machine"), m["id"],
                             items[0]["id"])
                conn.execute("UPDATE core_wakes SET last_id = ?, given_back = NULL WHERE member_id = ?",
                             (through, m["id"]))
            done.append((handle, "agent.prompt", rid))
            continue
        if conn.execute("SELECT 1 FROM calls WHERE started_by = ? AND state <> 'ended' LIMIT 1",
                        (m["id"],)).fetchone() is not None:
            # a call it started (VOICE-25): its seat joins it once the run it started it from has ended, so what's new
            # waits, as for any call's live session, until the call ends. Waking it in between would leave its seat a
            # run going and never in
            continue
        starts = [t for t in json.loads(row["starts"] or "[]") if now - t < 3600]
        # the loop guard: agents waking each other in a loop wait, so it counts and holds only wakes agents'
        # posts make. A person's post always wakes, and doesn't count (James, thread 1018 [9446]: his own replies
        # to an agent that runs one turn a post filled its 12, and his answer sat unheard). Nor does a machine's
        # (a script's, or a job's end, said through its node: `pointman post`), nor a job's result: a node never
        # answers a post, so neither is a hop in a loop, and a loop through any agent's post is counted there. As an
        # agent's, a night's deliveries would wait behind its 24 (PFE-20). Nor does auto mode's "it's ready" (MB-526):
        # each item says it once, so a chain of tasks ends with its last. Nor does a workflow's wake from a webhook,
        # a canary or a schedule (FLOW-3): a person switched it on, and it's limited per minute. A board event's does,
        # since an agent's posts are board events too
        uncounted = any(i.get("author_kind") == "human" or i["author"] in daemons or i.get("why") == "job"
                        or i.get("ready") or i.get("workflow") for i in items)
        cap = int(a.get("max_runs_per_hour") or RUNS_PER_HOUR)
        if not uncounted and len(starts) >= cap:
            hold(conn, handle, woke, sorted(starts)[-cap])
            continue
        restarting = conn.execute("""SELECT 1 FROM resident_sessions WHERE member_id = ?
                                     AND machine_id = (SELECT id FROM machines WHERE name = ?)
                                     AND state = 'restarting' AND state_since > ?""",
                                  (m["id"], a.get("machine"), now - RESTARTING)).fetchone()
        if restarting:
            continue        # its session's being stopped to start again (renew): what's new goes to the new one
        trigger = woke
        channel = trigger["channel_id"]     # the run's channel (its record): the session is the agent's, not the channel's
        open_ = conn.execute(f"""SELECT session_id FROM resident_sessions WHERE member_id = ?
                                 AND machine_id = (SELECT id FROM machines WHERE name = ?)
                                 AND state IN ({','.join('?' * len(OPEN))})""",
                             (m["id"], a.get("machine"), *OPEN)).fetchone()
        known = session_of(conn, handle)
        with db.transaction(conn):
            if not _claim(conn, m["id"], items):
                continue            # its channel took one meanwhile: next look
            if fresh := next((x for x in resident_agents(conn, every=True) if x["handle"] == handle), None):
                # its settings as they are now, not as this look began: a person's answer that grants it a permission
                # commits with the post that wakes it for it (MB-639: on a slow machine the wake went out without
                # it). Where it runs stays the look's, which found its node.
                a = {**fresh, "machine": a.get("machine")}
            if open_:
                # its session's open: the posts go in as a new run of it
                session_id = open_["session_id"] or known or str(uuid.uuid5(NAMESPACE, f"{handle}:{now}"))
                keep_session(conn, handle, session_id)
                run = create_run(conn, m["id"], trigger, session_id, through, a.get("machine"))
                kind, params = "agent.prompt", {"run_id": run, "handle": handle, "text": resident_prompt(items),
                                                "channel": channel, "person": person_of(trigger)}
            else:
                # its session grew too long to resume (MB-684): a fresh one, told where what it knew is
                fresh = outgrown(conn, known)
                session = start_session(conn, handle, None if fresh else known, now)
                run = create_run(conn, m["id"], trigger, session[0], through, a.get("machine"))
                kind, params = "agent.wake", {
                    **wake_params(conn, m["id"], handle, a, run, channel, session,
                                  person=person_of(trigger)),
                    "prompt": prompt_v4(handle, items, fresh=fresh),
                    # not resident: the node runs it as `claude -p`, which ends with its turn (RUNS), resuming
                    # the same session
                    "resident": a.get("resident", True)}
            rid = _queue(conn, kind, params, a.get("machine"), m["id"], items[0]["id"])
            # a person's (or a machine's) wake doesn't count; an agent's does. Neither ends a hold the thread was told
            # of (hold says it once an hour)
            if uncounted:
                conn.execute("UPDATE core_wakes SET last_id = ?, given_back = NULL WHERE member_id = ?",
                             (through, m["id"]))
            else:
                conn.execute("UPDATE core_wakes SET last_id = ?, starts = ?, given_back = NULL WHERE member_id = ?",
                             (through, json.dumps(starts + [now]), m["id"]))
        posted = conn.execute("SELECT created_at FROM messages WHERE id = ?", (trigger["id"],)).fetchone()
        if posted:
            otel.woke(handle, db.now() - posted[0])
        log.info("waking: @%s %s from channel %s (run %s, request %s)", handle, kind, channel, run, rid)
        done.append((handle, kind, rid))
    return done


# ---------------------------------------------------------------- jobs' ends (PFE-21)

def _asker(conn, job) -> int | None:
    """The agent that asked for a job (not a person, nor a machine's own member, nor one despawned), or None. An
    extension's answer to a post (post_id: a slash command, a button) is that post's, not the asker's."""
    if job["post_id"] or job["created_by"] == "core":
        return None
    row = conn.execute("""SELECT m.id FROM members m WHERE m.id = ? AND m.kind = 'agent' AND m.despawned_at IS NULL
                          AND NOT EXISTS (SELECT 1 FROM tokens t WHERE t.member_id = m.id AND t.role = 'daemon')""",
                       (job["member_id"],)).fetchone()
    return row[0] if row else None


def _job(conn, request):
    """The job a request is part of: a split render's part or join is its render's (splits.py)."""
    if request["parent_id"]:
        return conn.execute(f"{names.JOBS} WHERE id = ?", (request["parent_id"],)).fetchone() or request
    return request


def job_for(conn, request) -> dict | None:
    """What a job's result post carries (meta `job`) when an agent asked for the job: {id, kind, for}. That post is
    the agent's own (posted as it, where it asked: announce_publish), and board.inbox's `job` rule makes it the
    agent's to wake for. None for a file it shared itself (share_file's `publish`), or a job it didn't ask for."""
    job = _job(conn, request)
    who = _asker(conn, job) if job["kind"] != "publish" else None
    return {"id": job["id"], "kind": job["kind"], "for": who} if who else None


# a job's result as its end's notice quotes it (PFE-31: "is done: rota.status" said only its kind, so the agent had to
# look the result up): this many characters, then where the rest is
JOB_QUOTE = 400
# what a publish answers (a job's result once its node posted a file): the file's link says it already
PUBLISHED = ("asset_id", "version_id", "number", "deduped", "message_id")


def job_quote(job_id: int, result) -> str | None:
    """A short form of a job's result, for its end's notice: its own words when it has them (`text` or `summary`,
    as an extension's answer has), else its JSON, compact. Cut at JOB_QUOTE, saying get_job has the rest. In
    a code block longer than any run of backticks in it, so nothing in it @mentions anyone
    (board.mentioned_handles). None when there's nothing to say."""
    if isinstance(result, dict):
        result = {k: v for k, v in result.items() if k not in PUBLISHED}
        result = next((v for k in ("text", "summary") if isinstance(v := result.get(k), str) and v.strip()), result)
    shown = (result if isinstance(result, str) else
             json.dumps(result, separators=(",", ":"), ensure_ascii=False) if result else "").strip()
    if not shown:
        return None
    cut = len(shown) > JOB_QUOTE
    shown = shown[:JOB_QUOTE] + ("…" if cut else "")
    fence = "`" * max(3, max((len(run) for run in re.findall(r"`+", shown)), default=0) + 1)
    return f"{fence}\n{shown}\n{fence}" + (f"\n(cut short: get_job({job_id}) has all of it)" if cut else "")


def job_ended(conn, request_id: int, machine_id: int | None, kinds: Callable[[], set[str]],
              unheard: bool = False) -> int | None:
    """After a node's report on a request (PATCH …/requests/{id}, and splits.after_update): if the job it's part of
    has ended, an agent asked for it, and nothing has told that agent (its result was posted for it: job_for), the
    machine that ran it says so, naming the agent, which wakes it: where the job was asked (its channel, or a post's
    thread), else in a DM with it, with a short form of its result (job_quote) and its file. A render that failed, or
    was done with nowhere to post, waited unheard (PFE-21). `kinds()`: work an agent asks a machine for (core's request kinds and the extensions'
    commands), so core's own jobs (wakes, spawns, moves) never say anything. A share_file only when it failed: done,
    it's the agent's own post. Nothing either while its asker waits for its end itself (`waited_until`, EXT-245: a
    node's tool call hands the answer over); `unheard`: that wait stopped without the answer, so it's said now.
    Inside the caller's transaction. The post, if one was made."""
    r = conn.execute(f"{names.JOBS} WHERE id = ?", (request_id,)).fetchone()
    if r is None or machine_id is None:
        return None
    job = _job(conn, r)
    if job["status"] not in ("done", "failed") or job["kind"] == "publish" and job["status"] == "done":
        return None
    if not unheard and job["waited_until"] is not None and db.now() <= job["waited_until"]:
        return None
    asker = _asker(conn, job)
    if asker is None or job["kind"] != "publish" and job["kind"] not in kinds() or conn.execute(
            """SELECT 1 FROM messages WHERE (meta::jsonb #> '{job,for}') IS NOT NULL
               AND (meta::jsonb -> 'job') @> jsonb_build_object('id', CAST(? AS BIGINT)) LIMIT 1""",
            (job["id"],)).fetchone():
        return None
    handle = board.member(conn, asker)["handle"]
    done = job["status"] == "done"
    # its node's word on it, unless that's only its kind (a command with no summary of its own: rota.status)
    said = job["message"] if job["message"] != job["kind"] else None
    said = said if done else (said or "no reason given")
    result = db.loads(job["result"], {}) or {}
    text = f"@{handle} {job['kind']} (job {job['id']}) {'is done' if done else 'failed'}{f': {said}' if said else ''}"
    if quote := job_quote(job["id"], result):
        text += f"\n\n{quote}"
    if isinstance(result, dict) and isinstance(result.get("asset_id"), int):
        text += f"\n\npointman://asset/{result['asset_id']}"        # (attached: board.linked_assets)
    meta = {"job": {"id": job["id"], "kind": job["kind"], "for": asker, "status": job["status"]}}
    params = db.loads(job["params"], {}) or {}
    if channel := params.get("channel_id"):
        try:
            return board.post(conn, channel, machine_id, text, in_thread=params.get("in_thread"), meta=meta)
        except (board.BoardError, replies.Misplaced) as e:
            log.warning("waking: job %s's end couldn't go in channel %s (%s): a DM instead", job["id"], channel, e)
    ws = job["workspace_id"] if "workspace_id" in job.keys() else None
    dm = board.open_dm(conn, ws or audit.workspace_of(conn, asker), [machine_id, asker])
    return board.post(conn, dm, machine_id, text, meta=meta)


def renew(conn, member_id: int) -> int | None:
    """The agent's session started again, for what it was just granted (a permission rule, a server: thread 1018
    [11560]). Claude Code takes its allowed tools and servers only as it starts, and a run that asked goes on
    taking posts, so a grant never reached it. So its run going now is stopped, or its open session (the node
    ends either: `agent.stop`), and the post that told it, and anything else meanwhile, wakes it in a new one,
    which resumes its conversation with what core gives it now. Inside the caller's transaction. The job, if any."""
    m = conn.execute(f"""SELECT m.handle, {names.machine_named('s.machine_id')} FROM members m JOIN agent_settings s ON s.member_id = m.id
                        WHERE m.id = ?""", (member_id,)).fetchone()
    if m is None or not m["machine"]:
        return None
    t = db.now()
    ran = conn.execute("UPDATE agent_runs SET status = 'cancelling' WHERE member_id = ? AND status = 'running'",
                       (member_id,)).rowcount
    held = conn.execute(f"""UPDATE resident_sessions SET state = 'restarting', state_since = ?, updated_at = ?
                            WHERE machine_id = (SELECT id FROM machines WHERE name = ?) AND member_id = ?
                            AND state IN ({','.join('?' * len(OPEN))})""",
                        (t, t, m["machine"], member_id, *OPEN)).rowcount
    if not (ran or held):
        return None     # nothing going: its next run starts with it
    log.info("waking: @%s started again for what it was granted", m["handle"])
    return _queue(conn, "agent.stop", {"handle": m["handle"]}, m["machine"], member_id)


def stop_run(conn, run_id: int) -> int | None:
    """A person's Stop on a run (inside the caller's transaction): it's stopping, and its node ends it (`agent.stop`
    for its agent, on the machine the registry runs it on). Before, only its status said so, which no node reads: the one run stopped
    so far, 105 on 6 Oct, was still stopping ten days on. The job, or None when it wasn't running."""
    r = conn.execute(f"""SELECT r.member_id, {names.machine_named('s.machine_id')}, m.handle FROM agent_runs r JOIN members m ON m.id = r.member_id
                        LEFT JOIN agent_settings s ON s.member_id = r.member_id
                        WHERE r.id = ? AND r.status = 'running'""", (run_id,)).fetchone()
    if r is None:
        return None
    conn.execute("UPDATE agent_runs SET status = 'cancelling' WHERE id = ?", (run_id,))
    return _queue(conn, "agent.stop", {"handle": r["handle"]}, r["machine"], r["member_id"])


# how long a run of an agent that's gone stays quiet before core ends it (end_unreachable)
UNREACHABLE_AFTER = 3600.0
GONE = "its agent left the board, so no node could end it"


def end_unreachable(conn, now: float | None = None) -> list[int]:
    """Runs no node will end, ended by core (MB-785): their agent was despawned or isn't in the registry any more
    (agent_registry.IN_REGISTRY), and they've been quiet an hour. Only a node ends a run (PATCH /api/runs) and a
    person's Stop only asks it to, so one of these went on for good: run 105, @loft-pipeline's, stopping since
    30 Sep and still at work in Runs. Cancelled, with why as its error; its agent isn't woken again, it's gone.
    Hourly (core's janitor). The ids."""
    from .agent_registry import IN_REGISTRY

    t = db.now() if now is None else now
    with db.transaction(conn):
        ended = [r[0] for r in conn.execute(
            f"""UPDATE agent_runs SET status = 'cancelled', finished_at = ?, error = COALESCE(error, ?)
                WHERE status IN ('running', 'cancelling') AND COALESCE(activity_at, started_at) < ?
                AND member_id IN (SELECT m.id FROM members m LEFT JOIN agent_settings s ON s.member_id = m.id
                                  WHERE m.kind = 'agent' AND (m.despawned_at IS NOT NULL OR NOT {IN_REGISTRY}))
                RETURNING id""", (t, GONE, t - UNREACHABLE_AFTER)).fetchall()]
    if ended:
        log.info("waking: ended runs %s, whose agents are gone", ended)
    return sorted(ended)


def put_away(conn, agents: dict[str, dict]) -> list[tuple[str, int]]:
    """Resident sessions idle past their agent's limit, with no run going, are stopped; the next post
    resumes them. One grown past ROTATE_AT is stopped as soon as it's idle, and the next post starts it fresh
    (MB-897: its node says its size at its run's end, as a `-p` run's, MB-684; shipwright's had reached 949k and
    loupe's 735k, every call re-reading all of it). Its posts meanwhile wait for its channel, which is open no
    longer, or go in the new session."""
    out = []
    moving = agent_moves.moving(conn)
    for s in conn.execute("""SELECT r.*, mc.name AS machine, m.handle FROM resident_sessions r
                             JOIN machines mc ON mc.id = r.machine_id JOIN members m ON m.id = r.member_id
                             WHERE r.state = 'idle'""").fetchall():
        a = agents.get(s["handle"])
        if a is None or a.get("machine") != s["machine"] or s["handle"] in moving:
            continue      # (one being moved is its nodes' to end and start)
        idle = float(a.get("idle_minutes") if a.get("idle_minutes") is not None else 30) * 60
        long = outgrown(conn, s["session_id"])
        if not long and db.now() - (s["state_since"] or s["updated_at"]) < idle:
            continue
        busy = conn.execute("""SELECT 1 FROM agent_runs r JOIN members m ON m.id = r.member_id WHERE m.handle = ?
                               AND r.status IN ('running', 'cancelling')""", (s["handle"],)).fetchone()
        if busy:
            continue
        with db.transaction(conn):
            # (it was read outside this transaction: another look may have put it away since, MB-905)
            if not conn.execute("""UPDATE resident_sessions SET state = 'stopping' WHERE machine_id = ?
                                   AND member_id = ? AND state = 'idle'""",
                                (s["machine_id"], s["member_id"])).rowcount:
                continue
            rid = _queue(conn, "agent.stop", {"handle": s["handle"]}, s["machine"], None)
        if long:
            log.info("waking: @%s's session is past %s tokens: stopped, its next post starts it fresh", s["handle"],
                     ROTATE_AT)
        out.append((s["handle"], rid))
    return out
