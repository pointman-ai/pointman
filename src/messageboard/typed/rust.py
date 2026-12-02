"""Agents' tool calls that the Rust core answers (MB-1026; docs/dev/rust-core.md): a tool whose call deploy/caddy/rust-calls
names (MB_RUST_CALLS, the file Caddy routes by) goes to the Rust core (MB_RUST_URL) as the HTTP request an app would
send, so one list moves both. The agent the call was placed on (mcp_tools.py `identify`) rides in X-MB-As, signed
with core's key for this use alone (`derive("x-mb-as/v1")`), over the token's hash, the member, the method, path, body
and time; the Rust core checks it (auth.rs `claimed`). Never logged: it would hold for 30 s.

This core runs the call itself only when the Rust core never got it (a refused connection) or says it did nothing
(409 `to_python`). Anything else (an error, no answer in time, a connection cut mid-answer) is the tool's error,
since a create can't safely be sent twice. Only calls whose request goes in a body (POST, PATCH) are sent for now."""

from __future__ import annotations

import hashlib
import hmac
import json
import logging
import os
import re
import time
from pathlib import Path
from urllib.parse import quote

import httpx
from google.protobuf import json_format
from mcp.server.mcpserver.exceptions import ToolError

from ..env import env

LINE = re.compile(r'^"~(\^[A-Z]+ /[^"]*\$)" yes$')   # push.sh checks every line has this shape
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
    """The door's path with the request's values in it ({workspace.id}), or None when one is missing. No query: only
    POST and PATCH are sent, and a GET's would have to be signed with it, as the Rust core checks path and query."""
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


async def send(core, headers: dict, door: dict, req, out_cls, member_id: int):
    """The Rust core's answer to this call, as `out_cls`; None when this core should run it itself."""
    global _client
    url = env("RUST_URL")
    if not url or door["http"] not in ("POST", "PATCH") or (path := target(door, req)) is None \
            or not routed(door["http"], path):
        return None
    auth = headers.get("authorization") or headers.get("Authorization") or ""
    if not auth.lower().startswith("bearer "):
        return None
    token = auth.split(" ", 1)[1].strip()
    body = json_format.MessageToJson(req, indent=None).encode()
    at = int(time.time())
    sent = {"authorization": auth, "content-type": "application/json",
            "x-mb-as": signature(core.derive("x-mb-as/v1"), token, member_id, door["http"], path, body, at)}
    if client := headers.get("x-forwarded-for"):
        sent["x-forwarded-for"] = client
    if _client is None:
        _client = httpx.AsyncClient(base_url=url, timeout=httpx.Timeout(35, connect=2))
    try:
        r = await _client.request(door["http"], path, content=body, headers=sent)
    except (httpx.ConnectError, httpx.ConnectTimeout) as e:
        # it never got the call (refused, or frozen before taking it): counted, so a Rust core that's down shows
        log.warning("rust core: %s %s member %d ran in Python: %s", door["http"], path, member_id, type(e).__name__)
        return None
    except httpx.HTTPError as e:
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
