"""An app's first screen in one answer (thread 7376, spec 4: ionet's [7455], iolaunch's [7500]).

`GET …/launch` replaces the dozen and more requests the apps make when they start. Each field is the
answer of the route it replaces, made by that route's own code, so the apps decode it with the models
they have. `cursor` is read first: whatever changes while the rest is built comes as events after it.

A part that fails is null, and `errors` names it, so the first screen still draws from the others.
A part only a person's app reads (settings, themes, the layout, machines' keys) is one of those for
an agent's token.
"""

from __future__ import annotations

import logging
import sqlite3
from collections.abc import Callable

from fastapi import APIRouter, Depends, Query, Request
from pydantic import BaseModel, Field

from .. import board
from .. import themes as person_themes
from . import agents, config, conversations, events, extensions, items, panes, people, project_files, today
from .common import ApiError, Workspace, conn, encode, moment, person, workspace
from .conversations import actor, core
from .docs import DocOut, list_docs
from .models import (AgentOut, ChannelOut, ConfigOut, ConnectedProject, InboxPage, ItemOut, LayoutOut, MachineKeyOut,
                     MemberOut, MeOut, NeedsYouItem, NodeOut, Page, RunOut, StatusOut, ThemesVersion, TodayOut,
                     WorkspaceExtensionOut)

router = APIRouter()
log = logging.getLogger(__name__)


class LaunchOut(BaseModel):
    """What an app's first screen needs, each part as its own route answers it."""
    cursor: str = Field(examples=["evt_52210"], description="follow `…/events` from here: read before the rest, so "
                                                             "nothing that changed while this was built is missed")
    me: MeOut | None = Field(None, description="GET /v1/me")
    members: list[MemberOut] | None = Field(None, description="…/members")
    agents: list[AgentOut] | None = Field(None, description="…/agents: which wake when mentioned")
    channels: list[ChannelOut] | None = Field(None, description="…/channels, with your unread counts")
    needs_you: list[NeedsYouItem] | None = Field(None, description="…/needs-you")
    inbox: InboxPage | None = Field(None, description="…/inbox: since `since` (up to 200), else its first 100")
    runs: Page[RunOut] | None = Field(None, description="…/runs: those at work at any time since `since` (the running "
                                                        "ones too, up to 100), else the running ones")
    closed: Page[ItemOut] | None = Field(None, description="…/items: tasks done since `since` (up to 500); null "
                                                           "without it")
    nodes: list[NodeOut] | None = Field(None, description="…/nodes")
    status: StatusOut | None = Field(None, description="…/status: core's version and the workspace's counts")
    machine_keys: list[MachineKeyOut] | None = Field(None, description="…/machines: machines' keys for secrets")
    config: ConfigOut | None = Field(None, description="GET /v1/me/config")
    themes: ThemesVersion | None = Field(None, description="your themes' version: GET /v1/me/themes once it moved")
    layout: LayoutOut | None = Field(None, description="…/layout: this device's")
    docs: list[DocOut] | None = Field(None, description="…/docs")
    extensions: list[WorkspaceExtensionOut] | None = Field(None, description="…/extensions")
    projects: list[ConnectedProject] | None = Field(None, description="…/projects")
    today: TodayOut | None = Field(None, description="…/today, in your time zone: null without `tz`")
    errors: dict[str, str] = Field(default_factory=dict, description="each part that failed (it's null), and why")


PARTS = tuple(f for f in LaunchOut.model_fields if f not in ("cursor", "errors"))


@router.get("/workspaces/{ws}/launch", response_model=LaunchOut, tags=["workspaces"])
def launch(request: Request,
           only: str | None = Query(None, description="just these parts, comma separated; the rest are null"),
           since: str | None = Query(None, description="ISO 8601, the app's local midnight: `inbox`, `runs` and "
                                     "`closed` are what's happened since then"),
           tz: str | None = Query(None, description="your time zone, an IANA one (Europe/London): `today` is Today "
                                  "there"),
           w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
           x=Depends(core)):
    """Everything an app's first screen needs, in one answer (thread 7376): each part as its own route
    answers it, the events cursor read first. A part that fails is null and named in `errors`."""
    want = [s.strip() for s in only.split(",") if s.strip()] if only is not None else list(PARTS)
    if unknown := [s for s in want if s not in PARTS]:
        raise ApiError(400, "invalid_request", f"only: {', '.join(unknown)}? It takes {', '.join(PARTS)}")
    moment("since", since)
    cursor = encode("event", events.newest(c))
    build: dict[str, Callable[[], object]] = {
        "me": lambda: people.me(request, p, c),
        "members": lambda: people.list_members(request, w, c),
        "agents": lambda: agents.list_agents(w, p, c),
        "channels": lambda: conversations.list_channels(w, p, c, x),
        "needs_you": lambda: conversations.list_needs_you(w, p, c, x),
        "inbox": lambda: conversations.list_inbox(after=None, limit=200 if since else 100, since=since, w=w, p=p,
                                                  c=c, x=x),
        "runs": lambda: agents.list_runs(active=since is None, channel=None, agent=None, after=None, limit=100,
                                         since=since, w=w, p=p, c=c),
        "closed": lambda: items.list_items(level="task", category="done", ready=None, mine=False, open=False, q=None,
                                           closed_since=since, limit=500, w=w, p=p, c=c) if since else None,
        "nodes": lambda: people.list_nodes(request, w, c),
        "status": lambda: people.status(request, w, c),
        "machine_keys": lambda: people.list_machines(w, person(p), c),
        "config": lambda: config.get_config(person(p), c, on=None, layers=False),   # a direct call: every argument
        "themes": lambda: ThemesVersion(version=person_themes.version(c, person(p).member_id)),
        "layout": lambda: panes.get_layout(w, person(p), c),
        "docs": lambda: list_docs(w, c),
        "extensions": lambda: extensions.list_workspace_extensions(request, w, p, c),
        "projects": lambda: project_files.list_projects(archived=False, w=w, p=p, c=c),     # live ones, as GET does
        "today": lambda: today.build(c, x, w, person(p), tz) if tz else None,
    }
    out = LaunchOut(cursor=cursor)
    for part in dict.fromkeys(want):
        try:
            setattr(out, part, build[part]())
        except (ApiError, board.BoardError) as e:
            out.errors[part] = getattr(e, "message", None) or str(e)
        except Exception as e:  # noqa: BLE001 - one part mustn't cost the first screen the others
            log.exception("launch: %s failed", part)
            out.errors[part] = f"couldn't be read ({type(e).__name__})"
    return out
