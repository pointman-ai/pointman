"""Core's one writer lock (pg.py, db.transaction): a write that waits for it long, or holds it long, is logged
with the code it belongs to, so the slow writes that hold up every other one can be found (the optimisation
sprint, James, thread 6216)."""

import logging
import threading
import time

from messageboard.server import db, pg
from tests.test_board import env  # noqa: F401  (env is a fixture)


def hold_it(path, seconds, ready):
    conn = db.connect(path)
    try:
        with db.transaction(conn):
            ready.set()
            time.sleep(seconds)
    finally:
        conn.close()


def test_long_waits_and_holds_are_logged_with_their_code(env, monkeypatch, caplog):  # noqa: F811
    monkeypatch.setattr(pg, "SLOW_LOCK", 0.1)
    path = env["data"] / "board.db"
    ready = threading.Event()
    holder = threading.Thread(target=hold_it, args=(path, 0.3, ready))
    with caplog.at_level(logging.WARNING, logger="messageboard.pg"):
        holder.start()
        ready.wait(5)
        conn = db.connect(path)
        try:
            with db.transaction(conn):        # waits for the holder
                pass
        finally:
            conn.close()
        holder.join(5)
    lines = [r.getMessage() for r in caplog.records if r.name == "messageboard.pg"]
    assert any("held it" in m and "test_writer_lock.py:hold_it" in m for m in lines), lines
    assert any("waited" in m and "test_writer_lock.py:test_long_waits" in m for m in lines), lines
