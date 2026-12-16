"""The extension side of the node's extension protocol (docs/dev/extensions.md, "Running an
extension"; proto/pointman/extension/v1/protocol.proto). Standard library only: the node puts this module
and its types (pointman_extension_types) on a Python extension's path, so an extension's own environment
never needs the board's packages.

    from pointman_extension import Extension, Retry

    ext = Extension()

    @ext.command("demo.render")
    def render(job):
        job.progress(0.5, "rendering")
        job.output(job.work / "out.mp4", kind="video")
        return {"frames": 250}

    ext.every(10, poll_status, lane="demo")
    ext.run()

What it says is protocol 2 (TYPES-9): JSON-RPC 2.0, each method's params and answer its messages in
protobuf's standard JSON. Handlers get and return those messages, as pointman_extension_types has them
(`types` here): `@ext.method("health.check")` gets a HealthCheckRequest and returns a
HealthCheckResponse, `ext.request(types.FilesPublishRequest(body=…))` gives a FilesPublishResponse. A
command's params and result, its events and checkpoints stay free-form (its manifest's), as dicts.

Commands in the same lane run one at a time, on the lane's own thread, with its periodic tasks
between them (Resolve's API must only ever be driven from one thread). A command with no lane gets
a thread of its own.

The node's own requests to an `@ext.method` (an answer wanted) each get a thread of their own. Its
notifications (no answer) come in streams: those for one `live` session, else one `pane`, else one
method, run in the order they came, on that stream's thread (a call's 50 mic frames a second, or an
agent's words as they stream, stay in order and cost one thread, not 50). An open pane's run on the
pane's own thread, in order with its inputs, context and close (a mute never overtakes the mic), and
one for a pane it has closed is dropped.

Panes (docs/dev/panes.md): an extension answers `pane.open` for each of its manifest's [[panes]],
then keeps the pane up to date. A blocks pane's content is a list of Blocks, each with a `name` of its
own, unique in the pane. To keep one current, pane.show(blocks) (or show(board=…)) takes all of its
content each time and sends only what changed, as PaneEdits (a block by its name, or a block's items by
their ids), so the apps animate rows and numbers in place.

    from pointman_extension_types import Block, Chart, Input

    @ext.pane("counter")
    def counter(pane):
        n = 0

        def blocks():
            return [Block(name="count", chart=Chart(type=Chart.Type.TYPE_STAT, title="Taps",
                                                    data=Chart.Data(columns=["value"], rows=[[n]]))),
                    Block(name="plus", input=Input(...))]

        @pane.on_input
        def tap(event):                     # a PaneInput: its kind, and its fields
            nonlocal n
            if event.fields.get("block") != "plus":
                raise Refused("only + works")
            n += 1
            pane.show(blocks())             # an edit: the count block, replaced

        return blocks()                     # its first content (or a PaneOpenResponse)
"""

from __future__ import annotations

import copy
import dataclasses
import itertools
import json
import queue
import sys
import threading
import time
import tomllib
import traceback
from collections.abc import Callable, Iterator
from pathlib import Path
from typing import Any

import pointman_extension_types as types
from pointman_extension_types import METHOD_OF, METHODS, Block, Message, PaneContent, PaneEdit

PROTOCOL = types.Protocol.PROTOCOL_TYPED
STREAM_IDLE = 30.0          # seconds a notification stream's thread waits for more before it stops
CLOSED_KEPT = 1024          # closed panes remembered, so a late notification for one is dropped
EDITS_MAX = 1000            # PaneEditRequest's edits at most
FORMATS = {"blocks": types.PaneFormat.PANE_FORMAT_BLOCKS, "board": types.PaneFormat.PANE_FORMAT_BOARD,
           "page": types.PaneFormat.PANE_FORMAT_PAGE, "video": types.PaneFormat.PANE_FORMAT_VIDEO,
           "call": types.PaneFormat.PANE_FORMAT_CALL}
ROLES = {"main": types.OutputRequest.Role.ROLE_MAIN, "proxy": types.OutputRequest.Role.ROLE_PROXY,
         "poster": types.OutputRequest.Role.ROLE_POSTER, "thumb": types.OutputRequest.Role.ROLE_THUMB,
         "contact_sheet": types.OutputRequest.Role.ROLE_CONTACT_SHEET}
PANE_METHODS = ("pane.open", "pane.input", "pane.context", "pane.close")


def _id_of(value: Any) -> str | None:
    """An id as the JSON has it: a Ref's ({"id": "pane_12"}: PaneRef, RunRef), or a bare one."""
    if isinstance(value, dict):
        value = value.get("id")
    if isinstance(value, (str, int)) and not isinstance(value, bool) and value != "":
        return str(value)
    return None


def stream_key(method: str, params: Any) -> str:
    """Which stream a notification is in: its `live` session's, else its `pane`'s, else its method's."""
    if isinstance(params, dict):
        for name in ("live", "pane"):
            v = _id_of(params.get(name))
            if v is not None:
                return f"{name}:{v}"
    return f"method:{method}"


class Retry(Exception):
    """Fail this command, but say it's worth trying again later (the app isn't open, say)."""


class Cancelled(Exception):
    pass


class HostError(RuntimeError):
    """The node turned a request down (`request()`): its reason, and `code`, core's short word for it when core
    gave one, to branch on: `invalid_grant` (sign in again) or `upstream` (try later) from `oauth_token` (MB-841)."""

    def __init__(self, message: str, code: str | None = None):
        super().__init__(message)
        self.code = code


class Refused(Exception):
    """Turn down a pane's input: the app undoes what it showed early (a card snaps back) and shows
    why, as `raise Refused("Linear decides when parents close")`."""


class Job:
    """One command: its CommandStartRequest (`request`), and the way back to the node."""

    def __init__(self, ext: Extension, request: types.CommandStartRequest, work: Path):
        self._ext = ext
        self.request = request
        self.id = request.command.id if request.command else ""
        self.kind = request.kind
        self.params: dict = request.params or {}       # as its manifest's params say
        self.work = work
        self.checkpoint = request.checkpoint            # the last state saved, when resuming after a restart
        self._cancel = threading.Event()

    @property
    def cancelled(self) -> bool:
        return self._cancel.is_set()

    def check(self) -> None:
        """Stop here if the command was cancelled."""
        if self._cancel.is_set():
            raise Cancelled("cancelled")

    def _ref(self) -> types.CommandRef:
        return types.CommandRef(id=self.id)

    def progress(self, fraction: float | None, stage: str | None = None, **detail) -> None:
        self._ext.notify(types.ProgressRequest(command=self._ref(), fraction=fraction, stage=stage,
                                               detail=detail or None))

    def save(self, state: Any) -> None:
        """A checkpoint: given back as `job.checkpoint` if the command restarts."""
        self._ext.notify(types.CheckpointRequest(command=self._ref(), state=state))

    def output(self, path: str | Path, *, kind: str, role: str | int = "main", meta: dict | None = None) -> None:
        """A file it made, in its work folder. role: main (the one the node publishes), proxy, poster,
        thumb, contact_sheet, or an OutputRequest.Role."""
        r = role if isinstance(role, int) else ROLES[role]
        self._ext.notify(types.OutputRequest(command=self._ref(), path=str(path), kind=kind, role=r, meta=meta or {}))


# ------------------------------------------------------------ a pane's edits, as the node applies them

def apply_edits(content: PaneContent, edits: list[PaneEdit]) -> PaneContent:
    """`content` with `edits` applied, as a new PaneContent; ValueError saying why if any can't apply, as the
    node drops the whole list. The rules are messageboard/typed/pane_edits.py's (proto/fixtures/panes/
    edits.json has the cases): a block by its name anywhere in the pane; a block's items (a list's, a
    table's rows, a waterfall's spans, a traces block's rows, or a board's with no block named) by their
    ids, each replaced where it is or added at the end."""
    out = copy.deepcopy(content)
    for n, e in enumerate(edits):
        try:
            _edit(out, e)
        except ValueError as why:
            raise ValueError(f"edit {n + 1}: {why}") from None
    return out


def _edit(c: PaneContent, e: PaneEdit) -> None:
    kind = e.which("edit")
    if kind == "insert":
        b = e.insert.block or Block()
        if not b.name:
            raise ValueError("a block to insert has no name")
        if _find(c.blocks, b.name):
            raise ValueError(f"there's a block {b.name!r} already")
        names = {x.name for x in _walk(b) if x.name}
        if names & {x.name for x in _walk_all(c.blocks)}:
            raise ValueError(f"a block inside {b.name!r} has a name the pane has")
        _place(c, e.insert, copy.deepcopy(b))
    elif kind == "replace":
        b = e.replace.block or Block()
        at = _find(c.blocks, b.name)
        if at is None:
            raise ValueError(f"no block {b.name!r}")
        siblings, i = at
        new = copy.deepcopy(b)
        if e.replace.keep_items:
            _keep_items(siblings[i], new)
        siblings[i] = new
    elif kind == "remove":
        at = _find(c.blocks, e.remove)
        if at is None:
            raise ValueError(f"no block {e.remove!r}")
        siblings, i = at
        del siblings[i]
    elif kind == "move":
        at = _find(c.blocks, e.move.block)
        if at is None:
            raise ValueError(f"no block {e.move.block!r}")
        siblings, i = at
        b = siblings.pop(i)
        if e.move.parent is not None and any(x.name == e.move.parent for x in _walk(b)):
            raise ValueError(f"{e.move.block!r} can't go inside itself")
        _place(c, e.move, b)
    elif kind == "put_items":
        items, of = _items_of(c, e.put_items.block)
        for item in e.put_items.items:
            got = item.which("kind")
            if got != of:
                raise ValueError(f"a {got} item for a block of {of} items")
            _put(items, of, copy.deepcopy(getattr(item, got)))
    elif kind == "remove_items":
        items, of = _items_of(c, e.remove_items.block)
        for iid in e.remove_items.ids:
            i = _index(items, of, iid)
            if i is None:
                raise ValueError(f"no item {iid!r}")
            del items[i]
    else:
        raise ValueError("an edit of no kind this SDK knows")


def _children(b: Block) -> list[list[Block]]:
    """The lists of blocks inside a block: a stack's children, each tab's."""
    if b.which("family") != "layout":
        return []
    if b.layout.which("kind") == "stack":
        return [b.layout.stack.children]
    if b.layout.which("kind") == "tabs":
        return [t.children for t in b.layout.tabs.tabs]
    return []


def _walk(b: Block) -> Iterator[Block]:
    yield b
    for kids in _children(b):
        for k in kids:
            yield from _walk(k)


def _walk_all(blocks: list[Block]) -> Iterator[Block]:
    for b in blocks:
        yield from _walk(b)


def _find(blocks: list[Block], name: str | None) -> tuple[list[Block], int] | None:
    """(the list it's in, its place) for the block with that name, anywhere; None if there's none."""
    for i, b in enumerate(blocks):
        if b.name == name:
            return blocks, i
        for kids in _children(b):
            got = _find(kids, name)
            if got:
                return got
    return None


def _parent_list(c: PaneContent, parent: str | None) -> list[Block]:
    if parent is None:
        return c.blocks
    for b in _walk_all(c.blocks):
        if b.which("family") != "layout":
            continue
        if b.layout.which("kind") == "stack" and b.name == parent:
            return b.layout.stack.children
        if b.layout.which("kind") == "tabs":
            for t in b.layout.tabs.tabs:
                if t.id == parent:
                    return t.children
    raise ValueError(f"no stack or tab {parent!r}")


def _place(c: PaneContent, where, b: Block) -> None:
    siblings = _parent_list(c, where.parent)
    at = 0
    if where.after is not None:
        names = [x.name for x in siblings]
        if where.after not in names:
            raise ValueError(f"no block {where.after!r} there to follow")
        at = names.index(where.after) + 1
    siblings.insert(at, b)


class _TableRows:
    """A table's rows as one list of PaneEdit.Rows: its cells and their ids side by side."""

    def __init__(self, chart: types.Chart):
        if chart.data is None:
            chart.data = types.Chart.Data()
        self.data = chart.data

    def __len__(self) -> int:
        return len(self.data.rows)

    def __getitem__(self, i: int) -> PaneEdit.Row:
        return PaneEdit.Row(id=self.data.row_ids[i] if i < len(self.data.row_ids) else "", cells=self.data.rows[i])

    def __delitem__(self, i: int) -> None:
        del self.data.rows[i]
        if i < len(self.data.row_ids):
            del self.data.row_ids[i]

    def put(self, row: PaneEdit.Row) -> None:
        ids = list(self.data.row_ids)
        cells = list(row.cells or [])
        if row.id in ids:
            i = ids.index(row.id)
            if i >= len(self.data.rows):                                    # more ids than rows
                raise ValueError("a table whose rows have no ids")
            self.data.rows[i] = cells
        else:
            if len(ids) != len(self.data.rows):
                raise ValueError("a table whose rows have no ids")
            self.data.rows.append(cells)
            self.data.row_ids.append(row.id)


def _items_of(c: PaneContent, name: str | None):
    """(the block's items, their kind in PaneEdit.Item) for the named block, or the board's with no name."""
    if name is None:
        if c.board is None:
            raise ValueError("no board")
        items = c.board.get("items")
        if not isinstance(items, list):
            raise ValueError("a board with no items")
        return items, "board"
    at = _find(c.blocks, name)
    if at is None:
        raise ValueError(f"no block {name!r}")
    siblings, i = at
    b = siblings[i]
    family = b.which("family")
    if family == "list":
        return b.list.items, "list"
    if family == "chart" and b.chart.type == types.Chart.Type.TYPE_TABLE:
        return _TableRows(b.chart), "row"
    if family == "view" and b.view.which("kind") == "waterfall":
        return b.view.waterfall.spans, "span"
    if family == "view" and b.view.which("kind") == "traces":
        return b.view.traces.items, "trace"
    raise ValueError(f"{name!r} has no items")


def _item_id(item, of: str) -> str:
    if of == "board":
        v = item.get("id") if isinstance(item, dict) else None
        return v if isinstance(v, str) else ""
    return item.id


def _index(items, of: str, iid: str) -> int | None:
    for i in range(len(items)):
        if _item_id(items[i], of) == iid:
            return i
    return None


def _put(items, of: str, item) -> None:
    iid = _item_id(item, of)
    if not iid:
        raise ValueError("an item with no id")
    if of == "row":
        items.put(item)
        return
    i = _index(items, of, iid)
    if i is None:
        items.append(item)
    else:
        items[i] = item


def _keep_items(old: Block, new: Block) -> None:
    """`new` with `old`'s items, for a replace that keeps them."""
    family = new.which("family")
    if old.which("family") != family:
        raise ValueError(f"{new.name!r} would keep its items as another family")
    if family == "list":
        new.list.items = copy.deepcopy(old.list.items)
    elif family == "chart":
        was = old.chart.data or types.Chart.Data()
        if new.chart.data is None:
            new.chart.data = types.Chart.Data()
        new.chart.data.rows = copy.deepcopy(was.rows)
        new.chart.data.row_ids = list(was.row_ids)
    elif family == "view" and new.view.which("kind") == old.view.which("kind") == "waterfall":
        new.view.waterfall.spans = copy.deepcopy(old.view.waterfall.spans)
    elif family == "view" and new.view.which("kind") == old.view.which("kind") == "traces":
        new.view.traces.items = copy.deepcopy(old.view.traces.items)
    else:
        raise ValueError(f"{new.name!r} has no items to keep")


# ------------------------------------------------------------ what changed, as edits

def edits_between(old: PaneContent, new: PaneContent) -> list[PaneEdit] | None:
    """Edits that turn `old` into `new`, sending only what changed: a block by its name (inserted, moved,
    removed or replaced), and a block whose items alone changed as its items (put by id, removed by id),
    with its own fields as a replace that keeps them. None when it's simpler to send all of it: blocks with
    no name, a board's own fields, items that changed order, or more than EDITS_MAX edits. Checked by
    applying them: what they make is `new` exactly, or it's None."""
    if (old.board is None) != (new.board is None):
        return None
    try:
        edits = _board_edits(old.board, new.board) if new.board is not None else _block_edits(old, new)
    except ValueError:
        return None
    if edits is None or len(edits) > EDITS_MAX:
        return None
    try:
        made = apply_edits(old, edits)
    except ValueError:
        return None
    return edits if made == new else None


def _board_edits(old: dict, new: dict) -> list[PaneEdit] | None:
    if {k: v for k, v in old.items() if k != "items"} != {k: v for k, v in new.items() if k != "items"}:
        return None
    was = {it["id"]: it for it in old.get("items") or [] if isinstance(it, dict) and isinstance(it.get("id"), str)}
    now = [it for it in new.get("items") or [] if isinstance(it, dict) and isinstance(it.get("id"), str)]
    edits = []
    ids = {it["id"] for it in now}
    gone = [iid for iid in was if iid not in ids]
    if gone:
        edits.append(PaneEdit(remove_items=PaneEdit.ItemIds(ids=gone)))
    put = [PaneEdit.Item(board=copy.deepcopy(it)) for it in now if was.get(it["id"]) != it]
    if put:
        edits.append(PaneEdit(put_items=PaneEdit.Items(items=put)))
    return edits


def _block_edits(old: PaneContent, new: PaneContent) -> list[PaneEdit] | None:
    names = [b.name for b in _walk_all(new.blocks)]
    if not all(names) or not all(b.name for b in _walk_all(old.blocks)) or len(set(names)) != len(names):
        return None                                  # a block with no name can't be said
    cur = copy.deepcopy(old)
    edits: list[PaneEdit] = []

    def do(e: PaneEdit) -> None:
        _edit(cur, e)                                # ValueError: send all of it
        edits.append(e)

    keep = set(names)

    def removed(blocks):
        for b in blocks:
            if b.name not in keep:
                yield b
            else:
                for kids in _children(b):
                    yield from removed(kids)
    for b in list(removed(old.blocks)):
        do(PaneEdit(remove=b.name))
    _level(cur, new.blocks, None, do)
    return edits


def _where(c: PaneContent, name: str) -> tuple[str | None, str | None]:
    """(its stack's name or its tab's id, None at the top; the block before it there, None if it's first)."""
    def look(blocks, parent):
        for i, b in enumerate(blocks):
            if b.name == name:
                return parent, blocks[i - 1].name if i else None
            if b.which("family") == "layout" and b.layout.which("kind") == "stack":
                got = look(b.layout.stack.children, b.name)
            elif b.which("family") == "layout" and b.layout.which("kind") == "tabs":
                got = next((g for t in b.layout.tabs.tabs if (g := look(t.children, t.id))), None)
            else:
                got = None
            if got:
                return got
        return None
    return look(c.blocks, None) or (None, None)


def _level(cur: PaneContent, blocks: list[Block], parent: str | None, do) -> None:
    prev = None
    for b in blocks:
        if _find(cur.blocks, b.name) is None:
            do(PaneEdit(insert=PaneEdit.Insert(block=copy.deepcopy(b), parent=parent, after=prev)))
        else:
            if _where(cur, b.name) != (parent, prev):
                do(PaneEdit(move=PaneEdit.Move(block=b.name, parent=parent, after=prev)))
            _same(cur, b, do)
        prev = b.name


def _items_view(b: Block) -> tuple[str, list] | None:
    """(the kind of its items, them as PaneEdit.Item's members) for a block that has items."""
    family = b.which("family")
    if family == "list":
        return "list", list(b.list.items)
    if family == "chart" and b.chart.type == types.Chart.Type.TYPE_TABLE:
        data = b.chart.data or types.Chart.Data()
        if len(data.row_ids) != len(data.rows):
            return None
        return "row", [PaneEdit.Row(id=i, cells=r) for i, r in zip(data.row_ids, data.rows)]
    if family == "view" and b.view.which("kind") == "waterfall":
        return "span", list(b.view.waterfall.spans)
    if family == "view" and b.view.which("kind") == "traces":
        return "trace", list(b.view.traces.items)
    return None


def _without_items(b: Block) -> Block:
    """The block's own fields: its items left out (shallow; for comparing and for a replace that keeps them)."""
    r = dataclasses.replace
    family = b.which("family")
    if family == "list":
        return r(b, list=r(b.list, items=[]))
    if family == "chart":
        data = b.chart.data or types.Chart.Data()
        return r(b, chart=r(b.chart, data=r(data, rows=[], row_ids=[])))
    if family == "view" and b.view.which("kind") == "waterfall":
        return r(b, view=r(b.view, waterfall=r(b.view.waterfall, spans=[])))
    if family == "view" and b.view.which("kind") == "traces":
        return r(b, view=r(b.view, traces=r(b.view.traces, items=[])))
    return b


def _same(cur: PaneContent, b: Block, do) -> None:
    """Edits for one block that's in the pane already, by its name: nothing if it's the same."""
    siblings, i = _find(cur.blocks, b.name)
    c = siblings[i]
    if c == b:
        return
    family = b.which("family")
    if family == "layout" and c.which("family") == "layout" and b.layout.which("kind") == c.layout.which("kind"):
        kind = b.layout.which("kind")
        r = dataclasses.replace
        if kind == "stack":
            if r(b, layout=r(b.layout, stack=r(b.layout.stack, children=[]))) == \
                    r(c, layout=r(c.layout, stack=r(c.layout.stack, children=[]))):
                _level(cur, b.layout.stack.children, b.name, do)
                return
        elif kind == "tabs":
            def bare(x):
                tabs = [r(t, children=[]) for t in x.layout.tabs.tabs]
                return r(x, layout=r(x.layout, tabs=r(x.layout.tabs, tabs=tabs)))
            if bare(b) == bare(c):
                for t in b.layout.tabs.tabs:
                    _level(cur, t.children, t.id, do)
                return
    view_b, view_c = _items_view(b), _items_view(c)
    if view_b and view_c and view_b[0] == view_c[0] and c.which("family") == family:
        of, new_items = view_b
        old_items = view_c[1]
        old_by_id = {x.id: x for x in old_items}
        new_ids = [x.id for x in new_items]
        if all(new_ids) and len(set(new_ids)) == len(new_ids) and len(old_by_id) == len(old_items):
            gone = [x.id for x in old_items if x.id not in set(new_ids)]
            kept = [x.id for x in old_items if x.id in set(new_ids)]
            if kept + [i for i in new_ids if i not in old_by_id] == new_ids:     # new ones only at the end
                own = _without_items(b)
                if own != _without_items(c):
                    do(PaneEdit(replace=PaneEdit.Replace(block=copy.deepcopy(own), keep_items=True)))
                if gone:
                    do(PaneEdit(remove_items=PaneEdit.ItemIds(block=b.name, ids=gone)))
                put = [x for x in new_items if old_by_id.get(x.id) != x]
                if put:
                    do(PaneEdit(put_items=PaneEdit.Items(block=b.name, items=[
                        PaneEdit.Item(**{of: copy.deepcopy(x)}) for x in put])))
                return
    do(PaneEdit(replace=PaneEdit.Replace(block=copy.deepcopy(b))))


def _content(blocks, board) -> PaneContent:
    """A pane's whole content, as set and show take it: a list of Blocks (or a PaneContent), or a board."""
    if (blocks is None) == (board is None):
        raise ValueError("a pane's content is its blocks or a board")
    if isinstance(blocks, PaneContent):
        return copy.deepcopy(blocks)
    if board is not None:
        if not isinstance(board, dict):
            raise TypeError(f"a board is a dict, not {type(board).__name__}")
        return PaneContent(board=copy.deepcopy(board))
    blocks = list(blocks)
    for b in blocks:
        if not isinstance(b, Block):
            raise TypeError(f"a pane's blocks are Blocks (pointman_extension_types), not {type(b).__name__}")
    return PaneContent(blocks=copy.deepcopy(blocks))


class Pane:
    """One open pane: what opened it (`request`, a PaneOpenRequest), and the line to the person's apps
    showing it. Given to the extension's @ext.pane handler, which returns its first content; set, show
    and edit change it after."""

    def __init__(self, ext: Extension, request: types.PaneOpenRequest):
        self._ext = ext
        self.request = request
        self.id = request.pane.id if request.pane else ""
        self.open = request.open                                  # which of the manifest's [[panes]]
        self.target: dict = request.target or {}                  # what to show: {"url": …}, {"item": "MB-286"}
        self.context = request.context or types.PaneContext()     # what the person is looking at
        self.viewer = request.viewer or types.PaneViewer()        # who it's for
        self.closed: str | None = None                            # why it closed, once it has
        self._input: Callable[[types.PaneInput], Any] | None = None
        self._on_context: list[Callable[[types.PaneContext], Any]] = []
        self._on_close: list[Callable[[str], Any]] = []
        self._q: queue.Queue = queue.Queue()
        self._lock = threading.Lock()
        self._held: list[dict] | None = []                        # what it sent before its open was answered
        self._last: PaneContent | None = None                     # what the apps have, for show and edit
        self._shown = threading.Lock()

    @property
    def content(self) -> PaneContent | None:
        """What the apps have now (a copy): None for a page, video or call pane."""
        with self._shown:
            return copy.deepcopy(self._last)

    def set(self, blocks: list[Block] | PaneContent | None = None, *, board: dict | None = None) -> None:
        """All of its content: Blocks for a `blocks` pane, or a `board`."""
        content = _content(blocks, board)
        with self._shown:
            self._send(types.PaneSetRequest(content=content))
            self._last = copy.deepcopy(content)

    def show(self, blocks: list[Block] | PaneContent | None = None, *, board: dict | None = None) -> None:
        """All of its content as it is now: only what changed since the last goes out, as edits
        (edits_between), or all of it when that's simpler. Nothing when nothing did."""
        new = _content(blocks, board)
        with self._shown:
            last = self._last
            if last is not None and last == new:
                return
            edits = None if last is None else edits_between(last, new)
            if edits is None:
                self._send(types.PaneSetRequest(content=new))
            elif edits:
                self._send(types.PaneEditRequest(edits=edits))
            self._last = new

    def edit(self, edits: list[PaneEdit]) -> None:
        """Changes by hand (PaneEdits), applied in order, all or none: ValueError saying why if one can't
        apply, as the node would drop them, and nothing is sent."""
        edits = list(edits)
        if not edits:
            return
        with self._shown:
            if self._last is None:
                raise ValueError("this pane has no blocks or board to edit")
            made = apply_edits(self._last, edits)
            for at in range(0, len(edits), EDITS_MAX):
                self._send(types.PaneEditRequest(edits=edits[at:at + EDITS_MAX]))
            self._last = made

    def set_title(self, title: str) -> None:
        self._send(types.PaneTitleRequest(title=title))

    def message(self, data: Any) -> None:
        """Data (any JSON, at most 900 KiB) for a `page` pane's page, which gets it as
        `window.addEventListener("pointman", e => e.detail)`. The node drops one for any other pane."""
        self._send(types.PaneMessageRequest(data=copy.deepcopy(data)))

    def send(self, message: Message) -> None:
        """Any of the pane notifications the node takes (a video's PaneFrameRequest, a call's
        PaneAudioRequest), with this pane's id; held until its open is answered."""
        self._send(message)

    def close(self, reason: str = "closed") -> None:
        """Close it from the extension's side: what it showed is gone, say."""
        if self._ext._drop_pane(self, reason):
            self._ext.notify(types.PaneClosedRequest(pane=types.PaneRef(id=self.id), reason=reason))

    def on_input(self, fn: Callable[[types.PaneInput], Any]):
        """fn(event) for each tap, submit, select, scroll_end, resize or board gesture: a PaneInput, its
        `kind` and its `fields` ({block, value} or {item, to}). Change the pane to answer it; raise Refused
        to turn it down. A pane with no handler refuses every input."""
        self._input = fn
        return fn

    def on_context(self, fn: Callable[[types.PaneContext], Any]):
        """fn(context) when what the person is looking at changes."""
        self._on_context.append(fn)
        return fn

    def on_close(self, fn: Callable[[str], Any]):
        """fn(reason) once it's closed, by either side: stop what feeds it."""
        self._on_close.append(fn)
        return fn

    def _send(self, message: Message) -> None:
        if getattr(message, "pane", None) is None:
            message.pane = types.PaneRef(id=self.id)
        msg = self._ext._notification(message)
        with self._lock:
            if self.closed is not None:
                return
            if self._held is not None:
                self._held.append(msg)
                return
            self._ext._send(msg)


class Extension:
    def __init__(self, manifest: str | Path | None = None):
        root = Path(manifest) if manifest else Path(sys.modules["__main__"].__file__).resolve().parents[1]
        if root.is_dir():
            root = root / "extension.toml"
        self.manifest = tomllib.loads(root.read_text(encoding="utf-8"))
        self.id = self.manifest["extension"]["id"]
        self.lanes = {c["kind"]: c.get("lane") for c in self.manifest.get("commands", [])}
        self.pane_formats = {p["id"]: p.get("format") for p in self.manifest.get("panes", [])}
        self.settings: dict = {}
        self.node: dict = {}                          # what initialize said, plainly: node, machine, work_dir, …
        self.initialize: types.InitializeRequest | None = None
        self._handlers: dict[str, Callable[[Job], Any]] = {}
        self._methods: dict[str, Callable[[Any], Any]] = {}
        self._on_start: list[Callable[[], None]] = []
        self._periodic: dict[str, list[list]] = {}     # lane -> [[interval, fn, next_due], ...]
        self._lane_q: dict[str, queue.Queue] = {}
        self._jobs: dict[str, Job] = {}
        self._events: dict[str, str] = {}
        self._out = threading.Lock()
        self._stop = threading.Event()
        self._calls = itertools.count(1)
        self._answers: dict[str, list] = {}       # our request id -> [Event, result, error]
        self._streams: dict[str, queue.SimpleQueue] = {}    # a notification stream's key -> its queue
        self._streams_lock = threading.Lock()
        self._openers: dict[str, Callable[[Pane], Any]] = {}
        self._panes: dict[str, Pane] = {}
        self._panes_lock = threading.Lock()
        self._closed: dict[str, None] = {}    # ids of panes it opened and has closed, newest last (CLOSED_KEPT)

    # ------------------------------------------------------------ declaring

    def command(self, kind: str):
        if kind not in self.lanes:
            raise ValueError(f"{kind} isn't a command in extension.toml")

        def register(fn):
            self._handlers[kind] = fn
            return fn
        return register

    def method(self, name: str):
        """Answer one of the node's requests beyond commands (an `mcp` extension's `mcp.call_tool`), or
        take its notifications (`agents.text`, `pane.mic`). A protocol method's handler gets its request
        message and returns its response message (None: the empty one); one of the extension's own is
        free-form, a dict each way. A request runs on a thread of its own, so a slow one never holds up the
        rest. Notifications run in order within their stream (`stream_key`): one stream's slow handler
        holds up only that stream. An open pane's run on the pane's thread, in order with its inputs,
        context and close."""
        def register(fn):
            self._methods[name] = fn
            return fn
        return register

    def pane(self, open_id: str):
        """Open one of the manifest's [[panes]]: fn(pane) returns its first content, a PaneOpenResponse
        (its title, and its content, page, video or call), or for a blocks pane just its Blocks (or a
        PaneContent). The format comes from the manifest. An error is the node's answer, and the pane
        doesn't open."""
        if open_id not in self.pane_formats:
            raise ValueError(f"{open_id} isn't a pane in extension.toml")

        def register(fn):
            self._openers[open_id] = fn
            return fn
        return register

    def panes(self, open_id: str | None = None) -> list[Pane]:
        """The panes open now (only one [[panes]] id's, if given), once their open is answered: for a
        task that keeps them current."""
        with self._panes_lock:
            panes = [p for p in self._panes.values() if open_id is None or p.open == open_id]
        return [p for p in panes if p._held is None and p.closed is None]

    def on_start(self, fn):
        """Called once, after the node has said hello and given the settings. A change to them starts
        the extension again, with the new ones."""
        self._on_start.append(fn)
        return fn

    def every(self, seconds: float, fn: Callable[[], None], *, lane: str) -> None:
        """Run `fn` every so often on a lane's thread, between its commands."""
        self._periodic.setdefault(lane, []).append([seconds, fn, 0.0])

    # ------------------------------------------------------------ talking to the node

    def _send(self, obj: dict) -> None:
        line = json.dumps(obj, separators=(",", ":"), default=str)   # a Path in a result: its text, as before
        with self._out:
            sys.stdout.write(line + "\n")
            sys.stdout.flush()

    @staticmethod
    def _method_of(message: Message) -> types.Method:
        name = METHOD_OF.get(type(message))
        if name is None:
            raise TypeError(f"{type(message).__name__} isn't a method's params (pointman_extension_types.METHODS)")
        return METHODS[name]

    def _notification(self, message: Message) -> dict:
        m = self._method_of(message)
        if m.answers != "node" or m.result is not None:
            raise TypeError(f"{m.name} isn't a notification to the node: ask it with request()")
        return {"jsonrpc": "2.0", "method": m.name, "params": message.to_json()}

    def notify(self, message: Message) -> None:
        """Tell the node something, with no answer: ProgressRequest, EventRequest, PaneFrameRequest…"""
        self._send(self._notification(message))

    def event(self, name: str, data: dict) -> None:
        """Report status. Sent only when it changed since the last time."""
        if not name.startswith(f"{self.id}."):
            raise ValueError(f"event {name} must start with {self.id}.")
        key = json.dumps(data, sort_keys=True, default=str)
        if self._events.get(name) == key:
            return
        self._events[name] = key
        self.notify(types.EventRequest(name=name, data=data))

    def secret(self, name: str, timeout: float = 30) -> str:
        """A vault secret this extension may use (one of permissions.secrets), by its name, opened by the
        node when it's needed. Never kept in settings or on disk."""
        return self.request(types.SecretGetRequest(secret=types.SecretRef(name=name)), timeout).value

    def oauth_shared_client(self, provider: str, timeout: float = 30) -> types.OauthSharedClientResponse:
        """Core's shared OAuth client for a provider a sign-in form of the manifest names as its `shared_client`
        (MB-841): `shared`, its `client_id`, and the `redirect_uri` its sign-ins come back to (the one
        `credentials.sign_in` gives too). `shared` False: this core has none (a self-hosted core), so the
        extension uses its own client."""
        return self.request(types.OauthSharedClientRequest(provider=provider), timeout)

    def oauth_token(self, provider: str, *, code: str | None = None, verifier: str | None = None,
                    redirect_uri: str | None = None, refresh_token: str | None = None,
                    timeout: float = 30) -> types.OauthTokenResponse:
        """A sign-in's code exchanged (with its PKCE verifier and the redirect_uri it was sent to), or a refresh
        token refreshed, with the provider's shared client, through core, which never holds its secret: the
        provider's own answer (access_token, expires_in, …). HostError when core refuses, with core's `code`:
        `invalid_grant` means sign in again, `upstream` try later. Never log what goes in or comes back."""
        if (code is None) == (refresh_token is None):
            raise ValueError("oauth_token takes a code (with its verifier and redirect_uri) or a refresh_token")
        if code is not None:
            grant = types.OauthCodeGrant(code=code, verifier=verifier or "", redirect_uri=redirect_uri or "")
            return self.request(types.OauthTokenRequest(provider=provider, code=grant), timeout)
        return self.request(types.OauthTokenRequest(provider=provider, refresh_token=refresh_token), timeout)

    def request(self, message: Message, timeout: float = 30) -> Message:
        """Ask the node something: a request message (types.OauthLoadRequest(person=…)), answered with its
        response message. HostError (a RuntimeError) with the node's reason, and core's code if it gave one, if
        it says no."""
        if not isinstance(message, Message):
            raise TypeError("request takes a request message (pointman_extension_types), as "
                            "ext.request(types.FilesPublishRequest(body=…)); a method's name and a dict are gone")
        m = self._method_of(message)
        if m.answers != "node" or m.result is None:
            raise TypeError(f"{m.name} isn't a request to the node" + (": notify() it" if m.answers == "node" else ""))
        return m.result.from_json(self._call(m.name, message.to_json(), timeout))

    def _call(self, method: str, params: dict, timeout: float) -> dict:
        rid = f"x{next(self._calls)}"
        slot = self._answers[rid] = [threading.Event(), None, None]
        try:
            self._send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
            if not slot[0].wait(timeout):
                raise RuntimeError(f"the node didn't answer {method}")
        finally:
            self._answers.pop(rid, None)
        if slot[2] is not None:
            error = slot[2]
            data = error.get("data") if isinstance(error.get("data"), dict) else {}
            code = data.get("code") if isinstance(data.get("code"), str) and data.get("code") else None
            raise HostError(str(error.get("message") or f"the node turned {method} down"), code)
        return slot[1] or {}

    def allowed(self, path: str | Path) -> Path:
        """A path a command was given, resolved, if it's inside a folder the node allows (its roots,
        or this extension's work, state and settings folders); otherwise PermissionError. The node
        decides the roots: the machine's dailies and its agents' project folders."""
        p = Path(path).expanduser().resolve()
        roots = [*(self.node.get("roots") or []), self.node.get("work_dir"), self.node.get("state_dir"),
                 self.node.get("config_dir")]
        for r in roots:
            if r and (p == Path(r).resolve() or Path(r).resolve() in p.parents):
                return p
        raise PermissionError(f"{path} is outside the folders this node lets extensions use")

    @property
    def config_dir(self) -> Path | None:
        """This extension's settings folder on the machine (`~/.config/pointman/extensions/<id>`): the
        node keeps its config.toml there, and the extension may keep its own files beside it."""
        d = self.node.get("config_dir")
        return Path(d) if d else None

    def log(self, *args) -> None:
        print(*args, file=sys.stderr, flush=True)

    # ------------------------------------------------------------ running commands

    def _lane(self, lane: str) -> queue.Queue:
        q = self._lane_q.get(lane)
        if q is None:
            q = self._lane_q[lane] = queue.Queue()
            threading.Thread(target=self._lane_loop, args=(lane, q), name=f"lane-{lane}", daemon=True).start()
        return q

    def _lane_loop(self, lane: str, q: queue.Queue) -> None:
        tasks = self._periodic.get(lane, [])
        while not self._stop.is_set():
            now = time.monotonic()
            for task in tasks:
                if now >= task[2]:
                    task[2] = now + task[0]
                    try:
                        task[1]()
                    except Exception:  # noqa: BLE001 - a status check mustn't stop the lane
                        self.log(traceback.format_exc())
            due = min((t[2] for t in tasks), default=now + 1) - time.monotonic()
            try:
                job = q.get(timeout=max(0.05, min(due, 1.0)))
            except queue.Empty:
                continue
            self._execute(job)

    def _execute(self, job: Job) -> None:
        ref = job._ref()
        try:
            if job.cancelled:
                raise Cancelled("cancelled")
            result = self._handlers[job.kind](job)
            self.notify(types.DoneRequest(command=ref, result=result))
        except Cancelled:
            self.notify(types.FailedRequest(command=ref, error="cancelled", cancelled=True))
        except Retry as e:
            self.notify(types.FailedRequest(command=ref, error=str(e) or "try again later", retry=True,
                                            code=_code(e)))
        except Exception as e:  # noqa: BLE001
            self.log(traceback.format_exc())
            self.notify(types.FailedRequest(command=ref, error=(str(e) or type(e).__name__)[:2000], code=_code(e)))
        finally:
            self._jobs.pop(job.id, None)

    # ------------------------------------------------------------ requests from the node

    def _initialize(self, p: dict) -> dict:
        req = self.initialize = types.InitializeRequest.from_json(p)
        self.node = {"protocol": int(req.protocol), "node": req.node, "machine": req.machine.name if req.machine
                     else "", "work_dir": req.work_dir, "state_dir": req.state_dir, "config_dir": req.config_dir,
                     "roots": list(req.roots)}
        self.settings = self._with_defaults(req.settings or {})
        for lane in {*self._periodic}:
            self._lane(lane)
        threading.Thread(target=self._started, daemon=True).start()
        return types.InitializeResponse(protocol=PROTOCOL, id=self.id,
                                        version=self.manifest["extension"]["version"]).to_json()

    def _started(self) -> None:
        for fn in self._on_start:
            try:
                fn()
            except Exception:  # noqa: BLE001
                self.log(traceback.format_exc())

    def _with_defaults(self, given: dict) -> dict:
        props = (self.manifest.get("settings") or {}).get("properties") or {}
        out = {k: v["default"] for k, v in props.items() if "default" in v}
        out.update(given)
        return out

    def _start(self, p: dict) -> dict:
        req = types.CommandStartRequest.from_json(p)
        if req.kind not in self._handlers:
            raise ValueError(f"{req.kind} isn't a command of {self.id}")
        cid = req.command.id if req.command else ""
        if not cid:
            raise ValueError("command.start has no command")
        if cid in self._jobs:
            return types.CommandStartResponse(already=True).to_json()
        work = Path(req.work or self.node.get("work_dir") or ".")
        work.mkdir(parents=True, exist_ok=True)
        job = self._jobs[cid] = Job(self, req, work)
        lane = self.lanes.get(req.kind)
        if lane:
            self._lane(lane).put(job)
        else:
            threading.Thread(target=self._execute, args=(job,), name=f"cmd-{cid}", daemon=True).start()
        return types.CommandStartResponse().to_json()

    def _cancel(self, p: dict) -> dict:
        req = types.CommandCancelRequest.from_json(p)
        job = self._jobs.get(req.command.id if req.command else "")
        if job:
            job._cancel.set()
        return types.CommandCancelResponse(found=job is not None).to_json()

    def _handle(self, method: str, fn: Callable[[Any], Any], params: dict) -> Any:
        """One of its @ext.methods: a protocol method's typed both ways, its own free-form."""
        m = METHODS.get(method)
        if m is None or m.answers != "extension":
            result = fn(params)
            return {} if result is None else result
        result = fn(m.params.from_json(params))
        if m.result is None:
            return None
        if result is None:
            result = m.result()
        if not isinstance(result, m.result):
            raise TypeError(f"{method} answers a {m.result.__name__}, not {type(result).__name__}")
        return result.to_json()

    def _answer(self, method: str, fn: Callable[[Any], Any], params: dict, rid) -> None:
        try:
            result = self._handle(method, fn, params)
            if rid is not None:
                self._send({"jsonrpc": "2.0", "id": rid, "result": result if result is not None else {}})
        except Exception as e:  # noqa: BLE001
            if not isinstance(e, Refused):
                self.log(f"{method}: " + traceback.format_exc())
            self._reply_error(rid, str(e) or type(e).__name__)

    def _notified(self, method: str, fn: Callable[[Any], Any], params: Any) -> None:
        """A notification goes on its stream's queue, in the order it came; a stream with none waiting
        gets a thread, which stops once it has had nothing for STREAM_IDLE."""
        key = stream_key(method, params)
        if key.startswith("pane:"):
            pid = key[len("pane:"):]
            with self._panes_lock:
                pane, closed = self._panes.get(pid), pid in self._closed
            if pane is not None:        # an open pane's: in order with its inputs, context and close
                pane._q.put(("notify", (method, fn, params), None))
                return
            if closed:                  # one it opened and has closed: a late frame has nowhere to go
                return
        with self._streams_lock:
            q = self._streams.get(key)
            if q is None:
                q = self._streams[key] = queue.SimpleQueue()
                threading.Thread(target=self._stream, args=(key, q), name=f"stream-{key}", daemon=True).start()
            q.put((method, fn, params))

    def _stream(self, key: str, q: queue.SimpleQueue) -> None:
        while True:
            try:
                method, fn, params = q.get(timeout=STREAM_IDLE)
            except queue.Empty:
                with self._streams_lock:
                    if q.empty():       # nothing came while it waited: the next one starts a thread again
                        if self._streams.get(key) is q:
                            del self._streams[key]
                        return
                continue
            try:
                self._handle(method, fn, params)
            except Exception:  # noqa: BLE001 - one bad notification mustn't stop its stream
                self.log(f"{method}: " + traceback.format_exc())

    # ------------------------------------------------------------ panes

    def _pane_message(self, method: str, p: dict, rid) -> None:
        try:
            req = METHODS[method].params.from_json(p)
        except ValueError as e:
            self._reply_error(rid, str(e))
            return
        pid = req.pane.id if req.pane else ""
        if method == "pane.open":
            opener = self._openers.get(req.open)
            with self._panes_lock:
                if opener is None:
                    why = f"{req.open} isn't a pane of {self.id}"
                elif not pid or pid in self._panes:
                    why = f"pane {pid!r} is already open" if pid else "pane.open has no pane"
                else:
                    why = None
                    pane = self._panes[pid] = Pane(self, req)
            if why:
                self._reply_error(rid, why)
                return
            threading.Thread(target=self._pane_loop, args=(pane, opener, rid), name=f"pane-{pid}",
                             daemon=True).start()
            return
        with self._panes_lock:
            pane = self._panes.get(pid)
        if pane is None:
            self._reply_error(rid, f"no pane {pid} is open")
        elif method == "pane.close":
            self._drop_pane(pane, req.reason or "closed")
        elif method == "pane.context":
            pane._q.put(("context", req.context or types.PaneContext(), rid))
        else:
            pane._q.put(("input", req.event or types.PaneInput(), rid))

    def _pane_loop(self, pane: Pane, opener: Callable[[Pane], Any], rid) -> None:
        try:
            answer = self._opened(pane, opener(pane))
        except Exception as e:  # noqa: BLE001 - the node's answer says why it didn't open
            self.log(traceback.format_exc())
            self._drop_pane(pane, "failed")
            self._reply_error(rid, str(e) or type(e).__name__)
            return
        with pane._shown:                    # what the apps have now, unless it showed more while opening
            if pane._last is None and answer.content is not None:
                pane._last = copy.deepcopy(answer.content)
        with pane._lock:                     # the answer first, then what it sent while opening
            self._send({"jsonrpc": "2.0", "id": rid, "result": answer.to_json()})
            held, pane._held = pane._held or [], None
            for msg in held:
                self._send(msg)
        while True:
            kind, value, rid = pane._q.get()
            if kind == "close":
                for fn in pane._on_close:
                    self._guarded(fn, value)
                return
            if kind == "context":
                pane.context = value
                for fn in pane._on_context:
                    self._guarded(fn, value)
                continue
            if kind == "notify":            # a notification carrying this pane (a call's pane.mic): no answer
                method, fn, params = value
                try:
                    self._handle(method, fn, params)
                except Exception:  # noqa: BLE001 - one bad notification mustn't stop the pane
                    self.log(f"{method}: " + traceback.format_exc())
                continue
            try:
                if pane._input is None:
                    raise Refused("this pane takes no input")
                pane._input(value)
                result = {"jsonrpc": "2.0", "id": rid, "result": types.PaneInputResponse().to_json()}
            except Refused as e:
                result = {"jsonrpc": "2.0", "id": rid, "error": {"code": -32000, "message": str(e) or "refused"}}
            except Exception as e:  # noqa: BLE001 - an input that broke is refused, with why
                self.log(traceback.format_exc())
                result = {"jsonrpc": "2.0", "id": rid, "error": {"code": -32000, "message": str(e) or type(e).__name__}}
            if rid is not None:
                self._send(result)

    def _opened(self, pane: Pane, answer: Any) -> types.PaneOpenResponse:
        if isinstance(answer, list):
            answer = PaneContent(blocks=answer)
        if isinstance(answer, PaneContent):
            answer = types.PaneOpenResponse(content=answer)
        if not isinstance(answer, types.PaneOpenResponse):
            raise TypeError(f"the {pane.open} pane's handler returns a PaneOpenResponse (or its Blocks), "
                            f"not {type(answer).__name__}")
        name = self.pane_formats.get(pane.open)
        fmt = FORMATS.get(name)
        if fmt is None:
            raise ValueError(f"the {pane.open} pane has no format (blocks, board, page, video or call) in "
                             "extension.toml")
        if not answer.format:
            answer.format = fmt
        need = {FORMATS["blocks"]: "content", FORMATS["board"]: "content", FORMATS["page"]: "page",
                FORMATS["video"]: "video", FORMATS["call"]: "call"}.get(answer.format)
        if need is not None and answer.which("first") != need:
            raise TypeError(f"a {name} pane opens with its {need}")
        if answer.content is not None:
            if answer.format == FORMATS["board"] and answer.content.board is None:
                raise TypeError("a board pane opens with its board")
            if answer.format == FORMATS["blocks"] and answer.content.board is not None:
                raise TypeError("a blocks pane opens with its blocks, not a board")
            answer.content = _content(answer.content, None)
        return answer

    def _drop_pane(self, pane: Pane, reason: str) -> bool:
        """It's closed: no more sending, and its on_close handlers run after what's queued. False if
        it already was."""
        with pane._lock:
            if pane.closed is not None:
                return False
            pane.closed = reason
        with self._panes_lock:
            if self._panes.get(pane.id) is pane:
                del self._panes[pane.id]
            self._closed[pane.id] = None
            while len(self._closed) > CLOSED_KEPT:
                del self._closed[next(iter(self._closed))]
        pane._q.put(("close", reason, None))
        return True

    def _guarded(self, fn: Callable, *args) -> None:
        try:
            fn(*args)
        except Exception:  # noqa: BLE001 - one handler mustn't stop the pane
            self.log(traceback.format_exc())

    def _reply_error(self, rid, message: str) -> None:
        if rid is not None:
            self._send({"jsonrpc": "2.0", "id": rid, "error": {"code": -32000, "message": message}})

    def run(self) -> None:
        """Answer the node until it says shutdown or closes stdin."""
        methods = {"initialize": self._initialize, "command.start": self._start, "command.cancel": self._cancel,
                   "shutdown": lambda p: types.ShutdownResponse().to_json()}
        for line in sys.stdin:
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                self.log(f"not JSON: {line[:200]}")
                continue
            method, rid = msg.get("method"), msg.get("id")
            params = msg.get("params") or {}
            if method is None:            # the node answering one of ours
                slot = self._answers.get(str(rid))
                if slot:
                    slot[1] = msg.get("result")
                    error = msg.get("error") if "error" in msg else None
                    slot[2] = None if error is None else error if isinstance(error, dict) else {"message": str(error)}
                    slot[0].set()
                continue
            if method in self._methods:
                if rid is None:
                    self._notified(method, self._methods[method], params)
                else:
                    threading.Thread(target=self._answer, args=(method, self._methods[method], params, rid),
                                     name=f"method-{method}", daemon=True).start()
                continue
            if method in PANE_METHODS:
                self._pane_message(method, params, rid)
                continue
            fn = methods.get(method)
            if fn is None:                # open: a notification it doesn't know is skipped
                if rid is not None:
                    self._send({"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": f"no method {method}"}})
                continue
            try:
                result = fn(params)
                if rid is not None:
                    self._send({"jsonrpc": "2.0", "id": rid, "result": result})
            except Exception as e:  # noqa: BLE001
                self._reply_error(rid, str(e))
            if method == "shutdown":
                break
        self._stop.set()


def _code(e: Exception) -> str | None:
    """A failure's short word a caller can branch on (stale, not_found): an exception's `code`, if it has one."""
    code = getattr(e, "code", None)
    return code if isinstance(code, str) and code else None
