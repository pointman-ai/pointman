"""`pointman-core-rs --data <folder>` (local.rs): a board on one machine, its Postgres a child of the Rust core on a
socket in the folder. With its own HOME: the folder is made 0700 with its secret, a Python core beside it shares the
board (the database-url it writes, the stream and waking switched on), a killed core's Postgres is stopped by the next
one, and a stopped core stops its Postgres. Runs with MB_TEST_CORE=rust (MB_CORE_RS_BIN)."""

from __future__ import annotations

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

    def start() -> tuple[subprocess.Popen, str]:
        p = subprocess.Popen([os.environ["MB_CORE_RS_BIN"], "--data", str(data), "--listen", "127.0.0.1:0"],
                             stdout=subprocess.PIPE, text=True, env=env, cwd=Path(__file__).parent.parent)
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
            assert [tuple(r) for r in c.execute("SELECT handle FROM members")] == [("ada",)]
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
            assert c.execute("SELECT count(*) FROM members").fetchone()[0] == 1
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
        finally:
            python.terminate()
            python.wait(10)

        first = postmaster(data)
        rust.kill()                                        # kill -9: its Postgres is left running
        rust.wait(10)
        assert alive(first)
        rust, base = start()                               # the next core stops it and starts its own
        assert not alive(first) and postmaster(data) != first
        c = pg.connect(url)
        try:
            assert c.execute("SELECT count(*) FROM members").fetchone()[0] == 1
        finally:
            c.close()
        pg.close_pools()
        second = postmaster(data)
    finally:
        rust.send_signal(signal.SIGTERM)
        rust.wait(30)
    assert not alive(second)                               # stopped with the core
    assert not (data / "postgres" / "postmaster.pid").exists()


def _answers(url: str) -> bool:
    try:
        return httpx.get(url, timeout=2).status_code == 200
    except httpx.HTTPError:
        return False
