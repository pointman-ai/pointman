"""A person's app settings (James, thread 4841 [5610], [5626]; MB-365): one hierarchy of dotted keys, the same
on every device of theirs. Core keeps them, checks each against KEYS (its type, the values it takes, its
default and what it does) and tells their apps (`config.updated`) and the nodes of the machines they
approved, which keep ~/.config/pointman/app.toml in step (pm-cli's MB-366). Every setting is here and only
here: the panes switch is `app.panes.agents` and `app.panes.blocked` (James, [5634]: no old routes)."""

from __future__ import annotations

import math
import re
from dataclasses import dataclass

from . import audit, db, keybindings


@dataclass(frozen=True)
class Key:
    key: str
    type: str                   # "enum" | "bool" | "handles" | "number" | "theme" | "keys"
    default: object
    doc: str
    values: tuple = ()          # an enum's
    min: float | None = None    # a number's
    max: float | None = None


KEYS: tuple[Key, ...] = (
    Key("app.panes.terminal.on_exit", "enum", "close",
        "What a terminal pane does when its session ends: `retry` goes back to Open a terminal, `close` "
        "closes the pane.", ("close", "retry")),
    Key("app.panes.bar", "enum", "hover",
        "A pane's bar (its title and buttons): `always` shown, shown on `hover`, or `hidden`. The pane's content "
        "takes the rest.", ("always", "hover", "hidden")),
    Key("app.panes.agents", "bool", True,
        "Whether agents may open, move and close your panes."),
    Key("app.panes.blocked", "handles", [],
        "Agents that may not arrange your panes even while app.panes.agents is on, by handle."),
    # James, thread 5827 [6494]: panes you can see the theme through, and a terminal in a theme of its own
    Key("app.panes.opacity", "number", 1.0,
        "How solid every pane's background is, from 0.1 to 1: lower lets the theme's sky show through. What's "
        "in the pane stays solid.", min=0.1, max=1.0),
    Key("app.panes.terminal.opacity", "number", 1.0,
        "How solid a terminal pane's background is, from 0.1 to 1: lower shows the theme's sky behind the text.",
        min=0.1, max=1.0),
    Key("app.panes.terminal.theme", "theme", "auto",
        "Whose colours terminals take: `auto`, the Pointman theme showing; or a theme's id, a built-in one like "
        "`miami` or one of yours, whose `[terminal]` they wear (today's dark terminal if it has none)."),
    # James, thread 649 [6942]: for the app through VR or AR glasses, no edges, just panels floating
    Key("app.vignette", "number", 0.0,
        "How strongly the background darkens toward the window's edges, from 0 (off) to 1 (black at the edges). "
        "Only the theme's sky and scene: panels, cards and text stay as they are.", min=0.0, max=1.0),
    # James, thread 649 [6925]: a vim mode for the reply box, like Claude Code's, off unless you turn it on
    Key("app.compose.vim", "bool", False,
        "Vim keys in the Mac's reply box: Esc goes to normal mode (motions, operators, counts, visual), i back to "
        "typing, Return sends in either."),
    # James, thread 5827 [6735]: every key the apps have, one setting each, from keys/keys.toml
    *(Key(f"app.keys.{a.id}", "keys", list(a.keys), f"{a.name}: {a.doc}.") for a in keybindings.actions()),
)
BY_KEY = {k.key: k for k in KEYS}


class Refused(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status, self.message = status, message


def check(key: str, value):
    """The value, if `key` takes it (None: back to its default)."""
    k = BY_KEY.get(key)
    if k is None:
        raise Refused(400, f"no setting called {key}: `pointman config list --defaults` lists them")
    if value is None:
        return None
    if k.type == "bool" and not isinstance(value, bool):
        raise Refused(400, f"{key} is true or false, not {value!r}")
    if k.type == "enum" and value not in k.values:
        raise Refused(400, f"{key} is one of {', '.join(k.values)}, not {value!r}")
    if k.type == "handles":
        if not isinstance(value, list) or not all(isinstance(h, str) for h in value) or len(value) > 200:
            raise Refused(400, f"{key} is a list of handles, like [\"scene\"]")
        return sorted({h.strip().lstrip("@").lower() for h in value if h.strip()})
    if k.type == "number":
        if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) \
                or not k.min <= value <= k.max:
            raise Refused(400, f"{key} is a number from {k.min:g} to {k.max:g}, not {value!r}")
        return float(value)
    if k.type == "theme":
        if not isinstance(value, str) or not (value == "auto" or THEME_ID.fullmatch(value)):
            raise Refused(400, f"{key} is auto or a theme's id, like \"miami\", not {value!r}")
        return value
    if k.type == "keys":
        try:
            return keybindings.check(value, alone=keybindings.place(key.removeprefix("app.keys.")) is not None)
        except ValueError as e:
            raise Refused(400, f"{key}: {e}") from None
    return value


THEME_ID = re.compile(r"[a-z][a-z0-9-]{1,31}")


def known_theme(conn, member_id: int, theme_id: str) -> bool:
    """A theme this person can wear: a built-in one, or one of theirs."""
    from . import themes

    if theme_id in themes.builtin_ids():
        return True
    return conn.execute("SELECT 1 FROM person_theme_files WHERE member_id = ? AND id = ?",
                        (member_id, theme_id)).fetchone() is not None


def schema() -> list[dict]:
    return [{"key": k.key, "type": k.type, "default": k.default, "doc": k.doc,
             **({"values": list(k.values)} if k.values else {}),
             **({"min": k.min, "max": k.max} if k.min is not None else {})} for k in KEYS]


def get(conn, member_id: int) -> dict:
    """{version, values (every key, defaults filled in), set (the keys they set), updated_at, updated_by}."""
    row = conn.execute("SELECT * FROM person_config WHERE member_id = ?", (member_id,)).fetchone()
    own = (db.loads(row["config"], {}) or {}) if row else {}
    own = {k: v for k, v in own.items() if k in BY_KEY}
    values = {k.key: k.default for k in KEYS} | own
    by = None
    if row and row["updated_by"]:
        m = conn.execute("SELECT handle FROM members WHERE id = ?", (row["updated_by"],)).fetchone()
        by = m["handle"] if m else None
    return {"version": row["version"] if row else 0, "values": values,
            "set": sorted(own),
            "updated_at": row["updated_at"] if row else None, "updated_by": by}


def save(conn, member_id: int, version: int, changes: dict, by: int) -> dict:
    """Set these keys (None: back to the default), if `version` is the one they read (0 for none yet). A
    `config.updated` event goes to their apps (pg.SCHEMA's trigger); an audit row says what changed."""
    if not isinstance(changes, dict) or not changes:
        raise Refused(400, "values: the settings to change, like {\"app.panes.terminal.on_exit\": \"close\"}")
    checked = {k: check(k, v) for k, v in changes.items()}
    for k, v in checked.items():
        if BY_KEY[k].type == "theme" and v not in (None, "auto") and not known_theme(conn, member_id, v):
            raise Refused(400, f"{k}: there's no theme called {v} (`pointman themes list` has them)")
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
        if any(BY_KEY[k].type == "keys" for k in checked):
            # one key does one thing: what these keys and the ones kept say together
            prefix = "app.keys."
            if problem := keybindings.clash({k[len(prefix):]: v for k, v in own.items() if k.startswith(prefix)}):
                raise Refused(400, problem)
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
