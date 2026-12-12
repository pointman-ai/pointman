"""What every /v1 route shares (docs/dev/api-v1.md): ids, errors, times, the caller, the workspace.

- **Ids** are opaque strings with a prefix for what they name (`ch_868`, `post_1803`), so clients
  never do arithmetic on them and a post id can't be passed where a channel's is meant.
- **Errors** are always `{"error": {"code", "message"}}`, with stable codes.
- **Times** are RFC 3339, in UTC.
- **The caller** is a bearer token: an app (signed in as a person), a node, or an agent's own.
- **A workspace** in the path must be one the caller belongs to. Any other answers `not_found`,
  the same as one that doesn't exist, so ids can't be probed.
"""

from __future__ import annotations

import ipaddress
import sqlite3
import time
from collections.abc import Iterator
from dataclasses import dataclass, replace
from datetime import datetime, timezone

from fastapi import Depends, FastAPI, Request, Response
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer
from fastapi.exceptions import RequestValidationError
from fastapi.responses import JSONResponse
from starlette.exceptions import HTTPException as StarletteHTTPException

from .. import answer, board, db as core_db, names, numbers, timings

PREFIXES = {"workspace": "ws", "member": "mem", "channel": "ch", "group": "grp", "post": "post",
            "file": "file", "version": "ver", "app": "app", "node": "node", "event": "evt", "run": "run", "note": "note", "job": "job", "sync": "sync", "memory": "memo", "item": "item", "move": "move", "sprint": "sprint",
            "milestone": "milestone", "secret": "sec", "sign_in": "sgn", "timing": "tim",
            "question": "q", "terminal": "term", "device": "dev",
            "permission": "perm", "pane": "pane",
            "todo": "todo", "engagement": "eng", "approval": "apr", "pin": "pin", "pairing": "pair"}
CODES = {400: "invalid_request", 401: "unauthenticated", 403: "forbidden", 404: "not_found",
         405: "method_not_allowed", 409: "conflict", 422: "invalid_request", 429: "rate_limited"}


class ApiError(Exception):
    """`more`: what else the error says, beside its code and message (a file's problems, a conflict's
    fields), in the same {"error": {...}} object."""

    def __init__(self, status: int, code: str, message: str, headers: dict[str, str] | None = None,
                 more: dict | None = None):
        super().__init__(message)
        self.status, self.code, self.message, self.headers, self.more = status, code, message, headers, more


# ---------------------------------------------------------------- rate limits

# requests a second, and the burst a token may spend at once, by what the token is
# apps: 20 bursting to 300 until the apps' fixes for over-asking (MB-220) are on every device; James's
# app hit 10/60 with core 90% idle (patchbay, thread 1018 [3082]). Back to 10/60 after MB-220
LIMITS = {"app": (20.0, 300.0), "agent": (10.0, 60.0), "node": (50.0, 200.0)}
FAILED_AUTH = (0.5, 20.0)        # per client address: a token can't be guessed by trying many
_buckets: dict[tuple, list[float]] = {}


def take(key: tuple, rate: float, burst: float) -> float:
    """Spend one from key's bucket (refilled at `rate` a second, up to `burst`): 0 if allowed, else
    the seconds until one is free. In memory, so per core process (enough while core runs one)."""
    now = time.monotonic()
    tokens, at = _buckets.get(key, [burst, now])
    tokens = min(burst, tokens + (now - at) * rate)
    if tokens < 1:
        _buckets[key] = [tokens, now]
        return (1 - tokens) / rate
    _buckets[key] = [tokens - 1, now]
    if len(_buckets) > 50_000:            # forget idle keys rather than grow without end
        for k in [k for k, (_, t) in _buckets.items() if now - t > 600][:25_000]:
            _buckets.pop(k, None)
    return 0.0


def left(key: tuple) -> int:
    """Requests key may still make at once (what its bucket holds now)."""
    return int(_buckets.get(key, [0.0, 0.0])[0])


def reset_limits() -> None:
    _buckets.clear()


def limited(key: tuple, rate: float, burst: float, what: str) -> None:
    wait = take(key, rate, burst)
    if wait:
        raise ApiError(429, "rate_limited", f"too many {what}: try again in {max(wait, 0.1):.1f} s",
                       {"Retry-After": str(max(1, round(wait)))})


def not_found(what: str) -> ApiError:
    return ApiError(404, "not_found", f"no such {what}")


def moment(name: str, value: str | None) -> float | None:
    """A query's time (ISO 8601, with its zone) in seconds since the epoch; None when it isn't given."""
    if value is None:
        return None
    if (t := timings.when(value)) is None:
        raise ApiError(400, "invalid_request", f"{name}: a time in ISO 8601, like 2026-10-06T14:00:00Z")
    return t


def on_this_machine(request: Request) -> bool:
    """The request came from core's own machine (loopback), as its client address says: a local board's door to the
    Wi-Fi (MB-1012) gives the real one, whatever a client sends."""
    try:
        return ipaddress.ip_address(request.client.host).is_loopback if request.client else False
    except ValueError:
        return False


def encode(kind: str, n: int | None) -> str | None:
    return None if n is None else f"{PREFIXES[kind]}_{n}"


def decode(kind: str, value: str) -> int:
    prefix, _, number = (value or "").partition("_")
    if prefix != PREFIXES[kind] or not (number.isascii() and number.isdigit()) or len(number) > 18:
        raise not_found(kind)
    return int(number)


def iso(t: float | None) -> str | None:
    return None if t is None else datetime.fromtimestamp(t, timezone.utc).isoformat(timespec="milliseconds") \
        .replace("+00:00", "Z")


def install_errors(app: FastAPI) -> None:
    def body(status: int, code: str, message: str, more: dict | None = None) -> JSONResponse:
        return JSONResponse({"error": {**(more or {}), "code": code, "message": message}}, status_code=status)

    @app.exception_handler(ApiError)
    async def api_error(_, e: ApiError):
        r = body(e.status, e.code, e.message, e.more)
        r.headers.update(e.headers or {})
        return r

    @app.exception_handler(StarletteHTTPException)
    async def http_error(_, e: StarletteHTTPException):
        return body(e.status_code, CODES.get(e.status_code, "error"), str(e.detail))

    @app.exception_handler(RequestValidationError)
    async def invalid(_, e: RequestValidationError):
        first = e.errors()[0] if e.errors() else {}
        where = ".".join(str(x) for x in first.get("loc", ()) if x not in ("body", "query", "path"))
        return body(422, "invalid_request", f"{where}: {first.get('msg', 'invalid')}" if where else "invalid request")

    @app.exception_handler(board.BoardError)
    async def board_error(_, e: board.BoardError):
        return body(400, "invalid_request", str(e))

    @app.exception_handler(names.NotFound)
    async def no_such(_, e: names.NotFound):
        # a name a store was given that nothing has ("no machine called X", names.known_machine)
        return body(404, "not_found", str(e))


async def bounded(request: Request) -> None:
    """Every number in a JSON body is finite and within ±2^53 (numbers.py), wherever it is: a layout's
    windows, a post's blocks, a node's report, a typed field. One check for all of /v1, before the route's
    own, so a NaN can't be kept and then fail every answer that holds it. The body is read again, by
    numbers.loads: json in C, each number checked as it's read (faster than walking what FastAPI read)."""
    kind = (request.headers.get("content-type") or "").split(";", 1)[0].strip().lower()
    if not (kind == "application/json" or kind.startswith("application/") and kind.endswith("+json")):
        return
    body = await request.body()
    try:
        if body:
            numbers.loads(body)
    except numbers.Unbounded as e:
        raise ApiError(400, "invalid_request", e.why) from None
    except (ValueError, RecursionError):
        pass                         # not JSON: the route says so, as it would without this


def conn(request: Request) -> Iterator[sqlite3.Connection]:
    c = core_db.connect(request.app.state.ctx.db_path)
    try:
        yield c
    finally:
        c.close()


bearer = HTTPBearer(auto_error=False, description="An app's, a node's or an agent's token")


def caller(request: Request, response: Response, credentials: HTTPAuthorizationCredentials | None = Depends(bearer),
           c: sqlite3.Connection = Depends(conn)):
    """Whoever's token it is: an app, a node or an agent (Principal, with token_id and token_kind)."""
    address = request.client.host if request.client else "?"
    if credentials is None:
        limited(("unauthenticated", address), *FAILED_AUTH, "requests without a token")
        raise ApiError(401, "unauthenticated", "send Authorization: Bearer <token>")
    p = request.app.state.ctx.principal_for_token(c, credentials.credentials.strip())
    if p is None:
        limited(("unauthenticated", address), *FAILED_AUTH, "requests with unknown tokens")
        raise ApiError(401, "unauthenticated", "that token isn't recognised (revoked?)")
    if p.token_kind == "read" and request.method != "GET":
        # a read card's token of a person's (approvals.py, MB-549): it reads as them, and nothing else, on any route
        raise ApiError(403, "forbidden", "a read-only approval only reads")
    rate, burst = LIMITS.get(p.token_kind or "app", LIMITS["app"])
    limited(("token", p.token_id), rate, burst, "requests")
    # what's left, so a client can slow down before it's refused (per token: the burst, refilled at the rate)
    response.headers["RateLimit-Limit"] = str(int(burst))
    response.headers["RateLimit-Remaining"] = str(left(("token", p.token_id)))
    if (said := request.headers.get("pointman-reads-as")) is not None:
        p = reads_as_owner(request, c, p, said)
    return p


# what a node reads as its machine's owner (`Pointman-Reads-As: owner`; PT-6, James in thread 4555 [28663]): their
# Needs you, records and events, DMs among them, for `pm`'s view, with no card. By the matched route's name: the typed
# calls', and the plain routes' they answer through
OWNER_READS = frozenset({"list_needs_you", "my_records", "list_events", "NeedsYouService.ListNeedsYou",
                         "NeedsYouService.ListNeedRecords", "EventService.ListEvents"})


def reads_as_owner(request: Request, c: sqlite3.Connection, p, said: str):
    """A node's GET of one of OWNER_READS, as the owner of the machine its token is bound to (approvals.person_for's:
    one of the workspace's owners), in that machine's workspace. Kind `read`, as a read card's token is, so it only
    reads and never reaches MCP; the node's token_id, so the rate limit stays the node's. The owner isn't stamped seen
    (principal_for_token stamped the node); the audit keeps the machine's first read of each kind an hour
    (owner_read_kept).
    Anything else with the header is refused."""
    from .. import approvals, node_binding

    def no(why: str) -> ApiError:
        return ApiError(403, "forbidden", f"Pointman-Reads-As: {why}")

    if said.strip().lower() != "owner":
        raise ApiError(400, "invalid_request", "Pointman-Reads-As: the only one is `owner`")
    if not node_binding.is_node(p):
        raise no("only a node's token reads as its machine's owner")
    if request.method != "GET":
        raise no("reading as the owner only reads (GET)")
    if getattr(request.scope.get("route"), "name", None) not in OWNER_READS:
        raise no("a node reads only its owner's Needs you, records and events")
    if (machine := node_binding.machine_of(c, p.token_id)) is None:
        raise no("this node's token speaks for no machine yet")
    ws = node_binding.workspace_of_machine(c, machine)
    if route_workspace(c, request) != ws:
        raise no(f"{machine}'s node reads as its owner in {machine}'s workspace only")
    try:
        owner = approvals.person_for(c, ws, machine, None)
    except approvals.Refused:
        raise no(f"{machine} has no owner core knows") from None
    m = board.member(c, owner)
    owner_read_kept(c, p, ws, machine, m["handle"], request.scope["route"].name)
    return replace(p, name=f"{machine}'s node, reading as its owner", role="member", member_id=owner,
                   handle=m["handle"], kind=m["kind"], member_name=m["name"], token_kind="read", reads_for=machine)


# what each of OWNER_READS reads, in the audit's words
OWNER_READ = {"list_needs_you": "Needs you", "NeedsYouService.ListNeedsYou": "Needs you", "my_records": "records",
              "NeedsYouService.ListNeedRecords": "records", "list_events": "events", "EventService.ListEvents": "events"}


def owner_read_kept(c: sqlite3.Connection, p, ws: int, machine: str, owner: str, route: str) -> None:
    """A node's reads as its owner in the audit (PT-16; shipwright, thread 4555 [28684]): so the owner sees when, and
    from which machine, their Needs you and DMs were read. One row a clock hour for each machine's node and each of
    what it reads (Needs you, records, events: at most 3, so the hour's DMs are never hidden behind its Needs you), at
    its first such read, as `pm` reads every few seconds: by the node, `node.read_as_owner` on the owner, with the
    machine and what it read (its `detail`, the same text each time, so the hour's row is found by it)."""
    from .. import audit

    detail = {"machine": machine, "read": OWNER_READ[route]}
    hour = core_db.now() // 3600 * 3600
    if c.execute("""SELECT 1 FROM audit WHERE target = ? AND action = 'node.read_as_owner' AND token_id = ?
                    AND detail = ? AND at >= ? LIMIT 1""",
                 (f"@{owner}", p.token_id, core_db.dumps(detail), hour)).fetchone() is None:
        audit.by(c, p, "node.read_as_owner", f"@{owner}", detail, workspace_id=ws)


def route_workspace(c: sqlite3.Connection, request: Request) -> int | None:
    """The workspace a route's path names: a plain route's {ws}, a typed one's {workspace.id} (its id, or its slug)."""
    given = str(request.path_params.get("ws") or request.path_params.get("workspace__id") or "")
    prefix, _, number = given.partition("_")
    if prefix == "ws" and number.isascii() and number.isdigit() and len(number) <= 18:
        return int(number)
    row = c.execute("SELECT id FROM workspaces WHERE slug = ?", (given.lower(),)).fetchone()
    return row[0] if row else None


def person(p=Depends(caller)):
    """Routes for a person, through an app they're signed in on (or a node reading as its machine's owner: caller)."""
    if p.token_kind != "app" and not p.reads_for:
        raise ApiError(403, "forbidden", "this needs an app signed in as a person")
    return p


@dataclass
class Workspace:
    id: int
    slug: str
    name: str
    role: str          # the caller's role in it


def workspace(ws: str, p=Depends(caller), c: sqlite3.Connection = Depends(conn)) -> Workspace:
    from .. import agent_registry
    row = c.execute(f"""SELECT w.id, w.slug, w.name, m.role, me.kind, me.handle, me.name AS member_name, me.avatar_sha,
                              {agent_registry.member_harness_columns('me')}
                       FROM workspaces w JOIN workspace_members m ON m.workspace_id = w.id AND m.member_id = ?
                       JOIN members me ON me.id = m.member_id {agent_registry.member_harness_joins('me')}
                       WHERE w.id = ?""", (p.member_id, decode("workspace", ws))).fetchone()
    if row is None:
        raise not_found("workspace")
    # the caller, a member of it: for a typed answer's Linked to take (answer.py)
    answer.members([{"id": p.member_id, "kind": row["kind"], "handle": row["handle"], "name": row["member_name"],
                     "avatar_sha": row["avatar_sha"], "harness": row["harness"]}], row["id"])
    return Workspace(row["id"], row["slug"], row["name"], row["role"])
