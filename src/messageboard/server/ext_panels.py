"""Extensions' panels on the telemetry board (MB-276; James, thread 649 [3962]: "native telemetry blocks as
something extensions can add and configure, and that would be a good place for rota").

- **Which there are:** each `[[panels]]` of an extension on a machine of the workspace (node health), as
  `<extension>/<panel>@<machine>` (`rota/accounts@mac-m4`), so a layout keeps naming the same one when the
  extension goes on another machine. People add them to the layout with a size, as core's own.
- **What they show:** the panel's command, run on that machine as a job, answers as a slash command does
  (`{text, blocks}`): its first chart block is the panel. A `spec` answer works too. Core keeps the
  latest, and asks again when someone looks at the board and it's stale: older than STALE_SECONDS, or
  one of the panel's `refresh` events (the node's heartbeat) has changed since it was made.
"""

from __future__ import annotations

import hashlib
import json

from . import charts, db, ext_commands, names

STALE_SECONDS = 300
ASK_AGAIN_SECONDS = 120          # a refresh that hasn't come back is asked for again after this


def available(registry, conn, workspace_id: int) -> dict[str, dict]:
    out = {}
    for ext_id, m in sorted(ext_commands.manifests(registry, conn, workspace_id).items()):
        machines = ext_commands.machines_with(conn, workspace_id, ext_id) if m.panels else []
        for machine in machines:
            for p in m.panels:
                out[f"{ext_id}/{p.id}@{machine}"] = {
                    "title": f"{p.title} ({machine})" if len(machines) > 1 else p.title,
                    "description": f"{m.extension.name}: {p.description}", "size": p.size, "ext": ext_id,
                    "id": p.id, "machine": machine, "command": p.command, "refresh": p.refresh}
    return out


def _events(conn, machine: str, ext_id: str, names: list[str]) -> str:
    """The panel's refresh events as the machine's node last sent them, as a hash: a change makes it stale."""
    if not names:
        return ""
    got = {}
    for r in conn.execute("SELECT info FROM agents"):
        info = db.loads(r["info"], {}) or {}
        if info.get("hostname") != machine:
            continue
        for e in info.get("extensions") or []:
            if isinstance(e, dict) and e.get("id") == ext_id and isinstance(e.get("events"), dict):
                got = {k: e["events"].get(k) for k in names}
    return hashlib.sha256(json.dumps(got, sort_keys=True, default=str).encode()).hexdigest()[:16]


def specs(registry, conn, workspace_id: int, wanted: list[str]) -> dict[str, dict]:
    """The latest spec of each wanted extension panel there is; a stale one is asked for again."""
    there = available(registry, conn, workspace_id)
    out, now = {}, db.now()
    for pid in wanted:
        p = there.get(pid)
        if p is None:
            continue
        key = (workspace_id, names.machine_number(conn, p["machine"], make=False), p["ext"], p["id"])
        row = conn.execute("""SELECT * FROM extension_panels WHERE workspace_id = ? AND machine_id = ? AND ext = ?
                              AND panel = ?""", key).fetchone()
        seen = _events(conn, p["machine"], p["ext"], p["refresh"])
        if row is not None and row["spec"]:
            out[pid] = db.loads(row["spec"], None)
        stale = row is None or not row["spec"] or now - (row["made_at"] or 0) > STALE_SECONDS or (row["seen"] or "") != seen
        asked = row is not None and row["job"] and now - (row["asked_at"] or 0) < ASK_AGAIN_SECONDS
        if stale and not asked:
            with db.transaction(conn):
                rid = conn.execute("""INSERT INTO requests (kind, params, created_by, machine_id, workspace_id,
                                                            created_at, updated_at)
                                      VALUES (?, '{}', 'telemetry', ?, ?, ?, ?) RETURNING id""",
                                   (p["command"], names.machine_number(conn, p["machine"]), workspace_id, now,
                                    now)).fetchone()[0]
                conn.execute("""INSERT INTO extension_panels (workspace_id, machine_id, ext, panel, job, asked_at, seen)
                                VALUES (?, ?, ?, ?, ?, ?, ?)
                                ON CONFLICT (workspace_id, machine_id, ext, panel) DO UPDATE SET job = excluded.job,
                                    asked_at = excluded.asked_at, seen = excluded.seen""",
                             (workspace_id, names.machine_number(conn, p["machine"]), p["ext"], p["id"], rid, now, seen))
    return out


def spec_of(result) -> dict | None:
    """A panel's chart from its command's answer: the first chart block, else `spec`. Checked by charts.validate_spec."""
    if not isinstance(result, dict):
        return None
    blocks = result.get("blocks") if isinstance(result.get("blocks"), list) else []
    found = next((b.get("spec") for b in blocks if isinstance(b, dict) and b.get("type") == "chart"), None)
    found = found if isinstance(found, dict) else result.get("spec")
    if not isinstance(found, dict):
        return None
    try:
        return charts.validate_spec(found)[0].model_dump(mode="json")
    except charts.ChartError:
        return None


def on_done(conn, request, status: str, result) -> None:
    """A panel's job has finished: keep its chart (a failure keeps the last one)."""
    row = conn.execute("SELECT * FROM extension_panels WHERE job = ?", (request["id"],)).fetchone()
    if row is None:
        return
    spec = spec_of(result) if status == "done" else None
    if spec is not None:
        conn.execute("UPDATE extension_panels SET spec = ?, made_at = ?, job = NULL WHERE job = ?",
                     (db.dumps(spec), db.now(), request["id"]))
    else:
        conn.execute("UPDATE extension_panels SET job = NULL WHERE job = ?", (request["id"],))
