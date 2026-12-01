"""Each node's token speaks for one machine (security review M2, thread 1809 [1882]).

A node says which machine it's on (in its stream hello, a claim, a resident report, its wake list,
its key). Without a binding any node token could say it's another machine, and take that machine's
jobs (wake prompts among them) or speak for its sessions. So each node token is bound to the first
machine it speaks for (seeded from the machine keys already sent), and any other is a mismatch.

**Rolled out in two steps:** with MB_NODE_BINDING unset (log), a mismatch is audited once
(`node.machine_mismatch`) and allowed, so a node that names its machine two ways shows up before
anything is refused; with MB_NODE_BINDING=enforce, a mismatch is refused (403). A token a device made with its
machine (machines.py, POST /v1/me/nodes) is bound when it's made, and refused whatever MB_NODE_BINDING says.
"""

from __future__ import annotations

from ..env import env
from . import audit, db, names, sessions

_reported: set[tuple[int, str]] = set()          # mismatches audited already (once each per process)


class Mismatch(Exception):
    def __init__(self, bound: str):
        super().__init__(f"this node's token speaks for {bound}, not another machine")
        self.bound = bound


def enforcing() -> bool:
    return env("NODE_BINDING", "log") == "enforce"


def seed(conn) -> None:
    """At start (schema.create): a node token that sent exactly one machine's key speaks for that
    machine, so tokens made before binding are bound without waiting for their next call."""
    conn.execute("""INSERT INTO node_machines (token_id, machine_id, bound_at)
                    SELECT t.id, MIN(k.machine_id), ? FROM tokens t JOIN machine_keys k ON k.token_name = t.name
                    WHERE t.kind = 'node' GROUP BY t.id HAVING COUNT(DISTINCT k.machine_id) = 1
                    ON CONFLICT DO NOTHING""", (db.now(),))


def is_node(p) -> bool:
    return p is not None and (p.token_kind == "node" or (p.token_kind is None and p.role == "daemon"))


def machine_of(conn, token_id: int | None) -> str | None:
    """The machine a node token speaks for, once bound."""
    if token_id is None:
        return None
    row = conn.execute("""SELECT mc.name FROM node_machines n JOIN machines mc ON mc.id = n.machine_id
                          WHERE n.token_id = ?""", (token_id,)).fetchone()
    return row[0] if row else None


def origin(conn, principal_for_token, member_id: int, headers) -> tuple[str, str | None] | None:
    """The machine a call comes from, and its folder there, when core can be sure of it (options.proto `from_machine`:
    the secrets tools, a file sent from the caller's machine): a session its machine identified, or one its node started
    and vouches for. A header alone isn't enough: an agent knows its own token and session, and could otherwise point a
    share or save at another machine (security review, 4 October, H4), so the machine is the one the vouching node is
    bound to. None when it can't tell."""
    m = conn.execute(f"SELECT session_id, {names.machine_named('machine_id')}, cwd FROM members WHERE id = ?",
                     (member_id,)).fetchone()
    if m is not None and m["session_id"] and m["machine"]:
        return m["machine"], m["cwd"]
    headers = headers or {}
    started = headers.get("x-mb-session")
    node = principal_for_token(conn, headers.get("x-mb-node") or "")
    machine = machine_of(conn, getattr(node, "token_id", None)) if is_node(node) else None
    if started and machine and sessions.run_member(conn, started) == member_id:
        row = conn.execute("SELECT cwd FROM machine_sessions WHERE session_id = ? ORDER BY seen_at DESC LIMIT 1",
                           (started,)).fetchone()
        return machine, row["cwd"] if row else None
    return None


def check(conn, p, machine: str | None) -> None:
    """The node `p` says it's on `machine`: bind it the first time; after that, a different machine
    is audited (once) and, when enforcing or for a token a device made with its machine, refused with Mismatch."""
    from . import machines      # (it needs devices, which needs this)

    if not is_node(p) or not machine or getattr(p, "token_id", None) is None:
        return
    machine = sessions.clean_machine(str(machine))
    bound = machine_of(conn, p.token_id)
    if bound is None:
        conn.execute("""INSERT INTO node_machines (token_id, machine_id, bound_at) VALUES (?, ?, ?)
                        ON CONFLICT DO NOTHING""",
                     (p.token_id, names.machine_number(conn, machine, make=True), db.now()))
        return
    if bound == machine:
        return
    if (p.token_id, machine) not in _reported:
        _reported.add((p.token_id, machine))
        audit.by(conn, p, "node.machine_mismatch", f"node_{p.token_id}", {"bound": bound, "said": machine})
    if enforcing() or machines.owned(conn, p.token_id):
        raise Mismatch(bound)


def workspace_of_machine(conn, machine: str) -> int:
    """The workspace a machine is in: its node token's (bound to it, else the one that sent its key).
    One no token speaks for counts as the first workspace's, the board from before workspaces (security
    review 2026-10-07, B6)."""
    n = names.machine_number(conn, machine, make=False)
    row = conn.execute("""SELECT w.workspace_id FROM node_machines n JOIN tokens t ON t.id = n.token_id
                          JOIN workspace_members w ON w.member_id = t.member_id
                          WHERE n.machine_id = ? ORDER BY n.bound_at, w.workspace_id LIMIT 1""", (n,)).fetchone() \
        or conn.execute("""SELECT w.workspace_id FROM machine_keys k JOIN tokens t ON t.name = k.token_name
                           JOIN workspace_members w ON w.member_id = t.member_id
                           WHERE k.machine_id = ? ORDER BY w.workspace_id LIMIT 1""", (n,)).fetchone()
    return row[0] if row else 1


def known_machine_in(conn, ws: int, name: str | None) -> int | None:
    """names.known_machine for workspace `ws`: another workspace's machine is "no machine called X" too, as if it
    weren't there, so a job or a check names only the caller's own machines (MB-1022)."""
    n = names.known_machine(conn, name)
    if n is not None and workspace_of_machine(conn, name) != ws:
        raise names.NotFound("machine", name, f"no machine called {name}")
    return n


def workspace_for(conn, machine: str | None, member_id: int | None) -> int:
    """The workspace of a job core writes for an agent or a person: the member's, so another workspace that bound the
    same machine name first never claims it (MB-1023), else its machine's."""
    if member_id is not None:
        return audit.workspace_of(conn, member_id)
    return workspace_of_machine(conn, machine) if machine else 1
