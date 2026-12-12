"""`pointman-core-rs --data <folder>` (local.rs): a board on one machine, its Postgres a child of the Rust core on a
socket in the folder. With its own HOME: the folder is made 0700 with its secret, a Python core beside it shares the
board (the database-url it writes, the stream and waking switched on), a killed core's Postgres is stopped by the next
one, and a stopped core stops its Postgres. Its node's token is made once, on the first start (`--node-token`), with
its key for secrets approved (`--vault-key`), and it listens on this machine only. Runs with MB_TEST_CORE=rust (MB_CORE_RS_BIN)."""

from __future__ import annotations

import base64
import os
import signal
import socket
import stat
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import httpx
import pgserver
import pytest

from messageboard.server import pg
from tests import both_cores

pytestmark = [pytest.mark.both_cores,
              pytest.mark.skipif(both_cores.CORE != "rust", reason="the Rust core's binary: MB_TEST_CORE=rust")]


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False


def postmaster(data: Path) -> int:
    return int((data / "postgres" / "postmaster.pid").read_text().split()[0])


def wait(ok, what: str, seconds: float = 30) -> None:
    end = time.monotonic() + seconds
    while not ok():
        assert time.monotonic() < end, what
        time.sleep(0.1)


def test_a_board_on_its_own_postgres_survives_a_killed_core_and_stops_with_it():
    home = Path(tempfile.mkdtemp(prefix="mbrs", dir="/tmp"))      # short: the socket's path is at most 103 bytes
    data, python_port = home / "board", free_port()
    env = {**os.environ, "HOME": str(home), "MB_OWNER": "ada",
           "MB_POSTGRES_BIN": str(Path(pgserver.__file__).parent / "pginstall" / "bin"),
           "MB_PYTHON_URL": f"http://127.0.0.1:{python_port}"}
    env.pop("MB_SECRET", None)
    env.pop("MB_DATABASE_URL", None)

    vault_key = base64.b64encode(bytes(range(32))).decode()

    def start(machine: str = "box1", key: str = vault_key) -> tuple[subprocess.Popen, str]:
        p = subprocess.Popen([os.environ["MB_CORE_RS_BIN"], "--data", str(data), "--listen", "127.0.0.1:0",
                              "--node-token", machine, "--vault-key", key], stdout=subprocess.PIPE, text=True, env=env,
                             cwd=Path(__file__).parent.parent)
        line = p.stdout.readline()
        assert line.startswith("listening "), (line, p.wait(10))
        return p, line.split()[1]

    rust, base = start()
    try:
        assert httpx.get(f"{base}/v1/_core/calls").json()["core"] == "rust"
        assert stat.S_IMODE(data.stat().st_mode) == 0o700                     # the socket's folder too
        assert stat.S_IMODE((data / "secret").stat().st_mode) == 0o600
        assert len((data / "secret").read_text()) == 64
        url = (data / "database-url").read_text().strip()
        c = pg.connect(url)
        try:
            assert c.execute("SELECT datcollate FROM pg_database WHERE datname = current_database()").fetchone()[0] == "C"
            assert c.execute("SHOW listen_addresses").fetchone()[0] == ""
            assert [tuple(r) for r in c.execute("SELECT handle FROM members ORDER BY id")] == [("ada",), ("box1",)]
            # the node's token, as machines.add makes one: hashed, the machine's own member's, bound to it, ada's
            node = (data / "node-token").read_text()
            assert stat.S_IMODE((data / "node-token").stat().st_mode) == 0o600 and node.startswith("mb_")
            assert [tuple(r) for r in c.execute(
                """SELECT t.name, t.role, t.kind, t.token_hash = encode(sha256(convert_to(?, 'UTF8')), 'hex'), m.kind,
                          wm.role, mc.name, o.handle
                   FROM tokens t JOIN members m ON m.id = t.member_id
                   JOIN workspace_members wm ON wm.member_id = m.id AND wm.workspace_id = 1
                   JOIN node_machines nm ON nm.token_id = t.id JOIN machines mc ON mc.id = nm.machine_id
                   JOIN owned_machines om ON om.token_id = t.id AND om.node_id = m.id AND om.machine_id = mc.id
                   JOIN members o ON o.id = om.member_id""", (node,))] == [
                ("box1", "daemon", "node", True, "robot", "agent", "box1", "ada")]
            # its key for secrets, approved with it: the node keeps ada's settings, and secrets are sealed to it
            assert [tuple(r) for r in c.execute(
                """SELECT mc.name, k.public_key, k.token_name, k.approved_key, k.approved_token_name, k.approved_by
                   FROM machine_keys k JOIN machines mc ON mc.id = k.machine_id""")] == [
                ("box1", vault_key, "box1", vault_key, "box1", "the board's first start")]
        finally:
            c.close()
        pg.close_pools()

        # a second start on the folder (two clicks, a retry) is refused and leaves the running board alone
        again = subprocess.run([os.environ["MB_CORE_RS_BIN"], "--data", str(data), "--listen", "127.0.0.1:0"],
                                capture_output=True, text=True, env=env, timeout=30)
        assert again.returncode != 0 and "already running" in again.stderr, again
        assert httpx.get(f"{base}/v1/_core/calls").json()["core"] == "rust"
        c = pg.connect(url)
        try:
            assert c.execute("SELECT count(*) FROM members").fetchone()[0] == 2
        finally:
            c.close()
        pg.close_pools()

        # Python's core beside it, as `pointman up` will start it: the board's database, its folder, its switches
        python = subprocess.Popen(
            [sys.executable, "-m", "messageboard.cli", "core", "serve", "--host", "127.0.0.1",
             "--port", str(python_port), "--data", str(data)],
            env={**env, "MB_DATABASE_URL": url, "MB_STREAM": "1", "MB_CORE_WAKES": "1"},
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            wait(lambda: _answers(f"http://127.0.0.1:{python_port}/api/health"), "Python's core didn't start", 60)
            for path in ("/v1/node/config", "/v1/node/themes"):     # its owner's, with no device paired to approve
                r = httpx.get(f"http://127.0.0.1:{python_port}{path}", headers={"Authorization": f"Bearer {node}"})
                assert r.status_code == 200, (path, r.text)
        finally:
            python.terminate()
            python.wait(10)

        first = postmaster(data)
        rust.kill()                                        # kill -9: its Postgres is left running
        rust.wait(10)
        assert alive(first)
        rust, base = start()                               # the next core stops it and starts its own
        assert not alive(first) and postmaster(data) != first
        assert (data / "node-token").read_text() == node     # made once: a later start keeps it and makes no other
        me = httpx.get(f"{base}/v1/me", headers={"Authorization": f"Bearer {node}"})
        assert me.status_code == 200 and "box1" in me.text, me.text
        c = pg.connect(url)
        try:
            assert c.execute("SELECT count(*) FROM members").fetchone()[0] == 2
            assert c.execute("SELECT count(*) FROM tokens").fetchone()[0] == 1
        finally:
            c.close()
        pg.close_pools()

        # its file gone: the board has box1's token already, so no other is made and no file written
        rust.send_signal(signal.SIGTERM)
        rust.wait(30)
        (data / "node-token").unlink()
        rust, base = start()
        assert not (data / "node-token").exists()
        c = pg.connect(url)
        try:
            assert c.execute("SELECT count(*) FROM tokens").fetchone()[0] == 1
        finally:
            c.close()
        pg.close_pools()

        # a file whose token the board never kept (a first start stopped before its commit) is made again
        rust.send_signal(signal.SIGTERM)
        rust.wait(30)
        (data / "node-token").write_text("mb_never_kept")
        rust, base = start("box2")
        made = (data / "node-token").read_text()
        assert made != "mb_never_kept" and stat.S_IMODE((data / "node-token").stat().st_mode) == 0o600
        me = httpx.get(f"{base}/v1/me", headers={"Authorization": f"Bearer {made}"})
        assert me.status_code == 200 and "box2" in me.text, me.text
        second = postmaster(data)
    finally:
        rust.send_signal(signal.SIGTERM)
        rust.wait(30)
    assert not alive(second)                               # stopped with the core
    assert not (data / "postgres" / "postmaster.pid").exists()


def test_a_local_board_listens_on_this_machine_only():
    """A board with --data has no sign-in in front of it: an address other machines reach is refused before anything
    starts, --node-token is only for such a board, and --vault-key only with it and a real key."""
    home = Path(tempfile.mkdtemp(prefix="mbrs", dir="/tmp"))
    for args, said in ((["--data", str(home / "board"), "--listen", "0.0.0.0:0"], "this machine only"),
                       (["--data", str(home / "board"), "--listen", "[::]:0"], "this machine only"),
                       (["--data", str(home / "board"), "--listen", "localhost:0"], "this machine only"),
                       (["--database-url", "host=/nowhere", "--node-token", "box1"], "goes with --data"),
                       (["--data", str(home / "board"), "--listen", "127.0.0.1:0", "--vault-key", "A" * 43 + "="],
                        "goes with --node-token"),
                       (["--data", str(home / "board"), "--listen", "127.0.0.1:0", "--node-token", "box1",
                         "--vault-key", "c2hvcnQ="], "an X25519 public key")):
        out = subprocess.run([os.environ["MB_CORE_RS_BIN"], *args], capture_output=True, text=True, timeout=30)
        assert out.returncode != 0 and said in out.stderr, (args, out)
    assert not (home / "board").exists()


def _answers(url: str) -> bool:
    try:
        return httpx.get(url, timeout=2).status_code == 200
    except httpx.HTTPError:
        return False
