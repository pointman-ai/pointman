"""Our iroh relays (PFE-32, PFE-33, PFE-34; thread 13661 [14107]): the only relays nodes' and apps' iroh endpoints
use, n0's gone. Each endpoint registers as it asks for the list, a node's for its machine (`POST /v1/node/relays`,
at its start and every 6 h) and an app's for its device (`POST /v1/workspaces/{ws}/relays`). A relay lets through
only endpoints registered in the last week: its access check (iroh-relay's `access.http`) asks core, which reads
`iroh_endpoints` (`allowed`), with the relays' own token (`RELAY_ACCESS_TOKEN`).

The list is core's env, so adding a region needs no node or app release: `RELAYS`, comma-separated https URLs, and
`RELAY_QUIC_PORT`, the UDP port of their QUIC address discovery (default 7842, iroh's; `none` for none).

Core watches each relay (`Watch`): its `/healthz` every minute, and after DOWN_AFTER failed looks in a row, a Needs you
record for the person who runs this core (db.owner_member), cleared when it answers again (PFE-32: "monitor it with
an alert"). A relay down means nodes and apps that can't reach each other directly lose their path."""

from __future__ import annotations

import hmac
import json
import logging
import re
import time
import urllib.error
import urllib.request
from urllib.parse import urlsplit

from . import db, decisions, needs
from ..env import env

log = logging.getLogger(__name__)

ENDPOINT_ID = re.compile(r"[0-9a-f]{64}")
QUIC_PORT = 7842
# an endpoint seen in the last week may relay; nodes come back every 6 h, apps whenever they open
FRESH = 7 * 86400
# endpoints one machine or device may hold at once (the node's own, a test node's, an older app install's): past
# these, the oldest goes, so one token can't sign strangers up to use the relays
MOST_EACH = 4
WATCH_EVERY = 60            # seconds between looks at each relay
DOWN_AFTER = 3              # failed looks in a row before the person who runs core is told (about 3 minutes)
LOOK_TIMEOUT = 10           # seconds a look waits for a relay's /healthz


class Refused(ValueError):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status


def listed() -> list[dict]:
    """The relays, as nodes and apps get them: `[{url, quic_port}]`."""
    urls = [u.strip().rstrip("/") + "/" for u in (env("RELAYS") or "").split(",") if u.strip()]
    port = (env("RELAY_QUIC_PORT") or "").strip().lower()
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


def token_ok(given: str | None) -> bool:
    """Whether `given` is the relays' token for the access check (RELAY_ACCESS_TOKEN). Unset, nothing is: then no
    relay can ask, so none lets anyone through."""
    want = env("RELAY_ACCESS_TOKEN") or ""
    return bool(want) and bool(given) and hmac.compare_digest(given.encode(), want.encode())


def look(url: str) -> str | None:
    """One look at a relay: None when its /healthz answers 200 with status ok, else what was wrong."""
    try:
        with urllib.request.urlopen(url + "healthz", timeout=LOOK_TIMEOUT) as r:
            body = json.loads(r.read(4096) or b"{}")
        return None if body.get("status") == "ok" else f"/healthz said {str(body)[:120]}"
    except urllib.error.HTTPError as e:
        return f"/healthz answered {e.code}"
    except (urllib.error.URLError, OSError, ValueError) as e:
        return f"/healthz didn't answer ({getattr(e, 'reason', e)})"


class Watch:
    """The relays as core last saw them: failed looks in a row each, and since when. Down for DOWN_AFTER looks, a
    Needs you record `core/relays/<host>` for the person who runs this core; up again, it's cleared. In memory, as
    core runs one; a record left from before a restart is cleared at the relay's first good look."""

    def __init__(self, looker=look, clock=time.time):
        self.look, self.clock = looker, clock
        self.failed: dict[str, int] = {}
        self.since: dict[str, float] = {}

    def once(self, conn) -> list[str]:
        """One look at every relay in the list; what changed, for the log."""
        said = []
        for relay in listed():
            url = relay["url"]
            host = urlsplit(url).hostname or url
            why = self.look(url)
            if why is None:
                if self.failed.pop(url, 0) >= DOWN_AFTER or _raised(conn, host):
                    _clear(conn, host)
                    said.append(f"{host} is back")
                self.since.pop(url, None)
                continue
            self.failed[url] = self.failed.get(url, 0) + 1
            self.since.setdefault(url, self.clock())
            if self.failed[url] == DOWN_AFTER:
                _raise(conn, host, url, why, self.since[url])
                said.append(f"{host} is down: {why}")
        return said


def _operator(conn) -> tuple[int, str, int] | None:
    """Who runs this core, as (member id, handle, their first workspace)."""
    mid = db.owner_member(conn)
    row = conn.execute("""SELECT m.handle, w.workspace_id FROM members m JOIN workspace_members w ON w.member_id = m.id
                          WHERE m.id = ? ORDER BY w.joined_at LIMIT 1""", (mid,)).fetchone()
    return (mid, row["handle"], row["workspace_id"]) if row else None


def _rid(host: str) -> str:
    return "core/relays/" + re.sub(r"[^A-Za-z0-9_.+-]", "-", host)[:32]


def _raised(conn, host: str) -> bool:
    return conn.execute("SELECT 1 FROM needs_records WHERE id = ?", (_rid(host),)).fetchone() is not None


def _raise(conn, host: str, url: str, why: str, since: float) -> None:
    who = _operator(conn)
    if who is None:
        log.warning("relays: %s is down (%s), and nobody runs this core to tell", host, why)
        return
    _, handle, ws = who
    at = time.strftime("%H:%M UTC", time.gmtime(since))
    raw = {"id": _rid(host), "state": "error", "app": "pointman", "title": f"Relay {host} is down",
           "msg": f"{why}, since {at}. Nodes and apps that can't reach each other directly have no path through it "
                  "until it's back (docs/dev/relays.md).", "for": [handle],
           "action": {"label": "Its health", "open": url + "healthz"}}
    with db.transaction(conn):
        touched = needs.put_one(conn, ws, "core", raw, "core")
        decisions.refresh(conn, sorted(touched))
    log.warning("relays: %s is down (%s): told @%s", host, why, handle)


def _clear(conn, host: str) -> None:
    rows = conn.execute("SELECT workspace_id FROM needs_records WHERE id = ?", (_rid(host),)).fetchall()
    for r in rows:
        with db.transaction(conn):
            touched = needs.clear(conn, r["workspace_id"], _rid(host), "core")
            decisions.refresh(conn, sorted(touched))
    log.info("relays: %s answers again", host)
