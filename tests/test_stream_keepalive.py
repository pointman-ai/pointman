"""A node that stops answering is dropped (MB-577; thread 1018 [17257]: James's Air slept with a spawn claimed for it,
and core kept calling it running). TestClient never pings, so this serves core with uvicorn as `serve` does
(stream.keepalive), only with short pings, and the node is a raw socket that can go silent as a Mac asleep does."""

import base64
import os
import socket
import struct
import threading
import time

import httpx
import pytest
import uvicorn

from messageboard.server import db, stream
from messageboard.server.app import create_app
from tests import both_cores, stream_wire
from tests.test_server import make_token
from tests.test_stream import job, nodes

PING = 0.5
HELLO = {"t": "hello", "protocol": 2, "node": "air-rs", "machine": "air", "version": "0.1.0", "kinds": ["node_ping"]}


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    server = uvicorn.Server(uvicorn.Config(create_app(tmp_path), host="127.0.0.1", port=port, log_level="warning",
                                           **stream.keepalive(PING)))
    thread = threading.Thread(target=server.run, daemon=True)
    thread.start()
    t0 = time.monotonic()
    while not server.started:
        assert thread.is_alive() and time.monotonic() - t0 < 60, "core didn't start"
        time.sleep(0.05)
    rust = None
    if both_cores.CORE == "rust":       # the node's socket opens on the Rust core, which pings it as Python's server does
        rust = both_cores.RustCore(os.environ["MB_CORE_RS_BIN"], db.postgres_url(tmp_path / "board.db"), tmp_path,
                                   env={"MB_PYTHON_URL": f"http://127.0.0.1:{port}", "MB_STREAM_PING": str(PING)})
    with httpx.Client(base_url=f"http://127.0.0.1:{port}", timeout=10) as http:
        yield {"http": http, "port": int(rust.base.rsplit(":", 1)[1]) if rust else port,
               "node": make_token(tmp_path, "air", "agent")["Authorization"],
               "james": make_token(tmp_path, "james", "admin")}
    if rust:
        rust.stop()
    server.should_exit = True
    thread.join(10)


class Node:
    """A node on a bare socket: it says hello and reads what it's sent, and answers core's pings only while asked to."""

    def __init__(self, port: int, token: str):
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=10)
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall((f"GET /v1/stream HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n"
                           f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n"
                           f"Authorization: {token}\r\n\r\n").encode())
        head = b""
        while b"\r\n\r\n" not in head:
            head += self.sock.recv(1)
        assert head.startswith(b"HTTP/1.1 101"), head
        self.send(0x1, stream_wire.text(HELLO).encode())
        assert self.next_text()["t"] == "welcome"

    def send(self, opcode: int, data: bytes) -> None:
        mask = os.urandom(4)
        size = bytes([0x80 | len(data)]) if len(data) < 126 else bytes([0x80 | 126]) + struct.pack("!H", len(data))
        self.sock.sendall(bytes([0x80 | opcode]) + size + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(data)))

    def _exactly(self, n: int) -> bytes:
        out = b""
        while len(out) < n:
            got = self.sock.recv(n - len(out))
            assert got, "core closed the connection"
            out += got
        return out

    def next_text(self, until: float | None = None) -> dict:
        """The next text frame, answering pings on the way; TimeoutError once it's `until` (monotonic) with none."""
        while True:
            if until is not None:
                if (left := until - time.monotonic()) <= 0:
                    raise TimeoutError
                self.sock.settimeout(left)
            first, second = self._exactly(2)
            size = second & 0x7F
            if size == 126:
                size = struct.unpack("!H", self._exactly(2))[0]
            elif size == 127:
                size = struct.unpack("!Q", self._exactly(8))[0]
            data = self._exactly(size)
            if first & 0x0F == 0x9:
                self.send(0xA, data)          # a pong, as tungstenite answers
            elif first & 0x0F == 0x1:
                return stream_wire.read(data.decode())

    def answer_for(self, seconds: float) -> None:
        """Awake for a while: core's pings answered, nothing else coming."""
        try:
            frame = self.next_text(until=time.monotonic() + seconds)
        except TimeoutError:            # socket.timeout too
            return
        finally:
            self.sock.settimeout(10)
        raise AssertionError(f"a frame nobody expected: {frame}")

    def close(self) -> None:
        self.sock.close()


def on_stream(core) -> bool:
    return any(n["via"] == "VIA_STREAM" for n in nodes(core["http"], core["james"]))


def test_core_serves_with_a_ping_every_20_s_answered_within_20():
    assert stream.keepalive() == {"ws_ping_interval": 20, "ws_ping_timeout": 20}


def test_a_node_that_stops_answering_is_dropped_and_gets_its_jobs_when_back(core):
    http, james = core["http"], core["james"]
    node = Node(core["port"], core["node"])
    rid = job(http, james)
    assert node.next_text()["id"] == rid             # claimed for it, and sent
    assert on_stream(core)

    # the Mac sleeps: nothing read, nothing answered, no FIN either (the socket stays open)
    t0 = time.monotonic()
    while on_stream(core):
        assert time.monotonic() - t0 < PING * 2 + 3, "core kept a node that stopped answering its pings"
        time.sleep(0.1)
    gone_after = time.monotonic() - t0
    assert gone_after >= PING, f"dropped before a ping could go unanswered ({gone_after:.2f} s)"

    # offline: a job queued meanwhile isn't claimed for it, and the one it had is still its own
    later = job(http, james)
    time.sleep(PING * 2)
    jobs = {r["id"]: r for r in http.get("/api/requests", headers=james).json()}
    assert jobs[later]["status"] == "queued" and jobs[later]["claimed_by"] is None
    assert jobs[rid]["status"] == "running" and jobs[rid]["claimed_by"] == "air"
    node.close()

    # it wakes and reconnects: the job it had comes again, then the one queued while it was gone
    back = Node(core["port"], core["node"])
    assert [back.next_text()["id"] for _ in range(2)] == [rid, later]
    back.answer_for(PING * 4)
    assert on_stream(core), "a node that answers its pings is kept"
    back.close()
