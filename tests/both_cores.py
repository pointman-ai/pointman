"""The suite against either core: Python's, in the test's process as always, or the Rust core beside it on the same
database (MB_TEST_CORE=rust, with MB_CORE_RS_BIN naming its binary). With rust, each test marked `both_cores` starts
the binary against its own board's database on the first request its test client makes, and the calls the binary says
it answers (GET /v1/_core/calls) go to it over HTTP; every other request (sign-in tokens, /api, the node's /v1/node
calls) is still Python's, in the process. /v1/stream is opened on the binary too, over a real socket (Socket), and
its leg to Python comes back to the test's app in the test client's own loop (Served). The binary is stopped after
the test."""

from __future__ import annotations

import json
import os
import queue
import re
import selectors
import subprocess
import threading
from contextlib import contextmanager
from functools import cache

import httpx
from starlette import testclient
from starlette.testclient import _TestClientTransport
from starlette.websockets import WebSocketDisconnect

CORE = os.environ.get("MB_TEST_CORE", "python")
LIVE: dict[str, RustCore] = {}               # the cores `routed` started, by database URL
HOP = {"content-encoding", "content-length", "transfer-encoding", "connection"}   # httpx has decoded the body


@cache
def doors() -> dict[str, list[tuple[str, re.Pattern]]]:
    """Each call's full name, with its HTTP method and path (and its twin's) as Python's routes serve them."""
    from messageboard.typed import doors as d

    packages = {f.name: f.package for f in d.descriptors().file}
    out: dict[str, list[tuple[str, re.Pattern]]] = {}
    for s in d.doors(d.descriptors())["services"]:
        for m in s["methods"]:
            out[f"{packages[s['file']]}.{s['service']}.{m['method']}"] = [
                (m["http"], re.compile(re.sub(r"\\\{[^}]+\\\}", "[^/]+", re.escape(path))))
                for path in (m["path"], m["twin"]) if path]
    return out


class RustCore:
    """The binary, started against one database: `<bin> --database-url <url> --listen 127.0.0.1:0`, which says
    `listening http://127.0.0.1:<port>` as its first line, then the calls it answers. It signs links with the board's
    secret (MB_DATA, its folder), and passes what only Python answers to the test's app, served over HTTP for it
    (MB_PYTHON_URL)."""

    def __init__(self, binary: str, database_url: str, data_dir=None, app=None, portal_factory=None, env=None):
        self.app = app
        self.python = Served(app, portal_factory) if app is not None else None
        # with the test's app behind it, a stream's calls are run here too, the ones it answers (rust-calls), and a node's
        # pushes sent from here (rust-stream)
        lists = {"MB_RUST_CALLS": f"{data_dir}/rust-calls", "MB_RUST_STREAM": f"{data_dir}/rust-stream"} \
            if app is not None and data_dir is not None else {}
        env = {**os.environ, **({"MB_DATA": str(data_dir)} if data_dir is not None else {}),
               **({"MB_PYTHON_URL": self.python.url} if self.python is not None else {}), **lists, **(env or {})}
        self.process = subprocess.Popen([binary, "--database-url", database_url, "--listen", "127.0.0.1:0"],
                                        stdout=subprocess.PIPE, text=True, env=env)
        try:
            line = self._first_line(10)
            if not (got := re.fullmatch(r"listening (http://127\.0\.0\.1:\d+)", line.strip())):
                raise RuntimeError(f"{binary} said {line!r} first, not `listening http://127.0.0.1:<port>`")
            self.base = got[1]
            threading.Thread(target=self.process.stdout.read, daemon=True).start()   # the rest, so it never blocks
            self.http = httpx.Client(base_url=self.base, timeout=30)
            answer = self.http.get("/v1/_core/calls").json()
            assert answer["core"] == "rust", answer
            known = doors()
            if unknown := [c for c in answer["calls"] if c not in known]:
                raise RuntimeError(f"{binary} answers calls Python has no door for: {unknown}")
            self.calls = answer["calls"]
            self.routes = [door for c in self.calls for door in known[c]]
            if lists:
                with open(lists["MB_RUST_CALLS"], "w") as f:
                    f.writelines(f'"~^{method} {path.pattern}$" yes\n' for method, path in self.routes)
                with open(lists["MB_RUST_STREAM"], "w") as f:
                    f.write("node calls\napp calls\nnode pushes\n")
        except BaseException:
            self.stop()
            raise

    def _first_line(self, timeout: float) -> str:
        sel = selectors.DefaultSelector()
        sel.register(self.process.stdout, selectors.EVENT_READ)
        if not sel.select(timeout):
            raise RuntimeError(f"the Rust core said nothing in {timeout:.0f} s")
        return self.process.stdout.readline()

    def answers(self, request: httpx.Request) -> bool:
        return any(method == request.method and path.fullmatch(request.url.path) for method, path in self.routes)

    def send(self, request: httpx.Request) -> httpx.Response:
        r = self.http.request(request.method, request.url.raw_path.decode("ascii"), content=request.read(),
                              headers=request.headers.multi_items())   # its Host too, as Caddy passes it on
        # the TestClient's own httpx (starlette's is httpx2): its client checks the response is one of its
        return testclient.httpx.Response(r.status_code, content=r.content, request=request,
                                         headers=[(k, v) for k, v in r.headers.multi_items() if k.lower() not in HOP])

    def stop(self) -> None:
        if getattr(self, "http", None) is not None:
            self.http.close()
        if self.python is not None:
            self.python.stop()
        self.process.terminate()
        try:
            self.process.wait(5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


class Served:
    """The test's app over HTTP on a port of its own, for the Rust core to pass requests to (uvicorn in a thread, its
    lifespan off: the test client ran it). A stream's leg is run in the test client's own loop (`portal_factory`), as
    the client runs a stream it opens itself: the app's watchers (the job list, the change feed) live in that loop."""

    def __init__(self, app, portal_factory=None):
        import asyncio
        import socket

        import uvicorn

        async def served(scope, receive, send):
            if scope["type"] != "websocket" or portal_factory is None:
                return await app(scope, receive, send)
            loop, taken = asyncio.get_running_loop(), queue.Queue()

            async def take():
                return await asyncio.to_thread(taken.get)

            async def give(message):
                await asyncio.to_thread(asyncio.run_coroutine_threadsafe(send(message), loop).result)

            with portal_factory() as portal:
                done = asyncio.wrap_future(portal.start_task_soon(app, scope, take, give))
                while True:
                    got = asyncio.ensure_future(receive())
                    await asyncio.wait({got, done}, return_when=asyncio.FIRST_COMPLETED)
                    if not got.done():
                        got.cancel()
                        break
                    taken.put(got.result())
                    if got.result()["type"] == "websocket.disconnect":
                        break
                await asyncio.wait({done}, timeout=5)

        self.sock = socket.socket()
        self.sock.bind(("127.0.0.1", 0))
        self.url = f"http://127.0.0.1:{self.sock.getsockname()[1]}"
        self.server = uvicorn.Server(uvicorn.Config(served, lifespan="off", log_level="warning"))
        self.thread = threading.Thread(target=lambda: asyncio.run(self.server.serve(sockets=[self.sock])), daemon=True)
        self.thread.start()

    def stop(self) -> None:
        self.server.should_exit = True
        self.thread.join(5)
        self.sock.close()


class Socket:
    """/v1/stream on the Rust core, over a real socket, as the test client's own session reads (what the stream's
    tests use of WebSocketTestSession). A refused handshake, or a close, is a WebSocketDisconnect, as there: a denial
    with its own status (the 410 of a moved board) the WebSocketDenialResponse the test client raises for one."""

    def __init__(self, base: str, request: httpx.Request):
        self.url = "ws" + base.removeprefix("http") + request.url.raw_path.decode("ascii")
        skip = ("host", "connection", "upgrade", "content-length", "accept-encoding")
        self.headers = [(k, v) for k, v in request.headers.multi_items()
                        if k.lower() not in skip and not k.lower().startswith("sec-websocket-")]
        self.headers.append(("X-Forwarded-Host", request.headers.get("host", "testserver")))   # the client's name

    def __enter__(self):
        from websockets.exceptions import InvalidStatus
        from websockets.sync.client import connect

        try:
            self.ws = connect(self.url, additional_headers=self.headers, max_size=None, open_timeout=30)
        except InvalidStatus as e:            # a 403 is Python closing before accept; any other, a denial it sent
            r = e.response
            if r.status_code == 403:
                raise WebSocketDisconnect(code=1006, reason="HTTP 403") from None
            raise testclient.WebSocketDenialResponse(r.status_code, headers=list(r.headers.raw_items()),
                                                     content=r.body) from None
        return self

    def __exit__(self, *args) -> None:
        self.ws.close()

    def send_text(self, data: str) -> None:
        self.ws.send(data)

    def send_json(self, data) -> None:
        self.send_text(json.dumps(data, separators=(",", ":"), ensure_ascii=False))

    def receive_text(self) -> str:
        from websockets.exceptions import ConnectionClosed

        try:
            return self.ws.recv(timeout=60)
        except ConnectionClosed as e:
            raise WebSocketDisconnect(code=e.rcvd.code if e.rcvd else 1006, reason=e.rcvd.reason if e.rcvd else "") \
                from None

    def receive_json(self):
        return json.loads(self.receive_text())

    def close(self, code: int = 1000, reason: str | None = None) -> None:
        self.ws.close(code, reason or "")


@contextmanager
def routed(binary: str):
    """While it's open, every test client's requests that the Rust core answers go to one started for its app's
    database (on its first request), and the rest to the app in the process. Yields the cores started, by
    database URL; each is stopped when it closes."""
    from messageboard.server import db

    global LIVE
    cores: dict[str, RustCore] = {}
    before, LIVE = LIVE, cores                   # (for a test that sends to it itself: test_rust_forward.py)
    handle = _TestClientTransport.handle_request

    def handle_request(self, request: httpx.Request) -> httpx.Response:
        data_dir = getattr(self.app.state, "data_dir", None)
        if data_dir is None:                     # not core's app
            return handle(self, request)
        url = db.postgres_url(data_dir / "board.db")
        if url in cores and cores[url].app is not self.app:      # the test started core again on the same board
            cores.pop(url).stop()
        if url not in cores:
            cores[url] = RustCore(binary, url, data_dir, self.app, self.portal_factory)
        if request.url.scheme in ("ws", "wss") and request.url.path == "/v1/stream":
            raise testclient._Upgrade(Socket(cores[url].base, request))
        if cores[url].answers(request):
            return cores[url].send(request)
        return handle(self, request)

    _TestClientTransport.handle_request = handle_request
    try:
        yield cores
    finally:
        _TestClientTransport.handle_request = handle
        LIVE = before                            # else a later Python-only test reads these as live (CI shard 7, PR 401)
        for core in cores.values():
            core.stop()
