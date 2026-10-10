"""MB-366 end to end (docs/dev/config.md, docs/dev/cli.md "pointman config"): a real local core
(local_core.py), the real `pointman` node and CLI, in a throwaway HOME, so nobody's real app.toml is read
or written.

The machine's key is approved by james, so its node keeps james's app settings in
~/.config/pointman/app.toml: written when it connects, rewritten when the app changes one (core's
`config` frame), and a hand edit of the file sent to core. Then the CLI: list, list --defaults, set, get,
unset, edit (with an editor that changes the file), and a wrong key or value refused.

    cargo build && PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_config.py --bin <target>/debug/pointman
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
sys.path.insert(0, str(HERE))
from e2e_local_core import Core, free_port, wait_until  # noqa: E402

MACHINE = "e2ebox"


def say(ok: bool, what: str) -> None:
    print(("ok   " if ok else "FAIL ") + what, flush=True)
    if not ok:
        raise SystemExit(1)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True, type=Path, help="the pointman binary (node/target/debug/pointman)")
    a = ap.parse_args()
    scratch = Path(tempfile.mkdtemp(prefix="pmcfg", dir="/tmp"))       # short: Postgres's socket path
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

        home = scratch / "home"
        (home / ".config/message-board").mkdir(parents=True)
        (home / ".config/message-board/agent.toml").write_text(
            f'server = "{server}"\ntoken = "{tok["localnode"]}"\nname = "{MACHINE}"\n')
        app_toml = home / ".config/pointman/app.toml"
        env = {k: v for k, v in os.environ.items()
               if not k.startswith(("MB_", "POINTMAN_", "DAILIES_", "CLAUDE", "XDG_"))}
        env.update(HOME=str(home), MB_NODE_LOG="info")
        node = subprocess.Popen(
            [str(a.bin), "run", "--server", server, "--token-file", info["tokens"]["localnode"], "--name",
             f"{MACHINE}-rs", "--machine", MACHINE, "--kinds", "node_ping", "--socket",
             str(home / ".local/state/message-board/node.sock"), "--herdr-session", "pointman-node-e2e-off"],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=open(scratch / "node.log", "w"), env=env)
        c = httpx.Client(base_url=server, timeout=20)
        text = lambda: app_toml.read_text() if app_toml.exists() else ""  # noqa: E731

        # the node connects: app.toml is written, every key commented out at its default
        wait_until(lambda: "# on_exit = " in text(), 20, "the node to write app.toml")
        say("[panes.terminal]" in text() and "# bar = " in text(), "the node writes app.toml when it connects")

        # the app changes one: core's frame, and the file follows
        cfg = c.get("/v1/me/config", headers=james).json()
        r = c.put("/v1/me/config", headers=james,
                  json={"version": cfg["version"], "values": {"app.panes.terminal.on_exit": "retry"}})
        say(r.status_code == 200, f"the app sets on_exit ({r.status_code})")
        wait_until(lambda: '\non_exit = "retry"\n' in text(), 10, "the app's change in app.toml")
        say(True, "the node rewrites app.toml when the app changes a setting")

        # a hand edit of the file goes to core
        app_toml.write_text(text().replace('# bar = "hover"', 'bar = "always"'))
        wait_until(lambda: c.get("/v1/me/config", headers=james).json()["values"]["app.panes.bar"] == "always", 10,
                   "the file's change in core")
        now = c.get("/v1/me/config", headers=james).json()
        say(now["values"]["app.panes.terminal.on_exit"] == "retry", "a hand edit goes to core, and the app's stays")

        def cli(*args, **kw):
            return subprocess.run([str(a.bin), "config", *args], capture_output=True, text=True, env={**env, **kw})

        out = cli("list")
        say(out.returncode == 0 and 'app.panes.bar = "always"' in out.stdout
            and "app.panes.agents = true  (default)" in out.stdout, f"show: {out.stdout.strip() or out.stderr}")
        out = cli("list", "--defaults")
        say(out.returncode == 0 and "# close | retry" in out.stdout, "list --defaults documents every key")
        out = cli("set", "panes.terminal.on_exit", "close")
        say(out.returncode == 0 and c.get("/v1/me/config", headers=james).json()["values"]
            ["app.panes.terminal.on_exit"] == "close" and '\non_exit = "close"\n' in text(),
            f"set: core and app.toml ({out.stdout.strip() or out.stderr.strip()})")
        out = cli("set", "app.panes.blocked", "loupe,@cairn")
        say(out.returncode == 0 and sorted(c.get("/v1/me/config", headers=james).json()["values"]["app.panes.blocked"])
            == ["cairn", "loupe"], f"set handles ({out.stdout.strip() or out.stderr.strip()})")
        out = cli("get", "app.panes.bar")
        say(out.stdout.strip() == "always", f"get prints the value bare ({out.stdout.strip()})")
        out = cli("unset", "app.panes.bar")
        say(out.returncode == 0 and c.get("/v1/me/config", headers=james).json()["values"]["app.panes.bar"] == "hover"
            and '# bar = "hover"' in text(), "unset puts it back to its default")
        bad = cli("set", "app.panes.terminal.on_exit", "quit")
        say(bad.returncode != 0 and "close, retry" in bad.stderr, "a bad value is refused")
        bad = cli("set", "app.panes.bars", "always")
        say(bad.returncode != 0 and "no setting" in bad.stderr, "an unknown key is refused")

        # edit: an "editor" that turns agents off
        editor = scratch / "editor.sh"
        editor.write_text("#!/bin/sh\nsed -i '' -e 's/^# agents = true/agents = false/' \"$1\"\n")
        editor.chmod(0o755)
        out = cli("edit", EDITOR=str(editor), VISUAL="")
        say(out.returncode == 0 and c.get("/v1/me/config", headers=james).json()["values"]["app.panes.agents"] is False,
            f"edit sends what the editor changed ({out.stderr.strip()})")
        # a mistake in an edit sends nothing and keeps the file
        editor.write_text("#!/bin/sh\nprintf 'bogus = 1\\n' >> \"$1\"\n")
        before = c.get("/v1/me/config", headers=james).json()["version"]
        out = cli("edit", EDITOR=str(editor), VISUAL="")
        say(out.returncode != 0 and "bogus" in text() and c.get("/v1/me/config", headers=james).json()["version"] == before,
            "an edit with a mistake sends nothing and leaves the file as saved")
        print("all passed")
    finally:
        if node and node.poll() is None:
            node.send_signal(signal.SIGTERM)
            node.wait(5)
        core.stop()
        subprocess.run(["pkill", "-f", f"{scratch.resolve()}/core/postgres"], check=False)   # /tmp is /private/tmp


if __name__ == "__main__":
    main()
