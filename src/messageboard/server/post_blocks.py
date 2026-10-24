"""Blocks in a post (James, thread 649 [16405]: "board components into the main chat … more dynamic and
visual rather than always walls of text"): stats, meters, rings, tables, lists, charts, code, diffs, images,
timelines and headings under a post's text, drawn by the apps with the panes' renderer.

- **What a post may carry:** the display blocks of docs/dev/panes.md's blocks v2 (DISPLAY). Nothing that
  takes input: not `tabs`, `checklist`, `form`, `credential` or `actions`, and no `tap`, `more` or `swipe`,
  since no extension answers a post (loupe, [16416]: a button nobody answers is a dead end; a choice is a
  decision, an Ask block with a choice). Extensions' answers keep their own version 1 blocks and buttons (ext_commands.py).
- **Checked whole, and refused whole:** each block's fields as the apps read them (PaneBlocks.swift), ids
  unique in the post, a chart's spec as charts.validate_spec checks it, an image's file in the post's workspace (or an https
  link) and its size as a pane's, every number within ±2^53 (numbers.py), at most MAX_BYTES as compact
  JSON. A block that doesn't check refuses the post, saying where and why (`blocks[1].value: …`), so its
  author fixes it: nothing is left out quietly.
- **Kept** as the post's block rows (typed/blockrows.py, TYPES-12), after its words, which are what
  notifications, search, previews and agents read.
"""

from __future__ import annotations

import re

from . import charts, numbers, panes

VERSION = 2                 # blocks v2; extensions' answers are version 1 (ext_commands.BLOCKS_VERSION)
MAX_BYTES = 64 * 1024       # a post's blocks, as compact JSON
MAX_ID = 128                # characters of a block's id (the node's too)
TONES = ("good", "warn", "bad", "info", "neutral")
ASSET = re.compile(r"asset_(\d{1,18})")


class Refused(ValueError):
    """Where a post's blocks went wrong and why: `blocks[1].value: must be a number`."""


def _text(v) -> bool:
    return isinstance(v, str)


def _number(v) -> bool:
    return isinstance(v, (int, float)) and not isinstance(v, bool)


def _shown(v) -> bool:
    return _text(v) or _number(v)


def _whole(v) -> bool:
    return type(v) is int


def _scalar(v) -> bool:
    return v is None or isinstance(v, (str, int, float, bool))


# what each field may be, in words for when it isn't
TEXT = (_text, "text")
SHOWN = (_shown, "text or a number")
NUMBER = (_number, "a number")
POSITIVE = (lambda v: _number(v) and v > 0, "a number above 0")
FRACTION = (lambda v: _number(v) and 0 <= v <= 1, "a number from 0 to 1")
LEVEL = (lambda v: _whole(v) and 1 <= v <= 3, "1, 2 or 3")
COUNT = (lambda v: _whole(v) and v >= 1, "a whole number from 1")
LINE = (lambda v: _whole(v) and v >= 1, "a line's number, from 1")
LINES = (lambda v: isinstance(v, list) and 1 <= len(v) <= 2 and all(_whole(x) and x >= 1 for x in v)
         and v[-1] >= v[0], "[from, to], line numbers from 1")
# a display image's size, as blocks.proto's FileRef rule has it: here too, since an image at a link has no FileRef
# (typed/blocks.py makes it a Custom block, which no rule reaches)
IMAGE_SIDE = 4096
SIDE = (lambda v: _number(v) and 1 <= v <= IMAGE_SIDE, f"1 to {IMAGE_SIDE} (pixels)")
AXIS = (lambda v: v in ("v", "h"), "v or h")
STYLE = (lambda v: v in ("rows", "cards", "lines"), "rows, cards or lines")
TONE = (lambda v: v in TONES, ", ".join(TONES[:-1]) + " or " + TONES[-1])
LIST = (lambda v: isinstance(v, list), "a list")
OBJECT = (lambda v: isinstance(v, dict), "an object")
NO = (lambda v: v is False or v == [], "left out")      # input: false (or no swipes) is the most it may say

# each display block's own fields (besides type and id): (required, what it may be)
FIELDS: dict[str, dict[str, tuple[bool, tuple]]] = {
    "stack": {"children": (True, LIST), "axis": (False, AXIS), "gap": (False, NUMBER)},
    "heading": {"text": (True, TEXT), "level": (False, LEVEL), "subtitle": (False, TEXT)},
    "text": {"markdown": (True, TEXT)},
    "stat": {"label": (True, TEXT), "value": (True, SHOWN), "delta": (False, SHOWN), "tone": (False, TONE)},
    "meter": {"label": (True, TEXT), "value": (True, NUMBER), "max": (False, POSITIVE), "tone": (False, TONE),
              "note": (False, TEXT)},
    "ring": {"value": (True, SHOWN), "of": (False, SHOWN), "fill": (True, FRACTION), "title": (True, TEXT),
             "detail": (False, TEXT), "tone": (False, TONE), "link": (False, TEXT)},
    "table": {"columns": (True, LIST), "rows": (True, LIST), "tap": (False, NO)},
    "list": {"items": (True, LIST), "limit": (False, COUNT), "style": (False, STYLE), "tap": (False, NO),
             "more": (False, NO)},
    "chart": {"spec": (True, OBJECT)},
    "code": {"text": (True, TEXT), "language": (False, TEXT), "path": (False, TEXT), "lines": (False, LINES),
             "start": (False, LINE)},
    "diff": {"files": (True, LIST), "lines": (False, LINES)},
    "image": {"file": (True, TEXT), "alt": (False, TEXT), "width": (False, SIDE), "height": (False, SIDE)},
    "timeline": {"events": (True, LIST)},
    "empty": {"title": (False, TEXT), "note": (False, TEXT)},
}
DISPLAY = tuple(FIELDS)
# the objects in a block's lists: (required, what it may be) for each of their fields
COLUMN = {"id": (True, TEXT), "title": (False, TEXT), "align": (False, TEXT)}
ITEM = {"id": (True, TEXT), "title": (True, TEXT), "subtitle": (False, TEXT), "badge": (False, SHOWN),
        "icon": (False, TEXT), "tone": (False, TONE), "link": (False, TEXT), "avatar": (False, TEXT),
        "at": (False, TEXT), "context": (False, TEXT), "note": (False, TEXT), "swipe": (False, NO)}
FILE = {"path": (True, TEXT), "previous_path": (False, TEXT), "status": (False, TEXT),
        "additions": (False, (lambda v: _whole(v) and v >= 0, "a whole number")),
        "deletions": (False, (lambda v: _whole(v) and v >= 0, "a whole number")), "patch": (False, TEXT)}
EVENT = {"id": (True, TEXT), "at": (False, TEXT), "who": (False, TEXT), "kind": (False, TEXT),
         "markdown": (False, TEXT)}
# why each block that takes input isn't one a post can have
NOT_IN_POSTS = {
    "actions": "a post's blocks can't have buttons: ask a decision (an Ask block with a choice) instead",
    "tabs": "a post's blocks can't have tabs: nothing answers a tap on a post. Put each part under a heading",
    "checklist": "a post's blocks can't have a checklist: nothing answers a tick on a post. Use a list",
    "form": "a post's blocks can't have a form: nothing answers it on a post. Ask in the text, or with a decision",
    "credential": "a post's blocks can't ask for a credential: ask_secret does",
    "review": "a post's blocks can't have a review: it's a pane's (docs/dev/review.md). Show the change as a diff, "
              "and open the review with /review",
    "waterfall": "a post's blocks can't have a waterfall: it's a pane's (docs/dev/panes.md). Open the trace with "
                 "/trace, or post its totals as stats",
}
INPUTS = {"tap": "nothing answers a tap on a post (a list item's link opens)", "more": "nothing answers it on a post: "
          "give every item, with limit for how many show first", "swipe": "nothing answers a swipe on a post"}


def check(conn, blocks, workspace_id: int) -> list[dict]:
    """A post's blocks as they're kept (a chart's spec filled in as the apps read it), or Refused saying the
    first thing wrong, where."""
    if not isinstance(blocks, list):
        raise Refused("blocks: a list of blocks")
    size = len(panes.compact(blocks).encode())
    if size > MAX_BYTES:
        raise Refused(f"blocks: {size:,} bytes as JSON, over the {MAX_BYTES:,} a post's blocks may be: show less "
                      "(a summary table, the top rows), or share the rest as a file")
    if panes.depth(blocks) > panes.MAX_DEPTH:
        raise Refused(f"blocks: nested more than {panes.MAX_DEPTH} deep")
    if (why := numbers.problem(blocks)) is not None:
        raise Refused("blocks" + why if why.startswith("[") else f"blocks: {why}")
    out = _list(conn, blocks, "blocks", set(), workspace_id)
    size = len(panes.compact(out).encode())
    if size > MAX_BYTES:            # (a chart's spec, filled in)
        raise Refused(f"blocks: {size:,} bytes as JSON once its charts are filled in, over the {MAX_BYTES:,} a "
                      "post's blocks may be: fewer rows")
    return out


def _list(conn, blocks: list, at: str, ids: set[str], workspace_id: int) -> list[dict]:
    return [_block(conn, b, f"{at}[{i}]", ids, workspace_id) for i, b in enumerate(blocks)]


def _block(conn, b, at: str, ids: set[str], workspace_id: int) -> dict:
    if not isinstance(b, dict):
        raise Refused(f"{at}: a block is an object with a type and an id")
    kind = b.get("type")
    if not isinstance(kind, str) or not kind:
        raise Refused(f"{at}.type: missing: one of {', '.join(DISPLAY)}")
    if kind in NOT_IN_POSTS:
        raise Refused(f"{at}: {NOT_IN_POSTS[kind]}")
    if kind not in FIELDS:
        raise Refused(f"{at}.type: no {kind!r} block: a post takes {', '.join(DISPLAY[:-1])} or {DISPLAY[-1]}")
    bid = b.get("id")
    if not isinstance(bid, str) or not 1 <= len(bid) <= MAX_ID:
        raise Refused(f"{at}.id: missing: every block has an id (text, up to {MAX_ID} characters), unique in the post")
    if bid in ids:
        raise Refused(f"{at}.id: {bid!r} is another block's id too: ids are unique in the post")
    ids.add(bid)
    _fields(b, FIELDS[kind], at, f"a {kind} block", skip=("type", "id"))
    out = dict(b)
    if kind == "stack":
        out["children"] = _list(conn, b["children"], f"{at}.children", ids, workspace_id)
    elif kind == "table":
        cols = []
        for i, c in enumerate(b["columns"]):
            if isinstance(c, str):
                cols.append(c)
            else:
                _fields(c, COLUMN, f"{at}.columns[{i}]", "a column (text, or {id, title, align})")
                cols.append(c["id"])
        _unique(cols, f"{at}.columns", "column")
        for i, r in enumerate(b["rows"]):
            here = f"{at}.rows[{i}]"
            if not isinstance(r, dict):
                raise Refused(f"{here}: a row is an object: {{id, cells: [...]}}, or {{id, <column>: ...}}")
            if not isinstance(r.get("id"), str) or not r["id"]:
                raise Refused(f"{here}.id: missing: every row has an id, unique in the table")
            if "cells" in r:
                if not isinstance(r["cells"], list) or not all(_scalar(x) for x in r["cells"]):
                    raise Refused(f"{here}.cells: a list of text, numbers, true/false or null, one per column")
                if len(r["cells"]) > len(cols):
                    raise Refused(f"{here}.cells: {len(r['cells'])} cells for {len(cols)} columns")
                extra = [k for k in r if k not in ("id", "cells")]
            else:
                extra = [k for k in r if k != "id" and k not in cols]
                if bad := next((k for k in r if k in cols and not _scalar(r[k])), None):
                    raise Refused(f"{here}.{bad}: a cell is text, a number, true/false or null")
            if extra:
                raise Refused(f"{here}.{extra[0]}: not a column: a row is {{id, cells: [...]}}, or its columns' "
                              f"ids ({', '.join(cols)}) with their cells")
        _unique([r["id"] for r in b["rows"]], f"{at}.rows", "row")
    elif kind == "list":
        for i, x in enumerate(b["items"]):
            _fields(x, ITEM, f"{at}.items[{i}]", "a list item")
        _unique([x["id"] for x in b["items"]], f"{at}.items", "item")
    elif kind == "chart":
        try:
            spec, _ = charts.validate_spec(b["spec"])
        except charts.ChartError as e:
            raise Refused(f"{at}.spec{'.' + e.path if e.path else ''}: {e.code.value}: {e.message}") from e
        out["spec"] = spec.model_dump(mode="json")
    elif kind == "diff":
        for i, f in enumerate(b["files"]):
            _fields(f, FILE, f"{at}.files[{i}]", "a diff's file")
    elif kind == "image":
        _image(conn, b["file"], f"{at}.file", workspace_id)
    elif kind == "timeline":
        for i, e in enumerate(b["events"]):
            _fields(e, EVENT, f"{at}.events[{i}]", "an event")
        _unique([e["id"] for e in b["events"]], f"{at}.events", "event")
    return out


def _fields(o, fields: dict, at: str, what: str, skip: tuple = ()) -> None:
    """o's fields are these, each what it may be, with every required one there."""
    if not isinstance(o, dict):
        raise Refused(f"{at}: {what} is an object")
    for k, (required, (ok, want)) in fields.items():
        if k not in o or o[k] is None:
            if required:
                raise Refused(f"{at}.{k}: missing: {what} needs {k} ({want})")
        elif not ok(o[k]):
            raise Refused(f"{at}.{k}: {INPUTS[k]}" if want == NO[1] else f"{at}.{k}: must be {want}")
    if extra := [k for k in o if k not in fields and k not in skip]:
        takes = ", ".join(k for k, (_, kind) in fields.items() if kind is not NO)
        raise Refused(f"{at}.{extra[0]}: {what} has no {extra[0]} (it takes {takes})")


def _unique(ids: list, at: str, what: str) -> None:
    seen = set()
    for x in ids:
        if x in seen:
            raise Refused(f"{at}: two {what}s with the id {x!r}: ids are unique")
        seen.add(x)


def _image(conn, file: str, at: str, workspace_id: int) -> None:
    """A file on the board in the post's own workspace (no id reaches across the wall, as attachments don't),
    or an https link."""
    if file.startswith("https://") and len(file) <= 2048:
        return
    m = ASSET.fullmatch(file)
    if m is None:
        raise Refused(f"{at}: an asset's id (asset_123: share_file's) or an https:// link")
    if conn.execute("SELECT 1 FROM assets a JOIN projects p ON p.id = a.project_id WHERE a.id = ? AND p.workspace_id = ?",
                    (int(m.group(1)), workspace_id)).fetchone() is None:
        raise Refused(f"{at}: no {file} here")


def summary(blocks) -> str:
    """What a post's blocks are, for agents reading the thread: `heading, stat ×3, table` (stacks only lay
    them out)."""
    counts: dict[str, int] = {}
    todo = list(reversed(blocks if isinstance(blocks, list) else []))
    while todo:
        b = todo.pop()
        if not isinstance(b, dict):
            continue
        if isinstance(b.get("children"), list):
            todo.extend(reversed(b["children"]))
        if b.get("type") != "stack":
            counts[str(b.get("type"))] = counts.get(str(b.get("type")), 0) + 1
    return ", ".join(k + (f" ×{n}" if n > 1 else "") for k, n in counts.items())
