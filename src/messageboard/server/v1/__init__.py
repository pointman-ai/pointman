"""API v1 (docs/dev/api-v1.md): one versioned API that the apps, `mb`, MCP and the nodes all use.

Mounted at /v1 beside today's /api, which keeps working until the apps have moved. Its OpenAPI spec
(/v1/openapi.json) is the contract; the apps' clients are generated from it.
"""

from fastapi import Depends, FastAPI
from fastapi.middleware.cors import CORSMiddleware

from ... import __version__
from ...env import env
from . import agents, approvals, commands, config, conversations, docs, engage, events, extensions, extfiles, files, github, health, integrations, items, jobs, launch, mcp_servers, memories, needs, panes, people, permissions, pins, project_files, relays, secrets, syncs, terminals, themes, today, usage, workflows
from . import common
from .common import install_errors

API_VERSION = "1.0.0-alpha"


def operation_id(route) -> str:
    """A route's function name in camelCase (list_threads -> listThreads): the generated clients'
    method names."""
    head, *rest = route.name.split("_")
    return head + "".join(w.title() for w in rest)


def build(ctx) -> FastAPI:
    app = FastAPI(title="Pointman API", version=API_VERSION, openapi_url="/openapi.json", docs_url="/docs",
                  redoc_url=None, servers=[{"url": "/v1"}], root_path_in_servers=False,
                  generate_unique_id_function=operation_id, description=f"Core {__version__}. Ids are opaque strings; errors are "
                  "`{\"error\": {\"code\", \"message\"}}`; lists page with `after` and `next`. Every number "
                  "in a body is finite and within ±2^53.", dependencies=[Depends(common.bounded)])
    app.state.ctx = ctx
    if origins := [o.strip().rstrip("/") for o in (env("CORS_ORIGINS") or "").split(",") if o.strip()]:
        # web pages that call /v1 from the browser (MB_CORS_ORIGINS, none by default): the console at
        # https://console.pointman.ai sends a bearer token, never cookies
        app.add_middleware(CORSMiddleware, allow_origins=origins, allow_methods=["GET", "POST", "PUT", "PATCH", "DELETE"],
                           allow_headers=["Authorization", "Content-Type"], allow_credentials=False)
    common.reset_limits()        # a new core starts with full buckets (tests make many, with the same token ids)
    install_errors(app)
    app.include_router(people.router)
    app.include_router(conversations.router)
    app.include_router(commands.router)
    app.include_router(files.router)
    app.include_router(events.router)
    app.include_router(agents.router)
    app.include_router(secrets.router)
    app.include_router(extfiles.router)
    app.include_router(jobs.router)
    app.include_router(items.router)
    app.include_router(health.router)
    app.include_router(project_files.router)
    app.include_router(workflows.router)
    app.include_router(syncs.router)
    app.include_router(usage.router)
    app.include_router(extensions.router)
    app.include_router(github.router)
    app.include_router(docs.router)
    app.include_router(integrations.router)
    app.include_router(terminals.router)
    app.include_router(permissions.router)
    app.include_router(panes.router)
    app.include_router(config.router)
    app.include_router(themes.router)
    app.include_router(today.router)
    app.include_router(launch.router)
    app.include_router(needs.router)
    app.include_router(engage.router)
    app.include_router(memories.router)
    app.include_router(pins.router)
    app.include_router(mcp_servers.router)
    app.include_router(approvals.router)
    app.include_router(relays.router)
    return app
