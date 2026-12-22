"""Extensions: anything added to Pointman (MB-237; James, thread 2650 [3287], shape in [3292]). Each runs
in core (GitHub, whose webhooks arrive with every machine off) or on nodes (Resolve, Blender, Rota,
Spacesheep, and behaviours, whose text a node adds to its runs' prompts; James, [3295]; and agent
profiles, which /spawn makes agents from), and some have a sign-in of their own. Here:

- **The workspace's list,** what Settings › Extensions shows: its catalogue (extensions from their own repos,
  extension_releases.py), core's GitHub (registry.py), the workspace's MCP servers (kind `mcp`,
  mcp_servers.py; James, thread 10562 [10780]), the harnesses agents run on (kind `harness`: James, thread 10399
  [10869]; each node installs one itself, from its maker), the nodes that run each, from the stream and from the Python
  nodes' heartbeats, where each is meant to be (`scope`, ext_scope.py), whether it's signed in, and what
  tells an app how to show a file (loupe, thread 868 [1763]).
- **An MCP server** made, replaced or removed (PUT and DELETE …/extensions/{name}), and **grants**: an
  agent given a behaviour, an MCP server or a claude.ai connector (…/extensions/{name}/agents/{handle}).
- **Installing one on nodes** (every node unless it says which), and the package a node installs from.
- **Signing in:** an extension's own (GitHub's App, an MCP server's OAuth) or one of its accounts (MB-216).

The old `…/integrations` paths answer until the apps and the CLI move (integrations.py).
"""

from __future__ import annotations

import asyncio
import functools
import re
import sqlite3
import time

from fastapi import APIRouter, Depends, Query, Request, Response
from pydantic import BaseModel, Field

from ...extensions import manifest
from ...typed import jobparams
from .. import (agent_extensions, audit, board, dependencies, ext_scope, extension_releases, form_cards, github,
               github_app, mcp_servers, names, node_binding, node_health, oauth, robots, sessions, sign_ins, upgrades,
               vault)
from .. import db as core_db
from .common import CODES, ApiError, Workspace, caller, conn, encode, iso, not_found, person, workspace
from .conversations import actor
from .github import _error as github_error
from .models import (ExtensionCommandOut, ExtensionFilesOut, ExtensionInstallIn, ExtensionJobOut, ExtensionJobsOut,
                     ExtensionNodesIn, ExtensionOnNodeOut, ExtensionOut, ExtensionPaneOut, ExtensionSettingsPageOut,
                     ExtensionSignInOut, ExtensionSignInStart, ExtensionSignInStateOut, McpExtensionIn, WorkspaceExtensionOut)
from .secrets import person_in_app, sign_in_error, sign_in_out

router = APIRouter()

ONLINE = 120          # seconds since a Python node's last heartbeat for it to count
SIGN_IN_WAIT = 20     # seconds to wait for a node to make an OAuth link


def extension_out(m, source: dict | None = None) -> ExtensionOut:
    e = m.extension
    return ExtensionOut(id=e.id, name=e.name, version=e.version, summary=e.summary, platforms=list(e.platforms),
                        commands=[ExtensionCommandOut(kind=c.kind, title=c.title, outputs=[str(o) for o in c.outputs],
                                                      cancellable=c.cancellable) for c in m.commands],
                        tools=[t.name for t in m.tools], settings=m.settings, source=source,
                        panes=[ExtensionPaneOut(id=p.id, title=p.title, format=p.format, opens=list(p.opens), targets=p.targets)
                               for p in m.panes],
                        settings_page=m.settings_page and ExtensionSettingsPageOut(
                            title=m.settings_page.title or e.name, keys=m.settings_page.keys))


@router.get("/extensions", response_model=list[ExtensionOut], tags=["extensions"])
def list_extensions(request: Request, p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """Every extension the caller can install: what it adds (commands, tools for agents) and its
    settings, as a JSON Schema the apps draw as a form: those from their own repos in the caller's
    workspaces (MB-37), each with its `source`. `version` is the latest."""
    got = extension_releases.manifests(request.app.state.ctx.registry, c, member_id=p.member_id)
    return [extension_out(m, source) for m, source in got.values()]


# ---------------------------------------------------------------- the workspace's list

def runs_in(m) -> str:
    return "core" if m.service else "node"


ADDS_ORDER = ["commands", "tools", "events", "mcp", "guidance", "links", "accounts", "agent"]


def adds(m) -> list[str]:
    """What an extension adds, from its manifest (in WorkspaceExtensionOut.adds' order)."""
    has = {"commands": m.commands, "tools": m.tools, "events": m.events, "mcp": m.mcp, "guidance": m.behavior,
           "links": m.links, "accounts": m.credentials, "agent": m.agent}
    return [k for k in ADDS_ORDER if has[k]]


def python_nodes(c: sqlite3.Connection, w: Workspace) -> list[dict]:
    """Python nodes heard from lately whose token belongs to the workspace, with their heartbeat."""
    out = []
    for r in c.execute("""SELECT a.name, a.info, t.id FROM agents a JOIN tokens t ON t.name = a.name
                          JOIN workspace_members m ON m.member_id = t.member_id AND m.workspace_id = ?
                          WHERE a.last_seen > ?""", (w.id, core_db.now() - ONLINE)):
        out.append({"token": r["name"], "node": encode("node", r["id"]), "info": core_db.loads(r["info"], {}) or {}})
    return out


def nodes_running(request: Request, c: sqlite3.Connection, w: Workspace,
                  pns: list[dict] | None = None) -> dict[str, list[ExtensionOnNodeOut]]:
    """Each extension id, and the workspace's nodes that have it: from the stream (the Rust node) and
    the Python nodes' heartbeats (`pns`, python_nodes' when the caller read them already), with each one's latest
    status."""
    tokens = {r["name"]: r["id"] for r in c.execute(
        """SELECT t.id, t.name FROM tokens t JOIN workspace_members m ON m.member_id = t.member_id
           AND m.workspace_id = ? WHERE t.kind = 'node'""", (w.id,))}
    on: dict[str, list[ExtensionOnNodeOut]] = {}
    streams = getattr(request.app.state.ctx, "streams", None)
    for n in (streams.nodes.values() if streams is not None else []):
        if n.token_name not in tokens:
            continue
        for e in n.extensions:
            on.setdefault(e["id"], []).append(ExtensionOnNodeOut(node=encode("node", tokens[n.token_name]),
                                                                 machine=n.machine, via="stream",
                                                                 version=e.get("version"), state=e.get("state")))
        for cl in n.harnesses or []:          # a harness: installed there, by `pm add` (how: pointman) or its person
            on.setdefault(cl["id"], []).append(ExtensionOnNodeOut(
                node=encode("node", tokens[n.token_name]), machine=n.machine, via="stream",
                version=cl.get("version") or None, state="installed", status={"how": cl.get("how") or ""}))
    for pn in python_nodes(c, w) if pns is None else pns:
        info = pn["info"]
        machine = info.get("hostname")
        for e in info.get("extensions") or []:
            # a heartbeat's odd entry is skipped, and so is one the machine's node says on the stream already (the
            # Rust node sends both: one line per node, irohnix, thread 10562 [11115])
            if isinstance(e, dict) and e.get("id") and not any(n.machine == machine and n.via == "stream"
                                                                for n in on.get(e["id"], [])):
                events = e.get("events") if isinstance(e.get("events"), dict) else {}
                events = {k: v for k, v in events.items() if isinstance(k, str) and isinstance(v, dict)}
                on.setdefault(e["id"], []).append(ExtensionOnNodeOut(
                    node=pn["node"], machine=machine, via="heartbeat", version=e.get("version"), state=e.get("state"),
                    status=events.get(f"{e['id']}.status") or {}, events=events))
        resolve = info.get("resolve") or {}
        if resolve.get("connected") is not None and resolve.get("reason") != "off" \
                and not any(n.machine == machine and n.via == "heartbeat" for n in on.get("resolve", [])):
            # the Python node's built-in bridge, until the extension takes over
            on.setdefault("resolve", []).append(ExtensionOnNodeOut(node=pn["node"], machine=machine, via="heartbeat",
                                                                   state="running", status=resolve))
    return on


def _agents_with(c: sqlite3.Connection, w: Workspace) -> dict[str, list[str]]:
    """Each behaviour, and the workspace's agents it's on for; each profile, and the agents spawned
    from it (agent_settings.profile)."""
    out: dict[str, list[str]] = {}
    for r in c.execute("""SELECT m.handle, s.behaviors, s.profile FROM agent_settings s
                          JOIN members m ON m.id = s.member_id
                          WHERE s.workspace_id = ? AND (s.behaviors IS NOT NULL OR s.profile IS NOT NULL)
                          AND m.despawned_at IS NULL ORDER BY m.handle""", (w.id,)):
        for b in [*(core_db.loads(r["behaviors"], []) or []), *([r["profile"]] if r["profile"] else [])]:
            out.setdefault(b, []).append(r["handle"])
    return out


def _github(request: Request, c: sqlite3.Connection, w: Workspace, m, half=None,
            nodes: list | None = None, could_add: list | None = None, scope=None) -> WorkspaceExtensionOut:
    """GitHub: connected to core or not, which repos the workspace's channels follow, and the App. Its
    machine half (the `github` extension from its own repo: gh, sign-in, the viewer), where a node runs it,
    is the same entry: its nodes, and what it adds there."""
    gh_app = github_app.app()
    installs = [{"id": f"ghi_{r['id']}", "account": r["account"], "repos": r["repos"],
                 "suspended": r["suspended_at"] is not None} for r in github_app.installations(c, w.id)]
    # connected: core takes deliveries (a repo webhook's secret, or the App's) and, with the App, this
    # workspace has installed it somewhere
    connected = bool(github_app.webhook_secrets()) and (gh_app is None or bool(installs) or bool(github.webhook_secret()))
    follows = [{"repo": r["repo"], "channel": encode("channel", r["channel_id"]), "since": iso(r["created_at"])}
               for r in c.execute("SELECT * FROM github_follows WHERE workspace_id = ? ORDER BY id", (w.id,))]
    base = extension_out(m).model_dump() if m is not None else dict(
        id="github", name="GitHub", version="0.1.0", settings={"type": "object", "properties": {}},
        summary="PRs, reviews, CI, issues and releases from the repos a channel follows, a thread per PR.")
    added = adds(m) if m is not None else ["links"]
    if half is not None:
        added = sorted(set(added) | set(adds(half)), key=ADDS_ORDER.index)
    return WorkspaceExtensionOut(
        **base, runs_in="core", adds=added, nodes=nodes or [], could_add=could_add or [],
        scope=(scope or functools.partial(ext_scope.scope, c, w.id))("github") if half is not None else "all",
        state="ready" if connected else "needs_sign_in",
        sign_in=ExtensionSignInStateOut(per="workspace", signed_in=connected),
        detail={"connected": connected, "hook_url": f"{str(request.base_url).rstrip('/')}/v1/hooks/github",
                "follows": follows, "installations": installs,
                # what each kind of GitHub link shows as its pill, in order (extensions/github/extension.toml)
                "links": [x.model_dump() for x in (m.links if m is not None else [])],
                # the App: install links from POST …/github/installations, repos to follow from …/github/repos
                "app": {"slug": gh_app.slug, "owner": gh_app.owner, "url": gh_app.html_url} if gh_app else None})


def workspace_extensions(request: Request, c: sqlite3.Connection, w: Workspace, p,
                         only: set[str] | None = None) -> list[WorkspaceExtensionOut]:
    """The list, or with `only` just those ids (a summary's, convert._extension), each as the list has it: the
    others are dropped before any work of their own, and the workspace's nodes, agents and person are read once,
    when an entry needs them (TYPES-20, shipwright [25033])."""
    registry = getattr(request.app.state.ctx, "registry", None)
    wanted = (lambda i: True) if only is None else only.__contains__     # noqa: E731
    pns = functools.cache(lambda: python_nodes(c, w))
    on = functools.cache(lambda: nodes_running(request, c, w, pns()))
    agents = functools.cache(lambda: _agents_with(c, w))
    you = functools.cache(lambda: oauth.person_of(c, p.member_id))
    detected = functools.cache(lambda: {pn["info"].get("hostname"): pn["info"].get("detected") or [] for pn in pns()})
    scopes = functools.cache(lambda: ext_scope.scopes(c, w.id))
    signed = functools.cache(lambda: node_health.signed_in(c, w.id))
    out = []
    halves = {}
    for i, (m, source) in extension_releases.manifests(registry, c, workspace_id=w.id).items():
        if not wanted(i):
            continue
        nodes = on().get(i, [])
        if i in extension_releases.NODE_HALVES:     # one entry with the service it's the machine half of
            halves[i] = m
            continue
        running = {n.machine for n in nodes if n.state == "running"}
        sign_in = None
        if m.mcp:                           # yours, on each machine that signed in
            on_machines = oauth.signed_in_on(c, i, you())
            sign_in = ExtensionSignInStateOut(per="person", signed_in=bool(on_machines), machines=on_machines)
        if m.configuration:                  # ready once a node has it, whether or not an agent has it on
            state = "ready" if nodes else "available"
        elif m.guidance_only or m.agent is not None:
            # on once it's on for an agent (a profile: an agent's from it); its node adds it to their runs. A process
            # with a [behavior] is a process: its state is its nodes', and `adds` says it has guidance
            state = "ready" if agents().get(i) else "available"
        elif m.harness is not None:          # agents run on it on each node that has it
            state = "ready" if nodes else "available"
            if (s := m.harness.sign_in) and (s.check or s.files):     # its health says whether it's signed in
                for n in nodes:
                    if (n.machine, i) in signed():
                        n.status = {**n.status, "signed_in": signed()[(n.machine, i)]}
        else:
            state = "available" if not running else \
                "needs_sign_in" if sign_in and not running & set(sign_in.machines) else "ready"
        detail = {"server": m.mcp.url or m.mcp.command} if m.mcp else {"npm": m.harness.npm} if m.harness and m.harness.npm else {}
        if m.links:                         # its links in posts, drawn as pills where it runs (649 [3299])
            detail["links"] = [x.model_dump() for x in m.links]
        if m.agent is not None:             # a profile: what an agent spawned from it is (apapps, 7431 [13379])
            detail["agent"] = {"description": m.agent.description, "harnesses": list(m.agent.harnesses),
                               "harness": m.agent.harness, "model": m.agent.model}
        base = extension_out(m, source).model_dump()
        if m.harness is not None:
            base["version"] = ""            # npm's, on each node (`nodes`): the entry's own isn't one anybody runs
        out.append(WorkspaceExtensionOut(
            **base, kind="configuration" if m.configuration else "behaviour" if m.guidance_only else "harness" if m.harness is not None
            else "profile" if m.agent is not None else "extension",
            scope=scopes()(i), runs_in=runs_in(m), adds=adds(m), state=state, sign_in=sign_in,
            nodes=nodes,
            could_add=sorted({h for h, ids in detected().items() if i in ids} - running - {None}),
            agents=agents().get(i, []) if m.guidance_only or m.agent is not None else [],
            outputs=sorted({str(o) for cmd in m.commands for o in cmd.outputs}),
            files=[ExtensionFilesOut(**f.model_dump()) for f in m.files], detail=detail))
    services = registry.services if registry is not None else {}
    for i, m in services.items():
        if i != "github" and wanted(i):
            out.append(WorkspaceExtensionOut(**extension_out(m).model_dump(), runs_in="core", adds=adds(m),
                                             state="ready"))
    if wanted("github"):
        half = halves.get("github")                 # its machine half, once the workspace has it
        nodes = on().get("github", []) if half else []
        running = {n.machine for n in nodes if n.state == "running"}
        could = sorted({h for h, ids in detected().items() if "github" in ids} - running - {None}) if half else []
        out.append(_github(request, c, w, services.get("github"), half, nodes, could, scope=lambda i: scopes()(i)))
    return out + [mcp_out(c, s, you()) for s in mcp_servers.listing(c, w.id) if wanted(s["name"])]


EMPTY_SETTINGS = {"type": "object", "properties": {}}


def mcp_out(c: sqlite3.Connection, s: dict, person_id: int) -> WorkspaceExtensionOut:
    """One of the workspace's MCP servers as an extension of kind `mcp`: `id` its name."""
    on = mcp_servers.signed_in(c, s, person_id)
    oauth_ = s["auth"] == "oauth"
    return WorkspaceExtensionOut(
        id=s["name"], name=s["name"], version="", settings=EMPTY_SETTINGS, kind="mcp", scope=s["nodes"],
        summary=s["url"] or " ".join([s["command"], *s["args"]]), runs_in="node", adds=["mcp"],
        state="needs_sign_in" if oauth_ and not on else "ready",
        sign_in=ExtensionSignInStateOut(per="person", signed_in=bool(on), machines=on) if oauth_ else None,
        agents=s["agents"], url=s["url"], command=s["command"], args=s["args"], oauth=oauth_, headers=s["headers"],
        env=s["env"], signed_in=on)


@router.get("/workspaces/{ws}/extensions", response_model=list[WorkspaceExtensionOut], tags=["extensions"])
def list_workspace_extensions(request: Request, w: Workspace = Depends(workspace), p=Depends(caller),
                              c: sqlite3.Connection = Depends(conn)):
    """Every extension the workspace can use, what Settings › Extensions shows: where each runs (core
    or nodes), whether it's ready, the nodes that have it, its sign-in and GitHub's
    follows. An app shows an extension's results whenever any node has it; `files` says which file
    types each understands and what opens them."""
    return workspace_extensions(request, c, w, p)


# ---------------------------------------------------------------- installing one on a machine

@router.get("/extensions/{ext}/package", tags=["extensions"], response_class=Response,
            responses={200: {"content": {"application/gzip": {}}}})
def extension_package(ext: str, request: Request, version: str | None = None,
                      platform: str | None = Query(None, pattern=r"^[a-z0-9_]{1,16}-[a-z0-9_]{1,16}$",
                                                   examples=["macos-arm64"]),
                      p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """An extension's package: the newest release core keeps from its own repo for one of the caller's
    workspaces (MB-37), or the release `version` names (`pointman add rota==0.3.0`). A harness extension (`[harness]`, AGC-17) is served like any other: the node
    unpacks its manifest, then installs the harness's program from its maker (AGC-76). A compiled one (`runtime = "binary"`) has a package per platform:
    `platform` (the node's own, as `macos-arm64`) picks one, and one with no build for it is a 404 that
    says which it has; others ignore it. Its SHA-256 is in `X-MB-SHA256`, its version in
    `X-MB-Version` and a build's platform in `X-MB-Platform`. A node installs from it, after checking
    the hash. Only approved versions: an agent profile's that waits for an owner's OK (upgrades.py) is a 409,
    `pending_approval`, and one an owner turned down `refused`. Only versions the asking node runs (AGC-94): a node
    says its version in its User-Agent (`pointman/0.6.0`), and a release whose `[extension] node` range leaves it
    out isn't served to it: the newest is the newest it runs, and one it asks for by name, or none it runs, is a 409,
    `node_too_old`, as the versions list says."""
    build = ""
    got = extension_releases.catalogue(c, member_id=p.member_id, only=(ext, version) if version else None).get(ext)
    if got is not None and not _runs(request, got.manifest):
        if version:
            raise ApiError(409, "node_too_old", f"{ext} {version} needs a node {got.manifest.extension.node}: update "
                                                "this one first", more={"node": got.manifest.extension.node})
        need = got.manifest.extension.node
        got = next((e for e in _readable(c, p, ext) if _runs(request, e.manifest)), None)
        if got is None and ext not in extension_releases.taken(getattr(request.app.state.ctx, "registry", None)):
            raise ApiError(409, "node_too_old", f"no version of {ext} runs on pointman {_node(request)}; the latest "
                                                f"requires {need}", more={"node": need})
    if got is None and version and (held := _held(c, p, ext, version)):
        raise ApiError(409, "pending_approval" if held == "pending" else "refused",
                       f"{ext} {version} waits for an owner to approve its upgrade" if held == "pending" else
                       f"an owner turned down {ext} {version}: it isn't served", more={"state": held})
    if got is None or ext in extension_releases.taken(getattr(request.app.state.ctx, "registry", None)):
        raise not_found("extension")
    version = got.manifest.extension.version
    if got.manifest.binary:
        builds = got.source.get("builds") or {}         # none: kept as source before builds were
        has = ", ".join(builds) or "none"
        if not platform:
            raise ApiError(400, "invalid_request", f"{ext} is compiled: say which platform's build "
                                                   f"(platform: {has})", more={"platforms": list(builds)})
        if platform not in builds:
            raise ApiError(404, "not_found", f"{ext} {version} has no build for {platform}: it has {has}",
                           more={"platforms": list(builds)})
        build, sha = platform, builds[platform]
    else:
        sha = got.source["sha256"]
    data = extension_releases.package(c, got, build)
    name = f"{ext}-{version}-{build}" if build else f"{ext}-{version}"
    return Response(data, media_type="application/gzip", headers={
        "X-MB-SHA256": sha, "X-MB-Version": version, **({"X-MB-Platform": build} if build else {}),
        "Content-Disposition": f'attachment; filename="{name}.tar.gz"'})


def _node(request: Request) -> str | None:
    """The asking node's version, from its User-Agent (`pointman/0.6.0`); None for a caller that doesn't say (an app)."""
    said = re.fullmatch(r"pointman/(\d+\.\d+\.\d+)", request.headers.get("user-agent", ""))
    return said and said[1]


def _runs(request: Request, m) -> bool:
    """Whether the asking node runs a release, by its `node` range; a caller that doesn't say takes any."""
    return (v := _node(request)) is None or m.works_with(v)


def _readable(c: sqlite3.Connection, p, ext: str):
    """Each approved release of `ext`, newest first, as the catalogue reads it: one whose stored manifest core's
    checks have since tightened is left out, as `catalogue()` leaves it out."""
    for v in extension_releases.versions(c, member_id=p.member_id).get(ext, []):
        if (e := extension_releases.catalogue(c, member_id=p.member_id, only=(ext, v)).get(ext)) is not None:
            yield e


def _held(c: sqlite3.Connection, p, ext: str, version: str) -> str | None:
    """How a version in one of the caller's workspaces is held (pending or refused), or None."""
    cond, arg = extension_releases._whose(None, p.member_id)
    row = c.execute(f"SELECT state FROM extension_holds WHERE {cond} AND ext = ? AND version = ? ORDER BY state",
                    (arg, ext, version)).fetchone()
    return row["state"] if row else None


@router.get("/extensions/{ext}/versions", tags=["extensions"])
def extension_versions(ext: str, request: Request, p=Depends(caller), c: sqlite3.Connection = Depends(conn)) -> dict:
    """Every approved version of an extension the caller can install, newest first: core keeps each release from
    its own repo. What `pointman add rota>=0.4,<1` picks from, as uv does. `pending`: an agent profile's versions
    newer than those that wait for an owner's OK (upgrades.py), newest first, each {version, added: {dependencies,
    rules, capabilities}, persona_changed}; one an owner turned down isn't there, nor one the asking node doesn't run
    (its `node` range: the package's), nor one whose stored manifest core can no longer read. A node that runs none
    of them is a 409, `node_too_old`, that says which node the latest needs."""
    readable = list(_readable(c, p, ext))
    if not readable or ext in extension_releases.taken(getattr(request.app.state.ctx, "registry", None)):
        raise not_found("extension")
    got = [e.manifest.extension.version for e in readable if _runs(request, e.manifest)]  # the node's (AGC-94)
    if not got:
        need = readable[0].manifest.extension.node
        raise ApiError(409, "node_too_old", f"no version of {ext} runs on pointman {_node(request)}; the latest "
                                            f"requires {need}", more={"node": need})
    return {"id": ext, "versions": got, "pending": upgrades.pending(c, member_id=p.member_id).get(ext, [])}


@router.post("/workspaces/{ws}/extensions/{ext}/versions/{version}/approve", tags=["extensions"])
def approve_version(ext: str, version: str, w: Workspace = Depends(workspace), p=Depends(caller),
                    c: sqlite3.Connection = Depends(conn)) -> dict:
    """Approve an agent profile's version that waits for an OK (upgrades.py): served from now on, so nodes move to it
    at their next `pointman upgrade`, and the cards asking about it close. What an upgrade card's plan calls last, as
    the owner who allowed it; an owner or admin may call it too, for one whose card expired or was turned down, and
    so may one of the workspace's nodes, as an agent's `pointman upgrade` does (James, thread 21796 [21894], EXT-88).
    Approving one that wasn't held changes nothing."""
    p = person_or_node(p)
    _changer(w, p, "approve a version")
    if not c.execute("SELECT 1 FROM extension_releases WHERE workspace_id = ? AND ext = ? AND version = ?",
                     (w.id, ext, version)).fetchone():
        raise not_found("version")
    with core_db.transaction(c):
        was = upgrades.approve(c, w.id, ext, version)
        if was:
            audit.by(c, p, "extension.approved", ext, {"version": version, "was": was}, w.id)
            ext_scope.changed(c, w.id, ext, "changed")
    return {"id": ext, "version": version, "state": "approved", "was": was}


@router.get("/extensions/detect", tags=["extensions"])
def extensions_detect(request: Request, p=Depends(caller), c: sqlite3.Connection = Depends(conn)) -> dict:
    """For nodes: each extension's detect paths by platform, so a node can say what it could add."""
    registry = getattr(request.app.state.ctx, "registry", None)
    return {i: m.detect.model_dump()
            for i, (m, _) in extension_releases.manifests(registry, c, member_id=p.member_id).items()}


def online_machines(request: Request, c: sqlite3.Connection, w: Workspace) -> set[str]:
    """The machines whose nodes are there now: on the stream, or a Python node's heartbeat."""
    tokens = {r["name"] for r in c.execute(
        """SELECT t.name FROM tokens t JOIN workspace_members m ON m.member_id = t.member_id
           AND m.workspace_id = ? WHERE t.kind = 'node'""", (w.id,))}
    streams = getattr(request.app.state.ctx, "streams", None)
    on = {n.machine for n in (streams.nodes.values() if streams is not None else []) if n.token_name in tokens}
    return {m for m in on | {pn["info"].get("hostname") for pn in python_nodes(c, w)} if m}


def _named(request: Request, c: sqlite3.Connection, w: Workspace, nodes) -> list[str]:
    """Machines a request names, each one with a node in the workspace (or there now)."""
    try:
        names = mcp_servers._where(nodes, "nodes")
    except mcp_servers.Invalid as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    known = set(mcp_servers.machines_of(c, w.id)) | online_machines(request, c, w)
    if missing := [m for m in names if m not in known]:
        raise ApiError(404, "not_found", f"no node on {', '.join(missing)} in this workspace")
    return names


def person_or_node(p=Depends(caller)):
    """A person through an app, or a node with its own token."""
    return p if node_binding.is_node(p) else person(p)


def _agent(p) -> bool:
    """A workspace's agent with its own token: not a node (whose member of its own is a robot, EXT-83)."""
    return p.kind == "agent" and not node_binding.is_node(p)



def person_node_or_agent(p=Depends(caller)):
    """As person_or_node, and a workspace's agent with its own token (`_changer` says what it may do)."""
    return p if _agent(p) else person_or_node(p)


def _changer(w: Workspace, p, what: str, agents: bool = False) -> None:
    """Who adds, installs and removes extensions, MCP servers among them: the workspace's owners and admins, and its
    own nodes with their tokens, so `pm add`, `pm remove` and `pm upgrade` ask nothing on anyone's device (James,
    thread 649 [12177], [12198]). Its agents too (`agents`), but only for what the catalogue has: install and
    uninstall, never bringing a repo in or setting up an MCP server (James, thread 649 [17696], MB-586).
    Never a member, a guest, or another workspace's node (`workspace` doesn't find the workspace for it)."""
    if node_binding.is_node(p) and w.role != "guest":
        return
    if agents and _agent(p) and w.role != "guest":
        return
    if w.role not in ("owner", "admin") or p.kind != "human":
        raise ApiError(403, "forbidden", f"only the workspace's owners and admins, and its nodes, {what}")


def _packaged(request: Request, c: sqlite3.Connection, w: Workspace, p, ext: str):
    _changer(w, p, "add or remove extensions", agents=True)
    if c.execute("SELECT 1 FROM mcp_servers WHERE workspace_id = ? AND name = ?", (w.id, ext)).fetchone():
        raise ApiError(400, "invalid_request", f"{ext} is an MCP server: its nodes are in its own record "
                                               f"(PUT …/extensions/{ext} with `nodes`)")
    got = extension_releases.manifests(getattr(request.app.state.ctx, "registry", None), c, workspace_id=w.id).get(ext)
    if got is None:
        if _agent(p):   # (it can't add one: say who can, as CreateExtension does)
            raise ApiError(404, "not_found", f"no such extension: {ext} isn't in the workspace's catalogue, and "
                                             "bringing one in is a person's: ask an owner or admin to run "
                                             "`pointman add` for it")
        raise not_found("extension")
    return got[0]


def _jobs(c: sqlite3.Connection, w: Workspace, p, ext: str, kind: str, machines, want=None, version=None):
    return [ExtensionJobOut(machine=m, job=encode("job", _waiting(c, w, m, ext, kind, want, version)
                                                  or ext_scope.queue(c, w.id, m, ext, kind, want, version,
                                                                     by=(p.handle, p.member_id))))
            for m in sorted(machines)]


def _waiting(c: sqlite3.Connection, w: Workspace, machine: str, ext: str, kind: str, want, version) -> int | None:
    """The same install already on its way to that machine (queued or running), so it isn't sent twice: a setup
    card's install of a dependency its profile's install has just sent (thread 7431 [13432])."""
    if kind != "extension.install":
        return None
    for r in c.execute(f"""SELECT id, params FROM requests WHERE kind = ? AND {names.machine_is('machine_id')} AND workspace_id = ?
                           AND status IN ('queued', 'running') AND {core_db.json_text('params', 'id')} = ?
                           ORDER BY id DESC""", (kind, machine, w.id, ext)).fetchall():
        got = core_db.loads(r["params"], {}) or {}
        if got.get("version") == version and got.get("want") == want:
            return r["id"]
    return None


@router.post("/workspaces/{ws}/extensions/{ext}/install", response_model=ExtensionJobsOut, status_code=202,
             tags=["extensions"])
def install_extension(ext: str, body: ExtensionInstallIn, request: Request, w: Workspace = Depends(workspace),
                      p=Depends(person_node_or_agent), c: sqlite3.Connection = Depends(conn)):
    """Add an extension to nodes (owners and admins, or one of the workspace's nodes): every node unless `nodes`
    names some. Each node there now is sent a job: it fetches the package from core (the newest within `want`,
    which it keeps to from then on), checks it, installs it in its own folder and starts it. A harness (kind
    `harness`) it installs from npm instead, unless its person installed one already (no `want`: npm's newest). A
    node that's off, or joins later, is sent one when it connects. Follow each job. Its `[dependencies]` come back
    as `needs`, and the required ones are added to the catalogue and installed with it, before it (a community
    publisher's only with `allow_unverified`; docs/dev/extensions.md, "Dependencies")."""
    m = _packaged(request, c, w, p, ext)
    if body.want:
        try:
            manifest.in_range("0.0.0", body.want)
        except manifest.ManifestError:
            raise ApiError(400, "invalid_request", f"want: {body.want!r} isn't a version range, like >=0.4,<1") \
                from None
    every = body.nodes is None or body.nodes == ext_scope.ALL
    named = [] if every else _named(request, c, w, body.nodes)
    online = online_machines(request, c, w)
    targets = sorted(online) if every else named
    added, on, checker = {}, {}, None
    if m.dependencies:
        added = _add_required(request, c, w, p, m, targets, body.allow_unverified)
        checker = dependencies.Checker(c, w.id)
        on = {machine: checker.check(m, machine) for machine in targets or [None]}
    with core_db.transaction(c):
        # its required dependencies first, where it goes, so its node installs them before it
        dep_jobs: dict[str, list[ExtensionJobOut]] = {}
        for dep, d in m.dependencies.items():
            got = [(machine, n) for machine, needs in on.items() for n in needs if n["id"] == dep]
            if d.optional or dep not in checker.catalogue or not got or got[0][1]["kind"] not in dependencies.HOLDS:
                continue
            wanting = [mc for mc, n in got if mc and n["action"] in ("install", "upgrade")]
            if wanting or (every and ext_scope.scope(c, w.id, dep) != ext_scope.ALL):
                # where it goes, as it does (every node, ones that join later too); kept to what it was kept to
                dep_jobs[dep] = _install(c, w, p, dep, checker.catalogue[dep].manifest, every, wanting,
                                         (ext_scope.get(c, w.id, dep) or {}).get("want"), f"{ext}'s dependency")[1]
        scope, jobs = _install(c, w, p, ext, m, every, named if not every else sorted(online), body.want)
    return ExtensionJobsOut(extension=ext, scope=scope, jobs=jobs, needs=_needs_out(on, added, dep_jobs))


def _install(c: sqlite3.Connection, w: Workspace, p, ext: str, m, every: bool, machines: list[str], want,
             why: str | None = None) -> tuple:
    """An extension meant to be on every node (`every`) or on `machines` too, and an install job for each of
    `machines` (inside the caller's transaction): its scope, and the jobs."""
    was = ext_scope.scope(c, w.id, ext)
    scope = ext_scope.ALL if every or was == ext_scope.ALL else sorted({*was, *machines})
    # a range sent to named machines is theirs (each node keeps the range it was sent): the scope keeps its own, so
    # a node that connects later isn't sent it (MB-752: github ==0.9.0 for nixos took mac-m4 back from 0.11.0); and
    # every node's, left unset, is what it was ("": any)
    keeps = want if every and want is not None else (ext_scope.get(c, w.id, ext) or {}).get("want")
    ext_scope.put(c, w.id, ext, scope, keeps, p.member_id)
    if m.run is not None:
        # A non-posting extension needs an identity too, so a person can grant its
        # named vault items before its first command. This creates no token or grant.
        robots.extension_robot(c, w.id, ext)
    jobs = _jobs(c, w, p, ext, "extension.install", machines, want, None if m.harness is not None else m.extension.version)
    ext_scope.changed(c, w.id, ext, "installed", by=p.member_id)
    audit.by(c, p, "extension.install", ext, {"nodes": ext_scope.ALL if every else machines, "scope": scope,
                                              "jobs": [j.job for j in jobs], **({"for": why} if why else {})}, w.id)
    return scope, jobs


UNVERIFIED = "an unverified publisher's: it's added by confirming that (allow_unverified)"


def _add_required(request: Request, c: sqlite3.Connection, w: Workspace, p, m, targets: list[str],
                  allow_unverified: bool) -> dict[str, str | None]:
    """Its required dependencies the catalogue hasn't got, added as `pointman add <id>` would (a community
    publisher's only with `allow_unverified`): id → None once added, or why it wasn't."""
    out: dict[str, str | None] = {}
    needs = dependencies.check(c, w.id, m, targets[0] if targets else None)
    taken = extension_releases.taken(getattr(request.app.state.ctx, "registry", None))
    for n in needs:
        if not n["required"] or n["state"] != "not_in_catalogue":
            continue
        if _agent(p):
            out[n["id"]] = "not in the catalogue yet: a person brings it in with `pointman add`"
            continue
        if n["tier"] == "community" and not allow_unverified:
            out[n["id"]] = UNVERIFIED
            continue
        try:
            extension_releases.add(c, w.id, n.get("repo") or n["id"], None, p, taken, allow_unverified=allow_unverified)
            out[n["id"]] = None
        except (extension_releases.ReleaseError, github_app.GitHubError) as e:
            out[n["id"]] = str(e)
    return out


def _needs_out(on: dict, added: dict[str, str | None], jobs: dict[str, list[ExtensionJobOut]]) -> list[dict]:
    """Each dependency's need once per state, with the machines it holds on (dependencies.py; depnode, thread 7431
    [13380]): whether this call added it to the catalogue, the installs it sent, and why an add didn't happen."""
    groups: dict[tuple[str, str], dict] = {}
    for machine, needs in on.items():
        for n in needs:
            g = groups.setdefault((n["id"], n["state"]), {
                **n, "machines": [], "added": added.get(n["id"], "") is None,
                "jobs": [j.model_dump() for j in jobs.get(n["id"], [])],
                **({"error": added[n["id"]]} if added.get(n["id"]) else {})})
            if machine:
                g["machines"].append(machine)
    return list(groups.values())


@router.post("/workspaces/{ws}/extensions/{ext}/uninstall", response_model=ExtensionJobsOut, status_code=202,
             tags=["extensions"])
def uninstall_extension(ext: str, body: ExtensionNodesIn, request: Request, w: Workspace = Depends(workspace),
                        p=Depends(person_node_or_agent), c: sqlite3.Connection = Depends(conn)):
    """Stop an extension on nodes and turn it off there (owners and admins, or one of the workspace's nodes):
    every node unless `nodes` names some. It stays in the workspace's catalogue. A harness goes from where `pm add`
    installed it; one its person installed stays."""
    _packaged(request, c, w, p, ext)
    every = body.nodes is None or body.nodes == ext_scope.ALL
    named = [] if every else _named(request, c, w, body.nodes)
    was = ext_scope.machines(c, w.id, ext)
    running = {n.machine for n in nodes_running(request, c, w).get(ext, []) if n.machine}
    with core_db.transaction(c):
        if every:
            ext_scope.drop(c, w.id, ext, p.member_id)
            scope, targets = [], {*was, *running}
        else:
            scope = sorted(set(was) - set(named))
            ext_scope.put(c, w.id, ext, scope, (ext_scope.get(c, w.id, ext) or {}).get("want"), p.member_id)
            targets = set(named)
        jobs = _jobs(c, w, p, ext, "extension.remove", targets)
        ext_scope.changed(c, w.id, ext, "uninstalled", by=p.member_id)
        audit.by(c, p, "extension.remove", ext, {"nodes": body.nodes or ext_scope.ALL, "scope": scope,
                                                 "jobs": [j.job for j in jobs]}, w.id)
    return ExtensionJobsOut(extension=ext, scope=scope, jobs=jobs)


# ---------------------------------------------------------------- MCP servers, and grants


def _refused(e: Exception) -> ApiError:
    if isinstance(e, mcp_servers.NotFound):
        return ApiError(404, "not_found", str(e))
    if isinstance(e, mcp_servers.Conflict):
        return ApiError(409, "conflict", str(e))
    return ApiError(400, "invalid_request", str(e))


@router.put("/workspaces/{ws}/extensions/{name}", response_model=WorkspaceExtensionOut, tags=["extensions"])
def put_mcp_server(name: str, body: McpExtensionIn, request: Request, w: Workspace = Depends(workspace),
                   p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """An MCP server for the workspace's agents (owners and admins, or one of the workspace's nodes: `pm add
    --url`, with no card; James, thread 649 [12198]), whole: a new one, or the one of that name replaced. Its
    headers (http) or env (stdio) name vault secrets you may use (secret:NAME), never values. Left out, `nodes` is
    "all". Never its agents: a replaced one keeps its grants, and a new one has those its name was granted before
    (Allow, ask_mcp_server), else none until PUT …/agents/{handle}. Each node with an agent it changes for writes
    that agent's MCP config again and restarts its session when it's next idle."""
    _changer(w, p, "set up its MCP servers (an agent asks for one with ask_mcp_server)")
    registry = getattr(request.app.state.ctx, "registry", None)
    taken = set(extension_releases.manifests(registry, c, workspace_id=w.id)) | {"github"}
    try:
        with core_db.transaction(c):
            before = next((s for s in mcp_servers.listing(c, w.id) if s["name"] == name), None)
            s, new = mcp_servers.put(c, w.id, p.member_id, name, mcp_servers.from_put(body.model_dump()), taken=taken)
            if new:
                audit.by(c, p, "mcp_server.add", s["name"], {"transport": s["transport"], "auth": s["auth"],
                                                             "nodes": s["nodes"], "from_grants": s["granted"]}, w.id)
            else:
                audit.by(c, p, "mcp_server.edit", name, {k: {"was": before[k], "now": s[k]}
                                                         for k in mcp_servers.FIELDS if before[k] != s[k]}, w.id)
    except (mcp_servers.Invalid, mcp_servers.Conflict) as e:
        raise _refused(e) from None
    return mcp_out(c, mcp_servers.get(c, w.id, name), oauth.person_of(c, p.member_id))


# ---------------------------------------------------------------- signing in

def _in_own_conn(db_path, fn):
    """fn(conn) on a connection of its own, off the event loop (a sign-in waits for its node)."""
    def run():
        c = core_db.connect(db_path)
        try:
            return fn(c)
        finally:
            c.close()
    return asyncio.to_thread(run)


def _signing_on(c, w: Workspace, ext: str, nodes) -> list[str]:
    """The machines `nodes` names ("all": every one) that the extension is on (ext_scope.machines)."""
    on = ext_scope.machines(c, w.id, ext)
    if nodes == ext_scope.ALL:
        return on
    try:
        named = mcp_servers._where(nodes, "nodes")
    except mcp_servers.Invalid as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    if not named:
        raise ApiError(400, "invalid_request", "nodes: \"all\", or at least one machine")
    if on and not (both := [m for m in on if m in named]):
        raise ApiError(400, "invalid_request", f"nodes: {ext} is on {', '.join(on)}, not {', '.join(named)}")
    return both if on else []


def _account_sign_in(c, w: Workspace, p, ext: str, body: ExtensionSignInStart) -> ExtensionSignInOut:
    named = body.nodes if isinstance(body.nodes, list) and len(body.nodes) == 1 else None
    machines = named or _signing_on(c, w, ext, body.nodes)
    if len(machines) != 1:
        raise ApiError(400, "invalid_request", f"nodes: the one machine whose node signs in to the account ({ext} is "
                                               f"on {', '.join(ext_scope.machines(c, w.id, ext)) or 'no machine'})")
    if not c.execute("SELECT 1 FROM machine_keys WHERE approved_key IS NOT NULL").fetchone():
        raise ApiError(409, "conflict", "no machine's key is approved yet: approve one (Machines) so the value "
                                        "has somewhere to be sealed")
    if body.post is not None:     # its command's card (MB-1190): it follows this sign-in, and no second post is made
        try:
            form_cards.claim(c, w.id, p.member_id, body.post, ext)
        except form_cards.CardError as e:
            raise ApiError(e.status, CODES.get(e.status, "invalid_request"), str(e)) from None
        body.channel = None
    if body.channel is not None:
        ch = c.execute("SELECT * FROM channels WHERE id = ? AND workspace_id = ?", (body.channel, w.id)).fetchone()
        if ch is None or not board.may_post_in(c, ch, p.member_id):
            raise ApiError(404, "not_found", "channel: one of this workspace's that you can post in")
    try:
        with core_db.transaction(c):
            sid = sign_ins.start(c, w.id, p.member_id, ext, body.form, body.label, sessions.clean_machine(machines[0]),
                                 body.start, body.channel)
            if body.post is not None:
                form_cards.started_sign_in(c, body.post, sid)
    except sign_ins.SignInError as e:
        raise sign_in_error(e) from None
    return sign_in_out(c, sign_ins.row(c, sid))


def _github_sign_in(c, w: Workspace, p) -> ExtensionSignInOut:
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't connect GitHub")
    try:
        with core_db.transaction(c):
            return ExtensionSignInOut(state="open", url=github_app.install_url(c, w.id, p.member_id))
    except github_app.GitHubError as e:
        raise github_error(e) from None


def _queue_sign_in(request: Request, c, w: Workspace, p, ext: str, nodes) -> int:
    """Your OAuth sign-in to an MCP server (its record's auth oauth) or a packaged `[mcp]` extension: `oauth_start`
    on one machine of `nodes` that it's on, one whose node is there now and you aren't signed in on yet if there's
    such a one. Its tokens are resealed to the others from there (oauth.py)."""
    try:
        server = mcp_servers.get(c, w.id, ext)
    except mcp_servers.NotFound:
        server = None
    if server is not None and w.role == "guest":
        raise ApiError(403, "forbidden", "a guest doesn't sign in to the workspace's MCP servers")
    if server is not None and server["auth"] != "oauth":
        raise ApiError(400, "invalid_request", f"{ext} isn't signed in to: its auth is {server['auth']}")
    known = extension_releases.manifests(getattr(request.app.state.ctx, "registry", None), c,
                                         workspace_id=w.id).get(ext) if server is None else None
    if known is not None and known[0].mcp is None:
        raise ApiError(400, "invalid_request", f"{ext} has no sign-in of its own: pass `form` for one of its accounts")
    try:
        oauth.check_extension(ext)
    except oauth.OAuthError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    on = _signing_on(c, w, ext, nodes)
    if not on:
        raise ApiError(409, "conflict", f"{ext} is on no machine: " +
                       ("give it nodes first" if server is not None else "add it to one first"))
    yours = set(oauth.signed_in_on(c, ext, oauth.person_of(c, p.member_id)))
    machine = min(on, key=lambda m: (not vault.online(c, m), m in yours))
    t = core_db.now()
    with core_db.transaction(c):
        rid = c.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                 created_at, updated_at)
                           VALUES ('oauth_start', ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (core_db.dumps(jobparams.params("oauth_start", {"extension": ext, "person": p.handle, "started_by": p.handle})),
                         p.handle, p.member_id, names.known_machine(c, machine), w.id, t, t)).fetchone()[0]
        audit.by(c, p, "extension.sign_in", ext, {"machine": machine, "nodes": nodes}, w.id)
    return rid


@router.post("/workspaces/{ws}/extensions/{ext}/sign-in", response_model=ExtensionSignInOut, status_code=201,
             tags=["extensions"])
async def start_sign_in(ext: str, body: ExtensionSignInStart, request: Request, w: Workspace = Depends(workspace),
                        p=Depends(actor)):
    """Sign in, for you (from an app). With `form`, one of an extension's accounts (MB-216), on the one machine
    `nodes` comes down to: its node starts it; ask GET …/sign-ins/{id} until it's `code`, open `url` (on any
    device), then send what the page shows to …/sign-ins/{id}/code, and the value goes into the vault, sealed,
    never shown. Without `form`, the extension's own sign-in (MB-237), `open` with its `url`: GitHub's App install,
    for the whole workspace, or an OAuth MCP server's (one made with PUT, or a packaged one like Spacesheep), yours,
    whose link a node makes (within 20 seconds; else follow `job`). Core picks that node from `nodes` ("all" when
    left out): one the server is on, there now, and not signed in yet if it can. Once it's done, your tokens work
    on every machine the server is on, those that join later too, and the list's `signed_in` has them."""
    person_in_app(p)
    ctx = request.app.state.ctx
    if body.post is not None and body.form is None:
        raise ApiError(400, "invalid_request", "post: a form command's card, with its `form`")
    if body.form is not None:
        return await _in_own_conn(ctx.db_path, lambda c: _account_sign_in(c, w, p, ext, body))
    if ext == "github":
        return await _in_own_conn(ctx.db_path, lambda c: _github_sign_in(c, w, p))
    rid = await _in_own_conn(ctx.db_path, lambda c: _queue_sign_in(request, c, w, p, ext, body.nodes))
    get = lambda c: c.execute("SELECT status, message, result FROM requests WHERE id = ?", (rid,)).fetchone()  # noqa: E731
    deadline = time.monotonic() + SIGN_IN_WAIT
    while True:
        req = await _in_own_conn(ctx.db_path, get)
        if req["status"] in ("done", "failed", "cancelled") or time.monotonic() >= deadline:
            break
        await asyncio.sleep(0.25)
    url = (core_db.loads(req["result"], {}) or {}).get("url")
    state = "open" if req["status"] == "done" and url else \
        "failed" if req["status"] in ("done", "failed", "cancelled") else "starting"
    return ExtensionSignInOut(state=state, job=encode("job", rid), url=url,
                              error=(req["message"] or "the node gave no link") if state == "failed" else None)


# ---------------------------------------------------------------- a node's: whose tokens it refreshes


@router.get("/node/agent/oauth/refreshes", include_in_schema=False)
def node_oauth_refreshes(machine: str = Query(min_length=1, max_length=64), p=Depends(caller),
                         c: sqlite3.Connection = Depends(conn)):
    """`[{extension, person}]`: whose OAuth tokens this node's machine refreshes (one machine does each person's;
    the others load what it stores). It takes on any whose refresher has been away 15 minutes, or that the
    extension isn't on any more, when it holds their newest version."""
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "this is a node's, with its node's token")
    machine = sessions.clean_machine(machine)
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    with core_db.transaction(c):
        return oauth.refreshed_by(c, node_binding.workspace_of_machine(c, machine), machine)


# ---------------------------------------------------------------- the catalogue: from their own repos (MB-37)

class ReleaseIn(BaseModel):
    repo: str = Field(examples=["pointman-ai/pointman-rota", "rota"],
                      description="<owner>/pointman-<id> (or the old mb-<id>), on an account the workspace "
                                  "installed the GitHub App on; or only the id, for its repo on any of them")
    tag: str | None = Field(None, examples=["v0.6.0"], description="a release's tag; left out, its newest release")
    allow_unverified: bool = Field(False, description="an owner, an admin or one of the workspace's nodes confirmed "
                                   "the marketplace's warning for a community publisher's extension (a 409 "
                                   "`unverified_publisher` without it)")


@router.post("/workspaces/{ws}/extensions", status_code=201, response_model=ExtensionOut, tags=["extensions"],
             responses={409: {"description": "`unverified_publisher`, with `publisher`, `repo` and `tier`: the "
                                             "marketplace lists the repo as a community publisher's, so the caller "
                                             "confirms that with `allow_unverified`"}})
def add_to_catalogue(body: ReleaseIn, request: Request, w: Workspace = Depends(workspace),
                     p=Depends(person_node_or_agent), c: sqlite3.Connection = Depends(conn)):
    """Add an extension from its own repo to the workspace's catalogue (owners and admins, or one of the
    workspace's nodes: `pm add owner/repo`): core fetches the release through the GitHub App (a public repo's from
    GitHub's public API, without it), checks its extension.toml (the repo's id, the tag's version), packs it and
    keeps it. Later releases come in by themselves, from GitHub's release events (a public repo's, asked for every
    30 minutes). A repo outside MB_EXTENSION_OWNERS is the marketplace's to vouch for: official and verified ones
    are added, a community one only with `allow_unverified`, from an owner, an admin or one of the workspace's
    nodes, as an agent's `pointman add` is (James, 21796 [21893]; docs/dev/marketplace.md, "Installing from it").
    Nodes install it with `pointman add <id>`, or from the apps."""
    if _agent(p) and w.role != "guest":
        raise ApiError(403, "forbidden", f"{body.repo.strip()} isn't in the workspace's catalogue, and bringing a repo "
                                         "in is a person's: ask an owner or admin to run `pointman add` for it")
    _changer(w, p, "change its catalogue of extensions")
    taken = extension_releases.taken(request.app.state.ctx.registry)
    try:
        got = extension_releases.add(c, w.id, body.repo.strip(), body.tag, p, taken,
                                     allow_unverified=body.allow_unverified)
    except extension_releases.ReleaseError as e:
        raise ApiError(e.status, e.code or CODES.get(e.status, "unavailable"), str(e), more=e.more) from None
    except github_app.GitHubError as e:
        raise ApiError(e.status, "unavailable", str(e)) from None
    return extension_out(got.manifest, got.source)


@router.delete("/workspaces/{ws}/extensions/{ext}", tags=["extensions"],
               responses={204: {"description": "an MCP server, removed"}})
def delete_extension(ext: str, request: Request, w: Workspace = Depends(workspace), p=Depends(caller),
                     c: sqlite3.Connection = Depends(conn)) -> dict:
    """Remove one of the workspace's MCP servers (204): the agents it was for restart without it when each is next
    idle; its secrets stay in the vault, and sign-ins with it. Or take an extension from its own repo out of the
    workspace's catalogue, every version (`{removed, versions}`): nodes that have it keep it until it's removed
    there, and GitHub's next release adds it again. Owners and admins, or one of the workspace's nodes."""
    if c.execute("SELECT 1 FROM mcp_servers WHERE workspace_id = ? AND name = ?", (w.id, ext)).fetchone():
        _changer(w, p, "set up its MCP servers (an agent asks for one with ask_mcp_server)")
        with core_db.transaction(c):
            s = mcp_servers.remove(c, w.id, ext)
            audit.by(c, p, "mcp_server.remove", ext, {"transport": s["transport"], "agents": s["agents"],
                                                      "nodes": s["nodes"]}, w.id)
        return Response(status_code=204)
    _changer(w, p, "change its catalogue of extensions")
    with core_db.transaction(c):
        n = extension_releases.remove(c, w.id, ext)
        if n:
            ext_scope.forget(c, w.id, ext)
            audit.by(c, p, "extension.unlisted", ext, {"versions": n}, w.id)
    if not n:
        raise not_found("extension")
    return {"removed": ext, "versions": n}


@router.put("/workspaces/{ws}/extensions/{name}/agents/{handle}", status_code=204, tags=["extensions"])
def grant_extension(name: str, handle: str, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn)):
    """Give an agent an extension (owners and admins): a behaviour (its guidance in the agent's runs), one of the
    workspace's MCP servers, or a claude.ai connector (`claude.ai Gmail`). Its session restarts with a server once
    it's idle. 404 for a name that's none of those."""
    return _grant(name, handle, request, w, p, c, True)


@router.delete("/workspaces/{ws}/extensions/{name}/agents/{handle}", status_code=204, tags=["extensions"])
def revoke_extension(name: str, handle: str, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
                     c: sqlite3.Connection = Depends(conn)):
    """Take an extension away from an agent (owners and admins), as PUT gives it."""
    return _grant(name, handle, request, w, p, c, False)


def _grant(name: str, handle: str, request: Request, w: Workspace, p, c: sqlite3.Connection, on: bool) -> Response:
    try:
        with core_db.transaction(c):
            agent_extensions.grant(c, getattr(request.app.state.ctx, "registry", None), p, w.id, name, handle, on)
    except PermissionError as e:
        raise ApiError(403, "forbidden", str(e)) from None
    except agent_extensions.Missing as e:
        raise ApiError(404, "not_found", str(e)) from None
    except (mcp_servers.Invalid, mcp_servers.NotFound) as e:
        raise _refused(e) from None
    return Response(status_code=204)
