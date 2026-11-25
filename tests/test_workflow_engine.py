"""The graph runner (docs/dev/workflow-graph.md, section 6; FLOW-10): the spec's 20 fixtures end to end (each with
errors refused, each that saves dry-run and run for real), then each rule: forks in the file's order with a parked
branch holding up none, if, join and its reset, a join that can't fire, foreach, pure nodes worked out when read, text
neutralised by the reader, failed exits after an action's tries, the limits, waits as rows that time out by their
exits, what each run records (`wires`, `nodes`), and the runs v1's step runner left open."""

import json

import pytest
from fastapi.testclient import TestClient

from messageboard.server import board, db, names, needs, workflow_runs
from messageboard.server import workflow_graph as graph
from messageboard.server import workflows as wf
from messageboard.server.app import create_app
from tests.test_server import make_token
from tests.test_workflow_graph import FIXTURES, G
from tests.test_workflows import ch, made_channels

URL = "/v1/workspaces/ws_1/workflows"
AGENTS = ("shipwright", "triage", "oncall", "reviewer", "security")


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    with TestClient(create_app(tmp_path)) as c:
        james = make_token(tmp_path, "james", "admin")
        for a in AGENTS:
            make_token(tmp_path, a, "member", "agent")
        conn = db.connect(tmp_path / "board.db")
        with db.transaction(conn):
            made_channels(conn, board.member_by_handle(conn, "james")["id"])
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
    r = env["c"].post(f"/v1/workspaces/ws_1/decisions/post_{ask}:answer", json={"choice": choice}, headers=env["james"])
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
    return {**g, "nodes": [{**n, "with": {"channel": ch("eng"), **(n.get("with") or {})}}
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
    if fx["name"] == "Loop: nudge stale tasks":       # no extension here has its call's command
        assert run["state"] == "failed"
        assert run["error"] == "g: tasks.stale isn't a command of an extension in this workspace's catalogue"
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
           ("p", "post", {"channel": ch("eng"), "text": "meanwhile"}),
           ("q", "post", {"channel": ch("eng"), "text": "after {{ a.answer }}"})],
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
           ("x", "post", {"channel": ch("eng"), "text": "x {{ f.item }}"}),
           ("y", "post", {"channel": ch("eng"), "text": "y {{ f.index }}"}), ("j", "join", {}),
           ("p", "post", {"channel": ch("tasks"), "text": "joined"})],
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
           ("n", "post", {"channel": ch("tasks"), "text": "{{ f.index }}: {{ f.item }}"}),
           ("s", "post", {"channel": ch("tasks"), "text": "done"})],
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
           ("p", "post", {"channel": ch("eng")}),
           ("q", "post", {"channel": ch("eng"), "text": "by ref: {{ who.value }}"}),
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
    g = G([T, ("p", "post", {"channel": "ch_999999", "text": "x"}), ("s", "post", {"channel": ch("eng"), "text": "fell back"})],
          [["t.fire", "p.in"], ["p.failed", "s.in"]])
    save(env, "fallback", g)
    run = run_of(env, fire(env, "fallback", {}))      # a channel that isn't there: no retries
    assert run["state"] == "done" and outcomes(run)[:3] == [("t", 1, "ran"), ("p", 1, "failed"), ("s", 1, "ran")]
    assert run["log"][0]["error"] and bodies(env, "eng")[-1].startswith("fell back")
    save(env, "fallback", G([T, ("p", "post", {"channel": "ch_999999", "text": "x"})], [["t.fire", "p.in"]]))
    run = run_of(env, fire(env, "fallback", {}))
    assert run["state"] == "failed" and run["error"].startswith("p: ")
    # an action's own failure is tried 3 times, a minute apart, then its failed exit
    g = G([T, ("p", "post", {"channel": ch("eng"), "text": "x"}), ("s", "stop", {"as": "failed", "why": "gave up"})],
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
    g = G([T, ("say", "post", {"channel": ch("eng"), "text": "Reply to this"}),
           ("w", "wait", {"for": "reply", "from": "james", "minutes": 30}),
           ("got", "post", {"channel": ch("eng"), "text": "got it"}), ("late", "post", {"channel": ch("eng"), "text": "none"}),
           ("pause", "wait", {"for": "time", "minutes": 5}), ("end", "post", {"channel": ch("tasks"), "text": "later"})],
          [["t.fire", "say.in"], ["say.done", "w.in"], ["say.post", "w.reply_in"], ["w.done", "got.in"],
           ["w.timed_out", "late.in"], ["got.done", "pause.in"], ["pause.done", "end.in"]])
    save(env, "replies", g)
    rid = fire(env, "replies", {})
    [w] = waits(env, rid)
    assert w["node"] == "w" and run_of(env, rid)["resume_at"] == w["until"]
    asked = run_of(env, rid)["gave"]["say"]["post"]
    m = env["conn"].execute("SELECT *, (SELECT name FROM machines WHERE id = messages.machine_id) AS machine FROM messages WHERE id = ?", (asked,)).fetchone()
    with db.transaction(env["conn"]):
        reply = board.post(env["conn"], m["channel_id"], board.member_by_handle(env["conn"], "james")["id"], "seen",
                           in_thread=asked, reply_to=asked)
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


def test_a_post_named_by_hand_must_be_this_workspaces(env):
    g = G([T, ("p", "post", {"channel": ch("eng"), "thread": "post_999999", "text": "first"}),
           ("q", "post", {"channel": ch("eng"), "reply_to": "post_999999", "text": "not a reply"}),
           ("r", "post", {"channel": ch("eng"), "text": "a reply"}),
           ("s", "post", {"channel": ch("eng"), "text": "in its thread"})],
          [["t.fire", "p.in"], ["p.done", "q.in"], ["q.done", "r.in"], ["p.post", "r.reply_to"], ["r.done", "s.in"],
           ["p.post", "s.thread"]])
    save(env, "refs", g)
    run = run_of(env, fire(env, "refs", {}))
    assert run["state"] == "done", run["error"]
    conn = env["conn"]
    p, q, r, s = (dict(conn.execute("SELECT * FROM messages WHERE id = ?", (run["gave"][k]["post"],)).fetchone())
                  for k in ("p", "q", "r", "s"))
    assert p["in_thread"] is None and p["channel_id"] == int(ch("eng")[3:])   # no such post here: in the channel
    assert q["reply_to"] is None and q["in_thread"] is None                    # no such post here: not a reply
    assert r["reply_to"] == p["id"] and r["in_thread"] is None                 # a reply goes where its post is
    assert s["in_thread"] == p["id"] and s["reply_to"] is None                 # a post wired to thread: in its thread


def test_a_fields_as_types_what_it_reads_or_fails_the_run_there(env):
    g = G([T, ("items", "field", {"path": "items", "as": "list"}), ("f", "foreach", {}),
           ("n", "post", {"channel": ch("ops"), "text": "Item: {{ f.item }}"}),
           ("size", "field", {"path": "size", "as": "text"}),
           ("s", "post", {"channel": ch("ops")}), ("oops", "post", {"channel": ch("ops"), "text": "fell back"})],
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


# ------------------------------------------------------------------------------------------- calls (CVE-14)

CVE = """[extension]
id = "cve"
name = "CVE tracker"
version = "0.1.0"
publisher = "aurelio"
summary = "Scans projects for known vulnerabilities."
node = ">=0.1,<1"
platforms = ["macos-arm64"]

[run]
command = ["python", "-m", "cve"]
runtime = "python3.12"

[[commands]]
kind = "cve.scan"
title = "Scan"
params = { type = "object", properties = { project = { type = "string" } }, additionalProperties = false }
"""


@pytest.fixture
def cve(env):
    from tests.conftest import put_in_catalogue

    put_in_catalogue(env["data"] / "board.db", {"extension.toml": CVE})
    env["mac"] = make_token(env["data"], "mac", "daemon", "agent")
    beat(env)
    return env


def beat(env, machine: str = "studio", ext: str = "cve", state: str = "running"):
    """The node on `machine` says it's running the extension, or what state it's in (its heartbeat); core knows the
    machine, as its node's first report made it (TYPES-19: a heartbeat alone makes none)."""
    names.machine_number(env["conn"], machine)
    info = {"hostname": machine, "extensions": [{"id": ext, "version": "0.1.0", "state": state}]}
    assert env["c"].post("/api/agent/heartbeat", json={"info": info}, headers=env["mac"]).status_code == 200


def report(env, job: int, status: str, **more):
    """The node reports on the job, as it does when it's taken it and when it ends."""
    r = env["c"].patch(f"/api/requests/{job}", json={"status": status, **more}, headers=env["mac"])
    assert r.status_code == 200, r.text


def scan(failed: bool = True, **more) -> dict:
    """A scan whose items are posted one by one, then its counts; a failure posts why in #alerts."""
    bad = [("bad", "post", {"channel": ch("alerts"), "text": "Scan failed: {{ scan.why }}"})] if failed else []
    return G([T, ("scan", "call", {"kind": "cve.scan", "params": {"project": "MB"}, **more}), ("f", "foreach", {}),
              ("each", "post", {"channel": ch("security"), "text": "{{ f.item }}"}),
              ("said", "post", {"channel": ch("security"), "text": "{{ scan.new }} new, {{ scan.open }} open"}), *bad],
             [["t.fire", "scan.in"], ["scan.done", "f.in"], ["scan.items", "f.list"], ["f.each", "each.in"],
              ["each.done", "f.next"], ["f.finished", "said.in"], *([["scan.failed", "bad.in"]] if failed else [])])


def later(env, rid: int, seconds: float):
    """`seconds` pass for run `rid`'s waits (each began that much earlier), then the runs that can go do."""
    env["conn"].execute("""UPDATE workflow_waits SET until = until - ?, claim_by = claim_by - ?,
                                                     created_at = created_at - ? WHERE run_id = ?""",
                        (seconds, seconds, seconds, rid))
    env["conn"].execute("UPDATE workflow_runs SET resume_at = resume_at - ? WHERE id = ?", (seconds, rid))
    workflow_runs.run_ready(env["conn"])


def job_of(env, rid: int) -> dict:
    [w] = waits(env, rid)
    return dict(env["conn"].execute("SELECT *, (SELECT name FROM machines WHERE id = requests.machine_id) AS machine FROM requests WHERE id = ?", (w["job"],)).fetchone())


def jobs_end(env):
    with db.transaction(env["conn"]):
        workflow_runs.jobs(env["conn"])
    workflow_runs.run_ready(env["conn"])


def text(b: str) -> str:
    return b.split("\n")[0]


def test_a_call_runs_its_command_as_the_person_and_goes_on_with_its_answer(cve):
    save(cve, "scan", scan())
    rid = fire(cve, "scan", {})
    run, job = run_of(cve, rid), job_of(cve, rid)
    # queued as James, who switched it on, for any machine running it; the run waits as a row, the clock its timeout
    assert (job["kind"], json.loads(job["params"]), job["created_by"], job["machine"], job["status"]) == \
        ("cve.scan", {"project": "MB"}, "james", None, "queued")
    assert job["member_id"] == board.member_by_handle(cve["conn"], "james")["id"]
    [w] = waits(cve, rid)
    assert run["state"] == "waiting" and ("scan", 1, "waiting") in outcomes(run)
    assert run["resume_at"] == w["until"] and round(w["until"] - w["created_at"]) == 600        # 10 minutes
    assert run["log"][-1]["did"] == f"queued cve.scan as job {job['id']} on any machine running it, as @james"
    report(cve, job["id"], "running")
    workflow_runs.tick(cve["data"] / "board.db", None, minute=False)
    assert run_of(cve, rid)["state"] == "waiting"                                          # running: still waits
    answer = {"new": 2, "open": 5, "items": ["CVE-2026-1", "CVE-2026-2"], "text": "2 new, 5 open"}
    report(cve, job["id"], "done", result=answer)
    workflow_runs.tick(cve["data"] / "board.db", None, minute=False)                        # the clock's look
    run = run_of(cve, rid)
    assert run["state"] == "done", (run["error"], run["log"])
    assert [text(b) for b in bodies(cve, "security")] == ["CVE-2026-1", "CVE-2026-2", "2 new, 5 open"]
    assert run["gave"]["scan"]["answer"] == answer and run["gave"]["scan"]["new"] == 2
    assert ("scan.items -> f.list", 1, ["CVE-2026-1", "CVE-2026-2"]) in took(run)
    assert ("scan.new -> said.text", 1, 2) in took(run) and ("scan.done -> f.in", 1, "·") in took(run)
    assert ("scan", 1, "ran") in outcomes(run) and ("bad", 1, "skipped") in outcomes(run)
    assert f"answered (job {job['id']})" in [e.get("did") for e in run["log"]] and waits(cve, rid) == []


REL = """[extension]
id = "rel"
name = "Release"
version = "0.1.0"
publisher = "aurelio"
summary = "Releases."
node = ">=0.1,<1"
platforms = ["macos-arm64"]

[run]
command = ["python", "-m", "rel"]
runtime = "python3.12"

[[commands]]
kind = "rel.upgrade"
title = "Upgrade"
params = { type = "object", required = ["sha", "machine", "n"], additionalProperties = false, properties = { sha = { type = "string", pattern = "^[0-9a-f]{40}$" }, machine = { type = "string" }, n = { type = "integer" }, note = { type = "string" }, also = { type = "array" } } }
"""


def test_refs_nested_in_a_calls_params_are_filled_each_on_its_wire(cve):
    """FLOW-30 (release-pointman's 08:00 run failed: `'{{ sha.value }}' does not match`): a {{ ref }} inside a record
    or list literal is filled as the run reads it, a whole ref keeping its value's type, one in text written as text."""
    from tests.conftest import put_in_catalogue

    put_in_catalogue(cve["data"] / "board.db", {"extension.toml": REL})
    beat(cve, ext="rel")
    sha = "b76918377ad14e92b578734e1a0aa0b67394e5cd"
    params = {"sha": "{{ x.value }}", "machine": "{{ loop.item }}", "n": "{{ loop.index }}",
              "note": "{{ loop.index }} of {{ x.value }}", "also": ["{{ loop.item }}", 7]}
    save(cve, "rel", G([T, ("x", "field", {"path": "sha", "as": "text"}),
                        ("ms", "field", {"path": "machines", "as": "list"}), ("loop", "foreach", {}),
                        ("up", "call", {"kind": "rel.upgrade", "params": params})],
                       [["t.fire", "loop.in"], ["t.event", "x.record"], ["t.event", "ms.record"], ["ms.value", "loop.list"],
                        ["loop.each", "up.in"], ["up.done", "loop.next"]]))
    rid = fire(cve, "rel", {"sha": sha, "machines": ["studio"]})
    job = job_of(cve, rid)
    assert json.loads(job["params"]) == {"sha": sha, "machine": "studio", "n": 1, "note": f"1 of {sha}",
                                         "also": ["studio", 7]}
    run = run_of(cve, rid)
    assert ("x.value -> up.params", 1, sha) in took(run) and ("loop.index -> up.params", 1, 1) in took(run)
    assert ("loop.item -> up.params", 1, "studio") in took(run)
    report(cve, job["id"], "done", result={"text": "upgraded"})
    workflow_runs.tick(cve["data"] / "board.db", None, minute=False)
    assert run_of(cve, rid)["state"] == "done"


def test_a_calls_answer_field_wired_to_an_if_reaches_it(cve):
    """release-pointman's flowrun_3 skipped every step: a call's answer fields are outputs the validator accepts on an
    edge, and the engine dropped those edges, so its `if` gates read nothing."""
    save(cve, "gate", G([T, ("scan", "call", {"kind": "cve.scan"}), ("i", "if", {"test": "is", "b": True}),
                         ("yes", "post", {"channel": ch("security"), "text": "it changed"}),
                         ("no", "post", {"channel": ch("security"), "text": "it didn't"})],
                        [["t.fire", "scan.in"], ["scan.done", "i.in"], ["scan.server", "i.a"], ["i.true", "yes.in"],
                         ["i.false", "no.in"]]))
    rid = fire(cve, "gate", {})
    report(cve, job_of(cve, rid)["id"], "done", result={"server": True, "text": "core changed"})
    workflow_runs.tick(cve["data"] / "board.db", None, minute=False)
    run = run_of(cve, rid)
    assert run["state"] == "done", (run["error"], run["log"])
    assert ("scan.server -> i.a", 1, True) in took(run)
    assert [text(b) for b in bodies(cve, "security")] == ["it changed"]


def test_a_wire_whose_source_gave_nothing_fails_the_run(cve):
    """FLOW-31's other half: an `if` reading a wire its source never filled fails the run, rather than taking false
    and letting a release skip its steps in silence. A dry run still goes on, with nothing on the wire."""
    g = G([T, ("scan", "call", {"kind": "cve.scan"}), ("i", "if", {"test": "is", "b": True}),
           ("yes", "post", {"channel": ch("security"), "text": "it changed"}),
           ("no", "post", {"channel": ch("security"), "text": "it didn't"})],
          [["t.fire", "scan.in"], ["scan.done", "i.in"], ["scan.server", "i.a"], ["i.true", "yes.in"],
           ["i.false", "no.in"]])
    save(cve, "gate", g)
    rid = fire(cve, "gate", {})
    report(cve, job_of(cve, rid)["id"], "done", result={"text": "no server field"})
    workflow_runs.tick(cve["data"] / "board.db", None, minute=False)
    run = run_of(cve, rid)
    assert run["state"] == "failed" and run["error"].startswith("i.a: scan.server gave no value"), run["error"]
    assert ("i", 1, "failed") in outcomes(run) and bodies(cve, "security") == []
    tried = cve["c"].post(f"{URL}/gate:test", headers=cve["james"], json={"event": {}})
    assert tried.status_code == 200, tried.text
    assert [s["step"] for s in tried.json()["steps"]][-1:] == ["no"]          # a dry run's sample has no server


def test_switched_off_a_run_waiting_on_its_call_finishes_and_one_not_started_doesnt(cve):
    """FLOW-28 (boardsmith, #general 17856 [23746]): off stops the trigger and new starts, never a run going, whose
    call may be a deploy halfway; it finishes as whoever it acts as, and its log says it was switched off."""
    conn, james = cve["conn"], board.member_by_handle(cve["conn"], "james")["id"]
    save(cve, "scan", scan())
    rid = fire(cve, "scan", {})
    job = job_of(cve, rid)
    with db.transaction(conn):
        queued = wf.saw(conn, wf.get(conn, 1, "scan"), {})
        assert wf.switch(conn, wf.get(conn, 1, "scan"), on=False, member_id=james) == {"revision": 1}
        assert wf.saw(conn, wf.get(conn, 1, "scan"), {}) is None                     # its trigger stopped
    report(cve, job["id"], "done", result={"new": 1, "open": 1, "items": ["CVE-2026-9"], "text": "1 new"})
    workflow_runs.tick(cve["data"] / "board.db", None, minute=False)
    workflow_runs.tick(cve["data"] / "board.db", None, minute=False)
    run = run_of(cve, rid)
    assert run["state"] == "done" and run["acts_as"] == james, (run["error"], run["log"])
    assert [text(b) for b in bodies(cve, "security")] == ["CVE-2026-9", "1 new, 1 open"]
    assert [e["did"] for e in run["log"] if e.get("off")] == ["the workflow was switched off meanwhile: this run finishes"]
    assert (run_of(cve, queued)["state"], run_of(cve, queued)["error"]) == (
        "failed", "the workflow was switched off before it started")


def test_a_calls_job_that_fails_goes_out_of_failed_with_why_or_fails_the_run(cve):
    save(cve, "scan", scan())
    rid = fire(cve, "scan", {})
    job = job_of(cve, rid)["id"]
    report(cve, job, "failed", message="osv.dev didn't answer")
    jobs_end(cve)
    run = run_of(cve, rid)
    why = f"cve.scan (job {job}) failed: osv.dev didn't answer"
    assert run["state"] == "done" and text(bodies(cve, "alerts")[-1]) == f"Scan failed: {why}"
    assert ("scan", 1, "failed") in outcomes(run) and ("said", 1, "skipped") in outcomes(run)
    assert {"id": "scan", "kind": "call", "error": why} in [{k: e[k] for k in ("id", "kind", "error") if k in e}
                                                            for e in run["log"]]
    # with no wire on failed, the run fails, and James hears
    save(cve, "scan", scan(failed=False))
    rid = fire(cve, "scan", {})
    job = job_of(cve, rid)["id"]
    report(cve, job, "cancelled")
    jobs_end(cve)
    run = run_of(cve, rid)
    assert (run["state"], run["error"]) == ("failed", f"scan: cve.scan (job {job}) was cancelled")
    assert ("scan", 1, "failed") in outcomes(run) and ("f", 1, "skipped") in outcomes(run)
    assert waits(cve, rid) == []
    [card] = needs.for_member(cve["conn"], board.member_by_handle(cve["conn"], "james")["id"], 1)
    assert card["title"] == "Workflow scan failed" and card["msg"].startswith("scan: cve.scan")


def test_a_call_with_no_answer_in_time_fails_and_its_job_is_cancelled(cve):
    save(cve, "scan", scan(timeout_minutes=5))
    rid = fire(cve, "scan", {})
    job = job_of(cve, rid)
    [w] = waits(cve, rid)
    assert round(w["until"] - w["created_at"]) == 300
    later(cve, rid, 299)
    assert run_of(cve, rid)["state"] == "waiting"                                          # not yet
    later(cve, rid, 2)
    run = run_of(cve, rid)
    assert run["state"] == "done" and ("scan", 1, "failed") in outcomes(run)
    assert text(bodies(cve, "alerts")[-1]) == (f"Scan failed: no answer from cve.scan (job {job['id']}) in 5 min, still "
                                               "queued for any machine running it: is it on?; cancelled it")
    got = cve["conn"].execute("SELECT status, message FROM requests WHERE id = ?", (job["id"],)).fetchone()
    assert tuple(got) == ("cancelled", "its workflow stopped waiting for it")
    # one that ended as its time ran out, before the clock looked at jobs, goes on with its answer
    rid = fire(cve, "scan", {})
    report(cve, job_of(cve, rid)["id"], "done", result={"new": 0, "open": 1, "items": []})
    later(cve, rid, 301)
    run = run_of(cve, rid)
    assert run["state"] == "done" and text(bodies(cve, "security")[-1]) == "0 new, 1 open"


def test_a_call_to_a_machine_thats_off_fails_at_once_queueing_nothing(cve):
    names.machine_number(cve["conn"], "air")      # (a machine core knows, as its node's report made it: TYPES-19)
    save(cve, "scan", scan(machine="air"))
    rid = fire(cve, "scan", {})
    run = run_of(cve, rid)
    assert run["state"] == "done" and waits(cve, rid) == [] and ("scan", 1, "failed") in outcomes(run)
    assert text(bodies(cve, "alerts")[-1]) == ("Scan failed: air isn't running CVE tracker now (off, asleep or without "
                                               "it). Machines that are: studio")
    save(cve, "scan", scan(machine="studio"))
    assert run_of(cve, fire(cve, "scan", {}))["state"] == "waiting"                        # the studio is on
    # its node not heard from in two minutes: nothing's running it
    cve["conn"].execute("UPDATE agents SET last_seen = ?", (db.now() - 300,))
    save(cve, "scan", scan(failed=False))
    run = run_of(cve, fire(cve, "scan", {}))
    assert (run["state"], run["error"]) == ("failed", "scan: no machine is running CVE tracker now")
    # what the command's schema doesn't take, and a command no extension here has, fail it the same way
    beat(cve)
    save(cve, "scan", scan(params={"project": 3}))
    assert run_of(cve, fire(cve, "scan", {}))["state"] == "done"
    assert text(bodies(cve, "alerts")[-1]) == "Scan failed: params: cve.scan: 3 is not of type 'string'"
    save(cve, "scan", scan(kind="cve.nope"))
    run_of(cve, fire(cve, "scan", {}))
    assert text(bodies(cve, "alerts")[-1]) == ("Scan failed: cve.nope isn't a command of an extension in this "
                                               "workspace's catalogue")
    assert cve["conn"].execute("SELECT COUNT(*) FROM requests WHERE kind LIKE 'cve.%'").fetchone()[0] == 1


def claims(env, kinds: list[str]) -> dict | None:
    """The node on the studio asks for a job of the kinds it takes now (a node takes only those: jobs.rs)."""
    r = env["c"].post("/api/requests/claim", json={"kinds": kinds, "machine": "studio"}, headers=env["mac"])
    assert r.status_code == 200, r.text
    return r.json()


def test_a_call_goes_to_a_machine_whose_stream_says_its_extension_is_running_before_its_heartbeat_does(cve):
    # flowrun_5 (patchbay, Releases 24056 [24165]): the node said on its stream that release was running 5 s before
    # the call, and its last heartbeat still said it was starting
    from messageboard.server import stream

    beat(cve, state="starting")
    save(cve, "scan", scan(machine="studio"))
    streams = cve["c"].app.state.streams
    streams.nodes["c1"] = stream.Node(conn_id="c1", name="studio", machine="studio", version="0.3.0", protocol=2,
                                      kinds=["cve.scan"], token_name="mac",
                                      extensions=[{"id": "cve", "version": "0.1.0", "state": "running"}])
    try:
        rid = fire(cve, "scan", {})
        [w] = waits(cve, rid)
        assert run_of(cve, rid)["state"] == "waiting" and w["claim_by"] is None             # no wait for a restart
        assert run_of(cve, rid)["log"][-1]["did"].endswith("on studio, as @james")
    finally:
        streams.nodes.clear()


def test_a_call_waits_for_its_extension_to_start_on_a_machine_that_has_it_and_its_job_goes_once_it_has(cve):
    # FLOW-36: the node lists the extension, starting after its upgrade; the job waits in the queue meanwhile
    beat(cve, state="starting")
    save(cve, "scan", scan(machine="studio"))
    rid = fire(cve, "scan", {})
    run, job = run_of(cve, rid), job_of(cve, rid)
    [w] = waits(cve, rid)
    assert run["state"] == "waiting" and job["status"] == "queued" and job["machine"] == "studio"
    assert round(w["claim_by"] - w["created_at"]) == 180 and round(w["until"] - w["created_at"]) == 600
    assert run["resume_at"] == w["claim_by"]                                               # it looks again at 3 min
    assert run["log"][-1]["did"] == (f"queued cve.scan as job {job['id']} on studio, as @james; CVE tracker isn't "
                                     "running yet (studio starting): it has 3 min to start")
    # while it's down the node doesn't take its kind (boardsmith [24176]), so the job isn't sent: it stays queued
    assert claims(cve, ["node_ping"]) is None
    later(cve, rid, 120)
    assert run_of(cve, rid)["state"] == "waiting" and job_of(cve, rid)["status"] == "queued"
    # back: the node takes the kind again, and the job goes to it
    beat(cve)
    assert claims(cve, ["node_ping", "cve.scan"])["id"] == job["id"]
    later(cve, rid, 61)                                                                    # past its 3 min: taken
    [w] = waits(cve, rid)
    run = run_of(cve, rid)
    assert run["state"] == "waiting" and w["claim_by"] is None and run["resume_at"] == w["until"]
    report(cve, job["id"], "done", result={"new": 1, "open": 1, "items": ["CVE-2026-9"]})
    jobs_end(cve)
    run = run_of(cve, rid)
    assert run["state"] == "done", (run["error"], run["log"])
    assert [text(b) for b in bodies(cve, "security")] == ["CVE-2026-9", "1 new, 1 open"]


def test_a_call_whose_extension_doesnt_start_in_3_minutes_fails_saying_so_and_its_job_is_cancelled(cve):
    beat(cve, state="failed")
    save(cve, "scan", scan())                                                              # any machine that has it
    rid = fire(cve, "scan", {})
    job = job_of(cve, rid)
    assert run_of(cve, rid)["log"][-1]["did"].endswith("CVE tracker isn't running yet (studio failed): it has 3 min "
                                                        "to start")
    later(cve, rid, 179)
    assert run_of(cve, rid)["state"] == "waiting"                                          # not yet
    later(cve, rid, 2)
    run = run_of(cve, rid)
    assert run["state"] == "done" and ("scan", 1, "failed") in outcomes(run) and waits(cve, rid) == []
    assert text(bodies(cve, "alerts")[-1]) == (f"Scan failed: CVE tracker didn't start on any machine that has it in "
                                               f"3 min (it says studio failed), so cve.scan (job {job['id']}) never "
                                               "ran; cancelled it")
    got = cve["conn"].execute("SELECT status, message FROM requests WHERE id = ?", (job["id"],)).fetchone()
    assert tuple(got) == ("cancelled", "its extension didn't start in time")


def test_a_call_waits_while_its_extension_is_being_installed_on_a_machine_thats_on(cve):
    from messageboard.server import ext_scope

    # a node just upgraded reinstalls its extensions: this one isn't on its list at all, but its install is open
    beat(cve, ext="other")
    save(cve, "scan", scan(machine="studio", failed=False))
    run = run_of(cve, fire(cve, "scan", {}))
    assert (run["state"], run["error"]) == ("failed", "scan: studio isn't running CVE tracker now (off, asleep or "
                                                      "without it). Machines that are: none")
    with db.transaction(cve["conn"]):
        install = ext_scope.queue(cve["conn"], 1, "studio", "cve", "extension.install")
    assert claims(cve, ["extension.install"])["id"] == install                             # the studio is on
    rid = fire(cve, "scan", {})
    assert run_of(cve, rid)["log"][-1]["did"].endswith("(studio installing): it has 3 min to start")
    # one for a machine that's off doesn't count: it fails at once
    cve["conn"].execute("UPDATE agents SET last_seen = ?", (db.now() - 300,))
    run = run_of(cve, fire(cve, "scan", {}))
    assert run["state"] == "failed" and run["error"].startswith("scan: studio isn't running CVE tracker now")


def test_a_call_never_runs_one_of_cores_own_kinds(cve):
    # a secret's, a pane's or a permission's job to a node: no extension takes their names (EXT-96: the manifest
    # refuses them), and though a machine says it runs one so called, POST /jobs refuses those kinds, and so does a call
    for ext, kind in (("secret", "secret.get"), ("pane", "pane.open"), ("permission", "permission.ask")):
        beat(cve, ext=ext)
        save(cve, "scan", scan(kind=kind, params={}))
        run = run_of(cve, fire(cve, "scan", {}))
        assert run["state"] == "done" and waits(cve, run["id"]) == [], (kind, run["log"])
        assert text(bodies(cve, "alerts")[-1]) == (f"Scan failed: {kind} is one of core's own kinds, not an "
                                                   "extension's command")
        assert cve["conn"].execute("SELECT COUNT(*) FROM requests WHERE kind = ?", (kind,)).fetchone()[0] == 0


def test_a_calls_dry_run_gives_its_sample_and_queues_nothing(cve):
    save(cve, "scan", scan())
    got = cve["c"].post(f"{URL}/scan:test", headers=cve["james"], json={"event": {}}).json()
    # (a call's step has no kind in the typed answer: WorkflowStepKind has none for it yet)
    assert {"step": "scan", "would": "run cve.scan on a machine running it, then wait for its answer "
                                     "(up to 10 min)"} in got["steps"]
    assert [s["would"] for s in got["steps"] if s["step"] == "each"] == [f"post in {ch('security')}: <scan's first item>",
                                                                        f"post in {ch('security')}: <scan's second item>"]
    assert [(n["node"], n["outcome"]) for n in got["nodes"] if n["node"] in ("scan", "bad")] == [
        ("scan", "ran"), ("bad", "skipped")]
    assert cve["conn"].execute("SELECT COUNT(*) FROM requests WHERE kind LIKE 'cve.%'").fetchone()[0] == 0


def test_a_run_that_ends_while_its_call_waits_cancels_the_job(cve):
    g = G([T, ("scan", "call", {"kind": "cve.scan"}), ("s", "stop", {"as": "failed", "why": "enough"})],
          [["t.fire", "scan.in"], ["t.fire", "s.in"]])
    save(cve, "scan", g)
    rid = fire(cve, "scan", {})
    run = run_of(cve, rid)
    assert (run["state"], run["error"]) == ("failed", "enough") and waits(cve, rid) == []
    job = cve["conn"].execute("SELECT status, message FROM requests WHERE kind = 'cve.scan'").fetchone()
    assert tuple(job) == ("cancelled", "its workflow run ended")
