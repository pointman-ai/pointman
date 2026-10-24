"""Today's blocks as blocks.proto's families and back (typed/blocks.py; TYPES-5, shipwright 5918 [19780]): each kind
lands in its family and comes back the same, and one a family can't hold all of stays whole as Custom."""

import pytest
from google.protobuf import json_format

from messageboard.server import charts
from messageboard.typed.blocks import block_dict, block_pb, canonical, chart_pb, chart_spec, handles, same
from pointman.v1 import blocks_pb2, ids_pb2

WHO = {"cairn": ids_pb2.MemberId(value="mem_7"), "james": ids_pb2.MemberId(value="mem_2")}
HANDLES = {v.value: k for k, v in WHO.items()}
SPEC = {"type": "bar", "title": "Tokens by day", "data": {"columns": ["day", "tokens"],
                                                          "rows": [["2026-10-22", 1200], ["2026-10-23", 3400.5]]},
        "encoding": {"x": {"field": "day", "type": "temporal", "time_unit": "day"},
                     "y": {"field": "tokens", "type": "quantitative", "label": "Tokens",
                           "format": {"notation": "compact", "maximum_fraction_digits": 1}}},
        "tooltip": {"fields": [{"field": "tokens", "label": "Tokens"}]}, "palette": "sequential",
        "options": {"legend": False, "sorted_by": "tokens", "sort_direction": "desc"}, "focus": "2026-10-23",
        "valence": {"2026-10-23": "negative"}, "annotations": [{"label": "budget", "y": 3000, "valence": "negative"}]}

# one of each kind, as /v1 serves it, and the family it lands in
KINDS = [
    ({"type": "stack", "id": "s", "axis": "h", "gap": 8, "children": [
        {"type": "stat", "id": "t", "label": "Tests", "value": "1584/0", "tone": "good"},
        {"type": "stat", "id": "u", "label": "Calls", "value": 56, "delta": "+9"}]}, "layout"),
    ({"type": "tabs", "id": "tb", "selected": "b", "tabs": [
        {"id": "a", "title": "One", "children": [{"type": "text", "id": "x", "markdown": "first"}]},
        {"id": "b", "title": "Two", "children": []}]}, "layout"),
    ({"type": "text", "id": "w", "markdown": "Release 50 is **live**."}, "text"),
    ({"type": "heading", "id": "h", "text": "Release 18", "level": 2, "subtitle": "23 Oct"}, "text"),
    ({"type": "stat", "id": "st", "label": "Open", "value": 12.5}, "chart"),
    ({"type": "meter", "id": "m", "label": "5 hours", "value": 3.2, "max": 5, "note": "resets 14:00", "tone": "warn"},
     "chart"),
    ({"type": "ring", "id": "r", "value": 2, "of": 3, "fill": 0.5, "title": "Needs you", "detail": "2 waiting",
      "tone": "bad", "link": "messageboard://needs-you"}, "chart"),
    ({"type": "ring", "id": "r2", "value": 4, "of": 8, "fill": 0.5, "title": "Nodes"}, "chart"),
    ({"type": "table", "id": "tab", "columns": ["Check", "Result"],
      "rows": [{"id": "r1", "cells": ["iOS", "pass"]}, {"id": "r2", "cells": ["Mac", None]}]}, "chart"),
    ({"type": "chart", "id": "c", "spec": SPEC}, "chart"),
    ({"type": "list", "id": "l", "style": "cards", "limit": 3, "tap": True, "items": [
        {"id": "i1", "title": "MB-12", "subtitle": "Voice picker", "badge": "In review", "tone": "info",
         "link": "pointman://item/MB-12", "avatar": "cairn", "at": "2026-10-23T05:02:00Z", "context": "#board-eng",
         "note": "two options", "swipe": [{"id": "done", "title": "Done", "tone": "good"}]},
        {"id": "i2", "title": "plain"}]}, "list"),
    ({"type": "timeline", "id": "tl", "events": [
        {"id": "e1", "at": "2026-10-23T05:02:00.250Z", "who": "james", "kind": "review", "markdown": "Looks good"},
        {"id": "e2", "kind": "ci"}]}, "list"),
    ({"type": "checklist", "id": "todos", "add": {"placeholder": "Add a todo"}, "reorder": True,
      "items": [{"id": "a", "text": "Ship", "done": True, "link": "https://x.test"}, {"id": "b", "text": "Rest"}]},
     "input"),
    ({"type": "checklist", "id": "todos2", "add": {}, "items": []}, "input"),
    ({"type": "actions", "id": "act", "buttons": [{"id": "go", "title": "Go", "tone": "good", "confirm": "Sure?"},
                                                   {"id": "no", "title": "No"}]}, "input"),
    ({"type": "form", "id": "f", "submit": "Save", "fields": [
        {"id": "k", "kind": "secret-ref", "label": "Key"}, {"id": "n", "kind": "select", "label": "Team",
                                                             "value": "ALA", "choices": ["ALA", "MB"]}]}, "input"),
    ({"type": "credential", "id": "cr", "form": "claude", "title": "Sign in", "label": "Work"}, "input"),
    ({"type": "code", "id": "co", "text": "print(1)", "language": "python", "path": "a.py", "lines": [3, 4],
      "start": 2}, "code"),
    ({"type": "code", "id": "co1", "text": "x", "lines": [5]}, "code"),
    ({"type": "diff", "id": "d", "files": [{"path": "a.py", "previous_path": "b.py", "status": "renamed",
                                            "additions": 3, "deletions": 1, "patch": "@@ -1 +1 @@"}]}, "code"),
    # a new file's diff: 0 deletions is a count, not left out (typesmovein, 5918 [20069])
    ({"type": "diff", "id": "d0", "files": [{"path": "new.py", "status": "added", "additions": 12, "deletions": 0,
                                             "patch": "@@ -0,0 +1 @@"}]}, "code"),
    ({"type": "image", "id": "img", "file": "asset_42", "alt": "the loft", "width": 320, "height": 180}, "files"),
    ({"type": "empty", "id": "e", "title": "Nothing yet", "note": "come back later"}, "empty"),
    # panes.md's, typed in their own views (TYPES-9)
    ({"type": "waterfall", "id": "wf", "title": "Security check, 22 Oct", "state": "live",
      "started": "2026-10-22T02:18:00Z", "compact": True, "thread": 17979, "machine": "mac-m4",
      "totals": {"ms": 4512000, "cost_usd": 69.41, "tokens": 2460000, "tokens_cached": 216000000, "llm_calls": 514,
                 "tool_calls": 590, "errors": 15},
      "spans": [{"id": "a:pm-cli", "parent": None, "kind": "agent", "name": "@pm-cli", "agent": "pm-cli",
                 "model": "claude-opus-5-5", "start_ms": 108724, "end_ms": None, "cost_usd": 7.11, "state": "running"},
                {"id": "l:1", "parent": "a:pm-cli", "kind": "llm", "name": "Model call", "detail": "Bash, Read",
                 "agent": "pm-cli", "start_ms": 109566, "end_ms": 114908, "cost_usd": None, "tokens_in": 1407,
                 "tokens_out": 7, "tokens_cached": 649347, "state": "ok", "input": "ls", "output": "a.py"}]}, "view"),
    ({"type": "review", "id": "rv", "review": "rev_1", "files": [], "threads": []}, "view"),
    ({"type": "traces", "id": "tr", "days": 7, "more": True, "loading": False, "items": [
        {"id": "17979", "thread": 17979, "title": "agent-visualizers", "state": "live",
         "start": "2026-10-23T01:12:00Z", "end": None, "agents": ["loupe", "patchbay"], "machines": ["mac-m4"],
         "totals": {"ms": 79295386, "cost_usd": 160.09, "tokens": 5270532, "tokens_cached": 560382139,
                    "llm_calls": 1204, "tool_calls": 1238, "errors": 16}}]}, "view"),
]


@pytest.mark.parametrize("d,family", KINDS, ids=[d["id"] for d, _ in KINDS])
def test_each_kind_lands_in_its_family_and_comes_back_the_same(d, family):
    b = block_pb(d, WHO)
    assert b.WhichOneof("family") == family, b
    assert b.name == d["id"]
    back = block_dict(b, HANDLES)
    assert same(back, canonical(d)), (back, d)
    # and through protobuf's standard JSON, as the wire has it
    again = json_format.ParseDict(json_format.MessageToDict(b), blocks_pb2.Block())
    assert again == b


def test_the_shapes_a_family_cant_hold_stay_whole_as_custom():
    for d in ({"type": "image", "id": "i", "file": "https://example.test/a.png"},   # an image by its link
              {"type": "meter", "id": "m", "label": "x", "value": 1},               # a meter with no max
              {"type": "table", "id": "t", "columns": ["a"], "rows": [{"id": "r", "a": 1}]},   # a row by its columns
              {"type": "list", "id": "l", "items": [{"id": "i", "title": "x", "badge": 3}]},  # a number for a badge
              {"type": "list", "id": "l2", "items": [{"id": "i", "title": "x", "avatar": "nobody"}]},  # unknown handle
              {"type": "sparkline", "id": "s", "points": [1, 2, 3]},              # a kind with no family yet
              {"type": "diff", "id": "d", "files": [], "lines": [1, 2]},           # a diff's lines
              {"type": "waterfall", "id": "w", "title": "Run", "state": "live",    # a span with no kind or name
               "spans": [{"id": "s1", "start_ms": 0}]}):
        b = block_pb(d, WHO)
        assert b.WhichOneof("family") == "custom" and b.custom.type == d["type"], d
        assert block_dict(b, HANDLES) == d                                         # whole, exactly
    # inside a stack, only that child is kept whole
    s = block_pb({"type": "stack", "id": "s", "children": [{"type": "sparkline", "id": "x", "points": [1]},
                                                           {"type": "text", "id": "t", "markdown": "hi"}]}, WHO)
    assert [c.WhichOneof("family") for c in s.layout.stack.children] == ["custom", "text"]


def test_a_chart_spec_round_trips_in_its_checked_form():
    checked = charts.validate_spec(SPEC)[0].model_dump(mode="json")
    c = chart_pb(SPEC)
    assert c.type == blocks_pb2.Chart.TYPE_BAR and c.palette == blocks_pb2.Chart.PALETTE_SEQUENTIAL
    assert c.encoding.y.format.notation == blocks_pb2.Chart.NumberFormat.NOTATION_COMPACT
    assert c.encoding.x.time_unit == blocks_pb2.Chart.TIME_UNIT_DAY and c.options.descending
    assert list(c.focus) == ["2026-10-23"] and c.annotations[0].label == "budget"
    assert same(chart_spec(c), checked, None)


def test_the_handles_blocks_name():
    blocks = [d for d, _ in KINDS]
    assert handles(blocks) == {"cairn", "james"}


def test_a_list_without_a_style_and_a_chart_without_a_palette_read_as_the_defaults():
    """What a typed client leaves unset reads as the apps' defaults: a list's rows, and a line (or any chart but a
    stat or table) in the categorical palette (typesmcp, thread 20439 [20687]): neither a bare error nor a refusal."""
    listed = json_format.ParseDict({"list": {"items": [{"id": "a", "title": "PR 42"}]}}, blocks_pb2.Block())
    assert block_dict(listed) == {"type": "list", "items": [{"id": "a", "title": "PR 42"}]}
    line = json_format.ParseDict({"chart": {
        "type": "TYPE_LINE", "title": "Loss", "data": {"columns": ["step", "loss"], "rows": [[0, 2.3], [1, 1.9]]},
        "encoding": {"x": {"field": "step", "type": "FIELD_TYPE_QUANTITATIVE"},
                     "y": {"field": "loss", "type": "FIELD_TYPE_QUANTITATIVE"}}}}, blocks_pb2.Block())
    d = block_dict(line)
    assert d["type"] == "chart" and d["spec"]["palette"] == "categorical" and d["spec"]["type"] == "line"
