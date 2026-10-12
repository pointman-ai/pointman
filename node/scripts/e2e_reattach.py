"""Coming back to a shell, end to end (docs/dev/terminals.md, "Coming back to a shell"; James, thread 6653
[7831]): a real local core (scripts/local_core.py) and a real Rust node, with this script as James's app.

- His app opens a shell, signed as the apps open them, and runs a command in it.
- It leaves: its stream closes, for longer than the 30 s an agent's session would wait. The shell stays.
- It comes back: the welcome says core keeps shells, the list has the shell, and `reattach` brings `resumed`
  with `screen`. The screen then comes whole under the next epoch's key, scrollback first.
- It's the same shell: the same process as before. A frame for a terminal core doesn't hold is answered
  `gone`, and closing it from the list ends it.

Never touches the production core or any real token or key.

    cd node && cargo build
    PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_reattach.py [--bin target/debug/pointman] [--away 35]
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
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import httpx
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parents[1]))
sys.path.insert(0, str(HERE.parents[1] / "src"))
from e2e_drive import Device, Terminal, app_stream, check, next_ctl  # noqa: E402
from e2e_local_core import NODE_DIR, Core, free_port, wait_until  # noqa: E402
from tests import sealing  # noqa: E402

MACHINE = "e2ebox"


def keys(term: Terminal, tid: str, typed: bytes) -> dict:
    """Typing, in a signed terminal's frame: the keys after a 0x00 tag (0x01 is a sealed control)."""
    return term.frame(tid, b"\x00" + typed)


def epoch_key(key: bytes, epoch: int) -> bytes:
    """An epoch's key, as the node and the apps derive it (docs/dev/terminals.md, Resume)."""
    info = b"pointman-term-epoch-v1" + epoch.to_bytes(4, "big")
    return HKDF(algorithm=hashes.SHA256(), length=32, salt=None, info=info).derive(key)


async def output_until(inbox: asyncio.Queue, term: Terminal, want: re.Pattern, seconds: float = 60) -> str:
    """The terminal's output, opened with its key, until `want` is in it."""
    seen, deadline = b"", time.monotonic() + seconds
    while not want.search(seen.decode(errors="replace")):
        m = await asyncio.wait_for(inbox.get(), max(0.01, deadline - time.monotonic()))
        if m.get("t") == "term":
            seen += term.read(m)
    return seen.decode(errors="replace")


async def run(binary: Path, away: float) -> None:
    scratch = Path(tempfile.mkdtemp(prefix="mbreattach-")).resolve()
    core = Core(scratch / "core", free_port(), scratch / "core.log", tokens=["mac:daemon:agent", "james:admin:human"])
    node = None
    try:
        info = core.start()
        url = info["server"]
        tok = {k: Path(v).read_text().strip() for k, v in info["tokens"].items()}
        auth = {k: {"Authorization": f"Bearer {v}"} for k, v in tok.items()}
        http = httpx.Client(base_url=url, timeout=60)
        core.db().execute("UPDATE tokens SET paired_at = %s WHERE name = 'james'", (time.time(),))
        phone = Device()
        r = http.post("/v1/me/devices", headers=auth["james"], json={"name": "e2e phone", "key": phone.key, "kind": "mobile"})
        check(r.status_code in (200, 201), "the phone registers its device key", r.text)

        # the node: shells on, the phone pinned
        (scratch / "home").mkdir()
        (scratch / "work").mkdir()
        allow = scratch / "allow.toml"
        allow.write_text(f'terminals = ["shell"]\nquestions = false\nworkspace = "ws_1"\n[[devices]]\nname = "phone"\n'
                         f'key = "{phone.key}"\nfingerprint = "{phone.fp}"\nhandle = "james"\n')
        mkey = sealing.new_key()
        (scratch / "state").mkdir()
        key_file = scratch / "state" / "secret.key"
        key_file.write_text(base64.b64encode(mkey.private_bytes(serialization.Encoding.Raw,
                            serialization.PrivateFormat.Raw, serialization.NoEncryption())).decode())
        key_file.chmod(0o600)
        env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "DAILIES_", "CLAUDE"))}
        env.update(HOME=str(scratch / "home"), MB_NODE_LOG="info", SHELL="/bin/sh", XDG_CONFIG_HOME=str(scratch / "xdg"))
        node = subprocess.Popen(
            [str(binary), "run", "--server", url, "--token-file", info["tokens"]["mac"], "--name", "e2e-node",
             "--machine", MACHINE, "--kinds", "terminal.open", "--socket", str(scratch / "node.sock"),
             "--key-file", str(key_file), "--allow-file", str(allow), "--shell", "/bin/sh",
             "--herdr-session", "pointman-node-e2e-off", "--iroh", "off"],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=open(scratch / "node.log", "w"), env=env)
        wait_until(lambda: "connected to core" in (scratch / "node.log").read_text(), 20, "the node on the stream")

        # 1. his app opens a shell and runs something in it
        inbox, outbox = asyncio.Queue(), asyncio.Queue()
        stream = asyncio.create_task(app_stream(url, tok["james"], inbox, outbox))
        welcome = await asyncio.wait_for(inbox.get(), 10)
        check(welcome.get("keeps_shells") is True, "core's welcome says it keeps shells", json.dumps(welcome))
        key = os.urandom(32)
        sealed = sealing.seal_terminal_key(key, sealing.public_key(mkey), MACHINE, "shell")
        open_id = secrets.token_urlsafe(18)
        folder = str(scratch / "work")
        payload = {"op": "terminal.open", "ws": "ws_1", "machine": MACHINE, "ts": int(time.time()),
                   "nonce": secrets.token_hex(16), "kind": "shell", "handle": None, "folder": folder,
                   "open_id": open_id, "thread": None,
                   "sealed_key_sha256": hashlib.sha256(base64.b64decode(sealed)).hexdigest()}
        r = http.post("/v1/workspaces/ws_1/terminals", headers=auth["james"], json={
            "machine": MACHINE, "kind": "shell", "folder": folder, "cols": 100, "rows": 30, "sealed_key": sealed,
            "open_id": open_id, "signed": phone.sign(payload)})
        check(r.status_code == 201, "his app opens a shell, signed", r.text)
        tid = r.json()["id"]
        await next_ctl(inbox, "opened")
        term = Terminal(key)
        await outbox.put(keys(term, tid, b"echo PID_$$; for i in $(seq 1 60); do echo row$i; done; echo READY_$((6*7))\n"))
        out = await output_until(inbox, term, re.compile(r"READY_42"))
        pid = re.search(r"PID_(\d+)", out).group(1)
        check(True, f"it runs a command: the shell is process {pid}")

        # 2. the app leaves for longer than a session's 30 s
        stream.cancel()
        t0 = time.monotonic()
        await asyncio.sleep(away)
        r = http.get("/v1/workspaces/ws_1/terminals", params={"open": 1}, headers=auth["james"])
        listed = [t["id"] for t in r.json()] if r.status_code == 200 else r.text
        check(tid in listed, f"after {time.monotonic() - t0:.0f} s away, core still lists the shell", str(listed))

        # 3. it comes back and reattaches: resumed with the screen, then the screen whole under epoch 1's key
        inbox, outbox = asyncio.Queue(), asyncio.Queue()
        stream = asyncio.create_task(app_stream(url, tok["james"], inbox, outbox))
        welcome = await asyncio.wait_for(inbox.get(), 10)
        t0 = time.perf_counter()
        await outbox.put({"t": "term_ctl", "id": tid, "op": "reattach"})
        resumed = await next_ctl(inbox, "resumed")
        check(resumed.get("epoch") == 1 and resumed.get("screen") is True,
              f"reattach: resumed in epoch 1 with its screen ({(time.perf_counter() - t0) * 1000:.0f} ms)", json.dumps(resumed))
        term = Terminal(epoch_key(key, 1))
        drawn = await output_until(inbox, term, re.compile(r"READY_42"))
        # 60 rows on a 30-row screen: PID_ is in the scrollback by now
        check(f"PID_{pid}" in drawn, f"the screen comes whole, scrollback too ({(time.perf_counter() - t0) * 1000:.0f} ms, {len(drawn)} bytes)",
              repr(drawn[:300]))

        # 4. the same shell
        await outbox.put(keys(term, tid, b"echo AGAIN_$$\n"))
        again = await output_until(inbox, term, re.compile(r"AGAIN_\d+"))
        now = re.search(r"AGAIN_(\d+)", again).group(1)
        check(now == pid, f"the same shell: process {now}, as before", again[-200:])

        # 5. a terminal core doesn't hold says so; closing it from the list ends it
        await outbox.put({"t": "term", "id": "term_999999", "seq": 0, "data": "AAAA"})
        gone = await next_ctl(inbox, "closed")
        check(gone.get("id") == "term_999999" and gone.get("reason") == "gone", "an unknown terminal is answered gone",
              json.dumps(gone))
        r = http.delete(f"/v1/workspaces/ws_1/terminals/{tid}", headers=auth["james"])
        check(r.status_code == 204, "closing it from the list", r.text)
        closed = await next_ctl(inbox, "closed")
        check(closed.get("id") == tid, f"it closes: {closed.get('reason')}", json.dumps(closed))
        stream.cancel()
    finally:
        if node and node.poll() is None:
            node.send_signal(signal.SIGTERM)
            node.wait(5)
        core.stop() if hasattr(core, "stop") else None
        print(f"scratch: {scratch}")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=str(NODE_DIR / "target/debug/pointman"))
    ap.add_argument("--away", type=float, default=35.0, help="seconds the app stays away (a session would close at 30)")
    a = ap.parse_args()
    asyncio.run(run(Path(a.bin), a.away))


if __name__ == "__main__":
    main()
