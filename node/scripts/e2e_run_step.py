"""A workflow's `run` step (FLOW-37) end to end, against a real local core (scripts/local_core.py) and the real
node: a script as the workflow's robot, with only the secrets that robot is granted.

- James (the board's owner) makes the workspace a robot of its own, @gtm-refresh (POST …/members, kind robot), stores
  MIXPANEL_SA_SECRET sealed for studio's key, and grants it to the robot (UpdateSecret's accessAdd).
- studio's Rust node (`--kinds` the vault's and workflow.run) takes the step's workflow.run job, fetches its seal from
  GET /v1/node/jobs/{job}/secrets with its own token, and runs the bash script from an empty folder with only
  PATH, HOME, LANG, TZ, POINTMAN_* and the secret. The script prints its env's names, its input and the secret: the
  step's outputs have the names and input, and *** where the secret was, in stdout and stderr alike.
- A python3 script that prints its JSON and exits 3 goes out of failed, its fields and code kept.
- The node stopped mid-script (SIGTERM): nothing the script started outlives it, and the step fails, never run
  again once the node is back.
- The node killed mid-script (SIGKILL, as a crash): back up, its hello doesn't name the step, so core fails it as
  `its node restarted; not run again` and never sends it again. (Its script lives on: FLOW-38's to end.)
- With the grant taken away, the next run fails before anything is queued.

Then it looks for the value in core's database and both logs. Never touches the production core or a real token.

    cd node && cargo build
    PYTHONDONTWRITEBYTECODE=1 ../.venv/bin/python scripts/e2e_run_step.py --bin target/debug/pointman
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import httpx

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parents[1] / "src"))
sys.path.insert(0, str(HERE.parents[1]))
from e2e_local_core import NODE_DIR, Core, free_port, wait_until  # noqa: E402

VALUE = "mp-e2e-secret-0123456789"      # a made-up value
NAME = "MIXPANEL_SA_SECRET"
W = "/v1/workspaces/ws_1"

BASH = """set -eu
input=$(cat)
names=$(env | cut -d= -f1 | sort | tr '\\n' ' ')
here=$(ls -A | wc -l | tr -d ' ')
touch "$POINTMAN_STATE_DIR/was-here"
echo "stderr says $MIXPANEL_SA_SECRET" >&2
printf '{"names": "%s", "files_here": %s, "home": "%s", "tz": "%s", "input": %s, "leak": "%s"}\\n' \\
  "$names" "$here" "$HOME" "$TZ" "$input" "$MIXPANEL_SA_SECRET"
"""
SLOW = """trap '' TERM
sleep 300 &
echo "$$ $!" >> "$POINTMAN_STATE_DIR/started"
sleep 300
"""
PYTHON = """import json, os, sys
print(json.dumps({"status": "rate_limited", "said": os.environ["MIXPANEL_SA_SECRET"]}))
sys.exit(3)
"""


def flow(script: str, shell: str) -> str:
    def lit(s: str) -> str:
        return json.dumps(s)
    return f"""name = "Refresh"
on = true
run_as = "gtm-refresh"

[[node]]
id = "t"
kind = "trigger.manual"

[[node]]
id = "r"
kind = "run"
[node.with]
machine = "studio"
shell = "{shell}"
script = {lit(script)}
secrets = ["{NAME}"]
input = {{ days = 30, force = true }}
timeout_minutes = 2

[[edge]]
from = "t.fire"
to = "r.in"
"""


class Node:
    def __init__(self, binary: Path, scratch: Path, url: str, token_file: str):
        self.home = scratch / "home-studio"
        self.tmp = scratch / "tmp-studio"
        self.home.mkdir(parents=True)
        self.tmp.mkdir(parents=True)
        self.key_file = scratch / "studio-state" / "secret.key"
        self.log = scratch / "studio.log"
        self.env = {k: v for k, v in os.environ.items() if not k.startswith(("MB_", "DAILIES_", "CLAUDE"))}
        self.env.update(HOME=str(self.home), TMPDIR=str(self.tmp), MB_NODE_LOG="info")
        self.args = [str(binary), "run", "--server", url, "--token-file", token_file, "--name", "studio-rs",
                     "--machine", "studio", "--kinds", "node_ping,secret_read,secret_save,secret_reseal,workflow.run",
                     "--socket", str(scratch / "studio.sock"), "--key-file", str(self.key_file)]
        self.start()

    def start(self):
        """The node, started (again: its log goes on)."""
        self.proc = subprocess.Popen(self.args, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                     stderr=open(self.log, "a"), env=self.env)

    def fingerprint(self) -> str:
        def found():
            for line in self.log.read_text().splitlines():
                if "secrets: this machine's key " in line and " (from " in line:
                    return line.split("secrets: this machine's key ")[1].split()[0]
            return None
        return wait_until(found, 20, "studio's fingerprint in its log")

    def stop(self):
        if self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            self.proc.wait(5)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=str(NODE_DIR / "target/release/pointman"))
    ap.add_argument("--keep", action="store_true")
    a = ap.parse_args()
    scratch = Path(tempfile.mkdtemp(prefix="mbr-")).resolve()
    core = Core(scratch / "core", free_port(), scratch / "core.log", tokens=["mac:daemon:agent", "james:member:human"])
    node = None
    try:
        info = core.start()
        url, files = info["server"], info["tokens"]
        tok = {k: Path(v).read_text().strip() for k, v in files.items()}
        james = {"Authorization": f"Bearer {tok['james']}"}
        http = httpx.Client(base_url=url, timeout=30)

        node = Node(Path(a.bin).resolve(), scratch, url, files["mac"])
        fp = node.fingerprint()
        wait_until(lambda: {m["name"]: m for m in http.get("/v1/workspaces/ws_1/machines", headers=james).json()["machines"]}.get("studio"),
                   10, "studio's key in core")
        r = http.post("/v1/workspaces/ws_1/machines:approve", headers=james,
                      json={"machine": {"name": "studio"}, "fingerprint": fp})
        assert r.status_code == 200, r.text
        wait_until(lambda: [n for n in http.get("/v1/workspaces/ws_1/nodes", headers=james).json()["nodes"] if n["name"] == "studio-rs"
                            and "workflow.run" in n["kinds"]], 10, "studio to take workflow.run")
        print(f"ok  studio's node is on the stream taking workflow.run, its key {fp} approved")

        # ---- the workspace's own robot, and the secret sealed for studio, granted to it
        r = http.post(f"{W}/members", headers=james, json={"handle": "gtm-refresh", "name": "GTM refresh",
                                                         "kind": "KIND_ROBOT"})
        assert r.status_code == 201, r.text
        import pgserver
        import psycopg

        from messageboard.server import db, pg, vault
        from tests import sealing

        uri = pgserver.get_server(str(core.data / "postgres"), cleanup_mode=None).get_uri()
        conn = pg.connect(psycopg.conninfo.make_conninfo(uri, dbname="mb"))
        james_id = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
        public = conn.execute("SELECT public_key FROM machine_keys WHERE machine = 'studio'").fetchone()[0]
        with db.transaction(conn):
            sid = vault.store(conn, name=NAME, member_id=james_id, machine="studio", grant=[], hours=None, note="",
                              channel_id=None, text="")
            payload = json.dumps({"kind": "env", "vars": {NAME: VALUE}}).encode()
            vault.ready(conn, sid, {"studio": sealing.seal(payload, public, sid)}, {})
        r = http.patch(f"{W}/secrets/{NAME}", headers=james, json={"accessAdd": [{"handle": "gtm-refresh"}]})
        assert r.status_code == 200, r.text
        print("ok  @gtm-refresh made by James (a robot, no extension, no token); MIXPANEL_SA_SECRET sealed for studio "
              "and granted to it")

        def run_once(script: str, shell: str, wait: bool = True) -> dict:
            r = http.post(f"{W}/workflows/refresh:save", headers=james, json={"text": flow(script, shell)})
            assert r.status_code == 200, r.text
            r = http.post(f"{W}/workflows/refresh:start", headers=james, json={})
            assert r.status_code == 200, r.text
            rid = int(r.json()["run"]["id"]["value"].removeprefix("flowrun_"))
            return ended_run(rid) if wait else {"id": rid}

        def ended_run(rid: int) -> dict:
            def ended():
                row = conn.execute("SELECT state, gave, error, log FROM workflow_runs WHERE id = ?", (rid,)).fetchone()
                return row if row and row["state"] in ("done", "failed") else None
            row = wait_until(ended, 60, f"run {rid} to end")
            return {"id": rid, "state": row["state"], "gave": json.loads(row["gave"]), "error": row["error"],
                    "log": json.loads(row["log"])}

        # ---- a bash script: its env, input, state folder, and the secret masked everywhere
        got = run_once(BASH, "bash")
        assert got["state"] == "done", got
        out = got["gave"]["r"]
        names = set(out["names"].split())
        assert names - {"PWD", "SHLVL", "_", "OLDPWD"} == {"PATH", "HOME", "LANG", "TZ", "POINTMAN_STATE_DIR",
                                                           "POINTMAN_WORKFLOW", "POINTMAN_RUN", NAME}, names
        fid = conn.execute("SELECT id FROM workflows WHERE name = 'refresh'").fetchone()[0]
        state = node.home / ".local/share/message-board/workflows" / f"flow_{fid}"
        assert out["home"] == str(state) and (state / "was-here").exists(), out
        assert (out["files_here"], out["tz"], out["input"], out["leak"]) == (0, "UTC", {"days": 30, "force": True},
                                                                              "***"), out
        job = conn.execute("SELECT * FROM requests WHERE kind = 'workflow.run' ORDER BY id DESC LIMIT 1").fetchone()
        result = json.loads(job["result"])
        assert job["status"] == "done" and result["stderr"].strip() == "stderr says ***", dict(job)
        assert not list(node.tmp.glob("pointman-run-*")), "its scratch folder is left"
        opened = conn.execute("SELECT member_id, machine, detail FROM vault_log WHERE action = 'run'").fetchall()
        robot = conn.execute("SELECT id FROM members WHERE handle = 'gtm-refresh'").fetchone()[0]
        assert [(o["member_id"], o["machine"]) for o in opened] == [(robot, "studio")], opened
        print(f"ok  bash run {got['id']} done as @gtm-refresh: env {sorted(names)}, input {out['input']}, the secret "
              f"*** in stdout and stderr, state kept in {state.name}, scratch removed, one open in the vault's log")

        # ---- a python3 script that prints its JSON and exits 3
        got = run_once(PYTHON, "python3")
        out = got["gave"]["r"]
        assert got["state"] == "failed" and out["code"] == 3 and out["status"] == "rate_limited", got
        assert out["said"] == "***" and out["why"].startswith("exit 3"), out
        print(f"ok  python3 run {got['id']} failed with code 3, its fields kept ({out['status']}, said ***), "
              f"why {out['why']!r}")

        # ---- the node stopped, then killed, mid-script: never run twice
        def gone(pid: int) -> bool:
            for _ in range(60):
                try:
                    os.kill(pid, 0)
                except ProcessLookupError:
                    return True
                time.sleep(0.05)
            return False

        def started(rid: int) -> tuple[int, int]:
            """The script's group and the child it left running, once it's started."""
            lines = wait_until(lambda: (state / "started").exists() and (state / "started").read_text().splitlines(),
                               30, f"run {rid}'s script to start")
            assert len(lines) == 1, lines
            group, child = map(int, lines[0].split())
            return group, child

        def node_back():
            node.start()
            wait_until(lambda: [n for n in http.get("/v1/workspaces/ws_1/nodes", headers=james).json()["nodes"] if n["name"] == "studio-rs"
                                and "workflow.run" in n["kinds"]], 20, "studio back on the stream")

        (state / "started").unlink(missing_ok=True)
        rid = run_once(SLOW, "bash", wait=False)["id"]
        group, child = started(rid)
        node.stop()                     # SIGTERM: it SIGKILLs every step's group before it exits
        assert gone(child) and gone(group), "the script outlived the node"
        node_back()
        got = ended_run(rid)
        why = got["gave"]["r"]["why"]
        assert got["state"] == "failed" and ("exit 137" in why or "its node restarted; not run again" in why), got
        time.sleep(2)
        assert len((state / "started").read_text().splitlines()) == 1, "run again"
        print(f"ok  node stopped mid-script: its group ({group}) and the child it left ({child}) gone with it; "
              f"run {rid} failed ({why!r}), the script started once")

        (state / "started").unlink()
        rid = run_once(SLOW, "bash", wait=False)["id"]
        group, child = started(rid)
        node.proc.kill()                # SIGKILL, as a crash: it reports nothing, and its script lives on
        node.proc.wait(5)
        try:
            node_back()
            got = ended_run(rid)
            job = conn.execute("SELECT status, message FROM requests WHERE kind = 'workflow.run' ORDER BY id DESC "
                               "LIMIT 1").fetchone()
            assert (job["status"], job["message"]) == ("failed", "its node restarted; not run again"), dict(job)
            assert got["state"] == "failed" and "its node restarted; not run again" in got["gave"]["r"]["why"], got
            time.sleep(2)
            assert len((state / "started").read_text().splitlines()) == 1, "run again"
        finally:
            os.killpg(group, signal.SIGKILL)
        print(f"ok  node killed mid-script: back up, run {rid} failed ({got['gave']['r']['why']!r}), never sent "
              f"again; the script started once")

        # ---- the grant taken away: the next run fails before anything's queued
        r = http.patch(f"{W}/secrets/{NAME}", headers=james, json={"accessRemove": [{"handle": "gtm-refresh"}]})
        assert r.status_code == 200, r.text
        before = conn.execute("SELECT COUNT(*) FROM requests WHERE kind = 'workflow.run'").fetchone()[0]
        got = run_once(BASH, "bash")
        after = conn.execute("SELECT COUNT(*) FROM requests WHERE kind = 'workflow.run'").fetchone()[0]
        assert got["state"] == "failed" and before == after, (got, before, after)
        assert "isn't granted MIXPANEL_SA_SECRET" in got["error"], got
        print(f"ok  with the grant taken away, run {got['id']} failed before anything was queued: {got['error']!r}")

        # ---- the value is nowhere
        raw = psycopg.connect(psycopg.conninfo.make_conninfo(uri, dbname="mb"), autocommit=True)
        stored = "".join(str(row) for t in ("requests", "workflow_runs", "audit", "messages", "vault_log", "secrets")
                         for row in raw.execute(f"SELECT * FROM {t}").fetchall())
        places = {"core's database": stored, "studio's log": node.log.read_text(), "core's log": core.log.read_text()}
        for where, text in places.items():
            assert VALUE not in text, f"the value is in {where}"
        print(f"ok  the value is in none of: {', '.join(places)}")
        raw.close()
        conn.close()
    finally:
        if node is not None:
            node.stop()
        core.stop()
        if a.keep:
            print("kept", scratch)
        else:
            shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    t0 = time.monotonic()
    main()
    print(f"all ok in {time.monotonic() - t0:.0f} s")
