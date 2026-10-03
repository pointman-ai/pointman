"""The ported core on SQLite and on Postgres, side by side (docs/dev/postgres.md): the same synthetic
board built on each, then the hot paths timed through core's own code.

    uv run python bench/postgres/port_bench.py [--posts 12000]

Postgres comes from pgserver (a private cluster under the temp directory), or MB_BENCH_DATABASE_URL.
Nothing here reads a real board."""

from __future__ import annotations

import argparse
import os
import random
import statistics
import tempfile
import time
from pathlib import Path

from messageboard.server import board, db, decisions, pg

WORDS = ("deploy router postgres sqlite thread render loft light blue search index cursor event node stream "
         "vault secret machine agent session wake review version upload bucket shadow model gliner board").split()


def build(conn, posts: int, seed: int = 7) -> dict:
    rnd = random.Random(seed)
    people = [db.ensure_member(conn, f"person{i}", f"Person {i}", "human", None) for i in range(3)]
    agents = [db.ensure_member(conn, f"agent{i}", f"Agent {i}", "agent", None) for i in range(40)]
    channels = [board.create_channel(conn, f"chan-{i}", None, people[0]) for i in range(20)]
    roots: list[tuple[int, int]] = []
    biggest = None
    for n in range(posts):
        author = rnd.choice(people + agents)
        text = " ".join(rnd.choice(WORDS) for _ in range(rnd.randint(5, 40)))
        if n == 0 or rnd.random() < 0.08:
            ch = rnd.choice(channels)
            mid = board.post(conn, ch, author, text, title=" ".join(rnd.sample(WORDS, 3)))
            roots.append((ch, mid))
        else:
            ch, root = roots[-1] if rnd.random() < 0.5 else rnd.choice(roots)
            if biggest is None and len(roots) > 3:
                biggest = roots[2]
            if rnd.random() < 0.15 and biggest:
                ch, root = biggest
            mid = board.post(conn, ch, author, text + (" @person0" if rnd.random() < 0.05 else ""), thread_id=root)
        if rnd.random() < 0.2:
            board.toggle_reaction(conn, mid, rnd.choice(people + agents), rnd.choice("👍👀🎉"))
        if rnd.random() < 0.1:
            board.mark_thread_read(conn, mid, rnd.choice(people))
    return {"me": people[0], "thread": biggest[1]}


def timed(fn, n: int = 200) -> tuple[float, float]:
    for _ in range(5):
        fn()
    ts = []
    for _ in range(n):
        t = time.perf_counter()
        fn()
        ts.append((time.perf_counter() - t) * 1000)
    ts.sort()
    return statistics.median(ts), ts[int(len(ts) * 0.95)]


def run(path: Path, posts: int) -> dict[str, tuple[float, float]]:
    db.init(path)
    conn = db.connect(path)
    t = time.perf_counter()
    ids = build(conn, posts)
    built = time.perf_counter() - t
    me, thread = ids["me"], ids["thread"]
    rows = conn.execute("SELECT COUNT(*) FROM messages").fetchone()[0]
    replies = len(board.thread(conn, thread)[1])
    print(f"  built {rows} posts in {built:.1f} s; the thread timed has {replies} replies")
    eng = conn.execute("SELECT id FROM channels WHERE name = 'chan-0'").fetchone()[0]
    out = {
        "changes summary": timed(lambda: (board.change_summary(conn, me, feed_since=None, online_seconds=120),
                                          decisions.count(conn, me))),
        "a thread read": timed(lambda: board.thread(conn, thread)),
        "inbox": timed(lambda: board.inbox(conn, me, limit=50)),
        "search": timed(lambda: board.search(conn, me, "postgres router", 20)),
        "a post, committed": timed(lambda: board.post(conn, eng, me, "a timed post", thread_id=thread), 100),
    }
    conn.close()
    return out


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--posts", type=int, default=12000)
    args = ap.parse_args()
    results = {}
    with tempfile.TemporaryDirectory() as tmp:
        print("SQLite")
        results["SQLite"] = run(Path(tmp) / "sqlite" / "board.db", args.posts)
        url = os.environ.get("MB_BENCH_DATABASE_URL")
        if not url:
            import pgserver
            import psycopg

            srv = pgserver.get_server(str(Path(tempfile.gettempdir()) / "mb-pgbench"), cleanup_mode="stop")
            with psycopg.connect(srv.get_uri(), autocommit=True) as a:
                a.execute("DROP DATABASE IF EXISTS mb_bench WITH (FORCE)")
                a.execute("CREATE DATABASE mb_bench TEMPLATE template0 ENCODING 'UTF8' LC_COLLATE 'C'")
            url = psycopg.conninfo.make_conninfo(srv.get_uri(), dbname="mb_bench")
        print("Postgres")
        db.postgres_url_for = lambda path: url
        results["Postgres"] = run(Path(tmp) / "pg" / "board.db", args.posts)
        pg.close_pools()
    print(f"\n{'path':<20} {'SQLite p50 / p95':>20} {'Postgres p50 / p95':>22}")
    for k in results["SQLite"]:
        s, p = results["SQLite"][k], results["Postgres"][k]
        print(f"{k:<20} {s[0]:>9.2f} / {s[1]:>6.2f} ms {p[0]:>10.2f} / {p[1]:>6.2f} ms")


if __name__ == "__main__":
    main()
