"""Core's web routes from the .proto files (TYPES-4, docs/dev/types.md): each method that core implements gets the route
its doors give it (doors.py), taking and answering protobuf's standard JSON, checked by protovalidate on the way in.
Until the switch (TYPES-12) they're served under /next, beside today's /v1, so nothing changes for anyone.

A route builds the method's request from the body (POST, PATCH) or the query (GET, DELETE) and its path's variables
(an id's path variable fills that id's `value`), refuses one that doesn't parse (400) or doesn't validate (422, each
violation's field and words), checks the method's callers (people, agents, nodes: options.proto), and hands the
request to its implementation, whose answer is the method's response message."""

from __future__ import annotations

import inspect
import sqlite3
from dataclasses import dataclass
from typing import Callable

import protovalidate
from fastapi import APIRouter, Depends, FastAPI, Request
from fastapi.responses import JSONResponse
from google.protobuf import json_format, symbol_database

from ..server import node_binding
from ..server.v1.common import ApiError, Workspace, bounded, caller, conn, install_errors, workspace
from .doors import descriptors, doors

PREFIX = "/next"


@dataclass
class Call:
    """What an implementation gets beside its request: the HTTP request, the connection, the workspace (None for a call
    outside one, whose request has no `workspace`) and its caller."""
    request: Request
    c: sqlite3.Connection
    w: Workspace | None
    p: object

    @property
    def ctx(self):
        return self.request.app.state.ctx


def kind_of(p) -> int:
    """The caller as options.proto's Caller: a person through an app, a node (node_binding's one rule: a node token, or
    a daemon's with no kind), or an agent."""
    return 1 if p.token_kind == "app" else 3 if node_binding.is_node(p) else 2


def message(full_name: str):
    """The generated class of a message, by its full name (.pointman.v1.CreatePostRequest)."""
    return symbol_database.Default().GetSymbol(full_name.lstrip("."))


def is_id(field) -> bool:
    """An id's field: a message that's only its text `value` (ids.proto), given in a path or query as that text."""
    m = field.message_type
    return m is not None and [f.name for f in m.fields] == ["value"]


def violations(e: protovalidate.ValidationError) -> list[dict]:
    return [{"field": ".".join(el.field_name for el in v.proto.field.elements), "message": v.proto.message}
            for v in e.violations]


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


def build(ctx, impls: dict[str, Callable]) -> FastAPI:
    """The app core mounts at /next: the routes of `impls`, with /v1's errors ({"error": {code, message}})."""
    app = FastAPI(title="Pointman API, from the .proto files", openapi_url=None, docs_url=None, redoc_url=None,
                  dependencies=[Depends(bounded)])   # every number in a body finite and within ±2^53, as /v1
    app.state.ctx = ctx
    install_errors(app)
    app.include_router(router(impls))
    from .openapi import spec   # (it reads the doors too)
    document = spec(impls)
    app.add_api_route("/openapi.json", lambda: document, methods=["GET"], include_in_schema=False)
    return app


def router(impls: dict[str, Callable]) -> APIRouter:
    """The routes of every method in `impls` ({"PostService.CreatePost": fn(request, Call) -> response})."""
    r = APIRouter()
    methods = {f"{s['service']}.{m['method']}": (s, m) for s in doors(descriptors())["services"] for m in s["methods"]}
    services = {svc.name: svc for f in descriptors().file for svc in f.service}
    for name, fn in impls.items():
        s, m = methods[name]
        desc = next(x for x in services[s["service"]].method if x.name == m["method"])
        r.add_api_route(m["path"], endpoint(desc, m, fn), methods=[m["http"]], name=name, summary=m["doc"] or None)
    return r


def endpoint(desc, door: dict, fn: Callable):
    req_cls, callers = message(desc.input_type), door["callers"]
    fields = {f.name: f for f in req_cls.DESCRIPTOR.fields}
    if "anyone" in callers:   # (no token: sign-in's calls, served once their limits are reviewed: options.proto)
        raise RuntimeError(f"{door['method']} is for anyone, which /next doesn't serve yet")
    allowed = {{"people": 1, "agents": 2, "nodes": 3}[c] for c in callers}

    async def handle(request: Request, p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
        if kind_of(p) not in allowed:
            raise ApiError(403, "forbidden", f"{door['method']} is for {' and '.join(callers)}")
        if door["http"] in ("POST", "PATCH"):
            try:
                given = await request.json() if await request.body() else {}
            except ValueError:
                raise ApiError(400, "invalid_request", "the body isn't JSON") from None
            if not isinstance(given, dict):
                raise ApiError(400, "invalid_request", f"the body is a {req_cls.DESCRIPTOR.name} object")
        else:   # the query: an id as its text, and a list's page as `after` and `limit` (doors.py)
            given = dict(request.query_params)
            page = {k: given.pop(k) for k in ("after", "limit") if k in given}
            if page and "page" in fields:
                given["page"] = {**page, **({"limit": int(page["limit"])} if page.get("limit", "").isdigit() else {})}
            for name, value in list(given.items()):
                f = fields.get(name) or next((g for g in fields.values() if g.json_name == name), None)
                if f is not None and is_id(f):
                    given[f.json_name] = {"value": value}
        for var, value in request.path_params.items():
            f = fields.get(var)
            if f is None:
                raise ApiError(500, "internal", f"{door['path']} names {var}, which the request hasn't")
            given[f.json_name] = {"value": value} if f.message_type is not None else value
        try:
            req = json_format.ParseDict(given, req_cls())
        except json_format.ParseError as e:
            raise ApiError(400, "invalid_request", str(e)) from None
        try:
            protovalidate.validate(req)
        except protovalidate.ValidationError as e:
            raise ApiError(422, "invalid_request", "; ".join(f"{v['field']}: {v['message']}" for v in violations(e)),
                           more={"violations": violations(e)}) from None
        # a call outside a workspace (`me/…` resources: your config, your themes) has no `workspace` field: Call.w is None
        w = workspace(req.workspace.value, p=p, c=c) if "workspace" in fields else None
        out = fn(req, Call(request, c, w, p))
        if inspect.isawaitable(out):   # an implementation may be async (a long poll)
            out = await out
        return JSONResponse(json_format.MessageToDict(out), status_code=201 if door["method"].startswith("Create") else 200)

    handle.__name__ = door["method"]
    return handle
