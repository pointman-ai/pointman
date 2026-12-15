"""Machines a person adds from one of their devices (POST /v1/me/nodes; platformer, thread 9927 [11657]).

The Mac app installs a node, and the node needs a token. This route makes the machine, owned by the person whose
device asked, and a node token bound to it from the start (node_binding.py). So a new token can never speak for
a machine that's someone else's (the walls' gap 4: a token binds to whatever machine it names first).

- **A name no machine has,** anywhere in core: not one a node is bound to, sent a key for or pinned devices on,
  nor one that agents, sessions, jobs, secrets, terminals or panes are on, nor a token's or a member's name (core routes
  work to machines by name, whatever the workspace). A machine its owner removed stays theirs: they can add it
  again (the same Mac, set up again), and nobody else can.
- **Only a device's app, of a member** (not a guest). A token made over the API isn't a device's, so it can't
  chain its way here, and an approval card can't carry the route (approvals.NEVER).
- **No more than a node:** the token is role daemon and belongs to the machine's own member (kind agent, named
  after it), never its person. So it reads and posts only as any node does, as the machine. Its binding holds
  whatever MB_NODE_BINDING says. Its key for secrets still waits for an owner's approval.
- **At most MAX per person,** each audited with the app that asked (`node.token.create`, `node.token.revoke`).
- **Removing one** revokes its token at once, with what that token made the machine's: its binding, its key for
  secrets, its own device key and the devices it pinned.
"""

from __future__ import annotations

import re
import secrets

from . import db, devices, names
from .admin import hash_token

MAX = 5                                 # a person's machines at once
NAME = re.compile(r"[A-Za-z0-9_-]{1,32}")   # sessions.MACHINE_NAME: core keeps a machine's name to 32 (clean_machine)
ALL = "all"                             # `--nodes all` is every node (node/src/cli/setup.rs, node_name)

# where a machine is named. CLAIMS bind, key, trust or name it; THERE is what runs on it, or did. A machine its owner
# removed keeps what ran there, so only its CLAIMS are checked when they add it again
CLAIMS = ("SELECT 1 FROM node_machines n JOIN machines mc ON mc.id = n.machine_id WHERE lower(mc.name) = ?",
          "SELECT 1 FROM machine_keys k JOIN machines mc ON mc.id = k.machine_id WHERE lower(mc.name) = ?",
          "SELECT 1 FROM machine_devices d JOIN machines mc ON mc.id = d.machine_id WHERE lower(mc.name) = ?",
          f"SELECT 1 FROM devices WHERE kind = '{devices.MACHINE}' AND lower(name) = ?",
          "SELECT 1 FROM tokens WHERE lower(name) = ?")
THERE = ("SELECT 1 FROM machines WHERE lower(name) = ?",)     # (every name stored anywhere is one: TYPES-19)


class Refused(Exception):
    def __init__(self, code: str, message: str):
        super().__init__(message)
        self.code, self.message = code, message


def of(conn, member_id: int) -> list[dict]:
    """This person's machines, oldest first, each with its node's member and token."""
    return [dict(r) for r in conn.execute(
        """SELECT o.*, mc.name AS machine, t.last_used FROM owned_machines o JOIN machines mc ON mc.id = o.machine_id
           JOIN tokens t ON t.id = o.token_id WHERE o.member_id = ? ORDER BY o.created_at, mc.name""", (member_id,))]


def owned(conn, token_id: int | None) -> bool:
    """Whether a node token is one a device made: its binding is strict (node_binding.check)."""
    return token_id is not None and conn.execute(
        "SELECT 1 FROM owned_machines WHERE token_id = ?", (token_id,)).fetchone() is not None


def taken(conn, name: str, online: set[str], again: dict | None = None) -> bool:
    """Whether a machine has this name already (any case), counting the machines on the stream now (`online`).
    `again`: the person's own removed machine of that name, whose member and history are its own."""
    low = name.lower()
    if low in {m.lower() for m in online}:
        return True
    member = conn.execute("SELECT id FROM members WHERE lower(handle) = ?", (low,)).fetchone()
    if member is not None and (again is None or member["id"] != again["node_id"]):
        return True
    return any(conn.execute(q, (low,) * q.count("?")).fetchone() for q in CLAIMS + (() if again else THERE))


def mine(conn, member_id: int, name: str) -> dict | None:
    """This person's machine called `name` (exactly), with its node's token: the one a join may replace
    (local_pairing.py, MB-1131). None for anyone else's, a removed one, or a name that isn't a machine's."""
    row = conn.execute("""SELECT o.*, mc.name AS machine FROM owned_machines o JOIN machines mc ON mc.id = o.machine_id
                          WHERE mc.name = ? AND o.member_id = ? AND o.token_id IS NOT NULL""",
                       (name, member_id)).fetchone()
    return dict(row) if row is not None else None


def free(conn, member_id: int, name: str, online: set[str]) -> dict | None:
    """Refused (`machine_exists`) unless `name` is one this person may add: no machine's, or their own removed
    one (returned, as `again`)."""
    row = conn.execute("""SELECT o.*, mc.name AS machine FROM owned_machines o JOIN machines mc ON mc.id = o.machine_id
                          WHERE lower(mc.name) = ?""", (name.lower(),)).fetchone()
    again = dict(row) if row is not None and row["member_id"] == member_id and row["token_id"] is None \
        and row["machine"] == name else None
    if (row is not None and again is None) or taken(conn, name, online, again):
        raise Refused("machine_exists", f"there's a machine called {name} already: give this one another name")
    return again


def add(conn, member_id: int, workspace_id: int, asked_by: int, name: str, online: set[str],
        about: str, token_hash: str | None = None) -> tuple[str | None, dict]:
    """A new machine of this person's, `name`, and its node token: (the token, the machine's row). `about`: who
    added it from where, its member's description. With `token_hash`, the token is one its new node holds already
    (a local pairing's secret, local_pairing.py), so there's none to give back. Inside a transaction."""
    if not NAME.fullmatch(name) or name.lower() == ALL:
        raise Refused("invalid_request", "name: letters, digits, - and _ (up to 32), and not `all`")
    mine = conn.execute("SELECT COUNT(*) FROM owned_machines WHERE member_id = ? AND token_id IS NOT NULL",
                        (member_id,)).fetchone()[0]
    if mine >= MAX:
        raise Refused("machine_limit", f"you have {mine} machines, the most you can: remove one first")
    again = free(conn, member_id, name, online)
    t = db.now()
    if again:
        node_id = again["node_id"]
    else:
        node_id = conn.execute("""INSERT INTO members (handle, name, kind, description, created_at)
                                  VALUES (?, ?, 'robot', ?, ?) RETURNING id""",
                               (name.lower(), name, about, t)).fetchone()[0]
    conn.execute("""INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) VALUES (?, ?, 'agent', ?)
                    ON CONFLICT DO NOTHING""", (workspace_id, node_id, t))
    token = None if token_hash else f"mb_{secrets.token_urlsafe(24)}"
    token_id = conn.execute("""INSERT INTO tokens (name, role, token_hash, member_id, created_at, kind)
                               VALUES (?, 'daemon', ?, ?, ?, 'node') RETURNING id""",
                            (name, token_hash or hash_token(token), node_id, t)).fetchone()[0]
    n = names.machine_number(conn, name, make=True)
    conn.execute("INSERT INTO node_machines (token_id, machine_id, bound_at) VALUES (?, ?, ?)", (token_id, n, t))
    out = conn.execute("""INSERT INTO owned_machines (machine_id, workspace_id, member_id, node_id, token_id, asked_by,
                                                      created_at) VALUES (?, ?, ?, ?, ?, ?, ?)
                          ON CONFLICT (machine_id) DO UPDATE SET workspace_id = excluded.workspace_id,
                          token_id = excluded.token_id, asked_by = excluded.asked_by, created_at = excluded.created_at
                          RETURNING *""", (n, workspace_id, member_id, node_id, token_id, asked_by, t)).fetchone()
    return token, {**dict(out), "machine": name}


def remove(conn, member_id: int, machine: str) -> dict | None:
    """Take one of this person's machines away: its token, and what the token made the machine's (above). The
    machine's row (before); None when it isn't one of theirs. Inside a transaction."""
    n = names.machine_number(conn, machine, make=False)
    row = conn.execute("""SELECT o.*, mc.name AS machine FROM owned_machines o JOIN machines mc ON mc.id = o.machine_id
                          WHERE o.machine_id = ? AND o.member_id = ? AND o.token_id IS NOT NULL""",
                       (n, member_id)).fetchone()
    if row is None:
        return None
    token_id = row["token_id"]
    token_name = conn.execute("SELECT name FROM tokens WHERE id = ?", (token_id,)).fetchone()["name"]
    conn.execute("DELETE FROM devices WHERE token_id = ? AND kind = ?", (token_id, devices.MACHINE))
    conn.execute("DELETE FROM machine_devices WHERE machine_id = ?", (n,))
    conn.execute("DELETE FROM machine_keys WHERE machine_id = ? AND (token_name = ? OR approved_token_name = ?)",
                 (n, token_name, token_name))
    conn.execute("DELETE FROM node_machines WHERE token_id = ?", (token_id,))
    conn.execute("DELETE FROM tokens WHERE id = ?", (token_id,))       # (owned_machines.token_id goes NULL)
    return dict(row)
