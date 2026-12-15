"""A local board's door to the Wi-Fi (MB-1012): `pointman core serve --lan <host:port>` serves the same app a second
time, over TLS, for the phones and machines paired with it (local_pairing.py), beside the plain listener on 127.0.0.1.

- **Its certificate is core's own,** made once in `<data>/tls/` (a P-256 key, 0600) and kept across restarts. The
  apps pin its key, not a CA: the QR carries `pin`, `sha256/` and base64 of SHA-256 over the key's
  SubjectPublicKeyInfo (also in `tls/pin`), so a new certificate on the same key keeps every pairing.
- **The client's address is the connection's:** the door never reads X-Forwarded-For (`proxy_headers` off), so
  nothing on the Wi-Fi can pass for this machine in the loopback checks (on_this_machine).
- **Only on a local board** (MB_LOCAL_BOARD, which a hosted core can't set) with the plain listener on loopback.
- **Everything a device uses goes through it:** the API, the stream (a websocket) and files. Its app lifespan is the
  plain listener's: the door runs none of its own.
"""

from __future__ import annotations

import asyncio
import base64
import datetime
import errno
import hashlib
import ipaddress
import os
import socket
import time
from pathlib import Path

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import NameOID

from . import settings


class Refused(Exception):
    pass


def pin_of(cert: x509.Certificate) -> str:
    spki = cert.public_key().public_bytes(serialization.Encoding.DER, serialization.PublicFormat.SubjectPublicKeyInfo)
    return "sha256/" + base64.b64encode(hashlib.sha256(spki).digest()).decode()


def certificate(data: Path) -> tuple[Path, Path, str]:
    """Core's certificate and key and its pin: (cert, key, pin). The key is made once, and only when it's gone (a new
    key unpairs every device); a missing or unreadable certificate is made again on the same key, keeping the pin."""
    folder = Path(data) / "tls"
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    cert_path, key_path = folder / "cert.pem", folder / "key.pem"
    if key_path.exists():
        key = serialization.load_pem_private_key(key_path.read_bytes(), password=None)
    else:
        key = ec.generate_private_key(ec.SECP256R1())
        fd = os.open(key_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "wb") as f:
            f.write(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                                      serialization.NoEncryption()))
    try:
        cert = x509.load_pem_x509_certificate(cert_path.read_bytes())
        if cert.public_key() != key.public_key():
            raise ValueError("another key's")
    except (OSError, ValueError):
        name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "Pointman local board")])
        now = datetime.datetime.now(datetime.timezone.utc)
        cert = (x509.CertificateBuilder().subject_name(name).issuer_name(name).public_key(key.public_key())
                .serial_number(x509.random_serial_number()).not_valid_before(now - datetime.timedelta(days=1))
                .not_valid_after(now + datetime.timedelta(days=3650))
                .sign(key, hashes.SHA256()))
        cert_path.write_bytes(cert.public_bytes(serialization.Encoding.PEM))
    pin = pin_of(cert)
    (folder / "pin").write_text(pin + "\n")
    return cert_path, key_path, pin


def address(lan: str, host: str) -> tuple[str, int]:
    """`--lan`'s host and port, when this core may open a door: else Refused, saying why."""
    if not settings.on("LOCAL_BOARD"):
        raise Refused("--lan is a local board's door (MB_LOCAL_BOARD), never a hosted core's")
    try:
        loopback = ipaddress.ip_address(host).is_loopback
    except ValueError:
        loopback = host == "localhost"
    if not loopback:
        raise Refused(f"--lan keeps the plain listener on this machine: --host 127.0.0.1, not {host}")
    there, _, port = lan.rpartition(":")
    if not there or not port.isdigit():
        raise Refused(f"--lan <host:port>, not {lan}")
    return there.strip("[]"), int(port)


# How often a door that couldn't listen tries again (its address back once the Wi-Fi does, or its port freed).
RETRY = 10.0


def listen(lan: tuple[str, int]) -> socket.socket:
    """The door's socket, listening; OSError when this machine can't listen there."""
    sock = socket.socket(socket.AF_INET6 if ":" in lan[0] else socket.AF_INET, socket.SOCK_STREAM)
    try:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        sock.bind(lan)
        sock.listen(2048)
    except OSError:
        sock.close()
        raise
    return sock


def shut_because(lan: tuple[str, int], e: OSError) -> str:
    where = f"{lan[0]}:{lan[1]}"
    if e.errno == errno.EADDRNOTAVAIL:
        return f"this machine isn't on {lan[0]} any more (its network or address changed), so nothing listens on {where}"
    if e.errno == errno.EADDRINUSE:
        return f"another program listens on {where}"
    return f"can't listen on {where}: {e.strerror or e}"


def say(data: Path, state: str) -> None:
    """The door's state in core's log and in `<data>/tls/door` for `pointman status`: `open <url> …` or `shut <why>`."""
    print(f"door {state}", flush=True)
    (Path(data) / "tls" / "door").write_text(state + "\n")


def serve(app, plain: dict, lan: tuple[str, int], data: Path) -> None:
    """The plain listener (`plain`: uvicorn's settings as `serve` has them) and the door, until the plain listener
    stops. A door that can't listen never stops the board (MB-1130: a laptop's address changes): it says it's shut and
    why, and tries again every RETRY seconds. A door that listened and then stops (a signal) stops both, as before."""
    import uvicorn

    cert, key, pin = certificate(data)
    door = {k: v for k, v in plain.items() if k not in ("host", "port", "proxy_headers", "forwarded_allow_ips")}
    config = uvicorn.Config(app, host=lan[0], port=lan[1], proxy_headers=False, lifespan="off",
                            ssl_certfile=str(cert), ssl_keyfile=str(key), **door)
    local = uvicorn.Server(uvicorn.Config(app, **plain))
    opened: list = []

    async def the_plain():
        try:
            await local.serve()
        finally:
            for s in opened:
                s.should_exit = True

    async def the_door():
        said = None
        while not local.should_exit:
            try:
                sock = listen(lan)
            except OSError as e:
                state = f"shut {shut_because(lan, e)}"
                if state != said:
                    say(data, state)
                    said = state
                until = time.monotonic() + RETRY
                while not local.should_exit and time.monotonic() < until:
                    await asyncio.sleep(0.2)
                continue
            server = uvicorn.Server(config)
            opened.append(server)
            say(data, f"open https://{lan[0]}:{lan[1]} pin {pin}")
            try:
                await server.serve(sockets=[sock])
            finally:
                sock.close()
                local.should_exit = True
            return

    async def both():
        await asyncio.gather(the_plain(), the_door())

    try:
        asyncio.run(both())
    finally:
        (Path(data) / "tls" / "door").unlink(missing_ok=True)
