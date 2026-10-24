"""The engagement log and navboost counters (engage.py; thread 9495): open and close over /v1 and /api, posted
while open, good and bad on close, overall and per search query, decayed, one of each per person a day; a mention
swiped Done unopened; people only; opens never closed swept."""

import pytest

from messageboard.server import db, engage, rank, search
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

V1 = "/v1/workspaces/ws_1"


@pytest.fixture
def clock(monkeypatch):
    t = {"now": 1_800_000_000.0}
    monkeypatch.setattr(db, "now", lambda: t["now"])
    return t


def thread(env, body="Can you re-light the set? @james", who="scene"):
    c = env["client"]
    general = channel_id(c, env["james"], "general")
    return c.post(f"/api/channels/{general}/messages", json={"body": body}, headers=env[who]).json()


def rows(env, table):
    conn = db.connect(env["data"] / "board.db")
    try:
        return [dict(r) for r in conn.execute(f"SELECT * FROM {table} ORDER BY 1, 2, 3")]
    finally:
        conn.close()


def nav(env, key=""):
    return {(r["subject_kind"], r["subject_id"]): (r["good"], r["bad"]) for r in rows(env, "nav_counters")
            if r["query_key"] == key}


def start(env, subject, source, query=None, who="james"):
    """CreateEngagement: a thread by its id, a task by its ref; the source as its enum."""
    c, h = env["client"], env[who] if isinstance(who, str) else who
    on = {"thread": {"value": subject}} if subject.startswith("thr_") else {"task": {"ref": subject}}
    body = on | {"source": f"SOURCE_{source.upper()}"} | ({"query": query} if query else {})
    return c.post(f"{V1}/engagements", json=body, headers=h)


def close(env, eid, dwell, read_to_end=False, who="james"):
    c, h = env["client"], env[who] if isinstance(who, str) else who
    return c.post(f"{V1}/engagements/{eid}:close", json={"dwell": f"{dwell}s", "readToEnd": read_to_end}, headers=h)


def done(env, t, who="james"):
    """Swiped Done in Needs you (ClearNeedsYou) on the thread's first post."""
    return env["client"].post(f"{V1}/needsYou:clear", json={"post": {"value": f"post_{t}"}}, headers=env[who])


def visit(env, clock, subject, dwell, source="list", query=None, read_to_end=False, post=None, who="james"):
    r = start(env, subject, source, query, who)
    assert r.status_code == 201, r.text
    eid = r.json()["engagement"]["id"]["value"]
    assert eid.startswith("eng_")
    if post:
        post()
    clock["now"] += dwell
    r = close(env, eid, dwell, read_to_end, who)
    assert r.status_code == 200 and r.json() == {}, r.text
    return eid


def people(env, n):
    return [make_token(env["data"], f"reader{i}", "member", "human") for i in range(n)]


def test_good_and_bad_visits_count_on_close(env, clock):
    a, b, m, r, q = (thread(env, x)["id"] for x in ("one", "two", "three @james", "four", "five"))
    visit(env, clock, f"thr_{a}", 25)                          # stayed: good
    visit(env, clock, f"thr_{b}", 2)                           # bounced off unread posts: bad
    visit(env, clock, f"thr_{m}", 6, source="mention")         # from a mention, ≥ 5s: good
    visit(env, clock, f"thr_{q}", 10)                          # neither
    visit(env, clock, f"thr_{r}", 1, read_to_end=True)         # read to the end in a second: a bounce, not good
    visit(env, clock, f"thr_{r}", 6, read_to_end=True, who=people(env, 1)[0])     # read to the end, 6s: good
    assert nav(env) == {("thread", a): (1.0, 0.0), ("thread", b): (0.0, 1.0), ("thread", m): (1.0, 0.0),
                        ("thread", r): pytest.approx((1.0, 1.0), rel=1e-4)}
    e = [r_ for r_ in rows(env, "engagement") if r_["subject_id"] == r]
    assert [(x["source"], x["dwell"], x["read_to_end"], x["had_unread"]) for x in e] == [("list", 1, 1, 1), ("list", 6, 1, 1)]


def test_a_quick_look_at_a_read_thread_from_a_list_isnt_bad(env, clock):
    c, james = env["client"], env["james"]
    t = thread(env)["id"]
    assert c.patch(f"{V1}/threads/thr_{t}/readState", json={}, headers=james).status_code == 200
    visit(env, clock, f"thr_{t}", 1)                           # checking the latest: nothing
    visit(env, clock, f"thr_{t}", 1, source="link")
    assert nav(env) == {}
    visit(env, clock, f"thr_{t}", 1, source="push")            # sent there and left at once: bad
    assert nav(env) == {("thread", t): (0.0, 1.0)}
    assert [x["had_unread"] for x in rows(env, "engagement")] == [0, 0, 0]


def test_one_good_and_one_bad_per_person_a_day(env, clock):
    t = thread(env)["id"]
    for _ in range(3):
        visit(env, clock, f"thr_{t}", 25, source="search", query="grade")
        visit(env, clock, f"thr_{t}", 1, source="search", query="grade")
    assert nav(env)[("thread", t)] == pytest.approx((1.0, 1.0), rel=1e-4)
    assert nav(env, "grade")[("thread", t)] == pytest.approx((1.0, 1.0), rel=1e-4)
    for h in people(env, 2):                                   # other people do count
        visit(env, clock, f"thr_{t}", 25, who=h)
    assert nav(env)[("thread", t)][0] == pytest.approx(3.0, rel=1e-4)
    clock["now"] += engage.VOTE_EVERY                          # a day on: James counts again
    visit(env, clock, f"thr_{t}", 25)
    assert nav(env)[("thread", t)][0] == pytest.approx(3.0 * 2 ** (-1 / 30) + 1, rel=1e-3)


def test_a_post_while_open_marks_it_posted_and_good(env, clock):
    c, james = env["client"], env["james"]
    root = thread(env)
    general = channel_id(c, james, "general")
    reply = lambda: c.post(f"/api/channels/{general}/messages", json={"body": "on it", "thread_id": root["id"]},
                           headers=james)
    visit(env, clock, f"thr_{root['id']}", 1, post=reply)       # a second, but they replied
    assert rows(env, "engagement")[0]["posted"] == 1
    assert nav(env)[("thread", root["id"])] == (1.0, 0.0)
    reply()                                                     # closed: no visit marked
    assert [r["posted"] for r in rows(env, "engagement")] == [1]


def test_search_bumps_the_overall_row_and_the_query_row(env, clock):
    t = thread(env, "the grade")["id"]
    visit(env, clock, f"thr_{t}", 30, source="search", query="  Warm GRADE  from:@scene")
    assert search.query_key("  Warm GRADE  from:@scene") == "warm grade"
    assert nav(env)[("thread", t)] == (1.0, 0.0) and nav(env, "warm grade")[("thread", t)] == (1.0, 0.0)
    visit(env, clock, f"thr_{t}", 30, source="list", query="ignored")
    assert set(nav(env, "warm grade")) == {("thread", t)}
    assert [r["query"] for r in rows(env, "engagement")] == ["Warm GRADE  from:@scene", None]


def test_counts_decay_with_the_nav_half_life(env, clock):
    t = thread(env)["id"]
    visit(env, clock, f"thr_{t}", 25)
    clock["now"] += rank.HALF_LIFE["nav"]
    visit(env, clock, f"thr_{t}", 1)
    good, bad = nav(env)[("thread", t)]
    assert good == pytest.approx(0.5, rel=1e-4) and bad == pytest.approx(1.0)
    assert rank.nav_score(good, bad) == pytest.approx(1.5 / 3.5, rel=1e-4)


def test_closing_twice_counts_once_and_dwell_is_capped_at_the_time_open(env, clock):
    t = thread(env)["id"]
    eid = start(env, f"thr_{t}", "push").json()["engagement"]["id"]["value"]
    clock["now"] += 3
    for _ in range(2):
        assert close(env, eid, 600).status_code == 200
    assert rows(env, "engagement")[0]["dwell"] == 3
    assert nav(env)[("thread", t)] == (0.0, 1.0)
    # someone else's visit, or none: not found
    assert close(env, eid, 1, who="scene").status_code in (403, 404)
    assert close(env, "eng_999", 1).status_code == 404


def test_agents_arent_logged(env, clock):
    c, scene = env["client"], env["scene"]
    t = thread(env, "for the agents @editor", who="james")["id"]
    assert start(env, f"thr_{t}", "list", who="scene").status_code == 403
    assert c.post("/api/engagements", json={"subject_kind": "thread", "subject_id": t, "source": "list"},
                  headers=scene).status_code == 403
    assert done(env, t, who="editor").status_code == 200
    assert rows(env, "engagement") == [] and nav(env) == {}


def test_a_task_and_the_api_routes(env, clock):
    c, james = env["client"], env["james"]
    c.post(f"{V1}/projects", json={"project": {"key": "EN", "work": {"title": "Engage"}}}, headers=james)
    task = c.post(f"{V1}/tasks", json={"project": {"key": "EN"}, "task": {"work": {"title": "Log it"}}},
                  headers=james).json()["task"]
    visit(env, clock, task["ref"], 40)
    item_id = rows(env, "engagement")[0]["subject_id"]
    assert nav(env)[("item", item_id)] == (1.0, 0.0)
    # /api: the same, by number
    t = thread(env)["id"]
    r = c.post("/api/engagements", json={"subject_kind": "thread", "subject_id": t, "source": "mention"},
               headers=james)
    assert r.status_code == 200
    clock["now"] += 8
    assert c.post(f"/api/engagements/{r.json()['id']}/close", json={"dwell": 8}, headers=james).json() == {"ok": True}
    assert nav(env)[("thread", t)] == (1.0, 0.0)
    assert c.post("/api/engagements", json={"subject_kind": "item", "subject_id": 999, "source": "list"},
                  headers=james).status_code == 404
    assert c.post("/api/engagements", json={"subject_kind": "thread", "subject_id": t, "source": "telepathy"},
                  headers=james).status_code == 422


def test_a_mention_swiped_done_without_opening_its_thread_is_bad(env, clock):
    quick, later, opened = thread(env)["id"], thread(env)["id"], thread(env)["id"]
    clock["now"] += 10
    start(env, f"thr_{opened}", "mention")
    assert done(env, quick).status_code == 200
    assert done(env, quick).status_code == 200      # once
    done(env, opened)
    clock["now"] += 3 * 86400                                   # however long after: no clock
    done(env, later)
    got = nav(env)
    assert set(got) == {("thread", quick), ("thread", later)} and got[("thread", later)] == (0.0, 1.0)


def test_opens_never_closed_are_swept(env, clock):
    c, james = env["client"], env["james"]
    posted, idle, recent = thread(env)["id"], thread(env)["id"], thread(env)["id"]
    general = channel_id(c, james, "general")
    for t in (posted, idle):
        start(env, f"thr_{t}", "list")
    c.post(f"/api/channels/{general}/messages", json={"body": "done", "thread_id": posted}, headers=james)
    clock["now"] += engage.STILL_OPEN + 1
    start(env, f"thr_{recent}", "list")
    conn = db.connect(env["data"] / "board.db")
    try:
        assert engage.sweep(conn) == 2 and engage.sweep(conn) == 0
    finally:
        conn.close()
    assert nav(env) == {("thread", posted): (1.0, 0.0)}
    assert [(x["subject_id"], x["closed_at"] is not None, x["dwell"]) for x in rows(env, "engagement")] == \
        [(posted, True, None), (idle, True, None), (recent, False, None)]


def test_verdict_thresholds():
    v = engage.verdict
    assert v("list", engage.GOOD_DWELL, False, False) == "good"
    assert v("mention", engage.MENTION_DWELL, False, False) == "good"
    assert v("list", engage.MENTION_DWELL, False, False) is None
    assert v("list", engage.BAD_DWELL, True, False) == "good" and v("search", 1, True, False) == "bad"
    assert v("list", engage.BAD_DWELL - 0.1, False, False) is None
    assert v("list", engage.BAD_DWELL - 0.1, False, False, had_unread=True) == "bad"
    assert all(v(s, 0, False, False) == "bad" for s in engage.BAD_SOURCES)
    assert v("list", 0, False, True) == "good"


def test_a_done_counts_nothing_from_someone_whose_app_logs_no_visits(env, clock):
    t = thread(env)["id"]
    clock["now"] += 10
    assert done(env, t).status_code == 200
    assert nav(env) == {}
