"""MB-335 end to end (docs/dev/permissions.md): a real local core (local_core.py), the real `pointman`
node and CLI, each in a throwaway HOME, so no real ~/.claude/settings.json is ever read or written.

An agent asks for a rule with the CLI; James's device (a P-256 key here, as the Secure Enclave's) signs
the approval; core sends the node permission.add; the node writes the rule. Then: `add` waiting for its
approval, unsigned and forged approvals refused, the lists read through core (and nothing else of the
file), and `remove` with its note in the thread.

    cargo build && PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_permissions.py --bin <target>/debug/pointman
"""

from __future__ import annotations

import argparse
import base64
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
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from e2e_local_core import Core, free_port, wait_until  # noqa: E402

MACHINE = "e2ebox"
FILE = "~/.claude/settings.json"
SECRET = "sk-e2e-not-for-core"


def say(ok: bool, what: str) -> None:
    print(("ok   " if ok else "FAIL ") + what, flush=True)
    if not ok:
        raise SystemExit(1)


class Phone:
    """James's device: its key, registered with core as the apps register one."""

    def __init__(self):
        self.key = ec.generate_private_key(ec.SECP256R1())
        raw = self.key.public_key().public_bytes(serialization.Encoding.X962,
                                                 serialization.PublicFormat.UncompressedPoint)
        self.b64 = base64.b64encode(raw).decode()
        h = __import__("hashlib").sha256(raw).hexdigest()[:16].upper()
        self.fp = "-".join(h[i:i + 4] for i in range(0, 16, 4))

    def sign(self, payload: dict) -> dict:
        text = json.dumps(payload, sort_keys=True, separators=(",", ":"))
        r, s = decode_dss_signature(self.key.sign(b"pointman-sig-v1\n" + text.encode(), ec.ECDSA(hashes.SHA256())))
        sig = r.to_bytes(32, "big") + s.to_bytes(32, "big")
        return {"device": self.fp, "payload": text, "signature": base64.b64encode(sig).decode()}


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True, type=Path, help="the pointman binary (node/target/debug/pointman)")
    a = ap.parse_args()
    scratch = Path(tempfile.mkdtemp(prefix="pmperm", dir="/tmp"))       # short: Postgres's socket path
    core = Core(scratch / "core", free_port(), scratch / "core.log")
    node = None
    try:
        info = core.start()
        server = info["server"]
        tok = {k: Path(v).read_text().strip() for k, v in info["tokens"].items()}
        james = {"Authorization": f"Bearer {tok['james']}"}

        # James's device, and his token marked as a device's (pairing.mark_device, as `pointman token device`)
        phone = Phone()
        with core.db() as db:
            mid = db.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
            tid = db.execute("SELECT id FROM tokens WHERE name = 'james'").fetchone()[0]
            db.execute("UPDATE tokens SET paired_at = %s WHERE id = %s", (time.time(), tid))
            db.execute("""INSERT INTO devices (member_id, token_id, name, public_key, fingerprint, created_at)
                          VALUES (%s, %s, 'e2e phone', %s, %s, %s)""", (mid, tid, phone.b64, phone.fp, time.time()))

        # the machine: agent.toml, its node's allowlist with the phone pinned, and a settings file
        home = scratch / "home"
        (home / ".config/message-board").mkdir(parents=True)
        (home / ".claude").mkdir()
        (home / ".config/message-board/agent.toml").write_text(
            f'server = "{server}"\ntoken = "{tok["localnode"]}"\nname = "{MACHINE}"\n')
        allow = home / ".config/message-board/node-allow.toml"
        allow.write_text(f'workspace = "ws_1"\n[[devices]]\nname = "e2e phone"\nkey = "{phone.b64}"\n'
                         f'fingerprint = "{phone.fp}"\nhandle = "james"\n')
        settings = home / ".claude/settings.json"
        settings.write_text(json.dumps({"model": "opus", "env": {"API_KEY": SECRET},
                                        "permissions": {"deny": ["Bash(rm:*)"]}}, indent=2))
        env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "POINTMAN_", "DAILIES_", "CLAUDE"))}
        env.update(HOME=str(home), MB_NODE_LOG="info")
        node = subprocess.Popen(
            [str(a.bin), "run", "--server", server, "--token-file", info["tokens"]["localnode"], "--name",
             f"{MACHINE}-rs", "--machine", MACHINE, "--kinds", "permission.add,permission.list", "--socket",
             str(scratch / "node.sock"), "--allow-file", str(allow), "--herdr-session", "pointman-node-e2e-off"],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=open(scratch / "node.log", "w"), env=env)

        c = httpx.Client(base_url=server, timeout=20)
        lists_url = f"/v1/workspaces/ws_1/machines/{MACHINE}/permissions"
        got = wait_until(lambda: (r := c.get(lists_url, headers=james)).status_code == 200 and r.json(), 20,
                         "the node to take permission.list")
        say(got["lists"]["permissions.deny"] == ["Bash(rm:*)"] and SECRET not in json.dumps(got),
            "core reads the node's lists, and nothing else of the file")
        general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                       if ch["name"] == "general")
        thread = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", headers=james,
                        json={"title": "Keys", "text": "@scene the Mac key"}).json()["id"]
        n = thread[4:]

        def cli(*args, token="scene", **kw):
            e = {**env, "POINTMAN_TOKEN": tok[token]} if token else env
            return subprocess.run([str(a.bin), "permissions", *args], capture_output=True, text=True, env=e, **kw)

        # an agent asks; nothing changes
        rule = "Edit(//**/ios/MessageBoard/Support/DeviceKey.swift)"
        before = settings.read_text()
        out = cli("request", "allow", rule, "--why", "the Mac key stops asking", "--thread", n)
        pid = re.search(r"perm_\d+", out.stdout)
        say(out.returncode == 0 and pid is not None and settings.read_text() == before,
            f"pointman permissions request posts the card ({out.stdout.strip() or out.stderr.strip()})")
        pid = pid.group(0)
        perm = c.get(f"/v1/workspaces/ws_1/permissions/{pid}", headers=james).json()
        say(perm["state"] == "open" and perm["machine"] == MACHINE and perm["list"] == "permissions.allow"
            and perm["asked_by"] == "scene", "the card names the rule, list, machine and who asked")

        def payload(p, **over):
            return {"op": "permission.add", "ws": "ws_1", "machine": MACHINE, "ts": int(time.time()),
                    "nonce": secrets.token_hex(16), "request": p["id"], "rule": p["rule"], "list": p["list"],
                    "file": FILE, **over}

        approve = f"/v1/workspaces/ws_1/permissions/{pid}/approve"
        say(c.post(approve, headers=james, json={}).status_code == 422, "an approval without a signature is refused")
        forged = phone.sign(payload(perm, rule="Bash"))
        say(c.post(approve, headers=james, json={"signed": forged}).status_code == 400,
            "a signature over another rule is refused")
        say(c.post(approve, headers={"Authorization": f"Bearer {tok['scene']}"},
                   json={"signed": phone.sign(payload(perm))}).status_code == 403, "an agent can't approve")
        r = c.post(approve, headers=james, json={"signed": phone.sign(payload(perm))})
        say(r.status_code == 200 and r.json()["state"] in ("approved", "added"), f"James approves ({r.status_code})")
        done = wait_until(lambda: (p := c.get(f"/v1/workspaces/ws_1/permissions/{pid}", headers=james).json())
                          ["state"] in ("added", "failed") and p, 15, "the node to add it")
        s = json.loads(settings.read_text())
        say(done["state"] == "added" and s["permissions"]["allow"] == [rule]
            and s["permissions"]["deny"] == ["Bash(rm:*)"] and s["env"]["API_KEY"] == SECRET and s["model"] == "opus",
            f"the node added it, keeping the rest of the file ({done['result']})")
        posts = c.get(f"/v1/workspaces/ws_1/threads/{thread}/posts", headers=james).json()
        posts = posts.get("items", posts) if isinstance(posts, dict) else posts
        say(any("scene" in (p.get("mentions") or []) and "added" in p.get("text", "") for p in posts),
            "a reply in the thread tells the agent")

        # `add`: asks, and waits until it's in
        deny = "Bash(curl:*)"
        waiting = subprocess.Popen([str(a.bin), "permissions", "add", "deny", deny, "--why", "no curl", "--thread", n,
                                    "--wait", "60"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                                   env={**env, "POINTMAN_TOKEN": tok["scene"]})
        with core.db() as db:
            second = wait_until(lambda: db.execute("SELECT id FROM permission_requests WHERE rule = %s",
                                                   (deny,)).fetchone(), 15, "the second card")[0]
        p2 = c.get(f"/v1/workspaces/ws_1/permissions/perm_{second}", headers=james).json()
        c.post(f"/v1/workspaces/ws_1/permissions/perm_{second}/approve", headers=james,
               json={"signed": phone.sign(payload(p2))})
        out, err = waiting.communicate(timeout=60)
        say(waiting.returncode == 0 and deny in json.loads(settings.read_text())["permissions"]["deny"],
            f"pointman permissions add waits until it's in ({out.strip().splitlines()[-1] if out.strip() else err})")

        # the lists through core, from the CLI as James
        out = cli("list", "--machine", MACHINE, token="james")
        say(out.returncode == 0 and rule in out.stdout and deny in out.stdout and SECRET not in out.stdout,
            "pointman permissions list --machine reads them through core")

        # remove: out of allow, never out of deny, and a note in the thread
        out = cli("remove", "deny", deny, token=None)
        say(out.returncode != 0 and deny in settings.read_text(), "remove refuses to take a deny rule out")
        out = cli("remove", "allow", rule, "--thread", n, token=None)
        s = json.loads(settings.read_text())
        say(out.returncode == 0 and s["permissions"]["allow"] == [], f"remove takes it out of allow ({out.stderr.strip()})")
        posts = c.get(f"/v1/workspaces/ws_1/threads/{thread}/posts", headers=james).json()
        posts = posts.get("items", posts) if isinstance(posts, dict) else posts
        say(any("is out of permissions.allow" in p.get("text", "") for p in posts), "remove says so in the thread")
        # the node logs beside its socket, the CLI in ~/.local/state/message-board (the same folder on a machine)
        added = (scratch / "permissions.log").read_text()
        removed = (home / ".local/state/message-board/permissions.log").read_text()
        say(added.count('"op":"permission.add"') == 2 and '"op":"permission.remove"' in removed, "each change is logged")
        say(SECRET not in (scratch / "node.log").read_text(), "the node's log has nothing from the file")
        print("all passed")
    finally:
        if node and node.poll() is None:
            node.send_signal(signal.SIGTERM)
            node.wait(5)
        core.stop()
        subprocess.run(["pkill", "-f", f"{scratch.resolve()}/core/postgres"], check=False)   # /tmp is /private/tmp


if __name__ == "__main__":
    main()
