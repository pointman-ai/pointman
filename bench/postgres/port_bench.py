"""The ported core on SQLite and on Postgres, side by side (docs/dev/postgres.md): the same synthetic
board built on each, then the hot paths timed through core's own code.

    uv run python bench/postgres/port_bench.py [--posts 12000]

Postgres comes from pgserver (a private cluster under the temp directory), or MB_BENCH_DATABASE_URL.
Nothing here reads a real board."""

from __future__ import annotations

import argparse
import asyncio
import os
import random
import statistics
import tempfile
import time
from pathlib import Path

from messageboard.server import board, db, pg, replies

WORDS = ("deploy router postgres sqlite thread render loft light blue search index cursor event node stream "
         "vault secret machine agent session wake review version upload bucket shadow model gliner board").split()


def build(conn, posts: int, seed: int = 7) -> dict:
    """Channels of posts, some of them with threads of replies: about 8% of posts start a thread, the rest
    reply in one (the newest, or any), and one thread takes 4% of all replies."""
    rnd = random.Random(seed)
    people = [db.ensure_member(conn, f"person{i}", f"Person {i}", "human", None) for i in range(3)]
    agents = [db.ensure_member(conn, f"agent{i}", f"Agent {i}", "agent", None) for i in range(40)]
    channels = [board.create_channel(conn, 1, f"chan-{i}", people[0]) for i in range(20)]
    roots: list[tuple[int, int]] = []       # (channel, the post a thread is in)
    biggest = None
    for n in range(posts):
        author = rnd.choice(people + agents)
        text = " ".join(rnd.choice(WORDS) for _ in range(rnd.randint(5, 40)))
        if rnd.random() < 0.003:
            text += " kubernetes"           # a word few posts have, as most searches are
        if n == 0 or rnd.random() < 0.08:
            ch = rnd.choice(channels)
            mid = board.post(conn, ch, author, text)
            roots.append((ch, mid))
            root = None
        else:
            ch, root = roots[-1] if rnd.random() < 0.5 else rnd.choice(roots)
            if biggest is None and len(roots) > 3:
                biggest = roots[2]
            if rnd.random() < 0.04 and biggest:
                ch, root = biggest
            mid = board.post(conn, ch, author, text + (" @person0" if rnd.random() < 0.05 else ""), in_thread=root)
        if rnd.random() < 0.2:
            board.toggle_reaction(conn, mid, rnd.choice(people + agents), rnd.choice("👍👀🎉"))
        if rnd.random() < 0.1:              # someone reads up to here
            if root is None:
                board.read_channel(conn, ch, rnd.choice(people), mid)
            else:
                replies.read(conn, rnd.choice(people), root, mid)
    for ch in channels:                     # the person reads their channels, and most threads, as people do
        board.read_channel(conn, ch, people[0])
    for _, root in roots:
        if rnd.random() < 0.95:
            replies.read(conn, people[0], root)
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


def run(path: Path, posts: int, given: bool = False) -> dict[str, tuple[float, float]]:
    db.init(path)
    conn = db.connect(path)
    if given:       # a board you gave (--board): its owner, and its thread with the most replies
        me = conn.execute("SELECT id FROM members WHERE kind = 'human' ORDER BY id LIMIT 1").fetchone()[0]
        thread = conn.execute("SELECT id FROM messages WHERE in_thread IS NULL AND deleted = 0 "
                              "ORDER BY reply_count DESC LIMIT 1").fetchone()[0]
        built = 0.0
    else:
        t = time.perf_counter()
        ids = build(conn, posts)
        built = time.perf_counter() - t
        me, thread = ids["me"], ids["thread"]
    if db.is_postgres(conn):
        conn.execute("ANALYZE")       # (autovacuum would, within a minute or so)
    rows = conn.execute("SELECT COUNT(*) FROM messages").fetchone()[0]
    replies = len(board.thread(conn, thread)[1])
    print(f"  {'a given board' if given else 'built'}: {rows} posts" + ("" if given else f" in {built:.1f} s")
          + f"; the thread timed has {replies} replies")
    eng = conn.execute("SELECT channel_id FROM messages WHERE id = ?", (thread,)).fetchone()[0]
    out = {
        "a thread read": timed(lambda: board.thread(conn, thread)),
        "inbox": timed(lambda: board.inbox(conn, me, limit=50)),
        "search, a rare word": timed(lambda: board.search(conn, me, "kubernetes", 20)),
        "search, common words": timed(lambda: board.search(conn, me, "postgres router", 20)),
        "a post, committed": timed(lambda: board.post(conn, eng, me, "a timed post", in_thread=thread), 100),
    }
    out["a post waking the long polls"] = asyncio.run(wake_latency(path, conn, eng, me, thread))
    conn.close()
    return out


async def wake_latency(path, conn, channel: int, me: int, thread: int, n: int = 30) -> tuple[float, float]:
    """From a post's last commit to the change feed waking (what ChangeWatcher hands the long polls)."""
    feed = db.changes(path).__aiter__()
    ts = []
    for i in range(n + 2):
        waiting = asyncio.ensure_future(feed.__anext__())
        await asyncio.sleep(0.25)             # settled: nothing else pending
        await asyncio.to_thread(board.post, conn, channel, me, "a post for the feed", in_thread=thread)
        t = time.perf_counter()
        await waiting
        if i >= 2:
            ts.append((time.perf_counter() - t) * 1000)
    await feed.aclose()
    ts.sort()
    return statistics.median(ts), ts[int(len(ts) * 0.95)]


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--posts", type=int, default=12000)
    ap.add_argument("--board", type=Path, help="time a copy of this board.db instead of a synthetic one "
                                               "(it's only read: copied, and copied into Postgres)")
    args = ap.parse_args()
    results = {}
    with tempfile.TemporaryDirectory() as tmp:
        print("SQLite")
        if args.board:
            import shutil

            (Path(tmp) / "sqlite").mkdir()
            shutil.copyfile(args.board, Path(tmp) / "sqlite" / "board.db")
        results["SQLite"] = run(Path(tmp) / "sqlite" / "board.db", args.posts, given=bool(args.board))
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
        if args.board:
            from messageboard.server import pgcopy

            pgcopy.copy_board(args.board, url, replace=True, log=lambda _: None)
        db.postgres_url_for = lambda path: url
        results["Postgres"] = run(Path(tmp) / "pg" / "board.db", args.posts, given=bool(args.board))
        pg.close_pools()
    print(f"\n{'path':<30} {'SQLite p50 / p95':>20} {'Postgres p50 / p95':>22}")
    for k in results["SQLite"]:
        s, p = results["SQLite"][k], results["Postgres"][k]
        print(f"{k:<30} {s[0]:>9.2f} / {s[1]:>6.2f} ms {p[0]:>10.2f} / {p[1]:>6.2f} ms")


if __name__ == "__main__":
    main()
