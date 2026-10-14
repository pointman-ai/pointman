"""The workspace's MCP servers on /v1 (mcp_servers.py; James, thread 9927 [10559]): owners and admins list, add,
edit and remove them, from the apps and `pointman mcp-servers`, and sign in to an OAuth one. Each node gets the
servers on its machine (GET /v1/node/agent/mcp-servers), its secrets as seals to it alone."""

from __future__ import annotations

import asyncio
import sqlite3
import time

from fastapi import APIRouter, Depends, Query, Request

from .. import audit, extension_releases, mcp_servers, node_binding, oauth, sessions
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, encode, iso, workspace
from .conversations import actor
from .models import ExtensionSignInOut, McpServerFields, McpServerIn, McpServerOut, McpServerSignIn

router = APIRouter()
SIGN_IN_WAIT = 20        # seconds a sign-in waits for its node's link, as an extension's does


def owner(w: Workspace, p) -> None:
    if w.role not in ("owner", "admin") or p.kind != "human":
        raise ApiError(403, "forbidden", "only a workspace's owners and admins set up its MCP servers (an agent asks "
                                         "for one with request_access)")


def out(c: sqlite3.Connection, s: dict, person_id: int) -> McpServerOut:
    return McpServerOut(name=s["name"], transport=s["transport"], url=s["url"], command=s["command"], args=s["args"],
                        headers=s["headers"], env=s["env"], auth=s["auth"], agents=s["agents"], nodes=s["nodes"],
                        signed_in=mcp_servers.signed_in(c, s, oauth.person_of(c, person_id)),
                        created_at=iso(s["created_at"]), updated_at=iso(s["updated_at"]))


def refused(e: Exception) -> ApiError:
    if isinstance(e, mcp_servers.NotFound):
        return ApiError(404, "not_found", str(e))
    if isinstance(e, mcp_servers.Conflict):
        return ApiError(409, "conflict", str(e))
    return ApiError(400, "invalid_request", str(e))


def given(body: McpServerFields) -> dict:
    """Only the fields sent: an edit changes those alone."""
    return {k: getattr(body, k) for k in body.model_fields_set if k in mcp_servers.FIELDS}


@router.get("/workspaces/{ws}/mcp-servers", response_model=list[McpServerOut], tags=["mcp"])
def list_mcp_servers(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """The workspace's MCP servers, by name: what each is, which agents and nodes it's for, and (OAuth) whether
    you're signed in to it on each machine. Owners and admins."""
    owner(w, p)
    return [out(c, s, p.member_id) for s in mcp_servers.listing(c, w.id)]


@router.post("/workspaces/{ws}/mcp-servers", response_model=McpServerOut, status_code=201, tags=["mcp"])
def add_mcp_server(body: McpServerIn, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
                   c: sqlite3.Connection = Depends(conn)):
    """A new MCP server for the workspace's agents. Its headers (http) or env (stdio) name vault secrets you may
    use (secret:NAME), never values. Left out, `nodes` is "all" and `agents` the agents granted its name before
    (Allow, request_access): those grants are this server's from now on. Each node with an agent it's for writes
    that agent's MCP config again and restarts its session when it's next idle."""
    owner(w, p)
    registry = getattr(request.app.state.ctx, "registry", None)
    taken = set(extension_releases.manifests(registry, c, workspace_id=w.id))
    try:
        with core_db.transaction(c):
            s = mcp_servers.create(c, w.id, p.member_id, body.name, given(body), taken=taken)
            audit.by(c, p, "mcp_server.add", s["name"], {"transport": s["transport"], "auth": s["auth"],
                                                         "agents": s["agents"], "nodes": s["nodes"],
                                                         "from_grants": s["granted"]}, w.id)
    except (mcp_servers.Invalid, mcp_servers.Conflict) as e:
        raise refused(e) from None
    return out(c, s, p.member_id)


@router.patch("/workspaces/{ws}/mcp-servers/{name}", response_model=McpServerOut, tags=["mcp"])
def edit_mcp_server(name: str, body: McpServerFields, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn)):
    """Change a server: each field sent replaces the one there whole (`headers` all of them). Its name stays. The
    agents it was for and is for now restart with it when each is next idle."""
    owner(w, p)
    try:
        with core_db.transaction(c):
            before = mcp_servers.get(c, w.id, name)
            s = mcp_servers.edit(c, w.id, p.member_id, name, given(body))
            audit.by(c, p, "mcp_server.edit", name, {k: {"was": before[k], "now": s[k]} for k in mcp_servers.FIELDS
                                                     if before[k] != s[k]}, w.id)
    except (mcp_servers.Invalid, mcp_servers.NotFound) as e:
        raise refused(e) from None
    return out(c, s, p.member_id)


@router.delete("/workspaces/{ws}/mcp-servers/{name}", status_code=204, tags=["mcp"])
def remove_mcp_server(name: str, w: Workspace = Depends(workspace), p=Depends(actor),
                      c: sqlite3.Connection = Depends(conn)):
    """Remove a server: the agents it was for restart without it when each is next idle. Its secrets stay in the
    vault, and OAuth sign-ins with it."""
    owner(w, p)
    try:
        with core_db.transaction(c):
            s = mcp_servers.remove(c, w.id, name)
            audit.by(c, p, "mcp_server.remove", name, {"transport": s["transport"], "agents": s["agents"],
                                                       "nodes": s["nodes"]}, w.id)
    except mcp_servers.NotFound as e:
        raise refused(e) from None


def _queue_sign_in(c: sqlite3.Connection, w: Workspace, p, name: str, machine: str | None) -> int:
    s = mcp_servers.get(c, w.id, name)
    if s["auth"] != "oauth":
        raise mcp_servers.Invalid(f"{name} isn't signed in to: its auth is {s['auth']}")
    on = mcp_servers.nodes_of(c, s)
    if machine:
        if machine not in on:
            raise mcp_servers.Invalid(f"machine: {name} is on {', '.join(on) or 'no machine'}, not {machine}")
    else:
        if not on:
            raise mcp_servers.Conflict(f"{name} is on no machine: give it nodes first")
        left = [m for m in on if m not in oauth.signed_in_on(c, name, oauth.person_of(c, p.member_id))]
        if len(on) > 1 and len(left) != 1:
            raise mcp_servers.Invalid(f"machine: {name} is on {', '.join(on)}; say which")
        machine = left[0] if len(on) > 1 else on[0]
    t = core_db.now()
    with core_db.transaction(c):
        rid = c.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, workspace_id,
                                                 created_at, updated_at)
                           VALUES ('oauth_start', ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (core_db.dumps({"extension": name, "person": p.handle, "started_by": p.handle}),
                         p.handle, p.member_id, machine, w.id, t, t)).fetchone()[0]
        audit.by(c, p, "mcp_server.sign_in", name, {"machine": machine}, w.id)
    return rid


@router.post("/workspaces/{ws}/mcp-servers/{name}/sign-in", response_model=ExtensionSignInOut, status_code=201,
             tags=["mcp"])
async def sign_in_mcp_server(name: str, body: McpServerSignIn, request: Request, w: Workspace = Depends(workspace),
                             p=Depends(actor)):
    """Sign in to an OAuth server, for you (your agents use your sign-in), on one of its machines: as an `mcp`
    extension's sign-in, its node makes the link (`open` with `url`, within 20 seconds; else `starting`, and
    follow `job`). With no machine, the one it's on, or of several the one you aren't signed in on yet. Once it's
    done, the list's `signed_in` has that machine. Any member signs in for themselves, not only owners."""
    if p.token_kind != "app" or p.kind != "human" or w.role == "guest":
        raise ApiError(403, "forbidden", "a person signs in from an app or `pointman`, never an agent or a guest")
    db_path = request.app.state.ctx.db_path

    def own(fn):
        c = core_db.connect(db_path)
        try:
            return fn(c)
        finally:
            c.close()

    machine = sessions.clean_machine(body.machine) if body.machine else None
    try:
        rid = await asyncio.to_thread(own, lambda c: _queue_sign_in(c, w, p, name, machine))
    except (mcp_servers.Invalid, mcp_servers.Conflict, mcp_servers.NotFound) as e:
        raise refused(e) from None
    get = lambda c: c.execute("SELECT status, message, result FROM requests WHERE id = ?", (rid,)).fetchone()  # noqa: E731
    deadline = time.monotonic() + SIGN_IN_WAIT
    while True:
        req = await asyncio.to_thread(own, get)
        if req["status"] in ("done", "failed", "cancelled") or time.monotonic() >= deadline:
            break
        await asyncio.sleep(0.25)
    url = (core_db.loads(req["result"], {}) or {}).get("url")
    state = "open" if req["status"] == "done" and url else \
        "failed" if req["status"] in ("done", "failed", "cancelled") else "starting"
    return ExtensionSignInOut(state=state, job=encode("job", rid), url=url,
                              error=(req["message"] or "the node gave no link") if state == "failed" else None)


# ---------------------------------------------------------------- a node's


@router.get("/node/agent/mcp-servers", include_in_schema=False)
def node_mcp_servers(machine: str = Query(min_length=1, max_length=64), p=Depends(caller),
                     c: sqlite3.Connection = Depends(conn)):
    """Every server on this node's machine, each with the handles of the machine's agents it's for, and each
    secret it names as a seal to this machine (null until there's one: an `mcp.changed` follows)."""
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "this is a node's, with its node's token")
    machine = sessions.clean_machine(machine)
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    servers = mcp_servers.for_machine(c, machine)
    if any(v is None for s in servers for v in s["secrets"].values()):
        # one not sealed here yet (this machine's key approved since, say): a holder's asked to, and an
        # mcp.changed follows once it has
        with core_db.transaction(c):
            for s in mcp_servers.listing(c, node_binding.workspace_of_machine(c, machine)):
                if s["name"] in {x["name"] for x in servers}:
                    mcp_servers.seal_where_needed(c, s)
    return {"servers": servers}
