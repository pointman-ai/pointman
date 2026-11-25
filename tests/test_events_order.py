"""The event log's ids are in commit order, so a cursor never skips an event, with writers committing
side by side (on Postgres especially: docs/dev/postgres.md, "The event log")."""

import random
import sqlite3
import threading
import time

from messageboard.server import board, db, replies
from messageboard.server.app import create_app
from messageboard.server.v1 import events


def open_transaction(path):
    """A writer of its own in a transaction it holds open: SQLite's BEGIN IMMEDIATE, or on Postgres a
    plain BEGIN, without core's writer lock (autocommit statements and other transactions go on beside
    it). Returns (execute, commit)."""
    if db.postgres():
        import psycopg

        from messageboard.server import pg

        c = psycopg.connect(db.postgres_url(path))           # not autocommit: the first statement begins
        return (lambda sql, args=(): c.execute(pg.placeholders(sql), args)), (lambda: (c.commit(), c.close()))
    c = sqlite3.connect(path, isolation_level=None, timeout=30)
    c.execute("BEGIN IMMEDIATE")
    return c.execute, lambda: (c.execute("COMMIT"), c.close())


def test_a_cursor_never_skips_an_event_under_concurrent_writers(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    ctx = create_app(tmp_path).state.ctx           # (what events render posts with)
    path = tmp_path / "board.db"
    conn = db.connect(path)
    james = db.ensure_member(conn, "james", "James", "human", None)
    scene = db.ensure_member(conn, "scene", "Scene", "agent", None)
    general = conn.execute("SELECT id FROM channels WHERE name = 'general'").fetchone()[0]
    root = board.post(conn, general, james, "the thread")
    replies.follow(conn, scene, root, "manual", db.now())      # (so reading its thread is scene's thread.read)
    start = db.last_event_id(conn)
    done = threading.Event()
    errors = []

    def transactions(n: int):
        rnd = random.Random(n)
        try:
            for i in range(12):
                execute, commit = open_transaction(path)
                execute("""INSERT INTO messages (channel_id, author_id, in_thread, body, created_at)
                           VALUES (?, ?, ?, ?, ?)""", (general, scene, root, f"writer {n} post {i}", time.time()))
                time.sleep(rnd.random() * 0.02)      # held open while others commit
                execute("UPDATE messages SET updated_at = ? WHERE id = ?", (time.time(), root))
                commit()
        except Exception as e:  # noqa: BLE001
            errors.append(e)

    def posts():
        c = db.connect(path)
        try:
            for i in range(20):
                p = board.post(c, general, james, f"autocommit post {i}", in_thread=root)
                board.toggle_reaction(c, p, scene, "👀")
                replies.read(c, scene, root)
        except Exception as e:  # noqa: BLE001
            errors.append(e)

    seen: list[int] = []

    def follow():
        c = db.connect(path)
        after, quiet = start, 0
        try:
            while quiet < 3:
                got, after, gap = events.read(c, ctx, james, [1], after, limit=7)
                if gap:
                    raise AssertionError(f"a gap after {after}")
                seen.extend(int(e.cursor.split("_")[1]) for e in got)
                quiet = quiet + 1 if done.is_set() and not got else 0
                time.sleep(0.002)
        except Exception as e:  # noqa: BLE001
            errors.append(e)

    writers = [threading.Thread(target=transactions, args=(n,)) for n in range(4)] + [threading.Thread(target=posts)]
    reader = threading.Thread(target=follow)
    reader.start()
    for w in writers:
        w.start()
    for w in writers:
        w.join(60)
    done.set()
    reader.join(60)
    assert not errors, errors
    every = [r[0] for r in conn.execute("SELECT id FROM events WHERE id > ? ORDER BY id", (start,))]
    assert len(every) > 100
    # the thread.read events are only for their reader (scene): james's cursor passes them unseen
    mine = [r[0] for r in conn.execute("SELECT id FROM events WHERE id > ? AND (member_id IS NULL OR member_id = ?) "
                                       "ORDER BY id", (start, james))]
    assert seen == mine
    assert db.last_event_id(conn) == every[-1]
