"""A keyed post's answer (its requestId, or an Idempotency-Key header: v1 conversations.once) holds its words: a retry
gets it for a day, then it goes, and it goes at once with the post when the post is deleted (MB-652;
pointman.ai/privacy, "How long we keep it")."""

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_deleted_words import anywhere
from tests.test_v1 import new_post, new_thread, ok

WS = "/v1/workspaces/ws_1"


def answers(conn) -> list[tuple]:
    return [tuple(r) for r in conn.execute("SELECT key, post_id FROM idempotency ORDER BY key")]


def test_a_retry_gets_the_same_answer_and_a_deleted_post_takes_its_answer_with_it(env):
    c, james = env["client"], env["james"]
    tid = new_thread(c, james, "Launch", "first")["id"]["value"]
    first = new_post(c, james, tid, "the jabberwonk launch is friday", requestId="k-reply")
    again = new_post(c, james, tid, "the jabberwonk launch is friday", requestId="k-reply")
    thread = new_thread(c, james, "Keyed", "the snickerblat plan", requestId="k-thread")
    conn = db.connect(env["data"] / "board.db")
    try:
        pid = int(first["id"]["value"].removeprefix("post_"))
        root = int(thread["id"]["value"].removeprefix("thr_"))
        assert again["id"] == first["id"]                                   # the retry made nothing new
        assert conn.execute("SELECT COUNT(*) FROM messages WHERE body LIKE '%jabberwonk%'").fetchone()[0] == 1
        assert answers(conn) == [("k-reply", pid), ("k-thread", root)]
        assert "idempotency.response" in anywhere(conn, "jabberwonk")
        ok(c.delete(f"{WS}/posts/{first['id']['value']}", headers=james))
        ok(c.delete(f"{WS}/posts/post_{root}", headers=james))           # a thread's first post
        assert answers(conn) == []
        assert anywhere(conn, "jabberwonk") == [] and anywhere(conn, "snickerblat") == []
    finally:
        conn.close()


def test_answers_go_after_their_day_and_a_retry_within_it_still_gets_its_answer(env):
    c, james = env["client"], env["james"]
    tid = new_thread(c, james, "Launch", "first")["id"]["value"]
    old = new_post(c, james, tid, "an old one", requestId="k-old")
    fresh = new_post(c, james, tid, "a fresh one", requestId="k-fresh")
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE idempotency SET created_at = created_at - ? WHERE key = 'k-old'",
                     (db.IDEMPOTENT_SECONDS + 60,))
        db.prune_events(conn)                                               # the janitor's hourly pass
        assert [k for k, _ in answers(conn)] == ["k-fresh"]
        assert new_post(c, james, tid, "a fresh one", requestId="k-fresh")["id"] == fresh["id"]
        assert conn.execute("SELECT COUNT(*) FROM messages WHERE body = 'a fresh one'").fetchone()[0] == 1
        assert old["id"]
    finally:
        conn.close()
