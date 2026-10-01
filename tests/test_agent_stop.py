"""A Mac agent told to stop goes, whatever it was doing, so a restart's new agent always starts."""

import fcntl
import os
import subprocess
import sys
import textwrap
import time

from messageboard.agent import daemon


def test_a_stopping_agent_exits_even_with_a_worker_stuck():
    """Python waits at exit for non-daemon threads (pools' workers, a stuck lookup): past the grace
    period the agent leaves anyway."""
    script = textwrap.dedent("""
        import threading, time
        from messageboard.agent.daemon import exit_after
        threading.Thread(target=time.sleep, args=(60,)).start()     # a worker that won't finish
        exit_after(0.5)
    """)
    started = time.monotonic()
    out = subprocess.run([sys.executable, "-c", script], timeout=30)
    assert out.returncode == 0 and time.monotonic() - started < 10


def test_a_takeover_kills_an_agent_that_wont_stop(tmp_path, monkeypatch):
    """The old agent ignores SIGTERM and keeps the lock: after TAKEOVER_WAIT the new one kills it
    (only if that pid is still an `mb agent run`) and takes the lock."""
    monkeypatch.setattr(daemon, "STATE_DIR", tmp_path)
    monkeypatch.setattr(daemon, "TAKEOVER_WAIT", 1.0)
    lock = tmp_path / "agent.lock"
    holder = subprocess.Popen([sys.executable, "-c", textwrap.dedent(f"""
        import fcntl, os, signal, time
        signal.signal(signal.SIGTERM, signal.SIG_IGN)               # hangs instead of stopping
        f = open({str(lock)!r}, "a+")
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0); f.truncate(); f.write(str(os.getpid())); f.flush()
        open({str(tmp_path / 'ready')!r}, "w").close()
        time.sleep(120)
    """), "agent", "run"])
    try:
        for _ in range(100):
            if (tmp_path / "ready").exists():
                break
            time.sleep(0.05)
        agent = daemon.Agent.__new__(daemon.Agent)
        started = time.monotonic()
        agent.acquire_lock(takeover=True)
        assert time.monotonic() - started < 10
        assert holder.wait(timeout=5) == -9                          # killed
        assert lock.read_text() == str(os.getpid())
        fcntl.flock(agent._lock, fcntl.LOCK_UN)
    finally:
        if holder.poll() is None:
            holder.kill()


def test_a_pid_that_isnt_an_agent_is_left_alone():
    assert not daemon.is_agent(os.getpid()) or "agent run" in " ".join(sys.argv)
    assert not daemon.is_agent(999_999)
