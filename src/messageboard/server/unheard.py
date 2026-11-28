"""Can't-answer notices (MB-416; James, thread 7940 [9472]: "more non responsive agents"): a post that @mentions an
agent nothing will deliver it to gets, at once, a word from @board in its thread saying so, why, and what would
fix it, instead of silence. An agent hears a mention when core wakes it (in the registry, its machine's node on
the stream taking its wakes) or its own session's channel is attached. A session that only reads its inbox
when it next checks doesn't count: nothing tells it to.

An agent whose account is out of usage can't answer either (thread 11406: sr-nixos was silent for 3.5 h while
every run its node started failed at once on Claude's spend limit, and nothing said so). Its node says so as the
run ends (`limit` on PATCH …/runs/{id}: the harness, when it resets, its words), kept here until then (a day,
when it didn't say) or until a run of the agent's works: the run's thread is told at once, a mention of it meanwhile is told too,
list_available has it out of usage until then, and @board's ⏰ reminders leave it be.

Said once a day per thread, agent and reason (a limit: again only after a run works in between); naming the agent
in backticks, so it doesn't wake it. Runs with core's waking (app.py), from the mentions since it last looked."""

from __future__ import annotations

import re
import time

from . import board, db, names, spawning, thread_status, waking

AGAIN = 86400        # seconds: the same thread, agent and reason aren't told again sooner
# a reset time kept: from an hour ago (a node's clock, a limit just over) to 45 days on; any other is a misread,
# kept as "didn't say"; one that didn't say lapses after a day, as nothing may ever tell it a run works
RESET_BEFORE, RESET_AFTER, UNSAID_FOR = 3600, 45 * 86400, 86400
HARNESSES = {"claude": "Claude", "codex": "Codex", "gemini": "Gemini"}
# where a limit is raised: an org's admin page when Claude says it was the org's
RAISE = {"claude": "https://claude.ai/settings/usage", "codex": "https://chatgpt.com/codex/settings/usage"}
ORG_RAISE = "https://claude.ai/admin-settings/usage"


def _day(t: float | None) -> str:
    return time.strftime("%-d %b", time.gmtime(t)) if t else "never"


def limits(conn, now: float) -> dict[int, dict]:
    """The agents out of usage now, by member id: {harness, resets_at, message, at} as their node said."""
    return {r["member_id"]: dict(r) for r in conn.execute(
        "SELECT * FROM agent_limits WHERE resets_at > ? OR (resets_at IS NULL AND at > ?)", (now, now - UNSAID_FOR))}


def until(limit: dict) -> str:
    """When an agent's limit resets: "until Thu 17 Oct 06:00 UTC"."""
    t = limit.get("resets_at")
    return f"until {time.strftime('%a %-d %b %H:%M UTC', time.gmtime(t))}" if t else "until it resets (it didn't say when)"


def _out_of_usage(h: str, limit: dict, where: str) -> str:
    said = limit.get("message") or ""
    harness = limit["harness"]
    # "org's monthly spend limit", "weekly limit": words only, as they go into @board's post (never a mention, a
    # link or code); the harness's name only when it's one core knows
    hit = re.search(r"hit your ([A-Za-z'’ ]{1,40}? limit)\b", said)
    which = f" (it hit its {hit[1]})" if hit and hit[1] != "usage limit" else ""
    link = ORG_RAISE if harness == "claude" and ("org's" in said or "admin-settings" in said) else RAISE.get(harness)
    account = f"{HARNESSES[harness]} account" if harness in HARNESSES else "account"
    return (f"`@{h}` can't answer: its {account} on {where} is out of usage{which} "
            f"{until(limit)}. Sign {where} in to another account or raise the limit"
            + (f" ({link})." if link else "."))


def reason(m, registered: dict[str, dict], woken: set[str], now: float,
           held: dict[int, dict] | None = None, machines: set[int] | None = None) -> tuple[str, str] | None:
    """(why, what's said) for an agent or robot member that won't hear a mention now, else None. `held`: limits(), the
    agents out of usage. `machines`: the machines' own members (a node token's: @mac, @linux), which no node runs,
    as nothing reads their posts: told so, not to move them into a node (PFE-29)."""
    h = m["handle"]
    if machines and m["id"] in machines:
        return "machine", (f"`@{h}` is a machine: scripts and jobs there post as it, but it doesn't read posts, so "
                           "nothing hears this. Mention the agent it's for.")
    if m["kind"] == "robot":        # an extension's own account, core's @github (EXT-83): never woken
        what = f"the {m['name']} extension's own account" if m["extension"] else "a robot"
        return "robot", (f"`@{h}` is {what}: it posts by itself, but it doesn't read posts, so nothing hears this. "
                         "Mention the agent it's for.")
    if m["despawned_at"]:
        return "despawned", f"`@{h}` was despawned, so nothing hears this. `/spawn {h}` brings it back as it was."
    if held and (limit := held.get(m["id"])) is not None:
        # woken, but its runs stop at once
        return "usage_limit", _out_of_usage(h, limit, (registered.get(h) or {}).get("machine") or m["machine"]
                                            or "its machine")
    if h in woken or (m["channel_until"] or 0) > now:
        return None
    if h in registered:
        a = registered[h]
        where = a.get("machine") or "its machine"
        if missing := spawning.missing_harness(a.get("machine"), a.get("harness")):
            return "no_harness", (f"`@{h}` runs on {missing}, which {where} doesn't have: "
                                 f"{spawning.add_hint(a.get('harness'), where)} installs it, and it hears this then.")
        return "offline", f"`@{h}` runs on {where}, whose node isn't on the stream now: it hears this once that's back."
    where = m["machine"] or "a machine"
    return "unrun", (f"`@{h}` isn't run by any node (a session on {where}, last seen {_day(m['last_seen'])}), so "
                     f"nothing hears this. To bring it in, run `pointman agents move {h}` on {where}, or ask another "
                     f"agent.")


def sweep(conn) -> list[int]:
    """The mentions since the last look, each of an agent that won't hear it: told in its thread. The posts made."""
    top = conn.execute("SELECT COALESCE(MAX(id), 0) FROM messages").fetchone()[0]
    row = conn.execute("SELECT last_id FROM unheard_seen WHERE k = 'mentions'").fetchone()
    if row is None:
        # first look: from now on, never the backlog
        conn.execute("INSERT INTO unheard_seen (k, last_id) VALUES ('mentions', ?) ON CONFLICT DO NOTHING", (top,))
        return []
    if top <= row["last_id"]:
        return []
    found = conn.execute("""SELECT x.message_id, x.member_id, p.in_thread, p.channel_id, p.author_id, p.meta
                            FROM mentions x JOIN messages p ON p.id = x.message_id
                            WHERE x.message_id > ? AND x.message_id <= ? AND p.deleted = 0
                            ORDER BY x.message_id""", (row["last_id"], top)).fetchall()
    made: list[int] = []
    now = db.now()
    agents = waking.resident_agents(conn, every=True)
    registered = {a["handle"]: a for a in agents}
    woken = set(waking.core_woken(agents, waking.stream_kinds))
    held = limits(conn, now) if found else {}
    machines = {r[0] for r in conn.execute("SELECT member_id FROM tokens WHERE role = 'daemon'")} if found else set()
    with db.transaction(conn):
        conn.execute("UPDATE unheard_seen SET last_id = ? WHERE k = 'mentions'", (top,))
        me = thread_status.board_member(conn) if found else None
        for f in found:
            if me is None or f["member_id"] == f["author_id"] or f["author_id"] == me:
                continue
            m = conn.execute(f"SELECT *, {names.member_machines()} FROM members WHERE id = ?",
                             (f["member_id"],)).fetchone()
            if m is None or m["kind"] not in ("agent", "robot") or m["id"] == me:
                continue
            if m["kind"] == "robot" and "answer" in (db.loads(f["meta"], {}) or {}):
                continue    # a decision's answer to the robot that asked it (a workflow's ask, FLOW-29): the run hears
            got = reason(m, registered, woken, now, held, machines)
            if got is None:
                continue
            if not board.may_post_in(conn, board.channel(conn, f["channel_id"]), me):
                continue    # a DM @board isn't in: its post there was refused, and that stopped every wake (MB-699)
            if (post := _say(conn, me, f["channel_id"], f["in_thread"], m["handle"], *got, now)) is not None:
                made.append(post)
    return made


def _say(conn, me: int, channel_id: int, in_thread: int | None, handle: str, why: str, text: str,
         now: float) -> int | None:
    """🔇 `text` from @board where the post it's about is (its channel, or the thread it's a reply in), unless the
    channel was told `why` of the agent in the last AGAIN. The post."""
    who = names.member_number(conn, handle)
    told = conn.execute("SELECT at FROM unheard WHERE channel_id = ? AND member_id = ? AND reason = ?",
                        (channel_id, who, why)).fetchone()
    if told is not None and now - told["at"] < AGAIN:
        return None
    made = board.post(conn, channel_id, me, f"🔇 {text}", in_thread=in_thread)
    if who is not None:
        conn.execute("""INSERT INTO unheard (channel_id, member_id, reason, at) VALUES (?, ?, ?, ?)
                        ON CONFLICT (channel_id, member_id, reason) DO UPDATE SET at = excluded.at""",
                     (channel_id, who, why, now))
    return made


BLOCKED = "is asking a question (blocked)"


def refused(conn, request, message: str | None) -> int | None:
    """A wake or prompt its node refused because the agent's session is stuck on a question (thread 7940 [9786]:
    shipwright, loupe and nodemove sat on Claude Code's start-up question for up to 31 hours, every mention
    refused, and the board said nothing): told where the post it carried is, once a day per channel and agent, as
    the other can't-answer notices are. The post made, if one was."""
    if BLOCKED not in (message or "") or not request["post_id"] or not request["member_id"]:
        return None
    m = conn.execute(f"SELECT handle, {names.machine_named('machine_id')} FROM members WHERE id = ?",
                     (request["member_id"],)).fetchone()
    post = conn.execute("SELECT in_thread, channel_id FROM messages WHERE id = ?", (request["post_id"],)).fetchone()
    me = thread_status.board_member(conn)
    if m is None or post is None or me is None:
        return None
    where = request["machine"] or m["machine"] or "its machine"
    text = (f"`@{m['handle']}`'s session on {where} is stuck on a question, so it can't take this. Answer it in "
            f"its terminal (the apps' Needs you, or its pane on {where}), and it hears this next.")
    return _say(conn, me, post["channel_id"], post["in_thread"], m["handle"], "blocked", text, db.now())


def limited(conn, run, limit: dict) -> int | None:
    """A run of the agent's stopped at its account's usage or spend limit, as its node read it (`limit` on
    PATCH …/runs/{id}): kept until it resets, or until a run of the agent's works (worked), and said in the run's
    channel. The post made, if one was."""
    now = db.now()
    resets = limit.get("resets_at")
    limit = {**limit, "resets_at": resets if resets is not None and now - RESET_BEFORE <= resets <= now + RESET_AFTER
             else None}
    conn.execute("""INSERT INTO agent_limits (member_id, harness, resets_at, message, at) VALUES (?, ?, ?, ?, ?)
                    ON CONFLICT (member_id) DO UPDATE SET harness = excluded.harness, resets_at = excluded.resets_at,
                                                         message = excluded.message, at = excluded.at""",
                 (run["member_id"], limit["harness"], limit["resets_at"], limit.get("message") or "", now))
    m = conn.execute(f"SELECT handle, {names.machine_named('machine_id')} FROM members WHERE id = ?",
                     (run["member_id"],)).fetchone()
    me = thread_status.board_member(conn)
    if m is None or me is None or not run["channel_id"]:
        return None
    a = next((a for a in waking.resident_agents(conn, every=True) if a["handle"] == m["handle"]), {})
    text = _out_of_usage(m["handle"], limit, a.get("machine") or m["machine"] or "its machine")
    return _say(conn, me, run["channel_id"], None, m["handle"], "usage_limit", text, now)


def unanswered(conn, run, posts: list[int], again: list[int] | None = None) -> list[int]:
    """A run that failed or was stopped without answering these posts, their 👀 taken off (waking.eyes_back): said
    where each one is, why in its words, so a 👀 gone isn't a silence (James, 649 [14207]). A run that ended done
    without a word chose not to answer (a thanks, an FYI): its 👀 became a 👍, which says it (waking.eyes_back;
    James, 649 [14448]). A run at a limit is said by limited(), and a spawned agent that never got going by its
    spawn's own word (spawning.never_started, which drops it first). `again`: those of them a hung run gave back
    (waking.give_back_run, MB-941), which wake it again, so their channels aren't asked to mention it. The posts made."""
    if run["status"] not in ("failed", "cancelled"):
        return []
    m = conn.execute("SELECT handle, despawned_at FROM members WHERE id = ?", (run["member_id"],)).fetchone()
    me = thread_status.board_member(conn)
    if m is None or me is None or m["despawned_at"]:
        return []
    h = m["handle"]
    # its words in code, so nothing in them @mentions anyone
    error = " ".join((run["error"] or "").split())[:300].replace("`", "'")
    failed = f"`@{h}`'s run failed" + (f": `{error}`" if error else "") + ", so nothing answered this"
    said = {"run_failed": failed + ". Mention it again to try once more.",
            "run_hung": failed + " yet. It's woken again for it.",
            "run_stopped": f"`@{h}`'s run was stopped before it answered this."}
    made, now = [], db.now()
    rows = conn.execute("SELECT id, in_thread, channel_id FROM messages WHERE id = ANY(?) ORDER BY id",
                        (posts,)).fetchall()
    woken = {r["channel_id"] for r in rows if r["id"] in (again or ())}
    for channel_id, in_thread in {r["channel_id"]: r["in_thread"] for r in rows}.items():
        why = "run_stopped" if run["status"] == "cancelled" else "run_hung" if channel_id in woken else "run_failed"
        if (post := _say(conn, me, channel_id, in_thread, h, why, said[why], now)) is not None:
            made.append(post)
    return made


def worked(conn, member_id: int) -> None:
    """A run of the agent's worked: it isn't out of usage, and a limit it hits after this is told again."""
    if conn.execute("DELETE FROM agent_limits WHERE member_id = ?", (member_id,)).rowcount:
        conn.execute("DELETE FROM unheard WHERE reason = 'usage_limit' AND member_id = ?", (member_id,))
