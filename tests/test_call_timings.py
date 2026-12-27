"""scripts/call_timings.py: a call's `timing` lines as a row a turn, its stages adding up to the total."""

import importlib.util
import json
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "call_timings", Path(__file__).resolve().parents[1] / "scripts/call_timings.py")
ct = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ct)


def turn(name, start, step=100, end=2000, **extra):
    marks = {m: start + i * step for i, m in enumerate(ct.MARKS)} | {"turn_end": start + end} | extra
    return ["timing " + json.dumps({"call": "call_9", "turn": name, "mark": m, "at": at,
                                    **({} if m in ct.MARKS[:4] else {"agent": "maple"})})
            for m, at in marks.items()]


def test_stages_add_up_to_the_total_and_old_lines_are_skipped():
    old = 'timing {"call": "call_8", "agent": "maple", "mark": "said", "stt_ms": 50, "since_end_ms": 660}'
    call, rows = ct.turns([old, "models ready in 6 s", *turn("james-t1", 1000)])
    assert call == "call_9" and [t["note"] for t in rows] == [""]
    assert sum(rows[0]["ms"].values()) == rows[0]["total"] == 900
    assert ct.medians(rows)[0][-1] == ("total", 900, 900)


def test_a_turn_said_during_another_or_met_by_a_set_line_stays_out_of_the_medians():
    lines = turn("james-t1", 1000) + turn("james-t2", 2000) + turn("james-t3", 9000, filler=9450)
    lines += turn("james-t4", 20000)[:4]
    rows = ct.turns(lines)[1]
    assert [t["note"] for t in rows] == ["", "overlap", "set line", "no words"]
    assert ct.medians(rows)[1] == 1


def test_a_new_seat_counting_from_one_again_is_a_row_of_its_own():
    rows = ct.turns(turn("james-t1", 1000) + turn("james-t1", 9000))[1]
    assert [t["total"] for t in rows] == [900, 900]


def test_one_answer_to_two_turns_leaves_later_answers_with_their_own_turn():
    def answer(named, start):                   # as the engine names it: the oldest turn it counts unanswered
        return [l for l in turn(named, start) if json.loads(l[7:])["mark"] in (*ct.MARKS[5:], "turn_end")]
    def said(name, start):
        return turn(name, start)[:5]
    lines = said("james-t1", 1000) + said("james-t2", 1050) + answer("james-t1", 1050)
    for n in range(3, 6):
        lines += said(f"james-t{n}", n * 10000) + answer(f"james-t{n - 1}", n * 10000)
    rows = ct.turns(lines)[1]
    assert [t["note"] for t in rows] == ["overlap", "overlap", "", "", ""]
    assert [t["total"] for t in rows] == [None, 900, 900, 900, 900]


def test_a_greeting_never_answers_a_turn_left_unanswered():
    greeting = [l for l in turn("greeting", 5000) if json.loads(l[7:])["mark"] in (*ct.MARKS[5:], "turn_end")]
    rows = ct.turns(turn("james-t1", 1000)[:5] + greeting)[1]
    assert [(t["turn"], t["note"], t["total"]) for t in rows] == [
        ("james-t1", "no sound", None), ("greeting", "no words", None)]
