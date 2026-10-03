"""The apps' /v1 reads, timed in process (FastAPI's TestClient, no network) on a board you give it:
channels, a channel's threads, a thread's posts, the inbox, events and who's available.

    uv run python bench/postgres/v1_reads.py DATA_DIR [--runs 200]
    MB_DATABASE_URL=postgresql://... uv run python bench/postgres/v1_reads.py DATA_DIR    # on Postgres

It writes to the board it's given (a token for its owner, and a few posts so there are events to
read): give it a copy. It uses only what core had before the Postgres port (create_app, admin, the
/v1 routes), so the same script times main and the port. docs/dev/postgres.md has the results."""

from __future__ import annotations

import argparse
import os
import statistics
import time
from pathlib import Path


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("data", type=Path)
    ap.add_argument("--runs", type=int, default=200)
    args = ap.parse_args()
    os.environ.setdefault("MB_STORAGE", "local")
    from fastapi.testclient import TestClient

    import messageboard
    from messageboard.server import admin, board, db
    from messageboard.server.app import create_app
    from messageboard.server.v1 import common
    from messageboard.server.v1.common import encode

    common.LIMITS.update({k: (1e9, 1e9) for k in common.LIMITS})      # (a token's rate limit: not timed)
    app = create_app(args.data)
    conn = db.connect(args.data / "board.db")
    me = conn.execute("SELECT id, handle FROM members WHERE kind = 'human' ORDER BY id LIMIT 1").fetchone()
    token = admin.create_token(conn, f"bench-{time.time():.0f}", "member", me["handle"])
    # the same few posts on every run, so there are events to read (a board copied before the event
    # log has none)
    general = conn.execute("SELECT id FROM channels WHERE name = 'general'").fetchone()[0]
    root = board.post(conn, general, me["id"], "bench: events to read", title="bench")
    for i in range(30):
        p = board.post(conn, general, me["id"], f"bench post {i}", thread_id=root)
        if i % 2:
            board.toggle_reaction(conn, p, me["id"], "👍")
    last = conn.execute("SELECT MAX(id) FROM events").fetchone()[0] or 0
    ch = conn.execute("""SELECT channel_id FROM messages WHERE thread_id IS NULL AND deleted = 0
                         GROUP BY channel_id ORDER BY COUNT(*) DESC LIMIT 1""").fetchone()[0]
    thr = conn.execute("""SELECT id FROM messages WHERE thread_id IS NULL AND deleted = 0 AND id != ?
                          ORDER BY reply_count DESC LIMIT 1""", (root,)).fetchone()[0]
    replies = conn.execute("SELECT reply_count FROM messages WHERE id = ?", (thr,)).fetchone()[0]
    c = TestClient(app)
    h = {"Authorization": f"Bearer {token}"}
    ws = "/v1/workspaces/ws_1"
    paths = {
        "channels": f"{ws}/channels",
        "a channel's threads": f"{ws}/channels/{encode('channel', ch)}/threads",
        "a thread's posts": f"{ws}/threads/{encode('thread', thr)}/posts",
        "the inbox": f"{ws}/inbox",
        "events (the last 45)": f"{ws}/events?after=evt_{max(0, last - 45)}",
        "who's available": f"{ws}/available",
    }
    backend = "postgres" if os.environ.get("MB_DATABASE_URL") else "sqlite"
    print(f"{backend}, core from {Path(messageboard.__file__).parent}")
    print(f"  {conn.execute('SELECT COUNT(*) FROM messages').fetchone()[0]} posts; the busiest channel's threads, "
          f"the thread with the most replies ({replies}); events {max(0, last - 45)}..{last}")
    for name, url in paths.items():
        for _ in range(10):
            r = c.get(url, headers=h)
            assert r.status_code == 200, (url, r.status_code, r.text[:300])
        ts = []
        for _ in range(args.runs):
            t = time.perf_counter()
            c.get(url, headers=h)
            ts.append((time.perf_counter() - t) * 1000)
        ts.sort()
        print(f"  {name:<22} p50 {statistics.median(ts):6.2f} ms   p95 {ts[int(len(ts) * 0.95)]:6.2f} ms")


if __name__ == "__main__":
    main()
