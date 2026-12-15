"""A keyed post's answer (its requestId, or an Idempotency-Key header: v1 conversations.once) holds its words: a retry
gets it for a day, then it goes, and it goes at once with the post when the post is deleted (MB-652;
pointman.ai/privacy, "How long we keep it")."""

import pytest

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_deleted_words import anywhere
from tests.test_typed_conversations import new_channel, new_post, ok

WS = "/v1/workspaces/ws_1"


def answers(conn) -> list[tuple]:
    return [tuple(r) for r in conn.execute("SELECT key, post_id FROM idempotency ORDER BY key")]


def test_a_retry_gets_the_same_answer_and_a_deleted_post_takes_its_answer_with_it(env):
    c, james = env["client"], env["james"]
    ch = new_channel(c, james, "Launch", "first")["id"]
    first = new_post(c, james, ch, "the jabberwonk launch is friday", requestId="k-reply")
    again = new_post(c, james, ch, "the jabberwonk launch is friday", requestId="k-reply")
    keyed = new_channel(c, james, "Keyed", "the snickerblat plan", requestId="k-channel")
    conn = db.connect(env["data"] / "board.db")
    try:
        pid = int(first["id"].removeprefix("post_"))
        root = int(keyed["lastPost"]["id"].removeprefix("post_"))
        assert again["id"] == first["id"]                                   # the retry made nothing new
        assert conn.execute("SELECT COUNT(*) FROM messages WHERE body LIKE '%jabberwonk%'").fetchone()[0] == 1
        assert answers(conn) == [("k-channel", root), ("k-reply", pid)]
        assert "idempotency.response" in anywhere(conn, "jabberwonk")
        ok(c.delete(f"{WS}/posts/{first['id']}", headers=james))
        ok(c.delete(f"{WS}/posts/post_{root}", headers=james))           # a channel's first post
        assert answers(conn) == []
        assert anywhere(conn, "jabberwonk") == [] and anywhere(conn, "snickerblat") == []
    finally:
        conn.close()


def test_answers_go_after_their_day_and_a_retry_within_it_still_gets_its_answer(env):
    c, james = env["client"], env["james"]
    ch = new_channel(c, james, "Launch", "first")["id"]
    old = new_post(c, james, ch, "an old one", requestId="k-old")
    fresh = new_post(c, james, ch, "a fresh one", requestId="k-fresh")
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE idempotency SET created_at = created_at - ? WHERE key = 'k-old'",
                     (db.IDEMPOTENT_SECONDS + 60,))
        db.prune_events(conn)                                               # the janitor's hourly pass
        assert [k for k, _ in answers(conn)] == ["k-fresh"]
        assert new_post(c, james, ch, "a fresh one", requestId="k-fresh")["id"] == fresh["id"]
        assert conn.execute("SELECT COUNT(*) FROM messages WHERE body = 'a fresh one'").fetchone()[0] == 1
        assert old["id"]
    finally:
        conn.close()


def test_a_retry_sent_while_the_first_is_still_writing_waits_for_it_and_gets_its_answer(env):
    """A node resending a call after its stream dropped can reach core while the first is still being made: the retry
    waits for the writer lock and gets the first answer, never a second post. No row stands for the key until the
    answer is written, in the same transaction as what it answers."""
    import threading
    import time
    from types import SimpleNamespace

    from messageboard.server.v1.conversations import once

    path = env["data"] / "board.db"
    a, b, look = db.connect(path), db.connect(path), db.connect(path)
    p, made, first, writing = SimpleNamespace(member_id=1), [], [], threading.Event()

    def make_first():
        writing.set()
        time.sleep(0.5)                                                  # still writing when the retry comes
        made.append("first")
        return {"id": "post_1"}

    try:
        t = threading.Thread(target=lambda: first.append(once(a, p, "k-retry", make_first)))
        t.start()
        assert writing.wait(5)
        assert look.execute("SELECT response FROM idempotency WHERE key = 'k-retry'").fetchone() is None
        again = once(b, p, "k-retry", lambda: made.append("retry") or {"id": "post_2"})
        t.join(5)
        assert made == ["first"] and again == first[0] == {"id": "post_1"}
    finally:
        for conn in (a, b, look):
            conn.close()


def test_a_first_call_that_fails_leaves_no_answer_so_the_retry_makes_it(env):
    from types import SimpleNamespace

    from messageboard.server.v1.conversations import once

    conn = db.connect(env["data"] / "board.db")
    p = SimpleNamespace(member_id=1)

    def fails():
        raise RuntimeError("core fell over mid-write")

    try:
        with pytest.raises(RuntimeError):
            once(conn, p, "k-failed", fails)
        assert conn.execute("SELECT COUNT(*) FROM idempotency WHERE key = 'k-failed'").fetchone()[0] == 0
        assert once(conn, p, "k-failed", lambda: {"id": "post_3"}) == {"id": "post_3"}
        assert once(conn, p, "k-failed", lambda: {"id": "post_4"}) == {"id": "post_3"}
    finally:
        conn.close()


def count(env, sql: str) -> int:
    conn = db.connect(env["data"] / "board.db")
    try:
        return conn.execute(sql).fetchone()[0]
    finally:
        conn.close()


def raced(env, make) -> list:
    """Two calls with one request_id, both past the quick read and waiting for the writer lock (a node's resend
    racing the first): their answers."""
    import threading
    import time

    hold = db.connect(env["data"] / "board.db")
    out: list = []
    try:
        hold.begin()                                                     # the writer lock, held while both arrive
        calls = [threading.Thread(target=lambda: out.append(make())) for _ in range(2)]
        for t in calls:
            t.start()
        time.sleep(1)
        hold.rollback()
        for t in calls:
            t.join(10)
    finally:
        hold.close()
    assert len(out) == 2
    return out


@pytest.mark.both_cores
def test_two_calls_with_one_key_that_both_wait_for_the_writer_lock_make_one_channel(env):
    """Both cores: two CreateChannel calls with one request_id make one channel and answer the same one."""
    c, james = env["client"], env["james"]
    out = raced(env, lambda: new_channel(c, james, "Retried", requestId="k-race"))
    assert out[0]["id"] == out[1]["id"]
    assert count(env, "SELECT COUNT(*) FROM channels WHERE name = 'Retried'") == 1


@pytest.mark.both_cores
def test_two_calls_with_one_key_that_both_wait_for_the_writer_lock_make_one_job(env):
    """Both cores: the same for CreateJob (an extension's command: the Rust core makes it itself, jobs.rs)."""
    c, james = env["client"], env["james"]
    jobs = "/v1/workspaces/ws_1/jobs"
    job = {"kind": "resolve_render", "params": {"extension": {"timeline": "Cut 2"}}}
    out = raced(env, lambda: c.post(jobs, headers=james, json={"job": job, "requestId": "k-race"}).json()["job"])
    assert out[0]["id"] == out[1]["id"]
    assert len(c.get(jobs, headers=james, params={"kind": "resolve_render"}).json()["jobs"]) == 1
