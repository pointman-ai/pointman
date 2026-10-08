"""Panes in the extension SDK (MB-341, docs/dev/panes.md): an extension answers pane.open with its
first content and keeps it current with set and patch, takes inputs in order and refuses some, and
hears context and close. Driven by the stand-in node, which applies each set and patch as an app
would."""

from __future__ import annotations

import copy
import sys
import textwrap
import time
from pathlib import Path

import pytest

SDK = Path(__file__).resolve().parents[1] / "src" / "messageboard" / "extensions" / "sdk"
sys.path.insert(0, str(SDK))

from pointman_extension import Extension, board_changes, changes, pointer
from pointman_extension_testing import (
    ExtensionFailed,
    InputRefused,
    PatchError,
    StandInNode,
    apply_patch,
    block_problems,
    board_problems,
)

MANIFEST = """
[extension]
id = "panes"
name = "Panes"
version = "0.1.0"
platforms = ["macos", "linux"]

[run]
command = ["python3", "-m", "panes"]
runtime = "python3.12"

[[panes]]
id = "counter"
title = "Counter"
format = "blocks"
opens = ["command"]

[[panes]]
id = "board"
title = "Spark"
format = "board"
opens = ["link"]

[[panes]]
id = "clock"
title = "Clock"
format = "blocks"
opens = ["command"]

[[panes]]
id = "page"
title = "Page"
format = "page"
opens = ["link"]
"""

MAIN = """
from pointman_extension import Extension, Refused

ext = Extension()


@ext.pane("counter")
def counter(pane):
    if pane.target.get("fail"):
        raise RuntimeError("no such counter")
    if pane.target.get("bad"):
        return {"title": "Counter"}
    n = int(pane.target.get("start", 0))

    @pane.on_input
    def tap(event):
        nonlocal n
        block = event.get("block")
        if block == "plus":
            n += 1
            pane.update("count", value=n, tone="good" if n > 2 else None)
        elif block == "stop":
            pane.close("stopped")
        elif block == "broken":
            pane.patch([{"op": "replace", "path": "/b/missing/value", "value": 1}])
        else:
            raise Refused("only + works here")

    @pane.on_context
    def looked(context):
        pane.update("seen", markdown=f"Looking at {context.get('thread')}")

    @pane.on_close
    def closed(reason):
        ext.event("panes.closed", {"pane": pane.id, "reason": reason, "n": n})

    pane.set_title(f"Counter from {n}")       # sent while opening: it follows the answer
    return {"title": "Counter", "blocks": [
        {"type": "stack", "id": "top", "children": [
            {"type": "stat", "id": "count", "label": "Taps", "value": n},
            {"type": "text", "id": "seen", "markdown": "Looking at nothing"}]},
        {"type": "actions", "id": "plus", "buttons": [{"id": "plus", "title": "+"}]}]}


@ext.pane("board")
def board(pane):
    now = {"project": {"key": "ALA", "title": "Spark", "leading_tool": "linear"},
           "states": [{"name": "In Progress", "category": "active"}, {"name": "Done", "category": "done"}],
           "items": [{"id": "lin_1", "ref": "ALA-1", "title": "One", "state": "In Progress", "category": "active"},
                     {"id": "lin_parent", "ref": "ALA-2", "title": "Parent", "state": "In Progress",
                      "category": "active"}]}

    def item(iid):
        return next(it for it in now["items"] if it["id"] == iid)

    @pane.on_input
    def gesture(event):
        if event["kind"] == "edit":               # the tool's copy changes; show sends only what did
            item(event["item"]).update(event["fields"])
            pane.show(board=now)
            return
        if event["kind"] != "move":
            raise Refused(f"{event['kind']} isn't something this board does")
        if event["item"] == "lin_parent" and event["to"] == "Done":
            raise Refused("Linear decides when parents close")
        category = "done" if event["to"] == "Done" else "active"
        pane.update_item(event["item"], state=event["to"], category=category)
        item(event["item"]).update(state=event["to"], category=category)

    return {"title": "Spark", "board": now}


ticks = {}


def tick():
    # each tick shows all of the clock; show sends only what changed: the count, and the log's new row
    for pane in ext.panes("clock"):
        n = ticks[pane.id] = ticks.get(pane.id, 0) + 1
        pane.show([{"type": "stat", "id": "ticks", "label": "Ticks", "value": n},
                   {"type": "list", "id": "log", "items": [{"id": f"t{i}", "title": f"Tick {i}"}
                                                           for i in range(1, n + 1)]}])


ext.every(0.05, tick, lane="clock")


@ext.pane("clock")
def clock(pane):
    return {"blocks": [{"type": "stat", "id": "ticks", "label": "Ticks", "value": 0},
                       {"type": "list", "id": "log", "items": []}]}


@ext.pane("page")
def page(pane):
    return {"title": "A page", "path": "pages/index.html"}


ext.run()
"""


@pytest.fixture
def panes_ext(tmp_path: Path) -> Path:
    root = tmp_path / "panes-ext"
    (root / "panes").mkdir(parents=True)
    (root / "extension.toml").write_text(MANIFEST)
    (root / "panes" / "__init__.py").write_text("")
    (root / "panes" / "__main__.py").write_text(textwrap.dedent(MAIN))
    return root


def wait_for(fn, timeout: float = 10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if (value := fn()) is not None:
            return value
        time.sleep(0.02)
    raise AssertionError("never happened")


def test_a_pane_opens_with_its_manifest_format_and_inputs_patch_it(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        view = node.open_pane("counter", {"start": 1}, context={"thread": "thr_1"})
        assert view.format == "blocks"
        assert [b["id"] for b in view.blocks] == ["top", "plus"]
        assert view.block("count")["value"] == 1          # inside a stack: found by id
        # the title it set while opening came after the answer, not before
        view.wait(lambda v: v.title == "Counter from 1")
        assert view.frames[0] == ("pane.title", {"pane": view.id, "title": "Counter from 1"})

        for _ in range(3):
            view.input("tap", block="plus")                # its patch is applied by the answer
        assert view.block("count") == {"type": "stat", "id": "count", "label": "Taps", "value": 4, "tone": "good"}
        patch = view.frames[-1]
        assert patch == ("pane.patch", {"pane": view.id, "patch": [
            {"op": "add", "path": "/b/count/value", "value": 4},
            {"op": "add", "path": "/b/count/tone", "value": "good"}]})
        assert view.problems == []


def test_a_refused_input_says_why_and_changes_nothing(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        view = node.open_pane("counter")
        before = view.content
        with pytest.raises(InputRefused, match="only \\+ works here"):
            view.input("tap", block="minus")
        assert view.content == before
        board = node.open_pane("board")
        board.input("move", item="lin_1", to="Done")
        assert board.item("lin_1")["state"] == "Done" and board.item("lin_1")["category"] == "done"
        with pytest.raises(InputRefused, match="Linear decides when parents close"):
            board.input("move", item="lin_parent", to="Done")
        assert board.item("lin_parent")["state"] == "In Progress"
        with pytest.raises(InputRefused, match="rank isn't something"):
            board.input("rank", item="lin_1", before="lin_parent")
        # a pane that never said what it takes refuses everything
        clock = node.open_pane("clock")
        with pytest.raises(InputRefused, match="takes no input"):
            clock.input("tap", block="ticks")
        assert view.problems == board.problems == []


def test_context_and_close_reach_the_pane(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        view = node.open_pane("counter")
        view.look_at({"thread": "thr_9"})
        view.wait(lambda v: v.block("seen")["markdown"] == "Looking at thr_9")
        view.input("tap", block="plus")
        view.close("idle")
        closed = wait_for(lambda: node.events.get("panes.closed"))
        assert closed == {"pane": view.id, "reason": "idle", "n": 1}
        with pytest.raises(InputRefused, match=f"no pane {view.id} is open"):
            view.input("tap", block="plus")


def test_the_extension_closes_a_pane_itself(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        view = node.open_pane("counter")
        view.input("tap", block="stop")
        view.wait(lambda v: v.closed == "stopped")
        assert ("pane.closed", {"pane": view.id, "reason": "stopped"}) in view.frames
        assert wait_for(lambda: node.events.get("panes.closed"))["reason"] == "stopped"
        with pytest.raises(InputRefused, match="no pane"):
            view.input("tap", block="plus")


def test_a_task_keeps_every_open_pane_current(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        a, b = node.open_pane("clock"), node.open_pane("clock")
        a.wait(lambda v: v.block("ticks")["value"] >= 3)
        b.wait(lambda v: v.block("ticks")["value"] >= 3)
        a.close()
        time.sleep(0.2)
        stopped_at = len(a.frames)
        b.wait(lambda v: v.block("ticks")["value"] >= 8)
        assert len(a.frames) == stopped_at                  # a closed pane hears nothing more
        assert a.title is None and a.problems == b.problems == []
        # show sent only what changed: each tick the count, and the log's new row
        assert all(method == "pane.patch" for method, _ in b.frames), b.frames
        assert b.frames[1][1]["patch"] == [
            {"op": "add", "path": "/b/ticks/value", "value": 2},
            {"op": "add", "path": "/b/log/items/-", "value": {"id": "t2", "title": "Tick 2"}}]


def test_show_sends_only_the_board_items_that_changed(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        board = node.open_pane("board")
        board.input("move", item="lin_1", to="Done")
        board.input("edit", item="lin_parent", fields={"title": "Parent, renamed"})
        # the move's patch was kept, so the edit's show sends the title alone
        assert len(board.frames) == 2
        assert board.frames[1] == ("pane.patch", {"pane": board.id, "patch": [
            {"op": "add", "path": "/i/lin_parent/title", "value": "Parent, renamed"}]})
        assert board.item("lin_parent")["title"] == "Parent, renamed" and board.item("lin_1")["state"] == "Done"
        assert board.problems == []


def test_changes_go_by_id_and_lists_that_grew_get_added_to():
    old = [{"type": "heading", "id": "head", "text": "PR 42", "subtitle": "open"},
           {"type": "tabs", "id": "tabs", "selected": "a", "tabs": [
               {"id": "a", "title": "Conversation", "children": [
                   {"type": "timeline", "id": "timeline", "events": [{"id": "e1"}]}]},
               {"id": "b", "title": "Files 1", "children": [{"type": "stat", "id": "n", "value": 1, "tone": "good"}]}]}]
    new = copy.deepcopy(old)
    new[0]["subtitle"] = "merged"
    new[1]["selected"] = "b"
    new[1]["tabs"][0]["children"][0]["events"].append({"id": "e2"})
    new[1]["tabs"][1]["title"] = "Files 2"
    new[1]["tabs"][1]["children"][0]["value"] = 2
    del new[1]["tabs"][1]["children"][0]["tone"]
    assert changes(old, new) == [
        {"op": "add", "path": "/b/head/subtitle", "value": "merged"},
        {"op": "add", "path": "/b/timeline/events/-", "value": {"id": "e2"}},
        {"op": "add", "path": "/b/tabs/tabs/1/title", "value": "Files 2"},
        {"op": "add", "path": "/b/n/value", "value": 2},
        {"op": "remove", "path": "/b/n/tone"}]
    assert changes(old, old) == []
    assert changes(old, [old[1], old[0]]) is None and changes(old, old[:1]) is None
    assert changes(old, [{**old[0], "type": "text"}, old[1]]) is None


def test_board_changes_go_by_item():
    old = {"project": {"key": "ALA"}, "states": [{"name": "Todo"}], "items": [
        {"id": "a", "state": "Todo", "title": "A", "owner": "james"}, {"id": "b", "state": "Todo"}]}
    new = {"project": {"key": "ALA"}, "states": [{"name": "Todo"}, {"name": "Done"}], "items": [
        {"id": "a", "state": "Done", "title": "A"}, {"id": "c", "state": "Todo"}]}
    assert board_changes(old, new) == [
        {"op": "add", "path": "/board/states", "value": [{"name": "Todo"}, {"name": "Done"}]},
        {"op": "remove", "path": "/i/b"},
        {"op": "add", "path": "/i/a/state", "value": "Done"},
        {"op": "remove", "path": "/i/a/owner"},
        {"op": "add", "path": "/board/items/-", "value": {"id": "c", "state": "Todo"}}]
    assert board_changes(new, new) == []


def test_panes_that_dont_open(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        with pytest.raises(ExtensionFailed, match="no such counter"):
            node.open_pane("counter", {"fail": True})
        with pytest.raises(ExtensionFailed, match="a blocks pane opens with its blocks, an array"):
            node.open_pane("counter", {"bad": True})
        with pytest.raises(ExtensionFailed, match="nope isn't a pane of panes"):
            node.open_pane("nope")
        page = node.open_pane("page")
        assert (page.format, page.path, page.title) == ("page", "pages/index.html", "A page")
        # the extension carries on
        assert node.open_pane("counter").block("count")["value"] == 0


def test_the_stand_in_says_what_the_node_would_refuse(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        view = node.open_pane("counter")
        view.input("tap", block="broken")
        assert view.problems == ["patch: '/b/missing/value': no block 'missing'"]
        assert view.block("count")["value"] == 0


def test_a_pane_must_be_in_the_manifest(panes_ext: Path):
    ext = Extension(panes_ext)
    assert ext.pane_formats == {"counter": "blocks", "board": "board", "clock": "blocks", "page": "page"}
    with pytest.raises(ValueError, match="other isn't a pane in extension.toml"):
        ext.pane("other")


def test_pointers_escape_and_patches_go_through_ids():
    assert pointer("b", "files/2", "a~b") == "/b/files~12/a~0b"
    blocks = [{"type": "tabs", "id": "t", "tabs": [
        {"id": "one", "title": "One", "children": [{"type": "list", "id": "a/b", "items": []}]}]},
        {"type": "text", "id": "x", "markdown": "hi"}]
    out = apply_patch(blocks, [
        {"op": "add", "path": pointer("b", "a/b", "items", "-"), "value": {"id": "r1", "title": "Row"}},
        {"op": "add", "path": "/b/a~1b/items/0", "value": {"id": "r0", "title": "First"}},
        {"op": "add", "path": "/b/a~1b/note", "value": "hi"},
        {"op": "replace", "path": "/b/x/markdown", "value": "bye"},
        {"op": "remove", "path": "/b/t/tabs/0/children/0/items/1"},
    ])
    inner = out[0]["tabs"][0]["children"][0]
    assert inner["items"] == [{"id": "r0", "title": "First"}] and inner["note"] == "hi"
    assert out[1] == {"type": "text", "id": "x", "markdown": "bye"}
    assert blocks[1]["markdown"] == "hi"                    # the original is untouched
    # /b/<id> alone is the block: remove takes it out, replace swaps it, add puts one before it
    assert apply_patch(blocks, [{"op": "remove", "path": "/b/x"}]) == blocks[:1]
    assert apply_patch(blocks, [{"op": "replace", "path": "/b/x", "value": {"type": "text", "id": "z"}}])[1]["id"] == "z"
    assert [b["id"] for b in apply_patch(blocks, [{"op": "add", "path": "/b/x", "value": {"type": "text", "id": "w"}}])] \
        == ["t", "w", "x"]
    board = {"items": [{"id": "i1", "state": "Todo"}]}
    assert apply_patch(board, [{"op": "replace", "path": "/i/i1/state", "value": "Done"}])["items"][0]["state"] == "Done"
    # plain pointers from the top of the content, as a set sends it: {"blocks": […]} or {"board": {…}}
    grown = apply_patch(board, [{"op": "add", "path": "/board/items/-", "value": {"id": "i2", "state": "Todo"}}])
    assert [it["id"] for it in grown["items"]] == ["i1", "i2"]
    assert apply_patch(blocks, [{"op": "add", "path": "/blocks/-", "value": {"type": "text", "id": "y"}}])[2]["id"] == "y"
    with pytest.raises(PatchError, match="start /b/<block id>"):
        apply_patch(blocks, [{"op": "add", "path": "/board/items/-", "value": {}}])
    for bad, why in [({"op": "replace", "path": "/0/markdown", "value": 1}, "start /b/<block id>"),
                     ({"op": "replace", "path": "/b/nope/x", "value": 1}, "no block 'nope'"),
                     ({"op": "add", "path": "/b/a~1b/items/5", "value": 1}, "past the end"),
                     ({"op": "move", "from": "/b/x/markdown", "path": "/b/x/text"}, "isn't one of add"),
                     ({"op": "test", "path": "/b/x/markdown", "value": "hi"}, "isn't one of add")]:
        with pytest.raises(PatchError, match=why):
            apply_patch(blocks, [bad])


def test_board_problems():
    board = {"states": [{"name": "In Progress", "category": "started"}, {"name": "Done", "category": "done"}],
             "items": [{"id": "a", "category": "active"}, {"id": "a"}, {"category": "nope"}]}
    seven = "triage, backlog, todo, active, review, done, dropped"
    assert board_problems(board) == [
        f"states[0] ('In Progress'): 'started' isn't one of {seven}",
        "items[1]: the id 'a' is used twice",
        "items[2] has no id",
        f"items[2] (None): 'nope' isn't one of {seven}"]
    assert board_problems({"items": []}) == []


def test_block_problems():
    assert block_problems([{"type": "text", "id": "a"}, {"type": "stack", "id": "s", "children": [
        {"type": "text", "id": "a"}, {"id": "n"}, {"type": "stat"}]}]) == [
        "blocks[1].children[0]: the id 'a' is used twice",
        "blocks[1].children[1] has no type",
        "blocks[1].children[2] (stat) has no id"]
