"""What an app asks of the events long poll (v1/events.py; ionet, thread 7376 [7455]): kinds it never wants
are left out with the cursor moving past them (`except`), and kinds that can wait gather into one page every
few seconds (`batch`) while a post still answers at once."""

import threading
import time

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)

E = "/v1/workspaces/ws_1/events"


def thread(env) -> tuple[str, str]:
    """A thread in #general: (its id, the cursor from just after it)."""
    c, james = env["client"], env["james"]
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()["channels"]
                   if ch.get("name") == "general")
    t = c.post("/v1/workspaces/ws_1/threads", json={"channel": general, "title": "Loft",
                                                    "blocks": [{"text": {"markdown": "Too blue?"}}]},
               headers=james).json()["thread"]
    return t["id"]["value"], c.get(E, headers=james).json()["next"]["value"]


def kinds(page: dict) -> list[str]:
    """Each event's kind: its payload's JSON name (threadPresent)."""
    return [next(k for k in e if k not in {"id", "time", "workspace", "channel", "thread"})
            for e in page.get("events", [])]


def happened(env, kind: str, subject: int) -> None:
    """An event as the database's triggers write one."""
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("INSERT INTO events (at, workspace_id, kind, subject) VALUES (?, 1, ?, ?)",
                     (time.time(), kind, subject))
    finally:
        conn.close()


def scene_id(env) -> int:
    conn = db.connect(env["data"] / "board.db")
    try:
        return conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    finally:
        conn.close()


def test_kinds_an_app_never_wants_are_left_out_and_the_cursor_moves_past_them(env):  # noqa: F811
    c, james = env["client"], env["james"]
    tid, after = thread(env)
    happened(env, "work.updated", scene_id(env))
    happened(env, "thread.present", int(tid[4:]))
    every = c.get(E, params={"after": after}, headers=james).json()
    assert kinds(every) == ["workUpdated", "threadPresent"]
    some = c.get(E, params={"after": after, "skip": ["work_updated", "run_updated"]}, headers=james).json()
    assert kinds(some) == ["threadPresent"] and some["next"] == every["next"]
    # only skipped ones since: nothing, with the cursor past them, even from a long poll
    happened(env, "work.updated", scene_id(env))
    began = time.monotonic()
    page = c.get(E, params={"after": every["next"]["value"], "skip": "work_updated", "wait": "1s"},
                 headers=james).json()
    assert kinds(page) == [] and int(page["next"]["value"][4:]) > int(every["next"]["value"][4:])
    assert time.monotonic() - began >= 0.9
    assert kinds(c.get(E, params={"after": page["next"]["value"]}, headers=james).json()) == []
    too_many = [f"k{i}_x" for i in range(40)]
    assert c.get(E, params={"after": after, "skip": too_many}, headers=james).status_code == 422


def test_kinds_that_can_wait_gather_and_a_post_answers_at_once(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    tid, after = thread(env)
    batch = {"batch": ["thread_status", "thread_present", "run_updated"]}
    # only those: they come together once they've gathered for batch_wait
    happened(env, "thread.present", int(tid[4:]))
    timer = threading.Timer(0.3, happened, (env, "thread.status", int(tid[4:])))
    timer.start()
    began = time.monotonic()
    page = c.get(E, params={"after": after, "wait": "20s", "batch_wait": "1.5s", **batch}, headers=james).json()
    took = time.monotonic() - began
    timer.join()
    assert kinds(page) == ["threadPresent", "threadStatus"], page
    assert 1.4 <= took < 12, took
    # one of them, then a post: the post answers at once, with what had gathered
    happened(env, "thread.present", int(tid[4:]))
    timer = threading.Timer(0.5, lambda: c.post("/v1/workspaces/ws_1/posts", headers=scene, json={
        "thread": {"value": tid}, "blocks": [{"text": {"markdown": "warmer"}}]}))
    timer.start()
    began = time.monotonic()
    page = c.get(E, params={"after": page["next"]["value"], "wait": "25s", "batch_wait": "20s", **batch},
                 headers=james).json()
    took = time.monotonic() - began
    timer.join()
    got = kinds(page)
    assert got[0] == "threadPresent" and "postCreated" in got and took < 15, (got, took)
    # without `wait`, nothing waits; without `batch`, nothing gathers
    happened(env, "thread.present", int(tid[4:]))
    began = time.monotonic()
    assert len(kinds(c.get(E, params={"after": page["next"]["value"], **batch}, headers=james).json())) == 1
    assert len(kinds(c.get(E, params={"after": page["next"]["value"], "wait": "20s"}, headers=james).json())) == 1
    assert time.monotonic() - began < 10
