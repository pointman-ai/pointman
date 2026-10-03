"""What every /v1 route shares (docs/dev/api-v1.md): ids, errors, times, the caller, the workspace.

- **Ids** are opaque strings with a prefix for what they name (`thr_868`, `post_1803`), so clients
  never do arithmetic on them and a post id can't be passed where a thread's is meant.
- **Errors** are always `{"error": {"code", "message"}}`, with stable codes.
- **Times** are RFC 3339, in UTC.
- **The caller** is a bearer token: an app (signed in as a person), a node, or an agent's own.
- **A workspace** in the path must be one the caller belongs to. Any other answers `not_found`,
  the same as one that doesn't exist, so ids can't be probed.
"""

from __future__ import annotations

import sqlite3
from collections.abc import Iterator
from dataclasses import dataclass
from datetime import datetime, timezone

from fastapi import Depends, FastAPI, Request
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer
from fastapi.exceptions import RequestValidationError
from fastapi.responses import JSONResponse
from starlette.exceptions import HTTPException as StarletteHTTPException

from .. import board, db as core_db

PREFIXES = {"workspace": "ws", "member": "mem", "channel": "ch", "thread": "thr", "post": "post",
            "file": "file", "app": "app", "node": "node"}
CODES = {400: "invalid_request", 401: "unauthenticated", 403: "forbidden", 404: "not_found",
         405: "method_not_allowed", 409: "conflict", 422: "invalid_request", 429: "rate_limited"}


class ApiError(Exception):
    def __init__(self, status: int, code: str, message: str):
        super().__init__(message)
        self.status, self.code, self.message = status, code, message


def not_found(what: str) -> ApiError:
    return ApiError(404, "not_found", f"no such {what}")


def encode(kind: str, n: int | None) -> str | None:
    return None if n is None else f"{PREFIXES[kind]}_{n}"


def decode(kind: str, value: str) -> int:
    prefix, _, number = (value or "").partition("_")
    if prefix != PREFIXES[kind] or not number.isdigit():
        raise not_found(kind)
    return int(number)


def iso(t: float | None) -> str | None:
    return None if t is None else datetime.fromtimestamp(t, timezone.utc).isoformat(timespec="milliseconds") \
        .replace("+00:00", "Z")


def install_errors(app: FastAPI) -> None:
    def body(status: int, code: str, message: str) -> JSONResponse:
        return JSONResponse({"error": {"code": code, "message": message}}, status_code=status)

    @app.exception_handler(ApiError)
    async def api_error(_, e: ApiError):
        return body(e.status, e.code, e.message)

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


def conn(request: Request) -> Iterator[sqlite3.Connection]:
    c = core_db.connect(request.app.state.ctx.db_path)
    try:
        yield c
    finally:
        c.close()


bearer = HTTPBearer(auto_error=False, description="An app's, a node's or an agent's token")


def caller(request: Request, credentials: HTTPAuthorizationCredentials | None = Depends(bearer),
           c: sqlite3.Connection = Depends(conn)):
    """Whoever's token it is: an app, a node or an agent (Principal, with token_id and token_kind)."""
    if credentials is None:
        raise ApiError(401, "unauthenticated", "send Authorization: Bearer <token>")
    p = request.app.state.ctx.principal_for_token(c, credentials.credentials.strip())
    if p is None:
        raise ApiError(401, "unauthenticated", "that token isn't recognised (revoked?)")
    return p


def person(p=Depends(caller)):
    """Routes for a person, through an app they're signed in on."""
    if p.token_kind != "app":
        raise ApiError(403, "forbidden", "this needs an app signed in as a person")
    return p


@dataclass
class Workspace:
    id: int
    slug: str
    name: str
    role: str          # the caller's role in it


def workspace(ws: str, p=Depends(caller), c: sqlite3.Connection = Depends(conn)) -> Workspace:
    row = c.execute("""SELECT w.id, w.slug, w.name, m.role FROM workspaces w
                       JOIN workspace_members m ON m.workspace_id = w.id AND m.member_id = ?
                       WHERE w.id = ?""", (p.member_id, decode("workspace", ws))).fetchone()
    if row is None:
        raise not_found("workspace")
    return Workspace(row["id"], row["slug"], row["name"], row["role"])
