"""A person's app settings (James, thread 4841 [5610], [5626]; MB-365): one hierarchy of dotted keys, the same
on every device of theirs. Core keeps them and tells their apps (`config.updated`) and the nodes of the machines
they approved, which keep ~/.config/pointman/app.toml in step (pm-cli's MB-366).

Core stores `app.*` values as they come (James, thread 649 [7053]): it checks a key's shape and a value's size,
never a list of settings, so a new setting needs no core deploy. What each setting takes, its default and what
it does ship with the clients that use them: settings/app.toml and keys/keys.toml, read by the apps, the CLI and
node, and the Settings page, which check every value before they send it."""

from __future__ import annotations

import json
import math
import re

from . import audit, db

KEY = re.compile(r"app(\.[a-z][a-z0-9_]{0,31}){1,6}")
MOST_KEY = 128              # characters in a key
MOST_STRING = 2000          # characters in a string value
MOST_LIST = 64              # strings in a list value
MOST_ITEM = 200             # characters in each of them
MOST_KEYS = 1000            # settings a person has
MOST_BYTES = 64 << 10       # all of them, as JSON


class Refused(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status, self.message = status, message


def check(key: str, value):
    """The value, if it's one core keeps for `key` (None: back to the default, which the clients know)."""
    if not isinstance(key, str) or len(key) > MOST_KEY or not KEY.fullmatch(key):
        raise Refused(400, f"{key!r} isn't an app setting's name: app. then lowercase parts, like app.panes.bar")
    if value is None or isinstance(value, bool):
        return value
    if isinstance(value, (int, float)):
        if not math.isfinite(value):
            raise Refused(400, f"{key}: a number has to be finite")
        return value
    if isinstance(value, str):
        if len(value) > MOST_STRING:
            raise Refused(400, f"{key}: a string of at most {MOST_STRING} characters")
        return value
    if isinstance(value, list):
        if len(value) > MOST_LIST or not all(isinstance(v, str) and len(v) <= MOST_ITEM for v in value):
            raise Refused(400, f"{key}: a list of at most {MOST_LIST} strings, each at most {MOST_ITEM} characters")
        return value
    raise Refused(400, f"{key}: a setting is true or false, a number, a string or a list of strings")


def get(conn, member_id: int) -> dict:
    """{version, values (the keys they set: the clients know the defaults), set (the same keys), updated_at,
    updated_by}."""
    row = conn.execute("SELECT * FROM person_config WHERE member_id = ?", (member_id,)).fetchone()
    values = (db.loads(row["config"], {}) or {}) if row else {}
    by = None
    if row and row["updated_by"]:
        m = conn.execute("SELECT handle FROM members WHERE id = ?", (row["updated_by"],)).fetchone()
        by = m["handle"] if m else None
    return {"version": row["version"] if row else 0, "values": values,
            "set": sorted(values),
            "updated_at": row["updated_at"] if row else None, "updated_by": by}


def save(conn, member_id: int, version: int, changes: dict, by: int) -> dict:
    """Set these keys (None: back to the default), if `version` is the one they read (0 for none yet). A
    `config.updated` event goes to their apps (pg.SCHEMA's trigger); an audit row says what changed."""
    if not isinstance(changes, dict) or not changes:
        raise Refused(400, "values: the settings to change, like {\"app.panes.terminal.on_exit\": \"close\"}")
    checked = {k: check(k, v) for k, v in changes.items()}
    t = db.now()
    with db.transaction(conn):
        row = conn.execute("SELECT version, config FROM person_config WHERE member_id = ? FOR UPDATE",
                           (member_id,)).fetchone()
        if (row["version"] if row else 0) != version:
            raise Refused(409, f"your settings are at version {row['version'] if row else 0} now: read them again")
        own = (db.loads(row["config"], {}) or {}) if row else {}
        for k, v in checked.items():
            if v is None:
                own.pop(k, None)
            else:
                own[k] = v
        if len(own) > MOST_KEYS or len(json.dumps(own)) > MOST_BYTES:
            raise Refused(400, f"your settings would be more than core keeps ({MOST_KEYS} settings, "
                               f"{MOST_BYTES >> 10} KiB): unset some first")
        if row is None:
            conn.execute("""INSERT INTO person_config (member_id, version, config, updated_at, updated_by)
                            VALUES (?, 1, ?, ?, ?)""", (member_id, db.dumps(own), t, by))
        else:
            conn.execute("""UPDATE person_config SET version = version + 1, config = ?, updated_at = ?,
                            updated_by = ? WHERE member_id = ?""", (db.dumps(own), t, by, member_id))
        audit.record(conn, by, "config.set", f"member:{member_id}", {"changed": checked})
    return get(conn, member_id)


def speaker(conn, machine: str | None) -> str | None:
    """The node token that speaks for a machine: the one whose key a person approved (vault.approve). Any
    other token saying the same machine name speaks for nobody (MB-382's review, thread 5827 [6370], [6400]):
    a token binds to the first name it says, and sending the approved key again from another token is a
    change to approve, not a takeover."""
    row = conn.execute("SELECT approved_token_name FROM machine_keys WHERE machine = ?", (machine,)).fetchone() \
        if machine else None
    return row["approved_token_name"] if row else None


def nodes_of(conn, member_id: int, nodes: set[tuple[str, str]]) -> set[tuple[str, str]]:
    """Of these (machine, token name) pairs (the nodes on the stream now), the ones that keep this person's
    app.toml and themes, as `/v1/node/config` and `/v1/node/themes` answer them: the machine's approved token,
    whose person is this one (owner_of)."""
    return {(m, t) for m, t in nodes if speaker(conn, m) == t and owner_of(conn, m) == member_id}


def owner_of(conn, machine: str) -> int | None:
    """Whose settings a machine's node keeps: the person who approved its key, else (one an agent approved,
    or none yet) its workspace's owner, as an agent works for its workspace's owner after everything else
    (pane_agents.person_for). The Mac's key was approved by neither a person's handle (10 Oct, a 404)."""
    row = conn.execute("""SELECT m.id FROM machine_keys k JOIN members m ON m.handle = k.approved_by
                          WHERE k.machine = ? AND m.kind = 'human'""", (machine,)).fetchone()
    if row is not None:
        return row[0]
    from . import node_binding

    ws = node_binding.workspace_of_machine(conn, machine)
    owner = conn.execute("""SELECT o.member_id FROM workspace_members o JOIN members h ON h.id = o.member_id
                            WHERE o.workspace_id = ? AND o.role = 'owner' AND h.kind = 'human'
                            ORDER BY o.joined_at LIMIT 1""", (ws,)).fetchone()
    return owner[0] if owner is not None else None
