"""Each node's token speaks for one machine (security review M2, thread 1809 [1882]).

A node says which machine it's on (in its stream hello, a claim, a resident report, its wake list,
its key). Without a binding any node token could say it's another machine, and take that machine's
jobs (wake prompts among them) or speak for its sessions. So each node token is bound to the first
machine it speaks for (seeded from the machine keys already sent), and any other is a mismatch.

**Rolled out in two steps:** with MB_NODE_BINDING unset (log), a mismatch is audited once
(`node.machine_mismatch`) and allowed, so a node that names its machine two ways shows up before
anything is refused; with MB_NODE_BINDING=enforce, a mismatch is refused (403).
"""

from __future__ import annotations

from ..env import env
from . import audit, db, sessions

SCHEMA = """
CREATE TABLE IF NOT EXISTS node_machines (      -- the machine each node token speaks for (node_binding.py)
    token_id INTEGER PRIMARY KEY REFERENCES tokens(id),
    machine TEXT NOT NULL,
    bound_at REAL NOT NULL
);
"""

_reported: set[tuple[int, str]] = set()          # mismatches audited already (once each per process)


class Mismatch(Exception):
    def __init__(self, bound: str):
        super().__init__(f"this node's token speaks for {bound}, not another machine")
        self.bound = bound


def enforcing() -> bool:
    return env("NODE_BINDING", "log") == "enforce"


def migrate(db_path) -> None:
    conn = db.connect(db_path)
    try:
        if not db.is_postgres(conn):         # (Postgres has the table in pg.SCHEMA)
            conn.executescript(SCHEMA)
        # seed: a node token that sent exactly one machine's key speaks for that machine
        conn.execute("""INSERT INTO node_machines (token_id, machine, bound_at)
                        SELECT t.id, MIN(k.machine), ? FROM tokens t JOIN machine_keys k ON k.token_name = t.name
                        WHERE t.kind = 'node' GROUP BY t.id HAVING COUNT(DISTINCT k.machine) = 1
                        ON CONFLICT DO NOTHING""", (db.now(),))
    finally:
        conn.close()


def is_node(p) -> bool:
    return p is not None and (p.token_kind == "node" or (p.token_kind is None and p.role == "daemon"))


def machine_of(conn, token_id: int | None) -> str | None:
    """The machine a node token speaks for, once bound."""
    if token_id is None:
        return None
    row = conn.execute("SELECT machine FROM node_machines WHERE token_id = ?", (token_id,)).fetchone()
    return row[0] if row else None


def check(conn, p, machine: str | None) -> None:
    """The node `p` says it's on `machine`: bind it the first time; after that, a different machine
    is audited (once) and, when enforcing, refused with Mismatch."""
    if not is_node(p) or not machine or getattr(p, "token_id", None) is None:
        return
    machine = sessions.clean_machine(str(machine))
    bound = machine_of(conn, p.token_id)
    if bound is None:
        conn.execute("INSERT INTO node_machines (token_id, machine, bound_at) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
                     (p.token_id, machine, db.now()))
        return
    if bound == machine:
        return
    if (p.token_id, machine) not in _reported:
        _reported.add((p.token_id, machine))
        audit.by(conn, p, "node.machine_mismatch", f"node_{p.token_id}", {"bound": bound, "said": machine})
    if enforcing():
        raise Mismatch(bound)
