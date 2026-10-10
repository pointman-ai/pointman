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
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Loft", "text": "Too blue?"},
               headers=james).json()
    return t["id"], c.get(E, params={"after": "evt_0", "limit": 500}, headers=james).json()["next"]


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
    assert [e["type"] for e in every["items"]] == ["work.updated", "thread.present"]
    some = c.get(E, params={"after": after, "except": "work.updated, run.updated"}, headers=james).json()
    assert [e["type"] for e in some["items"]] == ["thread.present"] and some["next"] == every["next"]
    # only skipped ones since: nothing, with the cursor past them, even from a long poll
    happened(env, "work.updated", scene_id(env))
    began = time.monotonic()
    page = c.get(E, params={"after": every["next"], "except": "work.updated", "wait": 1}, headers=james).json()
    assert page["items"] == [] and int(page["next"][4:]) > int(every["next"][4:]) and time.monotonic() - began >= 0.9
    assert c.get(E, params={"after": page["next"]}, headers=james).json()["items"] == []
    too_many = ",".join(f"k{i}.x" for i in range(40))
    assert c.get(E, params={"after": after, "except": too_many}, headers=james).status_code == 400


def test_kinds_that_can_wait_gather_and_a_post_answers_at_once(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    tid, after = thread(env)
    batch = {"batch": "thread.status,thread.present,run.updated"}
    # only those: they come together once they've gathered for batch_wait
    happened(env, "thread.present", int(tid[4:]))
    timer = threading.Timer(0.3, happened, (env, "thread.status", int(tid[4:])))
    timer.start()
    began = time.monotonic()
    page = c.get(E, params={"after": after, "wait": 20, "batch_wait": 1.5, **batch}, headers=james).json()
    took = time.monotonic() - began
    timer.join()
    assert [e["type"] for e in page["items"]] == ["thread.present", "thread.status"], page
    assert 1.4 <= took < 12, took
    # one of them, then a post: the post answers at once, with what had gathered
    happened(env, "thread.present", int(tid[4:]))
    timer = threading.Timer(0.5, lambda: c.post(f"/v1/workspaces/ws_1/threads/{tid}/posts", json={"text": "warmer"},
                                                headers=scene))
    timer.start()
    began = time.monotonic()
    page = c.get(E, params={"after": page["next"], "wait": 25, "batch_wait": 20, **batch}, headers=james).json()
    took = time.monotonic() - began
    timer.join()
    kinds = [e["type"] for e in page["items"]]
    assert kinds[0] == "thread.present" and "post.created" in kinds and took < 15, (kinds, took)
    # without `wait`, nothing waits; without `batch`, nothing gathers
    happened(env, "thread.present", int(tid[4:]))
    began = time.monotonic()
    assert len(c.get(E, params={"after": page["next"], **batch}, headers=james).json()["items"]) == 1
    assert len(c.get(E, params={"after": page["next"], "wait": 20}, headers=james).json()["items"]) == 1
    assert time.monotonic() - began < 10
