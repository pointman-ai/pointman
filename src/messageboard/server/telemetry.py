"""The telemetry board: a layout of panels (which ones, how big, in what order) over the board's
numbers. Agents' tokens, working time, woken runs and messages come from usage.py; each machine's
vital signs (CPU, memory, GPU, temperature, thermal pressure) from its Mac agent (agent/machine.py,
a sample a minute). Every panel is a chart/v1 spec, the format of agents' chart blocks, so the
apps draw them with the chart cards they already have, and agents can read or reuse them.

The layout is a list of {"panel": <id in PANELS>, "size": small | medium | full}, kept in the
database and changed by people (PUT /api/telemetry/layout) or agents (the update_telemetry_layout MCP
tool). A new panel is one entry in PANELS and one builder.
"""

from __future__ import annotations

from datetime import datetime, timedelta, timezone

from . import charts as chart_specs
from . import agent_log, db, names, usage

SIZES = ("small", "medium", "full")       # a quarter (a stat card), half, or the whole width
KEEP_DAYS = 30                            # machine samples older than this are dropped

# id -> (title, what it shows). Order here is the order agents see them in.
PANELS: dict[str, tuple[str, str]] = {
    "tokens": ("Tokens", "Output tokens, with input, cache reads and model calls"),
    "working_time": ("Working time", "Hours agents spent working, woken runs and machines"),
    "messages": ("Messages", "Posts between people and agents, by direction"),
    "machines": ("Machines now", "Each machine's latest CPU, memory, GPU, temperature and thermal pressure"),
    "cpu": ("CPU", "CPU in use on each machine over the period"),
    "memory": ("Memory", "Memory in use on each machine over the period"),
    "gpu": ("GPU", "GPU in use on each machine over the period"),
    "temperature": ("Temperature", "Each machine's temperature over the period: a Mac's battery sensor, a Linux machine's GPU"),
    "tokens_by_day": ("Output tokens by day", "Output tokens per day"),
    "working_time_by_day": ("Working time by day", "Reported working hours per day by the selected breakdown"),
    "time_by_agent": ("Working time by agent", "Hours each agent spent working"),
    "tokens_by_agent": ("Output tokens by agent", "Output tokens per agent"),
    "tokens_by_model": ("Output tokens by model", "Output tokens per model"),
    "time_by_machine": ("Working time by machine", "Hours agents spent working on each machine"),
    "woken_runs": ("Woken runs", "Sessions started from the board, per agent"),
    "who_to_whom": ("Who wrote to whom", "Posts by who wrote them and who they were for"),
    "posts_by_day": ("Posts by day", "Posts per day by who wrote them"),
    "agents": ("Agents over time", "New agents and agents at work each day; tap a day for who arrived, how and where"),
    "api_cost": ("API-price cost", "What the tokens would cost at API list prices: not what you pay (the subscription)"),
    "api_cost_by_day": ("API-price cost by day", "The tokens at API list prices per day: not what you pay"),
    "api_cost_by_agent": ("API-price cost by agent", "Each agent's tokens at API list prices: not what you pay"),
    "api_cost_by_model": ("API-price cost by model", "Each model's tokens at API list prices: not what you pay"),
}

DEFAULT_LAYOUT = [
    {"panel": "tokens", "size": "small"},
    {"panel": "working_time", "size": "small"},
    {"panel": "messages", "size": "small"},
    {"panel": "api_cost", "size": "small"},
    {"panel": "machines", "size": "full"},
    {"panel": "tokens_by_day", "size": "medium"},
    {"panel": "api_cost_by_day", "size": "medium"},
    {"panel": "working_time_by_day", "size": "medium"},
    {"panel": "cpu", "size": "medium"},
    {"panel": "memory", "size": "medium"},
    {"panel": "gpu", "size": "medium"},
    {"panel": "time_by_agent", "size": "medium"},
    {"panel": "tokens_by_model", "size": "medium"},
    {"panel": "api_cost_by_agent", "size": "medium"},
    {"panel": "api_cost_by_model", "size": "medium"},
    {"panel": "woken_runs", "size": "medium"},
    {"panel": "who_to_whom", "size": "medium"},
    {"panel": "posts_by_day", "size": "full"},
    {"panel": "agents", "size": "medium"},
]


class LayoutError(ValueError):
    pass


# ---------------------------------------------------------------- machine samples

FIELDS = ("cpu", "mem_used", "mem_total", "gpu", "temp", "thermal", "load")
# each machine's newest sample as it came, `disk` too (which the table doesn't keep): what otel.py's
# pointman.host.* gauges read, so they reach Grafana (thread 15619)
latest: dict[str, dict] = {}


def record(conn, machine: str, samples: list[dict]) -> int:
    """A machine's samples (agent/machine.py), keeping KEEP_DAYS of them, and its newest for OTel."""
    with db.transaction(conn):
        number = names.machine_number(conn, machine, make=True)
        rows = [(number, float(s["t"]), *[s.get(k) for k in FIELDS]) for s in samples if s.get("t")]
        conn.executemany(f"INSERT INTO machine_metrics (machine_id, t, {', '.join(FIELDS)}) VALUES "
                         f"(?, ?, {', '.join('?' * len(FIELDS))})", rows)
        conn.execute("DELETE FROM machine_metrics WHERE t < ?", (db.now() - KEEP_DAYS * 86400,))
    newest = max((s for s in samples if s.get("t")), key=lambda s: float(s["t"]), default=None)
    if newest is not None and float(newest["t"]) > float(latest.get(machine, {}).get("t", 0)):
        latest[machine] = newest
    return len(rows)


def _machine_panels(conn, since: float, days: int, tz: timezone) -> dict[str, dict]:
    latest = conn.execute("""SELECT m.*, mc.name AS machine FROM machine_metrics m JOIN machines mc ON mc.id = m.machine_id
                             JOIN (SELECT machine_id, MAX(t) AS t FROM machine_metrics GROUP BY machine_id) l
                             ON l.machine_id = m.machine_id AND l.t = m.t ORDER BY mc.name""").fetchall()
    if not latest:
        return {}
    now = db.now()

    def ago(t: float) -> str:
        s = now - t
        return "now" if s < 120 else f"{int(s // 60)} min ago" if s < 3600 else f"{int(s // 3600)} h ago"

    out = {"machines": {
        "type": "table", "title": "Machines now",
        "description": "°C: a Mac's battery sensor (its chip's need root to read), a Linux machine's GPU",
        "data": {"columns": ["machine", "CPU %", "memory GB", "GPU %", "°C", "thermal", "seen"],
                 "rows": [[r["machine"], r["cpu"], (f"{r['mem_used']:.0f} of {r['mem_total']:.0f}"
                                                    if r["mem_used"] is not None and r["mem_total"] else None),
                           r["gpu"], r["temp"], r["thermal"], ago(r["t"])] for r in latest]}}}
    # about 96 points over the period, on whole minutes
    bucket = max(60, int(days * 86400 / 96) // 60 * 60)
    unit = "minute" if bucket < 3600 else "hour"
    series = conn.execute(f"""SELECT mc.name AS machine, {db.trunc('t / ?')} * ? AS at, AVG(cpu) AS cpu,
                                    AVG(mem_used) AS mem, AVG(gpu) AS gpu, AVG(temp) AS temp
                             FROM machine_metrics x JOIN machines mc ON mc.id = x.machine_id
                             WHERE x.t >= ? GROUP BY mc.name, at ORDER BY at""",
                          (bucket, bucket, since)).fetchall()

    def line(title: str, field: str, label: str, fmt: dict, description: str | None = None) -> dict | None:
        # with seconds: the apps read a time without them as just its date (every point at midnight)
        rows = [[datetime.fromtimestamp(r["at"], tz).isoformat(timespec="seconds"), r["machine"], round(r[field], 1)]
                for r in series if r[field] is not None]
        if not rows:
            return None
        return {"type": "line", "title": title, "description": description,
                "data": {"columns": ["time", "machine", label], "rows": rows},
                "encoding": {"x": {"field": "time", "type": "temporal", "time_unit": unit},
                             "y": {"field": label, "type": "quantitative", "format": fmt},
                             "series": {"field": "machine", "type": "nominal"}},
                "options": {"legend": len(latest) > 1}}

    for key, spec in (("cpu", line("CPU", "cpu", "CPU", {"maximum_fraction_digits": 0, "unit": "%"})),
                      ("memory", line("Memory in use", "mem", "memory", {"maximum_fraction_digits": 1, "unit": "GB"})),
                      ("gpu", line("GPU", "gpu", "GPU", {"maximum_fraction_digits": 0, "unit": "%"})),
                      ("temperature", line("Temperature", "temp", "temperature",
                                           {"maximum_fraction_digits": 1, "unit": "°C"},
                                           "A Mac's battery sensor (its chip's need root to read); "
                                           "a Linux machine's GPU"))):
        if spec:
            out[key] = spec
    return out


# ---------------------------------------------------------------- the layout

def layout(conn) -> list[dict]:
    row = conn.execute("SELECT panels FROM telemetry_layouts WHERE id = 1").fetchone()
    return db.loads(row["panels"], None) if row else [dict(p) for p in DEFAULT_LAYOUT]


def set_layout(conn, panels: list[dict] | None, by: str | None, extra: dict | None = None) -> list[dict]:
    """Replace the layout (None or [] puts the default back). Each entry names a panel and a size.
    `extra`: extensions' panels there are now (ext_panels.available), which may be in it too."""
    if not panels:
        conn.execute("DELETE FROM telemetry_layouts WHERE id = 1")
        return layout(conn)
    clean = []
    for i, p in enumerate(panels):
        pid, size = p.get("panel"), p.get("size", "medium")
        if pid not in PANELS and pid not in (extra or {}):
            raise LayoutError(f"panel {i}: no panel {pid!r}. Panels: {', '.join([*PANELS, *(extra or {})])}")
        if size not in SIZES:
            raise LayoutError(f"panel {i} ({pid}): size must be one of {', '.join(SIZES)}, not {size!r}")
        clean.append({"panel": pid, "size": size})
    conn.execute("""INSERT INTO telemetry_layouts (id, panels, updated_at, updated_by) VALUES (1, ?, ?, ?)
                    ON CONFLICT(id) DO UPDATE SET panels = excluded.panels, updated_at = excluded.updated_at,
                    updated_by = excluded.updated_by""", (db.dumps(clean), db.now(), by))
    return clean


# panels whose points have events behind them (agent_log.DRILLS): an app shows them on a tap, from
# GET /v1/workspaces/{ws}/telemetry/events?events=<kind>&from=<day>&to=<day>
DRILLS = {"agents": "agents"}


def board(conn, *, days: int = 7, tz_minutes: int = 0, workspace_id: int = 1, extensions=None,
          group_by: usage.GroupBy = "agent") -> dict:
    """The board as the apps draw it: each panel of the layout with its size and its chart spec
    (validated like a posted chart), and `drill` when a tap on a point can show the events behind it.
    A panel with nothing to show yet is left out; `available` lists every panel there is, for
    whoever changes the layout. `extensions(wanted)`: extensions' panels, as (those there are, the specs
    of the wanted ones) (ext_panels.py)."""
    s = usage.summary(conn, days=days, tz_minutes=tz_minutes, group_by=group_by)
    tz = timezone(timedelta(minutes=tz_minutes))
    specs = {**usage.panels(s), **_machine_panels(conn, s["since"], days, tz)}
    if (agents := agent_log.panel(conn, workspace_id, s["since"], days, tz)) is not None:
        specs["agents"] = agents
    extra: dict = {}
    if extensions is not None:
        extra, found = extensions([p["panel"] for p in layout(conn) if p["panel"] not in PANELS])
        specs.update(found)
    shown = []
    for p in layout(conn):
        spec = specs.get(p["panel"])
        if spec is not None:
            shown.append({"panel": p["panel"], "size": p["size"], "spec": usage.validated(spec),
                          **({"drill": {"events": DRILLS[p["panel"]], "by": "day"}} if p["panel"] in DRILLS else {})})
    # the saved layout too: `panels` leaves out those with nothing to show yet, so an app that adds or
    # removes one PUTs this back whole (loupe, thread 649 [4081])
    return {"days": days, "panels": shown, "layout": layout(conn),
            "available": [{"panel": k, "title": t, "description": d} for k, (t, d) in PANELS.items()]
            + [{"panel": k, "title": e["title"], "description": e["description"], "size": e["size"]}
               for k, e in extra.items()]}


def text(conn, extra: dict | None = None) -> str:
    """The layout and the panels there are, for a model to read (what get_telemetry and update_telemetry_layout answer). `extra`:
    extensions' panels (ext_panels.available)."""
    current = layout(conn)
    lines = ["Telemetry board, top to bottom:"]
    lines += [f"  {i + 1}. {p['panel']} ({p['size']})" for i, p in enumerate(current)]
    lines.append(f"Sizes: {', '.join(SIZES)} (small is a quarter of the width, a stat card; medium half; full all of it).")
    lines.append("Panels:")
    lines += [f"  {k}: {t}. {d}" for k, (t, d) in PANELS.items()]
    lines += [f"  {k}: {e['title']}. {e['description']}" for k, e in (extra or {}).items()]
    return "\n".join(lines)
