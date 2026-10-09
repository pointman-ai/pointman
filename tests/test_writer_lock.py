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


class Lines(logging.Handler):
    """What messageboard.pg logs, kept (the suite runs with pytest's logging plugin off, so no caplog)."""
    def __init__(self):
        super().__init__(logging.WARNING)
        self.lines: list[str] = []

    def emit(self, record):
        self.lines.append(record.getMessage())


def test_long_waits_and_holds_are_logged_with_their_code(env, monkeypatch):  # noqa: F811
    monkeypatch.setattr(pg, "SLOW_LOCK", 0.1)
    path = env["data"] / "board.db"
    ready = threading.Event()
    holder = threading.Thread(target=hold_it, args=(path, 0.3, ready))
    got, logger = Lines(), logging.getLogger("messageboard.pg")
    logger.addHandler(got)
    try:
        holder.start()
        ready.wait(5)
        conn = db.connect(path)
        try:
            with db.transaction(conn):        # waits for the holder
                pass
        finally:
            conn.close()
        holder.join(5)
    finally:
        logger.removeHandler(got)
    assert any("held it" in m and "test_writer_lock.py:hold_it" in m for m in got.lines), got.lines
    assert any("waited" in m and "test_writer_lock.py:test_long_waits" in m for m in got.lines), got.lines
