"""Agents' tool calls that the Rust core answers (MB-1026; docs/dev/rust-core.md): a tool whose call deploy/caddy/rust-calls
names (MB_RUST_CALLS, the file Caddy routes by) goes to the Rust core (MB_RUST_URL) as the HTTP request an app would
send, so one list moves both. The agent the call was placed on (mcp_tools.py `identify`) rides in X-MB-As, signed
with core's key for this use alone (`derive("x-mb-as/v1")`), over the token's hash, the member, the method, path, body
and time; the Rust core checks it (auth.rs `claimed`). Never logged: it would hold for 30 s.

This core runs the call itself only when the Rust core never got it (a refused connection) or says it did nothing
(409 `to_python`). Anything else (an error, no answer in time, a connection cut mid-answer) is the tool's error,
since a create can't safely be sent twice. A read (GET) writes nothing, so it runs here whenever the Rust core didn't
answer it. A GET's or DELETE's request goes in its query, as an app sends it (`query`), signed with the path; a
DELETE writes, so it's never run here once the Rust core may have it."""

from __future__ import annotations

import hashlib
import hmac
import json
import logging
import os
import re
import time
from pathlib import Path
from urllib.parse import quote, urlencode

import httpx
from google.protobuf import json_format
from mcp.server.mcpserver.exceptions import ToolError
from starlette.datastructures import QueryParams

from ..env import env

LINE = re.compile(r'^"~(\^[A-Z]+ /[^"]*\$)" yes$')   # the deploy checks every line has this shape
VAR = re.compile(r"\{([a-z_.]+)\}")
_lines: tuple[float, list[re.Pattern]] = (-1.0, [])
_client: httpx.AsyncClient | None = None
log = logging.getLogger(__name__)


def routed(method: str, path: str) -> bool:
    """Whether rust-calls sends `METHOD path` to the Rust core (read again when the file changes)."""
    global _lines
    where = env("RUST_CALLS")
    try:
        mtime = os.stat(where).st_mtime if where else -1.0
    except OSError:
        mtime = -1.0
    if mtime != _lines[0]:
        text = Path(where).read_text(encoding="utf-8") if mtime >= 0 else ""
        _lines = (mtime, [re.compile(m[1]) for line in text.splitlines() if (m := LINE.match(line.strip()))])
    return any(p.fullmatch(f"{method} {path}") for p in _lines[1])


def signature(key: bytes, token: str, member_id: int, method: str, target: str, body: bytes, at: int) -> str:
    """X-MB-As's value: `<member>.<time>.<hex HMAC-SHA256>` (auth.rs `claimed` checks it)."""
    said = "\n".join(("x-mb-as/v1", hashlib.sha256(token.encode()).hexdigest(), str(member_id), method, target,
                      hashlib.sha256(body).hexdigest(), str(at)))
    return f"{member_id}.{at}.{hmac.new(key, said.encode(), hashlib.sha256).hexdigest()}"


def target(door: dict, req) -> str | None:
    """The door's path with the request's values in it ({workspace.id}), or None when one is missing. No query: a
    GET's or DELETE's comes from `query`, and is signed with the path, as the Rust core checks path and query."""
    filled = []
    for name in VAR.findall(door["path"]):
        value = req
        for part in name.split("."):
            value = getattr(value, part)
        if value in ("", 0):
            return None
        filled.append(quote(str(value), safe=""))
    values = iter(filled)
    return VAR.sub(lambda _: next(values), door["path"])


def query(door: dict, req) -> str | None:
    """A GET's request as the query an app would send (routes.py `from_query` reads it): the fields the path doesn't
    hold, a list's page as `after` and `limit`, a reference as its id or name, a date as YYYY-MM-DD. None when a value
    can't be said that way, or wouldn't read back as the same request: this core answers it then."""
    from .routes import from_query
    in_path = {v.split(".")[0] for v in VAR.findall(door["path"])}
    pairs = []
    for f, value in req.ListFields():
        if f.name in in_path:
            continue
        if f.name == "page" and f.message_type is not None:
            pairs += [(k, str(v)) for k, v in (("after", value.after), ("limit", value.limit)) if v]
            continue
        for v in (value if f.is_repeated else [value]):
            if f.enum_type is not None:
                if (named := f.enum_type.values_by_number.get(v)) is None:
                    return None                             # (a number the proto hasn't: this core answers it)
                text = named.name
            elif f.message_type is None:
                text = str(v).lower() if isinstance(v, bool) else str(v)
            elif f.message_type.full_name == "google.type.Date":
                text = f"{v.year:04d}-{v.month:02d}-{v.day:02d}"
            elif len(set_ := v.ListFields()) == 1 and set_[0][0].message_type is None:
                text = str(set_[0][1])                      # a Ref's id or name, or a oneof's text (ObjectRef's url)
            elif len(set_) == 1 and len(inner := set_[0][1].ListFields()) == 1 and inner[0][0].name == "id":
                text = str(inner[0][1])                     # a oneof's Ref, by its id (ObjectRef's task)
            else:
                return None
            pairs.append((f.name, text))
    text = urlencode(pairs)
    back = type(req)()
    back.CopyFrom(req)
    for f, _ in req.ListFields():
        if f.name not in in_path:
            back.ClearField(f.name)
    try:
        json_format.ParseDict(from_query({f.name: f for f in req.DESCRIPTOR.fields}, QueryParams(text)), back,
                              ignore_unknown_fields=False)
    except (json_format.ParseError, TypeError, ValueError):
        return None
    return text if back == req else None


async def send(core, headers: dict, door: dict, req, out_cls, member_id: int):
    """The Rust core's answer to this call, as `out_cls`; None when this core should run it itself."""
    global _client
    url = env("RUST_URL")
    reads = door["http"] == "GET"
    queried = door["http"] in ("GET", "DELETE")   # its request in its query, as routes.py reads one
    if not url or door["http"] not in ("POST", "PATCH", "GET", "DELETE") or (path := target(door, req)) is None \
            or not routed(door["http"], path) or (queried and (q := query(door, req)) is None):
        return None
    auth = headers.get("authorization") or headers.get("Authorization") or ""
    if not auth.lower().startswith("bearer "):
        return None
    token = auth.split(" ", 1)[1].strip()
    body = b"" if queried else json_format.MessageToJson(req, indent=None).encode()
    sent = {"authorization": auth} | ({} if queried else {"content-type": "application/json"})
    if client := headers.get("x-forwarded-for"):
        sent["x-forwarded-for"] = client
    if _client is None:
        _client = httpx.AsyncClient(base_url=url, timeout=httpx.Timeout(35, connect=2))
    call = _client.build_request(door["http"], f"{path}?{q}" if queried and q else path, content=body or None,
                                 headers=sent)
    if call.url.raw_path.split(b"?")[0].decode() != path:
        return None                       # httpx would send another path (a `..` value): only the path rust-calls named
    call.headers["x-mb-as"] = signature(core.derive("x-mb-as/v1"), token, member_id, door["http"],
                                        call.url.raw_path.decode(), body, int(time.time()))   # path and query, as sent
    try:
        r = await _client.send(call)
    except (httpx.ConnectError, httpx.ConnectTimeout) as e:
        # it never got the call (refused, or frozen before taking it): counted, so a Rust core that's down shows
        log.warning("rust core: %s %s member %d ran in Python: %s", door["http"], path, member_id, type(e).__name__)
        return None
    except httpx.HTTPError as e:
        if reads:                         # a read wrote nothing: this core answers it
            log.warning("rust core: %s %s member %d ran in Python: %s", door["http"], path, member_id,
                        type(e).__name__)
            return None
        log.warning("rust core: %s %s member %d tool error: %s", door["http"], path, member_id, type(e).__name__)
        raise ToolError(f"{door['mcp']}: the Rust core didn't finish answering ({type(e).__name__}), and may have done "
                        "it: look before trying again.") from None
    try:
        answer = r.json()
    except json.JSONDecodeError:
        answer = {}
    if r.status_code < 300:
        return json_format.ParseDict(answer, out_cls(), ignore_unknown_fields=True)
    error = answer.get("error") or {}
    if r.status_code == 409 and error.get("code") == "to_python":
        log.warning("rust core: %s %s member %d ran in Python: to_python", door["http"], path, member_id)
        return None                       # it did nothing, and says so
    log.warning("rust core: %s %s member %d tool error: %d %s", door["http"], path, member_id, r.status_code,
                error.get("code") or "")
    from ..server.v1 import common as v1_common
    from .mcp import said

    raise ToolError(said(v1_common.ApiError(r.status_code, error.get("code") or "", error.get("message") or
                                            f"the Rust core answered {r.status_code}",
                                            more={k: v for k, v in error.items() if k not in ("code", "message")})))


async def relay(method: str, path: str, query: dict | None, headers: dict, content: bytes | None):
    """A call that came over the stream (an app's, or a node's own), sent to the Rust core when rust-calls names it, as
    Caddy would send it over HTTPS (MB-1027): the caller's own token, no X-MB-As. The Rust core's answer, or None when
    this core should run it: off, not named, never sent (a refused connection), or a read that failed on the way.
    A write cut off on the way is a 502, never run twice."""
    global _client
    url = env("RUST_URL")
    if not url or not routed(method, path):
        return None
    if _client is None:
        _client = httpx.AsyncClient(base_url=url, timeout=httpx.Timeout(35, connect=2))
    sent = {k: v for k, v in headers.items() if k != "x-mb-as"}
    call = _client.build_request(method, path, params=query or None, headers=sent, content=content)
    if call.url.raw_path.split(b"?")[0].decode() != path:
        return None                       # httpx would send another path (`..`, `.`): only the path rust-calls named goes
    try:
        r = await _client.send(call)
    except (httpx.ConnectError, httpx.ConnectTimeout) as e:
        log.warning("rust core: %s %s stream ran in Python: %s", method, path, type(e).__name__)
        return None
    except httpx.HTTPError as e:
        if method == "GET":
            log.warning("rust core: %s %s stream ran in Python: %s", method, path, type(e).__name__)
            return None
        log.warning("rust core: %s %s stream tool error: %s", method, path, type(e).__name__)
        return httpx.Response(502, json={"error": {"code": "unavailable", "message": "the Rust core didn't finish "
                                                   "answering, and may have done it: look before trying again"}})
    return r                      # (what only Python answers, the Rust core passes to it itself: an unsigned call)
