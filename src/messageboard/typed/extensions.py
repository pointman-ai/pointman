"""extensions_service.proto's calls in core (TYPES-5): the catalogue's packages, the workspace's extensions, its MCP
servers, sign-ins and agents' grants, each over today's /v1 route functions (server/v1/extensions.py). /v1 keeps an
MCP server at …/extensions/{name}, beside the extensions; here it's its own resource, so a call for one refuses the
other. An extension's settings and its nodes' events stay free-form: they're the extension's own. An agent asks for
an MCP server (AskMcpServer: TYPES-7) through mcp_access.request."""

from __future__ import annotations

from pointman.v1 import extensions_pb2, extensions_service_pb2 as svc, github_pb2, refs_pb2, secrets_pb2

from ..server import agent_extensions, board, db, extension_releases, extension_search, mcp_access, mcp_servers
from ..server.v1 import extensions as v1_ext
from ..server.v1.common import ApiError, decode, encode, not_found
from ..server.v1.extensions import ReleaseIn
from ..server.v1.models import ExtensionInstallIn, ExtensionNodesIn, ExtensionSignInStart, McpExtensionIn
from . import secrets as sec
from .agents import body, enum, handle_of, member_ids, page, paged, put, struct
from .convert import linked, stamp
from .routes import Call
from .secrets import where

E, P = extensions_pb2.Extension, extensions_pb2.Package


# ---------------------------------------------------------------- the catalogue

def command_pb(cmd) -> P.Command:
    return P.Command(kind=cmd.kind, title=cmd.title, outputs=cmd.outputs, cancellable=cmd.cancellable)


def pane_pb(p) -> P.Pane:
    out = P.Pane(id=p.id, title=p.title, format=enum(P.Pane.Format, p.format),
                 opens=[enum(P.Pane.Opens, o) for o in p.opens])
    put(out, "targets", p.targets)
    return out


def source_pb(s: dict | None) -> P.Source | None:
    if not s:
        return None
    out = P.Source(repo=s.get("repo") or "", tag=s.get("tag") or "", builds=s.get("builds") or {})
    put(out, "commit", s.get("commit"))
    put(out, "sha256", s.get("sha256"))
    put(out, "added_at", stamp(s.get("added_at")))
    return out


def package_pb(e, detect: dict | None = None) -> extensions_pb2.Package:
    """Today's ExtensionOut as a Package, with its detect paths."""
    out = P(id=e.id, name=e.name, version=e.version, platforms=e.platforms,
            commands=[command_pb(cmd) for cmd in e.commands], tools=e.tools, settings=struct(e.settings),
            panes=[pane_pb(p) for p in e.panes])
    if detect and any(detect.values()):
        out.detect.CopyFrom(P.Detect(**detect))
    put(out, "summary", e.summary)
    put(out, "source", source_pb(e.source))
    return out


def ListPackages(req: svc.ListPackagesRequest, x: Call) -> svc.ListPackagesResponse:
    detect = v1_ext.extensions_detect(x.request, p=x.p, c=x.c)
    got, nxt = page(v1_ext.list_extensions(x.request, p=x.p, c=x.c), req.page, key=lambda e: e.id)
    return paged(svc.ListPackagesResponse(packages=[package_pb(e, detect.get(e.id)) for e in got]), nxt)


def ListPackageVersions(req: svc.ListPackageVersionsRequest, x: Call) -> svc.ListPackageVersionsResponse:
    got = v1_ext.extension_versions(req.package.id, x.request, p=x.p, c=x.c)
    V = extensions_pb2.PackageVersion
    versions = [V(version=v["version"], state=V.STATE_PENDING, persona_changed=bool(v.get("persona_changed")),
                  added=V.Added(**{k: [str(i) for i in (v.get("added") or {}).get(k) or []]
                                   for k in ("dependencies", "rules", "capabilities")}))
                for v in got["pending"]]       # newer than every approved one
    versions += [V(version=v, state=V.STATE_APPROVED) for v in got["versions"]]
    versions, nxt = page(versions, req.page, key=lambda v: v.version)
    return paged(svc.ListPackageVersionsResponse(versions=versions), nxt)


# ---------------------------------------------------------------- the workspace's extensions

def scope_pb(scope) -> E.Scope:
    """/v1's scope ("all", or machines' names) as a Scope."""
    if scope == "all" or scope is None:
        return E.Scope(all=True)
    return E.Scope(machines=[refs_pb2.MachineRef(name=m) for m in scope])


def nodes_of(req) -> list[str] | None:
    """A request's `nodes` as /v1's: None (every node) when it names none."""
    return [m.name for m in req.nodes] or None


def on_node_pb(n) -> E.OnNode:
    out = E.OnNode(node=refs_pb2.NodeRef(id=n.node), via=enum(E.OnNode.Via, n.via), status=struct(n.status))
    if n.machine:
        out.machine.name = n.machine
    put(out, "version", n.version)
    put(out, "state", n.state)
    if n.state == "installed" and (n.status or {}).get("how"):
        out.how = n.status["how"]
    for kind, event in (n.events or {}).items():
        out.events[kind].update(event)
    return out


def mcp_server_pb(c, e) -> extensions_pb2.McpServer:
    """An MCP server, as /v1's list has it (WorkspaceExtensionOut of kind mcp)."""
    out = extensions_pb2.McpServer(name=refs_pb2.ExtensionRef(id=e.id),
                                   transport=extensions_pb2.McpServer.TRANSPORT_HTTP if e.url
                                   else extensions_pb2.McpServer.TRANSPORT_STDIO,
                                   args=e.args, oauth=e.oauth, headers=e.headers or {}, env=e.env or {},
                                   signed_in=[refs_pb2.MachineRef(name=m) for m in e.signed_in])
    put(out, "url", e.url)
    put(out, "command", e.command)
    out.scope.CopyFrom(scope_pb(e.scope))
    handles = member_ids(c, e.agents)
    out.agents.extend(refs_pb2.MemberRef(id=handles[h]) for h in e.agents if h in handles)
    return out


def extension_pb(c, e) -> extensions_pb2.Extension:
    """Today's WorkspaceExtensionOut as an Extension: its `detail` as typed fields (GitHub's, an MCP server's, a
    profile's, a harness's npm package, its links)."""
    out = E(id=e.id, name=e.name, version=e.version, platforms=e.platforms,
            commands=[command_pb(cmd) for cmd in e.commands], tools=e.tools, settings=struct(e.settings),
            panes=[pane_pb(p) for p in e.panes], kind=enum(E.Kind, e.kind), scope=scope_pb(e.scope),
            runs_in=enum(E.RunsIn, e.runs_in), adds=[enum(E.Adds, a) for a in e.adds], state=enum(E.State, e.state),
            nodes=[on_node_pb(n) for n in e.nodes], could_add=[refs_pb2.MachineRef(name=m) for m in e.could_add],
            outputs=e.outputs, files=[E.Files(extensions=f.extensions, open_with=f.open_with, preview=f.preview)
                                      for f in e.files])
    put(out, "summary", e.summary)
    put(out, "source", source_pb(e.source))
    if e.sign_in is not None:
        out.sign_in.CopyFrom(E.SignInState(per=enum(E.SignInState.Per, e.sign_in.per), signed_in=e.sign_in.signed_in,
                                           machines=[refs_pb2.MachineRef(name=m) for m in e.sign_in.machines]))
    handles = member_ids(c, e.agents)
    out.agents.extend(refs_pb2.MemberRef(id=handles[h]) for h in e.agents if h in handles)
    d = e.detail or {}
    for link in d.get("links") or []:
        out.links.add(kind=link["kind"], match=link["match"], show=[enum(github_pb2.GithubLink.Part, s)
                                                                    for s in link.get("show") or []])
    if e.id == "github" and "connected" in d:
        g = out.github
        g.connected, g.hook_url = bool(d["connected"]), d.get("hook_url") or ""
        for f in d.get("follows") or []:
            follow = g.follows.add(repo=f["repo"], channel=refs_pb2.ChannelRef(id=f["channel"]))
            put(follow, "created_at", stamp(f.get("since")))
        for i in d.get("installations") or []:
            G = github_pb2.GithubInstallation
            g.installations.add(id=i["id"], account=i["account"],
                                repos=enum(G.Repos, i.get("repos")), suspended=bool(i.get("suspended")))
        if d.get("app"):
            g.app.slug = d["app"]["slug"]
            put(g.app, "owner", d["app"].get("owner"))
            put(g.app, "url", d["app"].get("url"))
    if e.kind == "mcp":
        out.mcp_server.CopyFrom(mcp_server_pb(c, e))
    elif d.get("server"):   # an extension that serves one (its [mcp]): where, as /v1's detail.server (v1ext, [20893])
        out.mcp_server.CopyFrom(extensions_pb2.McpServer(name=refs_pb2.ExtensionRef(id=e.id), url=d["server"],
                                                         transport=extensions_pb2.McpServer.TRANSPORT_HTTP))
    if d.get("agent"):
        a = d["agent"]
        out.profile.description = a.get("description") or ""
        out.profile.harnesses.extend(refs_pb2.ExtensionRef(id=cl) for cl in a.get("harnesses") or [])
        if a.get("harness"):
            out.profile.harness.id = a["harness"]
        put(out.profile, "model", a.get("model"))
    put(out, "npm", d.get("npm"))
    if e.settings_page is not None:
        out.settings_page.CopyFrom(E.SettingsPage(title=e.settings_page.title, keys=e.settings_page.keys))
    return out


def workspace_extension(x: Call, ext: str):
    """One of the workspace's extensions, as /v1's list has it."""
    got = next((e for e in v1_ext.list_workspace_extensions(x.request, w=x.w, p=x.p, c=x.c) if e.id == ext), None)
    if got is None:
        raise not_found("extension")
    return got


def is_mcp_server(x: Call, name: str) -> bool:
    return x.c.execute("SELECT 1 FROM mcp_servers WHERE workspace_id = ? AND name = ?", (x.w.id, name)).fetchone() \
        is not None


def not_mcp(x: Call, ext: str) -> None:
    if is_mcp_server(x, ext):
        raise ApiError(400, "invalid_request", f"{ext} is an MCP server: change it with its own calls (mcp-servers)")


def ListExtensions(req: svc.ListExtensionsRequest, x: Call) -> svc.ListExtensionsResponse:
    got, nxt = page(v1_ext.list_workspace_extensions(x.request, w=x.w, p=x.p, c=x.c), req.page, key=lambda e: e.id)
    exts = [extension_pb(x.c, e) for e in got]
    return paged(svc.ListExtensionsResponse(extensions=exts, linked=linked(x, *exts)), nxt)


def CreateExtension(req: svc.CreateExtensionRequest, x: Call) -> svc.CreateExtensionResponse:
    b = body(ReleaseIn, repo=req.repo, tag=req.tag if req.HasField("tag") else None,
             allow_unverified=req.allow_unverified)
    made = v1_ext.add_to_catalogue(b, x.request, w=x.w, p=x.p, c=x.c)
    ext = extension_pb(x.c, workspace_extension(x, made.id))
    # the release it just added, as /v1's answer said: GitHub's entry is core's own service, not its repo's release
    # (v1ext, thread 20439 [20880])
    ext.version = made.version
    put(ext, "source", source_pb(made.source))
    return svc.CreateExtensionResponse(extension=ext, linked=linked(x, ext))


def DeleteExtension(req: svc.DeleteExtensionRequest, x: Call) -> svc.DeleteExtensionResponse:
    not_mcp(x, req.extension.id)
    got = v1_ext.delete_extension(req.extension.id, x.request, w=x.w, p=x.p, c=x.c)
    return svc.DeleteExtensionResponse(versions=got["versions"])


def jobs_out(out, got) -> None:
    out.extension.id = got.extension
    out.scope.CopyFrom(scope_pb(got.scope))
    for j in got.jobs:
        out.jobs.add(machine=refs_pb2.MachineRef(name=j.machine), job=refs_pb2.JobRef(id=j.job))


def dependency_pb(n: dict) -> extensions_pb2.Dependency:
    D = extensions_pb2.Dependency
    out = D(id=n["id"], kind=n.get("kind") or "", required=bool(n.get("required")),
            state=enum(D.State, n.get("state")), machines=[refs_pb2.MachineRef(name=m) for m in n.get("machines") or []],
            added=bool(n.get("added")), jobs=[extensions_pb2.ExtensionJob(machine=refs_pb2.MachineRef(name=j["machine"]),
                                                                          job=refs_pb2.JobRef(id=j["job"]))
                                              for j in n.get("jobs") or []])
    for f in ("why", "version", "tier", "name", "error", "repo"):
        put(out, f, n.get(f))
    if n.get("action"):
        out.action = enum(D.Action, n["action"])
    return out


def InstallExtension(req: svc.InstallExtensionRequest, x: Call) -> svc.InstallExtensionResponse:
    b = body(ExtensionInstallIn, nodes=nodes_of(req), want=req.want if req.HasField("want") else None,
             allow_unverified=req.allow_unverified)
    got = v1_ext.install_extension(req.extension.id, b, x.request, w=x.w, p=x.p, c=x.c)
    out = svc.InstallExtensionResponse(needs=[dependency_pb(n) for n in got.needs])
    jobs_out(out, got)
    return out


def UninstallExtension(req: svc.UninstallExtensionRequest, x: Call) -> svc.UninstallExtensionResponse:
    got = v1_ext.uninstall_extension(req.extension.id, body(ExtensionNodesIn, nodes=nodes_of(req)), x.request,
                                     w=x.w, p=x.p, c=x.c)
    out = svc.UninstallExtensionResponse()
    jobs_out(out, got)
    return out


def ApproveExtension(req: svc.ApproveExtensionRequest, x: Call) -> svc.ApproveExtensionResponse:
    got = v1_ext.approve_version(req.extension.id, req.version, w=x.w, p=x.p, c=x.c)
    out = svc.ApproveExtensionResponse(extension=refs_pb2.ExtensionRef(id=got["id"]), version=got["version"])
    put(out, "was", got["was"])
    return out


Match = svc.FindExtensionsResponse.Match
SOURCES = {"connected": svc.FindExtensionsResponse.SOURCE_CONNECTED,
           "catalogue": svc.FindExtensionsResponse.SOURCE_CATALOGUE,
           "workspace_mcp": svc.FindExtensionsResponse.SOURCE_WORKSPACE_MCP,
           "claude_connector": svc.FindExtensionsResponse.SOURCE_CLAUDE_CONNECTOR,
           "registry": svc.FindExtensionsResponse.SOURCE_REGISTRY}
AUTHS = {"none": svc.FindExtensionsResponse.AUTH_NONE, "key": svc.FindExtensionsResponse.AUTH_KEY,
         "oauth": svc.FindExtensionsResponse.AUTH_OAUTH}
TRUSTS = {"verified": svc.FindExtensionsResponse.TRUST_VERIFIED,
          "community": svc.FindExtensionsResponse.TRUST_COMMUNITY,
          "unknown": svc.FindExtensionsResponse.TRUST_UNKNOWN}


def FindExtensions(req: svc.FindExtensionsRequest, x: Call) -> svc.FindExtensionsResponse:
    """extension_search: what the agent has, the catalogue, the workspace's MCP servers and its person's claude.ai
    connectors, best first. Its machine is where it was last woken."""
    agent = board.member(x.c, x.p.member_id)
    if agent["kind"] != "agent":
        raise ApiError(403, "forbidden", "find_extensions is for agents: people add extensions in the apps")
    registry = x.ctx.registry
    near = extension_search.candidates(
        x.c, registry, agent_id=agent["id"], handle=agent["handle"], workspace_id=x.w.id,
        machine=agent["wake_machine"] or agent["spawned_machine"] or agent["machine"],
        installed=v1_ext.nodes_running(x.request, x.c, x.w),
        manifests=extension_releases.manifests(registry, x.c, workspace_id=x.w.id))
    urls = {s["url"] for s in mcp_servers.listing(x.c, x.w.id) if s.get("url")}
    found = extension_search.rank(req.need, extension_search.hold(
        near + extension_search.registry(req.need, urls), extension_search.held_back(x.c, agent["id"])))
    return svc.FindExtensionsResponse(matches=[Match(
        name=m.name, summary=m.summary, source=SOURCES[m.source], auth=AUTHS[m.auth], trust=TRUSTS[m.trust],
        ref=m.ref, next=m.next) for m in found])


# ---------------------------------------------------------------- MCP servers

def server_nodes(s: extensions_pb2.McpServer) -> list[str] | None:
    """A server's scope as /v1's `nodes`: None for every node (`all`, or no scope given), else its machines; none of
    them is on no machine."""
    if not s.HasField("scope") or s.scope.all:
        return None
    return [m.name for m in s.scope.machines]


def mcp_in(name: str, s: extensions_pb2.McpServer, nodes: list[str] | None) -> McpExtensionIn:
    return body(McpExtensionIn, kind="mcp", url=s.url if s.HasField("url") else None,
                command=s.command if s.HasField("command") else None, args=list(s.args) or None, oauth=s.oauth,
                headers=dict(s.headers) or None, env=dict(s.env) or None, nodes=nodes)


def put_server(x: Call, name: str, b: McpExtensionIn) -> extensions_pb2.McpServer:
    v1_ext.put_mcp_server(name, b, x.request, w=x.w, p=x.p, c=x.c)
    return mcp_server_pb(x.c, workspace_extension(x, name))


def CreateMcpServer(req: svc.CreateMcpServerRequest, x: Call) -> svc.CreateMcpServerResponse:
    if is_mcp_server(x, req.name):
        raise ApiError(409, "conflict", f"there's an MCP server {req.name} already: change it with UpdateMcpServer")
    s = req.mcp_server
    made = put_server(x, req.name, mcp_in(req.name, s, server_nodes(s)))
    return svc.CreateMcpServerResponse(mcp_server=made, linked=linked(x, made))


# what an update may change, by the .proto's name, and what goes with each transport
SERVER_FIELDS = ("transport", "url", "command", "args", "oauth", "headers", "env", "scope")
OWN = {extensions_pb2.McpServer.TRANSPORT_HTTP: ("url", "headers"),
       extensions_pb2.McpServer.TRANSPORT_STDIO: ("command", "args", "env")}


def given_fields(m: extensions_pb2.McpServer) -> list[str]:
    """The fields an update without a mask gave: those with a value (a list or map, when it isn't empty)."""
    out = []
    for f in SERVER_FIELDS:
        d = m.DESCRIPTOR.fields_by_name[f]
        if d.is_repeated:
            if len(getattr(m, f)):
                out.append(f)
        elif d.has_presence:
            if m.HasField(f):
                out.append(f)
        elif getattr(m, f):
            out.append(f)
    return out


def UpdateMcpServer(req: svc.UpdateMcpServerRequest, x: Call) -> svc.UpdateMcpServerResponse:
    name = req.mcp_server.id
    if not is_mcp_server(x, name):
        raise not_found("MCP server")
    now = mcp_server_pb(x.c, workspace_extension(x, name))   # as it is, then each change on top: /v1 takes it whole
    m = req.changes
    paths = list(req.update_mask.paths) if req.HasField("update_mask") else given_fields(m)
    if bad := [p for p in paths if p not in SERVER_FIELDS]:
        raise ApiError(400, "invalid_request", f"update_mask: {', '.join(bad)} isn't a field an update changes")
    if "transport" in paths and m.transport != now.transport:   # the other transport's fields go with it
        for f in OWN.get(now.transport, ()):
            now.ClearField(f)
    for path in paths:
        now.ClearField(path)
        d = m.DESCRIPTOR.fields_by_name[path]
        if d.message_type is not None and d.message_type.GetOptions().map_entry:
            getattr(now, path).update(getattr(m, path))
        elif d.is_repeated:
            getattr(now, path).extend(getattr(m, path))
        elif d.message_type is not None:   # its scope, whole: given, or cleared to every node
            if m.HasField(path):
                getattr(now, path).CopyFrom(getattr(m, path))
        elif not d.has_presence or m.HasField(path):
            setattr(now, path, getattr(m, path))
    got = put_server(x, name, mcp_in(name, now, server_nodes(now)))
    return svc.UpdateMcpServerResponse(mcp_server=got, linked=linked(x, got))


def DeleteMcpServer(req: svc.DeleteMcpServerRequest, x: Call) -> svc.DeleteMcpServerResponse:
    if not is_mcp_server(x, req.mcp_server.id):
        raise not_found("MCP server")
    v1_ext.delete_extension(req.mcp_server.id, x.request, w=x.w, p=x.p, c=x.c)
    return svc.DeleteMcpServerResponse()


def AskMcpServer(req: svc.AskMcpServerRequest, x: Call) -> svc.AskMcpServerResponse:
    """mcp_access.request posts the decision in the channel itself, the server by its full name."""
    ch = where(x.c, x.p, decode("channel", req.channel.id))
    try:
        with db.transaction(x.c):
            mid = mcp_access.request(x.c, x.p.member_id, req.server, req.why, ch["id"],
                                     extension_releases.manifests(getattr(x.ctx, "registry", None), x.c,
                                                                  workspace_id=x.w.id))
            board.in_channel(x.c, x.p.member_id, ch["id"], "posting")
            # a verified registry server is added at once: its post says so, with no card to read it from
            server = (db.loads(board.message(x.c, mid)["meta"], {}).get("access") or {}).get("server") or req.server
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return svc.AskMcpServerResponse(post=refs_pb2.PostRef(id=encode("post", mid)), server=server)


# ---------------------------------------------------------------- sign-ins and grants

def sign_in_pb(s) -> secrets_pb2.SignIn:
    """Today's ExtensionSignInOut as secrets.proto's SignIn (an extension's own sign-in has no id)."""
    out = secrets_pb2.SignIn(state=enum(secrets_pb2.SignIn.State, s.state), waits=s.waits)
    if s.id:
        out.id = s.id
    if s.job:
        out.job.id = s.job
    for f in ("url", "prompt", "code", "version", "error", "note"):
        put(out, f, getattr(s, f))
    put(out, "secret", s.item)
    sec.pane_into(out, s.pane)
    return out


async def CreateSignIn(req: svc.CreateSignInRequest, x: Call) -> svc.CreateSignInResponse:
    given = {"form": req.form if req.HasField("form") else None, "label": req.label if req.HasField("label") else "",
             **({"nodes": nodes_of(req)} if req.nodes else {}),
             **({"start": req.start} if req.HasField("start") else {}),
             **({"channel": decode("channel", req.channel.id)} if req.HasField("channel") else {}),
             **({"post": decode("post", req.post.id)} if req.HasField("post") else {})}
    s = await v1_ext.start_sign_in(req.extension.id, body(ExtensionSignInStart, **given), x.request, w=x.w, p=x.p)
    return svc.CreateSignInResponse(sign_in=sign_in_pb(s))


KINDS = {"behaviour": extensions_pb2.AgentExtension.KIND_BEHAVIOUR,
         "mcp": extensions_pb2.AgentExtension.KIND_MCP_SERVER,
         "connector": extensions_pb2.AgentExtension.KIND_CONNECTOR}


def grant(req, x: Call, on: bool) -> extensions_pb2.AgentExtension:
    handle = handle_of(x.c, req.agent)
    (v1_ext.grant_extension if on else v1_ext.revoke_extension)(req.name, handle, x.request, w=x.w, p=x.p, c=x.c)
    kind = agent_extensions.kind_of(getattr(x.ctx, "registry", None), x.c, x.w.id, req.name)
    return extensions_pb2.AgentExtension(name=req.name, kind=KINDS.get(kind, 0))


def GrantAgentExtension(req: svc.GrantAgentExtensionRequest, x: Call) -> svc.GrantAgentExtensionResponse:
    return svc.GrantAgentExtensionResponse(extension=grant(req, x, True))


def RevokeAgentExtension(req: svc.RevokeAgentExtensionRequest, x: Call) -> svc.RevokeAgentExtensionResponse:
    return svc.RevokeAgentExtensionResponse(extension=grant(req, x, False))


IMPLS = {f"{service}.{fn.__name__}": fn for service, fns in (
    ("PackageService", (ListPackages, ListPackageVersions)),
    ("ExtensionService", (ListExtensions, CreateExtension, DeleteExtension, InstallExtension, UninstallExtension,
                          ApproveExtension, FindExtensions)),
    ("McpServerService", (CreateMcpServer, UpdateMcpServer, DeleteMcpServer, AskMcpServer)),
    ("ExtensionSignInService", (CreateSignIn,)),
    ("AgentExtensionService", (GrantAgentExtension, RevokeAgentExtension))) for fn in fns}

