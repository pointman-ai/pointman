"""AP6 (MB-404) end to end: a profile's upgrade that waits for an owner's OK, the workspace's notes in a wake, and the
memory a profile seeds, against a real local core (scripts/local_core.py) and the real `pointman` node and CLI.

- The catalogue has loupe 0.3.0 (it needs opendesign; its `memory/` has two notes) and the opendesign and penpot
  behaviours. `pointman add loupe` installs it with opendesign.
- `/spawn ux2 --profile loupe`: at its first ready() core seeds @ux2's memories from loupe's `memory/`, once.
- Notes for @ux2 (`PATCH …/agents/ux2`): the node's route has them, and a wake's prompt has them after the persona and
  before the behaviours, under their heading.
- loupe 0.4.0 lands, asking for penpot and a rule: it's held. `pointman upgrade loupe` says so and stays on 0.3.0
  (exit 0), as `list` and `health --all` do; `add 'loupe==0.4.0'` says it and exits 1. Each owner has an upgrade card.
- Allow, signed on James's device: core installs penpot here and approves 0.4.0. `pointman upgrade loupe` moves to
  it, the next wake has 0.4.0's persona and rule with the notes kept, and the memories aren't seeded again.

Never touches the production core, this machine's node, its services or its Keychain: a scratch home, the node's
own socket, and a stand-in claude.

    cd node && cargo build
    PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_upgrades.py --bin target/debug/pointman
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import httpx

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from e2e_dependencies import Phone, behaviour, extension  # noqa: E402
from e2e_local_core import Core, free_port, wait_until  # noqa: E402

MACHINE = "studio"
# a stand-in `claude -p` that notes what it's told and ends its run with its turn, so each post that wakes the agent
# is a wake of its own (one left open would take the next post as a prompt, without the wake's prompt)
STANDIN = """#!/bin/sh
printf '%s\\n' "$@" > "$(dirname "$0")/args-$$"
IFS= read -r line
printf '%s\\n' "$line" >> "$(dirname "$0")/input"
echo '{"type":"result","is_error":false,"result":"Done.","total_cost_usd":0}'
"""
NOTES = "We ship on Fridays.\nAsk @james before changing the icons."
failed = 0


def say(ok: bool, what: str) -> None:
    global failed
    print(("ok   " if ok else "FAIL ") + what, flush=True)
    failed += not ok


def loupe(root: Path, version: str, persona: str, deps: str, rules: str) -> None:
    extension(root, "loupe",
              f'[extension]\nid = "loupe"\nname = "Loupe"\nversion = "{version}"\npublisher = "pointman-ai"\n'
              'summary = "A designer."\n\n[agent]\npersona = "AGENT.md"\nharnesses = ["claude"]\n'
              'description = "Designs things."\nresident = false\nmemory = "memory"\n\n'
              f'[dependencies]\n{deps}\n[permissions]\nrules = {rules}\n',
              {"AGENT.md": f"---\nname: loupe\n---\n\n# Loupe\n\n{persona}\n"})
    (root / "loupe/memory").mkdir()
    (root / "loupe/memory/house-style.md").write_text("# House style\n\nShort posts.\n")
    (root / "loupe/memory/people.md").write_text("James decides releases.\n")


def land(data: Path, folder: Path) -> None:
    """Each <folder>/<id>/ kept in the running core's catalogue, as GitHub's delivery of its release keeps it
    (extension_releases.keep, where a profile's upgrade is held): local_core.py's catalogue_from, in a process of its
    own with no MB_ settings."""
    env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "DAILIES_"))}
    code = ("import sys; from pathlib import Path; sys.path.insert(0, sys.argv[1]); import local_core; "
            "local_core.catalogue_from(Path(sys.argv[2]), Path(sys.argv[3]))")
    subprocess.run([sys.executable, "-c", code, str(HERE), str(data), str(folder)], check=True, env=env)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True, type=Path, help="the pointman binary (node/target/debug/pointman)")
    ap.add_argument("--keep", action="store_true", help="leave the scratch folder")
    a = ap.parse_args()
    binary = a.bin.resolve()
    scratch = Path(tempfile.mkdtemp(prefix="pmap6", dir="/tmp"))       # short: Postgres's socket path
    exts, newer = scratch / "exts", scratch / "newer"
    behaviour(exts, "opendesign", "Open Design", "0.2.0")
    behaviour(exts, "penpot", "Penpot", "0.1.0")
    loupe(exts, "0.3.0", "You design.", 'opendesign = { version = ">=0.1,<1", why = "makes the designs" }\n',
          '["Bash(xcodebuild:*)"]')
    loupe(newer, "0.4.0", "You design, in 0.4.0.",
          'opendesign = { version = ">=0.1,<1", why = "makes the designs" }\npenpot = { why = "draws the mockups" }\n',
          '["Bash(xcodebuild:*)", "Bash(npm run build:*)"]')
    # core wakes agents itself (waking.py; local_core.py leaves POINTMAN_ settings, dropping MB_ ones)
    os.environ["POINTMAN_CORE_WAKES"] = "1"
    core = Core(scratch / "core", free_port(), scratch / "core.log", extensions=exts)
    node = None
    prompts: list[str] = []
    try:
        info = core.start()
        server = info["server"]
        tok = {k: Path(v).read_text().strip() for k, v in info["tokens"].items()}
        # the node's token as a node's, and James's as an app's (commands/run is an app's), as pairing marks them
        with core.db() as db:
            db.execute("UPDATE tokens SET kind = 'node' WHERE name = 'localnode'")
            db.execute("UPDATE tokens SET kind = 'app', paired_at = %s WHERE name = 'james'", (time.time(),))
        james = {"Authorization": f"Bearer {tok['james']}"}
        mac = {"Authorization": f"Bearer {tok['localnode']}"}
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
            """The machine's last report as core keeps it, every part."""
            with core.db() as db:
                row = db.execute("SELECT parts FROM node_health WHERE machine = %s", (MACHINE,)).fetchone()
            return {p["id"]: p for p in json.loads(row[0])} if row else {}

        def read_health(part: str) -> dict:
            """A part as core serves health (node_health._with_core: its `latest` and `pending`)."""
            nodes = c.get("/v1/workspaces/ws_1/health", params={"machine": MACHINE, "all": True}, headers=james).json()
            return next((p for n in nodes for p in n["parts"] if p["id"] == part), {})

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
            """Allow, signed on James's device, as the apps (and the core tests) sign one."""
            fields = {"op": "approval", "id": card["id"], "request_sha256": card["request_sha256"], "ws": "ws_1",
                      "machine": card["machine"]}
            return c.post(f"/v1/workspaces/ws_1/approvals/{card['id']}/approve", headers=james,
                          json={"signed": phone.sign(**fields)})

        def as_james(*args: str) -> subprocess.CompletedProcess:
            """A CLI command that acts as James: its card allowed on his device as it comes."""
            p = subprocess.Popen([str(binary), *args], env=env, text=True, stdout=subprocess.PIPE,
                                 stderr=subprocess.PIPE)
            card = wait_until(lambda: (got := pending("command")) and got[0], 60, f"pointman {args[0]}'s card")
            allow_card(card).raise_for_status()
            out, err = p.communicate(timeout=120)
            return subprocess.CompletedProcess(args, p.returncode, out, err)

        def memories(handle: str) -> list[str]:
            with core.db() as db:
                return [r[0] for r in db.execute(
                    "SELECT body FROM memories WHERE member_id = (SELECT id FROM members WHERE handle = %s) "
                    "AND deleted = 0 ORDER BY id", (handle,))]

        def said() -> list[str]:
            """The first message of each run so far (the stand-in claude's input)."""
            f = home / "bin/input"
            lines = f.read_text().splitlines() if f.exists() else []      # blank: a `claude` run with no input
            return [json.loads(x)["message"]["content"] for x in lines if x.strip()]

        def idle(handle: str) -> bool:
            """None of its runs going: a post now is a wake of its own, not a prompt for a run that's ending."""
            with core.db() as db:
                return db.execute("SELECT count(*) FROM agent_runs WHERE finished_at IS NULL AND member_id = "
                                  "(SELECT id FROM members WHERE handle = %s)", (handle,)).fetchone()[0] == 0

        def wake(handle: str, text: str) -> tuple[str, list[str]]:
            """A post that wakes it: its run's first message, and its run's arguments."""
            general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                           if ch["name"] == "general")
            wait_until(lambda: idle(handle), 60, f"@{handle}'s runs to end")
            c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", headers=james,
                   json={"title": text[:40], "text": f"@{handle} {text}"}).raise_for_status()
            prompt = wait_until(lambda: next((p for p in said() if text in p), None), 90, f"@{handle}'s run")
            prompts.append(prompt)
            files = sorted((home / "bin").glob("args-*"), key=lambda p: p.stat().st_mtime)
            return prompt, files[-1].read_text().splitlines()

        # 1. loupe 0.3.0 added here, with opendesign, which it needs
        out = cli("add", "loupe")
        say(out.returncode == 0 and (home / "installed/loupe/0.3.0/extension.toml").exists(),
            f"pointman add loupe installs 0.3.0 ({out.returncode}: {json.dumps(out.stdout)[:160]})")
        wait_until(lambda: health().get("extension/opendesign", {}).get("state") == "ok"
                   and health().get("extension/loupe", {}).get("version") == "0.3.0", 60,
                   "loupe and opendesign in node health")

        # 2. the first spawn from loupe seeds @ux2's memories from its memory/ folder
        got = run(f"/spawn ux2 {MACHINE} --profile loupe")
        say("Spawning" in got.get("reply", ""), f"/spawn ux2 --profile loupe goes ({json.dumps(got)[:160]})")
        wait_until(lambda: (home / ".config/pointman/agents/ux2.token").exists(), 60, "the node to set up @ux2")
        seeded = wait_until(lambda: memories("ux2"), 30, "@ux2's memories")
        say(seeded == ["# House style\n\nShort posts.", "James decides releases."],
            f"its first ready() seeded its memories from loupe's memory/ ({seeded})")
        with core.db() as db:
            seed = db.execute("SELECT s.memory_seed FROM agent_settings s JOIN members m ON m.id = s.member_id "
                              "WHERE m.handle = 'ux2'").fetchone()[0]
        say(seed == "loupe@0.3.0", f"agent_settings.memory_seed says where from ({seed})")

        # 3. the workspace's notes for @ux2: the node's route has them, and a wake's prompt, after the persona
        r = c.patch("/v1/workspaces/ws_1/agents/ux2", headers=james, json={"notes": NOTES})
        say(r.status_code == 200 and r.json().get("notes") == NOTES, f"PATCH sets @ux2's notes ({r.status_code})")
        r = c.get("/v1/node/agents/ux2", params={"machine": MACHINE}, headers=mac)
        say(r.json() == {"handle": "ux2", "profile": "loupe", "notes": NOTES},
            f"GET /v1/node/agents/ux2 has them, for pointman spawn ({r.json()})")
        prompt, _ = wake("ux2", "draw the settings page")
        part = f"# Notes from your workspace\n\n{NOTES}\n"
        at = lambda s: prompt.find(s)  # noqa: E731
        say(part in prompt, "the run's prompt has the notes under their heading")
        say(0 <= at("You design.") < at(part) < at("Open Design's guidance."),
            "after the persona, before the behaviours")

        # 4. loupe 0.4.0 lands asking for penpot and a rule: held, and the node stays on 0.3.0
        land(core.data, newer)
        v = c.get("/v1/extensions/loupe/versions", headers=mac).json()
        say(v.get("versions") == ["0.3.0"] and [p["version"] for p in v.get("pending", [])] == ["0.4.0"],
            f"core's versions answer holds it ({v})")
        held = "loupe 0.4.0 waits for approval: it asks for penpot (dependency), Bash(npm run build:*) (rule)"
        out = cli("upgrade", "loupe")
        print("     pointman upgrade loupe →", json.dumps(out.stdout), json.dumps(out.stderr[-300:]), flush=True)
        say(out.returncode == 0 and out.stdout == f"loupe 0.3.0: up to date\n{held}\n",
            "pointman upgrade says what it asks for, stays on 0.3.0 and exits 0")
        say(not (home / "installed/loupe/0.4.0").exists(), "nothing of 0.4.0 is installed")
        out = cli("list", "--nodes", MACHINE)
        say(f"  {'':<14} {held.removeprefix('loupe ')}\n" in out.stdout, "pointman list says it under loupe's row")
        out = cli("add", "loupe==0.4.0", "--nodes", MACHINE)
        say((out.returncode, out.stderr) == (1, f"{held}\n"), f"pointman add 'loupe==0.4.0' says it ({out.stderr!r})")
        p = read_health("extension/loupe")
        say((p.get("pending"), p.get("why"), p.get("needs")) == ("0.4.0", "update waits for approval (0.4.0)", []),
            f"core's health has it pending, with nothing to fix ({p})")
        out = as_james("health", "show", MACHINE, "--all")
        line = next((x for x in out.stdout.splitlines() if "extension/loupe" in x), "")
        say(out.returncode == 0 and line.endswith("update waits for approval (0.4.0)"),
            f"pointman health --all ends loupe's line with it ({line.strip()!r})")
        card = wait_until(lambda: (got := pending("upgrade")) and got[0], 10, "the upgrade card")
        say(card.get("upgrade", {}).get("from") == "0.3.0" and card["upgrade"].get("to") == "0.4.0"
            and card["upgrade"].get("added", {}).get("dependencies") == ["penpot"],
            f"an upgrade card for the owners ({json.dumps(card.get('upgrade'))[:200]})")

        # 5. Allow: penpot installed here, 0.4.0 approved, and `pointman upgrade` moves to it
        r = allow_card(card)
        calls = [(x["method"], x["path"], x["status"]) for x in r.json().get("calls", [])]
        say(r.status_code == 200 and r.json().get("state") == "done", f"the card's plan ran: {calls}")
        t = time.monotonic()
        wait_until(lambda: health().get("extension/penpot", {}).get("state") == "ok", 60, "penpot in node health")
        say(True, f"node health has penpot {time.monotonic() - t:.0f} s after Allow")
        v = c.get("/v1/extensions/loupe/versions", headers=mac).json()
        say(v.get("versions") == ["0.4.0", "0.3.0"] and v.get("pending") == [], f"0.4.0 is approved ({v})")
        out = cli("upgrade", "loupe")
        print("     pointman upgrade loupe →", json.dumps(out.stdout), json.dumps(out.stderr[-300:]), flush=True)
        say(out.returncode == 0 and out.stdout.startswith("loupe 0.3.0 → 0.4.0\n") and "waits" not in out.stdout,
            "pointman upgrade moves it to 0.4.0")
        say((home / "installed/loupe/0.4.0/extension.toml").exists(), "0.4.0 is installed beside 0.3.0")

        # 6. the next wake: 0.4.0's persona and rule, the notes kept, and no second seeding
        prompt, args = wake("ux2", "now the profile page")
        say("You design, in 0.4.0." in prompt and part in prompt
            and prompt.find("You design, in 0.4.0.") < prompt.find(part),
            "the next run has 0.4.0's persona, then the notes, as before")
        tools = next((x for x in args if x.startswith("--allowedTools=")), "")
        say("Bash(npm run build:*)" in tools, "and 0.4.0's rule in its tools")
        say(memories("ux2") == seeded, "the upgrade didn't seed its memories again")
        if failed:
            print(json.dumps(prompts), flush=True)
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
