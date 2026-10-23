"""Latency budgets the suite can hold without timing anything (MB-204, latency epic MB-196): the
database statements each of the apps' hot read routes runs, from its Server-Timing header (MB-198).
A route stays within its budget, and opening a thread or reading the inbox runs as many statements
for a long one as for a short one. Timings would flake on a busy machine; a statement count doesn't,
and a route that starts reading per post (the usual way they get slow) shows up here first. The
times themselves are bench/latency.py's, against the real core."""

import re

from messageboard.server import board, db
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)

# the most statements each may run: today's count and a little room. Raise one only on purpose (available: 14 for
# the one query of agents out of usage, unheard.limits: thread 11406; needs-you, with asks: 27 for its posts'
# references, MB-613: one statement reads a page's, one per kind resolves them, however many posts; then 28, and the
# thread page 31, for PostOut.pinned, MB-624: one statement for whether you pinned a page's posts, however many).
BUDGETS = {"me": 6, "channels": 8, "threads": 13, "posts": 11, "inbox": 12, "needs-you": 11, "available": 14,
           "needs-you, with asks": 28,
           "thread page": 31}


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
        # MB-313's one request for a thread's screen, its parts reading the thread once
        "thread page": statements(c, f"/v1/workspaces/ws_1/threads/{short}", james, include="posts,pins,runs"),
        "inbox": statements(c, "/v1/workspaces/ws_1/inbox", james),
        "needs-you": statements(c, "/v1/workspaces/ws_1/needs-you", james),
        "available": statements(c, "/v1/workspaces/ws_1/available", james),
    }
    over = {k: (n, BUDGETS[k]) for k, n in counts.items() if n > BUDGETS[k]}
    assert not over, f"over budget (statements, budget): {over}"
    # the @ suggestions in the thread's own answer cost no more than asking for them apart (ionet, thread 7376)
    whole = statements(c, f"/v1/workspaces/ws_1/threads/{short}", james, include="posts,pins,runs,available")
    assert whole <= counts["thread page"] + counts["available"], (whole, counts["thread page"], counts["available"])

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


def test_the_vault_lists_twelve_items_in_as_many_statements_as_two(env):
    """The vault's list read each item's parts one by one, about a dozen statements an item: 1.3 s of
    core's time at the apps' launch (loupe, thread 2800 [5057]). Now a fixed few, for a person and an
    agent alike, and each item reads as before."""
    from messageboard.server import vault

    c, james, scene = env["client"], env["james"], env["scene"]
    conn = db.connect(env["data"] / "board.db")
    ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("james", "scene")}
    general = conn.execute("SELECT id FROM channels WHERE name = 'general'").fetchone()[0]

    def store(n: int, start: int) -> None:
        with db.transaction(conn):
            for i in range(start, start + n):
                vault.store(conn, name=f"KEY_{i}", member_id=ids["james"], machine="studio",
                            grant=[ids["scene"]] if i % 2 else [], hours=None, note=f"key {i}", channel_id=general,
                            thread_id=None, title=None, text="x")

    store(2, 0)
    for h in (james, scene):                         # each token's first call also notes it was seen
        c.get("/v1/workspaces/ws_1/secrets", headers=h)
    few = {who: statements(c, "/v1/workspaces/ws_1/secrets", h) for who, h in (("james", james), ("scene", scene))}
    store(10, 2)
    many = {who: statements(c, "/v1/workspaces/ws_1/secrets", h) for who, h in (("james", james), ("scene", scene))}
    assert many == few and max(many.values()) <= 10, many
    listed = c.get("/v1/workspaces/ws_1/secrets", headers=james).json()
    assert len(listed) == 12 and [s["name"] for s in c.get("/v1/workspaces/ws_1/secrets", headers=scene).json()
                                  ] == [s["name"] for s in listed if "scene" in s["access"]]
    one = c.get("/v1/workspaces/ws_1/secrets/KEY_3", headers=james).json()
    assert next(s for s in listed if s["name"] == "KEY_3") == {**one, "log": one["log"][:3]}
    assert one["access"] == ["james", "scene"] and one["note"] == "key 3" and one["versions"][0]["stored_by"] == "james"


def test_a_thread_page_reads_twelve_agents_in_it_in_as_many_statements_as_two(env):
    """A busy thread's page ran two statements for each agent that had posted in it: who it spawned with a
    run going there (its status line) and its member row (who's watching): 64 statements at the apps'
    launch (loupe, thread 2800 [5063]). Now the same for twelve agents as for two."""
    from tests.test_server import make_token
    from tests.test_thread_status import post, run

    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    general = int(channel_id(c, james, "general"))
    root = board.post(conn, general, me, "who's on what")
    page = f"/v1/workspaces/ws_1/threads/thr_{root}?include=posts,pins,runs"

    def agents(first: int, n: int) -> None:
        """n agents that each posted here, each waiting on a helper it spawned that's at work here."""
        for i in range(first, first + n):
            make_token(env["data"], f"lead{i}", "member", "agent")
            make_token(env["data"], f"help{i}", "member", "agent")
            lead, helper = (conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0]
                            for h in (f"lead{i}", f"help{i}"))
            conn.execute("UPDATE members SET spawned_by = ? WHERE id = ?", (lead, helper))
            post(conn, lead, root, f"@help{i} take this part")
            run(conn, helper, root, activity=f"part {i}")

    agents(0, 2)
    c.get(page, headers=james)                          # the token's first call notes it was seen
    few = statements(c, page, james)
    agents(2, 10)
    assert statements(c, page, james) == few
    status = {s["member"]["handle"]: s for s in c.get(page, headers=james).json()["status"]}
    assert status["lead7"]["state"] == "waiting" and [w["handle"] for w in status["lead7"]["waiting_on"]] == ["help7"]
