"""Each machine's node.toml as its node last reported it (MB-782, docs/dev/keep-awake.md): NodeSettings, its version (a
hash of the file) and KeepAwakeStatus, from the node's offer on the stream (its hello and each update) and from a
node.settings.update job's result. Core keeps a copy for the apps, which show an offline machine's page from it; the
file on the machine stays the truth. Kept per workspace and machine, as node health is."""

from __future__ import annotations

import json

from google.protobuf import json_format

from . import db, names

MAX_VERSION = 200      # NodeOffer.settings_version's limit
KIND = "node.settings.update"      # the job that changes node.toml (typed/nodes.py)
TOO_OLD = "this machine's node is too old to change its settings from here: update it"
# A claim's WHERE (stream.py, POST /api/requests/claim): a machine's next settings change stays in core while an
# earlier one is out, as the node runs each job as its own task and two sent together could write node.toml in either
# order. Its two ?s are KIND. A running one that never answers fails at its timeout, so the next waits that long at most
ONE_AT_A_TIME = ("NOT (requests.kind = ? AND EXISTS (SELECT 1 FROM requests AS earlier WHERE earlier.kind = ? "
                 "AND earlier.status = 'running' AND earlier.machine_id = requests.machine_id))")


def as_json(msg) -> dict:
    """A message as the standard JSON kept here."""
    return json_format.MessageToDict(msg)


def keep(conn, workspace_id: int, machine: str, *, settings: dict | None = None, version: str | None = None,
         awake: dict | None = None) -> None:
    """What a node reported of its machine's node.toml: each of the three given replaces the one kept, and one not
    given (a report from a node that doesn't send it) stays as it was."""
    if settings is None and version is None and awake is None:
        return
    number = names.machine_number(conn, machine, make=True)
    conn.execute("""INSERT INTO node_settings (workspace_id, machine_id, settings, version, awake, reported_at)
                    VALUES (?, ?, ?, ?, ?, ?)
                    ON CONFLICT (workspace_id, machine_id) DO UPDATE SET
                        settings = COALESCE(excluded.settings, node_settings.settings),
                        version = COALESCE(excluded.version, node_settings.version),
                        awake = COALESCE(excluded.awake, node_settings.awake),
                        reported_at = excluded.reported_at""",
                 (workspace_id, number, db.dumps(settings), version[:MAX_VERSION] if version is not None else None,
                  db.dumps(awake), db.now()))


def kept(conn, workspace_id: int, machines: list[str] | None = None) -> dict[str, dict]:
    """machine -> {settings, version, awake} as last reported (settings and awake their standard JSON, or None), for
    these machines, or every one of the workspace's."""
    if machines is not None and not (machines := [m for m in machines if m]):
        return {}
    where = f"AND mc.name IN ({','.join('?' * len(machines))})" if machines is not None else ""
    return {r["machine"]: {"settings": db.loads(r["settings"]), "version": r["version"], "awake": db.loads(r["awake"])}
            for r in conn.execute(f"""SELECT mc.name AS machine, s.settings, s.version, s.awake FROM node_settings s
                                      JOIN machines mc ON mc.id = s.machine_id
                                      WHERE s.workspace_id = ? {where}""", (workspace_id, *(machines or [])))}


def fingerprint(k: dict | None) -> list | None:
    """What of a machine's kept settings makes a node.updated (people.node_fingerprint): its version and its awake."""
    if not k:
        return None
    return [k["version"], json.dumps(k["awake"], sort_keys=True) if k["awake"] is not None else None]


def unfinished(conn, workspace_id: int, machine: str) -> bool:
    """Whether a node.settings.update job for the machine's node hasn't finished: queued for an offline one, or still
    running on one slower than core's wait (typed/nodes.py: a change made after it goes without a version, as that one
    changes the file before the node reads this one)."""
    return conn.execute("""SELECT 1 FROM requests
                           WHERE kind = ? AND status IN ('queued', 'running') AND workspace_id = ?
                                 AND machine_id = (SELECT id FROM machines WHERE name = ?) LIMIT 1""",
                        (KIND, workspace_id, machine)).fetchone() is not None


def too_old(conn, workspace_id: int, machine: str) -> int:
    """The machine's queued node.settings.update jobs failed with TOO_OLD: its node came back too old to take them
    (stream.py, at its hello), so nothing waits on a job no node will claim. How many."""
    return conn.execute("""UPDATE requests SET status = 'failed', message = ?, updated_at = ?
                           WHERE kind = ? AND status = 'queued' AND workspace_id = ?
                                 AND machine_id = (SELECT id FROM machines WHERE name = ?)""",
                        (TOO_OLD, db.now(), KIND, workspace_id, machine)).rowcount
