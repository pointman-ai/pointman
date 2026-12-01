"""The suite against either core: Python's, in the test's process as always, or the Rust core beside it on the same
database (MB_TEST_CORE=rust, with MB_CORE_RS_BIN naming its binary). With rust, each test marked `both_cores` starts
the binary against its own board's database on the first request its test client makes, and the calls the binary says
it answers (GET /v1/_core/calls) go to it over HTTP; every other request (sign-in tokens, /api, the node's /v1/node
calls) is still Python's, in the process. The binary is stopped after the test."""

from __future__ import annotations

import os
import re
import selectors
import subprocess
import threading
from contextlib import contextmanager
from functools import cache

import httpx
from starlette import testclient
from starlette.testclient import _TestClientTransport

CORE = os.environ.get("MB_TEST_CORE", "python")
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
    `listening http://127.0.0.1:<port>` as its first line, then the calls it answers."""

    def __init__(self, binary: str, database_url: str):
        self.process = subprocess.Popen([binary, "--database-url", database_url, "--listen", "127.0.0.1:0"],
                                        stdout=subprocess.PIPE, text=True)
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
                              headers=[(k, v) for k, v in request.headers.multi_items() if k.lower() != "host"])
        # the TestClient's own httpx (starlette's is httpx2): its client checks the response is one of its
        return testclient.httpx.Response(r.status_code, content=r.content, request=request,
                                         headers=[(k, v) for k, v in r.headers.multi_items() if k.lower() not in HOP])

    def stop(self) -> None:
        if getattr(self, "http", None) is not None:
            self.http.close()
        self.process.terminate()
        try:
            self.process.wait(5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


@contextmanager
def routed(binary: str):
    """While it's open, every test client's requests that the Rust core answers go to one started for its app's
    database (on its first request), and the rest to the app in the process. Yields the cores started, by
    database URL; each is stopped when it closes."""
    from messageboard.server import db

    cores: dict[str, RustCore] = {}
    handle = _TestClientTransport.handle_request

    def handle_request(self, request: httpx.Request) -> httpx.Response:
        data_dir = getattr(self.app.state, "data_dir", None)
        if data_dir is None:                     # not core's app
            return handle(self, request)
        url = db.postgres_url(data_dir / "board.db")
        if url not in cores:
            cores[url] = RustCore(binary, url)
        if cores[url].answers(request):
            return cores[url].send(request)
        return handle(self, request)

    _TestClientTransport.handle_request = handle_request
    try:
        yield cores
    finally:
        _TestClientTransport.handle_request = handle
        for core in cores.values():
            core.stop()
