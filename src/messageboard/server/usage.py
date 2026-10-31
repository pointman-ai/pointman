"""Usage across the board's agents and machines: tokens, working time and messages.

Each machine's agent reads the transcripts its coding agents write (agent/usage.py) and
reports, per session, quarter hour and model, the tokens used and the time spent working. The board
knows the rest itself: woken runs (agent_runs) and who wrote to whom (messages, mentions).
summary() puts it together for GET /api/usage and the get_usage MCP tool, and charts() draws it
as chart/v1 specs (the format of agents' chart blocks), so the apps' dashboard is the chart
cards they already draw.
"""

from __future__ import annotations

from collections import defaultdict
from datetime import datetime, timedelta, timezone
from typing import Literal

from . import charts as chart_specs
from . import db, names, notes, prices

TOKENS = ("input", "output", "cache_read", "cache_write")
GroupBy = Literal["agent", "model", "client", "machine", "total"]
GROUPS = ("agent", "model", "client", "machine", "total")
QUARTER = 900       # machines report usage per quarter hour, and Today is drawn in them


def record(conn, machine: str, rows: list[dict]) -> int:
    """A machine's totals for some (session, hour, model) buckets, replacing what it sent before
    (totals, not increments, so a report that's sent twice counts once)."""
    t = db.now()
    with db.transaction(conn):
        number = names.machine_number(conn, machine, make=True)
        for r in rows:
            conn.execute("""INSERT INTO usage (machine_id, session_id, hour, model, tool, cwd, input, output,
                                              cache_read, cache_write, turns, active_seconds, updated_at)
                            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                            ON CONFLICT (machine_id, session_id, hour, model) DO UPDATE SET tool = excluded.tool,
                                cwd = excluded.cwd, input = excluded.input, output = excluded.output,
                                cache_read = excluded.cache_read, cache_write = excluded.cache_write,
                                turns = excluded.turns, active_seconds = excluded.active_seconds,
                                updated_at = excluded.updated_at""",
                         (number, r["session_id"], float(r["hour"]), r.get("model") or "?", r.get("tool") or "claude",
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


def summary(conn, *, days: int = 7, tz_minutes: int = 0, group_by: GroupBy | None = None) -> dict:
    """The last `days` days: tokens by agent, model, machine and day; time spent working by
    machine and agent (and woken runs); messages by who wrote to whom. Days are in the
    viewer's time zone (tz_minutes east of UTC)."""
    if group_by is not None and group_by not in GROUPS:
        raise ValueError(f"group_by must be one of {', '.join(GROUPS)}")
    now = db.now()
    tz = timezone(timedelta(minutes=tz_minutes))
    start = datetime.fromtimestamp(now, tz).replace(hour=0, minute=0, second=0, microsecond=0) - timedelta(days=days - 1)
    since = start.timestamp()

    def day(t: float) -> str:
        return datetime.fromtimestamp(t, tz).strftime("%Y-%m-%d")

    def slot(t: float) -> str:
        """The quarter hour since the period's midnight that a time falls in, as an ISO time with
        seconds (the apps read a time without them as just its date)."""
        return datetime.fromtimestamp(since + max(0.0, t - since) // QUARTER * QUARTER, tz).isoformat(timespec="seconds")

    agents = _agents(conn)

    def who(session_id: str, cwd: str | None) -> str:
        if session_id in agents:
            return "@" + agents[session_id]
        return (cwd or "?").rstrip("/").rsplit("/", 1)[-1] + " (not on the board)"

    def blank() -> dict:
        return {**dict.fromkeys(TOKENS, 0), "turns": 0, "active_seconds": 0.0, "api_usd": 0.0}

    by = {k: defaultdict(blank) for k in ("agent", "model", "machine", "day", "time", "tool")}
    grouped = defaultdict(lambda: defaultdict(blank))
    total = blank()
    unpriced: set[str] = set()
    # a row is a quarter hour (an hour from agents before quarters, which reported on the hour)
    for r in conn.execute(f"SELECT *, {names.machine_named('machine_id')} FROM usage WHERE hour > ?",
                          (since - QUARTER,)):
        keys = {"agent": who(r["session_id"], r["cwd"]), "model": r["model"], "machine": r["machine"],
                "day": day(max(r["hour"], since)), "time": slot(r["hour"]), "tool": r["tool"]}
        # what these tokens would cost at API list prices (prices.py): not what's paid
        usd = prices.api_usd(r["model"], r["input"], r["output"], r["cache_read"], r["cache_write"])
        if usd is None and any(r[k] for k in TOKENS):
            unpriced.add(r["model"])
        buckets = [total, *(by[k][v] for k, v in keys.items())]
        if group_by and group_by != "total":
            dimension = "tool" if group_by == "client" else group_by
            buckets.append(grouped[keys["time" if days == 1 else "day"]][keys[dimension]])
        for bucket in buckets:
            for k in TOKENS + ("turns",):
                bucket[k] += r[k]
            bucket["active_seconds"] += r["active_seconds"]
            bucket["api_usd"] += usd or 0.0

    def rows(kind: str, sort: str = "output") -> list[dict]:
        out = [{kind: k, **v} for k, v in by[kind].items()]
        return sorted(out, key=lambda x: x[kind]) if kind == "day" else sorted(out, key=lambda x: -x[sort])

    runs = [dict(r) for r in conn.execute(
        """SELECT m.handle AS agent, COUNT(*) AS runs, SUM(COALESCE(r.finished_at, ?) - r.started_at) AS seconds,
                  SUM(CASE WHEN r.status = 'failed' THEN 1 ELSE 0 END) AS failed
           FROM agent_runs r JOIN members m ON m.id = r.member_id WHERE r.started_at >= ?
           GROUP BY m.handle ORDER BY seconds DESC""", (now, since))]
    out = {"days": days, "since": since, "tokens": {"total": total, "by_agent": rows("agent"),
                                                     "by_model": rows("model"), "by_machine": rows("machine"),
                                                     "by_tool": rows("tool"), "by_day": rows("day"),
                                                     "unpriced": sorted(unpriced), "prices_as_of": prices.AS_OF},
           "runs": runs, "messages": messages(conn, since, day, slot if days == 1 else None),
           # the board's notes' writer: core's own API spend, paid at the Batches API's price (notes.py)
           "notes": notes.spend(conn, since, day)}
    if days == 1:       # today: every quarter hour since midnight (a day is one bar)
        slots = [slot(since + i * QUARTER) for i in range(int((now - since) // QUARTER) + 1)]
        out["tokens"]["by_time"] = [{"time": h, **by["time"].get(h, blank())} for h in slots]
    if group_by is not None:
        # Only telemetry needs this cross-tab; the usage API keeps its existing summary shape.
        out["group_by"] = group_by
        out["tokens"]["grouped"] = {at: dict(groups) for at, groups in grouped.items()}
    out["charts"] = charts(out)
    return out


COMPACT = {"notation": "compact", "maximum_fraction_digits": 1}
USD = {"style": "currency", "currency": "USD", "maximum_fraction_digits": 0}
NOT_PAID = "at API list prices: what these tokens would cost on the API, not what you pay (the subscription)"
HOURS = {"maximum_fraction_digits": 1, "unit": "h"}
TOP = 10        # agents in a ranking (the rest are in the MCP tool's text)


def charts(s: dict) -> list[dict]:
    """The dashboard as chart/v1 specs, each validated (and filled in) like a posted chart, in
    their default order: headline numbers, tokens by day, where the working time and tokens went,
    woken runs, and who wrote to whom. (The telemetry board arranges the same panels: telemetry.py.)"""
    return [validated(spec) for spec in panels(s).values()]


def validated(spec: dict) -> dict:
    chart, _ = chart_specs.validate_spec(spec)
    return chart.model_dump(mode="json")


def panels(s: dict) -> dict[str, dict]:
    """The usage panels by id (telemetry.PANELS), as unvalidated chart/v1 specs; one with nothing
    to show isn't there."""
    t, period = s["tokens"], "today" if s["days"] == 1 else f"last {s['days']} days"
    unit = "time" if "by_time" in t else "day"          # today every 15 minutes, longer periods by day
    every = "every 15 minutes" if unit == "time" else "by day"
    axis = {"field": unit, "type": "temporal", "time_unit": "minute" if unit == "time" else "day"}
    total = t["total"]
    flows = {k: v for k, v in s["messages"]["flows"].items() if "mac" not in k}     # not the Mac's dailies
    runs = sum(r["runs"] for r in s["runs"])

    def stat(title: str, label: str, value: float, fmt: dict, extra: list[tuple[str, str, float, dict | None]]):
        return {"type": "stat", "title": title, "data": {
                    "columns": ["what", "value", *[k for k, _, _, _ in extra]],
                    "rows": [[label, value, *[v for _, _, v, _ in extra]]]},
                "encoding": {"y": {"field": "value", "type": "quantitative", "format": fmt},
                             "label": {"field": "what", "type": "nominal"}},
                "tooltip": {"fields": [{"field": k, "label": name, **({"format": f} if f else {})}
                                       for k, name, _, f in extra]}}

    def ranking(title: str, label: str, rows: list[tuple[str, float]], unit: str, fmt: dict) -> dict:
        rows = [[name, round(v, 1)] for name, v in rows if v][:TOP]
        return {"type": "bar", "title": title, "description": f"{label}, {period}",
                "data": {"columns": [label, unit], "rows": rows},
                "encoding": {"x": {"field": unit, "type": "quantitative", "label": unit, "format": fmt},
                             "y": {"field": label, "type": "nominal"}},
                "options": {"legend": False}}

    def time_series(title: str, description: str, metric: str, label: str, fmt: dict,
                    divisor: float = 1) -> dict:
        group_by = s.get("group_by", "total")
        grouped = t.get("grouped", {})
        encoding = {"x": axis, "y": {"field": label, "type": "quantitative", "format": fmt}}
        if group_by == "total":
            rows = [[r[unit], r[metric] / divisor] for r in t[f"by_{unit}"]]
            return {"type": "bar", "title": title, "description": description,
                    "data": {"columns": [unit, label], "rows": rows}, "encoding": encoding,
                    "options": {"legend": False}}
        totals = defaultdict(float)
        for groups in grouped.values():
            for name, tally in groups.items():
                totals[name] += tally[metric]
        # Each metric ranks the whole period independently, with a stable tie break.
        ranked = sorted((name for name in totals if totals[name]), key=lambda name: (-totals[name], name))
        top = ranked[:5]
        remaining = set(ranked[5:])
        other = "Other"
        while other in top:
            other += " (remaining)"
        names = top + ([other] if remaining else [])
        rows = []
        for r in t[f"by_{unit}"]:
            groups = grouped.get(r[unit], {})
            for name in names:
                amount = (sum(groups.get(k, {}).get(metric, 0) for k in sorted(remaining))
                          if remaining and name == other else groups.get(name, {}).get(metric, 0))
                rows.append([r[unit], name, amount / divisor])
        encoding["series"] = {"field": group_by, "type": "nominal"}
        return {"type": "bar", "title": title, "description": description + f", by {group_by}",
                "data": {"columns": [unit, group_by, label], "rows": rows}, "encoding": encoding,
                "options": {"stacked": True, "legend": True}}

    specs = {
        "tokens": stat("Tokens", "output tokens", total["output"], COMPACT, [
            ("input", "Input", total["input"] + total["cache_write"], COMPACT),
            ("cache", "Cache reads", total["cache_read"], COMPACT),
            ("calls", "Model calls", total["turns"], None)]),
        "working_time": stat("Working time", "hours agents spent working", total["active_seconds"] / 3600, HOURS, [
            ("runs", "Woken runs", runs, None),
            ("machines", "Machines", len(t["by_machine"]), None)]),
        "messages": stat("Messages", "posts between people and agents", sum(flows.values()), {}, [
            ("p2a", "Person → agent", flows.get("person→agent", 0), None),
            ("a2p", "Agent → person", flows.get("agent→person", 0), None),
            ("a2a", "Agent → agent", flows.get("agent→agent", 0), None)]),
        "tokens_by_day": time_series(f"Output tokens {every}", f"Output tokens {every}, {period}",
                                     "output", "output tokens", COMPACT),
        "working_time_by_day": time_series(f"Working time {every}",
                                           f"Reported working time {every}, {period}"
                                           + ("; model time uses the reported per-model attribution, "
                                              "not elapsed session time" if s.get("group_by") == "model" else ""),
                                           "active_seconds", "hours", HOURS, 3600),
        "time_by_agent": ranking("Working time by agent", "agent",
                [(r["agent"], r["active_seconds"] / 3600) for r in t["by_agent"]
                 if not r["agent"].endswith("(not on the board)")] or
                [(r["agent"], r["active_seconds"] / 3600) for r in t["by_agent"]], "hours", HOURS),
        "tokens_by_agent": ranking("Output tokens by agent", "agent", [(r["agent"], r["output"]) for r in t["by_agent"]],
                "output tokens", COMPACT),
        "tokens_by_model": ranking("Output tokens by model", "model", [(r["model"], r["output"]) for r in t["by_model"]],
                                   "output tokens", COMPACT),
        # the same tokens at API list prices: always labelled as not what's paid
        "api_cost": {**stat("API-price cost (not what you pay)", "if these tokens were paid for on the API",
                            total["api_usd"], USD, [("calls", "Model calls", total["turns"], None)]),
                     "description": f"{NOT_PAID}, {period}. Prices as of {t['prices_as_of']}"
                                    + (f"; not priced: {', '.join(t['unpriced'])}" if t["unpriced"] else "")},
        "api_cost_by_day": time_series(f"API-price cost {every} (not what you pay)",
                                       f"What each {'quarter hour' if unit == 'time' else 'day'}'s tokens would "
                                       f"cost {NOT_PAID}, {period}", "api_usd", "USD at API prices", USD),
        "api_cost_by_agent": {**ranking("API-price cost by agent (not what you pay)", "agent",
                                        sorted(((r["agent"], r["api_usd"]) for r in t["by_agent"]), key=lambda x: -x[1]),
                                        "USD at API prices", USD),
                              "description": f"Each agent's tokens {NOT_PAID}, {period}"},
        "api_cost_by_model": {**ranking("API-price cost by model (not what you pay)", "model",
                                        sorted(((r["model"], r["api_usd"]) for r in t["by_model"]), key=lambda x: -x[1]),
                                        "USD at API prices", USD),
                              "description": f"Each model's tokens {NOT_PAID}, {period}"},
    }
    if len(t["by_machine"]) > 1:
        specs["time_by_machine"] = ranking("Working time by machine", "machine",
                                           [(r["machine"], r["active_seconds"] / 3600) for r in t["by_machine"]],
                                           "hours", HOURS)
    if s["runs"]:
        specs["woken_runs"] = {"type": "table", "title": "Woken runs", "description": f"Sessions started from the board, {period}",
                      "data": {"columns": ["agent", "runs", "minutes", "failed"],
                               "rows": [["@" + r["agent"], r["runs"], round((r["seconds"] or 0) / 60),
                                         r["failed"] or 0] for r in s["runs"][:TOP]]}}
    if flows:
        specs["who_to_whom"] = ranking("Who wrote to whom", "from → to", list(flows.items()), "posts", {})
    per = s["messages"].get(f"posts_by_{unit}") or []
    if per:
        specs["posts_by_day"] = {"type": "bar", "title": f"Posts {every}",
                      "description": f"Posts {every} by who wrote them, {period}",
                      "data": {"columns": [unit, "from", "posts"],
                               "rows": [[d[unit], k, d[k]] for d in per for k in ("person", "agent", "mac")
                                        if d.get(k)]},
                      "encoding": {"x": axis,
                                   "y": {"field": "posts", "type": "quantitative"},
                                   "series": {"field": "from", "type": "nominal"}},
                      "options": {"stacked": True}}
    return specs


def messages(conn, since: float, day=None, slot=None) -> dict:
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
    per_slot: dict[str, dict[str, int]] = defaultdict(lambda: defaultdict(int))
    for m in conn.execute("""SELECT m.id, m.author_id, m.channel_id, m.created_at FROM messages m
                             WHERE m.created_at >= ? AND m.deleted = 0""", (since,)):
        src = kind(m["author_id"])
        to = mentioned.get(m["id"]) or (dm_members.get(m["channel_id"], set()) - {m["author_id"]})
        targets = {kind(t) for t in to if t != m["author_id"]} or {"channel"}
        for t in targets:
            flows[f"{src}→{t}"] += 1
        if day:
            per_day[day(m["created_at"])][src] += 1
        if slot:
            per_slot[slot(m["created_at"])][src] += 1
    out = {"flows": dict(sorted(flows.items(), key=lambda x: -x[1])),
           "posts_by_day": [{"day": d, **v} for d, v in sorted(per_day.items())]}
    if slot:
        out["posts_by_time"] = [{"time": h, **v} for h, v in sorted(per_slot.items())]
    return out


def text(s: dict) -> str:
    """The summary for a model to read (the usage MCP tool)."""
    def n(x: float) -> str:
        return f"{x / 1e9:.1f}B" if x >= 1e9 else f"{x / 1e6:.1f}M" if x >= 1e6 else f"{x / 1e3:.0f}k" if x >= 1e3 \
            else str(int(x))

    def tok(b: dict) -> str:
        return (f"{n(b['output'])} out, {n(b['input'] + b['cache_write'])} in, {n(b['cache_read'])} cache reads, "
                f"{b['turns']} calls, {b['active_seconds'] / 3600:.1f} h working")
    t = s["tokens"]
    lines = [f"Usage, last {s['days']} days", f"Tokens: {tok(t['total'])}",
             f"At API list prices these tokens would cost ${t['total']['api_usd']:,.0f} (not what's paid: the "
             f"sessions run on the subscription; prices as of {t['prices_as_of']}"
             + (f"; not priced: {', '.join(t['unpriced'])}" if t["unpriced"] else "") + ")", "By agent:"]
    lines += [f"  {r['agent']}: {tok(r)}" for r in t["by_agent"][:12]]
    lines += ["By model: " + "; ".join(f"{r['model']} {n(r['output'])} out" for r in t["by_model"]),
              "By machine: " + "; ".join(f"{r['machine']} {r['active_seconds'] / 3600:.1f} h, {n(r['output'])} out"
                                        for r in t["by_machine"]),
              ("Every 15 minutes (output tokens): " + ", ".join(f"{r['time'][11:16]} {n(r['output'])}"
                                                                 for r in t["by_time"] if r["output"]) if "by_time" in t else
               "By day (output tokens): " + ", ".join(f"{r['day'][5:]} {n(r['output'])}" for r in t["by_day"]))]
    if s["runs"]:
        lines.append("Woken runs: " + "; ".join(f"@{r['agent']} {r['runs']} ({(r['seconds'] or 0) / 60:.0f} min"
                                                + (f", {r['failed']} failed" if r["failed"] else "") + ")"
                                                for r in s["runs"]))
    flows = s["messages"]["flows"]
    lines.append("Messages: " + ", ".join(f"{k} {v}" for k, v in flows.items()) if flows else "Messages: none")
    return "\n".join(lines)
