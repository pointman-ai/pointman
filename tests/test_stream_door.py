"""The Rust core's front door to /v1/stream (crates/pointman-core/src/stream.rs, docs/dev/rust-core.md "The stream"):
behind each stream it keeps a leg to Python's core. Here Python's end of the leg is a socket the test holds, so what
the leg carries, and what a client sees when it ends, are looked at directly. Only with MB_TEST_CORE=rust."""

import hashlib
import hmac
import json
import os
import socket
import threading
import time

import pytest
from fastapi.testclient import TestClient
from websockets.exceptions import ConnectionClosed, InvalidStatus
from websockets.sync.client import connect
from websockets.sync.server import serve

from messageboard.server import db
from messageboard.server.app import create_app, load_secret
from tests import both_cores
from tests.test_server import make_token

pytestmark = pytest.mark.skipif(both_cores.CORE != "rust", reason="the Rust core's own door (MB_TEST_CORE=rust)")


class Python:
    """Python's end of the legs: each one's handshake headers kept, then `then(ws)` run on it."""

    def __init__(self, then, refuse: int | None = None):
        self.legs, self.then = [], then

        def handler(ws):
            self.legs.append(ws.request.headers)
            then(ws)

        def process_request(_, request):
            if refuse:
                self.legs.append(request.headers)
                refusal = _.respond(refuse, "where it went\n" if refuse == 410 else "")
                refusal.headers["X-MB-Moved-To"] = "https://new.example"
                return refusal
            return None

        self.server = serve(handler, "127.0.0.1", 0, process_request=process_request)
        self.url = f"http://127.0.0.1:{self.server.socket.getsockname()[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()


@pytest.fixture
def door(tmp_path, monkeypatch):
    """The Rust core on a board's database, its Python a socket of the test's (`open(then)`): its address, and the
    tokens."""
    monkeypatch.setenv("MB_STORAGE", "local")
    with TestClient(create_app(tmp_path)):
        pass                                                      # the schema, and the secret
    started = []

    def open(then, refuse=None, **env):
        python = Python(then, refuse)
        rust = both_cores.RustCore(os.environ["MB_CORE_RS_BIN"], db.postgres_url(tmp_path / "board.db"), tmp_path,
                                   env={"MB_PYTHON_URL": python.url, **env})
        started.extend([rust.stop, python.server.shutdown])
        python.rust = rust
        return python, "ws" + rust.base.removeprefix("http") + "/v1/stream"

    yield {"open": open, "data": tmp_path, "mac": make_token(tmp_path, "mac", "agent"),
           "scene": make_token(tmp_path, "scene", "member", "agent")}
    for stop in started:
        stop()


def serves(data, token: str, whose: str, kinds: str, at: int) -> str:
    """X-MB-Stream-Serves, as Python's core checks it (stream.rs has the same vector in `serves_is_signed…`)."""
    key = hmac.new(load_secret(data), b"derive:x-mb-stream-serves/v1", hashlib.sha256).digest()
    said = "\n".join(("x-mb-stream/v1", hashlib.sha256(token.encode()).hexdigest(), whose, kinds, str(at)))
    return f"{kinds}.{at}.{hmac.new(key, said.encode(), hashlib.sha256).hexdigest()}"


def test_the_signature_is_the_rust_cores():
    key, token = b"k", hashlib.sha256(b"tok").hexdigest()
    said = f"x-mb-stream/v1\n{token}\nnode\ncalls,jobs\n1796540400".encode()
    assert hmac.new(key, said, hashlib.sha256).hexdigest() == \
        "ce21dd8cde77ee580bdc97a5f8925df23c992eea565bf3897afee56af959e3a5"


def test_the_leg_is_the_clients_own_request_and_says_what_rust_serves(door):
    python, url = door["open"](lambda ws: ws.send(ws.recv()))               # an echo
    token = door["mac"]["Authorization"]
    mine = {"Authorization": token, "X-MB-Conn": "203.0.113.9:4411", "X-Forwarded-For": "203.0.113.9",
            "X-Forwarded-Proto": "https", "X-MB-Stream-Serves": "jobs.1.forged"}
    with connect(url, additional_headers=mine, user_agent_header="pointman-node/9.9") as ws:
        ws.send('{"nodeHello":{}}')
        assert ws.recv(timeout=10) == '{"nodeHello":{}}'                    # as it came, both ways
    leg = python.legs[0]
    assert leg["Authorization"] == token and leg["X-MB-Conn"] == "203.0.113.9:4411"
    assert leg["X-Forwarded-For"] == "203.0.113.9" and leg["X-Forwarded-Proto"] == "https"
    assert leg["User-Agent"] == "pointman-node/9.9" and leg["X-Forwarded-Host"].startswith("127.0.0.1:")
    # ours alone: the client's own is dropped, and this one checks (a node's, no kinds yet)
    kinds, at, _ = leg["X-MB-Stream-Serves"].split(".")
    assert kinds == "" and abs(int(at) - time.time()) < 30
    assert leg.get_all("X-MB-Stream-Serves") == [serves(door["data"], token.split()[1], "node", "", int(at))]

    with connect(url, additional_headers=door["mac"]):                      # no proxy before us: the address it came from
        pass
    assert python.legs[1]["X-Forwarded-For"] == "127.0.0.1"
    with connect(url, additional_headers=door["scene"]):                    # not a node's or an app's: unsigned, for
        pass                                                                # Python to refuse
    assert "X-MB-Stream-Serves" not in python.legs[2]


def test_pythons_refusal_and_its_close_are_the_clients(door):
    python, url = door["open"](lambda ws: None, refuse=403)
    with pytest.raises(InvalidStatus) as refused:
        connect(url, additional_headers=door["mac"])
    assert refused.value.response.status_code == 403 and len(python.legs) == 1

    python, url = door["open"](lambda ws: None, refuse=410)                  # a board that moved: where, and its words
    with pytest.raises(InvalidStatus) as moved:
        connect(url, additional_headers=door["mac"])
    said = moved.value.response
    assert (said.status_code, said.headers["X-MB-Moved-To"], said.body) == (410, "https://new.example", b"where it went\n")

    python, url = door["open"](lambda ws: ws.close(4403, "this token speaks for another machine"))
    with connect(url, additional_headers=door["mac"]) as ws:
        with pytest.raises(ConnectionClosed) as closed:
            ws.recv(timeout=10)
    assert (closed.value.rcvd.code, closed.value.rcvd.reason) == (4403, "this token speaks for another machine")


def test_a_leg_that_drops_closes_the_stream_as_a_restart_and_is_never_dialled_again(door):
    python, url = door["open"](lambda ws: (ws.recv(), ws.socket.close()))   # Python gone mid-stream, no close said
    with connect(url, additional_headers=door["mac"]) as ws:
        ws.send('{"nodeHello":{}}')
        with pytest.raises(ConnectionClosed) as closed:
            ws.recv(timeout=10)
    assert closed.value.rcvd.code == 1012
    time.sleep(0.5)
    assert len(python.legs) == 1                                            # the client reconnects; this core doesn't



def test_a_new_stream_is_held_while_python_restarts_then_refused(door):
    python, url = door["open"](lambda ws: None, MB_STREAM_HOLD="1")
    port = python.server.socket.getsockname()[1]
    python.server.shutdown()                                                # Python down before the stream opens
    t0 = time.monotonic()
    with pytest.raises(InvalidStatus) as refused:
        connect(url, additional_headers=door["mac"])
    assert refused.value.response.status_code == 503 and time.monotonic() - t0 >= 1

    def back():                                                             # and up again, half a second into the hold
        time.sleep(0.5)
        door["again"] = serve(lambda ws: ws.send("welcome"), "127.0.0.1", port)
        door["again"].serve_forever()

    threading.Thread(target=back, daemon=True).start()
    with connect(url, additional_headers=door["mac"]) as ws:
        assert ws.recv(timeout=10) == "welcome"
    door["again"].shutdown()


def test_a_client_that_goes_takes_its_leg_with_it(door):
    gone = threading.Event()

    def until_closed(ws):
        try:
            while True:
                ws.recv()
        except ConnectionClosed:
            gone.set()

    _, url = door["open"](until_closed)
    with connect(url, additional_headers=door["mac"]):
        pass
    assert gone.wait(10)

    # (a client that stops answering pings: test_stream_keepalive.py, whose node is a bare socket)


def test_a_client_that_stops_reading_is_dropped_within_a_ping(door):
    gone = threading.Event()

    def flood(ws):
        try:
            while True:
                ws.send("x" * (1 << 20))
        except ConnectionClosed:
            gone.set()

    python, url = door["open"](flood, MB_STREAM_PING="1")
    port = int(url.split(":")[2].split("/")[0])
    with socket.create_connection(("127.0.0.1", port)) as client:           # a bare socket: it asks, and reads nothing
        client.sendall((f"GET /v1/stream HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n"
                        "Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"
                        f"Sec-WebSocket-Version: 13\r\nAuthorization: {door['mac']['Authorization']}\r\n\r\n").encode())
        # its buffers full, the frame in hand is given a ping's time (1 s), not for ever: the leg goes with it
        assert gone.wait(15), "the Rust core kept a stream whose client takes nothing"


def bare_client(url: str, token: str) -> socket.socket:
    """A client on a bare socket: its handshake sent, and it never answers a ping (it reads nothing)."""
    port = int(url.split(":")[2].split("/")[0])
    client = socket.create_connection(("127.0.0.1", port))
    client.sendall((f"GET /v1/stream HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n"
                    "Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"
                    f"Sec-WebSocket-Version: 13\r\nAuthorization: {token}\r\n\r\n").encode())
    return client


def text_frame(text: str) -> bytes:
    """One masked text frame, as a client sends it (under 126 bytes)."""
    data, mask = text.encode(), os.urandom(4)
    return bytes([0x81, 0x80 | len(data)]) + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(data))


def test_any_frame_after_the_hello_answers_a_ping_and_nothing_before_it_does(door):
    """MB-1140: on a lossy link a node's pong waits behind what it's sending, so anything from a node that has said its
    hello keeps its stream, as the node counts anything from core. A node that sends nothing, or nothing past what
    comes before its hello, is closed when a ping goes unanswered, as before: within two pings."""
    ping = 1.0

    def run(hello: bool, sending: float) -> float:
        gone = threading.Event()

        def until_closed(ws):
            try:
                for _ in ws:
                    pass
            except ConnectionClosed:
                pass
            gone.set()

        _, url = door["open"](until_closed, MB_STREAM_PING=str(ping))
        with bare_client(url, door["mac"]["Authorization"]) as client:
            t0 = time.monotonic()
            if hello:
                client.sendall(text_frame('{"nodeHello": {"machine": {"name": "studio"}}}'))
            while time.monotonic() - t0 < sending and not gone.is_set():
                client.sendall(text_frame('{"x": 1}'))
                time.sleep(0.2)
            still_up = not gone.is_set()
            assert gone.wait(10), "a silent node was kept"
            return (time.monotonic() - t0) if still_up else -(time.monotonic() - t0)

    # past its hello, frames every 0.2 s keep it up through 4 pings it never answers; once quiet, it goes in two
    took = run(hello=True, sending=4 * ping)
    assert took > 0, "closed while the node was still sending"
    assert took < 4 * ping + 2 * ping + 1, f"kept {took:.1f} s"
    # frames with no hello before them count for nothing: closed within two pings, while still sending
    took = run(hello=False, sending=4 * ping)
    assert took < 0 and -took < 2 * ping + 1, f"{took:.1f} s"
    # a node that sends nothing after its hello: within two pings, as before
    took = run(hello=True, sending=0)
    assert took < 2 * ping + 1, f"{took:.1f} s"


def test_stopping_the_rust_core_drops_its_streams_and_doesnt_wait_for_them(door):
    python, url = door["open"](lambda ws: [None for _ in ws])
    with connect(url, additional_headers=door["mac"]) as ws:
        t0 = time.monotonic()
        python.rust.process.terminate()                                     # SIGTERM, as a deploy stops it
        python.rust.process.wait(5)
        with pytest.raises(ConnectionClosed):
            ws.recv(timeout=10)
        assert time.monotonic() - t0 < 5


def test_a_call_rust_calls_names_is_answered_here_once_python_has_welcomed(door):
    seen = []

    def python(ws):                                                         # welcomes after the hello, and keeps the rest
        for n, frame in enumerate(ws):
            seen.append(frame)
            if n == 1:
                ws.send('{"nodeWelcome":{}}')

    calls, kinds = door["data"] / "rust-calls", door["data"] / "rust-stream"
    calls.write_text('# the calls\n"~^GET /v1/me$" yes\n')
    kinds.write_text("# the kinds\nnode calls\nnode jobs\napp events\n")   # (jobs: not this build's yet)
    me = '{"call":{"id":"%d","method":"GET","path":"/v1/me"}}'
    python, url = door["open"](python, MB_RUST_CALLS=str(calls), MB_RUST_STREAM=str(kinds))
    token = door["mac"]["Authorization"]
    with connect(url, additional_headers=door["mac"]) as ws:
        ws.send(me % 1)                                                     # before the welcome: Python's, as it came
        ws.send('{"nodeHello":{}}')
        assert ws.recv(timeout=10) == '{"nodeWelcome":{}}'
        ws.send(me % 7)
        reply = json.loads(ws.recv(timeout=10))["reply"]
        assert (reply["id"], reply["status"]) == ("7", 200) and json.loads(reply["body"])["me"]["handle"] == "mac"
        # the rest is Python's: a call rust-calls doesn't name, one with a number out of bounds, any other frame
        rest = ['{"call":{"id":"8","method":"GET","path":"/v1/health"}}',
                '{"call":{"id":"9","method":"GET","path":"/v1/me","query":{"n":1e400}}}',
                '{"call":{"id":"10","method":"GET","path":"/v1/me","body":"{\\"n\\":9007199254740993}"}}',
                '{"update":{}}']
        for frame in rest:
            ws.send(frame)
        ws.send(me % 11)
        assert json.loads(ws.recv(timeout=10))["reply"]["id"] == "11"
        time.sleep(0.3)
        assert seen == [me % 1, '{"nodeHello":{}}', *rest]
        # the leg said so, for this node's stream: only what this build serves, and no app's kind
        said, at, _ = python.legs[0]["X-MB-Stream-Serves"].split(".")
        assert said == "calls"
        assert python.legs[0]["X-MB-Stream-Serves"] == serves(door["data"], token.split()[1], "node", "calls", int(at))

        # the kind moved back: the stream is closed as a restart, and comes back with every frame Python's
        kinds.write_text("")
        with pytest.raises(ConnectionClosed) as closed:
            ws.recv(timeout=10)
        assert closed.value.rcvd.code == 1012
    with connect(url, additional_headers=door["mac"]) as ws:
        assert python.legs[1]["X-MB-Stream-Serves"].split(".")[0] == ""


def test_a_node_whose_pushes_fail_is_closed_as_a_restart(door):
    """Python sends a `pushes` stream none of them, so one left open after they failed would hear of no vault, settings
    or notes change. The hello is found as Python reads it, not by how it's written."""
    def python(ws):
        for _ in ws:
            pass

    kinds = door["data"] / "rust-stream"
    kinds.write_text("node pushes\n")
    python, url = door["open"](python, MB_RUST_STREAM=str(kinds))
    with connect(url, additional_headers=door["mac"]) as ws:
        conn = db.connect(door["data"] / "board.db")
        conn.execute("UPDATE tokens SET token_hash = 'gone' WHERE name = 'mac'")   # its first read finds no token
        conn.commit()
        conn.close()
        ws.send('{ "node_hello": {"protocol": 2} }')
        with pytest.raises(ConnectionClosed) as closed:
            ws.recv(timeout=10)
        assert closed.value.rcvd.code == 1012
