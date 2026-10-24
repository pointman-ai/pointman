"""The stream's frames typed (TYPES-6, docs/dev/types.md): stream.proto's Frame for all 17 kinds and their 27 ops,
read from today's frames and written back the same (typed/stream.py). proto/fixtures/stream/ holds one file per kind,
which the node's tests (node/src/frames.rs) read too; and with MB_STREAM_TYPED core makes every frame it sends or
takes through the classes as well, on a live stream."""

import json
import pathlib

import pytest
from google.protobuf import json_format

from messageboard.server import panes, terminals
from messageboard.typed import blocks
from messageboard.typed import stream as T
from pointman.v1 import stream_pb2 as S
from tests.test_server import make_token
from tests.test_stream import APP, HELLO, connect, core, events, replies  # noqa: F401  (core: a fixture)

FIXTURES = pathlib.Path(__file__).parent.parent / "proto" / "fixtures" / "stream"
KINDS = {"hello", "welcome", "call", "reply", "command", "cancel", "update", "error", "config", "themes", "event",
         "gap", "term", "term_ctl", "pane", "pane_ctl", "panes_held"}


def fixtures() -> dict[str, list[dict]]:
    return {p.stem: json.loads(p.read_text())["frames"] for p in sorted(FIXTURES.glob("*.json"))}


CASES = [(kind, c) for kind, cs in fixtures().items() for c in cs]


def ops(message) -> set[str]:
    return {f.name for f in message.DESCRIPTOR.oneofs_by_name["op"].fields}


def test_every_kind_and_op_has_its_fixture():
    got = fixtures()
    assert set(got) == KINDS                                  # the 17 `t`s, one file each
    assert {f.name for f in S.Frame.DESCRIPTOR.oneofs_by_name["kind"].fields} == {
        "node_hello", "app_hello", "node_welcome", "app_welcome", *(KINDS - {"hello", "welcome"})}
    kinds = {next(iter(c["typed"])) for cs in got.values() for c in cs}
    assert kinds == {"nodeHello", "appHello", "nodeWelcome", "appWelcome", "call", "reply", "command", "cancel",
                     "update", "error", "config", "themes", "event", "gap", "term", "termCtl", "pane", "paneCtl",
                     "panesHeld"}
    seen = {kind: {c["today"].get("op") for c in got[kind]} for kind in ("term_ctl", "pane_ctl", "pane")}
    assert seen["term_ctl"] == ops(S.TermCtlFrame) and len(seen["term_ctl"]) == 11
    assert seen["pane_ctl"] == ops(S.PaneCtlFrame) and len(seen["pane_ctl"]) == 11
    assert seen["pane"] == ops(S.PaneFrame) and len(seen["pane"]) == 6      # edit beside patch until the switch


@pytest.mark.parametrize(("kind", "case"), CASES, ids=[f"{k}: {c['name']}" for k, c in CASES])
def test_a_frame_reads_and_writes_back_the_same(kind, case):
    typed = T.loads(json.dumps(case["typed"]))
    assert typed is not None and json_format.MessageToDict(typed) == case["typed"]     # the standard JSON, both ways
    assert T.check(typed) == []
    if kind == "event":
        assert T.frame_pb(case["today"]) is None                   # one way: from its EventOut (event_frame)
        return
    f = T.frame_pb(case["today"])
    assert f == typed                                               # today's frame, read
    if case.get("one_way"):
        return                                                      # a node's before TYPES-9: written back typed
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
    f = T.loads('{"termCtl": {"id": {"value": "term_7"}, "resize": {"cols": 80, "rows": 24, "dpi": 2}, "later": 1}}')
    assert T.frame_dict(f) == {"t": "term_ctl", "id": "term_7", "op": "resize", "cols": 80, "rows": 24}
    op = T.loads('{"termCtl": {"id": {"value": "term_7"}, "tomorrow": {}}}')
    assert op.term_ctl.WhichOneof("op") is None and T.frame_dict(op) is None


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
    assert rules({"t": "term_ctl", "id": "7", "op": "keys", "on": True})[0].startswith("term_ctl.id.value")
    assert rules({"t": "reply", "id": 1, "status": 99, "body": None})[0].startswith("reply.status")
    assert rules({"t": "pane", "id": "pane_1", "seq": 1, "op": "patch", "patch": [{"op": "move", "path": "/b/x"}]})
    assert rules({"t": "pane_ctl", "id": "pane_1", "op": "opened", "format": "video", "title": "",
                  "video": {"codec": "mjpeg", "width": 0, "height": 1080, "fps": 30}})


def wire(tmp_path, monkeypatch) -> pathlib.Path:
    path = tmp_path / "typed.jsonl"
    monkeypatch.setenv("MB_STREAM_TYPED", str(path))
    return path


def noted(path: pathlib.Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []


@pytest.fixture
def typed_core(tmp_path, monkeypatch):
    """test_stream's core, with every frame also made through the classes (MB_STREAM_TYPED)."""
    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app

    path = wire(tmp_path, monkeypatch)
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        yield {"c": c, "mac": make_token(tmp_path, "mac", "agent"), "james": make_token(tmp_path, "james", "admin"),
               "scene": make_token(tmp_path, "scene", "member", "agent"), "data": tmp_path, "typed": path}


def test_every_frame_on_a_live_stream_is_made_through_the_classes_too(typed_core):
    k = typed_core
    c, james, scene = k["c"], k["james"], k["scene"]
    hello = {**HELLO, "extensions": [{"id": "resolve", "version": "1.0.0", "state": "running"}],
             "clients": [{"id": "codex", "version": "0.154.0", "how": "pointman"}]}
    with connect(c, k["mac"], hello) as (ws, welcome):
        assert welcome["t"] == "welcome" and welcome["term_resume"] == terminals.RESUME_SECONDS
        ws.send_json({"t": "call", "id": 1, "method": "GET", "path": "/api/nodes", "query": {}, "headers": {},
                      "body": None})
        assert replies(ws, 1)[1]["status"] == 200
        rid = c.post("/api/requests", headers=james, json={"kind": "node_ping", "params": {"delay_ms": 1}}).json()["id"]
        cmd = ws.receive_json()
        assert cmd["t"] == "command" and cmd["id"] == rid and isinstance(cmd["created_at"], float)
        ws.send_json({"t": "update", "kinds": ["node_ping", "rescan"], "extensions": [], "clients": []})
        assert c.patch(f"/api/requests/{rid}", headers=james, json={"status": "cancelled"}).status_code == 200
        assert ws.receive_json() == {"t": "cancel", "id": rid}
        ws.send_text('{"t": "update", "kinds": [], "n": 1e400}')        # out of bounds: an error frame says so
        assert ws.receive_json()["t"] == "error"
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    with connect(c, james, APP) as (ws, welcome):
        assert welcome["app"] == "iPhone"
        c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Loft", "text": "Too blue?"},
               headers=scene)
        assert events(ws, 1)[0]["type"] == "thread.created"
        ws.send_json({"t": "call", "id": 2, "method": "GET", "path": "/v1/me"})
        assert replies(ws, 1)[2]["body"]["handle"] == "james"
        ws.send_json({"t": "panes_held", "ids": []})
    lines = noted(k["typed"])
    sent = {(n["t"], n["op"]) for n in lines if n["way"] == "sent"}
    assert {("welcome", None), ("reply", None), ("command", None), ("cancel", None), ("error", None),
            ("event", "thread.created")} <= sent
    taken = {n["t"] for n in lines if n["way"] == "taken"}
    assert {"hello", "call", "update", "panes_held"} <= taken
    # what core sends comes back exactly; what it takes, as core reads it (an app's call leaves out query and headers)
    bad = [n for n in lines if not n["exact" if n["way"] == "sent" else "alike"] or n["rules"] or n.get("error")]
    assert bad == [], json.dumps(bad)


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


def test_blocks_in_a_panes_set_come_back_as_the_apps_read_them():
    d = {"t": "pane", "id": "pane_1", "seq": 1, "op": "set", "blocks": [
        {"type": "stat", "id": "s", "label": "Tests", "value": "1584/0", "tone": "good"},
        {"type": "stack", "id": "row", "axis": "h", "children": [{"type": "text", "id": "t", "markdown": "hi"}]},
        {"type": "someday", "id": "x", "wide": 2}]}                 # a kind with no family: kept whole (Custom)
    f = T.frame_pb(d)
    assert [b.WhichOneof("family") for b in f.pane.set.blocks] == ["chart", "layout", "custom"]
    assert blocks.same([blocks.block_dict(b) for b in f.pane.set.blocks], d["blocks"])
    assert T.frame_dict(f)["blocks"][1] == {"name": "row", "layout": {"stack": {"children": [
        {"name": "t", "text": {"markdown": "hi"}}], "horizontal": True}}}     # written back as the node sends them now
