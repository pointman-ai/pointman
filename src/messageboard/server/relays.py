"""Our iroh relays (PFE-32, PFE-33, PFE-34; thread 13661 [14107]): the only relays nodes' and apps' iroh endpoints
use, n0's gone. Each endpoint registers as it asks for the list, a node's for its machine (`POST /v1/node/relays`,
at its start and every 6 h) and an app's for its device (`POST /v1/workspaces/{ws}/relays`). A relay lets through
only endpoints registered in the last week: its access check (iroh-relay's `access.http`) asks core, which reads
`iroh_endpoints` (`allowed`).

The list is core's env, so adding a region needs no node or app release: `RELAYS`, comma-separated https URLs, and
`RELAY_QUIC_PORT`, the UDP port of their QUIC address discovery (default 7842, iroh's; `none` for none)."""

from __future__ import annotations

import os
import re

from . import db

ENDPOINT_ID = re.compile(r"[0-9a-f]{64}")
QUIC_PORT = 7842
# an endpoint seen in the last week may relay; nodes come back every 6 h, apps whenever they open
FRESH = 7 * 86400
# endpoints one machine or device may hold at once (the node's own, a test node's, an older app install's): past
# these, the oldest goes, so one token can't sign strangers up to use the relays
MOST_EACH = 4


class Refused(ValueError):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status


def listed() -> list[dict]:
    """The relays, as nodes and apps get them: `[{url, quic_port}]`."""
    urls = [u.strip().rstrip("/") + "/" for u in os.environ.get("RELAYS", "").split(",") if u.strip()]
    port = os.environ.get("RELAY_QUIC_PORT", "").strip().lower()
    quic = None if port == "none" else int(port) if port.isdigit() else QUIC_PORT
    return [{"url": u, "quic_port": quic} for u in urls if u.startswith("https://")]


def register(conn, endpoint_id: str, workspace_id: int, *, machine: str | None = None,
             device_id: int | None = None) -> None:
    """`endpoint_id` is the machine's (or the device's) now, seen now; the oldest past MOST_EACH of its go."""
    if not ENDPOINT_ID.fullmatch(endpoint_id or ""):
        raise Refused(400, "endpoint_id: an iroh endpoint ID, 64 lowercase hex characters")
    if (machine is None) == (device_id is None):
        raise Refused(400, "an endpoint is a machine's or a device's")
    t = db.now()
    with db.transaction(conn):
        conn.execute("""INSERT INTO iroh_endpoints (endpoint_id, workspace_id, machine, device_id, seen_at)
                        VALUES (?, ?, ?, ?, ?)
                        ON CONFLICT (endpoint_id) DO UPDATE SET workspace_id = excluded.workspace_id,
                            machine = excluded.machine, device_id = excluded.device_id, seen_at = excluded.seen_at""",
                     (endpoint_id, workspace_id, machine, device_id, t))
        whose, value = ("machine", machine) if machine is not None else ("device_id", device_id)
        conn.execute(f"""DELETE FROM iroh_endpoints WHERE endpoint_id IN (
                             SELECT endpoint_id FROM iroh_endpoints WHERE workspace_id = ? AND {whose} = ?
                             ORDER BY seen_at DESC OFFSET ?)""", (workspace_id, value, MOST_EACH))


def allowed(conn, endpoint_id: str) -> bool:
    """Whether a relay may let `endpoint_id` through: registered, and seen within FRESH."""
    if not ENDPOINT_ID.fullmatch(endpoint_id or ""):
        return False
    return conn.execute("SELECT 1 FROM iroh_endpoints WHERE endpoint_id = ? AND seen_at > ?",
                        (endpoint_id, db.now() - FRESH)).fetchone() is not None
