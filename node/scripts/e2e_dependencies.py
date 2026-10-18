"""AP4 (MB-402) end to end: extension dependencies, against a real local core (scripts/local_core.py) and the real
`pointman` node and CLI.

- The catalogue has the loupe profile, which needs opendesign (required) and figma (optional), and both behaviours.
- `pointman add loupe`: core's install answers with the needs. The CLI follows the dependency's job to the node,
  which installs it, and prints "Also added …" and the optional one; node health has it within seconds. A second
  add says only the optional one.
- opendesign turned off (`pointman remove`): `pointman spawn ux3 loupe`, its command allowed on James's device (a
  key of the test's, pinned by the node), waits on a setup card. The CLI says once who has it and exits 0; the card
  is in `GET …/approvals` and the spawn card says `setup`.
- Allow, signed: core installs opendesign on the machine, node health has it within seconds, and the spawn goes.
- A spawn from loupe now goes at once. Its agent's wake carries `missing` (figma), and the run's prompt has the
  line saying how to ask for it, after the persona and before the behaviours.
- A spawn from lens, which the machine hasn't got: the card installs lens first, then penpot, one job each, and the
  spawn goes once node health has both.

Never touches the production core, this machine's node, its services or its Keychain: a scratch home, the node's
own socket, and a stand-in claude.

    cd node && cargo build
    PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_dependencies.py --bin target/debug/pointman
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import secrets
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import httpx

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from e2e_local_core import Core, free_port, wait_until  # noqa: E402

MACHINE = "studio"
# a stand-in `claude -p`: notes what it's told, and ends its turn at once
STANDIN = """#!/bin/sh
printf '%s\\n' "$@" > "$(dirname "$0")/args-$$"
while IFS= read -r line; do
  printf '%s\\n' "$line" >> "$(dirname "$0")/input"
  echo '{"type":"result","is_error":false,"result":"Done.","total_cost_usd":0}'
done
"""
failed = 0


def say(ok: bool, what: str) -> None:
    global failed
    print(("ok   " if ok else "FAIL ") + what, flush=True)
    failed += not ok


class Phone:
    """James's device: a P-256 key whose signatures core checks, as the apps' Secure Enclave key (and depcore's
    tests') makes them."""

    def __init__(self):
        from cryptography.hazmat.primitives import serialization
        from cryptography.hazmat.primitives.asymmetric import ec

        self.key = ec.generate_private_key(ec.SECP256R1())
        raw = self.key.public_key().public_bytes(serialization.Encoding.X962,
                                                 serialization.PublicFormat.UncompressedPoint)
        self.b64, self.fp = base64.b64encode(raw).decode(), ""

    def sign(self, **fields) -> dict:
        from cryptography.hazmat.primitives import hashes
        from cryptography.hazmat.primitives.asymmetric import ec
        from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature

        fields = {"ts": int(time.time()), "nonce": secrets.token_hex(16), **fields}
        text = json.dumps(fields, sort_keys=True, separators=(",", ":"))
        r, s = decode_dss_signature(self.key.sign(b"pointman-sig-v1\n" + text.encode(), ec.ECDSA(hashes.SHA256())))
        return {"device": self.fp, "payload": text,
                "signature": base64.b64encode(r.to_bytes(32, "big") + s.to_bytes(32, "big")).decode()}


def extension(root: Path, ext_id: str, toml: str, files: dict[str, str]) -> None:
    (root / ext_id).mkdir(parents=True)
    (root / ext_id / "extension.toml").write_text(toml, encoding="utf-8")
    for name, text in files.items():
        (root / ext_id / name).write_text(text, encoding="utf-8")


def behaviour(root: Path, ext_id: str, name: str, version: str) -> None:
    extension(root, ext_id,
              f'[extension]\nid = "{ext_id}"\nname = "{name}"\nversion = "{version}"\npublisher = "pointman-ai"\n'
              f'summary = "{name}, for the e2e."\n\n[behavior]\nskill = "SKILL.md"\nclients = ["claude"]\n',
              {"SKILL.md": f"---\nname: {ext_id}\n---\n\n{name}'s guidance.\n"})


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True, type=Path, help="the pointman binary (node/target/debug/pointman)")
    ap.add_argument("--keep", action="store_true", help="leave the scratch folder")
    a = ap.parse_args()
    binary = a.bin.resolve()
    scratch = Path(tempfile.mkdtemp(prefix="pmap4", dir="/tmp"))       # short: Postgres's socket path
    exts = scratch / "exts"
    behaviour(exts, "opendesign", "Open Design", "0.2.0")
    behaviour(exts, "figma", "Figma", "0.1.0")
    extension(exts, "loupe",
              '[extension]\nid = "loupe"\nname = "Loupe"\nversion = "0.3.0"\npublisher = "pointman-ai"\n'
              'summary = "A designer."\n\n[agent]\npersona = "AGENT.md"\nclients = ["claude"]\n'
              'description = "Designs things."\nresident = false\n\n'
              '[dependencies]\nopendesign = { version = ">=0.1,<1", why = "makes the designs" }\n'
              'figma = { optional = true, why = "reads your files" }\n',
              {"AGENT.md": "---\nname: loupe\n---\n\n# Loupe\n\nYou design.\n"})
    behaviour(exts, "penpot", "Penpot", "0.1.0")
    extension(exts, "lens",
              '[extension]\nid = "lens"\nname = "Lens"\nversion = "0.1.0"\npublisher = "pointman-ai"\n'
              'summary = "A reviewer."\n\n[agent]\npersona = "AGENT.md"\nclients = ["claude"]\n'
              'description = "Reviews things."\nresident = false\n\n'
              '[dependencies]\npenpot = { why = "draws the mockups" }\n',
              {"AGENT.md": "# Lens\n\nYou review.\n"})
    # core wakes agents itself (waking.py; local_core.py leaves POINTMAN_ settings, dropping MB_ ones)
    os.environ["POINTMAN_CORE_WAKES"] = "1"
    core = Core(scratch / "core", free_port(), scratch / "core.log", extensions=exts)
    node = None
    try:
        info = core.start()
        server = info["server"]
        tok = {k: Path(v).read_text().strip() for k, v in info["tokens"].items()}
        # the node's token as a node's, and James's as an app's (commands/run is an app's), as pairing marks them
        with core.db() as db:
            db.execute("UPDATE tokens SET kind = 'node' WHERE name = 'localnode'")
            db.execute("UPDATE tokens SET kind = 'app', paired_at = %s WHERE name = 'james'", (time.time(),))
        james = {"Authorization": f"Bearer {tok['james']}"}
        c = httpx.Client(base_url=server, timeout=30)
        # James's device, which signs his approvals; the node pins it (its allowlist's [[devices]], in its heartbeat)
        phone = Phone()
        r = c.post("/v1/me/devices", headers=james, json={"name": "e2e phone", "key": phone.b64, "kind": "mobile"})
        r.raise_for_status()
        phone.fp = r.json()["fingerprint"]

        home = scratch / "home"
        (home / ".config/pointman").mkdir(parents=True)
        (home / "bin").mkdir()
        claude = home / "bin/claude"
        claude.write_text(STANDIN)
        claude.chmod(0o755)
        (home / ".claude.json").write_text("{}")
        (home / ".config/pointman/agent.toml").write_text(
            f'server = "{server}"\ntoken = "{tok["localnode"]}"\nname = "{MACHINE}"\n'
            f'extensions_dir = "{home / "installed"}"\n')
        allow = home / ".config/pointman/node-allow.toml"
        allow.write_text(f'workspace = "ws_1"\n[[devices]]\nname = "e2e phone"\nkey = "{phone.b64}"\n'
                         f'fingerprint = "{phone.fp}"\nhandle = "james"\n')
        sock = home / ".local/state/message-board/node.sock"      # where the CLI asks it to ask James's device
        sock.parent.mkdir(parents=True)
        env = {k: v for k, v in os.environ.items()
               if not k.startswith(("MB_", "POINTMAN_", "DAILIES_", "CLAUDE", "XDG_"))}
        env.update(HOME=str(home), MB_NODE_LOG="info", PATH=f"{home / 'bin'}:/usr/bin:/bin")
        kinds = ("extension.install,extension.remove,spawn,despawn,agent.profile,agent.wake,agent.prompt,"
                 "agent.stop,agent.run,health.check,health.fix")
        node = subprocess.Popen(
            [str(binary), "run", "--server", server, "--token-file", info["tokens"]["localnode"], "--name", MACHINE,
             "--machine", MACHINE, "--kinds", kinds, "--extensions", "--reports", "--socket",
             str(sock), "--allow-file", str(allow), "--claude-bin", str(claude)],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=open(scratch / "node.log", "w"), env=env)
        wait_until(lambda: any(n.get("machine") == MACHINE and n.get("online")
                               for n in c.get("/v1/workspaces/ws_1/nodes", headers=james).json()), 30,
                   "the node to be online")

        def health() -> dict:
            """The machine's last report as core keeps it, every part (what dependencies.py reads)."""
            with core.db() as db:
                row = db.execute("SELECT parts FROM node_health WHERE machine = %s", (MACHINE,)).fetchone()
            return {p["id"]: p for p in json.loads(row[0])} if row else {}

        node_part = wait_until(lambda: health().get("node"), 60, "the node's first health report")
        say(node_part.get("platform") in ("macos-arm64", "macos-x86_64", "linux-x86_64", "linux-arm64"),
            f"core keeps the `node` part's platform, which it checks platforms against ({node_part.get('platform')})")

        def run(text: str) -> dict:
            # a machine /spawn can name: one whose sessions core has seen (spawning.machines). This node has no Claude
            # Code sessions, and its report of them clears the machine's, so one is put back just before
            with core.db() as db:
                db.execute("INSERT INTO machine_sessions (machine, session_id, seen_at) VALUES (%s, 'e2e', %s) "
                           "ON CONFLICT (machine, session_id) DO UPDATE SET seen_at = EXCLUDED.seen_at",
                           (MACHINE, time.time()))
            r = c.post("/v1/workspaces/ws_1/commands/run", headers=james, json={"text": text})
            return r.json() if r.status_code == 200 else {"status": r.status_code, "body": r.text}

        def checked_in() -> None:
            """A machine /spawn can name: one whose sessions core has seen (spawning.machines). This node has no
            Claude Code sessions, and its report of them clears the machine's, so one is put back before a spawn."""
            with core.db() as db:
                db.execute("INSERT INTO machine_sessions (machine, session_id, seen_at) VALUES (%s, 'e2e', %s) "
                           "ON CONFLICT (machine, session_id) DO UPDATE SET seen_at = EXCLUDED.seen_at",
                           (MACHINE, time.time()))

        def run(text: str) -> dict:
            checked_in()
            r = c.post("/v1/workspaces/ws_1/commands/run", headers=james, json={"text": text})
            return r.json() if r.status_code == 200 else {"status": r.status_code, "body": r.text}

        def cli(*args: str) -> subprocess.CompletedProcess:
            return subprocess.run([str(binary), *args], capture_output=True, text=True, env=env, timeout=180)

        def pending(kind: str) -> list[dict]:
            got = c.get("/v1/workspaces/ws_1/approvals", params={"state": "pending"}, headers=james).json()
            return [x for x in got["items"] if x.get("kind", "command") == kind]

        def allow_card(card: dict) -> httpx.Response:
            """Allow, signed on James's device, as the apps (and depcore's tests) sign one."""
            fields = {"op": "approval", "id": card["id"], "request_sha256": card["request_sha256"], "ws": "ws_1",
                      "machine": card["machine"]}
            return c.post(f"/v1/workspaces/ws_1/approvals/{card['id']}/approve", headers=james,
                          json={"signed": phone.sign(**fields)})

        def spawn_card(handle: str) -> dict:
            with core.db() as db:
                rows = db.execute("SELECT meta FROM messages WHERE kind = 'spawn' ORDER BY id DESC").fetchall()
            cards = [json.loads(r[0])["spawn"] for r in rows if r[0]]
            return next((s for s in cards if s.get("handle") == handle), {})

        # 1. pointman add loupe: core's needs, the dependency's job followed to this node, which installs it
        out = cli("add", "loupe")
        print("     pointman add loupe →", json.dumps(out.stdout), json.dumps(out.stderr[-300:]), flush=True)
        say(out.returncode == 0, f"pointman add loupe exits 0 ({out.returncode})")
        say(f"Also added on {MACHINE}: Open Design, which Loupe needs (makes the designs)" in out.stdout,
            "it says the required dependency went in too, and where")
        say(f"Optional, not installed on {MACHINE}: Figma (reads your files): pointman add figma" in out.stdout,
            "it says the optional one isn't installed, and how to add it")
        installed = home / "installed"
        say((installed / "opendesign/0.2.0/extension.toml").exists(), "the node installed opendesign 0.2.0")
        t = time.monotonic()
        part = wait_until(lambda: (p := health().get("extension/opendesign")) and p.get("version") and p, 60,
                          "opendesign in node health")
        say(part["version"] == "0.2.0" and part["state"] == "ok",
            f"node health has its version, {time.monotonic() - t:.0f} s after the add ({part})")
        out = cli("add", "loupe")
        say(out.returncode == 0 and "Also added" not in out.stdout and "Optional, not installed" in out.stdout,
            f"added again: only the optional one is said ({json.dumps(out.stdout)})")

        # 2. opendesign turned off here: the profile is installed, its required dependency isn't in place
        out = cli("remove", "opendesign", "--nodes", MACHINE)
        t = time.monotonic()
        wait_until(lambda: health().get("extension/opendesign", {}).get("state") == "stopped", 60,
                   "opendesign stopped in node health")
        say(out.returncode == 0, f"turned off, and node health says so {time.monotonic() - t:.0f} s later")

        # 3. pointman spawn ux3 loupe, as James (his device approves the command): it waits on a setup card
        checked_in()
        spawn = subprocess.Popen([str(binary), "spawn", "ux3", "loupe", MACHINE, "--no-open"], env=env, text=True,
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        command = wait_until(lambda: (got := pending("command")) and got[0], 60, "pointman spawn's card")
        say(allow_card(command).status_code == 200, f"James allows `{command.get('command')}` on his device")
        out, err = spawn.communicate(timeout=120)
        print("     pointman spawn ux3 loupe →", json.dumps(out), json.dumps(err[-300:]), flush=True)
        say(spawn.returncode == 0, f"pointman spawn exits 0 while the setup card waits ({spawn.returncode})")
        say(out.count("@james") == 1 and "First, its setup waits for @james to approve it: install opendesign" in out,
            "it says once who has the card, and what Allow does")
        setup = wait_until(lambda: (got := pending("setup")) and got[0], 10, "the setup card")
        need = next((n for n in setup["setup"]["needs"] if n["id"] == "opendesign"), {})
        say(setup["setup"]["agent"] == "ux3" and setup["setup"]["profile"] == "loupe" and need.get("required")
            and need.get("state") == "missing", f"GET …/approvals has the setup card: {json.dumps(setup['setup'])[:300]}")
        say(spawn_card("ux3").get("status") == "setup", f"the spawn card says setup ({spawn_card('ux3')})")

        # 4. Allow: core installs opendesign on studio, and the spawn goes once node health shows it
        r = allow_card(setup)
        calls = [(x["method"], x["path"], x["status"]) for x in r.json().get("calls", [])]
        say(r.status_code == 200 and r.json().get("state") == "done", f"the setup card's calls ran: {calls}")
        t = time.monotonic()
        wait_until(lambda: (home / ".config/pointman/agents/ux3.token").exists(), 90, "the node to set up @ux3")
        took = time.monotonic() - t
        say(health().get("extension/opendesign", {}).get("state") == "ok" and took < 30,
            f"opendesign is back on, node health has it, and @ux3 is spawned {took:.0f} s after Allow")
        say(wait_until(lambda: spawn_card("ux3").get("status") == "ready", 30, "the spawn card ready"),
            "the spawn card says ready")

        # 5. a spawn from loupe with what it needs in place goes at once; its wake carries `missing`, in the prompt
        got = run(f"/spawn ux2 {MACHINE} --profile loupe")
        say(got.get("setup") is None and "Spawning" in got.get("reply", ""),
            f"nothing to set up now: the spawn goes ({json.dumps(got)[:160]})")
        wait_until(lambda: (home / ".config/pointman/agents/ux2.token").exists(), 60, "the node to set up @ux2")
        general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                       if ch["name"] == "general")
        c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", headers=james,
               json={"title": "Designs", "text": "@ux2 draw the settings page"}).raise_for_status()
        said = wait_until(lambda: (home / "bin/input").exists() and (home / "bin/input").read_text(), 90,
                          "@ux2's run")
        prompt = json.loads(said.splitlines()[-1])["message"]["content"]
        line = ("(Optional extensions your profile has that aren't set up for you: figma (reads your files): ask an "
                f"owner to run `pointman add figma --nodes {MACHINE}`.)")
        say(line in prompt, "the run's prompt says how to ask for the optional dependency")
        at = lambda s: prompt.find(s)  # noqa: E731
        say(0 <= at("You design.") < at(line) < at("Open Design's guidance."),
            "after the persona, before the behaviours")

        # 6. a spawn from a profile the machine hasn't got: the card installs the profile first, then what it needs
        got = run(f"/spawn ux4 lens {MACHINE}")
        say("install lens" in got.get("reply", "") and "penpot" in got.get("reply", ""),
            f"a spawn from lens, which studio hasn't got: {json.dumps(got.get('reply', got))[-120:]}")
        card = next((x for x in pending("setup") if x["setup"]["agent"] == "ux4"), {})
        ids = [n["id"] for n in card.get("setup", {}).get("needs", []) if n.get("required")]
        say(ids[:2] == ["lens", "penpot"], f"its setup card lists lens, then penpot ({ids})")
        r = allow_card(card)
        calls = [(x["method"], x["path"], x["status"]) for x in r.json().get("calls", [])]
        say(calls[:2] == [("POST", "/v1/workspaces/ws_1/extensions/lens/install", 202),
                          ("POST", "/v1/workspaces/ws_1/extensions/penpot/install", 202)],
            f"Allow installs the profile first, then its dependency: {calls}")
        t = time.monotonic()
        wait_until(lambda: (home / ".config/pointman/agents/ux4.token").exists(), 90, "the node to set up @ux4")
        took = time.monotonic() - t
        have = health()
        say(all(have.get(f"extension/{i}", {}).get("state") == "ok" for i in ("lens", "penpot")) and took < 30,
            f"node health has lens and penpot, and @ux4 is spawned {took:.0f} s after Allow")
        say(wait_until(lambda: spawn_card("ux4").get("status") == "ready", 30, "@ux4's spawn card ready"),
            "its spawn card says ready")
        with core.db() as db:
            jobs = db.execute("SELECT params FROM requests WHERE kind = 'extension.install' AND machine = %s",
                              (MACHINE,)).fetchall()
        sent = [json.loads(j[0]).get("id") for j in jobs]
        say(sent.count("lens") == 1 and sent.count("penpot") == 1, f"one install job each ({sent})")
        if failed:
            print(json.dumps(prompt), flush=True)
    finally:
        if node and node.poll() is None:
            node.terminate()
            try:
                node.wait(10)
            except subprocess.TimeoutExpired:
                node.kill()
        core.stop()
        # what's left of the run: the node keeps an agent's run going past its own end (run-keep), and core's
        # Postgres stays up once this script has asked it for a connection (core.db)
        subprocess.run(["pkill", "-f", scratch.name], capture_output=True)
        if failed or a.keep:
            print(f"     logs: {scratch}/core.log, {scratch}/node.log", flush=True)
        else:
            shutil.rmtree(scratch, ignore_errors=True)
    print(f"{'FAILED' if failed else 'passed'}: {failed} failed", flush=True)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
