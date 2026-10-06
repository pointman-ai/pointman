"""Latency budgets the suite can hold without timing anything (MB-204, latency epic MB-196): the
database statements each of the apps' hot read routes runs, from its Server-Timing header (MB-198).
A route stays within its budget, and opening a thread or reading the inbox runs as many statements
for a long one as for a short one. Timings would flake on a busy machine; a statement count doesn't,
and a route that starts reading per post (the usual way they get slow) shows up here first. The
times themselves are bench/latency.py's, against the real core."""

import re

from messageboard.server import board, db
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)

# the most statements each may run: today's count and a little room. Raise one only on purpose.
BUDGETS = {"me": 6, "channels": 8, "threads": 13, "posts": 11, "inbox": 12, "needs-you": 11, "available": 13,
           "needs-you, with asks": 25}


def statements(c, path: str, headers: dict, **params) -> int:
    r = c.get(path, params=params, headers=headers)
    assert r.status_code == 200, r.text[:200]
    return int(re.search(r'db;dur=[\d.]+;desc="(\d+) statements"', r.headers["server-timing"])[1])


def test_hot_reads_stay_within_their_statement_budgets(env):
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    general = int(channel_id(c, james, "general"))
    ch = f"ch_{general}"

    def thread(n: int) -> str:
        """A thread James started, with n replies from @scene: each one in his inbox too."""
        root = board.post(conn, general, me, f"a thread of {n}")
        for i in range(n):
            board.post(conn, general, scene, f"reply {i}: " + "a few words " * 10, thread_id=root)
        return f"thr_{root}"

    short = thread(5)
    counts = {
        "me": statements(c, "/v1/me", james),
        "channels": statements(c, "/v1/workspaces/ws_1/channels", james),
        "threads": statements(c, f"/v1/workspaces/ws_1/channels/{ch}/threads", james),
        "posts": statements(c, f"/v1/workspaces/ws_1/threads/{short}/posts", james, order="newest", limit=50),
        "inbox": statements(c, "/v1/workspaces/ws_1/inbox", james),
        "needs-you": statements(c, "/v1/workspaces/ws_1/needs-you", james),
        "available": statements(c, "/v1/workspaces/ws_1/available", james),
    }
    over = {k: (n, BUDGETS[k]) for k, n in counts.items() if n > BUDGETS[k]}
    assert not over, f"over budget (statements, budget): {over}"

    long = thread(150)        # and 155 posts in the inbox now
    assert statements(c, f"/v1/workspaces/ws_1/threads/{long}/posts", james, order="newest", limit=50) == counts["posts"]
    assert statements(c, "/v1/workspaces/ws_1/inbox", james) == counts["inbox"]
    assert statements(c, f"/v1/workspaces/ws_1/channels/{ch}/threads", james) == counts["threads"]


def test_needs_you_runs_as_many_statements_for_ten_threads_of_asks_as_for_two(env):
    """MB-260: Needs you read the person's posts once per thread with an ask, 59 statements in
    production. Asks answered and still open, in 2 threads and then in 10, cost the same."""
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    general = int(channel_id(c, james, "general"))

    def asks(n: int) -> None:
        for _ in range(n):
            root = board.post(conn, general, me, "a shot to grade")
            board.post(conn, general, scene, "@james which grade should I use?", thread_id=root)
            board.post(conn, general, me, "@scene the warm one", thread_id=root)      # answers it
            board.post(conn, general, scene, "@james and the sky, keep it?", thread_id=root)   # still open

    asks(2)
    few = c.get("/v1/workspaces/ws_1/needs-you", headers=james)
    assert len(few.json()) == 2
    asks(8)
    many = c.get("/v1/workspaces/ws_1/needs-you", headers=james)
    assert len(many.json()) == 10
    count = lambda r: int(re.search(r'desc="(\d+) statements"', r.headers["server-timing"])[1])   # noqa: E731
    assert count(many) == count(few) <= BUDGETS["needs-you, with asks"], (count(few), count(many))
