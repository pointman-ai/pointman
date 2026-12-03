"""Panes' and layouts' calls from panes_service.proto (TYPES-5, docs/dev/types.md): through /next, over today's /v1
routes, a person's alone. A pane's snapshot comes back as blocks.proto's blocks; a layout's windows, tabs and splits
are typed, each pane in it how to open it."""

import time

import pytest

from messageboard.server import db, names
from tests.test_panes import APP, BLOCKS, NODE, PR, core, stream  # noqa: F401  (core: a fixture)
from tests.test_terminals import next_of

NEXT = "/v1/workspaces/ws_1"
BODY = {"extension": {"id": "github"}, "open": "view", "target": PR,
        "context": {"channel": {"id": "ch_4815"}, "item": {"name": "MB-1"}, "agent": {"name": "scene"}}}


def mb(core) -> dict:  # noqa: F811
    """The machine its node runs on (studio), as an answer gives it (the task the context names, MB-1, is the
    fixture's)."""
    return {"id": f"machine_{names.machine_number(db.connect(core['data'] / 'board.db'), 'studio')}", "name": "studio"}


def test_a_pane_opened_shown_and_closed_through_the_typed_routes(core):  # noqa: F811
    c, james = core["c"], core["james"]
    studio = mb(core)
    assert c.post(f"{NEXT}/panes", headers=james, json=BODY).status_code == 409        # no node runs it
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        assert c.post(f"{NEXT}/panes", headers=core["scene"], json=BODY).status_code == 403   # a person's
        r = c.post(f"{NEXT}/panes", headers=james, json=BODY)
        assert r.status_code == 201, r.text
        pane = r.json()["pane"]
        pid = pane["id"]
        assert pid.startswith("pane_") and pane["state"] == "STATE_OPENING" and pane["machine"] == studio
        cmd = next_of(node, "command")
        assert cmd["params"]["pane"] == pid and cmd["params"]["target"] == PR
        assert cmd["params"]["context"] == {"channel": "ch_4815", "item": "MB-1", "agent": "scene"}
        node.send_json({"t": "pane_ctl", "id": pid, "op": "opened", "format": "blocks", "title": "PR 42"})
        assert next_of(app, "pane_ctl")["op"] == "opened"
        node.send_json({"t": "pane", "id": pid, "seq": 0, "op": "set", "blocks": BLOCKS})
        assert next_of(app, "pane")["op"] == "set"

        # its first content is saved on a thread of its own (panes._save_soon): the snapshot follows shortly
        deadline = time.monotonic() + 5
        while True:
            got = c.get(f"{NEXT}/panes/{pid}", headers=james)
            assert got.status_code == 200, got.text
            shown = got.json()["pane"]
            if "snapshot" in shown or time.monotonic() > deadline:
                break
            time.sleep(0.05)
        assert shown["state"] == "STATE_OPEN" and shown["format"] == "PANE_FORMAT_BLOCKS" and shown["title"] == "PR 42"
        snap = shown["snapshot"]
        assert snap["format"] == "PANE_FORMAT_BLOCKS" and snap["asOf"].endswith("Z")
        # its blocks as blocks.proto's: a heading is Text, a stat a Chart, a timeline a List
        assert [(b["name"], next(k for k in b if k != "name")) for b in snap["blocks"]] == \
            [("h", "text"), ("state", "chart"), ("talk", "list")]
        assert snap["blocks"][0]["text"] == {"markdown": "PR 42", "heading": {}}
        assert snap["blocks"][1]["chart"]["type"] == "TYPE_STAT" and snap["blocks"][1]["chart"]["title"] == "State"

        listed = c.get(f"{NEXT}/panes", headers=james)
        assert listed.status_code == 200 and [p["id"] for p in listed.json()["panes"]] == [pid], listed.text
        assert c.get(f"{NEXT}/panes", headers=core["scene"]).status_code == 403
        assert c.get(f"{NEXT}/panes/{pid}", headers=core["editor"]).status_code == 404   # another person's: none

        # control: only from an app paired as a device
        assert c.post(f"{NEXT}/panes/{pid}:control", headers=james, json={}).status_code == 403
        assert c.post(f"{NEXT}/panes/{pid}:control", headers=core["scene"], json={}).status_code == 403

        r = c.delete(f"{NEXT}/panes/{pid}", headers=james)
        assert r.status_code == 200 and r.json() == {}, r.text
        assert next_of(node, "pane_ctl")["op"] == "close"
    assert c.get(f"{NEXT}/panes", headers=james).json().get("panes", []) == []


def test_what_a_typed_pane_open_refuses(core):  # noqa: F811
    c, james = core["c"], core["james"]
    mb(core)
    for over, field in (({"extension": {"id": "Not Ok"}}, "extension.id"), ({"open": "Not Ok"}, "open"),
                        ({"openId": "short"}, "open_id"), ({"context": {"line": 0}}, "context.line"),
                        ({"context": {"item": {"name": "a b"}}}, "context.item.name")):
        r = c.post(f"{NEXT}/panes", headers=james, json={**BODY, **over})
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == field, (over, r.text)
    # an extension's pane names which of its panes; only a call's has none (VOICE-16): /v1's own check
    assert c.post(f"{NEXT}/panes", headers=james, json={**BODY, "open": ""}).status_code == 422
    assert c.post(f"{NEXT}/panes", headers=james, json={**BODY, "call": {"id": "call_1"}}).status_code == 422   # both
    r = c.post(f"{NEXT}/panes", headers=james, json={**BODY, "context": {"line": 3}})      # /v1's own check
    assert r.status_code == 400 and "path" in r.text
    assert c.post(f"{NEXT}/panes", headers=james, json={**BODY, "sealedKey": "x"}).status_code == 422   # not a call pane


def windows():
    return [{"tab": 1, "tabs": [
        {"title": "Panes", "root": {"split": {"axis": "AXIS_H", "ratio": 0.6, "children": [
            {"pane": {"kind": "channel", "channel": "ch_4815"}},
            {"split": {"axis": "AXIS_V", "children": [
                {"pane": {"extension": "github", "open": "view", "target": {"item": "MB-339"}}},
                {"pane": {"kind": "terminal", "terminal": {"kind": "session", "handle": "scene"}}}]}}]}}},
        {"root": {"pane": {"kind": "project", "project": "MB"}}}]}]


@pytest.mark.both_cores     # GetPaneLayout: the Rust core answers it too; UpdatePaneLayout is Python's
def test_a_layout_through_the_typed_routes(core):  # noqa: F811
    c, james = core["c"], core["james"]
    first = c.get(f"{NEXT}/layout", headers=james)
    assert first.status_code == 200 and first.json()["layout"] == {}, first.text        # none saved: version 0
    r = c.patch(f"{NEXT}/layout", headers=james, json={"version": 0, "windows": windows()})
    assert r.status_code == 200, r.text
    layout = r.json()["layout"]
    assert layout["version"] == 1 and layout["windows"] == windows()
    assert layout["updatedBy"] == {"id": r.json()["linked"]["members"][0]["id"], "name": "james"}
    assert c.get(f"{NEXT}/layout", headers=james).json() == r.json()       # read back as it was saved, cards too
    # another device's save from version 0: refused, with the newer one as the type says it
    stale = c.patch(f"{NEXT}/layout", headers=james, json={"version": 0, "windows": windows()})
    assert stale.status_code == 409 and stale.json()["error"]["current"]["version"] == 1
    assert stale.json()["error"]["current"]["windows"] == windows()
    assert c.get(f"{NEXT}/layout", headers=core["scene"]).status_code == 403            # a person's


def test_what_a_typed_layout_refuses(core):  # noqa: F811
    c, james = core["c"], core["james"]
    pane = {"pane": {"kind": "channel"}}
    for windows_, field in (([], "windows"), ([{"tabs": []}], "windows.tabs"),
                            ([{"tabs": [{"root": {"split": {"axis": "AXIS_UNSPECIFIED", "children": [pane]}}}]}],
                             "windows.tabs.root.split.axis"),
                            ([{"tabs": [{"root": {"split": {"axis": "AXIS_H", "ratio": 1.5, "children": [pane]}}}]}],
                             "windows.tabs.root.split.ratio"),
                            ([{"tabs": [{"title": "x" * 101, "root": pane}]}], "windows.tabs.title")):
        r = c.patch(f"{NEXT}/layout", headers=james, json={"version": 0, "windows": windows_})
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == field, (windows_, r.text)
    r = c.patch(f"{NEXT}/layout", headers=james, json={"version": 0, "windows": [
        {"tabs": [{"root": {"pane": {"id": "pane_1"}}}]}]})                              # /v1's own check
    assert r.status_code == 400 and "never its id" in r.text
