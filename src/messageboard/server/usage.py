"""Usage across the board's agents and machines: tokens, working time and messages.

Each machine's agent reads the transcripts its coding agents write (agent/usage.py) and
reports, per session, hour and model, the tokens used and the time spent working. The board
knows the rest itself: woken runs (agent_runs) and who wrote to whom (messages, mentions).
summary() puts it together for GET /api/usage and the usage MCP tool.
"""

from __future__ import annotations

from collections import defaultdict
from datetime import datetime, timedelta, timezone

from . import db

TOKENS = ("input", "output", "cache_read", "cache_write")


def record(conn, machine: str, rows: list[dict]) -> int:
    """A machine's totals for some (session, hour, model) buckets, replacing what it sent before
    (totals, not increments, so a report that's sent twice counts once)."""
    t = db.now()
    with db.transaction(conn):
        for r in rows:
            conn.execute("""INSERT OR REPLACE INTO usage (machine, session_id, hour, model, tool, cwd, input, output,
                                                          cache_read, cache_write, turns, active_seconds, updated_at)
                            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)""",
                         (machine, r["session_id"], float(r["hour"]), r.get("model") or "?", r.get("tool") or "claude",
                          r.get("cwd"), *(int(r.get(k) or 0) for k in TOKENS), int(r.get("turns") or 0),
                          float(r.get("active_seconds") or 0), t))
    return len(rows)


def _agents(conn) -> dict[str, str]:
    """session id -> who it is on the board: the agent a woken run was for, or the session's
    own member."""
    out = {r["session_id"]: r["handle"] for r in conn.execute(
        "SELECT m.handle, m.session_id FROM members m WHERE m.session_id IS NOT NULL")}
    out.update({r["session_id"]: r["handle"] for r in conn.execute(
        """SELECT r.session_id, m.handle FROM agent_runs r JOIN members m ON m.id = r.member_id
           WHERE r.session_id IS NOT NULL ORDER BY r.id""")})
    return out


def summary(conn, *, days: int = 7, tz_minutes: int = 0) -> dict:
    """The last `days` days: tokens by agent, model, machine and day; time spent working by
    machine and agent (and woken runs); messages by who wrote to whom. Days are in the
    viewer's time zone (tz_minutes east of UTC)."""
    now = db.now()
    tz = timezone(timedelta(minutes=tz_minutes))
    start = datetime.fromtimestamp(now, tz).replace(hour=0, minute=0, second=0, microsecond=0) - timedelta(days=days - 1)
    since = start.timestamp()

    def day(t: float) -> str:
        return datetime.fromtimestamp(t, tz).strftime("%Y-%m-%d")

    agents = _agents(conn)

    def who(session_id: str, cwd: str | None) -> str:
        if session_id in agents:
            return "@" + agents[session_id]
        return (cwd or "?").rstrip("/").rsplit("/", 1)[-1] + " (not on the board)"

    def blank() -> dict:
        return {**dict.fromkeys(TOKENS, 0), "turns": 0, "active_seconds": 0.0}

    by = {k: defaultdict(blank) for k in ("agent", "model", "machine", "day", "tool")}
    total = blank()
    for r in conn.execute("SELECT * FROM usage WHERE hour >= ?", (since - 3600,)):
        if r["hour"] + 3600 <= since:
            continue
        keys = {"agent": who(r["session_id"], r["cwd"]), "model": r["model"], "machine": r["machine"],
                "day": day(max(r["hour"], since)), "tool": r["tool"]}
        for bucket in (total, *(by[k][v] for k, v in keys.items())):
            for k in TOKENS + ("turns",):
                bucket[k] += r[k]
            bucket["active_seconds"] += r["active_seconds"]

    def rows(kind: str, sort: str = "output") -> list[dict]:
        out = [{kind: k, **v} for k, v in by[kind].items()]
        return sorted(out, key=lambda x: x[kind]) if kind == "day" else sorted(out, key=lambda x: -x[sort])

    runs = [dict(r) for r in conn.execute(
        """SELECT m.handle AS agent, COUNT(*) AS runs, SUM(COALESCE(r.finished_at, ?) - r.started_at) AS seconds,
                  SUM(r.status = 'failed') AS failed
           FROM agent_runs r JOIN members m ON m.id = r.member_id WHERE r.started_at >= ?
           GROUP BY m.handle ORDER BY seconds DESC""", (now, since))]
    return {"days": days, "since": since, "tokens": {"total": total, "by_agent": rows("agent"),
                                                      "by_model": rows("model"), "by_machine": rows("machine"),
                                                      "by_tool": rows("tool"), "by_day": rows("day")},
            "runs": runs, "messages": messages(conn, since, day)}


def messages(conn, since: float, day=None) -> dict:
    """Who wrote to whom: a post counts once for each kind of member it's addressed to (its
    @mentions, or the other side of a DM); a post to nobody in particular counts as "→channel".
    The Mac's own posts (dailies, sync) are "mac"."""
    kinds = {r["id"]: r["kind"] for r in conn.execute("SELECT id, kind FROM members")}
    daemons = {r[0] for r in conn.execute("SELECT member_id FROM tokens WHERE role = 'daemon'")}

    def kind(member_id: int) -> str:
        return "mac" if member_id in daemons else ("person" if kinds.get(member_id) == "human" else "agent")

    mentioned: dict[int, set[int]] = defaultdict(set)
    for r in conn.execute("""SELECT x.message_id, x.member_id FROM mentions x JOIN messages m ON m.id = x.message_id
                             WHERE m.created_at >= ?""", (since,)):
        mentioned[r[0]].add(r[1])
    dm_members: dict[int, set[int]] = defaultdict(set)
    for r in conn.execute("""SELECT cm.channel_id, cm.member_id FROM channel_members cm
                             JOIN channels c ON c.id = cm.channel_id WHERE c.kind = 'dm'"""):
        dm_members[r[0]].add(r[1])
    flows: dict[str, int] = defaultdict(int)
    per_day: dict[str, dict[str, int]] = defaultdict(lambda: defaultdict(int))
    for m in conn.execute("""SELECT m.id, m.author_id, m.channel_id, m.created_at FROM messages m
                             WHERE m.created_at >= ? AND m.deleted = 0""", (since,)):
        src = kind(m["author_id"])
        to = mentioned.get(m["id"]) or (dm_members.get(m["channel_id"], set()) - {m["author_id"]})
        targets = {kind(t) for t in to if t != m["author_id"]} or {"channel"}
        for t in targets:
            flows[f"{src}→{t}"] += 1
        if day:
            per_day[day(m["created_at"])][src] += 1
    return {"flows": dict(sorted(flows.items(), key=lambda x: -x[1])),
            "posts_by_day": [{"day": d, **v} for d, v in sorted(per_day.items())]}


def text(s: dict) -> str:
    """The summary for a model to read (the usage MCP tool)."""
    def n(x: float) -> str:
        return f"{x / 1e9:.1f}B" if x >= 1e9 else f"{x / 1e6:.1f}M" if x >= 1e6 else f"{x / 1e3:.0f}k" if x >= 1e3 \
            else str(int(x))

    def tok(b: dict) -> str:
        return (f"{n(b['output'])} out, {n(b['input'] + b['cache_write'])} in, {n(b['cache_read'])} cache reads, "
                f"{b['turns']} calls, {b['active_seconds'] / 3600:.1f} h working")
    t = s["tokens"]
    lines = [f"Usage, last {s['days']} days", f"Tokens: {tok(t['total'])}", "By agent:"]
    lines += [f"  {r['agent']}: {tok(r)}" for r in t["by_agent"][:12]]
    lines += ["By model: " + "; ".join(f"{r['model']} {n(r['output'])} out" for r in t["by_model"]),
              "By machine: " + "; ".join(f"{r['machine']} {r['active_seconds'] / 3600:.1f} h, {n(r['output'])} out"
                                        for r in t["by_machine"]),
              "By day (output tokens): " + ", ".join(f"{r['day'][5:]} {n(r['output'])}" for r in t["by_day"])]
    if s["runs"]:
        lines.append("Woken runs: " + "; ".join(f"@{r['agent']} {r['runs']} ({(r['seconds'] or 0) / 60:.0f} min"
                                                + (f", {r['failed']} failed" if r["failed"] else "") + ")"
                                                for r in s["runs"]))
    flows = s["messages"]["flows"]
    lines.append("Messages: " + ", ".join(f"{k} {v}" for k, v in flows.items()) if flows else "Messages: none")
    return "\n".join(lines)
