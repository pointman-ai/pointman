"""Pane edits applied to a pane's content (TYPES-9; panes.proto's PaneEdit): the one way they apply, which the node, core's
snapshot and the apps each follow. Edits apply in order, all or none: one that can't (a name or an item that isn't
there, a name used twice, an item of the wrong kind) is a ValueError saying why, and the content is left as it was, as
a broken JSON Patch was dropped whole before the switch.

- A block is found by its `name` anywhere in the pane, inside stacks and tabs too. Names are unique in a pane.
- `parent` is a stack's name or a tab's id; unset, the top. `after` is a sibling's name there; unset, first.
- A block's items: a list's (or timeline's) items, a table's rows, a waterfall's spans, a traces block's rows. A
  board's items when `block` is unset. Each is put by its id: replaced where it is, or added at the end.
- `replace` with `keep_items` replaces the block's own fields and keeps its items (a waterfall's totals and state)."""

from __future__ import annotations

from collections.abc import Iterator

from google.protobuf import json_format, struct_pb2

from pointman.v1 import blocks_pb2, panes_pb2

Block = blocks_pb2.Block


def apply(content: panes_pb2.PaneContent, edits) -> panes_pb2.PaneContent:
    """`content` with `edits` applied, as a new message; ValueError if any can't apply."""
    out = panes_pb2.PaneContent()
    out.CopyFrom(content)
    for n, e in enumerate(edits):
        try:
            one(out, e)
        except ValueError as why:
            raise ValueError(f"edit {n + 1}: {why}") from None
    return out


def one(c: panes_pb2.PaneContent, e: panes_pb2.PaneEdit) -> None:
    kind = e.WhichOneof("edit")
    if kind == "insert":
        b = e.insert.block
        if not b.name:
            raise ValueError("a block to insert has no name")
        if find(c.blocks, b.name):
            raise ValueError(f"there's a block {b.name!r} already")
        names = {x.name for x in walk(b) if x.name}
        if names & {x.name for x in walk_all(c.blocks)}:
            raise ValueError(f"a block inside {b.name!r} has a name the pane has")
        place(c, e.insert, b)
    elif kind == "replace":
        b = e.replace.block
        at = find(c.blocks, b.name)
        if at is None:
            raise ValueError(f"no block {b.name!r}")
        siblings, i = at
        new = Block()
        new.CopyFrom(b)
        if e.replace.keep_items:
            keep_items(siblings[i], new)
        siblings[i].CopyFrom(new)
    elif kind == "remove":
        at = find(c.blocks, e.remove)
        if at is None:
            raise ValueError(f"no block {e.remove!r}")
        siblings, i = at
        del siblings[i]
    elif kind == "move":
        at = find(c.blocks, e.move.block)
        if at is None:
            raise ValueError(f"no block {e.move.block!r}")
        siblings, i = at
        b = Block()
        b.CopyFrom(siblings[i])
        del siblings[i]
        if e.move.HasField("parent") and any(x.name == e.move.parent for x in walk(b)):
            raise ValueError(f"{e.move.block!r} can't go inside itself")
        place(c, e.move, b)
    elif kind == "put_items":
        items, of = items_of(c, e.put_items.block if e.put_items.HasField("block") else None)
        for item in e.put_items.items:
            got = item.WhichOneof("kind")
            if got != of:
                raise ValueError(f"a {got} item for a block of {of} items")
            put(items, of, getattr(item, got))
    elif kind == "remove_items":
        items, of = items_of(c, e.remove_items.block if e.remove_items.HasField("block") else None)
        for iid in e.remove_items.ids:
            i = index(items, of, iid)
            if i is None:
                raise ValueError(f"no item {iid!r}")
            del items[i]
    else:
        raise ValueError("an edit of no kind this node knows")


def children(b: Block) -> list:
    """The lists of blocks inside a block: a stack's children, each tab's."""
    if b.WhichOneof("family") != "layout":
        return []
    if b.layout.WhichOneof("kind") == "stack":
        return [b.layout.stack.children]
    return [t.children for t in b.layout.tabs.tabs]


def walk(b: Block) -> Iterator[Block]:
    yield b
    for kids in children(b):
        for k in kids:
            yield from walk(k)


def walk_all(blocks) -> Iterator[Block]:
    for b in blocks:
        yield from walk(b)


def find(blocks, name: str):
    """(the list it's in, its place) for the block with that name, anywhere; None if there's none."""
    for i, b in enumerate(blocks):
        if b.name == name:
            return blocks, i
        for kids in children(b):
            got = find(kids, name)
            if got:
                return got
    return None


def parent_list(c: panes_pb2.PaneContent, parent: str | None):
    if parent is None:
        return c.blocks
    for b in walk_all(c.blocks):
        if b.WhichOneof("family") != "layout":
            continue
        if b.layout.WhichOneof("kind") == "stack" and b.name == parent:
            return b.layout.stack.children
        if b.layout.WhichOneof("kind") == "tabs":
            for t in b.layout.tabs.tabs:
                if t.id == parent:
                    return t.children
    raise ValueError(f"no stack or tab {parent!r}")


def place(c: panes_pb2.PaneContent, where, b: Block) -> None:
    siblings = parent_list(c, where.parent if where.HasField("parent") else None)
    at = 0
    if where.HasField("after"):
        names = [x.name for x in siblings]
        if where.after not in names:
            raise ValueError(f"no block {where.after!r} there to follow")
        at = names.index(where.after) + 1
    siblings.insert(at, b)


def items_of(c: panes_pb2.PaneContent, name: str | None):
    """(the block's items, their kind in PaneEdit.Item) for the named block, or the board's with no name."""
    if name is None:
        if not c.HasField("board"):
            raise ValueError("no board")
        items = c.board.fields.get("items")
        if items is None or items.WhichOneof("kind") != "list_value":
            raise ValueError("a board with no items")
        return items.list_value.values, "board"
    at = find(c.blocks, name)
    if at is None:
        raise ValueError(f"no block {name!r}")
    siblings, i = at
    b = siblings[i]
    family = b.WhichOneof("family")
    if family == "list":
        return b.list.items, "list"
    if family == "chart" and b.chart.type == blocks_pb2.Chart.TYPE_TABLE:
        return TableRows(b.chart.data), "row"
    if family == "view" and b.view.WhichOneof("kind") == "waterfall":
        return b.view.waterfall.spans, "span"
    if family == "view" and b.view.WhichOneof("kind") == "traces":
        return b.view.traces.items, "trace"
    raise ValueError(f"{name!r} has no items")


class TableRows:
    """A table's rows as one list of PaneEdit.Rows: its cells and their ids side by side."""

    def __init__(self, data: blocks_pb2.Chart.Data):
        self.data = data

    def __len__(self) -> int:
        return len(self.data.rows)

    def __getitem__(self, i: int) -> panes_pb2.PaneEdit.Row:
        return panes_pb2.PaneEdit.Row(id=self.data.row_ids[i] if i < len(self.data.row_ids) else "",
                                      cells=self.data.rows[i])

    def __delitem__(self, i: int) -> None:
        del self.data.rows[i]
        if i < len(self.data.row_ids):
            del self.data.row_ids[i]

    def put(self, row: panes_pb2.PaneEdit.Row) -> None:
        ids = list(self.data.row_ids)
        if row.id in ids:
            i = ids.index(row.id)
            if i >= len(self.data.rows):                                    # more ids than rows
                raise ValueError("a table whose rows have no ids")
            self.data.rows[i].CopyFrom(row.cells)
        else:
            if len(ids) != len(self.data.rows):
                raise ValueError("a table whose rows have no ids")
            self.data.rows.add().CopyFrom(row.cells)
            self.data.row_ids.append(row.id)


def item_id(item, of: str) -> str:
    if of == "board":
        v = item.struct_value.fields.get("id") if isinstance(item, struct_pb2.Value) else item.fields.get("id")
        return v.string_value if v is not None else ""
    return item.id


def index(items, of: str, iid: str) -> int | None:
    for i in range(len(items)):
        if item_id(items[i], of) == iid:
            return i
    return None


def put(items, of: str, item) -> None:
    iid = item_id(item, of)
    if not iid:
        raise ValueError("an item with no id")
    if of == "row":
        items.put(item)
        return
    i = index(items, of, iid)
    if of == "board":
        v = struct_pb2.Value()
        v.struct_value.CopyFrom(item)
        if i is None:
            items.append(v)
        else:
            items[i].CopyFrom(v)
        return
    if i is None:
        items.add().CopyFrom(item)
    else:
        items[i].CopyFrom(item)


def keep_items(old: Block, new: Block) -> None:
    """`new` with `old`'s items, for a replace that keeps them."""
    if old.WhichOneof("family") != new.WhichOneof("family"):
        raise ValueError(f"{new.name!r} would keep its items as another family")
    family = new.WhichOneof("family")
    if family == "list":
        del new.list.items[:]
        new.list.items.extend(old.list.items)
    elif family == "chart":
        new.chart.data.ClearField("rows")
        new.chart.data.ClearField("row_ids")
        new.chart.data.rows.extend(old.chart.data.rows)
        new.chart.data.row_ids.extend(old.chart.data.row_ids)
    elif family == "view" and new.view.WhichOneof("kind") == old.view.WhichOneof("kind") == "waterfall":
        del new.view.waterfall.spans[:]
        new.view.waterfall.spans.extend(old.view.waterfall.spans)
    elif family == "view" and new.view.WhichOneof("kind") == old.view.WhichOneof("kind") == "traces":
        del new.view.traces.items[:]
        new.view.traces.items.extend(old.view.traces.items)
    else:
        raise ValueError(f"{new.name!r} has no items to keep")


def from_json(content: dict, edits: list) -> tuple[panes_pb2.PaneContent, list[panes_pb2.PaneEdit]]:
    """Content and edits as protobuf's standard JSON has them."""
    return (json_format.ParseDict(content, panes_pb2.PaneContent()),
            [json_format.ParseDict(e, panes_pb2.PaneEdit()) for e in edits])
