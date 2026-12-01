"""A person's app settings (James, thread 4841 [5610], [5626]; MB-365): one hierarchy of dotted keys, the same
on every device of theirs. Core keeps them and tells their apps (`config.updated`) and the nodes of the machines
they approved, which keep ~/.config/pointman/app.toml in step (pm-cli's MB-366).

Core stores `app.*` values as they come (James, thread 649 [7053]): it checks a key's shape and a value's size,
never a list of settings, so a new setting needs no core deploy. What each setting takes, its default and what
it does ship with the clients that use them: settings/app.toml and keys/keys.toml, read by the apps, the CLI and
node, and the Settings page, which check every value before they send it.

A setting can differ by device (James, thread 7945 [8125], [8128], [8129]; docs/dev/config.md, "Per device and
per group"): each value is kept with its `on`, a layer: none (every device, app.toml), a built-in group
(`mobile`, `desktop`, by each device's kind), a group of the person's own (`groups`, in order), or one device
(by its name in pane addresses, pane_agents.devices_of). A device reads app.toml, its kind's group, the groups
that hold it in their order, then its own; a later layer wins, key by key."""

from __future__ import annotations

import json
import math
import re

from . import audit, db, names

KEY = re.compile(r"app(\.[a-z][a-z0-9_]{0,31}){1,6}")
MOST_KEY = 128              # characters in a key
MOST_STRING = 2000          # characters in a string value
MOST_LIST = 64              # strings, or tables, in a list value
MOST_ITEM = 200             # characters in each of them
MOST_FIELDS = 16            # keys in each table (James, thread 649 [11146]: the sidebar's groups), ...
FIELD = re.compile(r"[a-z][a-z0-9_]{0,31}")   # ... each like a part of a key, bare in app.toml ([11364])
MOST_KEYS = 1000            # settings a person has
MOST_BYTES = 64 << 10       # all of them, as JSON
BUILT_IN = ("mobile", "desktop")
GROUP = re.compile(r"[a-z0-9-]{1,32}")
MOST_GROUPS = 32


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
        if len(value) <= MOST_LIST and all(isinstance(v, str) and len(v) <= MOST_ITEM for v in value):
            return value
        if len(value) <= MOST_LIST and all(_table(v) for v in value):
            return value
        raise Refused(400, f"{key}: a list of at most {MOST_LIST} strings, each at most {MOST_ITEM} characters, or of "
                           f"at most {MOST_LIST} tables (at most {MOST_FIELDS} keys, each shaped like a part of a "
                           f"setting's name, and each true or false, a number, a string of at most {MOST_ITEM} "
                           f"characters or a list of at most {MOST_LIST} of those)")
    raise Refused(400, f"{key}: a setting is true or false, a number, a string, a list of strings or a list of tables")


def _scalar(v) -> bool:
    """True or false, a finite number or a string of at most MOST_ITEM characters: what a table's values are."""
    if isinstance(v, (bool, int)):
        return True
    if isinstance(v, float):
        return math.isfinite(v)
    return isinstance(v, str) and len(v) <= MOST_ITEM


def _table(v) -> bool:
    """One table of a list of them, like a sidebar group: at most MOST_FIELDS keys shaped like a part of a setting's
    name (so app.toml writes them bare), each a scalar or a list of at most MOST_LIST of them; never a table in a
    table."""
    return (isinstance(v, dict) and len(v) <= MOST_FIELDS
            and all(isinstance(k, str) and FIELD.fullmatch(k) for k in v)
            and all(_scalar(x) or (isinstance(x, list) and len(x) <= MOST_LIST and all(map(_scalar, x)))
                    for x in v.values()))


def devices(conn, member_id: int) -> list[dict]:
    """The person's devices as settings know them: [{name (as in pane addresses), kind, token_id}]."""
    from . import pane_agents

    return [{"name": d["slug"], "kind": d["kind"], "token_id": d["token_id"]}
            for d in pane_agents.devices_of(conn, member_id)]


def device_of(conn, member_id: int, token_id: int | None) -> str | None:
    """The name of the device a token is (an app's), or None (the CLI's, a node's)."""
    if token_id is None:
        return None
    return next((d["name"] for d in reversed(devices(conn, member_id)) if d["token_id"] == token_id), None)


def file_of(on: str | None) -> str:
    return "app.toml" if on is None else f"app.{on}.toml"


def chain(on: str | None, groups: list[dict], known: list[dict]) -> list[str | None]:
    """The layers a device or group reads, first to last: app.toml, then for a device its kind's group, the
    groups that hold it in their order and its own; for a group, that group."""
    if on is None:
        return [None]
    device = next((d for d in known if d["name"] == on), None)
    if device is None:
        return [None, on]
    return [None, device["kind"], *[g["name"] for g in groups if on in g["devices"]], on]


def _row(conn, member_id: int, lock: bool = False):
    return conn.execute(f"SELECT * FROM person_config WHERE member_id = ?{' FOR UPDATE' if lock else ''}",
                        (member_id,)).fetchone()


def _layers(row) -> dict:
    """{on: {key: value}}, app.toml's under None."""
    if row is None:
        return {None: {}}
    return {None: db.loads(row["config"], {}) or {}, **(db.loads(row["layers"], {}) or {})}


def check_on(on, groups: list[dict], known: list[dict]) -> str | None:
    if on is None:
        return None
    if not isinstance(on, str) or not (on in BUILT_IN or any(g["name"] == on for g in groups)
                                       or any(d["name"] == on for d in known)):
        names = [*BUILT_IN, *[g["name"] for g in groups], *[d["name"] for d in known]]
        raise Refused(400, f"on: there's no group or device called {on!r} (yours: {', '.join(names)})")
    return on


def check_groups(value, known: list[dict]) -> list[dict]:
    """[groups] as app.toml lists them: [{name, devices}], in order."""
    if not isinstance(value, list) or len(value) > MOST_GROUPS:
        raise Refused(400, f"groups: a list of at most {MOST_GROUPS}, like [{{\"name\": \"work\", \"devices\": [\"ipad\"]}}]")
    out, taken = [], {d["name"] for d in known}
    for g in value:
        if not isinstance(g, dict) or set(g) != {"name", "devices"}:
            raise Refused(400, "groups: each one is {name, devices}")
        name, members = g["name"], g["devices"]
        if not isinstance(name, str) or not GROUP.fullmatch(name):
            raise Refused(400, f"groups: {name!r} isn't a group's name (1–32 lowercase letters, digits and -)")
        if name in BUILT_IN or name in taken:
            raise Refused(400, f"groups: {name} is {'a built-in group' if name in BUILT_IN else 'a device or another group'}"
                               " already")
        if not isinstance(members, list) or len(members) > MOST_LIST or \
                not all(isinstance(m, str) and GROUP.fullmatch(m) for m in members):
            raise Refused(400, f"groups: {name}'s devices are a list of device names, like [\"ipad\"]")
        taken.add(name)
        out.append({"name": name, "devices": list(dict.fromkeys(members))})
    return out


def get(conn, member_id: int, *, device: str | None = None, on: str | None = None, layers: bool = False) -> dict:
    """The person's settings as `device` (or the group or device `on`) ends up with them: {version, device, values
    (only the keys set in its layers: the clients know the defaults), from (each key's file), groups, set,
    updated_at, updated_by}; with `layers`, every layer as kept ({on, values}) and their devices too."""
    row = _row(conn, member_id)
    stored, groups, known = _layers(row), (db.loads(row["groups"], []) if row else []) or [], devices(conn, member_id)
    view = check_on(on, groups, known) if on is not None else device
    values, came = {}, {}
    for layer in chain(view, groups, known):
        for k, v in stored.get(layer, {}).items():
            values[k], came[k] = v, file_of(layer)
    by = None
    if row and row["updated_by"]:
        m = conn.execute("SELECT handle FROM members WHERE id = ?", (row["updated_by"],)).fetchone()
        by = m["handle"] if m else None
    out = {"version": row["version"] if row else 0, "device": device, "values": values, "from": came,
           "groups": groups, "set": sorted(values),
           "updated_at": row["updated_at"] if row else None, "updated_by": by}
    if layers:
        out["layers"] = [{"on": k, "values": v} for k, v in stored.items() if k is None or v]
        out["devices"] = [{"name": d["name"], "kind": d["kind"]} for d in known]
    return out


def save(conn, member_id: int, version: int, changes: dict, by: int, *, on: str | None = None,
         device: str | None = None) -> dict:
    """Set these keys on the layer `on` (None: every device; None as a value takes a key off that layer), if
    `version` is the one they read (0 for none yet); `groups` is app.toml's [groups]. A `config.updated` event
    goes to their apps (pg.SCHEMA's trigger); an audit row says what changed. The answer is `device`'s view."""
    if not isinstance(changes, dict) or not changes:
        raise Refused(400, "values: the settings to change, like {\"app.panes.terminal.on_exit\": \"close\"}")
    known = devices(conn, member_id)
    t = db.now()
    with db.transaction(conn):
        row = _row(conn, member_id, lock=True)
        if (row["version"] if row else 0) != version:
            raise Refused(409, f"your settings are at version {row['version'] if row else 0} now: read them again")
        stored = _layers(row)
        groups = (db.loads(row["groups"], []) if row else []) or []
        if "groups" in changes:
            if on is not None:
                raise Refused(400, "groups are listed in app.toml only: leave out `on`")
            groups = check_groups(changes["groups"] if changes["groups"] is not None else [], known)
        on = check_on(on, groups, known)
        checked = {k: check(k, v) for k, v in changes.items() if k != "groups"}
        layer = stored.setdefault(on, {})
        for k, v in checked.items():
            if v is None:
                layer.pop(k, None)
            else:
                layer[k] = v
        everything = {"layers": {str(k): v for k, v in stored.items()}, "groups": groups}
        if sum(len(v) for v in stored.values()) > MOST_KEYS or len(json.dumps(everything)) > MOST_BYTES:
            raise Refused(400, f"your settings would be more than core keeps ({MOST_KEYS} settings, "
                               f"{MOST_BYTES >> 10} KiB): unset some first")
        base = stored.pop(None)
        # a layer no device reads any more (its group taken out of [groups], its device removed) goes with it
        alive = {*BUILT_IN, *[g["name"] for g in groups], *[d["name"] for d in known]}
        others = {k: v for k, v in stored.items() if v and k in alive}
        if row is None:
            conn.execute("""INSERT INTO person_config (member_id, version, config, layers, groups, updated_at, updated_by)
                            VALUES (?, 1, ?, ?, ?, ?, ?)""",
                         (member_id, db.dumps(base), db.dumps(others), db.dumps(groups), t, by))
        else:
            conn.execute("""UPDATE person_config SET version = version + 1, config = ?, layers = ?, groups = ?,
                            updated_at = ?, updated_by = ? WHERE member_id = ?""",
                         (db.dumps(base), db.dumps(others), db.dumps(groups), t, by, member_id))
        audit.record(conn, by, "config.set", f"member:{member_id}",
                     {"changed": checked, **({"on": on} if on else {}),
                      **({"groups": groups} if "groups" in changes else {})})
    return get(conn, member_id, device=device)


def speaker(conn, machine: str | None) -> str | None:
    """The node token that speaks for a machine: the one whose key a person approved (vault.approve). Any
    other token saying the same machine name speaks for nobody (MB-382's review, thread 5827 [6370], [6400]):
    a token binds to the first name it says, and sending the approved key again from another token is a
    change to approve, not a takeover."""
    row = conn.execute("SELECT approved_token_name FROM machine_keys WHERE machine_id = ?",
                       (names.machine_number(conn, machine, make=False),)).fetchone() if machine else None
    return row["approved_token_name"] if row else None


def nodes_of(conn, member_id: int, nodes: set[tuple[str, str]]) -> set[tuple[str, str]]:
    """Of these (machine, token name) pairs (the nodes on the stream now), the ones that keep this person's
    app.toml and themes, as `/v1/node/config` and `/v1/node/themes` answer them: the machine's approved token,
    whose person is this one (owner_of); on a core on its own Postgres, any of a machine nobody has approved yet
    (v1/config.owner, MB-1010)."""
    from . import db

    local = db.embedded()
    return {(m, t) for m, t in nodes
            if speaker(conn, m) in ((t, None) if local else (t,)) and owner_of(conn, m) == member_id}


def owner_of(conn, machine: str) -> int | None:
    """Whose settings a machine's node keeps: the person who added it from one of their devices (machines.py),
    while it's theirs; else the person who approved its key; else (one an agent approved, or none yet) its
    workspace's owner, as an agent works for its workspace's owner after everything else
    (pane_agents.person_for). The Mac's key was approved by neither a person's handle (10 Oct, a 404)."""
    n = names.machine_number(conn, machine, make=False)
    row = conn.execute("SELECT member_id FROM owned_machines WHERE machine_id = ? AND token_id IS NOT NULL",
                       (n,)).fetchone() \
        or conn.execute("""SELECT m.id FROM machine_keys k JOIN members m ON m.handle = k.approved_by
                           WHERE k.machine_id = ? AND m.kind = 'human'""", (n,)).fetchone()
    if row is not None:
        return row[0]
    from . import node_binding

    ws = node_binding.workspace_of_machine(conn, machine)
    owner = conn.execute("""SELECT o.member_id FROM workspace_members o JOIN members h ON h.id = o.member_id
                            WHERE o.workspace_id = ? AND o.role = 'owner' AND h.kind = 'human'
                            ORDER BY o.joined_at LIMIT 1""", (ws,)).fetchone()
    return owner[0] if owner is not None else None
