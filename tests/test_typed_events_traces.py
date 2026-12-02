"""Event.run_events (MB-669; shipwright, thread 23172 [23270]): a run's node sent more of its events, and they go only
to the app streams whose traces_held names the run or its channel, never to a long poll. Each text is cut to 2 KB, and
withheld from those who don't read the run's words."""

import pytest

from tests.test_terminals import event, next_of, stream
from tests.test_traces import RUN, WS, append, core, ok, run  # noqa: F401  (core: a fixture)
from tests.test_video_panes import APP

pytestmark = pytest.mark.both_cores     # the Rust core answers some of these calls (tests/both_cores.py)


def held(ws, runs=(), channels=()) -> None:
    """traces_held, then a call's reply: core reads an app's frames in order, so the next events follow it."""
    ws.send_json({"t": "traces_held", "runs": list(runs), "channels": list(channels)})
    ws.send_json({"t": "call", "id": 1, "method": "GET", "path": "/v1/me", "query": {}, "headers": {}, "body": None})
    next_of(ws, "reply")


def words(core, text="Reading the setup page."):
    return [{"seq": 0, "kind": "KIND_PROMPT", "text": "[1] mention from @james: set it up"},
            {"seq": 1, "kind": "KIND_TOOL_RESULT", "call": "tu_1", "text": "z" * 3000},
            {"seq": 2, "kind": "KIND_TEXT", "text": text, "model": "claude-opus-5-5"}]


def test_a_stream_holding_the_trace_gets_its_run_events(core):
    rid = run(core, status="running")
    with stream(core["c"], core["james"], APP) as ws:
        held(ws, channels=[f"ch_{core['a']}"])
        append(core, words(core))
        got = event(ws, "run.events")["event"]["runEvents"]
    assert got["run"]["id"] == rid
    assert [e.get("seq", "0") for e in got["events"]] == ["0", "1", "2"]
    long = got["events"][1]
    assert long["cut"] is True and len(long["text"].encode()) == 2048           # 2 KB live; ListRunEvents has 16
    assert got["events"][2]["text"] == "Reading the setup page." and got["events"][2]["kind"] == "KIND_TEXT"


def test_its_words_are_withheld_from_who_doesnt_read_them(core):
    rid = run(core, status="running")
    with stream(core["c"], core["lee"], APP) as ws:
        held(ws, runs=[rid])
        append(core, words(core))
        got = event(ws, "run.events")["event"]["runEvents"]["events"]
    assert all(e["withheld"] and "text" not in e for e in got) and got[2]["model"] == "claude-opus-5-5"


def test_no_other_stream_and_no_long_poll_gets_them(core):
    run(core, status="running")
    start = ok(core["c"].get(f"{WS}/events", headers=core["james"]))["next"]["id"]
    with stream(core["c"], core["james"], APP) as ws:
        held(ws, channels=[f"ch_{core['b']}"])                     # another channel's trace
        append(core, words(core))
        ok(core["c"].post(f"{WS}/posts", headers=core["james"], json={
            "channel": {"id": f"ch_{core['a']}"}, "blocks": [{"text": {"markdown": "after the run's events"}}]}), 201)
        seen = []
        while (m := next_of(ws, "event"))["type"] != "post.created":
            seen.append(m["type"])
        assert "run.events" not in seen
    polled = ok(core["c"].get(f"{WS}/events", headers=core["james"], params={"after": start}))
    assert [e for e in polled.get("events", []) if "runEvents" in e] == []
