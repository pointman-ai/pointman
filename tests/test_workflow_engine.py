"""The graph runner (docs/dev/workflow-graph.md, section 6; FLOW-10): the spec's 20 fixtures end to end (each with
errors refused, each that saves dry-run and run for real), then each rule: forks in the file's order with a parked
branch holding up none, if, join and its reset, a join that can't fire, foreach, pure nodes worked out when read, text
neutralised by the reader, failed exits after an action's tries, the limits, waits as rows that time out by their
exits, what each run records (`wires`, `nodes`), and the runs v1's step runner left open."""

import json

import pytest
from fastapi.testclient import TestClient

from messageboard.server import board, db, needs, workflow_runs
from messageboard.server import workflow_graph as graph
from messageboard.server import workflows as wf
from messageboard.server.app import create_app
from tests.test_server import make_token
from tests.test_workflow_graph import FIXTURES, G

URL = "/v1/workspaces/ws_1/workflows"
AGENTS = ("shipwright", "triage", "oncall", "reviewer", "security")
CHANNELS = ("security", "eng", "alerts", "tasks", "deploys", "ops")


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    with TestClient(create_app(tmp_path)) as c:
        james = make_token(tmp_path, "james", "admin")
        for a in AGENTS:
            make_token(tmp_path, a, "member", "agent")
        conn = db.connect(tmp_path / "board.db")
        with db.transaction(conn):
            for ch in CHANNELS:
                board.create_channel(conn, ch, None, board.member_by_handle(conn, "james")["id"])
        yield {"c": c, "data": tmp_path, "james": james, "conn": conn}
        conn.close()


def save(env, name: str, g: dict, on: bool = True):
    r = env["c"].post(f"{URL}/{name}:save", headers=env["james"], json={"text": graph.dump(name, on, g)})
    assert r.status_code == 200, r.text
    return r


def fire(env, name: str, event: dict) -> int:
    conn = env["conn"]
    with db.transaction(conn):
        rid = wf.saw(conn, wf.get(conn, 1, name), event)
    assert rid
    workflow_runs.run_ready(conn)
    return rid


def run_of(env, rid: int) -> dict:
    row = env["conn"].execute("SELECT * FROM workflow_runs WHERE id = ?", (rid,)).fetchone()
    return {**dict(row), **{k: json.loads(row[k]) for k in ("gave", "log", "wires", "nodes", "machine")}}


def outcomes(run: dict) -> list[tuple]:
    return [(n["node"], n["iteration"], n["outcome"]) for n in run["nodes"]]


def took(run: dict) -> list[tuple]:
    """Each wire taken, as (from -> to, iteration, value, or None for an order wire)."""
    return [(f"{w['wire']['from']} -> {w['wire']['to']}", w["iteration"], w.get("value", "·")) for w in run["wires"]]


def waits(env, rid: int) -> list[dict]:
    return [dict(w) for w in env["conn"].execute("SELECT * FROM workflow_waits WHERE run_id = ? ORDER BY id", (rid,))]


def answer(env, rid: int, choice: int, node: str | None = None):
    ask = next(w["ask"] for w in waits(env, rid) if node is None or w["node"] == node)
    r = env["c"].post(f"/api/messages/{ask}/answer", json={"choice": choice}, headers=env["james"])
    assert r.status_code == 200, r.text
    workflow_runs.run_ready(env["conn"])


def body(env, mid) -> str:
    return env["conn"].execute("SELECT body FROM messages WHERE id = ?", (mid,)).fetchone()[0]


def bodies(env, channel: str) -> list[str]:
    return [r[0] for r in env["conn"].execute("""SELECT m.body FROM messages m JOIN channels c ON c.id = m.channel_id
                                                 WHERE c.name = ? ORDER BY m.id""", (channel,))]


def time_passes(env, rid: int):
    env["conn"].execute("UPDATE workflow_waits SET until = ? WHERE run_id = ?", (db.now() - 1, rid))
    env["conn"].execute("UPDATE workflow_runs SET resume_at = ? WHERE id = ?", (db.now() - 1, rid))
    workflow_runs.run_ready(env["conn"])


# ------------------------------------------------------------------------------------------- the 20 fixtures

EVENTS = {"trigger.webhook": {"severity": "high", "title": "Disk full", "version": "2.4.1", "s": "x",
                               "items": ["disk", "cpu"]},
          "trigger.canary": {"memo": "aws keys", "src_ip": "203.0.113.7"},
          "trigger.schedule": {"at": "2026-10-27T09:00:00+00:00"}, "trigger.event": {"title": "MB-1"}}
DRY = {   # each that saves, dry-run with EVENTS: each node's outcome in order
    "Chain: morning check": [("t", 1, "ran"), ("p", 1, "ran"), ("w", 1, "ran")],
    "Branch: alert triage": [("t", 1, "ran"), ("sev", 1, "ran"), ("i", 1, "ran"), ("w", 1, "ran"), ("p", 1, "skipped")],
    "Parallel: two reviewers": [("t", 1, "ran"), ("r", 1, "ran"), ("c", 1, "ran"), ("j", 1, "ran"), ("p", 1, "ran")],
    "Loop: nudge stale tasks": [("t", 1, "ran"), ("g", 1, "ran"), ("f", 1, "ran"), ("n", 1, "ran"), ("f", 2, "ran"),
                                ("n", 2, "ran"), ("f", 3, "ran"), ("s", 1, "ran")],
    "Wait: approve a deploy": [("t", 1, "ran"), ("ttl", 1, "ran"), ("a", 1, "ran"), ("i", 1, "ran"), ("d", 1, "ran"),
                               ("s", 1, "skipped"), ("n", 1, "skipped")],
    "Webhook list into a loop": [("t", 1, "ran"), ("items", 1, "ran"), ("f", 1, "ran"), ("n", 1, "ran"),
                                 ("f", 2, "ran"), ("n", 2, "ran"), ("f", 3, "ran")],
    "Canary (expanded from the step list)": [("t", 1, "ran"), ("say", 1, "ran"), ("ask", 1, "ran"),
                                             ("real", 1, "ran"), ("rotate", 1, "ran")],
    "A join over both exits of one if": [("t", 1, "ran"), ("sev", 1, "ran"), ("i", 1, "ran"), ("y", 1, "ran"),
                                         ("x", 1, "skipped"), ("j", 1, "skipped"), ("p", 1, "skipped")],
}


def placed(g: dict) -> dict:
    """The fixture with a channel for each post that names no place, so it can post for real."""
    return {**g, "nodes": [{**n, "with": {"channel": "#eng", **(n.get("with") or {})}}
                           if n["kind"] == "post" and not (n.get("with") or {}).get("channel") else n
                           for n in g["nodes"]]}


@pytest.mark.parametrize("fx", FIXTURES, ids=[f["name"] for f in FIXTURES])
def test_each_fixture_end_to_end(env, fx):
    name = "f" + str(FIXTURES.index(fx))
    text = graph.dump(fx["name"][:80], True, fx["graph"])
    r = env["c"].post(f"{URL}/{name}:save", headers=env["james"], json={"text": text})
    if fx["errors"]:          # refused, with exactly its codes: it never runs
        assert r.status_code == 422
        assert sorted({p["code"] for p in r.json()["error"]["problems"] if not p.get("warning")}) == fx["errors"]
        return
    assert r.status_code == 200, r.text
    trigger = next(n["kind"] for n in fx["graph"]["nodes"] if n["kind"].startswith("trigger."))
    got = env["c"].post(f"{URL}/{name}:test", headers=env["james"], json={"event": EVENTS[trigger]}).json()
    assert [(n["node"], n["iteration"], n["outcome"]) for n in got["nodes"]] == DRY[fx["name"]]
    assert all(("value" in w) == (w["wire"]["from"].split(".")[1] not in ("fire", "done", "true", "false", "each",
                                                                            "finished", "answered"))
               for w in got["wires"])
    # and for real
    save(env, name, placed(fx["graph"]))
    rid = fire(env, name, EVENTS[trigger])
    run = run_of(env, rid)
    if fx["name"] == "Loop: nudge stale tasks":       # a call node runs an extension's command: not built yet
        assert run["state"] == "failed" and run["error"].startswith("g: a call node runs an extension's command")
        assert ("g", 1, "failed") in outcomes(run)
        return
    if fx["name"] in ("Wait: approve a deploy", "Canary (expanded from the step list)"):
        assert run["state"] == "waiting"
        answer(env, rid, 1)
        run = run_of(env, rid)
    assert run["state"] == "done", (run["error"], run["log"])
    assert outcomes(run) == DRY[fx["name"]]


def test_a_branch_goes_one_way_for_real(env):
    g = next(f for f in FIXTURES if f["name"] == "Branch: alert triage")["graph"]
    save(env, "alerts", g)
    low = run_of(env, fire(env, "alerts", {"severity": "low", "title": "Disk at 80%"}))
    assert low["state"] == "done" and bodies(env, "alerts")[-1].startswith("Alert: Disk at 80%")
    assert ("w", 1, "skipped") in outcomes(low) and ("i.false -> p.in", 1, "·") in took(low)
    high = run_of(env, fire(env, "alerts", {"severity": "high", "title": "Disk full"}))
    assert ("w", 1, "ran") in outcomes(high) and ("p", 1, "skipped") in outcomes(high)
    woke = body(env, high["gave"]["w"]["post"])
    assert woke.startswith("@oncall Handle this alert.")


def test_an_ask_times_out_by_its_exit_and_stop_ends_the_run(env):
    g = next(f for f in FIXTURES if f["name"] == "Wait: approve a deploy")["graph"]
    save(env, "deploy", g)
    no = fire(env, "deploy", {"version": "2.4.1"})
    answer(env, no, 2)
    run = run_of(env, no)
    assert run["state"] == "done" and ("s", 1, "ran") in outcomes(run) and ("d", 1, "skipped") in outcomes(run)
    late = fire(env, "deploy", {"version": "2.4.2"})
    [w] = waits(env, late)
    assert w["node"] == "a" and w["until"] == pytest.approx(db.now() + 3600, abs=60)
    time_passes(env, late)
    run = run_of(env, late)
    assert run["state"] == "done" and ("a.timed_out -> n.in", 1, "·") in took(run)
    assert ("a", 1, "ran") in outcomes(run) and ("i", 1, "skipped") in outcomes(run)
    [card] = needs.for_member(env["conn"], board.member_by_handle(env["conn"], "james")["id"], 1)
    assert card["title"] == "Deploy ask unanswered" and waits(env, late) == []


# ------------------------------------------------------------------------------------------- each rule

T = ("t", "trigger.webhook", {})


def test_a_fork_goes_in_file_order_and_a_parked_branch_holds_up_none(env):
    g = G([T, ("a", "ask", {"person": "james", "text": "Go?", "options": ["Yes", "No"]}),
           ("p", "post", {"channel": "#eng", "text": "meanwhile"}),
           ("q", "post", {"channel": "#eng", "text": "after {{ a.answer }}"})],
          [["t.fire", "a.in"], ["t.fire", "p.in"], ["a.answered", "q.in"]])
    save(env, "fork", g)
    rid = fire(env, "fork", {})
    run = run_of(env, rid)
    assert run["state"] == "waiting" and [e["id"] for e in run["log"]] == ["a", "p"]    # a first: the file's order
    assert outcomes(run) == [("t", 1, "ran"), ("a", 1, "waiting"), ("p", 1, "ran")]
    assert bodies(env, "eng")[-1].startswith("meanwhile")
    answer(env, rid, 1)
    run = run_of(env, rid)
    assert run["state"] == "done" and bodies(env, "eng")[-1].startswith("after Yes")
    assert outcomes(run) == [("t", 1, "ran"), ("a", 1, "ran"), ("p", 1, "ran"), ("q", 1, "ran")]


def test_a_join_fires_once_both_come_and_resets(env):
    # a loop of two items, each going down two branches that join: the join fires once per item
    g = G([T, ("l", "const", {"value": ["one", "two"], "type": "list"}), ("f", "foreach", {}),
           ("x", "post", {"channel": "#eng", "text": "x {{ f.item }}"}),
           ("y", "post", {"channel": "#eng", "text": "y {{ f.index }}"}), ("j", "join", {}),
           ("p", "post", {"channel": "#tasks", "text": "joined"})],
          [["t.fire", "f.in"], ["l.value", "f.list"], ["f.each", "x.in"], ["f.each", "y.in"], ["x.done", "j.a"],
           ["y.done", "j.b"], ["x.post", "j.x"], ["y.post", "j.y"], ["j.done", "p.in"], ["p.done", "f.next"]])
    save(env, "joins", g)
    run = run_of(env, fire(env, "joins", {}))
    assert run["state"] == "done", run["error"]
    assert [o for o in outcomes(run) if o[0] in ("j", "p")] == [("j", 1, "ran"), ("p", 1, "ran"), ("j", 2, "ran"),
                                                                ("p", 2, "ran")]
    assert run["machine"]["joins"] == {} and len(bodies(env, "tasks")) == 2
    merged = run["gave"]["j"]["merged"].split("\n")
    assert [int(m) for m in merged] == [run["gave"]["x"]["post"], run["gave"]["y"]["post"]]


def test_a_join_that_cant_fire_ends_the_run_done_naming_what_never_came(env):
    g = next(f for f in FIXTURES if f["name"] == "A join over both exits of one if")["graph"]
    save(env, "half", placed(g))
    run = run_of(env, fire(env, "half", {"s": "x"}))
    assert run["state"] == "done" and run["error"] is None
    assert any(e.get("did") == "never came: j.a" for e in run["log"])
    assert [o for o in outcomes(run) if o[2] == "skipped"] == [("x", 1, "skipped"), ("j", 1, "skipped"),
                                                              ("p", 1, "skipped")]


def test_foreach_takes_its_list_at_in_and_loops_back_through_next(env):
    # (a list comes from a const or a call: a field's value is `any`, which a list input takes only through a check
    # node, which the catalog doesn't have yet)
    g = G([T, ("ids", "const", {"value": ["MB-1", "MB-2", "MB-3"], "type": "list"}), ("f", "foreach", {}),
           ("n", "post", {"channel": "#tasks", "text": "{{ f.index }}: {{ f.item }}"}),
           ("s", "post", {"channel": "#tasks", "text": "done"})],
          [["t.fire", "f.in"], ["ids.value", "f.list"], ["f.each", "n.in"], ["n.done", "f.next"],
           ["f.finished", "s.in"]])
    save(env, "loop", g)
    run = run_of(env, fire(env, "loop", {}))
    assert run["state"] == "done", run["error"]
    assert [b.split("\n")[0] for b in bodies(env, "tasks")] == ["1: MB-1", "2: MB-2", "3: MB-3", "done"]
    assert [(w[1], w[2]) for w in took(run) if w[0] == "f.item -> n.text"] == [(1, "MB-1"), (2, "MB-2"), (3, "MB-3")]
    assert [w for w in took(run) if w[0] == "ids.value -> f.list"] == [
        ("ids.value -> f.list", 1, ["MB-1", "MB-2", "MB-3"])]                           # read at `in` only
    assert [o[1] for o in outcomes(run) if o[0] == "f"] == [1, 2, 3, 4]
    g["nodes"][1]["with"]["value"] = []
    save(env, "loop", g)
    empty = run_of(env, fire(env, "loop", {}))
    assert empty["state"] == "done" and ("f.finished -> s.in", 1, "·") in took(empty)
    assert ("n", 1, "skipped") in outcomes(empty)


def test_pure_nodes_are_worked_out_when_read_and_text_is_neutralised_by_the_reader(env):
    g = G([("t", "trigger.canary", {}), ("who", "field", {"path": "memo"}),
           ("line", "template", {"text": "ping {name} now"}),
           ("p", "post", {"channel": "#eng"}),
           ("q", "post", {"channel": "#eng", "text": "by ref: {{ who.value }}"}),
           ("w", "wake", {"agent": "shipwright", "instructions": "Look at {{ line.text }}"})],
          [["t.fire", "p.in"], ["p.done", "q.in"], ["q.done", "w.in"], ["t.event", "who.record"],
           ["t.memo", "line.name"], ["line.text", "p.text"]])
    save(env, "neutral", g)
    run = run_of(env, fire(env, "neutral", {"memo": "@shipwright `x` *y*"}))
    assert run["state"] == "done", run["error"]
    by_wire, by_ref = body(env, run["gave"]["p"]["post"]), body(env, run["gave"]["q"]["post"])
    woke = body(env, run["gave"]["w"]["post"])
    for text in (by_wire, by_ref):
        assert board.mentioned_handles(text) == set(), text
        assert "@⁠shipwright \\`x\\` \\*y\\*" in text                      # escaped as a post's Markdown
    assert board.mentioned_handles(woke) == {"shipwright"}                        # the wake's own @agent, once
    assert "ping @⁠shipwright `x` *y* now" in woke
    # each time a pure node is read it runs; one nobody read gets no outcome
    assert [o for o in outcomes(run) if o[0] in ("who", "line")] == [("line", 1, "ran"), ("who", 1, "ran"),
                                                                     ("line", 2, "ran")]


def test_a_failed_action_goes_out_of_its_failed_exit_or_fails_the_run(env, monkeypatch):
    g = G([T, ("p", "post", {"channel": "#nope", "text": "x"}), ("s", "post", {"channel": "#eng", "text": "fell back"})],
          [["t.fire", "p.in"], ["p.failed", "s.in"]])
    save(env, "fallback", g)
    run = run_of(env, fire(env, "fallback", {}))      # a channel that isn't there: no retries
    assert run["state"] == "done" and outcomes(run)[:3] == [("t", 1, "ran"), ("p", 1, "failed"), ("s", 1, "ran")]
    assert run["log"][0]["error"] and bodies(env, "eng")[-1].startswith("fell back")
    save(env, "fallback", G([T, ("p", "post", {"channel": "#nope", "text": "x"})], [["t.fire", "p.in"]]))
    run = run_of(env, fire(env, "fallback", {}))
    assert run["state"] == "failed" and run["error"].startswith("p: ")
    # an action's own failure is tried 3 times, a minute apart, then its failed exit
    g = G([T, ("p", "post", {"channel": "#eng", "text": "x"}), ("s", "stop", {"as": "failed", "why": "gave up"})],
          [["t.fire", "p.in"], ["p.failed", "s.in"]])
    save(env, "flaky", g)
    real = board.post
    monkeypatch.setattr(board, "post", lambda *a, **k: (_ for _ in ()).throw(RuntimeError("the database blinked")))
    rid = fire(env, "flaky", {})
    for tries in (1, 2):
        run = run_of(env, rid)
        assert (run["state"], run["tries"]) == ("queued", tries)
        env["conn"].execute("UPDATE workflow_runs SET resume_at = ? WHERE id = ?", (db.now() - 1, rid))
        workflow_runs.run_ready(env["conn"])
    monkeypatch.setattr(board, "post", real)
    run = run_of(env, rid)
    assert (run["state"], run["error"]) == ("failed", "gave up") and ("p", 1, "failed") in outcomes(run)


def test_the_limits_fail_the_run(env):
    many = G([T, ("l", "const", {"value": [str(n) for n in range(201)], "type": "list"}), ("f", "foreach", {})],
             [["t.fire", "f.in"], ["l.value", "f.list"]])
    save(env, "items", many)
    run = run_of(env, fire(env, "items", {}))
    assert run["state"] == "failed" and run["error"] == "f: 201 items; a foreach takes at most 200"
    # 500 node runs: 200 items, each through two ifs
    busy = G([T, ("l", "const", {"value": [str(n) for n in range(200)], "type": "list"}), ("f", "foreach", {}),
              ("i", "if", {"a": 1, "b": 1}), ("k", "if", {"a": 1, "b": 1})],
             [["t.fire", "f.in"], ["l.value", "f.list"], ["f.each", "i.in"], ["i.true", "k.in"], ["k.true", "f.next"]])
    save(env, "busy", busy)
    run = run_of(env, fire(env, "busy", {}))
    assert run["state"] == "failed" and run["error"] == "500 node runs is the most a run makes" and run["step"] == 500
    # 20 wakes a day, wakes in a loop counting
    wakes = G([T, ("l", "const", {"value": [str(n) for n in range(21)], "type": "list"}), ("f", "foreach", {}),
               ("w", "wake", {"agent": "shipwright", "instructions": "item {{ f.item }}"})],
              [["t.fire", "f.in"], ["l.value", "f.list"], ["f.each", "w.in"], ["w.done", "f.next"],
               ["w.failed", "f.next"]])
    save(env, "wakes", wakes)
    run = run_of(env, fire(env, "wakes", {}))
    assert run["state"] == "failed" and run["error"] == "w: 20 wakes a day is the most a workflow makes"
    assert [o[1] for o in outcomes(run) if o[0] == "w"] == list(range(1, 21))


def test_a_wait_for_a_reply_or_a_time_goes_on_by_its_exits(env):
    g = G([T, ("say", "post", {"channel": "#eng", "text": "Reply to this"}),
           ("w", "wait", {"for": "reply", "from": "james", "minutes": 30}),
           ("got", "post", {"channel": "#eng", "text": "got it"}), ("late", "post", {"channel": "#eng", "text": "none"}),
           ("pause", "wait", {"for": "time", "minutes": 5}), ("end", "post", {"channel": "#tasks", "text": "later"})],
          [["t.fire", "say.in"], ["say.done", "w.in"], ["say.post", "w.reply_in"], ["w.done", "got.in"],
           ["w.timed_out", "late.in"], ["got.done", "pause.in"], ["pause.done", "end.in"]])
    save(env, "replies", g)
    rid = fire(env, "replies", {})
    [w] = waits(env, rid)
    assert w["node"] == "w" and run_of(env, rid)["resume_at"] == w["until"]
    asked = run_of(env, rid)["gave"]["say"]["post"]
    m = env["conn"].execute("SELECT * FROM messages WHERE id = ?", (asked,)).fetchone()
    with db.transaction(env["conn"]):
        reply = board.post(env["conn"], m["channel_id"], board.member_by_handle(env["conn"], "james")["id"], "seen",
                           thread_id=m["thread_id"] or m["id"], reply_to=asked)
        assert workflow_runs.replies(env["conn"]) == 1
    workflow_runs.run_ready(env["conn"])
    run = run_of(env, rid)
    assert run["gave"]["w"] == {"post": reply} and [w["node"] for w in waits(env, rid)] == ["pause"]
    time_passes(env, rid)
    run = run_of(env, rid)
    assert run["state"] == "done" and ("pause.done -> end.in", 1, "·") in took(run)
    assert ("late", 1, "skipped") in outcomes(run)


def test_runs_answer_their_wires_and_nodes(env):
    g = next(f for f in FIXTURES if f["name"] == "Chain: morning check")["graph"]
    save(env, "morning", g)
    rid = fire(env, "morning", {"at": "2026-10-27T09:00:00+00:00"})
    got = env["c"].get(f"{URL}/morning/runs", headers=env["james"]).json()["runs"][0]
    assert got["nodes"] == [{"node": "t", "iteration": 1, "outcome": "ran"}, {"node": "p", "iteration": 1,
                                                                               "outcome": "ran"},
                            {"node": "w", "iteration": 1, "outcome": "ran"}]
    post = run_of(env, rid)["gave"]["p"]["post"]
    assert got["wires"] == [
        {"wire": {"from": "t.fire", "to": "p.in"}, "iteration": 1},
        {"wire": {"from": "t.at", "to": "p.text"}, "iteration": 1, "value": "2026-10-27T09:00:00+00:00"},
        {"wire": {"from": "p.done", "to": "w.in"}, "iteration": 1},
        {"wire": {"from": "p.post", "to": "w.thread"}, "iteration": 1, "value": post}]
    assert [e["step"] for e in got["log"]] == ["p", "w"]


def test_runs_the_step_runner_left_open_fail_saying_why(env):
    g = next(f for f in FIXTURES if f["name"] == "Chain: morning check")["graph"]
    save(env, "morning", g)
    conn = env["conn"]
    wid = wf.get(conn, 1, "morning")["id"]
    for state in ("queued", "waiting", "done"):
        conn.execute("""INSERT INTO workflow_runs (workflow_id, revision, event, state, started_at, updated_at)
                        VALUES (?, 1, '{}', ?, ?, ?)""", (wid, state, db.now(), db.now()))
    with db.transaction(conn):
        assert workflow_runs.close_v1_runs(conn) == 2
    rows = conn.execute("SELECT state, error FROM workflow_runs ORDER BY id").fetchall()
    assert [r[0] for r in rows] == ["failed", "failed", "done"]
    assert rows[0][1].startswith("stopped when core moved to the graph runner")


def test_a_post_named_by_hand_must_be_this_workspaces_and_a_title_stays_a_title(env):
    g = G([T, ("p", "post", {"channel": "#eng", "thread": "2026", "text": "first"}),
           ("q", "post", {"channel": "#eng", "reply_to": "post_999999", "text": "not a reply"}),
           ("r", "post", {"channel": "#eng", "text": "a reply"})],
          [["t.fire", "p.in"], ["p.done", "q.in"], ["q.done", "r.in"], ["p.post", "r.reply_to"]])
    save(env, "refs", g)
    run = run_of(env, fire(env, "refs", {}))
    assert run["state"] == "done", run["error"]
    conn = env["conn"]
    p, q, r = (dict(conn.execute("SELECT * FROM messages WHERE id = ?", (run["gave"][k]["post"],)).fetchone())
               for k in ("p", "q", "r"))
    assert p["title"] == "2026" and p["thread_id"] is None                  # "2026" is a thread's title, not post 2026
    assert q["reply_to"] is None and q["thread_id"] is None                 # no such post here: not a reply
    assert r["reply_to"] == p["id"] and r["thread_id"] == p["id"]           # a post wired in: a reply in its thread


def test_a_fields_as_types_what_it_reads_or_fails_the_run_there(env):
    g = G([T, ("items", "field", {"path": "items", "as": "list"}), ("f", "foreach", {}),
           ("n", "post", {"channel": "#ops", "text": "Item: {{ f.item }}"}),
           ("size", "field", {"path": "size", "as": "text"}),
           ("s", "post", {"channel": "#ops"}), ("oops", "post", {"channel": "#ops", "text": "fell back"})],
          [["t.fire", "f.in"], ["t.event", "items.record"], ["items.value", "f.list"], ["f.each", "n.in"],
           ["n.done", "f.next"], ["f.finished", "s.in"], ["t.event", "size.record"], ["size.value", "s.text"],
           ["s.failed", "oops.in"]])
    save(env, "typed", g)
    # a webhook's list reaches the foreach; its numbers are text, as section 2 converts them
    run = run_of(env, fire(env, "typed", {"items": ["disk", 3], "size": 42}))
    assert run["state"] == "done", run["error"]
    assert [b.split("\n")[0] for b in bodies(env, "ops")] == ["Item: disk", "Item: 3", "42"]
    assert ("items.value -> f.list", 1, ["disk", "3"]) in took(run)
    # one text is a list of one
    run = run_of(env, fire(env, "typed", {"items": "only", "size": "big"}))
    assert run["state"] == "done" and ("items.value -> f.list", 1, ["only"]) in took(run)
    # what doesn't fit fails the run at the field, though its reader has a failed exit; nothing is parsed
    run = run_of(env, fire(env, "typed", {"items": {"a": 1}, "size": 1}))
    assert run["state"] == "failed" and run["error"] == 'items: {"a": 1} isn\'t a list'
    assert ("items", 1, "failed") in outcomes(run) and ("n", 1, "skipped") in outcomes(run)
    run = run_of(env, fire(env, "typed", {"items": [], "size": None}))
    assert run["state"] == "failed" and run["error"] == "size: null isn't a text"
    assert ("oops", 1, "skipped") in outcomes(run)
    # the same in a dry run
    got = env["c"].post(f"{URL}/typed:test", headers=env["james"], json={"event": {"items": 7}}).json()
    assert {"node": "items", "iteration": 1, "outcome": "failed"} in got["nodes"]
