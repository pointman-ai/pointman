"""An extension's vault items follow it to every machine it's on (MB-585; James, thread 649 [17709]: rota is the
workspace's, so its accounts go to every machine of the workspace that runs it).

- **Its items** are `<extension>.<label>`, as the node opens them for it (`GET /v1/node/vault`): rota's accounts are
  `rota.<label>`.
- **An install** queued for a machine (`ext_scope.queue`) has each item that machine has no seal of sealed for it by
  a machine that holds it and is online (a `secret_reseal` job, mcp_servers.reseal), before the node has the job, so
  the extension's first count of its items finds them (no sign-in card for accounts the workspace has already).
- **The extension listing its items** on a machine does the same, for one already running it there.
- **A new version** of an item goes where the extension runs too (vault.machines), so the vault keeps those seals.

Only machines approved for secrets get a seal; a reseal already under way isn't asked for twice.
"""

from __future__ import annotations

import json
import re

from . import vault

ITEM = re.compile(r"^([a-z][a-z0-9_]{1,31})\.[A-Za-z0-9_.-]{1,63}$")    # rota.work: <extension>.<label>


def items(conn, workspace_id: int, extension: str) -> list[str]:
    """The workspace's vault items that are this extension's (`<extension>.<label>`), not revoked."""
    rows = conn.execute("SELECT name FROM vault_items WHERE workspace_id = ? AND revoked_at IS NULL ORDER BY name",
                        (workspace_id,)).fetchall()
    return [r["name"] for r in rows if (m := ITEM.match(r["name"])) and m.group(1) == extension]


def follow(conn, workspace_id: int, machine: str, extension: str) -> list[int]:
    """The extension is going on (or is on) `machine`: each of its items sealed for that machine where it has no seal
    yet (a `secret_reseal` job each). Returns the jobs."""
    from .mcp_servers import reseal     # mcp_servers imports ext_scope, which calls this

    return [j for name in items(conn, workspace_id, extension)
            if (j := reseal(conn, workspace_id, name, [machine])) is not None]


def machines_for_item(conn, name: str) -> set[str]:
    """Where an extension's item goes because the extension runs there: the machines of its workspace whose node last
    reported it installed (node health's `extension/<id>`). Empty for any other item."""
    m = ITEM.match(name or "")
    it = vault.item(conn, name) if m else None
    if it is None:
        return set()
    part = f"extension/{m.group(1)}"
    out = set()
    for r in conn.execute("""SELECT mc.name AS machine, h.parts FROM node_health h JOIN machines mc ON mc.id = h.machine_id
                             WHERE h.workspace_id = ?""", (it["workspace_id"],)):
        if part in r["parts"] and any(isinstance(p, dict) and p.get("id") == part for p in json.loads(r["parts"])):
            out.add(r["machine"])
    return out
