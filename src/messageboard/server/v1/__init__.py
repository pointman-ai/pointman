"""The web API at /v1 (docs/dev/api-v1.md, docs/dev/types.md): since the switch (TYPES-12), the calls from the .proto
files (typed/), in protobuf's standard JSON. Its OpenAPI spec (/v1/openapi.json) is the contract; the apps' clients
are generated from it.

Beside them, what stays a plain route (PLAIN): the node's own (/v1/node, today's shapes until it's typed; app.py adds
its aliases of /api's node routes, and /v1/admin's of the server's admin routes, `mb` with an admin token), bytes (an
upload's content, an extension's package, your avatar), what another service shapes (GitHub's and workflows' hooks,
GitHub's redirects), sign-in's (/v1/auth) and core's health. This package's other routes are what the typed calls
answer through, no longer served themselves.
"""

from fastapi import APIRouter, Depends, FastAPI
from fastapi.middleware.cors import CORSMiddleware
from fastapi.openapi.docs import get_swagger_ui_html
from fastapi.routing import APIRoute

from ...env import env
from . import agents, approvals, commands, config, conversations, docs, engage, events, extensions, extfiles, extposts, files, github, health, integrations, items, jobs, launch, mcp_servers, memories, needs, oauth_clients, pairs, panes, people, permissions, pins, project_files, relays, secrets, syncs, terminals, themes, today, usage, workflows
from . import common
from .common import install_errors

API_VERSION = "2.0.0"      # the .proto's standard JSON, from the switch (TYPES-12)

MODULES = (people, conversations, commands, files, events, agents, secrets, extfiles, extposts, jobs, items, health,
           project_files, workflows, syncs, usage, extensions, github, docs, integrations, terminals, permissions, panes,
           config, themes, today, launch, needs, engage, memories, pins, mcp_servers, approvals, relays,
           oauth_clients, pairs)
# the routes that stay plain at /v1 (paths under it), beside every route under these
PLAIN = {("GET", "/health"), ("PUT", "/me/avatar"), ("GET", "/extensions/{ext}/package"),
         ("PUT", "/workspaces/{ws}/uploads/{upl}"), ("POST", "/hooks/github"), ("POST", "/hooks/w/{wid}/{secret}"),
         ("GET", "/github/app/new"), ("GET", "/github/app/created"), ("GET", "/github/installed"),
         ("POST", "/pair/claim"), ("GET", "/pair/claim/{claim}")}
PLAIN_UNDER = ("/node/", "/auth/")


def plain(method: str, path: str) -> bool:
    return (method, path) in PLAIN or path.startswith(PLAIN_UNDER)


def plain_routes() -> APIRouter:
    """This package's routes that stay plain (PLAIN), each as it is."""
    r = APIRouter()
    for m in MODULES:
        r.routes.extend(x for x in m.router.routes
                        if isinstance(x, APIRoute) and any(plain(method, x.path) for method in x.methods))
    return r


def build(ctx, impls) -> FastAPI:
    """/v1: the typed calls of `impls` (typed/routes.py) and the plain routes beside them."""
    from ...typed import openapi, routes as typed_routes

    app = FastAPI(title="Pointman API", version=API_VERSION, openapi_url=None, docs_url=None, redoc_url=None,
                  dependencies=[Depends(common.bounded)])     # every number in a body finite and within ±2^53
    app.state.ctx = ctx
    if origins := [o.strip().rstrip("/") for o in (env("CORS_ORIGINS") or "").split(",") if o.strip()]:
        # web pages that call /v1 from the browser (MB_CORS_ORIGINS, none by default): the console at
        # https://console.pointman.ai sends a bearer token, never cookies
        app.add_middleware(CORSMiddleware, allow_origins=origins, allow_methods=["GET", "POST", "PUT", "PATCH", "DELETE"],
                           allow_headers=["Authorization", "Content-Type"], allow_credentials=False)
    common.reset_limits()        # a new core starts with full buckets (tests make many, with the same token ids)
    install_errors(app)
    app.include_router(typed_routes.router(impls))
    app.include_router(plain_routes())
    document = openapi.spec(impls, API_VERSION)
    app.add_api_route("/openapi.json", lambda: document, methods=["GET"], include_in_schema=False)
    app.add_api_route("/docs", lambda: get_swagger_ui_html(openapi_url="/v1/openapi.json", title="Pointman API"),
                      methods=["GET"], include_in_schema=False)
    return app
