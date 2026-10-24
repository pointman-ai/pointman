"""MCP tools from the .proto files (TYPES-4, docs/dev/types.md): each call that core implements and agents may make
becomes a tool named and described by its doors (doors.py), its inputs the request's fields. A tool takes an id as its
text (post_19443) and a task as its id or ref (MB-12), and a post's blocks as words (each a text block) or blocks in
protobuf's JSON. The request is checked as the route checks it, and the implementation is the route's.

Tools see the caller's own workspace; the request's `workspace` is filled from it."""

from __future__ import annotations

import inspect
import json
import re
from types import SimpleNamespace
from typing import Any, Callable

import protovalidate
from google.protobuf import json_format
from mcp.server.mcpserver import Context
from mcp.server.mcpserver.exceptions import ToolError

from ..server.v1 import common as v1_common
from .doors import descriptors, doors
from .jsonout import as_json
from .routes import Call, message, violations

REF = re.compile(r"^[A-Z][A-Z0-9]{0,9}-[1-9][0-9]{0,8}$")


def pytype(t: str):
    """A tool input's Python type from its door type (doors.field_doc)."""
    if t.startswith("list of"):
        return list[Any]
    return {"integer": int, "number": float, "true or false": bool}.get(t, str)


def value(field, given):
    """One input as the request's JSON: an id as {"value"}, a ref as {"ref"} or {"id"}, a block's words as a text block."""
    m = field.message_type
    if m is None:
        return given
    names = [f.name for f in m.fields]
    if field.is_repeated:
        return [value_one(m, names, g) for g in given]
    return value_one(m, names, given)


def value_one(m, names, given):
    if isinstance(given, dict):
        return given
    if names == ["value"]:
        return {"value": given}
    if set(names) == {"id", "ref"}:
        return {"ref": given} if REF.match(str(given)) else {"id": {"value": given}}
    if m.name == "Block":
        return {"text": {"markdown": str(given)}}
    raise ToolError(f"{m.name}: give it as JSON")


def register(server, ctx, impls: dict[str, Callable], session) -> list[str]:
    """Add a tool for each call in `impls` that agents may make; `session(context)` gives (conn, principal, url) as the
    board's own tools have it, `ctx` is core's. Returns the tools' names."""
    services = {svc.name: svc for f in descriptors().file if f.package == "pointman.v1" for svc in f.service}
    names = []
    for s in doors(descriptors())["services"]:
        for door in s["methods"]:
            name = f"{s['service']}.{door['method']}"
            if name not in impls or not door["mcp"]:
                continue
            desc = next(x for x in services[s["service"]].method if x.name == door["method"])
            server.add_tool(tool(door, message(desc.input_type), impls[name], session, ctx), name=door["mcp"],
                            description=door["doc"])
            names.append(door["mcp"])
    return names


def tool(door: dict, req_cls, impl: Callable, session, core):
    fields = {f.name: f for f in req_cls.DESCRIPTOR.fields}
    inputs = [d for d in door["fields"] if d["name"] in fields and d["name"] != "workspace"]

    async def call(context: Context, **given):
        body = {fields[k].json_name: value(fields[k], v) for k, v in given.items() if v is not None}
        try:
            req = json_format.ParseDict(body, req_cls())
        except json_format.ParseError as e:
            raise ToolError(str(e)) from None
        async with session(context) as (conn, p, _):
            if "workspace" in fields:   # (a call outside one, `me/…`, has none)
                row = conn.execute("SELECT workspace_id FROM workspace_members WHERE member_id = ? ORDER BY workspace_id "
                                   "LIMIT 1", (p.member_id,)).fetchone()
                if row is None:
                    raise ToolError("you're not in a workspace")
                req.workspace.value = v1_common.encode("workspace", row[0])
            try:
                protovalidate.validate(req)
            except protovalidate.ValidationError as e:
                raise ToolError("; ".join(f"{v['field']}: {v['message']}" for v in violations(e))) from None
            w = v1_common.workspace(req.workspace.value, p=p, c=conn) if "workspace" in fields else None
            request = SimpleNamespace(app=SimpleNamespace(state=SimpleNamespace(ctx=core)))   # what the routes read
            try:
                out = impl(req, Call(request, conn, w, p))
            except v1_common.ApiError as e:
                raise ToolError(e.message) from None
            return json.dumps(as_json(out), ensure_ascii=False)

    params = [inspect.Parameter("context", inspect.Parameter.POSITIONAL_OR_KEYWORD, annotation=Context)]
    for d in inputs:
        t = pytype(d["type"])
        params.append(inspect.Parameter(d["name"], inspect.Parameter.KEYWORD_ONLY, annotation=t if d["required"] else t | None,
                                        default=inspect.Parameter.empty if d["required"] else None))
    call.__signature__ = inspect.Signature(params)
    call.__annotations__ = {p.name: p.annotation for p in params}
    call.__name__ = door["mcp"]
    return call
