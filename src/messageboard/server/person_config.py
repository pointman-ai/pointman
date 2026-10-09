"""A person's app settings (James, thread 4841 [5610], [5626]; MB-365): one hierarchy of dotted keys, the same
on every device of theirs. Core keeps them, checks each against KEYS (its type, the values it takes, its
default and what it does) and tells their apps (`config.updated`) and the nodes of the machines they
approved, which keep ~/.config/pointman/app.toml in step (pm-cli's MB-366).

`app.panes.agents` is the panes switch (pane_agents.py, `/v1/me/panes`): read and written there, so the two
never disagree."""

from __future__ import annotations

from dataclasses import dataclass

from . import audit, db, pane_agents


@dataclass(frozen=True)
class Key:
    key: str
    type: str                   # "enum" | "bool"
    default: object
    doc: str
    values: tuple = ()          # an enum's


KEYS: tuple[Key, ...] = (
    Key("app.panes.terminal.on_exit", "enum", "retry",
        "What a terminal pane does when its session ends: `retry` goes back to Open a terminal, `close` "
        "closes the pane.", ("close", "retry")),
    Key("app.panes.agents", "bool", True,
        "Whether agents may open, move and close your panes (docs/dev/panes.md, \"Agents drive panes\")."),
)
BY_KEY = {k.key: k for k in KEYS}
OWN_ROW = ("app.panes.agents",)     # kept in pane_settings, not here


class Refused(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status, self.message = status, message


def check(key: str, value):
    """The value, if `key` takes it (None: back to its default)."""
    k = BY_KEY.get(key)
    if k is None:
        raise Refused(400, f"no setting called {key}: `pointman config show --defaults` lists them")
    if value is None:
        return None
    if k.type == "bool" and not isinstance(value, bool):
        raise Refused(400, f"{key} is true or false, not {value!r}")
    if k.type == "enum" and value not in k.values:
        raise Refused(400, f"{key} is one of {', '.join(k.values)}, not {value!r}")
    return value


def schema() -> list[dict]:
    return [{"key": k.key, "type": k.type, "default": k.default, "doc": k.doc,
             **({"values": list(k.values)} if k.values else {})} for k in KEYS]


def get(conn, member_id: int) -> dict:
    """{version, values (every key, defaults filled in), set (the keys they set), updated_at, updated_by}."""
    row = conn.execute("SELECT * FROM person_config WHERE member_id = ?", (member_id,)).fetchone()
    own = (db.loads(row["config"], {}) or {}) if row else {}
    own = {k: v for k, v in own.items() if k in BY_KEY and k not in OWN_ROW}
    values = {k.key: k.default for k in KEYS} | own
    switch = conn.execute("SELECT agents FROM pane_settings WHERE member_id = ?", (member_id,)).fetchone()
    values["app.panes.agents"] = pane_agents.settings(conn, member_id)["agents"]
    by = None
    if row and row["updated_by"]:
        m = conn.execute("SELECT handle FROM members WHERE id = ?", (row["updated_by"],)).fetchone()
        by = m["handle"] if m else None
    return {"version": row["version"] if row else 0, "values": values,
            "set": sorted([*own, *(["app.panes.agents"] if switch is not None else [])]),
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
            if k in OWN_ROW:
                continue
            if v is None:
                own.pop(k, None)
            else:
                own[k] = v
        if "app.panes.agents" in checked:
            s = pane_agents.settings(conn, member_id)
            agents = True if checked["app.panes.agents"] is None else checked["app.panes.agents"]
            pane_agents.save_settings(conn, member_id, agents, s["blocked"])
        if row is None:
            conn.execute("""INSERT INTO person_config (member_id, version, config, updated_at, updated_by)
                            VALUES (?, 1, ?, ?, ?)""", (member_id, db.dumps(own), t, by))
        else:
            conn.execute("""UPDATE person_config SET version = version + 1, config = ?, updated_at = ?,
                            updated_by = ? WHERE member_id = ?""", (db.dumps(own), t, by, member_id))
        audit.record(conn, by, "config.set", f"member:{member_id}", {"changed": checked})
    return get(conn, member_id)


def machines_of(conn, member_id: int) -> list[str]:
    """The machines whose key this person approved: their nodes keep app.toml in step."""
    m = conn.execute("SELECT handle FROM members WHERE id = ?", (member_id,)).fetchone()
    if m is None:
        return []
    return [r[0] for r in conn.execute("SELECT machine FROM machine_keys WHERE approved_by = ?", (m["handle"],))]


def owner_of(conn, machine: str) -> int | None:
    """The person who approved this machine's key: whose settings its node keeps."""
    row = conn.execute("""SELECT m.id FROM machine_keys k JOIN members m ON m.handle = k.approved_by
                          WHERE k.machine = ? AND m.kind = 'human'""", (machine,)).fetchone()
    return row[0] if row else None
