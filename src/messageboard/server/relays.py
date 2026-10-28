"""Our iroh relays (PFE-32, PFE-33, PFE-34, PFE-39; thread 13661 [14107], [14340]): the only relays nodes' and apps'
iroh endpoints use, n0's gone, and one network of them for every workspace's core. Each endpoint registers as it asks
for the list, a node's for its machine (`POST /v1/node/relays`, at its start and every 6 h) and an app's for its
device (`POST /v1/workspaces/{ws}/relays`). Core records it (`iroh_endpoints`), passes it up to api.pointman.ai's
registry with its own cloud token (`passed_up`: CLOUD_URL, CLOUD_TOKEN) and answers with the list the cloud gives
back. The relays ask the cloud, not core, whom to let through: an endpoint any core passed up in the last week
(src/messageboard/cloud/relays.py). So adding a region is the cloud's env alone, with no core, node or app release.

A core with no CLOUD_TOKEN isn't on our relays: its nodes and apps get none and go direct. When the cloud doesn't
answer, the node or app is told so and asks again (a node in a minute); the relays go on letting through what they
were.

A core with RELAY_WATCH on (ours: whoever runs it is told) watches each relay (`Watch`): its `/healthz` every minute,
and after DOWN_AFTER failed looks in a row, a Needs you record for the person who runs this core (db.owner_member),
cleared when it answers again (PFE-32: "monitor it with an alert"). A relay down means nodes and apps that can't reach
each other directly lose their path. And the relays' bytes, hourly (`GET /v1/relay/usage`, which the relays report to
the cloud): past RELAY_MONTH_ALERT_GB sent this month or RELAY_DAY_ALERT_GB today, across every relay, another
record, cleared when they're back under (PFE-41: their traffic is billed per TB). A cell's core leaves it off: its
owner can do nothing about our relays."""

from __future__ import annotations

import json
import logging
import re
import threading
import time
import urllib.error
import urllib.request
from urllib.parse import urlsplit

from . import db, decisions, names, needs, settings
from ..env import env

log = logging.getLogger(__name__)

ENDPOINT_ID = re.compile(r"[0-9a-f]{64}")
# endpoints one machine or device may hold at once (the node's own, a test node's, an older app install's): past
# these, the oldest goes (the cloud keeps to the same, and to 32 a core unless CLOUD_RELAY_CAPS gives it more)
MOST_EACH = 4
WATCH_EVERY = 60            # seconds between looks at each relay
DOWN_AFTER = 3              # failed looks in a row before the person who runs core is told (about 3 minutes)
LOOK_TIMEOUT = 10           # seconds a look waits for a relay's /healthz
CLOUD_WAIT = 10             # seconds core waits for the cloud's registry
LIST_AGE = 3600             # seconds the watch goes on the list it has before asking the cloud for it again
USAGE_EVERY = 3600          # seconds between reads of the relays' bytes
GB = 1000 ** 3
BYTES_ID = "core/relays/bytes"


class Refused(ValueError):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status


def register(conn, endpoint_id: str, workspace_id: int, *, machine: str | None = None,
             device_id: int | None = None) -> None:
    """`endpoint_id` is the machine's (or the device's) now, seen now; the oldest past MOST_EACH of its go."""
    if not ENDPOINT_ID.fullmatch(endpoint_id or ""):
        raise Refused(400, "endpoint_id: an iroh endpoint ID, 64 lowercase hex characters")
    if (machine is None) == (device_id is None):
        raise Refused(400, "an endpoint is a machine's or a device's")
    t = db.now()
    with db.transaction(conn):
        n = names.machine_number(conn, machine, make=True) if machine is not None else None
        conn.execute("""INSERT INTO iroh_endpoints (endpoint_id, workspace_id, machine_id, device_id, seen_at)
                        VALUES (?, ?, ?, ?, ?)
                        ON CONFLICT (endpoint_id) DO UPDATE SET workspace_id = excluded.workspace_id,
                            machine_id = excluded.machine_id, device_id = excluded.device_id, seen_at = excluded.seen_at""",
                     (endpoint_id, workspace_id, n, device_id, t))
        whose, value = ("machine_id", n) if machine is not None else ("device_id", device_id)
        conn.execute(f"""DELETE FROM iroh_endpoints WHERE endpoint_id IN (
                             SELECT endpoint_id FROM iroh_endpoints WHERE workspace_id = ? AND {whose} = ?
                             ORDER BY seen_at DESC OFFSET ?)""", (workspace_id, value, MOST_EACH))


def passed_up(endpoint_id: str, *, machine: str | None = None, device_id: int | None = None) -> list[dict]:
    """`endpoint_id` passed up to the cloud's registry for this core's machine or device, so our relays let it
    through; the relay list it answers, `[{url, quic_port}]`. No CLOUD_TOKEN: none. Refused (502) when the cloud
    doesn't take it."""
    if not env("CLOUD_TOKEN"):
        return []
    kind, owner = ("machine", machine) if machine is not None else ("device", str(device_id))
    got = _relays(_cloud("POST", "/v1/relay/endpoints", {"endpoint_id": endpoint_id, "kind": kind, "owner": owner}))
    _last.update(relays=got, at=time.monotonic())
    return got


# the list the cloud last answered, and when: the watch's, between its own asks
_last: dict = {"relays": None, "at": 0.0}
_asking = threading.Lock()


def current() -> list[dict]:
    """The relay list as the cloud last gave it, asked again (`GET /v1/relay/list`) once it's LIST_AGE old; the one
    there was while the cloud doesn't answer."""
    with _asking:
        if _last["relays"] is None or time.monotonic() - _last["at"] > LIST_AGE:
            try:
                _last.update(relays=_relays(_cloud("GET", "/v1/relay/list")), at=time.monotonic())
            except Refused as e:
                log.warning("relays: the list: %s", e)
        return list(_last["relays"] or [])


def _cloud(method: str, path: str, body: dict | None = None) -> dict:
    """One call to api.pointman.ai with this core's cloud token: its JSON answer, else Refused (502) saying why."""
    url = (env("CLOUD_URL") or "https://api.pointman.ai").rstrip("/") + path
    req = urllib.request.Request(url, method=method, data=json.dumps(body).encode() if body is not None else None,
                                 headers={"Authorization": f"Bearer {env('CLOUD_TOKEN') or ''}",
                                          "Content-Type": "application/json", "Accept": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=CLOUD_WAIT) as r:
            return json.loads(r.read(1 << 16) or b"{}")
    except urllib.error.HTTPError as e:
        why = "it doesn't take this core's token (MB_CLOUD_TOKEN)" if e.code == 401 else f"it answered {e.code}"
        raise Refused(502, f"our relays' registry ({urlsplit(url).hostname}): {why}") from None
    except (urllib.error.URLError, OSError, ValueError) as e:
        raise Refused(502, f"our relays' registry ({urlsplit(url).hostname}) didn't answer "
                           f"({getattr(e, 'reason', e)})") from None


def _relays(answer: dict) -> list[dict]:
    """The cloud's list as core passes it on: https URLs, each with a port or none."""
    out = []
    listed = answer.get("relays") if isinstance(answer, dict) else None
    for r in listed if isinstance(listed, list) else []:
        url, port = (r.get("url"), r.get("quic_port")) if isinstance(r, dict) else (None, None)
        if isinstance(url, str) and url.startswith("https://") and (port is None or isinstance(port, int)):
            out.append({"url": url, "quic_port": port})
    return out


def usage() -> list[dict]:
    """Each relay's bytes today and this month (UTC), as the cloud counts them from the relays' own reports
    (`GET /v1/relay/usage`): `[{relay, today: {sent, recv}, month: {sent, recv}, since}]`, `since` the first day this
    month it counted. Refused (502) when the cloud doesn't answer."""
    answer = _cloud("GET", "/v1/relay/usage")
    listed = answer.get("relays") if isinstance(answer, dict) else None
    out = []
    for r in listed if isinstance(listed, list) else []:
        try:
            out.append({"relay": str(r["relay"]), "since": r.get("since"),
                        **{k: {"sent": int(r[k]["sent"]), "recv": int(r[k]["recv"])} for k in ("today", "month")}})
        except (KeyError, TypeError, ValueError, AttributeError):
            continue
    return out


def thresholds() -> tuple[float, float]:
    """RELAY_MONTH_ALERT_GB and RELAY_DAY_ALERT_GB: GB (10^9 bytes) sent across every relay this month, and today,
    past which whoever runs core is told."""
    out = []
    for name, value in (("RELAY_MONTH_ALERT_GB", env("RELAY_MONTH_ALERT_GB", "1000")),
                        ("RELAY_DAY_ALERT_GB", env("RELAY_DAY_ALERT_GB", "100"))):
        try:
            gb = float(value.strip())
        except ValueError:
            gb = 0.0
        if not gb > 0:
            raise settings.SettingError(f"{settings.given(name)}={value!r}: GB, more than 0")
        out.append(gb)
    return out[0], out[1]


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
    Needs you record `core/relays/<host>` for the person who runs this core; up again, it's cleared. And their bytes:
    what was past its alert at the last read, and since when (`bytes_once`). In memory, as core runs one; a record
    left from before a restart is cleared at the relay's first good look, or the first read of the bytes."""

    def __init__(self, looker=look, clock=time.time, reader=usage):
        self.look, self.clock, self.read = looker, clock, reader
        self.failed: dict[str, int] = {}
        self.since: dict[str, float] = {}
        self.read_at: float | None = None          # the last read of the bytes
        self.over: tuple[str, ...] | None = None    # past its alert then: "month", "today"; None before a read
        self.over_since: dict[str, float] = {}

    def once(self, conn, listed: list[dict]) -> list[str]:
        """One look at every relay in `listed`; what changed, for the log."""
        said = []
        for relay in listed:
            url = relay["url"]
            host = urlsplit(url).hostname or url
            why = self.look(url)
            if why is None:
                if self.failed.pop(url, 0) >= DOWN_AFTER or _raised(conn, _rid(host)):
                    _clear(conn, _rid(host))
                    log.info("relays: %s answers again", host)
                    said.append(f"{host} is back")
                self.since.pop(url, None)
                continue
            self.failed[url] = self.failed.get(url, 0) + 1
            self.since.setdefault(url, self.clock())
            if self.failed[url] == DOWN_AFTER:
                _raise(conn, host, url, why, self.since[url])
                said.append(f"{host} is down: {why}")
        return said

    def bytes_once(self, conn) -> list[str]:
        """The relays' bytes, once USAGE_EVERY has passed since the last read: sent across every relay past
        RELAY_MONTH_ALERT_GB this month or RELAY_DAY_ALERT_GB today (UTC), a Needs you record `core/relays/bytes` for
        whoever runs core, put again only when what's past changes; nothing past (a new day, a new month), cleared.
        What changed, for the log."""
        now = self.clock()
        if self.read_at is not None and now - self.read_at < USAGE_EVERY:
            return []
        month_gb, day_gb = thresholds()
        try:
            used = self.read()
        except Refused as e:
            log.warning("relays: their bytes: %s", e)
            return []
        self.read_at = now
        sent = {"month": sum(r["month"]["sent"] for r in used), "today": sum(r["today"]["sent"] for r in used)}
        over = tuple(k for k, gb in (("month", month_gb), ("today", day_gb)) if sent[k] > gb * GB)
        self.over_since = {k: self.over_since.get(k, now) for k in over}
        before, self.over = self.over, over
        if not over:
            if before or (before is None and _raised(conn, BYTES_ID)):
                _clear(conn, BYTES_ID)
                return ["their bytes are back under the alerts"]
            return []
        if over == before:
            return []
        title = _raise_bytes(conn, used, over, month_gb, day_gb, self.over_since)
        return [title]


def _operator(conn) -> tuple[int, str, int] | None:
    """Who runs this core, as (member id, handle, their first workspace)."""
    mid = db.owner_member(conn)
    row = conn.execute("""SELECT m.handle, w.workspace_id FROM members m JOIN workspace_members w ON w.member_id = m.id
                          WHERE m.id = ? ORDER BY w.joined_at LIMIT 1""", (mid,)).fetchone()
    return (mid, row["handle"], row["workspace_id"]) if row else None


def _rid(host: str) -> str:
    return "core/relays/" + re.sub(r"[^A-Za-z0-9_.+-]", "-", host)[:32]


def _raised(conn, rid: str) -> bool:
    return conn.execute("SELECT 1 FROM needs_records WHERE id = ?", (rid,)).fetchone() is not None


def _put(conn, raw: dict) -> str | None:
    """`raw` on Needs you for whoever runs this core: their handle, or None when nobody does."""
    who = _operator(conn)
    if who is None:
        return None
    _, handle, ws = who
    with db.transaction(conn):
        touched = needs.put_one(conn, ws, "core", {**raw, "for": [handle]}, "core")
        decisions.refresh(conn, sorted(touched))
    return handle


def _raise(conn, host: str, url: str, why: str, since: float) -> None:
    at = time.strftime("%H:%M UTC", time.gmtime(since))
    handle = _put(conn, {"id": _rid(host), "state": "error", "app": "pointman", "title": f"Relay {host} is down",
                         "msg": f"{why}, since {at}. Nodes and apps that can't reach each other directly have no path "
                                "through it until it's back (docs/dev/relays.md).",
                         "action": {"label": "Its health", "open": url + "healthz"}})
    if handle is None:
        log.warning("relays: %s is down (%s), and nobody runs this core to tell", host, why)
    else:
        log.warning("relays: %s is down (%s): told @%s", host, why, handle)


def _size(n: int) -> str:
    """Bytes as people read them: GB or TB, 10^9 and 10^12."""
    if n >= 1000 * GB:
        return f"{n / GB / 1000:.2f} TB"
    return f"{n / GB:.1f} GB" if n < 10 * GB else f"{n / GB:.0f} GB"


def _when(t: float) -> str:
    g = time.gmtime(t)
    return f"{g.tm_mday} {time.strftime('%b %H:%M UTC', g)}"


def _raise_bytes(conn, used: list[dict], over: tuple[str, ...], month_gb: float, day_gb: float,
                 since: dict[str, float]) -> str:
    """The record saying which of the month's and today's sent bytes are past their alerts: how much in all and
    from each relay, the most first, and since when. Its title."""
    words = {"month": "this month", "today": "today"}
    total = {k: sum(r[k]["sent"] for r in used) for k in over}
    title = "Our relays sent " + ", ".join(f"{_size(total[k])} {words[k]}" for k in over)
    parts = []
    for k in over:
        each = sorted((r for r in used if r[k]["sent"]), key=lambda r: -r[k]["sent"])
        counted = min((r["since"] for r in used if r["since"]), default=None) if k == "month" else None
        name, gb = ("RELAY_MONTH_ALERT_GB", month_gb) if k == "month" else ("RELAY_DAY_ALERT_GB", day_gb)
        parts.append(f"{_size(total[k])} sent {words[k]} (UTC{f', counted from {counted}' if counted else ''}), past "
                     f"{name} ({gb:g} GB) since {_when(since[k])}: "
                     + ", ".join(f"{r['relay']} {_size(r[k]['sent'])}" for r in each) + ".")
    msg = " ".join(parts) + " Each relay's included traffic and its price past that: docs/dev/relays.md."
    handle = _put(conn, {"id": BYTES_ID, "state": "error", "app": "pointman", "title": title, "msg": msg})
    log.warning("relays: %s%s", title, f": told @{handle}" if handle else ", and nobody runs this core to tell")
    return title


def _clear(conn, rid: str) -> None:
    rows = conn.execute("SELECT workspace_id FROM needs_records WHERE id = ?", (rid,)).fetchall()
    for r in rows:
        with db.transaction(conn):
            touched = needs.clear(conn, r["workspace_id"], rid, "core")
            decisions.refresh(conn, sorted(touched))
