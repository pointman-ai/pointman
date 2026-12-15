"""ListEvents on both cores (MB-1071, crates/pointman-core/src/events.rs): with MB_TEST_CORE=rust each page the Rust
core draws is checked against Python's for the same request on the same database; its long poll is woken by
mb_events and holds no connection while it waits; and a page with a kind it doesn't draw yet is Python's, whole."""

import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import httpx
import pytest

from messageboard.server import db
from tests import both_cores
from tests.fake_waker import open_run
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_ext_commands import claim_and_finish, installed, tally  # noqa: F401  (tally is a fixture)
from tests.test_needs import bind
from tests.test_node_owner_reads import as_owner
from tests.test_rust_attention import ms, ok, one, post
from tests.test_today import add

pytestmark = pytest.mark.both_cores

W = "/v1/workspaces/ws_1"
E = f"{W}/events"
# kinds the Rust core doesn't draw (events.rs DRAWN) that these tests' changes make too: skipped, so each page is
# Rust's whole (at most 32 a request)
UNDRAWN = ["channel_created", "channel_updated", "channel_members", "channel_present", "channel_status",
           "group_updated", "question_updated", "permission_updated", "pin_added", "pin_removed", "member_created",
           "member_updated", "agent_updated", "node_updated", "extension_updated", "item_created", "item_updated",
           "item_moved", "project_updated", "needs_you_changed", "approval_created", "approval_updated",
           "layout_updated", "config_updated", "device_updated"]


def answered(r) -> str:
    """Which core answered (x-pointman-core): Python's alone when the test runs on Python."""
    return r.headers.get("x-pointman-core", "python")


def same(c, who, **params) -> dict:
    """A page of events; on the Rust core, Rust's and the same as Python's core gives for the request."""
    for _ in range(5):   # an event written between the two reads (a late Today ring): both again
        r = c.get(E, params=params, headers=who)
        got = ok(r)
        if not both_cores.LIVE:
            return got
        (core,) = both_cores.LIVE.values()
        assert answered(r) == "rust", got
        python = httpx.get(core.python.url + E, params=params, headers=who)
        assert answered(python) == "python"
        if ms(got) == ms(python.json()):
            return got
        time.sleep(0.3)
    assert ms(got) == ms(python.json())
    return got


def cursor(c, who) -> str:
    return same(c, who)["next"]["id"]


def kinds(page) -> list[str]:
    return [next(k for k in e if k not in {"id", "time", "workspace", "channel", "inThread"})
            for e in page.get("events", [])]


def channel(c, who, name="Loft") -> str:
    return ok(c.post(f"{W}/channels", headers=who, json={"name": name}), 201)["channel"]["id"]


def later(seconds: float, act) -> threading.Thread:
    t = threading.Timer(seconds, act)
    t.start()
    return t


def test_each_kind_drawn_here_is_the_same_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    ch = channel(c, scene)
    start = cursor(c, james)
    root = post(c, scene, ch, "@james too blue?")
    reply = post(c, scene, root, "warmer")
    ok(c.post(f"{W}/posts/{reply}/reactions", headers=james, json={"emoji": "👍"}), 201)
    ok(c.patch(f"{W}/posts/{reply}", headers=scene, json={"blocks": [{"text": {"markdown": "warmer, please"}}]}))
    gone = post(c, james, ch, "wrong channel")
    ok(c.delete(f"{W}/posts/{gone}", headers=james))
    ok(c.post(f"{W}/follows", headers=james, json={"post": {"id": root}}), 201)
    last = post(c, scene, root, "and the floor")
    ok(c.patch(f"{W}/threads/{root}/readState", headers=james, json={"through": {"id": last}}))
    ok(c.patch(f"{W}/channels/{ch}/readState", headers=james, json={}))
    add(c, james, "Pick the blue")
    open_run(env["data"], "scene", int(root.split("_")[1]))
    page = same(c, james, after=start, limit=500, skip=UNDRAWN)
    assert {"postCreated", "postEdited", "postDeleted", "reactionChanged", "threadRead", "threadUpdated",
            "followUpdated", "channelRead", "todayUpdated", "runUpdated", "workUpdated"} <= set(kinds(page))
    # a reply's event is in its thread; badges come with what changes them
    created = [e for e in page["events"] if "postCreated" in e]
    assert created[1]["inThread"] == {"id": root} and "counts" in created[0]["postCreated"]
    # each reader as they may see it: scene's own page too, and a page at a time
    same(c, scene, after=start, limit=500, skip=UNDRAWN)
    seen, at = [], start
    while True:
        part = same(c, james, after=at, limit=3, skip=UNDRAWN)
        seen += part.get("events", [])
        if part["next"]["id"] == at or not part.get("events"):
            break
        at = part["next"]["id"]
    end = int(page["next"]["id"][4:])  # what's written since (a late Today ring) isn't in the page
    assert [e["id"] for e in seen if int(e["id"][4:]) <= end] == [e["id"] for e in page["events"]]


def test_jobs_on_both_cores(tally):  # noqa: F811
    env, c, james = tally, tally["client"], tally["james"]
    installed(env)
    start = cursor(c, james)
    post(c, env["iphone"], channel(c, james), "/tally bump 3")
    claim_and_finish(env, "tally.bump", status="done", result={"text": "Counted 3."})
    assert "jobUpdated" in kinds(same(c, james, after=start, skip=UNDRAWN))


def test_where_to_start_skipping_and_a_gap(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = channel(c, scene)
    first = same(c, james)
    assert not first.get("events") and first["next"]["id"].startswith("evt_")
    post(c, scene, ch, "one")
    # skipped kinds are left out, and the cursor moves past them as past everything after
    skipped = same(c, james, after=first["next"]["id"], skip=UNDRAWN + ["post_created"])
    assert "postCreated" not in kinds(skipped)
    assert skipped["next"]["id"] == cursor(c, james)
    # past the newest, or before what the log keeps: reload
    last = int(skipped["next"]["id"][4:])
    assert same(c, james, after=f"evt_{last + 10}")["gap"]
    one(env, f"DELETE FROM events WHERE id < {last - 1} RETURNING 1")
    assert same(c, james, after="evt_1")["gap"]


def test_a_day_away_is_no_gap(env):  # noqa: F811
    """An app away a busy day (14,412 events, 15 Dec) follows on from its cursor; past 20,000 it reloads."""
    c, james, scene = env["client"], env["james"], env["scene"]
    start = cursor(c, james)
    me = one(env, "SELECT id FROM members WHERE handle = 'scene'")
    many = "INSERT INTO events (at, workspace_id, member_id, kind, subject) SELECT 0, 1, {}, 'today.updated', 1 " \
           "FROM generate_series(1, {}) RETURNING 1"
    one(env, many.format(me, 15000))     # (scene's own: none for james, who only moves past them)
    assert not same(c, james, after=start, limit=500).get("gap")
    one(env, many.format(me, 5001))
    assert same(c, james, after=start)["gap"]


def test_refusals_are_the_same(env):  # noqa: F811
    c, james = env["client"], env["james"]
    for params in ({"wait": "56s"}, {"limit": 0}, {"limit": 501}, {"batchWait": "31s"}, {"after": "evt_x"}):
        r = c.get(E, params=params, headers=james)
        assert r.status_code == 422, (params, r.text)
        if both_cores.LIVE:
            (core,) = both_cores.LIVE.values()
            assert answered(r) == "rust"
            python = httpx.get(core.python.url + E, params=params, headers=james)
            assert (python.status_code, python.json()) == (422, r.json()), params


def test_a_wait_ends_when_an_event_is_written(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = channel(c, scene)
    start = cursor(c, james)
    t, began = later(0.5, lambda: post(c, scene, ch, "now")), time.monotonic()
    r = c.get(E, params={"after": start, "wait": "20s", "skip": UNDRAWN}, headers=james)
    t.join()
    assert time.monotonic() - began < 5 and answered(r) == ("rust" if both_cores.LIVE else "python")
    assert kinds(ok(r)) == ["postCreated"]
    # nothing written: the whole wait, then nothing, and where to go on from
    began = time.monotonic()
    r = c.get(E, params={"after": ok(r)["next"]["id"], "wait": "1s"}, headers=james)
    assert 0.9 < time.monotonic() - began < 5 and not ok(r).get("events")


def test_kinds_that_can_wait_gather_and_a_post_answers_at_once(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = channel(c, scene)
    root = post(c, scene, ch, "first")
    start = cursor(c, james)
    asked = {"wait": "20s", "batch": ["reaction_changed"], "batchWait": "1.5s", "skip": UNDRAWN}
    ok(c.post(f"{W}/posts/{root}/reactions", headers=scene, json={"emoji": "👍"}), 201)
    began = time.monotonic()
    r = c.get(E, params={"after": start, **asked}, headers=james)
    assert 1.4 < time.monotonic() - began < 6 and kinds(ok(r)) == ["reactionChanged"]
    # a post doesn't wait for what's gathering
    t, began = later(0.3, lambda: post(c, scene, ch, "second")), time.monotonic()
    ok(c.post(f"{W}/posts/{root}/reactions", headers=james, json={"emoji": "🎉"}), 201)
    r = c.get(E, params={"after": ok(r)["next"]["id"], **asked}, headers=james)
    t.join()
    assert time.monotonic() - began < 1.4 and kinds(ok(r)) == ["reactionChanged", "postCreated"]


def test_a_kind_not_drawn_here_after_a_wait_goes_to_python_whole(env):  # noqa: F811
    """Rust gathers a batch kind, then a kind it doesn't draw arrives: Python answers the request as it came, from
    its own `after`, so nothing is dropped or sent twice."""
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = channel(c, scene)
    root = post(c, scene, ch, "first")
    start = cursor(c, james)
    ok(c.post(f"{W}/posts/{root}/reactions", headers=scene, json={"emoji": "👍"}), 201)
    t = later(0.5, lambda: ok(c.post(f"{W}/posts/{root}:pin", headers=james, json={})))
    r = c.get(E, params={"after": start, "wait": "20s", "batch": ["reaction_changed"], "batchWait": "5s"},
              headers=james)
    t.join()
    page = ok(r)
    assert kinds(page) == ["reactionChanged", "pinAdded", "todayUpdated"]   # (a pin is in Today too)
    assert page["next"]["id"] == cursor(c, james)
    if both_cores.LIVE:
        assert answered(r) == "python"


def test_a_kind_not_drawn_that_the_reader_cant_see_stays_rust(env):  # noqa: F811
    """Undrawn means visible: another member's own event (their settings) doesn't send james's polls to Python."""
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = channel(c, scene)
    start = cursor(c, james)
    editor = one(env, "SELECT id FROM members WHERE handle = 'editor'")
    one(env, f"INSERT INTO events (at, workspace_id, member_id, kind, subject) "
             f"VALUES ({time.time()}, 1, {editor}, 'config.updated', 0) RETURNING id")
    post(c, scene, ch, "visible")
    r = c.get(E, params={"after": start}, headers=james)
    assert kinds(ok(r)) == ["postCreated"] and answered(r) == ("rust" if both_cores.LIVE else "python")


def test_waiting_polls_hold_no_connection(env):  # noqa: F811
    """More polls waiting than the Rust core's pool (8) has connections, and another call still answers at once."""
    c, james = env["client"], env["james"]
    start = cursor(c, james)
    answers = []
    polls = [threading.Thread(target=lambda: answers.append(c.get(E, params={"after": start, "wait": "4s"},
                                                                   headers=james).status_code)) for _ in range(12)]
    for p in polls:
        p.start()
    time.sleep(1)
    began = time.monotonic()
    me = c.get("/v1/me", headers=james)
    assert me.status_code == 200 and time.monotonic() - began < 1.5, me.text
    for p in polls:
        p.join()
    assert answers == [200] * 12


def test_a_node_reading_as_its_owner_waits_in_python_as_long_as_it_asked(env, monkeypatch):  # noqa: F811
    """An owner's read is Python's from the start (its audit), so Python may hold it its whole wait: longer than the
    30 s any other call handed over gets, and answered, not cut to a 503. (A stand-in for Python that answers in 37 s:
    the test's own app can't wait for a request the Rust core hands it.)"""
    c, mac = env["client"], env["mac"]
    bind(env)
    start = cursor(c, env["james"])
    if not both_cores.LIVE:
        pytest.skip("the hand-off's own limit: Python alone has none")

    class Slow(BaseHTTPRequestHandler):
        def do_GET(self):
            time.sleep(37)
            self.send_response(200)
            for k, v in (("content-type", "application/json"), ("x-pointman-core", "python"), ("content-length", "2")):
                self.send_header(k, v)
            self.end_headers()
            self.wfile.write(b"{}")

    python = ThreadingHTTPServer(("127.0.0.1", 0), Slow)
    threading.Thread(target=python.serve_forever, daemon=True).start()
    monkeypatch.setenv("MB_PYTHON_URL", f"http://127.0.0.1:{python.server_port}")
    (live,) = both_cores.LIVE.values()
    rust = both_cores.RustCore(live.process.args[0], db.postgres_url(env["data"] / "board.db"), env["data"])
    try:
        r = httpx.get(rust.base + E, params={"after": start, "wait": "40s"}, headers=as_owner(mac), timeout=60)
        assert (r.status_code, answered(r)) == (200, "python"), r.text
    finally:
        rust.stop()
        python.shutdown()
