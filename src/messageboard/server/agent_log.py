"""Agents over time (MB-54; James, thread 649 [2270]): every new agent, however it arrives, is in the
audit, and telemetry charts them by day, down to the events behind each point.

- **Arrivals:** `agent.spawn` (a /spawn, spawning.py), `agent.join` (a session registering itself under
  an automatic name, sessions.py; `mb member add`, admin.py), with who, how, the machine and folder.
  `agent.despawn` and `member.rename` too. Agents made before the log are still counted, from when
  their member was made.
- **The panel** (telemetry "agents"): new agents and agents at work (posted or ran) per day.
- **Drilling down:** a panel can name the events behind its points (`drill`); `events()` lists them for
  a range of days, newest first. Built for any panel: a new kind of drill is one entry in DRILLS.
"""

from __future__ import annotations

from datetime import datetime, timedelta, timezone

from . import db, names

WHAT = {"agent.join": "joined", "agent.spawn": "spawned", "agent.despawn": "despawned", "member.rename": "renamed"}


def _day(t: float, tz: timezone) -> str:
    return datetime.fromtimestamp(t, tz).strftime("%Y-%m-%d")


def _hour(t: float, tz: timezone) -> str:
    """The hour a time falls in, as an ISO time with seconds (the apps read one without them as a date)."""
    return datetime.fromtimestamp(t, tz).replace(minute=0, second=0, microsecond=0).isoformat(timespec="seconds")


def per_day(conn, workspace_id: int, since: float, tz: timezone, *, hourly: bool = False) -> list[dict]:
    """[{day, new, active}] from `since`: agents made that day, and agents that posted or ran. With
    `hourly`, by the hour instead (the day view), its key still "day"."""
    bucket = _hour if hourly else _day
    new: dict[str, int] = {}
    for (t,) in conn.execute("""SELECT m.created_at FROM members m JOIN workspace_members wm ON wm.member_id = m.id
                                WHERE wm.workspace_id = ? AND m.kind = 'agent' AND m.created_at >= ?""",
                             (workspace_id, since)):
        new[bucket(t, tz)] = new.get(bucket(t, tz), 0) + 1
    active: dict[str, set[int]] = {}
    for who, t in conn.execute("""SELECT x.author_id, x.created_at FROM messages x JOIN members m ON m.id = x.author_id
                                  JOIN channels c ON c.id = x.channel_id
                                  WHERE c.workspace_id = ? AND m.kind = 'agent' AND x.created_at >= ?""",
                               (workspace_id, since)):
        active.setdefault(bucket(t, tz), set()).add(who)
    for who, t in conn.execute("""SELECT r.member_id, r.started_at FROM agent_runs r
                                  JOIN workspace_members wm ON wm.member_id = r.member_id
                                  WHERE wm.workspace_id = ? AND r.started_at >= ?""", (workspace_id, since)):
        active.setdefault(bucket(t, tz), set()).add(who)
    days = sorted(set(new) | set(active))
    return [{"day": d, "new": new.get(d, 0), "active": len(active.get(d, ()))} for d in days]


def panel(conn, workspace_id: int, since: float, days: int, tz: timezone) -> dict | None:
    """The "agents" telemetry panel, a chart/v1 spec; None with nothing to show."""
    hourly = days == 1          # the day view: by the hour (a line through one day's point drew nothing)
    rows = per_day(conn, workspace_id, since, tz, hourly=hourly)
    if not rows:
        return None
    unit, every = ("time", "each hour today") if hourly else ("day", f"each day, last {days} days")
    return {"type": "bar", "title": "Agents over time",
            "description": f"New agents and agents at work {every}. Tap one for who arrived, how and where.",
            "data": {"columns": [unit, "agents", "count"],
                     "rows": [[r["day"], k, r[k]] for r in rows for k in ("active", "new")]},
            "encoding": {"x": {"field": unit, "type": "temporal", "time_unit": "minute" if hourly else "day"},
                         "y": {"field": "count", "type": "quantitative"},
                         "series": {"field": "agents", "type": "nominal"}},
            "options": {"stacked": False}}


def agent_events(conn, workspace_id: int, start: float, end: float) -> list[dict]:
    """Agents arriving, leaving and renamed between start and end, newest first."""
    seen = {}

    def handle(member_id):
        if member_id not in seen:
            row = conn.execute("SELECT handle FROM members WHERE id = ?", (member_id,)).fetchone()
            seen[member_id] = row[0] if row else None
        return seen[member_id]

    out, logged = [], set()
    for r in conn.execute(f"""SELECT at, member_id, action, target, detail FROM audit WHERE workspace_id = ?
                              AND at >= ? AND at < ? AND action IN ({','.join('?' * len(WHAT))}) ORDER BY at DESC""",
                          (workspace_id, start, end, *WHAT)):
        d = db.loads(r["detail"], {}) or {}
        agent = (r["target"] or "").lstrip("@")
        if r["action"] in ("agent.join", "agent.spawn"):
            logged.add(agent)
        out.append({"at": r["at"], "what": WHAT[r["action"]], "agent": agent, "by": handle(r["member_id"]),
                    "how": d.get("how") or ("/spawn" if r["action"] == "agent.spawn" else None),
                    "machine": d.get("machine"), "folder": d.get("folder") or d.get("dir") or d.get("cwd"),
                    "channel": d.get("channel"), "old": d.get("old")})      # where it was spawned
    # agents made before the log (or by a path that doesn't log): from their member
    for m in conn.execute(f"""SELECT m.handle, m.created_at, {names.machine_named('m.machine_id')}, m.cwd,
                              p.handle AS parent FROM members m
                             JOIN workspace_members wm ON wm.member_id = m.id LEFT JOIN members p ON p.id = m.parent_id
                             WHERE wm.workspace_id = ? AND m.kind = 'agent' AND m.created_at >= ? AND m.created_at < ?""",
                          (workspace_id, start, end)):
        if m["handle"] not in logged:
            out.append({"at": m["created_at"], "what": "joined", "agent": m["handle"], "by": m["parent"],
                        "how": "session" if m["parent"] else None, "machine": m["machine"], "folder": m["cwd"],
                        "channel": None, "old": None})
    return sorted(out, key=lambda e: -e["at"])


DRILLS = {"agents": agent_events}


def events(conn, workspace_id: int, kind: str, first: str, last: str, tz_minutes: int = 0) -> list[dict]:
    """The events behind a panel's points, from day `first` to day `last` (YYYY-MM-DD, the viewer's
    time zone), newest first."""
    if kind not in DRILLS:
        raise ValueError(f"no events {kind!r}: one of {', '.join(DRILLS)}")
    tz = timezone(timedelta(minutes=tz_minutes))
    try:
        start = datetime.strptime(first, "%Y-%m-%d").replace(tzinfo=tz)
        end = datetime.strptime(last, "%Y-%m-%d").replace(tzinfo=tz) + timedelta(days=1)
    except ValueError:
        raise ValueError("from and to are days, YYYY-MM-DD") from None
    if end <= start or end - start > timedelta(days=92):
        raise ValueError("from is before to, at most 92 days apart")
    return DRILLS[kind](conn, workspace_id, start.timestamp(), end.timestamp())
