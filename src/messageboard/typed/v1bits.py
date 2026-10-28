"""What the typed areas over today's /v1 share (TYPES-5): times, pages, members by handle, enums by their words, and
/v1's own checks said as the typed routes say theirs (422)."""

from __future__ import annotations

import sqlite3

import pydantic
from google.protobuf import json_format, struct_pb2, timestamp_pb2

from pointman.v1 import refs_pb2, people_pb2

from ..server import answer
from ..server.v1.common import ApiError
from .convert import member_kind
from .jsonout import as_json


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


def members(c: sqlite3.Connection, handles) -> tuple[dict[str, refs_pb2.MemberRef], list[people_pb2.MemberSummary]]:
    """Members by handle (/v1 names people by handle; the types by MemberId), with what a pill draws of each."""
    wanted = sorted({h.lstrip("@") for h in handles if h})
    if not wanted:
        return {}, []
    have = answer.rows()     # those the answer read already (answer.py)
    known = {h: r for h, r in (have.by_handle(wanted) if have else {}).items()
             if r["kind"] != "agent" or "client_extension" in r.keys()}
    from ..server import agent_registry
    rest = [h for h in wanted if h not in known]
    rows = [*known.values(), *(c.execute(
        f"SELECT m.id, m.handle, m.name, m.kind, {agent_registry.member_client_columns()} FROM members m "
        f"{agent_registry.member_client_joins()} WHERE m.handle IN ({','.join('?' * len(rest))})",
        rest).fetchall() if rest else [])]
    ids, out = {}, []
    for r in rows:
        mid = refs_pb2.MemberRef(id=f"mem_{r['id']}")
        ids[r["handle"]] = mid
        out.append(people_pb2.MemberSummary(id=mid.id, handle=r["handle"], name=r["name"] or r["handle"],
                                            kind=member_kind(r["kind"])))
        if r["kind"] == "agent" and (client := r["client_extension"]):
            out[-1].client_extension.id = client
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
    if ref.name:
        return ref.name.lower()
    if ref.id:
        row = c.execute("SELECT handle FROM members WHERE id = ?", (int(ref.id.split("_", 1)[1]),)).fetchone()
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
    """A google.protobuf.Value as plain JSON, a whole number as an int (jsonout.py)."""
    return as_json(v)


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

