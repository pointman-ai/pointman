"""SQLite vs Postgres on the board's hot paths, same data (a production snapshot), same code
(board.py through pgcompat), same machine. Also: how fast a commit wakes a waiting long poll."""

import os
import shutil
import sqlite3
import statistics
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).parent
os.environ["PG_REBUILD_TEMPLATE"] = "0"
sys.path.insert(0, str(HERE))
from messageboard.server import board, db  # noqa: E402

sqlite_connect = db.connect
import pgplugin  # noqa: E402  (patches db.connect)
import pgcompat  # noqa: E402
import psycopg  # noqa: E402

SNAP = HERE / "snap.db"
work = HERE / "bench-sqlite.db"
shutil.copy(SNAP, work)
lite = sqlite_connect(work)

# ---- load the snapshot into a fresh Postgres database
with pgplugin._admin() as a:
    a.execute("DROP DATABASE IF EXISTS mb_bench")
    a.execute("CREATE DATABASE mb_bench TEMPLATE mb_template")
raw = psycopg.connect(pgplugin.uri("mb_bench"), autocommit=True)
raw.execute("SET session_replication_role = replica")       # load without FK order or triggers
tables = [r[0] for r in raw.execute("SELECT tablename FROM pg_tables WHERE schemaname = 'public'").fetchall()]
raw.execute("TRUNCATE " + ", ".join(tables) + " RESTART IDENTITY CASCADE")      # the template's seed rows
loaded = 0
for t in tables:
    try:
        rows = lite.execute(f"SELECT * FROM {t}").fetchall()
    except sqlite3.OperationalError:
        continue
    if not rows:
        continue
    pg_cols = {r[0] for r in raw.execute("SELECT column_name FROM information_schema.columns WHERE table_name = %s", (t,))}
    cols = [c for c in rows[0].keys() if c in pg_cols]
    with raw.cursor() as cur, cur.copy(f"COPY {t} ({', '.join(cols)}) FROM STDIN") as copy:
        for r in rows:
            copy.write_row([(int(v) if isinstance(v, bool) else v) for v in (r[c] for c in cols)])
    loaded += len(rows)
    if raw.execute("SELECT 1 FROM information_schema.columns WHERE table_name = %s AND column_name = 'id' "
                   "AND is_identity = 'YES'", (t,)).fetchone():
        raw.execute(f"SELECT setval(pg_get_serial_sequence('{t}', 'id'), COALESCE((SELECT MAX(id) FROM {t}), 1))")
raw.execute("SET session_replication_role = origin")
raw.execute("ANALYZE")
print(f"loaded {loaded} rows into Postgres")
pg = pgcompat.Connection(pgplugin.uri("mb_bench"))

me = lite.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
thread_id = lite.execute("SELECT id FROM messages WHERE thread_id IS NULL ORDER BY reply_count DESC LIMIT 1").fetchone()[0]
channel_id = lite.execute("SELECT channel_id FROM messages WHERE id = ?", (thread_id,)).fetchone()[0]

cases = {
    "change_summary (/api/changes)": lambda c: board.change_summary(c, me, feed_since=None, online_seconds=90),
    "inbox": lambda c: board.inbox(c, me, limit=50),
    "thread (biggest)": lambda c: board.thread(c, thread_id),
    "who_is_available": lambda c: board.available_members(c, me, thread_id=thread_id),
    "search": lambda c: board.search(c, me, "spacesheep"),
}


def time_it(fn, conn, n=60):
    fn(conn)                                     # warm
    ts = []
    for _ in range(n):
        t = time.perf_counter()
        fn(conn)
        ts.append((time.perf_counter() - t) * 1000)
    return statistics.median(ts), sorted(ts)[int(n * 0.95) - 1]


def post_once(c):
    with db.transaction(c):
        board.post(c, channel_id, me, "bench post", thread_id=thread_id)


print(f"\n{'path':32} {'SQLite p50':>11} {'p95':>7} {'Postgres p50':>13} {'p95':>7}")
for name, fn in {**cases, "post (a reply, committed)": post_once}.items():
    ls = time_it(fn, lite)
    try:
        ps = time_it(fn, pg)
        print(f"{name:32} {ls[0]:9.2f}ms {ls[1]:6.2f}ms {ps[0]:11.2f}ms {ps[1]:6.2f}ms")
    except sqlite3.OperationalError as e:
        print(f"{name:32} {ls[0]:9.2f}ms {ls[1]:6.2f}ms   needs a hand port: {str(e).splitlines()[0][:60]}")

# ---- how fast a commit wakes a waiting long poll
# SQLite today: ChangeWatcher.watch sleeps 100 ms, then reads PRAGMA data_version (its own connection).
lat = []
watch = sqlite_connect(work)
for _ in range(20):
    seen = watch.execute("PRAGMA data_version").fetchone()[0]
    done = threading.Event()
    woke = {}

    def watcher():
        while not done.is_set():
            time.sleep(0.1)
            if watch.execute("PRAGMA data_version").fetchone()[0] != seen:
                woke["t"] = time.perf_counter()
                return

    th = threading.Thread(target=watcher)
    th.start()
    time.sleep(0.013 * (_ % 8))                  # commits land anywhere in the 100 ms cycle
    t0 = time.perf_counter()
    post_once(lite)
    th.join(1)
    done.set()
    lat.append((woke.get("t", time.perf_counter()) - t0) * 1000)
print(f"\nwake on commit, SQLite (data_version every 100 ms, as ChangeWatcher): p50 {statistics.median(lat):.0f} ms, max {max(lat):.0f} ms")

# Postgres: LISTEN on a connection, the post's trigger NOTIFYs
listener = psycopg.connect(pgplugin.uri("mb_bench"), autocommit=True)
listener.execute("LISTEN mb_changes")
lat = []
for _ in range(20):
    got = threading.Event()

    def wait():
        for _ in listener.notifies(timeout=5, stop_after=1):
            got.set()

    th = threading.Thread(target=wait)
    th.start()
    time.sleep(0.02)
    t0 = time.perf_counter()
    post_once(pg)
    got.wait(5)
    lat.append((time.perf_counter() - t0) * 1000)
    th.join()
print(f"wake on commit, Postgres LISTEN/NOTIFY: p50 {statistics.median(lat):.1f} ms, max {max(lat):.1f} ms")
