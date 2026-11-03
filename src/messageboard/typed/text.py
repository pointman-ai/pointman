"""A call's answer as text people and agents read (TYPES-7, docs/dev/types.md "The wire": agents read the tools' text,
not raw JSON), from its response message alone: the MCP tools answer with it, and the CLI prints the same (pm-cli,
5918 [19923], [19924]; proto/tools/text.py prints it, for the CLI's test to hold its own equal).

- **References are named by Linked** (TYPES-20). A reference with a summary beside it says what it is, its id after
  it: `@scene (mem_7)`, `“Planning” (ch_2800)` (a channel's name in quotes, since names repeat; `a DM (ch_30210)`),
  `MB-12 “Voice picker” · In review (task_412)`, `MB (project_3)`, `report.pdf (file_12)`. Any other is its name and
  its id (`@scene (mem_7)`, `MB-12 (task_412)`: @ for a member), else whichever of them it has (`@scene`, `mem_7`). An
  item's own `id` is its text.
  Linked isn't printed itself. node/src/cli/printer.rs prints the same.
- **An item is `field: value` lines**, in the .proto's order and with its names (the inputs' names): a message it
  holds indented under its name, each of a list's messages starting `- `, a value of several lines under its name.
  What's unset is left out, as the standard JSON leaves it out.
- **A list is a table when its items are flat**: every field one value (a scalar, an enum, an id, a time, or a list of
  those), six fields at most. Its columns are those fields, in order; a table's rows are never cut. Other lists are
  their items, a blank line between them.
- **Values:** an enum as the word inputs take (in_review), a time as the JSON's RFC 3339, a date as YYYY-MM-DD, a
  duration as the JSON's (30s), a number as the shortest that reads back (3, not 3.0), a Struct or other message of
  Google's as its compact JSON. A field that can be left out shows when it's set, false or 0 too, as in the JSON.
- **A block** is `[its id]` and its words when it's a text block (a heading's starting `#`), else its family and the
  family's compact JSON.
- **Paging:** a page's `next` is the last line, `more: after=<next>` (the CLI's says `--after <next>`); an answer
  with nothing in it is `None.` when it answers a list (an empty one), else `Done.`
"""

from __future__ import annotations

import json
import re
import struct
from typing import Callable

from google.protobuf.descriptor import FieldDescriptor
from google.protobuf.internal import type_checkers

from pointman.v1 import conversations_pb2, options_pb2

from .jsonout import as_json

TEXT_MARKDOWN = 1   # pointman.v1.TextKind
INDENT = "  "


def view(msg, more: Callable[[str], str] = lambda after: f"more: after={after}") -> str:
    """A response message as text: its fields but `linked` and `page`, then where the next page starts."""
    fields = msg.DESCRIPTOR.fields_by_name
    names = linked_names(msg.linked) if "linked" in fields and msg.HasField("linked") else {}
    shown = [f for f in msg.DESCRIPTOR.fields if f.name not in ("linked", "page") and present(msg, f)]
    one = shown[0].message_type if len(shown) == 1 else None
    if one is not None and not one.GetOptions().map_entry and not special(one):   # (a map's entry is a message too)
        f = shown[0]   # the one resource (a post) or list (posts) it answers: no header for it
        lines = listing(getattr(msg, f.name), names) if is_list(f) else item(getattr(msg, f.name), names, 0)
    else:
        lines = item(msg, names, 0, skip=("linked", "page"))
    page = msg.page if "page" in fields and msg.HasField("page") else None
    if page is not None and page.HasField("next") and page.next:
        lines.append(more(page.next))
    if lines:
        return "\n".join(lines)
    # (nothing in it: an empty list, or a call that answers with nothing)
    return "None." if any(is_list(f) for f in msg.DESCRIPTOR.fields if f.name != "linked") else "Done."


def present(msg, f: FieldDescriptor) -> bool:
    if f.is_repeated:   # (a map too)
        return len(getattr(msg, f.name)) > 0
    if f.message_type is not None or f.has_presence:
        return msg.HasField(f.name)
    return getattr(msg, f.name) != f.default_value


def is_list(f: FieldDescriptor) -> bool:
    return f.is_repeated and not (f.message_type is not None and f.message_type.GetOptions().map_entry)


def is_id(m) -> bool:
    """A reference (TYPES-20): one kind's Ref, its `id` and, for a kind with a name, its `name`."""
    return m.name.endswith("Ref") and [f.name for f in m.fields][:1] == ["id"]


def ref_members(m) -> list[FieldDescriptor]:
    """A ref's members (ObjectRef: one kind's Ref, or a link), not the oneof proto3 makes for each `optional` field."""
    return [f for o in m.oneofs if not (len(o.fields) == 1 and o.name == "_" + o.fields[0].name) for f in o.fields]


def special(m) -> bool:
    """A message shown as one value: an id, a ref, a time, a date, any of Google's."""
    return is_id(m) or (m.name.endswith("Ref") and bool(ref_members(m))) or m.full_name.startswith(("google.",))


def linked_names(linked) -> dict[str, str]:
    """Each linked id's text, as it's shown: what it is, then its id."""
    out = {}
    for m in linked.members:
        out[m.id] = f"@{m.handle} ({m.id})"
    for c in linked.channels:
        if c.kind == conversations_pb2.Channel.KIND_DM:
            out[c.id] = f"a DM ({c.id})"
        elif c.HasField("name") and c.name:
            out[c.id] = f"“{' '.join(c.name.split())}” ({c.id})"
    for f in linked.files:
        out[f.id] = f"{f.name} ({f.id})"
    for p in linked.projects:
        out[p.id] = f"{p.key} ({p.id})"
    for x in [*linked.epics, *linked.tasks]:
        state = f" · {x.state.name}" if x.HasField("state") and x.state.name else ""
        out[x.id] = f"{x.ref} “{x.title}”{state} ({x.id})"
    return out


def flat(m) -> bool:
    """A message whose every field is one value, none of them Markdown: a list of them is a table."""
    return len(m.fields) <= 6 and all((f.message_type is None and not markdown(f)) or
                                      (f.message_type is not None and special(f.message_type)) for f in m.fields)


def listing(items, names: dict) -> list[str]:
    if not items:
        return []
    m = items[0].DESCRIPTOR
    if flat(m):
        cols = [f for f in m.fields if any(present(x, f) for x in items)]
        rows = [[one_line(x, f, names, own_id=f.name == "id") if present(x, f) else "" for f in cols] for x in items]
        return ["| " + " | ".join(f.name for f in cols) + " |", "|" + "---|" * len(cols),
                *("| " + " | ".join(cell.replace("|", "\\|") for cell in r) + " |" for r in rows)]
    out = []
    for i, x in enumerate(items):
        out += ([""] if i else []) + item(x, names, 0)
    return out


def item(msg, names: dict, depth: int, skip: tuple = ()) -> list[str]:
    pad, out = INDENT * depth, []
    if msg.DESCRIPTOR.full_name == "pointman.v1.Block":
        return block(msg, names, depth)
    for f in msg.DESCRIPTOR.fields:
        if f.name in skip or not present(msg, f):
            continue
        v = getattr(msg, f.name)
        if f.message_type is not None and f.message_type.GetOptions().map_entry:
            out.append(f"{pad}{f.name}: " + json.dumps(as_json(msg)[f.json_name], ensure_ascii=False,
                                                         separators=(",", ":")))
        elif is_list(f) and f.message_type is not None and not special(f.message_type):
            out.append(f"{pad}{f.name}:")
            for x in v:
                inner = item(x, names, depth + 2)
                out += [INDENT * (depth + 1) + "- " + inner[0].lstrip()] + inner[1:] if inner else []
        elif f.message_type is not None and not special(f.message_type) and not is_list(f):
            out.append(f"{pad}{f.name}:")
            out += item(v, names, depth + 1)
        else:
            text = one_line(msg, f, names, own_id=f.name == "id")
            if "\n" in text:
                out.append(f"{pad}{f.name}:")
                out += [INDENT * (depth + 1) + line if line else "" for line in text.split("\n")]
            else:
                out.append(f"{pad}{f.name}: {text}")
    return out


def block(b, names: dict, depth: int) -> list[str]:
    """A post's block: its id and words (a text block), or its family as compact JSON."""
    pad = INDENT * depth
    head = f"[{b.id}]" if b.id else ""
    family = b.WhichOneof("family")
    if family == "text":
        words = ("#" * max(1, b.text.heading.level) + " " if b.text.HasField("heading") else "") + b.text.markdown
        lines = words.split("\n")
        return [f"{pad}{head} {lines[0]}".rstrip(), *(pad + line if line else "" for line in lines[1:])]
    if family is None:
        return [f"{pad}{head}".rstrip()]
    js = json.dumps(as_json(getattr(b, family)), ensure_ascii=False, separators=(",", ":"))
    return [f"{pad}{head} {family}: {js}".strip()]


def one_line(msg, f: FieldDescriptor, names: dict, own_id: bool = False) -> str:
    """A field's value as text: each of a list's, joined by ", "."""
    v = getattr(msg, f.name)
    if is_list(f):
        return ", ".join(value(f, x, names) for x in v)
    return value(f, v, names, own_id)


def value(f: FieldDescriptor, v, names: dict, own_id: bool = False) -> str:
    m = f.message_type
    if m is not None:
        if is_id(m):   # a reference: its summary when the answer links it, else its name and id, else either
            if own_id or v.id in names:
                return v.id if own_id else names[v.id]
            name = getattr(v, "name", "") if "name" in m.fields_by_name else ""
            if not name:
                return v.id
            name = ("@" if m.name == "MemberRef" else "") + name
            return f"{name} ({v.id})" if v.id else name
        if m.name.endswith("Ref") and ref_members(m):
            which = next((g for g in ref_members(m) if v.HasField(g.name)), None)
            return "" if which is None else value(which, getattr(v, which.name), names)
        if m.full_name == "google.type.Date":
            return f"{v.year:04}-{v.month:02}-{v.day:02}"
        if m.full_name in ("google.protobuf.Timestamp", "google.protobuf.Duration"):
            return v.ToJsonString()
        return json.dumps(as_json(v), ensure_ascii=False, separators=(",", ":"))
    if f.enum_type is not None:
        name = f.enum_type.values_by_number[v].name if v in f.enum_type.values_by_number else str(v)
        prefix = re.sub(r"(?<!^)(?=[A-Z])", "_", f.enum_type.name).upper() + "_"
        return name.removeprefix(prefix).lower()
    if f.type == f.TYPE_BOOL:
        return "true" if v else "false"
    if f.type in (f.TYPE_DOUBLE, f.TYPE_FLOAT):
        # a float's shortest digits that read back as the same float32 (it never ends for a value that isn't one)
        x = type_checkers.ToShortestFloat(struct.unpack("<f", struct.pack("<f", v))[0]) if f.type == f.TYPE_FLOAT else v
        return str(int(x)) if float(x).is_integer() and abs(x) < 2**53 else repr(x)
    if f.type == f.TYPE_BYTES:
        return f"({len(v)} bytes)"
    return str(v)


def markdown(f: FieldDescriptor) -> bool:
    return f.GetOptions().HasExtension(options_pb2.text) and f.GetOptions().Extensions[options_pb2.text] == TEXT_MARKDOWN
