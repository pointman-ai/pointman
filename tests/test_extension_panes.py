"""Panes in the extension SDK (MB-341, docs/dev/panes.md; typed in TYPES-9): an extension answers pane.open with its
first content (Blocks, or a board) and keeps it current with set, show and edit, takes inputs in order and refuses
some, and hears context and close. show sends only what changed, as PaneEdits: a block by its name, a block's items
by their ids. Driven by the stand-in node, which applies each set and edit as an app would, by the same rules as core
(proto/fixtures/panes/edits.json)."""

from __future__ import annotations

import copy
import json
import sys
import textwrap
import time
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
SDK = ROOT / "src" / "messageboard" / "extensions" / "sdk"
sys.path.insert(0, str(SDK))

import pointman_extension_types as t  # noqa: E402
from pointman_extension import Extension, apply_edits, edits_between  # noqa: E402
from pointman_extension_testing import (  # noqa: E402
    ExtensionFailed,
    InputRefused,
    StandInNode,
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
import pointman_extension_types as t
from pointman_extension import Extension, Refused

ext = Extension()


def stat(name, label, n, tone=0):
    return t.Block(name=name, chart=t.Chart(type=t.Chart.Type.TYPE_STAT, title=label, tone=tone,
                                            data=t.Chart.Data(columns=["value"], rows=[[n]])))


@ext.pane("counter")
def counter(pane):
    if pane.target.get("fail"):
        raise RuntimeError("no such counter")
    if pane.target.get("bad"):
        return t.PaneOpenResponse(title="Counter")
    n = int(pane.target.get("start", 0))
    seen = ["nothing"]

    def blocks():
        good = t.Tone.TONE_GOOD if n > 2 else 0
        return [t.Block(name="top", layout=t.Layout(stack=t.Layout.Stack(children=[
                    stat("count", "Taps", n, good),
                    t.Block(name="seen", text=t.Text(markdown=f"Looking at {seen[0]}"))]))),
                t.Block(name="plus", input=t.Input(actions=t.Input.Actions(buttons=[
                    t.Input.Actions.Button(id="plus", title="+")])))]

    @pane.on_input
    def tap(event):
        nonlocal n
        block = event.fields.get("block")
        if block == "plus":
            n += 1
            pane.show(blocks())
        elif block == "stop":
            pane.close("stopped")
        elif block == "edit":                 # a bad edit by hand: refused here, never sent
            pane.edit([t.PaneEdit(remove="missing")])
        elif block == "raw":                  # one sent past the SDK's own check, for the node to refuse
            ext.notify(t.PaneEditRequest(pane=t.PaneRef(id=pane.id), edits=[t.PaneEdit(remove="missing")]))
        else:
            raise Refused("only + works here")

    @pane.on_context
    def looked(context):
        seen[0] = context.channel.id if context.channel else "nothing"
        pane.show(blocks())

    @pane.on_close
    def closed(reason):
        ext.event("panes.closed", {"pane": pane.id, "reason": reason, "n": n})

    pane.set_title(f"Counter from {n}")       # sent while opening: it follows the answer
    return t.PaneOpenResponse(title="Counter", content=t.PaneContent(blocks=blocks()))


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
        f = event.fields
        if event.kind == "edit":                  # the tool's copy changes; show sends only what did
            item(f["item"]).update(f["fields"])
        elif event.kind != "move":
            raise Refused(f"{event.kind} isn't something this board does")
        elif f["item"] == "lin_parent" and f["to"] == "Done":
            raise Refused("Linear decides when parents close")
        else:
            item(f["item"]).update(state=f["to"], category="done" if f["to"] == "Done" else "active")
        pane.show(board=now)

    return t.PaneOpenResponse(title="Spark", content=t.PaneContent(board=now))


ticks = {}


def tick():
    # each tick shows all of the clock; show sends only what changed: the count, and the log's new row
    for pane in ext.panes("clock"):
        n = ticks[pane.id] = ticks.get(pane.id, 0) + 1
        pane.show([stat("ticks", "Ticks", n),
                   t.Block(name="log", list=t.List(items=[t.List.Item(id=f"t{i}", title=f"Tick {i}")
                                                          for i in range(1, n + 1)]))])


ext.every(0.05, tick, lane="clock")


@ext.pane("clock")
def clock(pane):
    return [stat("ticks", "Ticks", 0), t.Block(name="log", list=t.List())]


@ext.pane("page")
def page(pane):
    @pane.on_input
    def said(event):                                  # the page's postMessage: answered with data for it
        big = event.fields["block"] == "big"
        pane.message({"type": "scene", "elements": ["x" * (1 << 20)] if big else [{"id": "r1", "x": 1.5}]})

    return t.PaneOpenResponse(title="A page", page=t.PaneOpenResponse.Page(path="pages/index.html"))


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


def stat(name: str, label: str, n: int, tone: int = 0) -> t.Block:
    return t.Block(name=name, chart=t.Chart(type=t.Chart.Type.TYPE_STAT, title=label, tone=tone,
                                            data=t.Chart.Data(columns=["value"], rows=[[n]])))


def value(block: t.Block):
    return block.chart.data.rows[0][0]


def test_a_pane_opens_with_its_manifest_format_and_inputs_edit_it(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        view = node.open_pane("counter", {"start": 1}, context=t.PaneContext(channel=t.ChannelRef(id="ch_1")))
        assert view.format == t.PaneFormat.PANE_FORMAT_BLOCKS            # the manifest's, filled in by the SDK
        assert [b.name for b in view.blocks] == ["top", "plus"]
        assert value(view.block("count")) == 1             # inside a stack: found by name
        # the title it set while opening came after the answer, not before
        view.wait(lambda v: v.title == "Counter from 1")
        assert view.frames[0] == ("pane.title", t.PaneTitleRequest(pane=t.PaneRef(id=view.id), title="Counter from 1"))

        for _ in range(3):
            view.input("tap", block="plus")                # what it changed is applied by the answer
        assert view.block("count") == stat("count", "Taps", 4, t.Tone.TONE_GOOD)
        # show sent the count block alone, by its name, though it's inside the stack
        assert view.frames[-1] == ("pane.edit", t.PaneEditRequest(pane=t.PaneRef(id=view.id), edits=[
            t.PaneEdit(replace=t.PaneEdit.Replace(block=stat("count", "Taps", 4, t.Tone.TONE_GOOD)))]))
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
        view.look_at(t.PaneContext(channel=t.ChannelRef(id="ch_9")))
        view.wait(lambda v: v.block("seen").text.markdown == "Looking at ch_9")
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
        assert ("pane.closed", t.PaneClosedRequest(pane=t.PaneRef(id=view.id), reason="stopped")) in view.frames
        assert wait_for(lambda: node.events.get("panes.closed"))["reason"] == "stopped"
        with pytest.raises(InputRefused, match="no pane"):
            view.input("tap", block="plus")


def test_a_task_keeps_every_open_pane_current(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        a, b = node.open_pane("clock"), node.open_pane("clock")
        a.wait(lambda v: value(v.block("ticks")) >= 3)
        b.wait(lambda v: value(v.block("ticks")) >= 3)
        a.close()
        time.sleep(0.2)
        stopped_at = len(a.frames)
        b.wait(lambda v: value(v.block("ticks")) >= 8)
        assert len(a.frames) == stopped_at                  # a closed pane hears nothing more
        assert a.title is None and a.problems == b.problems == []
        # show sent only what changed: each tick the count, and the log's new row by its id
        assert all(method == "pane.edit" for method, _ in b.frames), b.frames
        assert b.frames[1][1].edits == [
            t.PaneEdit(replace=t.PaneEdit.Replace(block=stat("ticks", "Ticks", 2))),
            t.PaneEdit(put_items=t.PaneEdit.Items(block="log", items=[
                t.PaneEdit.Item(list=t.List.Item(id="t2", title="Tick 2"))]))]


def test_show_sends_only_the_board_items_that_changed(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        board = node.open_pane("board")
        board.input("move", item="lin_1", to="Done")
        board.input("edit", item="lin_parent", fields={"title": "Parent, renamed"})
        assert [m for m, _ in board.frames] == ["pane.edit", "pane.edit"]
        renamed = {"id": "lin_parent", "ref": "ALA-2", "title": "Parent, renamed", "state": "In Progress",
                   "category": "active"}
        assert board.frames[1][1].edits == [t.PaneEdit(put_items=t.PaneEdit.Items(items=[t.PaneEdit.Item(board=renamed)]))]
        assert board.item("lin_parent")["title"] == "Parent, renamed" and board.item("lin_1")["state"] == "Done"
        assert board.problems == []


def test_panes_that_dont_open(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        with pytest.raises(ExtensionFailed, match="no such counter"):
            node.open_pane("counter", {"fail": True})
        with pytest.raises(ExtensionFailed, match="a blocks pane opens with its content"):
            node.open_pane("counter", {"bad": True})
        with pytest.raises(ExtensionFailed, match="nope isn't a pane of panes"):
            node.open_pane("nope")
        page = node.open_pane("page")
        assert (page.format, page.page.path, page.title) == (t.PaneFormat.PANE_FORMAT_PAGE, "pages/index.html",
                                                              "A page")
        # the extension carries on
        assert value(node.open_pane("counter").block("count")) == 0


def test_a_page_pane_sends_its_page_messages(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        page = node.open_pane("page")
        page.input("tap", block="ready")
        wait_for(lambda: any(m == "pane.message" for m, _ in page.frames))
        method, msg = page.frames[-1]
        assert msg.data == {"type": "scene", "elements": [{"id": "r1", "x": 1.5}]} and page.problems == []
        page.input("tap", block="big")                 # over 900 KiB: the node would drop it
        wait_for(lambda: page.problems)
        assert page.problems[0].startswith("a message of ") and "over the 900 KiB" in page.problems[0]


def test_edits_that_cant_apply(panes_ext: Path, tmp_path: Path):
    with StandInNode(panes_ext, state_dir=tmp_path / "state") as node:
        view = node.open_pane("counter")
        # pane.edit checks them as the node would, and sends nothing
        with pytest.raises(InputRefused, match="edit 1: no block 'missing'"):
            view.input("tap", block="edit")
        # one that got past it anyway: the stand-in says what the node would refuse, and keeps the content
        view.input("tap", block="raw")
        assert view.problems == ["edit: edit 1: no block 'missing'"]
        assert value(view.block("count")) == 0


def test_a_pane_must_be_in_the_manifest(panes_ext: Path):
    ext = Extension(panes_ext)
    assert ext.pane_formats == {"counter": "blocks", "board": "board", "clock": "blocks", "page": "page"}
    with pytest.raises(ValueError, match="other isn't a pane in extension.toml"):
        ext.pane("other")


# ---------------------------------------------------------------- the rules, without an extension

CASES = json.loads((ROOT / "proto/fixtures/panes/edits.json").read_text())["cases"]


@pytest.mark.parametrize("case", CASES, ids=[c["title"] for c in CASES])
def test_the_sdk_applies_edits_as_the_node_does(case):
    content = t.PaneContent.from_json(case["content"])
    edits = [t.PaneEdit.from_json(e) for e in case["edits"]]
    if case.get("refused"):
        with pytest.raises(ValueError):
            apply_edits(content, edits)
        return
    assert apply_edits(content, edits).to_json() == case["after"]
    assert content == t.PaneContent.from_json(case["content"])          # the original is untouched


@pytest.mark.parametrize("case", CASES, ids=[c["title"] for c in CASES])
def test_the_stand_in_applies_edits_as_the_node_does(case):
    """The stand-in's pane, as an app has it: a list that applies changes it; one that can't is a problem, and the
    content stays as it was."""
    from pointman_extension_testing import PaneView

    content = t.PaneContent.from_json(case["content"])
    fmt = t.PaneFormat.PANE_FORMAT_BOARD if content.board is not None else t.PaneFormat.PANE_FORMAT_BLOCKS
    view = PaneView(None, "pane_1", "x")
    view._took("opened", t.PaneOpenResponse(format=fmt, content=content), record=False)
    view._took("pane.edit", t.PaneEditRequest(pane=t.PaneRef(id="pane_1"),
                                              edits=[t.PaneEdit.from_json(e) for e in case["edits"]]))
    if case.get("refused"):
        assert len(view.problems) == 1 and view.problems[0].startswith("edit: edit ")
        assert view.content.to_json() == case["content"]
    else:
        assert view.problems == [] and view.content.to_json() == case["after"]


@pytest.mark.parametrize("case", [c for c in CASES if "after" in c], ids=[c["title"] for c in CASES if "after" in c])
def test_shows_edits_make_what_was_shown_both_ways(case):
    a, b = t.PaneContent.from_json(case["content"]), t.PaneContent.from_json(case["after"])
    for old, new in ((a, b), (b, a)):
        edits = edits_between(old, new)
        assert edits is not None and apply_edits(old, edits) == new


def text(name: str, words: str) -> t.Block:
    return t.Block(name=name, text=t.Text(markdown=words))


def events(name: str, *ids: str) -> t.Block:
    return t.Block(name=name, list=t.List(style=t.List.Style.STYLE_TIMELINE,
                                          items=[t.List.Item(id=i, title=i.upper()) for i in ids]))


def tabs(*children: tuple[str, str, list[t.Block]]) -> t.Block:
    return t.Block(name="tabs", layout=t.Layout(tabs=t.Layout.Tabs(selected="a", tabs=[
        t.Layout.Tabs.Tab(id=i, title=title, children=kids) for i, title, kids in children])))


def test_show_sends_blocks_by_name_and_items_by_id():
    old = t.PaneContent(blocks=[text("head", "PR 42: open"),
                                tabs(("a", "Conversation", [events("timeline", "e1")]),
                                     ("b", "Files", [stat("n", "Files", 1)]))])
    new = copy.deepcopy(old)
    new.blocks[0].text.markdown = "PR 42: merged"
    new.blocks[1].layout.tabs.tabs[0].children[0].list.items.append(t.List.Item(id="e2", title="E2"))
    new.blocks[1].layout.tabs.tabs[1].children[0] = stat("n", "Files", 2)
    assert edits_between(old, new) == [
        t.PaneEdit(replace=t.PaneEdit.Replace(block=text("head", "PR 42: merged"))),
        t.PaneEdit(put_items=t.PaneEdit.Items(block="timeline", items=[
            t.PaneEdit.Item(list=t.List.Item(id="e2", title="E2"))])),
        t.PaneEdit(replace=t.PaneEdit.Replace(block=stat("n", "Files", 2)))]
    assert edits_between(old, old) == []
    # moved, gone, new: by name
    swapped = t.PaneContent(blocks=[old.blocks[1], old.blocks[0]])
    assert edits_between(old, swapped) == [t.PaneEdit(move=t.PaneEdit.Move(block="tabs"))]
    assert edits_between(old, t.PaneContent(blocks=old.blocks[:1])) == [t.PaneEdit(remove="tabs")]
    grown = t.PaneContent(blocks=[*old.blocks, text("foot", "end")])
    assert edits_between(old, grown) == [t.PaneEdit(insert=t.PaneEdit.Insert(block=text("foot", "end"), after="tabs"))]
    # a list's own fields changed with its items: the fields with keep_items, then the items
    restyled = copy.deepcopy(new)
    timeline = restyled.blocks[1].layout.tabs.tabs[0].children[0]
    timeline.list.style = t.List.Style.STYLE_ROWS
    timeline.list.items.append(t.List.Item(id="e3", title="E3"))
    assert edits_between(new, restyled) == [
        t.PaneEdit(replace=t.PaneEdit.Replace(block=t.Block(name="timeline", list=t.List(style=t.List.Style.STYLE_ROWS)),
                                              keep_items=True)),
        t.PaneEdit(put_items=t.PaneEdit.Items(block="timeline", items=[
            t.PaneEdit.Item(list=t.List.Item(id="e3", title="E3"))]))]
    # an item new in the middle can't be put there by id: the list goes whole
    middle = copy.deepcopy(old)
    middle.blocks[1].layout.tabs.tabs[0].children[0] = events("timeline", "e0", "e1")
    assert edits_between(old, middle) == [t.PaneEdit(replace=t.PaneEdit.Replace(block=events("timeline", "e0", "e1")))]
    # a block with no name can't be said: all of it goes
    assert edits_between(t.PaneContent(blocks=[t.Block(text=t.Text(markdown="a"))]),
                         t.PaneContent(blocks=[t.Block(text=t.Text(markdown="b"))])) is None


def test_show_sends_a_boards_items_by_id():
    old = {"project": {"key": "ALA"}, "states": [{"name": "Todo"}], "items": [
        {"id": "a", "state": "Todo", "title": "A", "owner": "james"}, {"id": "b", "state": "Todo"}]}
    new = copy.deepcopy(old)
    new["items"] = [{"id": "a", "state": "Done", "title": "A"}, {"id": "c", "state": "Todo"}]
    assert edits_between(t.PaneContent(board=old), t.PaneContent(board=new)) == [
        t.PaneEdit(remove_items=t.PaneEdit.ItemIds(ids=["b"])),
        t.PaneEdit(put_items=t.PaneEdit.Items(items=[t.PaneEdit.Item(board=new["items"][0]),
                                                     t.PaneEdit.Item(board=new["items"][1])]))]
    # the board's own fields have no edit: all of it goes
    new["states"].append({"name": "Done"})
    assert edits_between(t.PaneContent(board=old), t.PaneContent(board=new)) is None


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
    stack = t.Block(name="s", layout=t.Layout(stack=t.Layout.Stack(children=[text("a", "again"), t.Block()])))
    assert block_problems([text("a", "once"), stack]) == ["the name 'a' is used twice"]
