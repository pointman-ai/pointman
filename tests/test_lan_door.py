"""A local board's door to the Wi-Fi (server/door.py, MB-1012): core served a second time, over TLS with its own
certificate, on this machine's network address. Served for real, as `pointman core serve --lan` does, and reached at
that address, so the client is off loopback as a phone on the Wi-Fi is."""

import base64
import hashlib
import os
import socket
import ssl
import threading
import time

import httpx
import pytest
import uvicorn
from cryptography import x509
from cryptography.hazmat.primitives import serialization
from websockets.sync.client import connect

from messageboard import cli
from messageboard.server import door, stream
from messageboard.server.app import create_app
from tests import stream_wire
from tests.test_server import make_token

HELLO = {"t": "hello", "protocol": 2, "node": "air-rs", "machine": "air", "version": "0.1.0", "kinds": ["node_ping"]}


def network_address() -> str | None:
    """This machine's address on its network (no packet is sent), or None with no network."""
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        try:
            s.connect(("10.255.255.255", 1))
            ip = s.getsockname()[0]
        except OSError:
            return None
    return None if ip.startswith("127.") or ip == "0.0.0.0" else ip


def free_port(host: str) -> int:
    with socket.socket() as s:
        s.bind((host, 0))
        return s.getsockname()[1]


def test_the_certificate_is_made_once_its_key_0600_and_its_pin_the_keys(tmp_path):
    cert, key, pin = door.certificate(tmp_path)
    assert (cert, key) == (tmp_path / "tls" / "cert.pem", tmp_path / "tls" / "key.pem")
    assert os.stat(key).st_mode & 0o777 == 0o600
    spki = x509.load_pem_x509_certificate(cert.read_bytes()).public_key().public_bytes(
        serialization.Encoding.DER, serialization.PublicFormat.SubjectPublicKeyInfo)
    assert pin == "sha256/" + base64.b64encode(hashlib.sha256(spki).digest()).decode()
    assert (tmp_path / "tls" / "pin").read_text() == pin + "\n"
    made = key.read_bytes()
    assert door.certificate(tmp_path) == (cert, key, pin) and key.read_bytes() == made      # kept across restarts


def test_a_lost_certificate_is_made_again_on_the_same_key_so_the_pin_and_every_pairing_stay(tmp_path):
    cert, key, pin = door.certificate(tmp_path)
    made = key.read_bytes()
    for broken in (None, b"not a certificate"):
        cert.unlink() if broken is None else cert.write_bytes(broken)
        assert door.certificate(tmp_path) == (cert, key, pin) and key.read_bytes() == made
        assert door.pin_of(x509.load_pem_x509_certificate(cert.read_bytes())) == pin
    key.unlink()                                       # only a lost key is a new key: a new pin
    assert door.certificate(tmp_path)[2] != pin


def test_the_door_doesnt_open_without_mb_local_board(tmp_path, monkeypatch):
    monkeypatch.delenv("MB_LOCAL_BOARD", raising=False)
    with pytest.raises(SystemExit, match="MB_LOCAL_BOARD"):
        cli.main(["core", "serve", "--host", "127.0.0.1", "--lan", "0.0.0.0:8443", "--data", str(tmp_path)])
    assert not (tmp_path / "tls").exists()


def test_the_plain_listener_stays_on_this_machine_beside_the_door(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_LOCAL_BOARD", "1")
    with pytest.raises(SystemExit, match="--host 127.0.0.1"):
        cli.main(["core", "serve", "--host", "0.0.0.0", "--lan", "0.0.0.0:8443", "--data", str(tmp_path)])


@pytest.fixture
def served(tmp_path, monkeypatch):
    """Core as `pointman core serve --lan` runs it: plain on 127.0.0.1, the door on this machine's network address."""
    ip = network_address()
    if ip is None:
        pytest.skip("no network address to open a door on")
    for k, v in (("MB_STORAGE", "local"), ("MB_STREAM", "1"), ("MB_LOCAL_BOARD", "1")):
        monkeypatch.setenv(k, v)
    plain_port, door_port = free_port("127.0.0.1"), free_port(ip)
    plain = dict(host="127.0.0.1", port=plain_port, log_level="warning", proxy_headers=True, forwarded_allow_ips="*",
                 ws_max_size=1 << 20, **stream.keepalive())
    app = create_app(tmp_path)
    servers = []
    real = uvicorn.Server

    class Kept(real):
        def __init__(self, config):
            super().__init__(config)
            servers.append(self)

    monkeypatch.setattr(uvicorn, "Server", Kept)
    thread = threading.Thread(target=door.serve, args=(app, plain, (ip, door_port), tmp_path), daemon=True)
    thread.start()
    t0 = time.monotonic()
    while len(servers) < 2 or not all(s.started for s in servers):
        assert thread.is_alive() and time.monotonic() - t0 < 60, "core didn't start"
        time.sleep(0.05)
    pin = (tmp_path / "tls" / "pin").read_text().strip()
    yield {"ip": ip, "port": door_port, "pin": pin, "plain": f"http://127.0.0.1:{plain_port}", "data": tmp_path,
           "node": make_token(tmp_path, "air", "agent"), "james": make_token(tmp_path, "james", "admin")}
    for s in servers:
        s.should_exit = True
    thread.join(10)


def no_ca() -> ssl.SSLContext:
    """A client as the apps make one: no CA and no host name (they check the pinned key instead: presented_pin)."""
    ctx = ssl.create_default_context()
    ctx.check_hostname, ctx.verify_mode = False, ssl.CERT_NONE
    return ctx


def presented_pin(ip: str, port: int) -> str:
    with socket.create_connection((ip, port), timeout=10) as raw, \
            no_ca().wrap_socket(raw, server_hostname=ip) as tls:
        return door.pin_of(x509.load_der_x509_certificate(tls.getpeercert(binary_form=True)))


def test_the_door_presents_cores_pinned_key_and_serves_the_api(served):
    assert presented_pin(served["ip"], served["port"]) == served["pin"]
    with httpx.Client(base_url=f"https://{served['ip']}:{served['port']}", verify=False, timeout=10) as wifi:
        r = wifi.get("/v1/me", headers=served["james"])
        assert r.status_code == 200 and r.json()["me"]["handle"] == "james", r.text
    with pytest.raises(httpx.TransportError):                        # never plain http
        httpx.get(f"http://{served['ip']}:{served['port']}/v1/health", timeout=5)


def test_from_the_wifi_a_forwarded_for_of_127_0_0_1_is_still_the_wifi(served):
    """The loopback checks see the connection's address: the door never reads X-Forwarded-For."""
    lie = {"X-Forwarded-For": "127.0.0.1"}
    signed = {"signed": {"device": "1A2B-3C4D-5E6F-7A8B", "payload": "{}", "signature": "AA=="}}
    with httpx.Client(base_url=f"https://{served['ip']}:{served['port']}", verify=False, timeout=10) as wifi:
        for path in ("/v1/node/pairings", "/v1/node/approvals/apr_1/approve"):
            r = wifi.post(path, headers={**served["node"], **lie}, json=signed)
            assert r.status_code == 403 and "only from this machine" in r.text, (path, r.text)
        code = wifi.post("/v1/me/pairings", headers=served["james"], json={"pairing": {"name": "x"}})
        r = wifi.post("/v1/me/apps", headers=lie, json={"pairingCode": code.json()["pairing"]["code"]})
        assert r.status_code == 403, r.text
    # the same from the machine itself is past the loopback check (and refused for its signature)
    r = httpx.post(f"{served['plain']}/v1/node/pairings", headers=served["node"], json=signed, timeout=10)
    assert r.status_code != 403 or "only from this machine" not in r.text, r.text


def test_the_stream_runs_through_the_door_as_a_real_websocket(served):
    url = f"wss://{served['ip']}:{served['port']}/v1/stream"
    with connect(url, ssl=no_ca(), additional_headers=served["node"], open_timeout=10) as ws:
        ws.send(stream_wire.text(HELLO))
        assert stream_wire.read(ws.recv(timeout=10))["t"] == "welcome"



def run_core(tmp_path, monkeypatch, lan):
    """door.serve in a thread, as `core serve --lan` runs it, with the door at `lan`: (thread, plain url, servers)."""
    for k, v in (("MB_STORAGE", "local"), ("MB_LOCAL_BOARD", "1")):
        monkeypatch.setenv(k, v)
    monkeypatch.setattr(door, "RETRY", 0.3)
    plain_port = free_port("127.0.0.1")
    plain = dict(host="127.0.0.1", port=plain_port, log_level="warning", proxy_headers=True, forwarded_allow_ips="*")
    servers = []
    real = uvicorn.Server

    class Kept(real):
        def __init__(self, config):
            super().__init__(config)
            servers.append(self)

    monkeypatch.setattr(uvicorn, "Server", Kept)
    thread = threading.Thread(target=door.serve, args=(create_app(tmp_path), plain, lan, tmp_path), daemon=True)
    thread.start()
    t0 = time.monotonic()
    while not servers or not servers[0].started:
        assert thread.is_alive() and time.monotonic() - t0 < 60, "core didn't start"
        time.sleep(0.05)
    return thread, f"http://127.0.0.1:{plain_port}", servers


def door_says(data, starts: str, within: float = 10) -> str:
    t0 = time.monotonic()
    while True:
        said = (data / "tls" / "door").read_text().strip() if (data / "tls" / "door").exists() else ""
        if said.startswith(starts):
            return said
        assert time.monotonic() - t0 < within, f"the door says {said!r}, not {starts}…"
        time.sleep(0.05)


def test_a_door_on_an_address_this_machine_lost_leaves_the_board_serving_here_and_says_why(tmp_path, monkeypatch):
    """MB-1130: the laptop's Wi-Fi address changed while the door was open. 192.0.2.1 (TEST-NET-1) is on no machine."""
    thread, here, servers = run_core(tmp_path, monkeypatch, ("192.0.2.1", 8443))
    said = door_says(tmp_path, "shut ")
    assert "isn't on 192.0.2.1 any more" in said, said
    time.sleep(1)                                                       # tried again, more than once
    assert thread.is_alive() and len(servers) == 1
    assert httpx.get(f"{here}/v1/health", timeout=10).status_code == 200
    servers[0].should_exit = True
    thread.join(10)
    assert not thread.is_alive() and not (tmp_path / "tls" / "door").exists()


def test_a_door_that_couldnt_listen_opens_once_it_can(tmp_path, monkeypatch):
    port = free_port("127.0.0.1")
    with socket.socket() as taken:
        taken.bind(("127.0.0.1", port))
        taken.listen()
        thread, here, servers = run_core(tmp_path, monkeypatch, ("127.0.0.1", port))
        assert "another program listens on" in door_says(tmp_path, "shut ")
    said = door_says(tmp_path, "open ")
    assert said == f"open https://127.0.0.1:{port} pin {(tmp_path / 'tls' / 'pin').read_text().strip()}"
    with httpx.Client(base_url=f"https://127.0.0.1:{port}", verify=False, timeout=10) as wifi:
        assert wifi.get("/v1/health").status_code == 200
    assert httpx.get(f"{here}/v1/health", timeout=10).status_code == 200
    servers[0].should_exit = True                                       # the board stopping closes the door too
    thread.join(10)
    assert not thread.is_alive()
