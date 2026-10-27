"""Stored rows onto the {id, name} Refs (TYPES-20, docs/dev/types.md "References: {id, name}"): at core's start
(db._migrate_data, after pg.SCHEMA's TYPES-19 moves), each stored column core reads as a pointman.v1 message is
rewritten from the JSON before the Refs into theirs, walked against its message's descriptor: never a text replace,
since a Struct may hold a `value` key and a post's words may say anything. Nothing reads the old shape after it.

- The columns (`move`): post_blocks.body (a Block), pane_snapshots.content (a typed pane's Blocks; its board is a
  Struct) and approvals.plan (a setup or upgrade card's calls, each body its route's request, as Allow sends it). The
  rest of core's stored JSON is its own shape, which the typed modules read into the Refs by code, or today's JSON
  bridged on read (job params: jobparams.py), or a Struct.
- The old shapes (`moved`): an id `{"value": v}` is `{"id": v}`, or `{"name": v}` for a kind with a name when v isn't
  shaped as an id (a machine's name: machines stay names, and refs.fill adds the id on read); a oneof ref's
  `{"id": {"value": v}}` is `{"id": v}` and its `handle`, `ref` or `key` its name; an ItemRef's `{"task": {"value":
  v}}` is `{"id": v}`; an object's own id `{"value": v}` is `v`.
- A row with nothing old in it is left alone, so the next start moves nothing. One that still isn't its message once
  moved is left as it was, and logged.
"""

from __future__ import annotations

import importlib
import json
import logging
import re
import time
from functools import cache

from google.protobuf import descriptor_pool, json_format, message_factory
from google.protobuf.descriptor import FieldDescriptor

from pointman.v1 import blocks_pb2, refs_pb2

log = logging.getLogger(__name__)

ID = re.compile(r"[a-z]+_[0-9]+")   # what a name is never shaped as (refs.proto's ref.name_not_an_id)
NAMES = ("handle", "ref", "key", "name")   # a oneof ref's name: a member's, a task's, a project's, a workflow's
# how an old shape's JSON opens (an XId, a oneof ref's name), as these columns' writers keep it (compact: blockrows.stored,
# panes.compact, db.dumps): a row with none of it has nothing to move, and the walk decides for the rest (a Struct's)
OLD = ('{"value":', '{"handle":', '{"ref":', '{"key":')
BATCH = 1000


@cache
def _refs() -> frozenset[str]:
    """Every Ref but ObjectRef (a oneof of them, walked as a message), by its full name."""
    return frozenset(d.full_name for d in refs_pb2.DESCRIPTOR.message_types_by_name.values()
                     if d.name.endswith("Ref") and d.name != "ObjectRef")


def _one_ref(d, text) -> dict:
    """An id or a name as it was stored, as `d`'s JSON: its name when it has one and the text isn't shaped as an id."""
    text = str(text)
    if "name" in d.fields_by_name and not ID.fullmatch(text):
        return {"name": text.lstrip("@#")}
    return {"id": text}


def _ref(d, v) -> tuple[object, bool]:
    if isinstance(v, str):                          # a field that was the plain text of an id or a name
        return _one_ref(d, v), True
    if not isinstance(v, dict) or not v or all(k in ("id", "name") and isinstance(x, str) for k, x in v.items()):
        return v, False                             # already a Ref (or not something to move)
    if len(v) != 1:
        return v, False
    (k, x), = v.items()
    if k == "value" and isinstance(x, str):        # an XId
        return _one_ref(d, x), True
    if isinstance(x, dict) and set(x) == {"value"} and isinstance(x["value"], str):
        # a oneof ref's id ({"id": {"value": v}}), or an ItemRef's ({"task": {"value": v}})
        return ({"id": x["value"]} if k == "id" else _one_ref(d, x["value"])), True
    if k in NAMES and isinstance(x, str):          # a oneof ref's name
        return ({"name": x.lstrip("@#")} if "name" in d.fields_by_name else {"id": x}), True
    return v, False


def _field(d, key: str):
    f = d.fields_by_name.get(key)
    if f is None:
        f = next((g for g in d.fields if g.json_name == key), None)
    return f


def _one(f, x) -> tuple[object, bool]:
    if f.message_type is not None:
        return moved(f.message_type, x)
    if f.type == FieldDescriptor.TYPE_STRING and isinstance(x, dict) and set(x) == {"value"} \
            and isinstance(x["value"], str):
        return x["value"], True                     # an object's own id, which was its XId
    return x, False


def moved(d, v) -> tuple[object, bool]:
    """`v`, the JSON of a message `d` as it was stored, on the Refs: (it, whether anything changed). What isn't a field
    of `d` is left for the parse to refuse; a google.protobuf type (a Struct, a Timestamp) is never looked inside."""
    if d.full_name.startswith("google.protobuf."):
        return v, False
    if d.full_name in _refs():
        return _ref(d, v)
    if not isinstance(v, dict):
        return v, False
    out, changed = {}, False
    for k, x in v.items():
        f = _field(d, k)
        if f is None:
            out[k] = x
            continue
        if f.message_type is not None and f.message_type.GetOptions().map_entry:
            vf = f.message_type.fields_by_name["value"]
            if isinstance(x, dict):
                got = {mk: _one(vf, mv) for mk, mv in x.items()}
                x, ch = {mk: g[0] for mk, g in got.items()}, any(g[1] for g in got.values())
            else:
                ch = False
        elif f.is_repeated:
            if isinstance(x, list):
                got = [_one(f, item) for item in x]
                x, ch = [g[0] for g in got], any(g[1] for g in got)
            else:
                ch = False
        else:
            x, ch = _one(f, x)
        out[k] = x
        changed |= ch
    return (out, True) if changed else (v, False)


def _parses(d, v, ignore_unknown: bool = False) -> bool:
    try:
        json_format.ParseDict(v, message_factory.GetMessageClass(d)(), ignore_unknown_fields=ignore_unknown)
    except (json_format.ParseError, TypeError, ValueError, AttributeError):
        return False
    return True


# ---------------------------------------------------------------- the columns


def _like(column: str) -> str:
    return "(" + " OR ".join(f"{column} LIKE '%{o}%'" for o in OLD) + ")"


def _update(conn, table: str, column: str, keys: tuple[str, ...], rows: list[tuple]) -> int:
    """`rows` (the new text, then each key) written in one statement per BATCH, each in its own transaction."""
    from ..server import db
    for i in range(0, len(rows), BATCH):
        part = rows[i:i + BATCH]
        one = "(?::text, " + ", ".join(f"?::{'bigint' if k.endswith('id') else 'text'}" for k in keys) + ")"
        with db.transaction(conn):
            conn.execute(f"UPDATE {table} AS t SET {column} = v.new FROM (VALUES {', '.join([one] * len(part))}) "
                         f"AS v(new, {', '.join(keys)}) WHERE {' AND '.join(f't.{k} = v.{k}' for k in keys)}",
                         [x for r in part for x in r])
    return len(rows)


def _post_blocks(conn) -> tuple[int, int, int]:
    from . import blockrows
    B = blocks_pb2.Block
    seen = done = bad = 0
    after = 0
    while rows := conn.execute(f"SELECT id, body FROM post_blocks WHERE id > ? AND {_like('body')} ORDER BY id "
                               f"LIMIT {BATCH}", (after,)).fetchall():
        after = rows[-1]["id"]
        seen += len(rows)
        updates = []
        for r in rows:
            try:
                new, changed = moved(B.DESCRIPTOR, json.loads(r["body"]))
            except ValueError:
                changed = False
            if not changed:
                continue
            try:
                b = json_format.ParseDict(new, B())
            except json_format.ParseError as e:
                log.warning("post_blocks %d: not a Block once moved, left as it was: %s", r["id"], e)
                bad += 1
                continue
            updates.append((blockrows.stored(b), r["id"]))
        done += _update(conn, "post_blocks", "body", ("id",), updates)
    return seen, done, bad


def _pane_snapshots(conn) -> tuple[int, int, int]:
    from ..server import db, panes
    B = blocks_pb2.Block.DESCRIPTOR
    seen = bad = 0
    rows = conn.execute(f"SELECT member_id, key, content FROM pane_snapshots WHERE {_like('content')}").fetchall()
    updates = []
    for r in rows:
        seen += 1
        content = db.loads(r["content"], {})
        blocks = content.get("blocks") if isinstance(content, dict) else None
        if not isinstance(blocks, list) or not panes.typed(blocks):
            continue                                # today's block dicts, or a board (a Struct): no Refs to move
        got = [moved(B, b) for b in blocks]
        if not any(ch for _, ch in got):
            continue
        new = [b for b, _ in got]
        # as typed/panes.py reads them: a field this core doesn't know (a newer extension's) is skipped
        if not all(_parses(B, b, ignore_unknown=True) for b in new):
            log.warning("pane_snapshots %d %s: not Blocks once moved, left as they were", r["member_id"], r["key"])
            bad += 1
            continue
        updates.append((panes.compact({**content, "blocks": new}), r["member_id"], r["key"]))
    return seen, _update(conn, "pane_snapshots", "content", ("member_id", "key"), updates), bad


@cache
def _routes() -> tuple[tuple[str, re.Pattern, object], ...]:
    """Each typed route's (HTTP method, its path as a pattern, its request's descriptor)."""
    from . import doors
    fds = doors.descriptors()
    services = {s.name: s for f in fds.file if f.package == "pointman.v1" for s in f.service}
    for f in fds.file:                              # each request's module, so the pool has it
        if f.package == "pointman.v1":
            importlib.import_module(f.name.removesuffix(".proto").replace("/", ".") + "_pb2")
    pool = descriptor_pool.Default()
    out = []
    for s in doors.doors(fds)["services"]:
        for m in s["methods"]:
            desc = next(x for x in services[s["service"]].method if x.name == m["method"])
            path = "".join("[^/:]+" if part.startswith("{") else re.escape(part)
                           for part in re.split(r"(\{[^}]+\})", m["path"]))
            out.append((m["http"], re.compile(path), pool.FindMessageTypeByName(desc.input_type.lstrip("."))))
    return tuple(out)


def request_of(method: str, path: str):
    """The request message a typed route takes, by its method and a path of it (an approval plan's call); None for one
    that isn't typed."""
    return next((d for http, p, d in _routes() if http == method.upper() and p.fullmatch(path)), None)


def _approvals(conn) -> tuple[int, int, int]:
    from ..server import db
    seen = bad = 0
    rows = conn.execute(f"SELECT id, plan FROM approvals WHERE plan IS NOT NULL AND {_like('plan')}").fetchall()
    updates = []
    for r in rows:
        seen += 1
        plan, changed, ok = db.loads(r["plan"], []) or [], False, True
        for call in plan:
            if not isinstance(call, dict) or not isinstance(call.get("body"), dict):
                continue
            d = request_of(str(call.get("method") or ""), str(call.get("path") or ""))
            if d is None:
                continue
            body, ch = moved(d, call["body"])
            if ch:
                ok = ok and _parses(d, body)        # as Allow's call parses it (routes.endpoint)
                call["body"], changed = body, True
        if not changed:
            continue
        if not ok:
            log.warning("approvals %d: a plan's body isn't its request once moved, left as it was", r["id"])
            bad += 1
            continue
        updates.append((db.dumps(plan), r["id"]))
    return seen, _update(conn, "approvals", "plan", ("id",), updates), bad


COLUMNS = {"post_blocks.body": _post_blocks, "pane_snapshots.content": _pane_snapshots,
           "approvals.plan": _approvals}


def move(conn) -> dict[str, dict]:
    """Every stored column on the Refs (db._migrate_data, each start): for each, the rows it looked at (those holding
    text an old shape has), moved, left as they were since they still don't parse, and its seconds."""
    out = {}
    for name, fn in COLUMNS.items():
        t = time.monotonic()
        seen, done, bad = fn(conn)
        out[name] = {"seen": seen, "moved": done, "bad": bad, "seconds": round(time.monotonic() - t, 3)}
        if done or bad:
            log.warning("TYPES-20: %s: %d rows moved onto the Refs, %d left (%d looked at, %.1f s)", name, done, bad,
                        seen, out[name]["seconds"])
    return out
