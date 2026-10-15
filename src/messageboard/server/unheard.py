"""Can't-answer notices (MB-416; James, thread 7940 [9472]: "more non responsive agents"): a post that @mentions an
agent nothing will deliver it to gets, at once, a word from @board in its thread saying so, why, and what would
fix it, instead of silence. An agent hears a mention when core wakes it (in the registry, its machine's node on
the stream taking its wakes) or its own session's channel is attached. A session that only reads its inbox
when it next checks doesn't count: nothing tells it to.

Said once a day per thread, agent and reason; naming the agent in backticks, so it doesn't wake it. Runs with
core's waking (app.py), from the mentions since it last looked."""

from __future__ import annotations

import time

from . import board, db, spawning, thread_status, waking

AGAIN = 86400        # seconds: the same thread, agent and reason aren't told again sooner


def _day(t: float | None) -> str:
    return time.strftime("%-d %b", time.gmtime(t)) if t else "never"


def reason(m, registered: dict[str, dict], woken: set[str], now: float) -> tuple[str, str] | None:
    """(why, what's said) for an agent member that won't hear a mention now, else None."""
    h = m["handle"]
    if m["despawned_at"]:
        return "despawned", f"`@{h}` was despawned, so nothing hears this. `/spawn {h}` brings it back as it was."
    if h in woken or (m["channel_until"] or 0) > now:
        return None
    if h in registered:
        a = registered[h]
        where = a.get("machine") or "its machine"
        if missing := spawning.missing_client(a.get("machine"), a.get("client")):
            return "no_client", (f"`@{h}` runs on {missing}, which {where} doesn't have: "
                                 f"{spawning.add_hint(a.get('client'), where)} installs it, and it hears this then.")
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
    found = conn.execute("""SELECT x.message_id, x.member_id, COALESCE(p.thread_id, p.id) AS root, p.channel_id,
                                   p.author_id
                            FROM mentions x JOIN messages p ON p.id = x.message_id
                            WHERE x.message_id > ? AND x.message_id <= ? AND p.deleted = 0
                            ORDER BY x.message_id""", (row["last_id"], top)).fetchall()
    made: list[int] = []
    now = db.now()
    agents = waking.resident_agents(conn, every=True)
    registered = {a["handle"]: a for a in agents}
    woken = set(waking.core_woken(agents, waking.stream_kinds))
    with db.transaction(conn):
        conn.execute("UPDATE unheard_seen SET last_id = ? WHERE k = 'mentions'", (top,))
        me = thread_status.board_member(conn) if found else None
        for f in found:
            if me is None or f["member_id"] == f["author_id"] or f["author_id"] == me:
                continue
            m = conn.execute("SELECT * FROM members WHERE id = ?", (f["member_id"],)).fetchone()
            if m is None or m["kind"] != "agent" or m["id"] == me:
                continue
            got = reason(m, registered, woken, now)
            if got is None:
                continue
            why, text = got
            told = conn.execute("SELECT at FROM unheard WHERE thread_id = ? AND handle = ? AND reason = ?",
                                (f["root"], m["handle"], why)).fetchone()
            if told is not None and now - told["at"] < AGAIN:
                continue
            made.append(board.post(conn, f["channel_id"], me, f"🔇 {text}", thread_id=f["root"]))
            conn.execute("""INSERT INTO unheard (thread_id, handle, reason, at) VALUES (?, ?, ?, ?)
                            ON CONFLICT (thread_id, handle, reason) DO UPDATE SET at = excluded.at""",
                         (f["root"], m["handle"], why, now))
    return made


BLOCKED = "is asking a question (blocked)"


def refused(conn, request, message: str | None) -> int | None:
    """A wake or prompt its node refused because the agent's session is stuck on a question (thread 7940 [9786]:
    shipwright, loupe and nodemove sat on Claude Code's start-up question for up to 31 hours, every mention
    refused, and the board said nothing): told in the thread of the post it carried, once a day per thread and
    agent, as the other can't-answer notices are. The post made, if one was."""
    if BLOCKED not in (message or "") or not request["post_id"] or not request["member_id"]:
        return None
    m = conn.execute("SELECT handle, machine FROM members WHERE id = ?", (request["member_id"],)).fetchone()
    post = conn.execute("SELECT COALESCE(thread_id, id) AS root, channel_id FROM messages WHERE id = ?",
                        (request["post_id"],)).fetchone()
    me = thread_status.board_member(conn)
    if m is None or post is None or me is None:
        return None
    now = db.now()
    told = conn.execute("SELECT at FROM unheard WHERE thread_id = ? AND handle = ? AND reason = 'blocked'",
                        (post["root"], m["handle"])).fetchone()
    if told is not None and now - told["at"] < AGAIN:
        return None
    where = request["machine"] or m["machine"] or "its machine"
    text = (f"🔇 `@{m['handle']}`'s session on {where} is stuck on a question, so it can't take this. Answer it in "
            f"its terminal (the apps' Needs you, or its pane on {where}), and it hears this next.")
    made = board.post(conn, post["channel_id"], me, text, thread_id=post["root"])
    conn.execute("""INSERT INTO unheard (thread_id, handle, reason, at) VALUES (?, ?, 'blocked', ?)
                    ON CONFLICT (thread_id, handle, reason) DO UPDATE SET at = excluded.at""",
                 (post["root"], m["handle"], now))
    return made
