"""A node's view of the workspace's MCP servers (mcp_servers.py): the servers on its machine, its secrets as seals to
it alone. People set them up as extensions of kind `mcp` (v1/extensions.py; James, thread 10562 [10780])."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Query

from .. import mcp_servers, node_binding, sessions
from .. import db as core_db
from .common import ApiError, caller, conn

router = APIRouter()


@router.get("/node/agent/mcp-servers", include_in_schema=False)
def node_mcp_servers(machine: str = Query(min_length=1, max_length=64), p=Depends(caller),
                     c: sqlite3.Connection = Depends(conn)):
    """Every server on this node's machine, each with the handles of the machine's agents it's for, and each
    secret it names as a seal to this machine (null until there's one: an `mcp.changed` follows)."""
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "this is a node's, with its node's token")
    machine = sessions.clean_machine(machine)
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    servers = mcp_servers.for_machine(c, machine)
    if any(v is None for s in servers for v in s["secrets"].values()):
        # one not sealed here yet (this machine's key approved since, say): a holder's asked to, and an
        # mcp.changed follows once it has
        with core_db.transaction(c):
            for s in mcp_servers.listing(c, node_binding.workspace_of_machine(c, machine)):
                if s["name"] in {x["name"] for x in servers}:
                    mcp_servers.seal_where_needed(c, s)
    return {"servers": servers}
