"""launch_service.proto's GetLaunch in core (TYPES-5): an app's first screen in one answer, as /v1's launch is. Each
part is made by the typed call it replaces (its implementation, from routes.all_impls), and only for that call's
callers, so a part only a person reads fails for an agent's token as the call itself would. The events cursor is
read first; a part that fails is left out and named in `errors`, so the screen still draws from the others. A list
part is its call's first page, at the most that call gives: its `page.next` says when there's more."""

from __future__ import annotations

import inspect
import logging
from functools import cache

import anyio
from google.protobuf.message import Message

from pointman.v1 import agents_service_pb2 as agents
from pointman.v1 import attention_service_pb2 as attention
from pointman.v1 import common_pb2, refs_pb2, launch_pb2, projects_pb2
from pointman.v1 import config_service_pb2 as config
from pointman.v1 import conversations_service_pb2 as conversations
from pointman.v1 import docs_service_pb2 as docs
from pointman.v1 import extensions_service_pb2 as extensions
from pointman.v1 import launch_service_pb2 as svc
from pointman.v1 import nodes_service_pb2 as nodes
from pointman.v1 import panes_service_pb2 as panes
from pointman.v1 import people_service_pb2 as people
from pointman.v1 import projects_service_pb2 as projects
from pointman.v1 import today_service_pb2 as today
from pointman.v1 import workspaces_service_pb2 as workspaces
from pointman.v1 import you_service_pb2 as you

from ..server import board
from ..server import themes as person_themes
from ..server.v1 import events
from ..server.v1.common import ApiError, encode
from .doors import descriptors, doors
from .routes import Call, all_impls, kind_of

log = logging.getLogger(__name__)
Launch = launch_pb2.Launch
CALLERS = {"people": 1, "agents": 2, "nodes": 3}


@cache
def callers() -> dict[str, list[str]]:
    """Each call's callers, as its doors say: {"MeService.GetMe": ["people", "agents", "nodes"]}."""
    return {f"{s['service']}.{m['method']}": m["callers"] for s in doors(descriptors())["services"] for m in s["methods"]}


def page(limit: int) -> common_pb2.PageRequest:
    return common_pb2.PageRequest(limit=limit)


def calls(req: svc.GetLaunchRequest) -> dict[int, tuple[str, Message | None]]:
    """Each part's call and its request; no request: not this time (closed tasks without `since`, Today without `tz`)."""
    w = req.workspace
    since = req.since if req.HasField("since") else None
    return {
        Launch.PART_ME: ("MeService.GetMe", you.GetMeRequest()),
        Launch.PART_MEMBERS: ("MemberService.ListMembers", people.ListMembersRequest(workspace=w, page=page(500))),
        Launch.PART_AGENTS: ("AgentService.ListAgents", agents.ListAgentsRequest(workspace=w, page=page(200))),
        Launch.PART_CHANNELS: ("ChannelService.ListChannels", conversations.ListChannelsRequest(workspace=w)),
        Launch.PART_NEEDS_YOU: ("NeedsYouService.ListNeedsYou", attention.ListNeedsYouRequest(workspace=w)),
        Launch.PART_INBOX: ("InboxService.ListInbox",
                            attention.ListInboxRequest(workspace=w, since=since, page=page(200 if since else 100))),
        Launch.PART_RUNS: ("RunService.ListRuns",
                           agents.ListRunsRequest(workspace=w, active=since is None, since=since, page=page(100))),
        Launch.PART_CLOSED: ("TaskService.ListTasks", projects.ListTasksRequest(
            workspace=w, category=projects_pb2.CATEGORY_DONE, closed_since=since, page=page(500)) if since else None),
        Launch.PART_NODES: ("NodeService.ListNodes", nodes.ListNodesRequest(workspace=w, page=page(200))),
        Launch.PART_STATUS: ("WorkspaceService.GetWorkspaceStatus", workspaces.GetWorkspaceStatusRequest(workspace=w)),
        Launch.PART_MACHINES: ("MachineService.ListMachines", nodes.ListMachinesRequest(workspace=w, page=page(200))),
        Launch.PART_CONFIG: ("ConfigService.GetConfig", config.GetConfigRequest()),
        Launch.PART_THEMES: ("ThemeService.ListThemes", None),   # only its version: below
        Launch.PART_LAYOUT: ("PaneLayoutService.GetPaneLayout", panes.GetPaneLayoutRequest(workspace=w)),
        Launch.PART_DOCS: ("DocService.ListDocs", docs.ListDocsRequest(workspace=w)),
        Launch.PART_EXTENSIONS: ("ExtensionService.ListExtensions",
                                 extensions.ListExtensionsRequest(workspace=w, page=page(200))),
        Launch.PART_PROJECTS: ("ProjectService.ListProjects", projects.ListProjectsRequest(workspace=w, archived=False)),
        Launch.PART_TODAY: ("TodayService.GetToday",
                            today.GetTodayRequest(workspace=w, tz=req.tz) if req.HasField("tz") else None),
        Launch.PART_ASKED: ("NeedsYouService.ListAsked", attention.ListAskedRequest(workspace=w)),
    }


async def GetLaunch(req: svc.GetLaunchRequest, x: Call) -> svc.GetLaunchResponse:
    out = Launch(cursor=refs_pb2.EventRef(id=encode("event", events.newest(x.c))))
    impls, todo = all_impls(), calls(req)
    for part in dict.fromkeys(req.only or [p for p in Launch.Part.values() if p]):
        name, sub = todo[part]
        who = callers()[name]
        try:
            if kind_of(x.p) not in {CALLERS[c] for c in who}:
                raise ApiError(403, "forbidden", f"{name.split('.')[1]} is for {' and '.join(who)}")
            if part == Launch.PART_THEMES:   # as /v1's launch: the version alone, so an app fetches them once it moved
                out.themes_version = person_themes.version(x.c, x.p.member_id)
                continue
            if sub is None:
                continue
            if inspect.iscoroutinefunction(impls[name]):
                got = await impls[name](sub, x)
            else:   # a sync part off the event loop, as routes.py runs a sync call
                got = await anyio.to_thread.run_sync(impls[name], sub, x)
                if inspect.isawaitable(got):
                    got = await got
            getattr(out, Launch.Part.Name(part).removeprefix("PART_").lower()).CopyFrom(got)
        except (ApiError, board.BoardError) as e:
            out.errors.add(part=part, message=getattr(e, "message", None) or str(e))
        except Exception as e:  # noqa: BLE001 - one part mustn't cost the first screen the others
            log.exception("launch: %s failed", Launch.Part.Name(part))
            out.errors.add(part=part, message=f"couldn't be read ({type(e).__name__})")
    return svc.GetLaunchResponse(launch=out)


IMPLS = {"LaunchService.GetLaunch": GetLaunch}
