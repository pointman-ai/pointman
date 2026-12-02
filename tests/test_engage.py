"""The engagement log and navboost counters (engage.py; thread 9495): a channel or a task opened and closed over
/v1, posted while open, good and bad on close, overall and per search query, decayed, one of each per person a day;
a mention swiped Done unopened; people only; opens never closed swept."""

import pytest

from messageboard.server import db, engage, rank, search
from tests.test_board import env, num  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

V1 = "/v1/workspaces/ws_1"


@pytest.fixture
def clock(monkeypatch):
    t = {"now": 1_800_000_000.0}
    monkeypatch.setattr(db, "now", lambda: t["now"])
    return t


def channel(env, body="Can you re-light the set? @james", who="scene"):
    """A new channel of @who's with `body` as its first post: that post, as /api gives it (`channel_id` its channel)."""
    c = env["client"]
    made = c.post(f"{V1}/channels", json={"name": "Set"}, headers=env[who])
    assert made.status_code == 201, made.text
    return c.post(f"/api/channels/{num(made.json()['channel']['id'])}/messages", json={"body": body},
                  headers=env[who]).json()


def opened(env, body="Can you re-light the set? @james", who="scene") -> int:
    """A new channel (channel()): its id."""
    return channel(env, body, who)["channel_id"]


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
    """CreateEngagement: a channel by its id, a task by its ref; the source as its enum."""
    c, h = env["client"], env[who] if isinstance(who, str) else who
    on = {"channel": {"id": subject}} if subject.startswith("ch_") else {"task": {"name": subject}}
    body = on | {"source": f"SOURCE_{source.upper()}"} | ({"query": query} if query else {})
    return c.post(f"{V1}/engagements", json=body, headers=h)


def close(env, eid, dwell, read_to_end=False, who="james"):
    c, h = env["client"], env[who] if isinstance(who, str) else who
    return c.post(f"{V1}/engagements/{eid}:close", json={"dwell": f"{dwell}s", "readToEnd": read_to_end}, headers=h)


def done(env, post, who="james"):
    """Swiped Done in Needs you (ClearNeedsYou) on a post (channel()'s)."""
    return env["client"].post(f"{V1}/needsYou:clear", json={"post": {"id": f"post_{post['id']}"}}, headers=env[who])


def visit(env, clock, subject, dwell, source="list", query=None, read_to_end=False, post=None, who="james"):
    r = start(env, subject, source, query, who)
    assert r.status_code == 201, r.text
    eid = r.json()["engagement"]["id"]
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
    a, b, m, r, q = (opened(env, x) for x in ("one", "two", "three @james", "four", "five"))
    visit(env, clock, f"ch_{a}", 25)                           # stayed: good
    visit(env, clock, f"ch_{b}", 2)                            # bounced off unread posts: bad
    visit(env, clock, f"ch_{m}", 6, source="mention")          # from a mention, ≥ 5s: good
    visit(env, clock, f"ch_{q}", 10)                           # neither
    visit(env, clock, f"ch_{r}", 1, read_to_end=True)          # read to the end in a second: a bounce, not good
    visit(env, clock, f"ch_{r}", 6, read_to_end=True, who=people(env, 1)[0])      # read to the end, 6s: good
    assert nav(env) == {("channel", a): (1.0, 0.0), ("channel", b): (0.0, 1.0), ("channel", m): (1.0, 0.0),
                        ("channel", r): pytest.approx((1.0, 1.0), rel=1e-4)}
    e = [r_ for r_ in rows(env, "engagement") if r_["subject_id"] == r]
    assert [(x["source"], x["dwell"], x["read_to_end"], x["had_unread"]) for x in e] == [("list", 1, 1, 1), ("list", 6, 1, 1)]


def test_a_quick_look_at_a_read_channel_from_a_list_isnt_bad(env, clock):
    c, james = env["client"], env["james"]
    t = opened(env)
    assert c.post(f"{V1}/channels/ch_{t}:join", json={}, headers=james).status_code == 200
    assert c.patch(f"{V1}/channels/ch_{t}/readState", json={}, headers=james).status_code == 200
    visit(env, clock, f"ch_{t}", 1)                            # checking the latest: nothing
    visit(env, clock, f"ch_{t}", 1, source="link")
    assert nav(env) == {}
    visit(env, clock, f"ch_{t}", 1, source="push")             # sent there and left at once: bad
    assert nav(env) == {("channel", t): (0.0, 1.0)}
    assert [x["had_unread"] for x in rows(env, "engagement")] == [0, 0, 0]


def test_one_good_and_one_bad_per_person_a_day(env, clock):
    t = opened(env)
    for _ in range(3):
        visit(env, clock, f"ch_{t}", 25, source="search", query="grade")
        visit(env, clock, f"ch_{t}", 1, source="search", query="grade")
    assert nav(env)[("channel", t)] == pytest.approx((1.0, 1.0), rel=1e-4)
    assert nav(env, "grade")[("channel", t)] == pytest.approx((1.0, 1.0), rel=1e-4)
    for h in people(env, 2):                                   # other people do count
        visit(env, clock, f"ch_{t}", 25, who=h)
    assert nav(env)[("channel", t)][0] == pytest.approx(3.0, rel=1e-4)
    clock["now"] += engage.VOTE_EVERY                          # a day on: James counts again
    visit(env, clock, f"ch_{t}", 25)
    assert nav(env)[("channel", t)][0] == pytest.approx(3.0 * 2 ** (-1 / 30) + 1, rel=1e-3)


def test_a_post_while_open_marks_it_posted_and_good(env, clock):
    c, james = env["client"], env["james"]
    root = channel(env)
    reply = lambda: c.post(f"/api/channels/{root['channel_id']}/messages", json={"body": "on it", "in_thread": root["id"]},
                           headers=james)
    visit(env, clock, f"ch_{root['channel_id']}", 1, post=reply)     # a second, but they replied
    assert rows(env, "engagement")[0]["posted"] == 1
    assert nav(env)[("channel", root["channel_id"])] == (1.0, 0.0)
    reply()                                                     # closed: no visit marked
    assert [r["posted"] for r in rows(env, "engagement")] == [1]


def test_search_bumps_the_overall_row_and_the_query_row(env, clock):
    t = opened(env, "the grade")
    visit(env, clock, f"ch_{t}", 30, source="search", query="  Warm GRADE  from:@scene")
    assert search.query_key("  Warm GRADE  from:@scene") == "warm grade"
    assert nav(env)[("channel", t)] == (1.0, 0.0) and nav(env, "warm grade")[("channel", t)] == (1.0, 0.0)
    visit(env, clock, f"ch_{t}", 30, source="list", query="ignored")
    assert set(nav(env, "warm grade")) == {("channel", t)}
    assert [r["query"] for r in rows(env, "engagement")] == ["Warm GRADE  from:@scene", None]


def test_counts_decay_with_the_nav_half_life(env, clock):
    t = opened(env)
    visit(env, clock, f"ch_{t}", 25)
    clock["now"] += rank.HALF_LIFE["nav"]
    visit(env, clock, f"ch_{t}", 1)
    good, bad = nav(env)[("channel", t)]
    assert good == pytest.approx(0.5, rel=1e-4) and bad == pytest.approx(1.0)
    assert rank.nav_score(good, bad) == pytest.approx(1.5 / 3.5, rel=1e-4)


def test_closing_twice_counts_once_and_dwell_is_capped_at_the_time_open(env, clock):
    t = opened(env)
    eid = start(env, f"ch_{t}", "push").json()["engagement"]["id"]
    clock["now"] += 3
    for _ in range(2):
        assert close(env, eid, 600).status_code == 200
    assert rows(env, "engagement")[0]["dwell"] == 3
    assert nav(env)[("channel", t)] == (0.0, 1.0)
    # someone else's visit, or none: not found
    assert close(env, eid, 1, who="scene").status_code in (403, 404)
    assert close(env, "eng_999", 1).status_code == 404


def test_agents_arent_logged(env, clock):
    t = channel(env, "for the agents @editor", who="james")
    assert start(env, f"ch_{t['channel_id']}", "list", who="scene").status_code == 403
    assert done(env, t, who="editor").status_code == 200
    assert rows(env, "engagement") == [] and nav(env) == {}


def test_a_task_and_what_isnt_one(env, clock):
    c, james = env["client"], env["james"]
    c.post(f"{V1}/projects", json={"project": {"key": "EN", "work": {"title": "Engage"}}}, headers=james)
    task = c.post(f"{V1}/tasks", json={"project": {"name": "EN"}, "task": {"work": {"title": "Log it"}}},
                  headers=james).json()["task"]
    visit(env, clock, task["ref"], 40)
    item_id = rows(env, "engagement")[0]["subject_id"]
    assert nav(env)[("item", item_id)] == (1.0, 0.0)
    # a task that isn't there, and a source that isn't one
    assert start(env, "EN-999", "list").status_code == 404
    assert start(env, task["ref"], "telepathy").status_code == 400


def test_a_mention_swiped_done_without_opening_its_channel_is_bad(env, clock):
    quick, later, looked = channel(env), channel(env), channel(env)
    clock["now"] += 10
    start(env, f"ch_{looked['channel_id']}", "mention")
    assert done(env, quick).status_code == 200
    assert done(env, quick).status_code == 200      # once
    done(env, looked)
    clock["now"] += 3 * 86400                                   # however long after: no clock
    done(env, later)
    got = nav(env)
    assert set(got) == {("channel", quick["channel_id"]), ("channel", later["channel_id"])}
    assert got[("channel", later["channel_id"])] == (0.0, 1.0)


def test_opens_never_closed_are_swept(env, clock):
    c, james = env["client"], env["james"]
    posted, idle, recent = opened(env), opened(env), opened(env)
    for t in (posted, idle):
        start(env, f"ch_{t}", "list")
    c.post(f"/api/channels/{posted}/messages", json={"body": "done"}, headers=james)
    clock["now"] += engage.STILL_OPEN + 1
    start(env, f"ch_{recent}", "list")
    conn = db.connect(env["data"] / "board.db")
    try:
        assert engage.sweep(conn) == 2 and engage.sweep(conn) == 0
    finally:
        conn.close()
    assert nav(env) == {("channel", posted): (1.0, 0.0)}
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
    t = channel(env)
    clock["now"] += 10
    assert done(env, t).status_code == 200
    assert nav(env) == {}


@pytest.mark.both_cores
def test_a_visit_counts_on_either_core(env):
    """Without the test clock, which the Rust core doesn't read: each open is aged in the database instead."""
    t = opened(env)
    conn = db.connect(env["data"] / "board.db")

    def visit_(dwell, source="search", query=None, who="james"):
        r = start(env, f"ch_{t}", source, query, who)
        assert r.status_code == 201, r.text
        eid = r.json()["engagement"]["id"]
        with db.transaction(conn):
            conn.execute("UPDATE engagement SET opened_at = opened_at - 60 WHERE id = ?", (num(eid),))
        assert close(env, eid, dwell, who=who).json() == {}

    try:
        visit_(25, query="  Grade  from:@scene the SET ")   # good, overall and for its words
        visit_(25, query="grade the set")                  # the same day, the same words: once
        visit_(1, query="café")                            # words past ASCII: keyed as Python keys them
        assert nav(env) == {("channel", t): pytest.approx((1.0, 1.0), rel=1e-4)}
        assert nav(env, "grade the set") == {("channel", t): (1.0, 0.0)}
        assert nav(env, "café") == {("channel", t): (0.0, 1.0)}
        with db.transaction(conn):                         # a half-life on, another person's good adds one
            conn.execute("UPDATE nav_counters SET updated_at = updated_at - ?", (rank.HALF_LIFE["nav"],))
        visit_(25, source="list", who=people(env, 1)[0])
        assert nav(env)[("channel", t)] == pytest.approx((1.5, 0.5), rel=1e-3)
        visit_(90, source="list")                          # no longer than it was open
        assert rows(env, "engagement")[-1]["dwell"] == pytest.approx(60, abs=5)
    finally:
        conn.close()
