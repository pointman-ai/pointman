"""What the typed areas over today's /v1 share (TYPES-5): times, pages, members by handle, enums by their words, and
/v1's own checks said as the typed routes say theirs (422)."""

from __future__ import annotations

import sqlite3

import pydantic
from google.protobuf import json_format, struct_pb2, timestamp_pb2

from pointman.v1 import ids_pb2, people_pb2

from ..server.v1.common import ApiError


def stamp(at: str | float | None) -> timestamp_pb2.Timestamp | None:
    """/v1's RFC 3339 time (or unix seconds) as a Timestamp; None for none."""
    if at is None or at == "":
        return None
    t = timestamp_pb2.Timestamp()
    if isinstance(at, str):
        t.FromJsonString(at)
    else:
        t.FromNanoseconds(int(at * 1e9))
    return t


def page(req_page, default: int, most: int) -> tuple[str | None, int]:
    """A PageRequest as /v1's `after` and `limit`: the limit `default` unless given, refused past `most`."""
    limit = req_page.limit if req_page.HasField("limit") else default
    if not 1 <= limit <= most:
        raise ApiError(422, "invalid_request", f"page.limit: from 1 to {most}")
    return (req_page.after if req_page.HasField("after") else None), limit


def word(enum_value: int, enum_type) -> str:
    """An enum's value as /v1's word: Memory.KIND_FACT is "fact"."""
    name = enum_type.Name(enum_value)
    return name.split("_", 1)[1].lower() if name.startswith("KIND_") else name.lower()


def value(enum_type, word_: str | None, prefix: str = "KIND_") -> int:
    """/v1's word as an enum's value ("fact" is KIND_FACT); 0 for none, or a word it doesn't have."""
    if not word_:
        return 0
    name = prefix + word_.upper().replace("-", "_").replace(".", "_")
    return enum_type.Value(name) if name in enum_type.keys() else 0


def members(c: sqlite3.Connection, handles) -> tuple[dict[str, ids_pb2.MemberId], list[people_pb2.MemberSummary]]:
    """Members by handle (/v1 names people by handle; the types by MemberId), with what a pill draws of each."""
    wanted = sorted({h.lstrip("@") for h in handles if h})
    if not wanted:
        return {}, []
    rows = c.execute(f"SELECT id, handle, name, kind FROM members WHERE handle IN ({','.join('?' * len(wanted))})",
                     wanted).fetchall()
    ids, out = {}, []
    for r in rows:
        mid = ids_pb2.MemberId(value=f"mem_{r['id']}")
        ids[r["handle"]] = mid
        out.append(people_pb2.MemberSummary(id=mid, handle=r["handle"], name=r["name"] or r["handle"],
                                            kind=people_pb2.Member.KIND_AGENT if r["kind"] == "agent"
                                            else people_pb2.Member.KIND_PERSON))
    return ids, out


def checked(model, **fields):
    """A /v1 body built from a typed request: what /v1's own model refuses is a 422, as the typed checks are."""
    try:
        return model(**fields)
    except pydantic.ValidationError as e:
        first = e.errors()[0]
        where = ".".join(str(x) for x in first.get("loc", ()))
        raise ApiError(422, "invalid_request", f"{where}: {first.get('msg', 'invalid')}" if where else "invalid") from None


def handle_of(c: sqlite3.Connection, ref) -> str | None:
    """A MemberRef as /v1's handle: its handle, or its id's; None when unset or no one has that id."""
    kind = ref.WhichOneof("kind")
    if kind == "handle":
        return ref.handle.lstrip("@").lower()
    if kind == "id":
        row = c.execute("SELECT handle FROM members WHERE id = ?", (int(ref.id.value.split("_", 1)[1]),)).fetchone()
        return row["handle"] if row else None
    return None


def paged(items: list, id_of, req_page, default: int, most: int, order=None) -> tuple[list, str | None]:
    """A page of a list /v1 answers whole, in id order (`order` of an id; its number unless given): those after
    `after` (an id, the last page's `next`), at most `limit`, and the next page's `after` when there's more."""
    after, limit = page(req_page, default, most)
    order = order or (lambda i: int(i.rsplit("_", 1)[1]))
    if after is not None:
        try:
            items = [x for x in items if order(id_of(x)) > order(after)]
        except (ValueError, IndexError):
            raise ApiError(422, "invalid_request", "page.after: the `next` of the last page") from None
    return items[:limit], (id_of(items[limit - 1]) if len(items) > limit else None)


def json_value(v) -> struct_pb2.Value:
    """A JSON value as a google.protobuf.Value."""
    return json_format.ParseDict(v, struct_pb2.Value())


def plain(v: struct_pb2.Value):
    """A google.protobuf.Value as plain JSON, a whole number as an int (Value keeps every number as a double)."""
    def ints(x):
        if isinstance(x, float) and x.is_integer() and abs(x) <= 2 ** 53:
            return int(x)
        if isinstance(x, list):
            return [ints(y) for y in x]
        if isinstance(x, dict):
            return {k: ints(y) for k, y in x.items()}
        return x
    return ints(json_format.MessageToDict(v))


def paged_in_order(items: list, id_of, req_page, default: int, most: int) -> tuple[list, str | None]:
    """A page of a list /v1 answers whole in an order of its own (the latest used first, time order): those after
    the one `after` names (the last page's `next`), at most `limit`, and the next page's `after` when there's more."""
    after, limit = page(req_page, default, most)
    if after is not None:
        names = [id_of(x) for x in items]
        if after not in names:
            raise ApiError(422, "invalid_request", "page.after: the `next` of the last page")
        items = items[names.index(after) + 1:]
    return items[:limit], (id_of(items[limit - 1]) if len(items) > limit else None)


def seconds(d) -> float:
    """A Duration as /v1's seconds."""
    return d.ToTimedelta().total_seconds()


def duration(s: float | None):
    """/v1's seconds as a Duration; None for none."""
    if s is None:
        return None
    from google.protobuf import duration_pb2
    d = duration_pb2.Duration()
    d.FromNanoseconds(int(round(s * 1e9)))
    return d


def link(x, resp):
    """resp with its Linked: the summaries of everything it links, once each, as the caller may see them
    (convert.linked, every area's one rule). A call outside a workspace keeps the members it named."""
    if x.w is not None:
        from .convert import linked
        resp.linked.CopyFrom(linked(x, resp))
    return resp
