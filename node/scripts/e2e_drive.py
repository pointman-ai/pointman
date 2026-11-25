"""Panel Control end to end (docs/dev/agent-terminals.md; MB-386, PC5): an agent drives a shell on its
person's screen through a real local core (scripts/local_core.py) and a real Rust node, with this script as
the person's app.

- @james's post wakes @panels in a channel; @panels opens a shell on his screen (open_pane(shell=)).
- The app sees the pane in its layout and opens it as the apps do: a fresh key sealed to the machine's key,
  the open signed by a device the node pinned, with @panels let type until an hour from now.
- @panels waits for the prompt, types, waits for output, reads; each step is timed.
- James lets it only read (a sealed control): typing is refused, reading isn't. He takes it back: both are.
- Nothing typed or read is kept in core's database or audit.

Never touches the production core or any real token or key.

    cd node && cargo build --release
    PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_drive.py [--bin target/release/pointman]
"""

from __future__ import annotations

import argparse
import asyncio
import base64
import hashlib
import json
import os
import re
import secrets
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import httpx
import websockets
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parents[1]))
sys.path.insert(0, str(HERE.parents[1] / "src"))
from e2e_local_core import NODE_DIR, Core, free_port, wait_until  # noqa: E402
from tests import sealing  # noqa: E402

MACHINE = "e2ebox"
SECRET = "E2E_SECRET_WORD_7f3a"               # typed by the agent: must never be found in core's database


class Device:
    """A phone's Secure Enclave key, as the apps make and use it (terminals-signing.md)."""

    def __init__(self):
        self.sk = ec.generate_private_key(ec.SECP256R1())
        self.raw = self.sk.public_key().public_bytes(serialization.Encoding.X962,
                                                     serialization.PublicFormat.UncompressedPoint)
        h = hashlib.sha256(self.raw).hexdigest()[:16].upper()
        self.fp = "-".join(h[i:i + 4] for i in range(0, 16, 4))
        self.key = base64.b64encode(self.raw).decode()

    def sign(self, payload: dict) -> dict:
        text = json.dumps(payload, sort_keys=True, separators=(",", ":"))
        r, s = decode_dss_signature(self.sk.sign(b"pointman-sig-v1\n" + text.encode(), ec.ECDSA(hashes.SHA256())))
        return {"device": self.fp, "payload": text,
                "signature": base64.b64encode(r.to_bytes(32, "big") + s.to_bytes(32, "big")).decode()}


class Terminal:
    """The app's end of one terminal: frames sealed under its key, direction 0 up, 1 down."""

    def __init__(self, key: bytes):
        self.box, self.seq = ChaCha20Poly1305(key), 0

    def frame(self, tid: str, plain: bytes) -> dict:
        nonce = (0).to_bytes(4, "big") + self.seq.to_bytes(8, "big")
        out = {"t": "term", "id": tid, "seq": self.seq, "data": base64.b64encode(self.box.encrypt(nonce, plain, None)).decode()}
        self.seq += 1
        return out

    def control(self, tid: str, ctl: dict) -> dict:
        return self.frame(tid, b"\x01" + json.dumps(ctl).encode())

    def read(self, f: dict) -> bytes:
        nonce = (1).to_bytes(4, "big") + f["seq"].to_bytes(8, "big")
        return self.box.decrypt(nonce, base64.b64decode(f["data"]), None)


def mcp(http: httpx.Client, auth: dict, tool: str, **args) -> tuple[str, bool, float]:
    t = time.perf_counter()
    r = http.post("/mcp", json={"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}},
                  headers={**auth, "Accept": "application/json, text/event-stream", "Content-Type": "application/json",
                           "MCP-Protocol-Version": "2025-06-18"})
    ms = (time.perf_counter() - t) * 1000
    r.raise_for_status()
    res = r.json()["result"]
    return "\n".join(c.get("text", "") for c in res["content"]), bool(res.get("isError")), ms


def field(text: str, name: str) -> str:
    """A field's value in a typed tool's answer (`name: value` lines, typed/text.py), else ""."""
    found = re.search(rf"^ *{name}: (.*)$", text, re.M)
    return found.group(1) if found else ""


def check(ok: bool, what: str, detail: str = "") -> None:
    print(("PASS " if ok else "FAIL ") + what + (f"\n     {detail}" if detail and not ok else ""), flush=True)
    if not ok:
        raise SystemExit(1)


async def app_stream(url: str, token: str, inbox: asyncio.Queue, outbox: asyncio.Queue) -> None:
    async with websockets.connect(url.replace("http", "ws", 1) + "/v1/stream",
                                  additional_headers={"Authorization": f"Bearer {token}"}) as ws:
        await ws.send(json.dumps({"t": "hello", "protocol": 1, "kind": "app", "app": "e2e", "version": "2.0"}))

        async def up():
            while True:
                await ws.send(json.dumps(await outbox.get()))

        sender = asyncio.create_task(up())
        try:
            async for raw in ws:
                m = json.loads(raw)
                if m.get("t") in ("term", "term_ctl", "welcome"):
                    await inbox.put(m)
        finally:
            sender.cancel()


async def next_ctl(inbox: asyncio.Queue, op: str, seconds: float = 10) -> dict:
    deadline = time.monotonic() + seconds
    while True:
        m = await asyncio.wait_for(inbox.get(), max(0.01, deadline - time.monotonic()))
        if m.get("t") == "term_ctl" and m.get("op") == op:
            return m


async def run(binary: Path, keep: bool) -> None:
    scratch = Path(tempfile.mkdtemp(prefix="mbdrive-")).resolve()
    core = Core(scratch / "core", free_port(), scratch / "core.log",
                tokens=["mac:daemon:agent", "panels:member:agent", "james:admin:human"])
    node = None
    try:
        info = core.start()
        url = info["server"]
        tok = {k: Path(v).read_text().strip() for k, v in info["tokens"].items()}
        auth = {k: {"Authorization": f"Bearer {v}"} for k, v in tok.items()}
        http = httpx.Client(base_url=url, timeout=60)
        db = core.db()
        # James's app is his phone's (pointman token device), with a device key it registers
        db.execute("UPDATE tokens SET paired_at = %s WHERE name = 'james'", (time.time(),))
        phone = Device()
        r = http.post("/v1/me/devices", headers=auth["james"], json={"name": "e2e phone", "key": phone.key})
        check(r.status_code in (200, 201), "the phone registers its device key", r.text)

        # the node: terminals on, the phone pinned, drives taken
        home = scratch / "home"
        home.mkdir()
        (scratch / "work").mkdir()
        allow = scratch / "allow.toml"
        allow.write_text(f'terminals = ["shell"]\nquestions = false\nworkspace = "ws_1"\n[[devices]]\nname = "phone"\n'
                         f'key = "{phone.key}"\nfingerprint = "{phone.fp}"\nhandle = "james"\n')
        # the machine's vault key, made here as the node makes it on first use (base64 of 32 bytes, owner-only)
        mkey = sealing.new_key()
        (scratch / "state").mkdir()
        key_file = scratch / "state" / "secret.key"
        key_file.write_text(base64.b64encode(mkey.private_bytes(serialization.Encoding.Raw,
                            serialization.PrivateFormat.Raw, serialization.NoEncryption())).decode())
        key_file.chmod(0o600)
        machine_key = sealing.public_key(mkey)
        env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "DAILIES_", "CLAUDE"))}
        env.update(HOME=str(home), MB_NODE_LOG="info", SHELL="/bin/sh")
        node = subprocess.Popen(
            [str(binary), "run", "--server", url, "--token-file", info["tokens"]["mac"], "--name", "e2e-node",
             "--machine", MACHINE, "--kinds", "terminal.open,terminal.drive", "--socket", str(scratch / "node.sock"),
             "--key-file", str(scratch / "state" / "secret.key"), "--allow-file", str(allow), "--shell", "/bin/sh"],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=open(scratch / "node.log", "w"), env=env)
        wait_until(lambda: "connected to core" in (scratch / "node.log").read_text(), 20, "the node on the stream")

        # James asks @panels in a channel of its own, its first post; its run is going
        r = http.post("/v1/workspaces/ws_1/channels", headers=auth["james"], json={
            "name": "Show me", "blocks": [{"text": {"markdown": "@panels show me how to see what's in this folder"}}]})
        check(r.status_code == 201, "James asks @panels in a new channel", r.text)
        core.open_run("panels", int(r.json()["channel"]["lastPost"]["id"].removeprefix("post_")))

        inbox, outbox = asyncio.Queue(), asyncio.Queue()
        stream = asyncio.create_task(app_stream(url, tok["james"], inbox, outbox))
        await asyncio.wait_for(inbox.get(), 10)                         # welcome

        # 1. the agent opens a shell on his screen
        text, err, ms_open = await asyncio.to_thread(mcp, http, auth["panels"], "open_pane",
                                                     shell={"folder": str(scratch / "work")}, machine=MACHINE)
        address = field(text, "address")
        check(not err and address, f"open_pane(shell=) puts a shell on his screen ({ms_open:.0f} ms)", text)
        lay = http.get("/v1/workspaces/ws_1/layout", headers=auth["james"]).json()
        pane = lay["windows"][0]["tabs"][0]["root"]["pane"]
        check(pane["terminal"].get("driver") == "panels" and pane.get("ref"), "the pane names its driver and ref", json.dumps(pane))

        # 2. his app opens it, as the apps do
        key = os.urandom(32)
        sealed = sealing.seal_terminal_key(key, machine_key, MACHINE, "shell")
        until = int(time.time()) + 3600
        open_id = secrets.token_urlsafe(18)
        payload = {"op": "terminal.open", "ws": "ws_1", "machine": MACHINE, "ts": int(time.time()),
                   "nonce": secrets.token_hex(16), "kind": "shell", "handle": None, "folder": pane["terminal"]["folder"],
                   "open_id": open_id,
                   "sealed_key_sha256": hashlib.sha256(base64.b64decode(sealed)).hexdigest(),
                   "driver": "panels", "driver_until": until, "driver_mode": "type"}
        t0 = time.perf_counter()
        r = http.post("/v1/workspaces/ws_1/terminals", headers=auth["james"], json={
            "machine": MACHINE, "kind": "shell", "folder": pane["terminal"]["folder"], "cols": 100, "rows": 30,
            "sealed_key": sealed, "open_id": open_id, "signed": phone.sign(payload), "driver": "panels",
            "driver_until": until, "driver_mode": "type", "pane_ref": pane["ref"]})
        check(r.status_code == 201, "the app opens it, signed, with @panels let type", r.text)
        tid = r.json()["id"]
        term = Terminal(key)
        await next_ctl(inbox, "opened")
        ms_opened = (time.perf_counter() - t0) * 1000
        told = await next_ctl(inbox, "driver")
        check(told.get("handle") == "panels" and told.get("mode") == "type",
              f"the node says @panels may type (opened in {ms_opened:.0f} ms)", json.dumps(told))

        # 3. the agent drives it: prompt, a command, its output, a read
        text, err, ms = await asyncio.to_thread(mcp, http, auth["panels"], "wait_terminal", address=address,
                                                pattern=r"[$#>] *$", timeout="10s")
        check(not err and field(text, "seen") == "true", f"wait_terminal finds the prompt ({ms:.0f} ms)", text)
        sends = []
        for i in range(10):
            text, err, ms = await asyncio.to_thread(mcp, http, auth["panels"], "send_terminal", address=address,
                                                    text=f"echo {SECRET}_{i}", keys=["Enter"])
            check(not err and f"{SECRET}_{i}" in text, f"send_terminal {i} types and answers with the screen ({ms:.0f} ms)", text)
            sends.append(ms)
        text, err, ms = await asyncio.to_thread(mcp, http, auth["panels"], "send_terminal", address=address,
                                                text="sleep 1; echo DONE_$((6*7))", keys=["Enter"])
        text, err, ms_wait = await asyncio.to_thread(mcp, http, auth["panels"], "wait_terminal", address=address,
                                                     pattern=r"^DONE_42$", timeout="10s")
        check(not err and field(text, "seen") == "true", f"wait_terminal sees a slow command finish ({ms_wait:.0f} ms)",
              text)
        reads = []
        for _ in range(5):
            text, err, ms = await asyncio.to_thread(mcp, http, auth["panels"], "read_terminal", address=address, lines=20)
            reads.append(ms)
        check(not err and "DONE_42" in text, f"read_terminal reads it (median {statistics.median(reads):.0f} ms)", text)
        text, err, _ = await asyncio.to_thread(mcp, http, auth["panels"], "read_pane_layout")
        check(field(text, "driver").startswith("@panels") and field(text, "mode") == "type",
              "read_pane_layout says @panels may type there", text)

        # he watched it all: the frames down to his app carry what was typed
        seen = b""
        while not inbox.empty():
            m = inbox.get_nowait()
            if m.get("t") == "term":
                seen += term.read(m)
        check(b"DONE_42" in seen, "his app's frames showed every key and its output", repr(seen[-200:]))

        # 4. he lets it only read, then takes it back (sealed controls the node obeys)
        await outbox.put(term.control(tid, {"op": "driver", "handle": "panels", "until": until, "mode": "read"}))
        check((await next_ctl(inbox, "driver")).get("mode") == "read", "Let @panels read: the node says read only")
        text, err, _ = await asyncio.to_thread(mcp, http, auth["panels"], "send_terminal", address=address, text="ls")
        check(err and "only read" in text, "typing is refused while it may only read", text)
        text, err, _ = await asyncio.to_thread(mcp, http, auth["panels"], "read_terminal", address=address)
        check(not err, "reading still works", text)
        t0 = time.perf_counter()
        await outbox.put(term.control(tid, {"op": "driver", "handle": None}))
        check((await next_ctl(inbox, "driver")).get("handle") is None,
              f"Take back: the node says nobody may ({(time.perf_counter() - t0) * 1000:.0f} ms)")
        text, err, _ = await asyncio.to_thread(mcp, http, auth["panels"], "read_terminal", address=address)
        check(err, "after Take back, even reading is refused", text)

        # 5. core kept none of it
        found = []
        for (table,) in db.execute("SELECT table_name FROM information_schema.tables WHERE table_schema = 'public'"):
            for row in db.execute(f'SELECT * FROM "{table}"'):
                if SECRET in json.dumps([str(x) for x in row]):
                    found.append(table)
                    break
        drive_jobs = db.execute("SELECT count(*) FROM requests WHERE kind = 'terminal.drive'").fetchone()[0]
        check(not found, "what was typed isn't in any of core's tables", str(found))
        check(SECRET not in (scratch / "core.log").read_text() and SECRET not in (scratch / "node.log").read_text(),
              "nor in core's or the node's log")
        print(f"\n{drive_jobs} terminal.drive jobs, each kept as terminal, handle and op only")
        print(f"\ntimings (loopback, release node): open_pane {ms_open:.0f} ms · app open→opened {ms_opened:.0f} ms · "
              f"send median {statistics.median(sends):.0f} ms (min {min(sends):.0f}, max {max(sends):.0f}) · "
              f"read median {statistics.median(reads):.0f} ms")
        stream.cancel()
    finally:
        if node and node.poll() is None:
            node.send_signal(signal.SIGTERM)
            node.wait(5)
        core.stop() if hasattr(core, "stop") else None
        print(f"scratch: {scratch}" + ("" if keep else " (kept for its logs)"))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=str(NODE_DIR / "target/release/pointman"))
    ap.add_argument("--keep", action="store_true")
    a = ap.parse_args()
    asyncio.run(run(Path(a.bin), a.keep))


if __name__ == "__main__":
    main()
