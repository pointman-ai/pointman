"""Each node on this core process's stream now, copied into the database for the Rust core (crates/pointman-core),
which can't see this process's memory (stream.py Streams): a machine on the stream is online, and the harnesses its
node has installed are only said there. Python reads its own memory, never this table.

Written only when something changes: a node's hello, an update that changes its extensions or harnesses, its close.
Each row names the core process that holds the stream (MB_CORE_ID, the same on every deploy: `board` in compose, each
cell's own from the provisioner; else the host's name, outside them), and a starting core clears only its own. So
one id is one Python process: never run two workers under the same id, or each start clears the other's rows. A reader trusts a row only while its machine's heartbeat is fresh, so a row a crash left behind never
reads as online. No triggers: it's out of the change feed (pg.py), so a hello wakes nothing."""

from __future__ import annotations

import json
import socket

from ..env import env

CORE = env("CORE_ID") or socket.gethostname()


def said(conn, node) -> None:
    """A node's hello."""
    conn.execute("""INSERT INTO node_streams (core, conn_id, token_name, machine, bound, workspace_id, extensions,
                                              harnesses, since, kinds, version) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                    ON CONFLICT (core, conn_id) DO NOTHING""",
                 (CORE, node.conn_id, node.token_name, node.machine, int(node.bound), node.workspace_id,
                  json.dumps(node.extensions), json.dumps(node.harnesses), node.since, json.dumps(node.kinds),
                  node.version))


def changed(conn, node) -> None:
    """An update that changed what it runs, has or takes: its row only, so one that lands after its close (the
    stream cancelled while its thread ran) never brings the row back."""
    conn.execute("UPDATE node_streams SET extensions = ?, harnesses = ?, kinds = ? WHERE core = ? AND conn_id = ?",
                 (json.dumps(node.extensions), json.dumps(node.harnesses), json.dumps(node.kinds), CORE, node.conn_id))


def gone(conn, conn_id: str) -> None:
    conn.execute("DELETE FROM node_streams WHERE core = ? AND conn_id = ?", (CORE, conn_id))


def started(conn) -> None:
    """This core process starts with no streams: what it held before it last stopped goes."""
    conn.execute("DELETE FROM node_streams WHERE core = ?", (CORE,))
