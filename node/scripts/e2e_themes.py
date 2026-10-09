"""MB-382 end to end (docs/dev/themes.md § Sync): a real local core (local_core.py), the real `pointman` node and
CLI, in a throwaway HOME, so nobody's real themes are read or written.

The machine's key is approved by james, so its node keeps james's own themes in ~/.config/pointman/themes/:
written when it connects, rewritten when the app changes one (core's `themes` frame), and a file added, saved
or taken out there sent to core. A file that isn't a theme stays and isn't sent. Then the CLI: list, new
(which the node sends) and check.

    cargo build && PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_themes.py --bin <target>/debug/pointman
"""

from __future__ import annotations

import argparse
import os
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import httpx

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(HERE))
from e2e_local_core import Core, free_port, wait_until  # noqa: E402

MACHINE = "e2ebox"
MINE = (REPO / "tests/fixtures/themes/mine.toml").read_text()


def say(ok: bool, what: str) -> None:
    print(("ok   " if ok else "FAIL ") + what, flush=True)
    if not ok:
        raise SystemExit(1)


def theme(theme_id: str, name: str) -> str:
    return MINE.replace('id = "mine"', f'id = "{theme_id}"').replace('name = "Mine"', f'name = "{name}"')


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True, type=Path, help="the pointman binary (node/target/debug/pointman)")
    a = ap.parse_args()
    scratch = Path(tempfile.mkdtemp(prefix="pmthm", dir="/tmp"))       # short: Postgres's socket path
    core = Core(scratch / "core", free_port(), scratch / "core.log")
    node = None
    try:
        info = core.start()
        server = info["server"]
        tok = {k: Path(v).read_text().strip() for k, v in info["tokens"].items()}
        james = {"Authorization": f"Bearer {tok['james']}"}
        with core.db() as db:
            # approved by james, as sent with the local node's token (only that token speaks for the machine)
            db.execute("""INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key,
                                                    approved_at, approved_by, approved_token_name)
                          VALUES (%s, 'k', 'localnode', %s, 'k', %s, 'james', 'localnode')""",
                       (MACHINE, time.time(), time.time()))
        c = httpx.Client(base_url=server, timeout=20)

        def mine() -> dict:
            return c.get("/v1/me/themes", headers=james).json()

        def in_core(theme_id: str) -> str | None:
            return next((t["toml"] for t in mine()["themes"] if t["id"] == theme_id), None)

        # one of james's before the node starts
        r = c.put("/v1/me/themes/first", headers=james, json={"version": 0, "toml": theme("first", "First")})
        say(r.status_code == 200 and r.json()["version"] == 1, f"james saves a theme ({r.status_code})")
        cursor = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]

        home = scratch / "home"
        (home / ".config/message-board").mkdir(parents=True)
        (home / ".config/message-board/agent.toml").write_text(
            f'server = "{server}"\ntoken = "{tok["localnode"]}"\nname = "{MACHINE}"\n')
        folder = home / ".config/pointman/themes"
        env = {k: v for k, v in os.environ.items()
               if not k.startswith(("MB_", "POINTMAN_", "DAILIES_", "CLAUDE", "XDG_"))}
        env.update(HOME=str(home), MB_NODE_LOG="info")
        node = subprocess.Popen(
            [str(a.bin), "run", "--server", server, "--token-file", info["tokens"]["localnode"], "--name",
             f"{MACHINE}-rs", "--machine", MACHINE, "--kinds", "node_ping", "--socket",
             str(home / ".local/state/message-board/node.sock"), "--herdr-session", "pointman-node-e2e-off"],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=open(scratch / "node.log", "w"), env=env)
        read = lambda name: (folder / name).read_text() if (folder / name).exists() else ""  # noqa: E731

        # the node connects: james's themes are written to the folder
        wait_until(lambda: read("first.toml") == theme("first", "First"), 20, "the node to write first.toml")
        say(True, "the node writes james's themes when it connects")

        # the app (another device) changes one: core's frame, and the folder follows
        r = c.put("/v1/me/themes/first", headers=james,
                  json={"version": mine()["version"], "toml": theme("first", "First again")})
        say(r.status_code == 200, f"another device changes it ({r.status_code})")
        wait_until(lambda: 'name = "First again"' in read("first.toml"), 10, "the change in the folder")
        say(True, "the node rewrites a theme when core's changes")

        # a file added, saved and taken out here goes to core
        (folder / "second.toml").write_text(theme("second", "Second"))
        wait_until(lambda: in_core("second") == theme("second", "Second"), 10, "second in core")
        say(True, "a file added to the folder goes to core")
        (folder / "first.toml").write_text(theme("first", "First, edited"))
        wait_until(lambda: 'name = "First, edited"' in (in_core("first") or ""), 10, "the edit in core")
        say(True, "a file saved in the folder goes to core")
        (folder / "second.toml").unlink()
        wait_until(lambda: in_core("second") is None, 10, "second deleted in core")
        say(in_core("first") is not None, "a file taken out of the folder is deleted in core, the others stay")

        # deleted on another device: taken out of the folder
        r = c.request("DELETE", "/v1/me/themes/first", headers=james, json={"version": mine()["version"]})
        say(r.status_code == 200, f"another device deletes one ({r.status_code})")
        wait_until(lambda: not (folder / "first.toml").exists(), 10, "first.toml taken out")
        say(True, "the node takes out a theme deleted in core")

        events = c.get(f"/v1/workspaces/ws_1/events?after={cursor}", headers=james).json()["items"]
        updates = [e["themes"]["version"] for e in events if e["type"] == "themes.updated"]
        say(updates == sorted(updates) and len(updates) == 5 and updates[-1] == mine()["version"],
            f"james's apps got themes.updated for each change ({updates})")

        # a file that isn't a theme stays as saved and isn't sent
        before = mine()["version"]
        broken = theme("third", "Third").replace('scheme = "dark"', 'scheme = "dim"')
        (folder / "third.toml").write_text(broken)
        time.sleep(5)
        say(mine()["version"] == before and read("third.toml") == broken,
            "a file with a mistake stays as saved and isn't sent")
        log = (scratch / "node.log").read_text()
        say("third.toml: line 8: theme.scheme" in log and log.count("third.toml: line 8") == 1,
            "the node says what's wrong with it, once")

        def cli(*args):
            return subprocess.run([str(a.bin), "themes", *args], capture_output=True, text=True, env=env)

        out = cli("list")
        say(out.returncode == 0 and "third" in out.stdout and "not a theme: line 8: theme.scheme" in out.stdout,
            f"themes list shows yours and what's wrong ({out.stderr.strip()})")
        (folder / "third.toml").write_text(theme("third", "Third"))
        wait_until(lambda: in_core("third") is not None, 10, "the fixed file in core")
        say(True, "fixed, it's sent")
        out = cli("new", "fourth", "--from", "third")
        say(out.returncode == 0 and (folder / "fourth.toml").exists(), f"themes new ({out.stderr.strip()})")
        wait_until(lambda: 'id = "fourth"' in (in_core("fourth") or ""), 10, "the new one in core")
        say('name = "Fourth"' in in_core("fourth"), "a theme made with `themes new` reaches core through the node")
        out = cli("check", str(folder / "fourth.toml"))
        say(out.returncode == 0 and "ok  " in out.stdout, "themes check passes a good file")
        (scratch / "bad.toml").write_text(theme("bad", "Bad").replace('accent = "#FF2E97"', 'accent = "pink"'))
        out = cli("check", str(scratch / "bad.toml"))
        say(out.returncode != 0 and f"{scratch / 'bad.toml'}:19: hues.accent" in out.stdout,
            f"themes check names the problem and its line ({out.stdout.strip()})")

        # core's own checks: a built-in's id, and a file that isn't a theme
        builtins = sorted(p.stem for p in (REPO / "themes").glob("*.toml") if p.name != "schema.toml")
        if builtins:
            r = c.put(f"/v1/me/themes/{builtins[0]}", headers=james,
                      json={"version": mine()["version"], "toml": theme(builtins[0], "Mine")})
            say(r.status_code == 400 and "built-in" in r.json()["error"]["message"], "a built-in's id is a 400")
        else:
            print("skip a built-in's id: this branch has no themes/*.toml yet")
        r = c.put("/v1/me/themes/fifth", headers=james, json={"version": mine()["version"], "toml": "format = 1"})
        say(r.status_code == 400 and r.json()["error"]["problems"], f"core names a file's problems ({r.text[:120]})")
        print("all passed")
    finally:
        if node and node.poll() is None:
            node.send_signal(signal.SIGTERM)
            node.wait(5)
        core.stop()
        subprocess.run(["pkill", "-f", f"{scratch.resolve()}/core/postgres"], check=False)   # /tmp is /private/tmp


if __name__ == "__main__":
    main()
