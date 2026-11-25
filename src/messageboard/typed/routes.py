"""Core's web routes from the .proto files (TYPES-4, docs/dev/types.md): each method that core implements gets the route
its doors give it (doors.py), taking and answering protobuf's standard JSON, checked by protovalidate on the way in.
Since the switch (TYPES-12) they're /v1 (server/v1/__init__.py), beside the routes that stay plain there.

A route builds the method's request from the body (POST, PATCH) or the query (GET, DELETE) and its path's variables
(each given as text: a Ref's id when it's shaped as one, else its name, as from_text says). A call whose path ends in a
named kind's id has a twin by its name (TYPES-20, doors.py's `twin`): `GET …/tasks:get?task=MB-12`, the reference
in the query or, for a POST or PATCH, the body. It refuses one that doesn't parse (400) or doesn't validate (422, each
violation's field and words), checks the method's callers (people, agents, nodes: options.proto), and hands the
request to its implementation, whose answer is the method's response message. A request with no `workspace` is the
caller's own (your todos), with no workspace check."""

from __future__ import annotations

import inspect
import re
import sqlite3
from functools import cache
from dataclasses import dataclass
from datetime import date
from typing import Callable

import anyio
import protovalidate
from fastapi import APIRouter, Depends, Request, Response
from fastapi.responses import JSONResponse
from google.protobuf import descriptor_pb2, json_format, symbol_database

from buf.validate import validate_pb2
from pointman.v1 import options_pb2

from ..server import node_binding
from ..server.answer import ROWS, Rows
from ..server.v1.common import ApiError, Workspace, caller, conn, workspace
from . import refs
from .doors import descriptors, doors
from .jsonout import as_json


@cache
def _reserved_names(descriptor) -> frozenset[str]:
    proto = descriptor_pb2.DescriptorProto()
    descriptor.CopyToProto(proto)
    return frozenset(proto.reserved_name)


def without_reserved_fields(value, descriptor):
    """Retired proto names are ignored, never interpreted as their replacement; other unknown keys stay errors."""
    if not isinstance(value, dict):
        return value
    fields = {f.json_name: f for f in descriptor.fields}
    fields.update(descriptor.fields_by_name)
    out = {}
    for name, given in value.items():
        if name in _reserved_names(descriptor):
            continue
        field = fields.get(name)
        if field is not None and field.message_type is not None:
            sub = field.message_type
            if sub.GetOptions().map_entry:
                target = sub.fields_by_name["value"].message_type
                if target is not None and isinstance(given, dict):
                    given = {k: without_reserved_fields(v, target) for k, v in given.items()}
            elif field.is_repeated and isinstance(given, list):
                given = [without_reserved_fields(v, sub) for v in given]
            else:
                given = without_reserved_fields(given, sub)
        out[name] = given
    return out


@dataclass
class Call:
    """What an implementation gets beside its request: the HTTP request, the connection, the workspace (None for a call
    outside one, whose request has no `workspace`) and its caller."""
    request: Request
    c: sqlite3.Connection
    w: Workspace | None   # None for a request with no workspace (your own todos: /me)
    p: object

    @property
    def ctx(self):
        return self.request.app.state.ctx

    def machine(self) -> tuple[str, str | None]:
        """The caller's own machine and its folder there, for a method marked `from_machine` (options.proto): the
        session its node vouches for says which (node_binding.origin), never the request. Refused when core can't tell."""
        found = node_binding.origin(self.c, self.ctx.principal_for_token, self.p.member_id, self.request.headers)
        if found is None:
            raise ApiError(403, "forbidden", "this works on your own machine, and core can't tell which machine this "
                                             "call comes from: only from a Claude Code session your node started (is "
                                             "its node running?)")
        return found


def kind_of(p) -> int:
    """The caller as options.proto's Caller: a person through an app (or a node reading as its machine's owner,
    v1/common.py reads_as_owner), a node (node_binding's one rule: a node token, or a daemon's with no kind), or an
    agent."""
    return 1 if p.token_kind == "app" or p.reads_for else 3 if node_binding.is_node(p) else 2


def not_theirs(req, caller: int) -> str | None:
    """A field the request sets that only other callers may set (options.proto `set_by`: a post's `as_extension`,
    the node's, EXT-83): its name, so the call is refused, whichever door it came through."""
    for f, _ in req.ListFields():
        by = list(f.GetOptions().Extensions[options_pb2.set_by])
        if by and caller not in by:
            return f.name
    return None


def message(full_name: str):
    """The generated class of a message, by its full name (.pointman.v1.CreatePostRequest)."""
    return symbol_database.Default().GetSymbol(full_name.lstrip("."))


def enum_prefix(enum) -> str:
    """What every value of an enum starts with (Priority: PRIORITY_), the part people leave off (`--priority high`)."""
    return re.sub(r"(?<!^)(?=[A-Z])", "_", enum.name).upper() + "_"


def from_text(field, text: str):
    """A path or query value, given as text, as its field's JSON: a Ref as {"id"} when the text is shaped as an id
    (task_412), else as {"name"} (MB-12, a leading @ or # off); a date as YYYY-MM-DD; true or false, numbers and enums
    (done or CATEGORY_DONE) as themselves. Anything else is left as text, for the parse or the check to refuse."""
    m = field.message_type
    if m is None:
        if field.type == field.TYPE_BOOL:
            return {"true": True, "false": False, "1": True, "0": False}.get(text.lower(), text)
        if field.enum_type is not None:
            prefix = enum_prefix(field.enum_type)
            names = {v.name for v in field.enum_type.values}
            return text if text in names else prefix + text.upper() if prefix + text.upper() in names else text
        if field.cpp_type in (field.CPPTYPE_INT32, field.CPPTYPE_UINT32, field.CPPTYPE_DOUBLE, field.CPPTYPE_FLOAT):
            try:
                return float(text) if field.cpp_type in (field.CPPTYPE_DOUBLE, field.CPPTYPE_FLOAT) else int(text)
            except ValueError:
                return text
        return text
    if m.full_name == "google.type.Date":
        if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", text):
            return text
        try:
            d = date.fromisoformat(text)
        except ValueError:
            return text
        return {"year": d.year, "month": d.month, "day": d.day}
    if m.full_name in refs.named() or (m.name.endswith("Ref") and [f.name for f in m.fields] == ["id"]):
        # a Ref: an id is shaped as one (task_412); anything else is its name (MB-12), for a kind that has one
        if "name" not in m.fields_by_name or re.fullmatch(r"[a-z]+_[0-9]+", text):
            return {"id": text}
        return {"name": text.lstrip("@#")}
    # its own oneofs, not the one proto3 makes for each `optional` field (_body)
    members = [f for o in m.oneofs if not (len(o.fields) == 1 and o.name == "_" + o.fields[0].name) for f in o.fields]
    if not members:   # neither an id nor a oneof: the text, for the parse to refuse (400)
        return text
    for f in members:   # an id first: its prefix says which (mem_7 would match a handle's pattern too)
        prefix = f.message_type.GetOptions().Extensions[options_pb2.id_prefix] if f.message_type else ""
        if prefix and text.startswith(prefix + "_"):
            return {f.json_name: {"id": text}}
    for f in members:
        if f.message_type is None:
            rules = f.GetOptions().Extensions[validate_pb2.field]
            if not rules.string.pattern or re.match(rules.string.pattern, text):
                return {f.json_name: text}
    strings = [f for f in members if f.message_type is None]
    return {(strings or members)[0].json_name: text if strings else {"id": text}}


def from_query(fields: dict, params) -> dict:
    """A GET's or DELETE's query as its request's JSON: each value as its field's type (from_text), a repeated field's
    every value (?sections=rings&sections=todos), and a list's page as `after` and `limit` (doors.py). A request with
    no `page` has its own `after` or `limit` (ListEvents' cursor, GetThread's limit), taken as its other fields are.
    A reference is under its field's name, either half, which its shape says (from_text: `task=MB-12`,
    `task=task_412`)."""
    given = dict(params)
    page = {k: given.pop(k) for k in ("after", "limit") if k in given} if "page" in fields else {}
    if page:
        given["page"] = {**page, **({"limit": int(page["limit"])} if page.get("limit", "").isdigit() else {})}
    for name, value in list(given.items()):
        f = fields.get(name) or next((g for g in fields.values() if g.json_name == name), None)
        if f is not None and isinstance(value, str):
            given.pop(name)
            given[f.json_name] = ([from_text(f, v) for v in params.getlist(name)] if f.is_repeated
                                  else from_text(f, value))
    return given


def violations(e: protovalidate.ValidationError) -> list[dict]:
    """Each broken rule's field and words; a message's own rule (a oneof of fields: CreatePane's `extension` or
    `call`) names none."""
    return [{"field": ".".join(el.field_name for el in v.proto.field.elements) if v.proto.field is not None else "",
             "message": v.proto.message} for v in e.violations]


def all_impls() -> dict[str, Callable]:
    """Every implemented call: each module of this package with an IMPLS ({"PostService.CreatePost": fn}), so an area
    adds its own module and nothing else (TYPES-5)."""
    import importlib
    import pkgutil

    from .. import typed

    out: dict[str, Callable] = {}
    for m in sorted(pkgutil.iter_modules(typed.__path__), key=lambda m: m.name):
        mod = importlib.import_module(f"{typed.__name__}.{m.name}")
        for name, fn in getattr(mod, "IMPLS", {}).items():
            if name in out:
                raise RuntimeError(f"{name} is implemented twice: in {m.name} and before it")
            out[name] = fn
    return out


def router(impls: dict[str, Callable]) -> APIRouter:
    """The routes of every method in `impls` ({"PostService.CreatePost": fn(request, Call) -> response}), as /v1's app
    has them: a door's path without its /v1."""
    r = APIRouter()
    methods = {f"{s['service']}.{m['method']}": (s, m) for s in doors(descriptors())["services"] for m in s["methods"]}
    services = {svc.name: svc for f in descriptors().file if f.package == "pointman.v1" for svc in f.service}
    for name, fn in impls.items():
        s, m = methods[name]
        desc = next(x for x in services[s["service"]].method if x.name == m["method"])
        handle = endpoint(desc, m, fn)
        r.add_api_route(served(m["path"].removeprefix("/v1")), handle, methods=[m["http"]], name=name,
                        summary=m["doc"] or None)
        if m["twin"]:   # the same call by a name, the reference in the query or the body (TYPES-20)
            r.add_api_route(served(m["twin"].removeprefix("/v1")), handle, methods=[m["http"]], name=f"{name} by name",
                            summary=m["doc"] or None)
    return r


def served(path: str) -> str:
    """A door's path as FastAPI takes it: a field of a field (AIP-134's {block.id}) as {block__id}."""
    return re.sub(r"\{(\w+)\.(\w+)\}", r"{\1__\2}", path)


def nobody():
    """The principal of a call for anyone: none, whatever token comes with it."""
    return None


def endpoint(desc, door: dict, fn: Callable):
    req_cls, callers = message(desc.input_type), door["callers"]
    fields = {f.name: f for f in req_cls.DESCRIPTOR.fields}
    # a call for anyone (a new device's sign-in) takes no token, and its call is /v1's own, so its wrong codes count
    # against the address there as /v1's do; it's called with no principal (Call.p None)
    anyone = "anyone" in callers
    allowed = {{"people": 1, "agents": 2, "nodes": 3}[c] for c in callers if c != "anyone"}

    async def handle(request: Request, response: Response, p=Depends(nobody if anyone else caller),
                     c: sqlite3.Connection = Depends(conn)):
        if not anyone and kind_of(p) not in allowed:
            raise ApiError(403, "forbidden", f"{door['method']} is for {' and '.join(callers)}")
        if door["http"] in ("POST", "PATCH"):
            try:
                given = await request.json() if await request.body() else {}
            except ValueError:
                raise ApiError(400, "invalid_request", "the body isn't JSON") from None
            if not isinstance(given, dict):
                raise ApiError(400, "invalid_request", f"the body is a {req_cls.DESCRIPTOR.name} object")
        else:
            given = from_query(fields, request.query_params)
        for var, value in request.path_params.items():
            outer, _, inner = var.partition("__")
            f = fields.get(outer)
            sub = f.message_type.fields_by_name.get(inner) if f is not None and inner and f.message_type else None
            if f is None or (inner and sub is None):
                raise ApiError(500, "internal", f"{door['path']} names {var}, which the request hasn't")
            if inner:   # the resource's own id, in the path: the path's, whatever the body says
                if not isinstance(given.setdefault(f.json_name, {}), dict):
                    raise ApiError(400, "invalid_request", f"{f.json_name}: a {f.message_type.name} object")
                if inner == "id" and f.message_type.full_name in refs.named():   # (a name there finds it too)
                    given[f.json_name].update(from_text(f, value))
                else:
                    given[f.json_name][sub.json_name] = from_text(sub, value)
            else:
                given[f.json_name] = from_text(f, value)
        try:
            req = json_format.ParseDict(without_reserved_fields(given, req_cls.DESCRIPTOR), req_cls())
        except json_format.ParseError as e:
            raise ApiError(400, "invalid_request", str(e)) from None
        try:
            protovalidate.validate(req)
        except protovalidate.ValidationError as e:
            raise ApiError(422, "invalid_request", "; ".join(f"{v['field']}: {v['message']}" for v in violations(e)),
                           more={"violations": violations(e)}) from None
        if not anyone and (theirs := not_theirs(req, kind_of(p))):
            by = req.DESCRIPTOR.fields_by_name[theirs].GetOptions().Extensions[options_pb2.set_by]
            who = " and ".join({1: "people", 2: "agents", 3: "nodes"}[c] for c in by)
            raise ApiError(403, "forbidden", f"{theirs}: only {who} set it")
        def call():
            # a call outside a workspace (`me/…` resources: your config, your themes) has no `workspace` field:
            # Call.w is None
            w = workspace(refs.workspace_key(c, p, req.workspace), p=p, c=c) if "workspace" in fields else None
            return refs.called(fn, req, Call(request, c, w, p))

        read = ROWS.set(Rows())   # what the answer reads, for its Linked to take (TYPES-15)
        try:
            if inspect.iscoroutinefunction(fn):   # an async implementation (a long poll), on the event loop
                out = await call()
            else:
                # a sync one in a worker thread, as FastAPI ran /v1's sync routes: its reads never hold up the loop
                # (the stream, every other call), and one that waits on the loop can (RunCommand's /config update,
                # /themes new: v1people, thread 20439 [20905])
                out = await anyio.to_thread.run_sync(call)
                if inspect.isawaitable(out):
                    out = await out
        finally:
            ROWS.reset(read)
        answer = JSONResponse(as_json(out), status_code=201 if door["method"].startswith("Create") else 200)
        for k, v in response.headers.items():   # what its dependencies set, as on /v1: caller's RateLimit-Limit, -Remaining
            if k not in ("content-length", "content-type"):
                answer.headers[k] = v
        return answer

    handle.__name__ = door["method"]
    return handle
