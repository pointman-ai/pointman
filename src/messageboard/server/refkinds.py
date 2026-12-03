"""The kinds a reference names beyond people, conversations, items and workflows (MB-659; loupe's interface, thread
22629 [22754], with shipwright's [22770] and [22866]): one address and one id per kind, as the .proto's ids have
them, so the finder (text_refs.py), the reader's Ref (refs.py) and Linked's summaries (typed/convert.py) read one
table each.

- **Found** when it's written: a bare prefixed id (`call_5`, `run_5611`, `node_2` for its machine) or its address
  (`pointman://call/call_5`, `machine/NAME`, `extension/ID`, `secret/NAME`, `needs/PATH`), only when it's this
  workspace's (here()). A secret is never found by a bare name, only by its link.
- **Stored** as its number (`5`), or its name or path.
- **Resolved** for the reader (load(), then ref()): `no_access` for what isn't theirs to see (another workspace's; an
  approval, pane, terminal or Needs you record that isn't theirs; a call or run in a channel they can't read),
  `missing` once it's gone, `done` once it's over (ended, finished, closed, expired), else `open`."""

from __future__ import annotations

import json
import time
from functools import lru_cache
from urllib.parse import quote

from . import names

# a bare id's prefix: its kind as stored (node_N, a node's token, names its machine)
PREFIXED = {"call": "call", "run": "run", "job": "job", "pane": "pane", "apr": "approval", "term": "terminal",
            "node": "machine", "ms": "milestone", "sprint": "sprint", "sgn": "sign_in"}
# an address's host whose path is a prefixed id: pointman://call/call_5
HOSTS = {"call": "call", "run": "run", "job": "job", "pane": "pane", "approval": "apr", "terminal": "term"}
# an address's host whose path is a name or a path: pointman://machine/mac-m4
NAMED = {"machine": "machine", "extension": "extension", "secret": "secret", "needs": "need_record"}
KINDS = set(PREFIXED.values()) | set(NAMED.values())
# whether one is this workspace's, from (its number or name, the workspace)
HERE = {
    "call": "SELECT id FROM calls WHERE id = ? AND workspace_id = ?",
    "approval": "SELECT id FROM approvals WHERE id = ? AND workspace_id = ?",
    "pane": "SELECT id FROM panes WHERE id = ? AND workspace_id = ?",
    "terminal": "SELECT id FROM terminals WHERE id = ? AND workspace_id = ?",
    "milestone": "SELECT id FROM milestones WHERE id = ? AND workspace_id = ?",
    "sprint": "SELECT id FROM sprints WHERE id = ? AND workspace_id = ?",
    "job": "SELECT id FROM requests WHERE id = ? AND workspace_id = ?",
    "run": "SELECT r.id FROM agent_runs r JOIN channels c ON c.id = r.channel_id WHERE r.id = ? AND c.workspace_id = ?",
    "secret": "SELECT name FROM vault_items WHERE name = ? AND workspace_id = ? AND revoked_at IS NULL",
    "need_record": "SELECT id FROM needs_records WHERE id = ? AND workspace_id = ?",
}


@lru_cache(maxsize=1)
def services() -> frozenset[str]:
    """The extensions core runs itself (registry.py), from its extensions/ folder."""
    from .registry import Registry
    return frozenset(Registry().services)


def machine_here(conn, ws: int, name: str) -> bool:
    from .node_binding import workspace_of_machine
    known = conn.execute("""SELECT 1 FROM node_machines n JOIN machines mc ON mc.id = n.machine_id WHERE mc.name = ?
                            UNION ALL SELECT 1 FROM machine_keys k JOIN machines mc ON mc.id = k.machine_id
                            WHERE mc.name = ? LIMIT 1""", (name, name)).fetchone()
    return known is not None and workspace_of_machine(conn, name) == ws


def here(conn, ws: int, kind: str, key: str) -> tuple[str, str] | None:
    """(kind, target) when `key` names one of this workspace's, else None."""
    if kind == "machine":
        if key.startswith("node_"):           # a node's token: the machine it speaks for
            from .node_binding import machine_of
            n = key[5:]
            key = (machine_of(conn, int(n)) if n.isdigit() and len(n) <= 18 else None) or ""
        return ("machine", key) if key and machine_here(conn, ws, key) else None
    if kind == "extension":
        from .extension_releases import catalogue
        return ("extension", key) if key in services() or key in catalogue(conn, workspace_id=ws) else None
    if kind == "sign_in":                 # an extension's account or an MCP server's (sign_in_cards.py, MB-1056)
        from . import sign_in_cards
        return ("sign_in", key) if key.isdigit() and len(key) <= 18 and sign_in_cards.here(conn, ws, int(key)) \
            else None
    if kind not in HERE:
        return None
    if kind in ("secret", "need_record"):
        row = conn.execute(HERE[kind], (key, ws)).fetchone()
    else:
        row = conn.execute(HERE[kind], (int(key), ws)).fetchone() if key.isdigit() and len(key) <= 18 else None
    return (kind, str(row[0])) if row else None


# ---------------------------------------------------------------- loading them, for refs and summaries


def marks(ids) -> str:
    return ",".join("?" * len(ids))


def numbers(keys) -> list[int]:
    return sorted({int(k) for k in keys if str(k).isdigit() and len(str(k)) <= 18})


LOAD = {
    # (a call's and a run's: whether the reader reads its channel, as convert.seen says, in the same statement)
    "call": """SELECT k.id, k.workspace_id, k.channel_id, k.state, k.end_reason, k.started_at, k.ended_at, ch.name,
                      (ch.kind = 'channel' OR EXISTS (SELECT 1 FROM channel_members cm
                      WHERE cm.channel_id = ch.id AND cm.member_id = ?)) AS readable
               FROM calls k JOIN channels ch ON ch.id = k.channel_id
               WHERE k.id IN ({})""",
    "run": """SELECT r.id, ch.workspace_id, r.channel_id, r.member_id, r.status, r.activity, r.started_at,
                     r.finished_at, m.handle, (ch.kind = 'channel' OR EXISTS (SELECT 1 FROM channel_members cm
                      WHERE cm.channel_id = ch.id AND cm.member_id = ?)) AS readable
              FROM agent_runs r JOIN channels ch ON ch.id = r.channel_id
              JOIN members m ON m.id = r.member_id WHERE r.id IN ({})""",
    "job": f"""SELECT id, workspace_id, kind, status, progress, message, {names.machine_named('machine_id')}, updated_at
               FROM requests WHERE id IN ({{}})""",
    "approval": """SELECT id, workspace_id, person_id, kind, summary, state, expires_at, ends_at FROM approvals
                   WHERE id IN ({})""",
    "pane": f"""SELECT id, workspace_id, member_id, {names.machine_named('machine_id')}, extension, pane, title,
                closed_at FROM panes WHERE id IN ({{}})""",
    "terminal": """SELECT t.id, t.workspace_id, t.member_id, t.token_id, mc.name AS machine, t.kind, a.handle,
                          t.folder, t.closed_at, t.agent_id AS agent FROM terminals t
                   JOIN machines mc ON mc.id = t.machine_id LEFT JOIN members a ON a.id = t.agent_id
                   WHERE t.id IN ({})""",
    "milestone": """SELECT m.id, m.workspace_id, m.project_id, m.title, m.target, m.deadline, i.ref AS key
                    FROM milestones m LEFT JOIN items i ON i.id = m.project_id WHERE m.id IN ({})""",
    "sprint": "SELECT id, workspace_id, name, start, finish FROM sprints WHERE id IN ({})",
}


def load(conn, ws: int, kind: str, keys, reader: int | None = None) -> dict[str, dict]:
    """The rows of these (by the key text stores), in one statement a kind (a secret's versions and access: one
    more each)."""
    keys = sorted(set(keys))
    if not keys:
        return {}
    if kind in LOAD:
        ids = numbers(keys)
        args = (reader or 0, *ids) if kind in ("call", "run") else ids
        return {str(r["id"]): dict(r) for r in conn.execute(LOAD[kind].format(marks(ids)), args)} if ids else {}
    if kind == "need_record":
        return {r["id"]: dict(r) for r in conn.execute(
            f"""SELECT workspace_id, id, state, title, app, members, version FROM needs_records
                WHERE workspace_id = ? AND id IN ({marks(keys)})""", (ws, *keys))}
    if kind == "secret":
        out = {r["name"]: dict(r) for r in conn.execute(
            f"""SELECT id AS number, name, workspace_id, created_by, revoked_at FROM vault_items
                WHERE workspace_id = ? AND name IN ({marks(keys)})""", (ws, *keys))}   # a name is a workspace's own
        _known("secret", ws, out.values())
        for r in conn.execute(f"""SELECT DISTINCT ON (i.name) i.name AS item, s.version, s.status, s.expires_at
                                  FROM secrets s JOIN vault_items i ON i.id = s.item_id
                                  WHERE i.workspace_id = ? AND i.name IN ({marks(keys)})
                                  ORDER BY i.name, (s.status = 'ready') DESC, s.version DESC""",
                              (ws, *keys)) if out else []:
            out[r["item"]]["current"] = dict(r)
        return out
    if kind == "machine":     # one statement: its workspace as node_binding.workspace_of_machine says, its key, and
        # when its node was last heard (needs.online_machines' two signs), however many; every named machine's number
        # is kept for the answer's other lookups of its name (TYPES-20), the ones with a key or a node returned
        got = [dict(r) for r in conn.execute(f"""
            SELECT m.id AS number, m.name, COALESCE(
                (SELECT w.workspace_id FROM node_machines n JOIN tokens t ON t.id = n.token_id
                 JOIN workspace_members w ON w.member_id = t.member_id WHERE n.machine_id = m.id
                 ORDER BY n.bound_at, w.workspace_id LIMIT 1),
                (SELECT w.workspace_id FROM machine_keys k2 JOIN tokens t ON t.name = k2.token_name
                 JOIN workspace_members w ON w.member_id = t.member_id WHERE k2.machine_id = m.id
                 ORDER BY w.workspace_id LIMIT 1), 1) AS workspace_id,
                k.public_key, k.approved_key, k.token_name, k.approved_token_name,
                (SELECT MAX(a.last_seen) FROM node_machines n JOIN tokens t ON t.id = n.token_id
                 JOIN agents a ON a.name = t.name WHERE n.machine_id = m.id) AS last_seen,
                (SELECT MAX(s.updated_at) FROM needs_sources s WHERE s.prefix = m.name) AS reported_at
                , k.machine_id IS NOT NULL OR EXISTS (SELECT 1 FROM node_machines n WHERE n.machine_id = m.id) AS listed
            FROM machines m LEFT JOIN machine_keys k ON k.machine_id = m.id
            WHERE m.name IN ({marks(keys)})
            """, keys)]
        _known("machine", None, got)
        return {r["name"]: r for r in got if r["listed"]}
    if kind == "sign_in":
        from . import sign_in_cards
        return sign_in_cards.load(conn, ws, numbers(keys))
    if kind == "extension":
        from .extension_releases import catalogue
        found = catalogue(conn, workspace_id=ws)
        return {k: {"id": k, "workspace_id": ws, "name": found[k].manifest.extension.name if k in found else k}
                for k in keys if k in found or k in services()}
    return {}


def _known(kind: str, ws: int | None, rows) -> None:
    """Each row's number by its name, for names.py's lookups later in the same answer (answer.numbers)."""
    from . import answer
    if (known := answer.numbers(kind, ws)) is not None:
        known.update({r["name"]: r["number"] for r in rows})


def sees(conn, kind: str, row: dict, ws: int, reader: int | None, visible) -> bool:
    """Whether the reader may see this one (a call's or a run's channel: load() read it, `readable`)."""
    if row.get("workspace_id") != ws or reader is None and kind not in ("machine", "extension", "milestone",
                                                                         "sprint", "job"):
        return False
    if kind in ("call", "run"):
        return bool(row["readable"])
    if kind == "approval":
        return row["person_id"] == reader
    if kind in ("pane", "terminal"):
        return row["member_id"] == reader
    if kind == "need_record":
        return reader in json.loads(row["members"] or "[]")
    if kind == "job":
        from .v1.jobs import SHOWN
        return conn.execute(f"SELECT 1 FROM requests WHERE id = ? AND {SHOWN}", (row["id"],)).fetchone() is not None
    if kind == "secret":
        return row["revoked_at"] is None
    return True


def approval_state(row: dict, now: float | None = None) -> str:
    """Its state as of now, read only (approvals.current writes an expiry; this doesn't): a pending one past its
    expiry is expired, an approved one past its end is done."""
    now = now or time.time()
    if row["state"] == "pending" and row["expires_at"] and row["expires_at"] < now:
        return "expired"
    if row["state"] == "approved" and row["ends_at"] and row["ends_at"] < now:
        return "done"
    return row["state"]


OVER = {"call": ("ended",), "run": ("done", "failed", "cancelled"), "job": ("done", "failed", "cancelled"),
        "approval": ("approved", "denied", "expired", "done")}


def ref_of(kind: str, key: str, row: dict) -> dict:
    """A seen one's Ref: its label as it is now, its address, open or done."""
    from .refs import ref

    if kind == "call":
        return ref("call", f"call_{key}", f"Call in {row['name'] or 'a DM'}", f"pointman://call/call_{key}",
                   "done" if row["state"] in OVER["call"] else "open")
    if kind == "run":
        return ref("run", f"run_{key}", f"@{row['handle']}'s run", f"pointman://run/run_{key}",
                   "done" if row["status"] in OVER["run"] else "open")
    if kind == "job":
        return ref("job", f"job_{key}", f"{row['kind']} job", f"pointman://job/job_{key}",
                   "done" if row["status"] in OVER["job"] else "open")
    if kind == "approval":
        return ref("approval", f"apr_{key}", row["summary"], f"pointman://approval/apr_{key}",
                   "open" if approval_state(row) == "pending" else "done")
    if kind == "pane":
        return ref("pane", f"pane_{key}", row["title"] or f"{row['extension']} {row['pane']}",
                   f"pointman://pane/pane_{key}", "done" if row["closed_at"] else "open")
    if kind == "terminal":
        return ref("terminal", f"term_{key}", f"{row['handle'] or row['folder'] or 'a terminal'} on {row['machine']}",
                   f"pointman://terminal/term_{key}", "done" if row["closed_at"] else "open")
    if kind == "need_record":
        return ref("need_record", key, row["title"] or key, f"pointman://needs/{quote(key, safe='/')}",
                   "done" if row["state"] == "done" else "open")
    if kind == "secret":
        return ref("secret", key, key, f"pointman://secret/{quote(key, safe='')}")
    if kind == "machine":
        return ref("machine", key, key, f"pointman://machine/{quote(key, safe='')}")
    if kind == "extension":
        return ref("extension", key, row["name"], f"pointman://extension/{quote(key, safe='')}")
    if kind == "milestone":
        return ref("milestone", f"milestone_{key}", row["title"],
                   f"pointman://project/{row['key']}?milestone={key}" if row["key"] else "")
    if kind == "sprint":
        return ref("sprint", f"sprint_{key}", row["name"], "")
    if kind == "sign_in":
        return ref("sign_in", f"sgn_{key}", f"{row['service_name']} sign-in", "",
                   "open" if row["state"] in ("waiting", "finishing") else "done")
    raise KeyError(kind)


ID = {"call": "call_{}", "run": "run_{}", "job": "job_{}", "approval": "apr_{}", "pane": "pane_{}",
      "terminal": "term_{}", "milestone": "milestone_{}", "sprint": "sprint_{}", "need_record": "{}", "secret": "{}",
      "machine": "{}", "extension": "{}", "sign_in": "sgn_{}"}


def unseen(kind: str, key: str, written: str, state: str) -> dict:
    """One the reader can't see (only what was written) or that's gone."""
    from .refs import ref
    return ref(kind, ID[kind].format(key), written or ID[kind].format(key), "", state)
