"""The stream's frames (TYPES-6; the wire from TYPES-12, docs/dev/types.md): stream.proto's Frame for all 21 kinds
and their ops, on the wire in the standard JSON, and inside core as the dicts its relays check (typed/stream.py).
proto/fixtures/stream/ holds one file per kind, both forms, which the node's tests (node/src/frames.rs) read too.
test_stream.py holds the live wire to it."""

import json
import pathlib

import pytest
from google.protobuf import json_format

from messageboard.server import panes, terminals
from messageboard.typed import stream as T
from pointman.v1 import stream_pb2 as S

FIXTURES = pathlib.Path(__file__).parent.parent / "proto" / "fixtures" / "stream"
KINDS = {"hello", "welcome", "call", "reply", "command", "cancel", "update", "error", "config", "themes", "event",
         "gap", "term", "term_ctl", "pane", "pane_ctl", "panes_held", "call_relay", "traces_held", "vault",
         "notes", "syncs", "job_ended", "draft", "drafts_held"}


def fixtures() -> dict[str, list[dict]]:
    return {p.stem: json.loads(p.read_text())["frames"] for p in sorted(FIXTURES.glob("*.json"))}


CASES = [(kind, c) for kind, cs in fixtures().items() for c in cs]


def ops(message) -> set[str]:
    return {f.name for f in message.DESCRIPTOR.oneofs_by_name["op"].fields}


def test_every_kind_and_op_has_its_fixture():
    got = fixtures()
    assert set(got) == KINDS                                  # the 25 `t`s, one file each
    assert {f.name for f in S.Frame.DESCRIPTOR.oneofs_by_name["kind"].fields} == {
        "node_hello", "app_hello", "node_welcome", "app_welcome", *(KINDS - {"hello", "welcome"})}
    kinds = {next(iter(c["typed"])) for cs in got.values() for c in cs}
    assert kinds == {"nodeHello", "appHello", "nodeWelcome", "appWelcome", "call", "reply", "command", "cancel",
                     "update", "error", "config", "themes", "event", "gap", "term", "termCtl", "pane", "paneCtl",
                     "panesHeld", "callRelay", "tracesHeld", "vault", "notes", "syncs",
                     "jobEnded", "draft", "draftsHeld"}
    seen = {kind: {c["today"].get("op") for c in got[kind]} for kind in ("term_ctl", "pane_ctl", "pane")}
    assert seen["term_ctl"] == ops(S.TermCtlFrame) and len(seen["term_ctl"]) == 11
    assert seen["pane_ctl"] == ops(S.PaneCtlFrame) and len(seen["pane_ctl"]) == 11
    assert seen["pane"] == ops(S.PaneFrame) and len(seen["pane"]) == 6      # set, edit, input, refused, file, message


@pytest.mark.parametrize(("kind", "case"), CASES, ids=[f"{k}: {c['name']}" for k, c in CASES])
def test_a_frame_reads_and_writes_back_the_same(kind, case):
    typed = T.loads(json.dumps(case["typed"]))
    assert typed is not None and json_format.MessageToDict(typed) == case["typed"]     # the standard JSON, both ways
    assert T.check(typed) == []
    if kind == "event":
        assert T.frame_pb(case["today"]) is None                   # one way: from its EventOut (event_frame)
        return
    f = T.frame_pb(case["today"])
    assert f == typed                                               # the relays' dict, made into the Frame
    assert json.dumps(T.frame_dict(f), sort_keys=True) == json.dumps(case["today"], sort_keys=True)  # exactly: 2 as 2


@pytest.mark.parametrize(("kind", "case"), [(k, c) for k, c in CASES if k in ("term", "term_ctl", "pane", "pane_ctl")],
                         ids=[f"{k}: {c['name']}" for k, c in CASES if k in ("term", "term_ctl", "pane", "pane_ctl")])
def test_core_passes_each_terminal_and_pane_fixture_on_unchanged(kind, case):
    """What core's own checkers let through (terminals.frame, panes.frame) is the fixture, from its side."""
    today, side = case["today"], case["from"]
    if side == "core" or today.get("op") == "resume":
        return                                                      # core's own, or a claim it reads itself
    if kind.startswith("term"):
        got = terminals.frame(today, terminals.APP_OPS if side == "app" else terminals.NODE_OPS)
    else:
        got = panes.frame(today, side)
    assert got is not None and got[1] == today


def test_a_kind_an_op_or_a_field_it_doesnt_know_is_skipped():
    assert T.frame_pb({"t": "tomorrow", "id": 1}) is None
    assert T.frame_pb({"t": "term_ctl", "id": "term_7", "op": "tomorrow"}) is None
    assert T.frame_pb({"t": "pane", "id": "pane_1", "seq": 1, "op": "tomorrow"}) is None
    assert T.frame_pb({"t": "term", "id": "term_7", "seq": "1", "data": ""}) is None     # not one: a field's type
    later = T.loads('{"tomorrow": {"x": 1}}')
    assert later is not None and later.WhichOneof("kind") is None and T.frame_dict(later) is None
    f = T.loads('{"termCtl": {"terminal": {"id": "term_7"}, "resize": {"cols": 80, "rows": 24, "dpi": 2}, "later": 1}}')
    assert T.frame_dict(f) == {"t": "term_ctl", "id": "term_7", "op": "resize", "cols": 80, "rows": 24}
    op = T.loads('{"termCtl": {"terminal": {"id": "term_7"}, "tomorrow": {}}}')
    assert op.term_ctl.WhichOneof("op") is None and T.frame_dict(op) is None
    # an enum's value of a later build's reads as unset: today's form says none, and the relay's rules drop it
    later = T.loads('{"paneCtl": {"pane": {"id": "pane_1"}, "opened": {"format": "PANE_FORMAT_TOMORROW"}}}')
    assert T.frame_dict(later)["format"] is None
    driver = T.loads('{"termCtl": {"terminal": {"id": "term_7"}, "driver": {"agent": {"name": "scene"}}}}')
    assert T.frame_dict(driver)["mode"] is None
    # both in one frame from a later node (types.md's rule 4): just those are dropped, the rest kept
    later = T.loads('{"paneCtl": {"pane": {"id": "pane_1"}, "opened": {"format": "PANE_FORMAT_TOMORROW", '
                    '"title": "Logs", "path": "/x", "glow": 2}, "later": 1}}')
    assert T.frame_dict(later) == {"t": "pane_ctl", "id": "pane_1", "op": "opened", "format": None, "path": "/x",
                                   "title": "Logs"}
    driver = T.loads('{"termCtl": {"terminal": {"id": "term_7"}, "driver": {"mode": "DRIVER_MODE_FLY", '
                     '"agent": {"name": "scene"}, "glow": 1}}}')
    assert (T.frame_dict(driver)["mode"], T.frame_dict(driver)["handle"]) == (None, "scene")


def test_every_kind_and_op_with_nothing_set_reads_without_raising():
    """frame_dict runs in the stream's receive loop: one that raised there (a driver with no mode, KeyError) dropped
    the node's whole stream. Each kind and op, with nothing else set, is today's frame or None."""
    for kind in S.Frame.DESCRIPTOR.oneofs_by_name["kind"].fields:
        ops = [o for oneof in kind.message_type.oneofs if not oneof.name.startswith("_") for o in oneof.fields]
        for op in ops or [None]:
            f = S.Frame()
            m = getattr(f, kind.name)
            m.SetInParent()
            if op is not None and op.message_type is not None:
                getattr(m, op.name).SetInParent()
            elif op is not None:
                setattr(m, op.name, op.default_value)
            out = T.frame_dict(f)
            assert out is None or isinstance(out, dict), (kind.name, op and op.name)


def test_a_string_where_a_message_goes_or_a_bool_for_a_float_is_no_frame():
    """protobuf's parser, skipping unknown fields, reads "opus" for a message as one with nothing set, and true for a
    float as 1: loads refuses both, as the standard JSON has neither."""
    assert T.loads('{"paneCtl": {"pane": {"id": "pane_1"}, "opened": {"format": "PANE_FORMAT_CALL", "call": "opus"}}}') \
        is None
    assert T.loads('{"pane": {"pane": {"id": "pane_1"}, "seq": "1", "edit": {"edits": ["not one"]}}}') is None
    assert T.loads('{"pane": {"pane": {"id": "pane_1"}, "seq": "1", "set": {"blocks": [{"name": "s", "files": '
                   '{"files": [{"file": {"id": "file_5"}, "width": true}]}}]}}}') is None
    assert T.loads('{"pane": {"pane": {"id": "pane_1"}, "seq": "1", "set": {"blocks": [{"name": "s", "files": '
                   '{"files": [{"file": {"id": "file_5"}, "width": 640}]}}]}}}') is not None
    assert T.loads('{"term": {"terminal": {"id": "term_7"}, "seq": "1", "data": "aGk="}}') is not None
    assert T.loads('["not", "a", "frame"]') is None and T.loads("not JSON") is None


def test_the_rules_refuse_what_core_or_the_node_refuses():
    def rules(d):
        return T.check(T.frame_pb(d))

    # the node's size, in core's checker too now (types-inventory.md's drift: core took 10,000)
    big = {"t": "term_ctl", "id": "term_7", "op": "resize", "cols": 1001, "rows": 30}
    assert rules(big)[0].startswith("term_ctl.resize.cols")
    assert terminals.frame(big, terminals.APP_OPS) is None
    assert terminals.frame({**big, "cols": 1000, "rows": 500}, terminals.APP_OPS) is not None
    assert rules({**big, "cols": 80, "rows": 501})[0].startswith("term_ctl.resize.rows")
    assert rules({"t": "term_ctl", "id": "term_7", "op": "resumed", "epoch": 0})[0].startswith("term_ctl.resumed.epoch")
    assert rules({"t": "term_ctl", "id": "term_7", "op": "direct"}) == ["term_ctl.direct: on, direct or both"]
    assert rules({"t": "term_ctl", "id": "term_7", "op": "opened", "cols": 80, "rows": 24,
                  "direct": {"port": 70000, "addrs": []}})[0].startswith("term_ctl.opened.direct.port")
    assert rules({"t": "term_ctl", "id": "7", "op": "keys", "on": True})[0].startswith("term_ctl.terminal.id")
    assert rules({"t": "reply", "id": 1, "status": 99, "body": None})[0].startswith("reply.status")
    assert T.frame_pb({"t": "pane", "id": "pane_1", "seq": 1, "op": "patch", "patch": []}) is None   # gone at the switch
    assert rules({"t": "pane_ctl", "id": "pane_1", "op": "opened", "format": "video", "title": "",
                  "video": {"codec": "mjpeg", "width": 0, "height": 1080, "fps": 30}})


def test_a_terminal_opens_at_most_as_big_as_its_node_takes():
    """types-inventory.md's drift: core opened a terminal of up to 1,000 rows, which its node refused past 500
    (terminals.rs). /v1 and CreateTerminal both stop at 500 rows now, as a resize does."""
    from messageboard.server.v1.models import NewTerminal
    from pointman.v1 import terminals_service_pb2

    base = {"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": "k"}
    assert NewTerminal(**{**base, "cols": 1000, "rows": 500}).rows == 500
    for over in ({"rows": 501}, {"cols": 1001}):
        with pytest.raises(ValueError):
            NewTerminal(**{**base, **over})
    req = terminals_service_pb2.CreateTerminalRequest(cols=80, rows=501)
    assert any(v.startswith("rows:") for v in T.check(req))       # any message, not only a Frame


def test_a_resize_past_the_nodes_size_stops_at_core():
    """types-inventory.md's drift: core passed on 1–10,000 columns and rows; the node took 1,000 and 500, and
    dropped the rest (terminals.rs). Both sides, and the .proto, hold 1,000 by 500 now."""
    for cols, rows, ok in ((1000, 500, True), (1001, 24, False), (80, 501, False), (10_000, 10_000, False)):
        d = {"t": "term_ctl", "id": "term_7", "op": "resize", "cols": cols, "rows": rows}
        assert (terminals.frame(d, terminals.APP_OPS) is not None) is ok
        assert (T.check(T.frame_pb(d)) == []) is ok


def test_a_nodes_hello_names_the_calls_it_hosts():
    """A node back on the stream says which calls it still hosts (VOICE-16), each a CallRef by its id, both ways."""
    node = next(c["today"] for c in fixtures()["hello"] if c["name"] == "node")
    f = T.frame_pb({**node, "calls": ["call_2", "call_7"]})
    assert f is not None and [c.id for c in f.node_hello.calls] == ["call_2", "call_7"]
    assert T.check(f) == [] and T.frame_dict(f)["calls"] == ["call_2", "call_7"]
