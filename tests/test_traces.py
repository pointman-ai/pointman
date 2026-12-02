"""Traces in core (MB-669; James, thread 23172 [23222], [23223]): TraceService's six calls. A run's node sends its
events in order, once each; its gzipped log goes to storage; anyone who sees the run's channel reads its shape, and
only the agent's person and the workspace's owners and admins its words; a channel's waterfall is drawn as
pointman-trace drew it from the run's log (tests/fixtures/traces, made by its make.py); and the words are searched.
The live event: test_typed_events_traces.py."""

import gzip
import hashlib
import json
import time
from datetime import datetime, timezone
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db
from messageboard.server.app import create_app
from messageboard.typed import traces
from tests import fake_waker
from tests.test_server import make_token
from tests.test_terminals import device

pytestmark = pytest.mark.both_cores     # the Rust core answers some of these calls (tests/both_cores.py)

WS = "/v1/workspaces/ws_1"
FIXTURES = Path(__file__).parent / "fixtures" / "traces"
EXPECTED = json.loads((FIXTURES / "waterfalls.json").read_text())
RUN = EXPECTED["run"]["id"]          # 41, as the fixture's span ids have it


@pytest.fixture
def core(tmp_path, monkeypatch):
    """@james (the owner), @rose (who spawned @scene, an agent on studio) and @lee (a member); studio's node and
    nixos's; two channels, Setup and Answers, each with a first post of @james's."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        out = {"c": c, "data": tmp_path, "james": make_token(tmp_path, "james", "admin"),
               "rose": make_token(tmp_path, "rose", "member"), "lee": make_token(tmp_path, "lee", "member"),
               "scene": make_token(tmp_path, "scene", "member", "agent"),
               "mac": make_token(tmp_path, "mac", "agent"), "nixos": make_token(tmp_path, "nixos", "agent")}
        device(tmp_path, "james")
        bind(out, "mac", "studio")
        bind(out, "nixos", "nixos")
        sql(out, "UPDATE members SET spawned_by = (SELECT id FROM members WHERE handle = 'rose') WHERE handle = 'scene'")
        (out["a"], out["a_post"]), (out["b"], out["b_post"]) = made(out, "Setup"), made(out, "Answers")
        yield out


def sql(core, statement, args=()):
    conn = db.connect(core["data"] / "board.db")
    try:
        rows = conn.execute(statement, args)
        return [dict(r) for r in rows.fetchall()] if rows.description else []
    finally:
        conn.close()


def bind(core, token_name, machine):
    sql(core, "WITH mc AS (INSERT INTO machines (name, created_at) VALUES (?, 0) ON CONFLICT (name) DO UPDATE SET "
        "name = excluded.name RETURNING id) INSERT INTO node_machines (token_id, machine_id, bound_at) "
        "SELECT t.id, mc.id, ? FROM tokens t, mc WHERE t.name = ?",
        (machine, time.time(), token_name))


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def made(core, name) -> tuple[int, int]:
    """A channel named `name`, made by @james with a first post: (its id, that post's)."""
    cid = fake_waker.channel(core["data"], name, "james", "Today's work")
    return cid, sql(core, "SELECT last_post_id FROM channels WHERE id = ?", (cid,))[0]["last_post_id"]


def run(core, rid=RUN, channel=None, machine="studio", status="done", started_ms=None, ended_ms=None) -> str:
    """@scene's run `rid`, woken in `channel` (the first) by its first post, on `machine`, as the waker makes it."""
    started = (started_ms or EXPECTED["run"]["started_ms"]) / 1000
    ended = (ended_ms or EXPECTED["run"]["ended_ms"]) / 1000 if status != "running" else None
    if machine:         # the machine, as core makes it the first time it hears of it
        sql(core, "INSERT INTO machines (name, created_at) VALUES (?, 0) ON CONFLICT (name) DO NOTHING", (machine,))
    sql(core, """INSERT INTO agent_runs (id, member_id, channel_id, trigger_message_id, status, started_at, finished_at,
                                         machine_id)
                 SELECT ?, m.id, k.id, (SELECT MIN(id) FROM messages WHERE channel_id = k.id), ?, ?, ?,
                        (SELECT id FROM machines WHERE name = ?) FROM members m, channels k
                 WHERE m.handle = 'scene' AND k.id = ?""", (rid, status, started, ended, machine, channel or core["a"]))
    return f"run_{rid}"


def iso(ms: int) -> str:
    return datetime.fromtimestamp(ms / 1000, timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")


def seq(e: dict) -> str:
    """An event's seq as its JSON has it (0 left out, as protobuf's JSON leaves out a zero)."""
    return e.get("seq", "0")


def ms_of(stamp: str) -> int:
    return int(datetime.fromisoformat(stamp.replace("Z", "+00:00")).timestamp() * 1000)


def events_of(channels: dict[int, int]) -> list[dict]:
    """The fixture's log as its node sends it (MB-669's mapping, tracenode's half): the prompt, each text and tool
    call with its model call's usage and request, each tool result, each turn's end with its cost (the session's
    total less the one before). `channels`: the fixture's numbers as this core's channels, in board calls' `channel`
    and create_post's results."""
    out, total, at, tools = [], 0.0, EXPECTED["run"]["started_ms"], {}

    def add(kind, **f):
        out.append({"seq": len(out), "at": iso(at), "kind": f"KIND_{kind}",
                    **{k: v for k, v in f.items() if v not in (None, False)}})

    add("PROMPT", text=EXPECTED["run"]["prompt"])
    for line in (FIXTURES / f"run-{RUN}.json").read_text().splitlines():
        e = json.loads(line)
        if e.get("timestamp"):
            at = ms_of(e["timestamp"])
        if e["type"] == "system":
            add("SYSTEM")
        elif e["type"] == "assistant":
            msg, u = e["message"], e["message"].get("usage") or {}
            common = {"model": msg.get("model"), "request": e.get("request_id"), "parentCall": e.get("parent_tool_use_id"),
                      "tokensIn": u.get("input_tokens", 0) + u.get("cache_creation_input_tokens", 0),
                      "tokensOut": u.get("output_tokens", 0), "tokensCached": u.get("cache_read_input_tokens", 0)}
            for b in msg["content"]:
                if b["type"] == "text":
                    add("TEXT", text=b["text"], **common)
                else:
                    inp = {k: channels.get(v, v) if k == "channel" else v for k, v in b["input"].items()}
                    add("TOOL_CALL", tool=b["name"], call=b["id"], text=json.dumps(inp, ensure_ascii=False), **common)
                    tools[b["id"]] = b["name"]
        elif e["type"] == "user":
            for b in e["message"]["content"]:
                add("TOOL_RESULT", tool=tools[b["tool_use_id"]], call=b["tool_use_id"],
                    text=renumbered(b["content"], channels), error=b.get("is_error"),
                    parentCall=e.get("parent_tool_use_id"))
        elif e["type"] == "result":
            cost, total = round(e["total_cost_usd"] - total, 6), e["total_cost_usd"]
            add("TURN_END", costUsd=cost, ms=e.get("duration_ms"), error=e.get("is_error"))
    return out


def append(core, events, rid=f"run_{RUN}", who="mac", status=200):
    return ok(core["c"].post(f"{WS}/runs/{rid}/events:append", headers=core[who], json={"events": events}), status)


def listed(core, rid=f"run_{RUN}", who="james", **query) -> list[dict]:
    return ok(core["c"].get(f"{WS}/runs/{rid}/events", headers=core[who], params=query)).get("events", [])


def sent(core) -> list[dict]:
    """The fixture's run, its events sent by studio's node."""
    run(core)
    events = events_of({900: core["a"], 901: core["b"]})
    for n in range(0, len(events), 7):
        append(core, events[n:n + 7])
    return events


# ---------------------------------------------------------------- appending


def test_a_runs_node_appends_its_events_in_order_and_once_each(core):
    rid = run(core, status="running")
    first = [{"seq": n, "kind": "KIND_TEXT", "text": f"line {n}"} for n in range(3)]
    assert append(core, first, rid) == {"last": "2"}
    again = [{"seq": 1, "kind": "KIND_TEXT", "text": "line 1, sent again"}, first[2],
             {"seq": 3, "kind": "KIND_TEXT", "text": "line 3"}]
    assert append(core, again, rid) == {"last": "3"}                       # a retry is safe: the first copy stays
    assert [(seq(e), e["text"]) for e in listed(core, rid)] == [("0", "line 0"), ("1", "line 1"), ("2", "line 2"),
                                                                 ("3", "line 3")]
    gap = append(core, [{"seq": 5, "kind": "KIND_TEXT"}], rid, status=409)["error"]
    assert gap["last"] == 3 and "from seq 4" in gap["message"]              # resume from core's last
    assert "no gaps" in append(core, [{"seq": 4, "kind": "KIND_TEXT"}, {"seq": 6, "kind": "KIND_TEXT"}], rid,
                               status=422)["error"]["message"]
    assert "in seq order" in append(core, [{"seq": 5, "kind": "KIND_TEXT"}, {"seq": 4, "kind": "KIND_TEXT"}], rid,
                                    status=422)["error"]["message"]
    assert append(core, [{"seq": 4, "kind": "KIND_TEXT"}], rid, who="nixos", status=403)    # another machine's node
    assert append(core, [{"seq": 4, "kind": "KIND_TEXT"}], rid, who="james", status=403)    # nodes only
    assert append(core, [{"seq": 4, "kind": "KIND_TEXT"}], "run_999", status=404)
    assert sql(core, "SELECT first_seq, last_seq FROM run_event_batches ORDER BY event_id") == [
        {"first_seq": 0, "last_seq": 2}, {"first_seq": 3, "last_seq": 3}]  # a live event a batch, of what was new


def test_a_running_runs_activity_comes_with_its_events_once_it_changed(core):
    """VEL-9: a run's later steps ride on the append its node makes anyway, not a PATCH each, and are kept as the
    run's while it's going."""
    rid = run(core, status="running")

    def send(seq, kind, **doing):
        return ok(core["c"].post(f"{WS}/runs/{rid}/events:append", headers=core["mac"],
                                 json={"events": [{"seq": seq, "kind": kind}], **doing}))

    def now():
        return sql(core, "SELECT activity, steps, activity_at FROM agent_runs WHERE id = ?", (RUN,))[0]

    send(0, "KIND_PROMPT")
    assert now() == {"activity": None, "steps": None, "activity_at": None}         # nothing said
    send(1, "KIND_TOOL_CALL", activity="Reading wake.py", steps=1)
    first = now()
    assert (first["activity"], first["steps"]) == ("Reading wake.py", 1) and first["activity_at"]
    send(2, "KIND_TOOL_RESULT", activity="Reading wake.py", steps=1)
    assert now()["activity_at"] == first["activity_at"]                          # the same again: nothing written
    send(3, "KIND_TOOL_CALL", activity="Running the tests", steps=2)
    assert (now()["activity"], now()["steps"]) == ("Running the tests", 2)
    assert sorted(r["activity"] for r in sql(core, "SELECT activity FROM run_activity WHERE run_id = ?", (RUN,))) == [
        "Reading wake.py", "Running the tests"]                                     # its history, as a PATCH keeps it
    too_long = core["c"].post(f"{WS}/runs/{rid}/events:append", headers=core["mac"],
                              json={"events": [{"seq": 4, "kind": "KIND_TEXT"}], "activity": "x" * 301})
    assert "activity" in ok(too_long, 422)["error"]["message"]                     # as PATCH's 300

    sql(core, "UPDATE agent_runs SET status = 'done' WHERE id = ?", (RUN,))
    send(4, "KIND_TURN_END", activity="Posting on the board", steps=3)             # a batch sent after its end
    assert (now()["activity"], now()["steps"]) == ("Running the tests", 2)


def test_a_finished_runs_events_make_no_live_event(core):
    """A backfill's, or a batch sent after its run ended: an app reads it again with GetTrace on run.updated."""
    events = sent(core)
    assert len(listed(core)) == len(events)
    assert sql(core, "SELECT count(*) AS n FROM events WHERE kind = 'run.events'") == [{"n": 0}]
    assert sql(core, "SELECT count(*) AS n FROM run_event_batches") == [{"n": 0}]


def test_a_run_from_before_machines_were_kept_is_its_wake_jobs(core):
    """A run woken before agent_runs.machine (the backfill's): its agent.wake job's machine, kept once found."""
    rid = run(core, machine=None)
    sql(core, """WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('studio', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) INSERT INTO requests (kind, params, member_id, machine_id, created_at, updated_at)
                 SELECT 'agent.wake', ?, id, (SELECT id FROM mc), 0, 0 FROM members WHERE handle = 'scene'""",
        (json.dumps({"run_id": RUN, "handle": "scene"}),))
    append(core, [{"seq": 0, "kind": "KIND_PROMPT", "text": "hi"}], rid, who="nixos", status=403)
    assert append(core, [{"seq": 0, "kind": "KIND_PROMPT", "text": "hi"}], rid) == {}        # last: 0
    assert sql(core, "SELECT (SELECT name FROM machines WHERE id = agent_runs.machine_id) AS machine FROM agent_runs WHERE id = ?", (RUN,)) == [{"machine": "studio"}]


def test_the_waker_keeps_the_machine_it_woke_a_run_on(core):
    from messageboard.server import waking

    conn = db.connect(core["data"] / "board.db")
    try:
        trigger = dict(conn.execute("SELECT id, channel_id, in_thread FROM messages WHERE id = ?",
                                    (core["a_post"],)).fetchone())
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        rid = waking.create_run(conn, scene, trigger, "sess-1", None, "studio")
    finally:
        conn.close()
    assert sql(core, "SELECT (SELECT name FROM machines WHERE id = agent_runs.machine_id) AS machine FROM agent_runs WHERE id = ?", (rid,)) == [{"machine": "studio"}]


# ---------------------------------------------------------------- reading, and whose words


def test_words_are_for_the_agents_person_and_the_owners(core):
    events = sent(core)
    for who in ("james", "rose", "scene"):          # the owner, who spawned @scene, and @scene itself (as rose)
        got = listed(core, who=who)
        assert [seq(e) for e in got] == [str(n) for n in range(len(events))]
        assert got[0]["text"] == EXPECTED["run"]["prompt"] and not any(e.get("withheld") for e in got)
    shape = listed(core, who="lee")
    assert [seq(e) for e in shape] == [str(n) for n in range(len(events))]
    assert not any("text" in e for e in shape) and all(e["withheld"] for e in shape if events[int(seq(e))].get("text"))
    assert [e.get("tool") for e in shape if e["kind"] == "KIND_TOOL_CALL"] == [
        "Bash", "Read", "Grep", "Task", "Read", "mcp__pointman__create_post", "mcp__pointman__create_post"]
    # placed by its shape alone: the second wake's reply, read from its result's channel_id, is in Answers
    b = ok(core["c"].get(f"{WS}/trace", headers=core["lee"], params={"channel": f"ch_{core['b']}"}))["trace"]["view"]
    assert [s["id"] for s in b["spans"] if s["kind"] == "KIND_RUN"] == ["r:41", "r:41.1"]
    view = ok(core["c"].get(f"{WS}/trace", headers=core["lee"], params={"channel": f"ch_{core['a']}"}))["trace"]["view"]
    assert not any("input" in s or "output" in s for s in view["spans"])
    assert all(s["withheld"] for s in view["spans"])            # every span says so (traceapps, [23543])
    mine = ok(core["c"].get(f"{WS}/trace", headers=core["rose"], params={"channel": f"ch_{core['a']}"}))["trace"]["view"]
    assert not any(s.get("withheld") for s in mine["spans"])     # @scene's person reads its words
    assert {s["name"]: s.get("detail", "") for s in view["spans"] if s["kind"] in ("KIND_TOOL", "KIND_TASK")} == {
        "Bash": "", "Read": "", "Grep": "", "Sub-agent": ""}        # the tools, none of their inputs


def test_list_run_events_pages_by_seq_and_kind(core):
    sent(core)
    page = ok(core["c"].get(f"{WS}/runs/run_{RUN}/events", headers=core["james"], params={"limit": 3}))
    assert [seq(e) for e in page["events"]] == ["0", "1", "2"] and page["page"]["next"] == "2"
    more = listed(core, after=page["page"]["next"], limit=2)
    assert [seq(e) for e in more] == ["3", "4"]
    results = listed(core, kinds="KIND_TOOL_RESULT")
    assert [e["call"] for e in results] == ["tu_1", "tu_2", "tu_3", "tu_5", "tu_4", "tu_6", "tu_7"]
    assert [e.get("error", False) for e in results] == [False, False, True, False, False, False, False]


def test_a_run_in_a_channel_you_cant_see_isnt_there(core):
    sent(core)
    r = core["c"].post(f"{WS}/dms:open", headers=core["james"], json={"members": [{"name": "rose"}]})
    assert r.status_code in (200, 201), r.text
    sql(core, "UPDATE agent_runs SET channel_id = ? WHERE id = ?", (int(r.json()["channel"]["id"][3:]), RUN))
    assert core["c"].get(f"{WS}/runs/run_{RUN}/events", headers=core["lee"]).status_code == 404
    assert listed(core, who="rose")


# ---------------------------------------------------------------- the waterfall, as pointman-trace drew it


def spans_of(view: dict, handles: dict[str, str]) -> list[dict]:
    """A WaterfallView's spans in the extension's block's words."""
    def n(s, k):
        return int(s[k]) if k in s else None

    return [{"id": s["id"], "parent": s.get("parent"), "kind": s["kind"].removeprefix("KIND_").lower(),
             "name": s["name"], "detail": s.get("detail", ""),
             "agent": handles.get(s.get("agent", {}).get("id")), "model": s.get("model"),
             "service": s.get("service"), "start_ms": int(s.get("startMs", 0)), "end_ms": n(s, "endMs"),
             "cost_usd": s.get("costUsd"), "tokens_in": n(s, "tokensIn"), "tokens_out": n(s, "tokensOut"),
             "tokens_cached": n(s, "tokensCached"), "state": s["state"].removeprefix("STATE_").lower(),
             "input": s.get("input"), "output": s.get("output")} for s in view["spans"]]


def expected(key: str, channels: dict[int, int]) -> dict:
    block = EXPECTED["waterfalls"][key]
    spans = [{"id": s["id"], "parent": s.get("parent"), "kind": s["kind"], "name": s["name"],
              "detail": str(channels.get(int(s["detail"]), s["detail"])) if s.get("detail", "").isdigit()
              else s.get("detail", ""),
              **{k: s.get(k) for k in ("agent", "model", "service", "start_ms", "end_ms", "cost_usd", "tokens_in",
                                       "tokens_out", "tokens_cached", "state")},
              "input": renumbered(s.get("input"), channels), "output": renumbered(s.get("output"), channels)}
             for s in block["spans"]]
    return {"state": block["state"], "started": ms_of(block["started"]), "totals": block["totals"], "spans": spans}


def renumbered(text: str | None, channels: dict[int, int]) -> str | None:
    """A board call's input or create_post's result as events_of sends it: the fixture's channels as this core's."""
    for was, now in channels.items():
        if text:
            text = text.replace(f'"channel": {was}', f'"channel": {now}').replace(f"(ch_{was})", f"(ch_{now})")
    return text


def drawn(view: dict, handles: dict[str, str]) -> dict:
    totals = {k: (float(v) if k == "cost_usd" else int(v)) for k, v in
              {"ms": view["totals"].get("ms", 0), "cost_usd": view["totals"].get("costUsd", 0.0),
               "tokens": view["totals"].get("tokens", 0), "tokens_cached": view["totals"].get("tokensCached", 0),
               "llm_calls": view["totals"].get("llmCalls", 0), "tool_calls": view["totals"].get("toolCalls", 0),
               "errors": view["totals"].get("errors", 0)}.items()}
    return {"state": view["state"].removeprefix("STATE_").lower(), "started": ms_of(view["started"]), "totals": totals,
            "spans": spans_of(view, handles)}


def test_the_waterfall_is_pointman_traces_from_the_runs_events(core):
    sent(core)
    channels = {900: core["a"], 901: core["b"]}
    scene = sql(core, "SELECT id FROM members WHERE handle = 'scene'")[0]["id"]
    handles = {f"mem_{scene}": "scene"}
    for key, params in (("900", {"channel": f"ch_{core['a']}"}), ("901", {"channel": f"ch_{core['b']}"}),
                        ("None", {"run": f"run_{RUN}"})):
        view = ok(core["c"].get(f"{WS}/trace", headers=core["james"], params=params))["trace"]["view"]
        assert drawn(view, handles) == expected(key, channels), key
    a = ok(core["c"].get(f"{WS}/trace", headers=core["james"], params={"channel": f"ch_{core['a']}"}))["trace"]["view"]
    assert a["title"] == "Setup" and a["channel"]["id"] == f"ch_{core['a']}"       # its channel's name
    live = ok(core["c"].get(f"{WS}/trace", headers=core["james"], params={"channel": f"ch_{core['a']}",
                                                                           "compact": "true"}))["trace"]["view"]
    assert live["compact"] is True and [s["kind"] for s in live["spans"]] == ["KIND_AGENT", "KIND_RUN"]


def test_a_running_run_is_live_and_its_spawner_is_above_it(core):
    run(core, status="running")
    append(core, events_of({900: core["a"], 901: core["b"]})[:6])       # its prompt, then its first tool call
    sql(core, "UPDATE members SET kind = 'agent' WHERE handle = 'rose'")  # spawned by an agent in the trace
    run(core, rid=42, status="running")
    sql(core, "UPDATE agent_runs SET member_id = (SELECT id FROM members WHERE handle = 'rose') WHERE id = 42")
    view = ok(core["c"].get(f"{WS}/trace", headers=core["james"], params={"channel": f"ch_{core['a']}"}))["trace"]["view"]
    assert view["state"] == "STATE_LIVE"
    by = {s["id"]: s for s in view["spans"]}
    assert by["a:scene"]["parent"] == "a:rose" and "endMs" not in by["r:41"] and by["t:tu_1"]["state"] == "STATE_RUNNING"


# ---------------------------------------------------------------- the traces list


def test_the_traces_list_has_a_row_per_channel_with_its_totals(core):
    sent(core)
    got = ok(core["c"].get(f"{WS}/traces", headers=core["lee"], params={"days": 366}))["traces"]
    rows = {int(r["channel"]["id"][3:]): r for r in got["items"]}
    assert set(rows) == {core["a"], core["b"]}
    want = EXPECTED["waterfalls"]
    for n, key in ((core["a"], "900"), (core["b"], "901")):
        r = rows[n]
        assert r["state"] == "STATE_DONE" and [m["name"] for m in r["machines"]] == ["studio"]
        assert {k: int(v) for k, v in r["totals"].items() if k != "costUsd"} == {
            "ms": want[key]["totals"]["ms"], "tokens": want[key]["totals"]["tokens"],
            "tokensCached": want[key]["totals"]["tokens_cached"], "llmCalls": want[key]["totals"]["llm_calls"],
            "toolCalls": want[key]["totals"]["tool_calls"], **({"errors": 1} if key == "900" else {})}
    assert rows[core["a"]]["title"] == "Setup"                                       # its channel's name
    assert sql(core, "SELECT run_id FROM run_summaries") == [{"run_id": RUN}]      # a finished run, summed up once
    again = ok(core["c"].get(f"{WS}/traces", headers=core["lee"], params={"days": 366}))["traces"]
    assert again == got


# ---------------------------------------------------------------- search


def hits(core, query, who="james") -> list[dict]:
    return ok(core["c"].post(f"{WS}/traces:search", headers=core[who], json={"query": query})).get("hits", [])


def test_search_finds_a_word_from_a_tool_result(core):
    sent(core)
    got = hits(core, "zanzibar")
    assert len(got) == 1
    hit = got[0]
    assert hit["kind"] == "KIND_TOOL_RESULT" and hit["run"]["id"] == f"run_{RUN}"
    assert hit["channel"]["id"] == f"ch_{core['a']}" and "zanzibar" in hit["snippet"]
    assert hits(core, "zanzibar from:@scene", "rose")
    assert hits(core, "zanzibar is:tool_call") == []
    assert hits(core, "zanzibar", "lee") == []                  # not their agent's: its words aren't theirs
    assert core["c"].post(f"{WS}/traces:search", headers=core["james"],
                          json={"query": "zanzibar is:nothing"}).status_code == 422


def test_only_an_agents_own_words_go_to_the_meaning_index(core):
    """Prompts, text and thinking: tool calls and results stay in the words index alone (boardsmith, [23332])."""
    sent(core)
    queued = sql(core, """SELECT DISTINCT e.kind FROM trace_outbox o JOIN run_events e ON e.id = o.run_event_id
                          ORDER BY e.kind""")
    assert [r["kind"] for r in queued] == ["prompt", "text"]
    conn = db.connect(core["data"] / "board.db")
    try:
        from messageboard.server import search
        conn.execute("DELETE FROM trace_outbox")
        search.rebuild(conn)
        assert [r[0] for r in conn.execute("""SELECT DISTINCT e.kind FROM trace_outbox o
                                              JOIN run_events e ON e.id = o.run_event_id ORDER BY e.kind""")] == [
            "prompt", "text"]
    finally:
        conn.close()


def test_an_events_words_leave_the_index_with_it(core):
    sent(core)
    sql(core, "DELETE FROM agent_runs WHERE id = ?", (RUN,))
    assert sql(core, "SELECT count(*) AS n FROM words_docs WHERE kind = 'trace'") == [{"n": 0}]
    assert hits(core, "zanzibar") == []


# ---------------------------------------------------------------- the whole log


def test_a_runs_log_is_the_workspaces_bytes_kept_in_storage(core):
    rid = run(core)
    log = gzip.compress((FIXTURES / f"run-{RUN}.json").read_bytes())
    sha = hashlib.sha256(log).hexdigest()
    attach = f"{WS}/runs/{rid}/log:attach"
    assert core["c"].post(attach, headers=core["mac"], json={"sha256": sha}).status_code == 404     # not sent yet
    up = ok(core["c"].post(f"{WS}/uploads", headers=core["mac"], json={"sha256": sha, "size": len(log)}), 201)["upload"]
    ok(core["c"].put(f"{WS}/uploads/{up['id']}", headers=core["mac"], params={"offset": 0}, content=log))
    got = ok(core["c"].post(attach, headers=core["mac"], json={"sha256": sha}))["log"]
    assert got["sha256"] == sha and int(got["bytes"]) == len(log) and got["run"]["id"] == rid
    assert core["c"].post(attach, headers=core["nixos"], json={"sha256": sha}).status_code == 403
    assert sql(core, "SELECT blob, bytes FROM run_logs") == [{"blob": sha, "bytes": len(log)}]
    conn = db.connect(core["data"] / "board.db")
    try:
        assert db.blob_in_use(conn, sha)            # kept: storage's garbage collection leaves it
    finally:
        conn.close()


# ---------------------------------------------------------------- the MCP tools


def test_agents_have_the_reading_calls_as_tools_and_not_the_nodes(core):
    from tests.test_board import call, mcp

    sent(core)
    names = {t["name"] for t in mcp(core["c"], core["scene"], "tools/list", {})["result"]["tools"]}
    assert {"list_run_events", "get_trace", "list_traces", "search_traces"} <= names
    assert not {"append_run_events", "attach_run_log"} & names
    text, failed = call(core["c"], core["scene"], "search_traces", query="zanzibar")
    assert not failed and "zanzibar" in text and f"run_{RUN}" in text, text
    text, failed = call(core["c"], core["scene"], "get_trace", channel=f"ch_{core['a']}", compact=True)
    assert not failed and "r:41" in text, text


# ---------------------------------------------------------------- how long they're kept (James, thread 23172 [23403])


DAY = 86_400


def pruned(core, days_after_end: float) -> tuple[int, int]:
    """typed/traces.prune as the hourly janitor runs it, that many days after the fixture's run ended."""
    from messageboard.typed import traces

    gone = []
    conn = db.connect(core["data"] / "board.db")
    try:
        got = traces.prune(conn, lambda c, shas: gone.extend(shas),
                           now=EXPECTED["run"]["ended_ms"] / 1000 + days_after_end * DAY)
    finally:
        conn.close()
    core["collected"] = gone
    return got


def attach_log(core, rid=f"run_{RUN}") -> str:
    log = gzip.compress((FIXTURES / f"run-{RUN}.json").read_bytes())
    sha = hashlib.sha256(log).hexdigest()
    up = ok(core["c"].post(f"{WS}/uploads", headers=core["mac"], json={"sha256": sha, "size": len(log)}), 201)["upload"]
    ok(core["c"].put(f"{WS}/uploads/{up['id']}", headers=core["mac"], params={"offset": 0}, content=log))
    ok(core["c"].post(f"{WS}/runs/{rid}/log:attach", headers=core["mac"], json={"sha256": sha}))
    return sha


def test_a_finished_run_loses_its_words_and_log_past_its_workspaces_days_and_keeps_its_shape(core):
    events = sent(core)
    sha = attach_log(core)
    rows = ok(core["c"].get(f"{WS}/traces", headers=core["james"], params={"days": 366}))["traces"]["items"]
    assert sql(core, "SELECT trace_days FROM workspaces WHERE id = 1") == [{"trace_days": 90}]      # a new one's
    assert pruned(core, 89) == (0, 0) and hits(core, "zanzibar")                                   # not yet
    worded = sum(1 for e in events if e.get("text"))
    assert pruned(core, 91) == (worded, 1) and core["collected"] == [sha]
    after = listed(core)
    assert [seq(e) for e in after] == [str(n) for n in range(len(events))] and not any("text" in e for e in after)
    assert [e.get("tool") for e in after if e["kind"] == "KIND_TOOL_CALL"][0] == "Bash"           # the shape stays
    assert sql(core, "SELECT count(*) AS n FROM run_logs") == [{"n": 0}]
    assert sql(core, "SELECT count(*) AS n FROM words_docs WHERE kind = 'trace'") == [{"n": 0}] and not hits(core, "zanzibar")
    assert ok(core["c"].get(f"{WS}/traces", headers=core["james"], params={"days": 366}))["traces"]["items"] == rows
    assert {r["kind"] for r in sql(core, """SELECT DISTINCT e.kind FROM trace_outbox o
                                           JOIN run_events e ON e.id = o.run_event_id""")} == {"prompt", "text"}
    assert pruned(core, 92) == (0, 0)                                                              # once


def test_a_workspace_that_keeps_them_for_good_and_a_running_run_keep_their_words(core):
    sent(core)
    run(core, rid=42, status="running")
    append(core, [{"seq": 0, "kind": "KIND_PROMPT", "text": "still going"}], "run_42")
    sql(core, "UPDATE workspaces SET trace_days = 0 WHERE id = 1")
    assert pruned(core, 10_000) == (0, 0)
    sql(core, "UPDATE workspaces SET trace_days = 1 WHERE id = 1")
    assert pruned(core, 10_000)[0] > 0
    assert listed(core, "run_42")[0]["text"] == "still going"


@pytest.mark.both_cores
def test_its_owners_and_admins_set_how_long(core):
    assert ok(core["c"].get(WS, headers=core["james"]))["workspace"]["traceDays"] == 90
    # nothing given is no change: never "for good" by omission (boardsmith, [23442])
    assert ok(core["c"].patch(WS, headers=core["james"], json={"changes": {}}))["workspace"]["traceDays"] == 90
    got = ok(core["c"].patch(WS, headers=core["james"], json={"changes": {"traceDays": 30}}))["workspace"]
    assert got["traceDays"] == 30
    assert [w["traceDays"] for w in ok(core["c"].get("/v1/workspaces", headers=core["rose"]))["workspaces"]] == [30]
    for who in ("rose", "scene"):           # a member, and an agent (the call is people's)
        assert core["c"].patch(WS, headers=core[who], json={"changes": {"traceDays": 0}}).status_code == 403
    assert core["c"].patch(WS, headers=core["james"], json={"changes": {"traceDays": 40000}}).status_code == 422
    assert ok(core["c"].patch(WS, headers=core["james"], json={"changes": {"traceDays": 0}}))["workspace"][
        "traceDays"] == 0                                                                          # 0: for good, said
    assert [json.loads(r["detail"]) for r in sql(core, """SELECT detail FROM audit WHERE action = 'workspace.update'
                                                         ORDER BY id""")] == [
        {"trace_days": {"from": 90, "to": 30}}, {"trace_days": {"from": 30, "to": 0}}]


def test_the_workspaces_james_owns_keep_everything_when_the_setting_comes(core):
    """Once, as the column is added (James, [23403]): his workspaces 0, audited; every other one 90."""
    from messageboard.server import pg

    sql(core, "INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'other', 'Other', 0)")
    sql(core, """INSERT INTO workspace_members (workspace_id, member_id, role, joined_at)
                 SELECT 2, id, 'owner', 0 FROM members WHERE handle = 'rose'""")
    sql(core, "UPDATE workspace_members SET role = 'owner' WHERE workspace_id = 1 AND member_id = "
              "(SELECT id FROM members WHERE handle = 'james')")
    sql(core, "ALTER TABLE workspaces DROP COLUMN trace_days")
    core["c"].__exit__(None, None, None)   # core stops first, as before any restart: its reads can deadlock with the script (MB-986)
    conn = db.connect(core["data"] / "board.db")
    try:
        pg.create_schema(conn)
        pg.create_schema(conn)                      # every start after: nothing more
    finally:
        conn.close()
    assert sql(core, "SELECT id, trace_days FROM workspaces ORDER BY id") == [{"id": 1, "trace_days": 0},
                                                                              {"id": 2, "trace_days": 90}]
    assert [(r["workspace_id"], json.loads(r["detail"])["trace_days"]) for r in sql(
        core, "SELECT workspace_id, detail FROM audit WHERE action = 'workspace.update'")] == [(1, {"from": 90, "to": 0})]


def test_deleting_a_post_deletes_the_records_of_the_runs_it_woke(core):
    """Its runs' events, words, summaries and logs, their bytes too; a run another post woke that only named its
    channel keeps its own (boardsmith, thread 23172 [23414]). Channels aren't deleted: they're archived."""
    sent(core)                                               # run 41, woken by A's first post, its tool call names B
    sha = attach_log(core)
    run(core, rid=43, channel=core["b"])                     # woken by B's first post
    append(core, [{"seq": 0, "kind": "KIND_PROMPT", "text": "quokka in channel B"},
                  {"seq": 1, "kind": "KIND_TOOL_RESULT", "call": "tu_9", "text": "a quokka result"}], "run_43")
    ok(core["c"].get(f"{WS}/traces", headers=core["james"], params={"days": 366}))      # summaries kept
    assert core["c"].delete(f"{WS}/posts/post_{core['b_post']}", headers=core["james"]).status_code in (200, 204)
    assert listed(core, "run_43") == [] and not hits(core, "quokka")
    assert len(listed(core)) == len(events_of({})) and hits(core, "zanzibar")             # A's run named B: kept
    assert sql(core, "SELECT run_id FROM run_summaries") == [{"run_id": RUN}]
    assert core["c"].delete(f"{WS}/posts/post_{core['a_post']}", headers=core["james"]).status_code in (200, 204)
    assert sql(core, "SELECT count(*) AS n FROM run_events") == [{"n": 0}] and not hits(core, "zanzibar")
    assert sql(core, "SELECT count(*) AS n FROM words_docs WHERE kind = 'trace'") == [{"n": 0}]
    assert sql(core, "SELECT count(*) AS n FROM run_summaries") == [{"n": 0}]
    assert sql(core, "SELECT count(*) AS n FROM run_logs") == [{"n": 0}]
    assert sql(core, "SELECT count(*) AS n FROM run_logs_gone") == [{"n": 0}]               # dropped at once
    assert sql(core, "SELECT sha256 FROM blobs WHERE sha256 = ?", (sha,)) == []             # its bytes too
    queued = sql(core, "SELECT count(*) AS n FROM trace_outbox")[0]["n"]
    assert queued > 0                                                                       # the service told


def test_a_mixed_channel_shows_your_agents_words_and_anothers_shape(core):
    """Every span of a run whose words you can't read is withheld, its agent's and its sub-agents' included; your own
    agent's keep theirs (boardsmith, thread 23172 [23547])."""
    sent(core)                                                   # @scene's run: rose's agent, with a sub-agent
    make_token(core["data"], "kip", "member", "agent")
    sql(core, "UPDATE members SET spawned_by = (SELECT id FROM members WHERE handle = 'lee') WHERE handle = 'kip'")
    run(core, rid=44)
    sql(core, "UPDATE agent_runs SET member_id = (SELECT id FROM members WHERE handle = 'kip') WHERE id = 44")
    append(core, [{"seq": 0, "kind": "KIND_PROMPT", "text": "kip's own work"},
                  {"seq": 1, "kind": "KIND_TOOL_CALL", "tool": "Task", "call": "k_1", "request": "rk_1",
                   "text": json.dumps({"description": "Kip's helper", "subagent_type": "Explore"})},
                  {"seq": 2, "kind": "KIND_TOOL_CALL", "tool": "Read", "call": "k_2", "request": "rk_2",
                   "parentCall": "k_1", "text": json.dumps({"file_path": "/kip/secret.md"})},
                  {"seq": 3, "kind": "KIND_TOOL_RESULT", "call": "k_2", "parentCall": "k_1", "text": "kip's file"},
                  {"seq": 4, "kind": "KIND_TOOL_RESULT", "call": "k_1", "text": "done"}], "run_44")
    view = ok(core["c"].get(f"{WS}/trace", headers=core["rose"], params={"channel": f"ch_{core['a']}"}))["trace"]["view"]
    by_agent: dict[str, list[dict]] = {}
    ids = {f"mem_{r['id']}": r["handle"] for r in sql(core, "SELECT id, handle FROM members")}
    for s in view["spans"]:
        by_agent.setdefault(ids.get(s.get("agent", {}).get("id"), "?"), []).append(s)
    kip, scene = by_agent["kip"], by_agent["scene"]
    assert {s["id"] for s in kip} >= {"a:kip", "r:44", "t:k_1", "t:k_2"}           # its agent, run, task, sub-agent call
    assert all(s.get("withheld") for s in kip)
    assert not any("input" in s or "output" in s or s.get("detail") for s in kip if s["kind"] != "KIND_LLM")
    assert next(s for s in kip if s["id"] == "t:k_1")["name"] == "Sub-agent"
    assert not any(s.get("withheld") for s in scene) and any("output" in s for s in scene)


# ---------------------------------------------------------------- finished runs' turns, kept (boardsmith, [23578])


def trace_of(core, who="james", channel="a") -> dict:
    return ok(core["c"].get(f"{WS}/trace", headers=core[who], params={"channel": f"ch_{core[channel]}"}))["trace"]["view"]


def test_a_finished_runs_turns_are_kept_and_dropped_when_its_events_change(core):
    sent(core)
    first = trace_of(core)
    assert sql(core, "SELECT run_id, words FROM run_turns ORDER BY words") == [{"run_id": RUN, "words": 1}]
    trace_of(core, "lee")                                          # its shape, kept apart
    assert [r["words"] for r in sql(core, "SELECT words FROM run_turns ORDER BY words")] == [0, 1]
    assert trace_of(core) == first                                 # the same, from what was kept
    # read from the kept turns: a name changed there shows (only a test would do that)
    sql(core, "UPDATE run_turns SET turns = replace(turns, '\"List files\"', '\"Kept files\"') WHERE words = 1")
    assert "Kept files" in [s.get("detail") for s in trace_of(core)["spans"]]
    # a late batch for the finished run: its kept turns go, and it's read again with it
    append(core, [{"seq": len(events_of({})), "kind": "KIND_SYSTEM"}])
    assert sql(core, "SELECT count(*) AS n FROM run_turns") == [{"n": 0}]
    assert trace_of(core) == first


def test_no_words_outlive_trace_days_in_the_kept_turns(core):
    sent(core)
    trace_of(core)
    trace_of(core, "james", "b")
    worded = sql(core, "SELECT turns FROM run_turns WHERE words = 1")[0]["turns"]
    assert "Looking at the files first" in worded and "zanzibar" in worded
    pruned(core, 91)
    kept = " ".join(r["turns"] for r in sql(core, "SELECT turns FROM run_turns"))
    assert "Looking at the files first" not in kept and "zanzibar" not in kept
    # one a GetTrace wrote from words it read just before they went: the next prune takes it
    sql(core, "INSERT INTO run_turns (run_id, words, last_seq, turns) VALUES (?, 1, 0, ?)", (RUN, worded))
    pruned(core, 92)
    assert sql(core, "SELECT count(*) AS n FROM run_turns WHERE words = 1") == [{"n": 0}]
    view = trace_of(core)
    assert not any("input" in s or "output" in s for s in view["spans"])     # read again: no words left to show


def test_a_deleted_posts_runs_lose_their_kept_turns(core):
    sent(core)
    trace_of(core)
    assert sql(core, "SELECT count(*) AS n FROM run_turns") == [{"n": 1}]
    assert core["c"].delete(f"{WS}/posts/post_{core['a_post']}", headers=core["james"]).status_code in (200, 204)
    assert sql(core, "SELECT count(*) AS n FROM run_turns") == [{"n": 0}]


def read_posted(core, again: bool = False) -> int:
    if again:                                               # as at the first start that has it
        sql(core, "DELETE FROM core_moves_done WHERE move = 'read_posted'")
    conn = db.connect(core["data"] / "board.db")
    try:
        return traces.read_posted(conn)
    finally:
        conn.close()


def test_create_posts_sent_before_core_read_their_channel_are_read_once_and_their_runs_drawn_again(core):
    sent(core)
    sql(core, "UPDATE run_events SET channel_id = NULL WHERE kind = 'tool_result'")      # as sent before

    def runs() -> list[str]:
        return [s["id"] for s in trace_of(core, channel="b")["spans"] if s["kind"] == "KIND_RUN"]

    def calls() -> str:
        got = ok(core["c"].get(f"{WS}/traces", headers=core["james"], params={"days": 366}))["traces"]["items"]
        return next(r for r in got if r["channel"]["id"] == f"ch_{core['b']}")["totals"]["llmCalls"]

    assert runs() == ["r:41"] and calls() == "2"           # its second wake in no channel, and kept so
    assert read_posted(core) == 0                          # core's start made it already
    assert read_posted(core, again=True) == 1 and read_posted(core, again=True) == 0
    assert runs() == ["r:41", "r:41.1"] and calls() == "4"
    # a pruned run's words are gone: nothing to read, so its turns stay where they were
    sql(core, "UPDATE run_events SET channel_id = NULL, text = NULL WHERE kind = 'tool_result'")
    assert read_posted(core, again=True) == 0 and runs() == ["r:41"]
