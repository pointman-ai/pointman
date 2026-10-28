"""A command on a machine that acts as a person, approved from their device (James, thread 10562 [11200]; irohnix's
spec [11205], amended [11215]; pm-cli's routes [11217]). No person's token stays on a machine: the node's own token
may only ask, and call inside an approval it asked for.

- **Asking:** the node sends the command as typed, a one-line summary, the routes it will call (method and path, `*`
  for one segment) and how many calls at most. Core keeps it as a card for the person (an owner of the machine's
  workspace; the machine's owner when the node doesn't say), on each of their devices, for 10 minutes.
- **Never new trust:** a card can't carry a route that makes a device, a pairing or a token, nor the node's, auth's,
  admin's or approvals' own routes, so a hurried Approve never hands an agent a lasting way to act as its person.
- **Approving:** one of the person's devices that's in signs `{op: "approval", id, request_sha256, ws, machine, ts,
  nonce}`, where request_sha256 is the card's hash (`card_sha256`). Then for 2 minutes, or until the node says it's
  done, the node's calls on the card's routes run as the person, up to the card's limit, each one kept on the card.
- **Running a call:** core calls its own /v1 in process with a token of the person's it makes on approval and keeps
  in memory only; it's deleted when the approval ends (and any left by a restart, when the next one ends). That
  memory is this process's: core runs one, and should it ever run more, an approval whose token another process
  holds reads as done here (`current`), so a call is refused rather than run as anyone else.
- **Setup cards** (kind `setup`; AP4, MB-402, thread 7431 [13370]): core asks, for a spawn from an agent profile
  whose dependencies aren't in place (spawning.py). The card carries `setup` (the profile, the agent, the machine,
  each need, the profile's rules and capabilities) and its planned calls (`plan`: the catalogue adds, installs and
  grants, each with its body), which its hash covers too; their exact routes are the card's. Approved, core runs them itself, as the
  person, through the same counted calls (v1/approvals.py); denied or expired, the spawn ends. A card waits a
  day for an owner, not 10 minutes: nothing on a machine is waiting on it.
- **Upgrade cards** (kind `upgrade`; AP6, MB-404, thread 7431 [13456]): core asks each owner, for an agent profile's
  release that asks for more than the version the workspace approved (upgrades.py). The card carries `upgrade`
  ({profile, from, to, added, persona_diff?}) and its `plan` (adds and installs of its new dependencies, then the
  version's approval), both in its hash, made and run as a setup card's; denied, the version is refused.
- **Read cards** (kind `read`; MB-549, thread 2800 [17095]): a node asks for one while `pm`'s view is open, to read
  the person's Needs you and DMs. Its routes are GET only and it has no limit; approved, it lasts `lasts` seconds
  (12 h at most), which its hash covers, or until the node says it's done. A call on it writes nothing: no entry in
  `calls`, no audit row. Its token of the person's is kind `read`, which core refuses for anything but a GET
  (v1/common.caller), and which stamps nobody seen.
"""

from __future__ import annotations

import hashlib
import json
import logging
import re
import secrets
import time

from . import admin, board, db, names

log = logging.getLogger(__name__)

ASK_SECONDS = 600          # to be decided
SETUP_SECONDS = 86400      # a setup card, to be decided
LIVE_SECONDS = 120         # to be used, once approved
READ_SECONDS = 43200       # a read card's `lasts` at most (12 h), and when the node leaves it out
MIN_READ_SECONDS = 60
MAX_ROUTES, MAX_LIMIT = 16, 100
MAX_COMMAND, MAX_SUMMARY = 1000, 200
METHODS = ("GET", "POST", "PUT", "PATCH", "DELETE")
SEGMENT = re.compile(r"^[A-Za-z0-9._~@:+-]+$")      # never `%`: a decoded `%74okens` is `tokens` (irohnix, [11247])
VERB = re.compile(r"^[a-z][A-Za-z]*$")             # a typed call's custom verb (`:run`, `:revoke`)
STATES = ("pending", "approved", "denied", "expired", "done")
KINDS = ("command", "setup", "upgrade", "read")     # a node's command acting as a person; core's setup card for a
                                                    # spawn, and its upgrade card for a profile's release that asks
                                                    # for more; a node's read-only card for `pm`'s view
NODE_KINDS = ("command", "read")            # what a node may ask for
READ = "read"                               # a read card's kind, and its token's
CORE_KINDS = ("setup", "upgrade")           # core's own cards: what they show (`setup`, `upgrade`) and their plans
# what a card may never carry: routes that make a device, a pairing or a token (irohnix, [11225]), and the node's,
# auth's, admin's, the stream's and approvals' own
NEVER = [p.split("/")[1:] for p in (
    "/v1/node", "/v1/auth", "/v1/admin", "/v1/stream", "/v1/me/pairings", "/v1/me/devices", "/v1/me/tokens",
    "/v1/me/nodes", "/v1/me/machines", "/v1/workspaces/*/tokens", "/v1/workspaces/*/approvals")]
TOKEN_PREFIX = "approval:"

# each approved approval's token of its person's, in memory only: {approval id: token}
_live: dict[int, str] = {}


class Refused(Exception):
    def __init__(self, message: str, code: str = "invalid_request", status: int = 400):
        super().__init__(message)
        self.message, self.code, self.status = message, code, status


# ---------------------------------------------------------------- routes on a card


def _segment(x: str) -> str:
    """A pattern's segment: `{name}` is `*`, any one segment; a typed call's `{name}:verb` is `*:verb`, any value
    then `:verb` (`spawn:run`, pm-cli, 20439 [20457])."""
    name, colon, verb = x.partition("}:")
    if colon and name.startswith("{") and len(name) > 1 and VERB.match(verb):
        return f"*:{verb}"
    return "*" if x.startswith("{") and x.endswith("}") and len(x) > 2 else x


def _segments(path: str) -> list[str]:
    """A path's or a pattern's segments, without its query."""
    return [_segment(x) for x in path.split("?", 1)[0].split("/")[1:]]


def _fits(want: str, x: str) -> bool:
    """A pattern's segment matches one of a path's."""
    if want == "*":
        return x != ""
    if want.startswith("*:"):
        return len(x) > len(want) - 1 and x.endswith(want[1:])
    return want == x


def _overlaps(pattern: list[str], never: list[str]) -> bool:
    """A path the pattern matches could start with `never`: a wildcard could be anything, and a verb on a segment
    (`pairings:redeem`) is that segment's (`pairings`)."""
    return len(pattern) >= len(never) and all(
        a.startswith("*") or b == "*" or a == b or a.partition(":")[0] == b for a, b in zip(pattern, never))


def never(pattern: str) -> bool:
    """A route a card may never carry (NEVER), for a path or a pattern (`/v1/me/devices/{device}`): so no command
    that calls one runs under a card either (typed/slash.py), and the slash table marks it the apps' (commands.py)."""
    return any(_overlaps(_segments(pattern), n) for n in NEVER)


def check_routes(routes) -> list[dict]:
    if not isinstance(routes, list) or not 1 <= len(routes) <= MAX_ROUTES:
        raise Refused(f"routes: 1 to {MAX_ROUTES} of them, each {{method, path}}")
    out = []
    for r in routes:
        if not isinstance(r, dict) or set(r) - {"method", "path"}:
            raise Refused("routes: each is {method, path}")
        method, path = str(r.get("method") or "").upper(), r.get("path")
        if method not in METHODS:
            raise Refused(f"routes: method one of {', '.join(METHODS)}")
        if not isinstance(path, str) or len(path) > 300 or not path.startswith("/v1/"):
            raise Refused("routes: path a /v1/ route (`*` or `{name}` for one segment, `{name}:verb` for a call's)")
        parts = _segments(path)
        if len(parts) < 3 or parts[1] not in ("workspaces", "me") or \
                not all(x == "*" or x.startswith("*:") or SEGMENT.match(x) for x in parts) or \
                any(x.startswith("*") for x in parts[:2]):
            raise Refused(f"routes: {path} isn't a route of a workspace's or yours (`/v1/workspaces/ws_1/…`, "
                          "`/v1/me/…`)")
        if any(_overlaps(parts, n) for n in NEVER):
            raise Refused(f"routes: {method} {path} could make a device, a pairing or a token, or is the node's or "
                          "an approval's own: only the apps or the server do that")
        out.append({"method": method, "path": path})
    return list({(r["method"], r["path"]): r for r in out}.values())


def on_card(routes: list[dict], method: str, path: str) -> bool:
    bare = path.split("?", 1)[0]
    if "\\" in bare or "%" in bare.replace("%20", ""):
        return False                # nothing the router would decode into another route (`%74okens`, `%2e%2e`)
    # `%20` alone, a space inside a name (`claude.ai%20Gmail`: pm-cli and irohnix, [11307], [11308]): never a
    # segment that's only spaces, or starts or ends with one (`%2074okens`, `%20tokens`)
    parts = [x.replace("%20", " ") for x in bare.split("/")[1:]]
    if any(x in ("", ".", "..") or x.startswith("{") or x != x.strip() for x in parts) or \
            any(_overlaps(parts, n) for n in NEVER):
        return False
    for r in routes:
        want = _segments(r["path"])
        if r["method"] == method and len(want) == len(parts) and all(_fits(w, x) for w, x in zip(want, parts)):
            return True
    return False


# ---------------------------------------------------------------- the card


def card_sha256(row: dict) -> str:
    """The card's hash, which the device signs: canonical JSON (sorted keys, `,` and `:`, UTF-8 as it is, never
    `\\u` escapes, as Swift writes it: approveapps, [11232]) of its command, routes, limit, machine and expiry, each
    as ApprovalOut serves it; a setup card's `setup` too (apapps, thread 7431 [13387]), and its `plan`, each call
    Allow runs with its body, in order, so what's signed is exactly what core runs (shipwright's review, patchbay
    [13452])."""
    from .v1.common import iso

    card = {"command": row["command"], "routes": row["routes"], "limit": row["lim"], "machine": row["machine"],
            "expires_at": iso(row["expires_at"])}
    if row.get("kind") == READ:
        card["kind"], card["lasts"] = READ, row["lasts"]     # so the device signs how long it reads; an app that
                                                            # doesn't know read cards signs a hash core refuses
        if row.get("asker"):
            card["asker"] = row["asker"]        # and what asked (PT-10), as the card shows it
    if row.get("kind") in CORE_KINDS:
        card[row["kind"]] = row[row["kind"]]    # what the card shows: a setup's needs, rules and capabilities; an
        card["plan"] = plan_out(row["plan"])    # upgrade's versions and what it adds; and what Allow runs
    return canonical_sha256(card)


def plan_out(plan: list[dict]) -> list[dict]:
    """A setup or upgrade card's calls as ApprovalOut serves them and its hash covers them: `{method, path, body}`,
    with no `body` key for a call that sends none (never null)."""
    return [{"method": c["method"], "path": c["path"], **({"body": c["body"]} if c.get("body") is not None else {})}
            for c in plan]


def canonical_sha256(card: dict) -> str:
    return hashlib.sha256(json.dumps(card, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
                          .encode("utf-8")).hexdigest()


def _row(r) -> dict:
    d = dict(r)
    d["routes"] = db.loads(d["routes"], []) or []
    d["calls"] = db.loads(d["calls"], []) or []
    d["setup"] = db.loads(d.get("setup"), None)
    d["upgrade"] = db.loads(d.get("upgrade"), None)
    d["plan"] = db.loads(d.get("plan"), []) or []
    d["asker"] = db.loads(d.get("asker"), None)
    return d


# its machine's name; an upgrade card's is its label, the machines that have the profile (upgrades.ask), as signed
ROW = """SELECT a.*, COALESCE(mc.name, a.machines) AS machine FROM approvals a
         LEFT JOIN machines mc ON mc.id = a.machine_id"""


def get(conn, approval_id: int, *, lock: bool = False) -> dict | None:
    r = conn.execute(f"{ROW} WHERE a.id = ?{' FOR UPDATE OF a' if lock else ''}", (approval_id,)).fetchone()
    return _row(r) if r is not None else None


def ask(conn, *, workspace_id: int, person_id: int, machine: str, asked_by: str, command: str, summary: str,
        routes, limit, kind: str = "command", lasts: int | None = None, asker: dict | None = None) -> dict:
    """A new card (inside the caller's transaction): a command's, or a read card (`kind` read: GET routes, no limit,
    `lasts` seconds once approved, what asked in `asker`, and one live per machine: PT-10)."""
    command, summary = str(command or "").strip(), " ".join(str(summary or "").split())
    if kind not in NODE_KINDS:
        raise Refused(f"kind: one of {', '.join(NODE_KINDS)}")
    if not command or len(command) > MAX_COMMAND:
        raise Refused(f"command: the command as typed, at most {MAX_COMMAND} characters")
    if not summary or len(summary) > MAX_SUMMARY:
        raise Refused(f"summary: one line, at most {MAX_SUMMARY} characters")
    routes = check_routes(routes)
    if kind == READ:
        if limit is not None:
            raise Refused("limit: a read card's calls aren't counted, so it has none: leave it out")
        lasts = READ_SECONDS if lasts is None else lasts
        if type(lasts) is not int or not MIN_READ_SECONDS <= lasts <= READ_SECONDS:
            raise Refused(f"lasts: seconds it reads for once approved, {MIN_READ_SECONDS} to {READ_SECONDS} (12 h)")
        if writes := [f"{r['method']} {r['path']}" for r in routes if r["method"] != "GET"]:
            raise Refused(f"routes: a read card's are GET only, not {', '.join(writes)}")
        limit = 0
        asker = check_asker(asker) if asker is not None else None
        for r in conn.execute(f"""{ROW} WHERE a.workspace_id = ? AND a.machine_id = ? AND a.kind = 'read'
                                  AND a.state IN ('pending', 'approved') FOR UPDATE OF a""",
                              (workspace_id, names.machine_number(conn, machine, make=False))):
            if current(conn, _row(r))["state"] in ("pending", "approved"):
                raise Refused(f"a read card for {machine} is live already (apr_{r['id']}): one at a time", "conflict",
                              409)
    else:
        if asker is not None:
            raise Refused("asker: only a read card's (kind read)")
        if lasts is not None:
            raise Refused(f"lasts: only a read card's (kind read); a command's calls run for {LIVE_SECONDS} s")
        if type(limit) is not int or not 1 <= limit <= MAX_LIMIT:
            raise Refused(f"limit: how many calls at most, 1 to {MAX_LIMIT}")
    t = db.now()
    aid = conn.execute("""INSERT INTO approvals (workspace_id, person_id, machine_id, asked_by, command, summary, routes,
                                                 lim, state, created_at, expires_at, kind, lasts, asker)
                          VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?, ?, ?, ?, ?) RETURNING id""",
                       (workspace_id, person_id, names.machine_number(conn, machine, make=True), asked_by, command,
                        summary, db.dumps(routes), limit, t, t + ASK_SECONDS, kind, lasts,
                        db.dumps(asker) if asker else None)).fetchone()[0]
    return get(conn, aid)


ASKER_TTY = re.compile(r"^[A-Za-z0-9/._-]{1,32}$")


def check_asker(asker) -> dict:
    """A read card's asker as its node reports it (PT-5): `{command, tty, pid, at}`, at most 120 characters of
    command line, a controlling terminal, its pid and when it asked (ISO-8601 UTC). Shown on the card and signed."""
    from datetime import datetime

    if not isinstance(asker, dict) or set(asker) != {"command", "tty", "pid", "at"}:
        raise Refused("asker: {command, tty, pid, at}, as the node saw the process that asked")
    command, tty, pid, at = asker["command"], asker["tty"], asker["pid"], asker["at"]
    if not isinstance(command, str) or not command.strip() or len(command) > 120 or not command.isprintable():
        raise Refused("asker.command: its command line, one line of at most 120 characters")
    if not isinstance(tty, str) or not ASKER_TTY.fullmatch(tty):
        raise Refused("asker.tty: its controlling terminal (ttys004, pts/3)")
    if type(pid) is not int or not 1 <= pid < 2 ** 31:
        raise Refused("asker.pid: its process id")
    try:
        when = datetime.fromisoformat(str(at).replace("Z", "+00:00"))
    except ValueError:
        raise Refused("asker.at: when it asked, ISO-8601 UTC (2026-10-21T10:02:11Z)") from None
    if when.tzinfo is None or when.utcoffset().total_seconds() != 0:
        raise Refused("asker.at: when it asked, in UTC (…Z)")
    return {"command": command, "tty": tty, "pid": pid, "at": str(at)}


READ_RECORDS = "core/read-cards"         # each machine's read card on its person's Needs you (PT-10)


def _read_activity(conn, a: dict, state: str) -> None:
    """A read card approved, or over (done, out of time, or denied), on its person's Needs you (PT-10; shipwright,
    thread 2800 [17302]): one record per machine, rewritten at each step, `done`, so it shows until they've seen it
    without a banner (alerts.py), saying what asked, when, and until when. So a card they didn't mean to approve
    stands out. Nothing for one nobody decided."""
    from . import decisions, needs

    if a.get("kind") != READ or (state == "expired" and a["state"] == "pending"):
        return
    person = conn.execute("SELECT handle FROM members WHERE id = ?", (a["person_id"],)).fetchone()
    if person is None:
        return
    hhmm = lambda t: time.strftime("%H:%M UTC", time.gmtime(t)) if t else "?"  # noqa: E731
    asker = a.get("asker")
    who = (f"{asker['command']} on {asker['tty']} (pid {asker['pid']})" if asker else "a node") + f" on {a['machine']}"
    if state == "approved":
        title = f"{who} reads your Needs you and DMs"
        msg = f"You approved it at {hhmm(a['approved_at'])}, read-only until {hhmm(a['ends_at'])}."
    elif state == "denied":
        title = f"You denied {who} reading your Needs you and DMs"
        msg = f"It asked at {hhmm(a['created_at'])}."
    else:
        title = f"{who} stopped reading your Needs you and DMs"
        msg = f"Approved at {hhmm(a['approved_at'])}, over at {hhmm(db.now())}."
    rid = f"{READ_RECORDS}/{re.sub(r'[^A-Za-z0-9_.+-]', '-', a['machine'])[:60] or 'machine'}"
    raw = {"id": rid, "state": "done", "app": "pointman", "title": title[:120], "msg": msg, "for": [person[0]]}
    try:
        decisions.refresh(conn, sorted(needs.put_one(conn, a["workspace_id"], "core", raw, "core")))
    except needs.Refused as e:          # the card goes on as decided: only its line on Needs you is missing
        log.warning("approvals: %s's read card isn't on Needs you: %s", a["machine"], e.message)


def ask_setup(conn, *, workspace_id: int, person_id: int, machine: str, asked_by: str, command: str, summary: str,
              plan: list[dict], setup: dict) -> dict:
    """A setup card core asks for (inside the caller's transaction): `plan` the calls Allow runs, each {method,
    path, body} with an exact path, which are its routes and its limit; `setup` what it shows."""
    return ask_core(conn, kind="setup", workspace_id=workspace_id, person_id=person_id, machine=machine,
                    asked_by=asked_by, command=command, summary=summary, plan=plan, payload=setup)


def ask_core(conn, *, kind: str, workspace_id: int, person_id: int, machine: str, asked_by: str, command: str,
             summary: str, plan: list[dict], payload: dict) -> dict:
    """One of core's own cards (CORE_KINDS; inside the caller's transaction): `plan` the calls Allow runs, each
    {method, path, body} with an exact path, which are its routes and its limit; `payload` what it shows, kept as its
    kind (`setup`, `upgrade`). It waits a day."""
    if kind not in CORE_KINDS:
        raise Refused(f"kind: one of {', '.join(CORE_KINDS)}")
    command, summary = str(command or "").strip()[:MAX_COMMAND], " ".join(str(summary or "").split())
    if len(summary) > MAX_SUMMARY:
        summary = summary[:MAX_SUMMARY - 1] + "…"
    if not command or not summary or not 1 <= len(plan) <= MAX_ROUTES:
        raise Refused(f"a {kind} card has a command, a summary and 1 to {MAX_ROUTES} calls")
    routes = check_routes([{"method": c["method"], "path": c["path"]} for c in plan])
    t = db.now()
    one = kind != "upgrade"            # (an upgrade card's machine is a label: "mac-m4, nixos", or "" for none)
    aid = conn.execute(f"""INSERT INTO approvals (workspace_id, person_id, machine_id, machines, asked_by, command,
                                                  summary, routes, lim, state, created_at, expires_at, kind, {kind}, plan)
                           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?, ?, ?, ?, ?) RETURNING id""",
                       (workspace_id, person_id, names.known_machine(conn, machine) if one else None,
                        None if one else machine, asked_by, command, summary,
                        db.dumps(routes), len(plan), t, t + SETUP_SECONDS, kind, db.dumps(payload),
                        db.dumps(plan))).fetchone()[0]
    return get(conn, aid)


def _end(conn, a: dict, state: str) -> dict:
    """Over: its token gone, and its state set (approval.updated). A setup card denied or expired ends its spawn; an
    upgrade card denied refuses its version."""
    _live.pop(a["id"], None)
    conn.execute("DELETE FROM tokens WHERE name = ?", (f"{TOKEN_PREFIX}{a['id']}",))
    conn.execute("UPDATE approvals SET state = ? WHERE id = ?", (state, a["id"]))
    _read_activity(conn, a, state)
    if a.get("kind") == "setup" and state in ("denied", "expired") and a["state"] == "pending":
        from . import spawning

        spawning.setup_ended(conn, a, state)
    if a.get("kind") == "upgrade" and state in ("denied", "expired") and a["state"] == "pending":
        from . import upgrades

        upgrades.ended(conn, a, state)
    return get(conn, a["id"])


def close(conn, a: dict) -> dict:
    """A setup or upgrade card nobody needs to decide any more (another owner did): done, with nothing run."""
    return _end(conn, a, "done") if a["state"] in ("pending", "approved") else a


def current(conn, a: dict) -> dict:
    """As it is now: a card nobody decided in time has expired, and an approval past its two minutes is done
    (inside the caller's transaction)."""
    t = db.now()
    if a["state"] == "pending" and t > a["expires_at"]:
        return _end(conn, a, "expired")
    if a["state"] == "approved" and (t > a["ends_at"] or a["id"] not in _live):
        return _end(conn, a, "done")       # (core restarted since: its token went with it)
    return a


def approve(conn, a: dict, member_id: int, signed, ws: str) -> dict:
    """Approved, signed by one of the person's devices that's in (inside the caller's transaction)."""
    from . import devices

    a = current(conn, a)
    if a["state"] != "pending":
        raise Refused(f"it's {a['state']}: nothing to approve", "conflict", 409)
    expected = {"op": "approval", "id": f"apr_{a['id']}", "request_sha256": card_sha256(a), "machine": a["machine"]}
    try:
        signer, payload = devices.signed_in(conn, member_id, signed, expected, devices.roots_of(conn, member_id), ws)
        devices.once(conn, payload["nonce"])
    except devices.Refused as e:
        raise Refused(e.message, "forbidden" if e.status == 403 else "invalid_request", e.status) from None
    # a token of the person's, for its calls, in memory only (gone when it ends; any a restart left, at the next end).
    # A read card's is kind read: GET only, wherever it's sent. Any other's kind is its holder's (pg.SCHEMA tokens_kind)
    conn.execute(f"DELETE FROM tokens WHERE name LIKE '{TOKEN_PREFIX}%' AND name <> ? AND NOT EXISTS "
                 f"(SELECT 1 FROM approvals x WHERE x.state = 'approved' AND '{TOKEN_PREFIX}' || x.id = tokens.name)",
                 (f"{TOKEN_PREFIX}{a['id']}",))
    token = f"mb_{secrets.token_urlsafe(24)}"
    reads = a["kind"] == READ
    conn.execute("""INSERT INTO tokens (name, role, token_hash, member_id, created_at, kind)
                    VALUES (?, 'member', ?, ?, ?, ?)""",
                 (f"{TOKEN_PREFIX}{a['id']}", admin.hash_token(token), a["person_id"], db.now(),
                  READ if reads else None))
    _live[a["id"]] = token
    t = db.now()
    conn.execute("""UPDATE approvals SET state = 'approved', approved_at = ?, ends_at = ?, decided_by_device = ?
                    WHERE id = ?""", (t, t + (a["lasts"] if reads else LIVE_SECONDS), signer, a["id"]))
    a = get(conn, a["id"])
    _read_activity(conn, a, "approved")
    return a


def deny(conn, a: dict, device: str | None = None) -> dict:
    a = current(conn, a)
    if a["state"] != "pending":
        raise Refused(f"it's {a['state']}: nothing to deny", "conflict", 409)
    conn.execute("UPDATE approvals SET decided_by_device = ? WHERE id = ?", (device, a["id"]))
    return _end(conn, a, "denied")


def done(conn, a: dict) -> dict:
    a = current(conn, a)
    return _end(conn, a, "done") if a["state"] == "approved" else a


def start_call(conn, a: dict, method: str, path: str) -> tuple[str, int]:
    """A call the node may make now, counted on the card before it runs (inside the caller's transaction, the row
    locked): the person's token for it, and the call's place in `calls`. Refused with why otherwise. A read card's
    call, a GET, isn't counted or kept: its place is -1, and nothing is written."""
    a = current(conn, a)
    if a["state"] in ("expired", "done", "denied"):
        raise Refused(f"it's {a['state']}", "expired" if a["state"] != "denied" else "not_approved", 403)
    if a["state"] != "approved":
        raise Refused("it isn't approved yet", "not_approved", 403)
    method = method.upper()
    if a["kind"] == READ and method != "GET":
        raise Refused(f"{method} {path}: a read card only reads (GET)", "not_on_card", 403)
    if not isinstance(path, str) or not path.startswith("/v1/") or not on_card(a["routes"], method, path):
        raise Refused(f"{method} {path} isn't on the card", "not_on_card", 403)
    if a["kind"] == READ:
        return _live[a["id"]], -1
    if len(a["calls"]) >= a["lim"]:
        raise Refused(f"the card's limit, {a['lim']} calls, is reached", "limit_reached", 403)
    calls = [*a["calls"], {"method": method, "path": path, "status": None, "at": db.now()}]
    conn.execute("UPDATE approvals SET calls = ? WHERE id = ?", (db.dumps(calls), a["id"]))
    return _live[a["id"]], len(calls) - 1


def end_call(conn, approval_id: int, index: int, status: int) -> None:
    if index < 0:
        return                      # a read card's: not kept
    a = get(conn, approval_id)
    if a is None or index >= len(a["calls"]):
        return
    a["calls"][index]["status"] = status
    conn.execute("UPDATE approvals SET calls = ? WHERE id = ?", (db.dumps(a["calls"]), approval_id))


def owners(conn, workspace_id: int) -> list[int]:
    return [r[0] for r in conn.execute("SELECT member_id FROM workspace_members WHERE workspace_id = ? AND role = 'owner'",
                                       (workspace_id,))]


def person_for(conn, workspace_id: int, machine: str, handle: str | None) -> int:
    """Whose card it is: the handle named, an owner of the workspace; else the machine's owner."""
    from . import person_config

    if handle:
        m = board.member_by_handle(conn, handle.strip().lstrip("@").lower())
        if m is None or m["id"] not in owners(conn, workspace_id):
            raise Refused(f"person: @{handle.lstrip('@')} isn't an owner of this machine's workspace")
        return m["id"]
    member = person_config.owner_of(conn, machine)
    if member is None or member not in owners(conn, workspace_id):
        raise Refused("person: name the owner whose device approves it (this machine has no owner core knows)")
    return member
