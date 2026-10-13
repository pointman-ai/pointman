"""The engagement log and navboost counters (engage.py; thread 9495): open and close over /v1 and /api, posted
while open, good and bad on close, overall and per search query, decayed; a mention swiped Done unopened."""

import pytest

from messageboard.server import db, engage, rank, search
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)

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


def visit(env, clock, subject, dwell, source="list", query=None, read_to_end=False, post=None):
    c, james = env["client"], env["james"]
    body = {"subject": subject, "source": source} | ({"query": query} if query else {})
    r = c.post(f"{V1}/engagements", json=body, headers=james)
    assert r.status_code == 201, r.text
    eid = r.json()["id"]
    assert eid.startswith("eng_")
    if post:
        post()
    clock["now"] += dwell
    assert c.post(f"{V1}/engagements/{eid}/close", json={"dwell": dwell, "read_to_end": read_to_end},
                  headers=james).status_code == 204
    return eid


def test_good_and_bad_visits_count_on_close(env, clock):
    a, b, m = thread(env, "one")["id"], thread(env, "two")["id"], thread(env)["id"]
    visit(env, clock, f"thr_{a}", 25)                          # stayed: good
    visit(env, clock, f"thr_{b}", 2)                           # bounced: bad
    visit(env, clock, f"thr_{b}", 10)                          # neither
    visit(env, clock, f"thr_{b}", 3, read_to_end=True)         # short but read to the end: good
    visit(env, clock, f"thr_{m}", 6, source="mention")         # from a mention, ≥ 5s: good
    got = nav(env)
    assert got[("thread", a)] == (1.0, 0.0) and got[("thread", m)] == (1.0, 0.0)
    good, bad = got[("thread", b)]
    assert good == pytest.approx(1.0) and bad == pytest.approx(1.0, rel=1e-4)
    e = [r for r in rows(env, "engagement") if r["subject_id"] == b]
    assert [(r["source"], r["dwell"], r["read_to_end"]) for r in e] == [("list", 2, 0), ("list", 10, 0), ("list", 3, 1)]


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
    assert nav(env, "warm grade")[("thread", t)] == (1.0, 0.0)
    assert [r["query"] for r in rows(env, "engagement")] == ["  Warm GRADE  from:@scene".strip(), None]


def test_counts_decay_with_the_nav_half_life(env, clock):
    t = thread(env)["id"]
    visit(env, clock, f"thr_{t}", 25)
    clock["now"] += rank.HALF_LIFE["nav"]
    visit(env, clock, f"thr_{t}", 1)
    good, bad = nav(env)[("thread", t)]
    assert good == pytest.approx(0.5, rel=1e-4) and bad == pytest.approx(1.0)
    assert rank.nav_score(good, bad) == pytest.approx(1.5 / 3.5, rel=1e-4)


def test_closing_twice_counts_once_and_dwell_is_capped_at_the_time_open(env, clock):
    c, james = env["client"], env["james"]
    t = thread(env)["id"]
    eid = c.post(f"{V1}/engagements", json={"subject": f"thr_{t}", "source": "push"}, headers=james).json()["id"]
    clock["now"] += 3
    for _ in range(2):
        assert c.post(f"{V1}/engagements/{eid}/close", json={"dwell": 600}, headers=james).status_code == 204
    assert rows(env, "engagement")[0]["dwell"] == 3
    assert nav(env)[("thread", t)] == (0.0, 1.0)
    # someone else's visit, or none: not found
    assert c.post(f"{V1}/engagements/{eid}/close", json={"dwell": 1}, headers=env["scene"]).status_code in (403, 404)
    assert c.post(f"{V1}/engagements/eng_999/close", json={"dwell": 1}, headers=james).status_code == 404


def test_a_task_and_the_api_routes(env, clock):
    c, james = env["client"], env["james"]
    c.post(f"{V1}/items", json={"level": "project", "title": "Engage", "key": "EN"}, headers=james)
    task = c.post(f"{V1}/items", json={"level": "task", "title": "Log it", "parent": "EN"}, headers=james).json()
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


def test_a_mention_swiped_done_unopened_within_a_minute_is_bad(env, clock):
    c, james = env["client"], env["james"]
    quick, later, opened = thread(env)["id"], thread(env)["id"], thread(env)["id"]
    clock["now"] += 10
    assert c.post(f"{V1}/needs-you/post_{quick}/done", headers=james).status_code == 204
    assert c.post(f"{V1}/needs-you/post_{quick}/done", headers=james).status_code == 204      # once
    c.post(f"{V1}/engagements", json={"subject": f"thr_{opened}", "source": "mention"}, headers=james)
    c.post(f"{V1}/needs-you/post_{opened}/done", headers=james)
    clock["now"] += 60
    c.post(f"{V1}/needs-you/post_{later}/done", headers=james)
    got = nav(env)
    assert got == {("thread", quick): (0.0, 1.0)}


def test_verdict_thresholds():
    assert engage.verdict("list", engage.GOOD_DWELL, False, False) == "good"
    assert engage.verdict("mention", engage.MENTION_DWELL, False, False) == "good"
    assert engage.verdict("list", engage.MENTION_DWELL, False, False) is None
    assert engage.verdict("list", engage.BAD_DWELL - 0.1, False, False) == "bad"
    assert engage.verdict("list", 0, False, True) == "good"
