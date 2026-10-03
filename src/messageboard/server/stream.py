"""The stream (docs/dev/stream.md, PRD step 4): one WebSocket per node, opened once and kept open.

A node says hello with what it will do; core sends it jobs from the request log as commands; and
everything the node asks of core is a `call` to core's own HTTP API, run here in the process with the
stream's token, so the stream is a transport and no endpoint has a second implementation. Off unless
core runs with MB_STREAM=1.
"""

from __future__ import annotations

import asyncio
import hashlib
import json
import logging
import secrets
import time
from dataclasses import dataclass, field

import httpx
from fastapi import APIRouter, WebSocket, WebSocketDisconnect

from .. import __version__
from . import db

log = logging.getLogger("messageboard.stream")

PROTOCOL = 1
ACCEPTS = {PROTOCOL}               # this protocol and, from protocol 2, the one before (PRD step 0)
PING_SECONDS = 20                  # what a node should ping at; core's own pings are uvicorn's
HELLO_SECONDS = 10                 # a node that doesn't say hello by then is closed
MAX_FRAME = 1 << 20                # a frame over 1 MiB is refused: big files go to the bucket, never here
MAX_REPLY = 8 << 20                # an answer bigger than this comes back as 413, not through the stream
MAX_IN_FLIGHT = 512                # calls one stream may have running at once, so one node can't exhaust core
CALL_HEADERS = {"authorization", "x-mb-session", "x-mb-machine", "accept", "content-type",
                "mcp-protocol-version", "mcp-session-id"}


@dataclass
class Node:
    """A node on the stream, as /api/nodes lists it."""
    conn_id: str
    name: str
    machine: str | None
    version: str
    protocol: int
    kinds: list[str]
    token_name: str
    since: float = field(default_factory=db.now)
    last_seen: float = field(default_factory=db.now)

    def out(self) -> dict:
        return {"node": self.name, "machine": self.machine, "version": self.version, "via": "stream",
                "protocol": self.protocol, "kinds": self.kinds, "online": True, "since": self.since,
                "last_seen": self.last_seen}


class Streams:
    """The nodes connected now, by connection."""

    def __init__(self) -> None:
        self.nodes: dict[str, Node] = {}

    def list(self) -> list[dict]:
        return [n.out() for n in sorted(self.nodes.values(), key=lambda n: (n.machine or "", n.name))]

    def kinds_on(self, machine: str | None) -> set[str]:
        """The request kinds a stream node on this machine has taken over: core gives those to it alone,
        so the Python node there stops claiming them (one job at a time, PRD step 4)."""
        return {k for n in self.nodes.values() if machine and n.machine == machine for k in n.kinds}


def is_node(p) -> bool:
    """A node's own token: kind 'node' (db.migrate_workspaces), or, made before kinds, the daemon role.
    Apps and agents can't open a node's stream."""
    return p.token_kind == "node" or (p.token_kind is None and p.role == "daemon")


def _claim_sql(kinds: list[str], machine: str | None) -> tuple[str, list]:
    """The same choice POST /api/requests/claim makes: queued, of these kinds, for this machine or any."""
    where = f"status = 'queued' AND kind IN ({','.join('?' * len(kinds))})"
    args: list = list(kinds)
    if machine:
        where += " AND (machine IS NULL OR machine = ?)"
        args.append(machine)
    else:
        where += " AND machine IS NULL"
    return where, args


def _command(row) -> dict:
    return {"t": "command", "id": row["id"], "kind": row["kind"], "params": db.loads(row["params"]) or {},
            "machine": row["machine"], "created_at": row["created_at"]}


def router(app, *, db_path, changes, principal_for_token) -> tuple[APIRouter, Streams]:
    streams = Streams()
    r = APIRouter()
    # calls go to this same app, in the process: the same routes, checks and answers as over HTTPS
    inner = httpx.AsyncClient(transport=httpx.ASGITransport(app=app), base_url="http://stream.internal",
                              timeout=None)

    def principal(token: str):
        conn = db.connect(db_path)
        try:
            return principal_for_token(conn, token)
        finally:
            conn.close()

    @r.websocket("/stream")
    async def stream(ws: WebSocket):
        auth = ws.headers.get("authorization") or ""
        token = auth.split(" ", 1)[1].strip() if auth.lower().startswith("bearer ") else ""
        p = await asyncio.to_thread(principal, token) if token else None
        if p is None or not is_node(p):
            await ws.close(code=4401)            # before accepting: the handshake is refused (403)
            return
        await ws.accept()
        conn_id = secrets.token_hex(6)
        send_lock = asyncio.Lock()

        async def send(obj: dict) -> None:
            async with send_lock:
                await ws.send_text(json.dumps(obj, separators=(",", ":")))

        try:
            first = await asyncio.wait_for(ws.receive(), HELLO_SECONDS)
            hello = json.loads(first.get("text") or "")
        except (asyncio.TimeoutError, ValueError, WebSocketDisconnect):
            await ws.close(code=4400)
            return
        if first.get("type") == "websocket.disconnect" or not isinstance(hello, dict):
            return
        if hello.get("t") != "hello" or hello.get("protocol") not in ACCEPTS:
            await send({"t": "error", "error": f"core speaks protocol {sorted(ACCEPTS)}; say hello with one of them"})
            await ws.close(code=4400)
            return
        kinds = [k for k in hello.get("kinds") or [] if isinstance(k, str)][:64]
        node = Node(conn_id=conn_id, name=str(hello.get("node") or p.name)[:64],
                    machine=(str(hello["machine"])[:64] if hello.get("machine") else None),
                    version=str(hello.get("version") or "")[:32], protocol=hello["protocol"], kinds=kinds,
                    token_name=p.name)
        streams.nodes[conn_id] = node
        await send({"t": "welcome", "protocol": PROTOCOL, "core": __version__, "node": node.name,
                    "ping": PING_SECONDS})
        log.info("stream: %s (%s, %s) connected as %s; takes %s", node.name, node.machine, node.version, p.name,
                 kinds or "nothing")

        calls: set[asyncio.Task] = set()

        async def run_call(msg: dict) -> None:
            cid = msg.get("id")
            t0 = time.perf_counter()
            path = str(msg.get("path") or "")
            method = str(msg.get("method") or "GET").upper()
            if not path.startswith("/") or path.startswith("/v1/stream") or "://" in path:
                await send({"t": "reply", "id": cid, "status": 400, "body": {"detail": "a path of core's API"}})
                return
            headers = {k.lower(): str(v) for k, v in (msg.get("headers") or {}).items() if k.lower() in CALL_HEADERS}
            headers.setdefault("authorization", f"Bearer {token}")
            if path == "/mcp" or path.startswith("/mcp/"):
                headers["x-mb-node"] = token     # the node vouches for the session, as `mb mcp` does over HTTPS
            # identify() caches a session's identity per client connection; every session shares this
            # one, so each gets its own key (Caddy sets this header for HTTPS callers)
            who = headers.get("x-mb-session") or hashlib.sha256(headers["authorization"].encode()).hexdigest()[:16]
            headers["x-mb-conn"] = f"stream:{conn_id}:{who}"
            content = None
            if "body" in msg and msg["body"] is not None:
                content = json.dumps(msg["body"]).encode()
                headers.setdefault("content-type", "application/json")
            try:
                resp = await inner.request(method, path, params=msg.get("query") or None, headers=headers,
                                           content=content)
                raw = resp.content
                if len(raw) > MAX_REPLY:
                    status, body = 413, {"detail": f"the answer is {len(raw):,} bytes; fetch it over HTTPS"}
                else:
                    status = resp.status_code
                    try:
                        body = resp.json() if raw else None
                    except ValueError:
                        body = raw.decode("utf-8", "replace")
            except Exception as e:  # noqa: BLE001 - one call failing mustn't take the stream down
                log.exception("stream: %s %s %s failed", node.name, method, path)
                status, body = 500, {"detail": f"core failed this call: {type(e).__name__}"}
            await send({"t": "reply", "id": cid, "status": status, "body": body})
            log.info("stream: %s %s %s %d %.0f ms", node.name, method, path, status, (time.perf_counter() - t0) * 1000)

        async def push_commands() -> None:
            """Jobs of the kinds this node takes: first the ones it already had (a reconnect), then each
            new one as it's queued, claimed for it exactly as /api/requests/claim does."""
            if not kinds:
                return

            def mine() -> list[dict]:
                conn = db.connect(db_path)
                try:
                    rows = conn.execute(f"""SELECT * FROM requests WHERE status = 'running' AND claimed_by = ?
                                            AND kind IN ({','.join('?' * len(kinds))}) ORDER BY id""",
                                        [p.name, *kinds]).fetchall()
                    return [_command(r) for r in rows]
                finally:
                    conn.close()

            def claim() -> dict | None:
                where, args = _claim_sql(kinds, node.machine)
                conn = db.connect(db_path)
                try:
                    conn.execute("BEGIN IMMEDIATE")
                    row = conn.execute(f"SELECT * FROM requests WHERE {where} ORDER BY id LIMIT 1", args).fetchone()
                    if row is None:
                        conn.execute("COMMIT")
                        return None
                    conn.execute("UPDATE requests SET status = 'running', claimed_by = ?, updated_at = ? WHERE id = ?",
                                 (p.name, db.now(), row["id"]))
                    conn.execute("COMMIT")
                    return _command(conn.execute("SELECT * FROM requests WHERE id = ?", (row["id"],)).fetchone())
                finally:
                    conn.close()

            for cmd in await asyncio.to_thread(mine):
                await send(cmd)
            while True:
                seen = changes.version
                cmd = await asyncio.to_thread(claim)
                if cmd:
                    await send(cmd)
                    continue
                if changes.closing:
                    return
                await changes.wait(seen, 25)

        pusher = asyncio.create_task(push_commands())
        try:
            while True:
                message = await ws.receive()
                if message.get("type") == "websocket.disconnect":
                    break
                text = message.get("text")
                if text is None:
                    continue                     # text frames only
                node.last_seen = db.now()
                if len(text) > MAX_FRAME:
                    await send({"t": "error", "error": f"frames are at most {MAX_FRAME:,} bytes"})
                    await ws.close(code=1009)
                    return
                try:
                    msg = json.loads(text)
                except ValueError:
                    continue
                if isinstance(msg, dict) and msg.get("t") == "call":
                    if len(calls) >= MAX_IN_FLIGHT:
                        await send({"t": "reply", "id": msg.get("id"), "status": 429,
                                    "body": {"detail": f"at most {MAX_IN_FLIGHT} calls at once on one stream"}})
                        continue
                    task = asyncio.create_task(run_call(msg))
                    calls.add(task)
                    task.add_done_callback(calls.discard)
        except WebSocketDisconnect:
            pass
        finally:
            pusher.cancel()
            for task in list(calls):
                task.cancel()
            streams.nodes.pop(conn_id, None)
            log.info("stream: %s disconnected", node.name)

    return r, streams
