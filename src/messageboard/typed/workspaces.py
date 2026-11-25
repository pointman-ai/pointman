"""workspaces_service.proto and people_service.proto in core (TYPES-5): the workspaces you're in, core's status, who
still calls /api, the audit, members and their profiles. Each call is today's /v1 route underneath, answered as the
.proto's messages. Lists /v1 answers whole are paged here, `after` being how many came before."""

from __future__ import annotations

import re
from functools import cache

from google.protobuf import json_format
from google.type import date_pb2

from pointman.v1 import (
    common_pb2,
    conversations_pb2,
    options_pb2,
    people_pb2,
    people_service_pb2,
    refs_pb2,
    workspaces_pb2,
    workspaces_service_pb2,
)

from ..server import audit, board
from ..server import db as core_db
from ..server.v1 import conversations as v1_conv
from ..server.v1 import people as v1_people
from ..server.v1.common import ApiError, not_found
from . import convert
from .convert import stamp
from .posts import posts_pb
from .routes import Call

KINDS = convert.MEMBER_KINDS
ROLES = {"owner": people_pb2.Member.ROLE_OWNER, "admin": people_pb2.Member.ROLE_ADMIN,
         "member": people_pb2.Member.ROLE_MEMBER, "guest": people_pb2.Member.ROLE_GUEST,
         "agent": people_pb2.Member.ROLE_AGENT}
TOKENS = {"app": workspaces_pb2.TOKEN_KIND_APP, "node": workspaces_pb2.TOKEN_KIND_NODE,
          "agent": workspaces_pb2.TOKEN_KIND_AGENT, "read": workspaces_pb2.TOKEN_KIND_READ}


def paged(items: list, page: common_pb2.PageRequest, default: int = 100, most: int = 500) -> tuple[list, common_pb2.PageInfo]:
    """A page of a list /v1 answers whole: `after` is how many came before it, `limit` how many at most."""
    if page.HasField("after") and not page.after.isdigit():
        raise ApiError(422, "invalid_request", "page.after: the `next` of the page before")
    if page.HasField("limit") and not 1 <= page.limit <= most:
        raise ApiError(422, "invalid_request", f"page.limit: 1 to {most}")
    start = int(page.after) if page.HasField("after") else 0
    limit = page.limit if page.HasField("limit") else default
    info = common_pb2.PageInfo()
    if start + limit < len(items):
        info.next = str(start + limit)
    return items[start:start + limit], info


def given(changes, mask, allowed: set[str], what: str) -> set[str]:
    """An update's change list (AIP-134): the mask's paths, else the fields given; any other is refused."""
    paths = set(mask.paths) if mask.paths else {f.name for f, _ in changes.ListFields()}
    if paths - allowed:
        raise ApiError(422, "invalid_request", f"changes: {what}, not {', '.join(sorted(paths - allowed))}")
    return paths


def workspace_pb(w, days: dict[int, int] | None = None) -> conversations_pb2.Workspace:
    """Today's WorkspaceOut (or the routes' Workspace) as a Workspace, with your role, and how many days it keeps its
    agents' runs' words (`days`, from trace_days(), by workspace)."""
    wid = w.id if isinstance(w.id, str) else f"ws_{w.id}"
    out = conversations_pb2.Workspace(id=wid, slug=w.slug, name=w.name,
                                      role=ROLES.get(w.role, people_pb2.Member.ROLE_UNSPECIFIED))
    if getattr(w, "trace_days", None) is not None:
        out.trace_days = w.trace_days
    elif days is not None:
        out.trace_days = days.get(convert.number(wid), 0)
    return out


def trace_days(c, workspaces) -> dict[int, int]:
    """Each workspace's trace_days (MB-669), by its number."""
    ids = sorted({convert.number(w.id if isinstance(w.id, str) else f"ws_{w.id}") for w in workspaces})
    if not ids:
        return {}
    return {r[0]: r[1] for r in c.execute(f"SELECT id, trace_days FROM workspaces WHERE id IN ({convert.marks(ids)})",
                                          ids)}


def member_pb(m, unlock_all: bool | None = None, parents: dict[str, str] | None = None,
              extension: str | None = None, client: str | None = None) -> people_pb2.Member:
    """Today's MemberOut as a Member: `parents` has the ids of agents' sessions' parents, by handle; `extension` the
    extension a robot is the own account of (EXT-83)."""
    out = people_pb2.Member(id=m.id, kind=KINDS.get(m.kind, 0), handle=m.handle, name=m.name,
                            role=ROLES.get(m.role, 0), online=m.online)
    if m.description is not None:
        out.description = m.description
    if m.last_seen_at:
        out.last_seen_at.CopyFrom(stamp(m.last_seen_at))
    if m.avatar_url:
        out.avatar_url = m.avatar_url
    if m.session is not None:
        s = out.session
        s.agent.id, s.open = m.id, m.session.open
        if m.session.machine:
            s.machine.name = m.session.machine
            out.machine.name = m.session.machine
        if m.session.folder:
            s.folder = m.session.folder
        if m.session.parent and (parent := (parents or {}).get(m.session.parent)):
            s.parent.id = parent
    if unlock_all is not None:
        out.unlock_all = unlock_all
    if extension:
        out.extension.id = extension
    if m.kind == "agent" and client:
        out.client_extension.id = client
    return out


def handle_ids(c, handles: list[str]) -> dict[str, str]:
    """Members' ids by handle."""
    if not handles:
        return {}
    marks = ",".join("?" * len(handles))
    return {r["handle"]: f"mem_{r['id']}" for r in c.execute(f"SELECT id, handle FROM members WHERE handle IN ({marks})",
                                                             handles)}


def unlocked(c, ids: list[str]) -> dict[str, tuple[bool, str | None, str | None, str | None]]:
    """Each of these members (mem_7): whether everything the apps unlock is open to them, the extension a robot
    is the own account of (EXT-83), an agent's client extension, and its handle as shown (board.mention_of)."""
    if not ids:
        return {}
    numbers = [int(i.split("_", 1)[1]) for i in ids]
    from ..server import agent_registry, answer
    have = answer.rows()
    known = {n: r for n in numbers if have is not None and (r := have.members.get(n)) is not None
             and {"unlock_all", "extension", "client_extension", "handle", "name", "shown"} <= r.keys()}
    rest = [n for n in numbers if n not in known]
    marks = ",".join("?" * len(rest))
    rows = [*known.values(), *(c.execute(
        f"SELECT m.id, m.handle, m.name, m.shown, m.unlock_all, m.extension, {agent_registry.member_client_columns()} "
        f"FROM members m {agent_registry.member_client_joins()} WHERE m.id IN ({marks})", rest).fetchall()
        if rest else [])]
    return {f"mem_{r['id']}": (bool(r["unlock_all"]), r["extension"], r["client_extension"], board.mention_of(r))
            for r in rows}


def members(x: Call, rows) -> list[people_pb2.Member]:
    """Today's MemberOuts as Members, with what MemberOut leaves out: unlock_all, a robot's extension, and sessions'
    parents' ids."""
    flags = unlocked(x.c, [m.id for m in rows])
    parents = handle_ids(x.c, sorted({m.session.parent for m in rows if m.session is not None and m.session.parent}))
    out = []
    for m in rows:
        unlock_all, extension, client, mention = flags.get(m.id, (False, None, None, None))
        out.append(pb := member_pb(m, unlock_all, parents, extension, client))
        if mention:
            pb.mention = mention
    return out


def handle_of(x: Call, ref: refs_pb2.MemberRef) -> str:
    """A MemberRef's handle: as given, or its id's."""
    if ref.name:
        return ref.name.lower()
    row = x.c.execute("SELECT handle FROM members WHERE id = ?", (int(ref.id.split("_", 1)[1]),)).fetchone()
    if row is None:
        raise not_found("member")
    return row["handle"]


# ---------------------------------------------------------------- workspaces


def ListWorkspaces(req: workspaces_service_pb2.ListWorkspacesRequest, x: Call) -> workspaces_service_pb2.ListWorkspacesResponse:
    items, page = paged(v1_people.list_workspaces(p=x.p, c=x.c), req.page)       # (each with its trace_days)
    return workspaces_service_pb2.ListWorkspacesResponse(workspaces=[workspace_pb(w) for w in items], page=page)


def GetWorkspace(req: workspaces_service_pb2.GetWorkspaceRequest, x: Call) -> workspaces_service_pb2.GetWorkspaceResponse:
    w = v1_people.get_workspace(w=x.w)
    return workspaces_service_pb2.GetWorkspaceResponse(workspace=workspace_pb(w, trace_days(x.c, [w])))


def UpdateWorkspace(req: workspaces_service_pb2.UpdateWorkspaceRequest,
                    x: Call) -> workspaces_service_pb2.UpdateWorkspaceResponse:
    """How long it keeps its agents' runs' words (MB-669; James, thread 23172 [23403]): its owners and admins, through
    an app (the call is people's alone), audited with the old and new values."""
    if x.w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "only the workspace's owners and admins change its settings")
    paths = given(req.changes, req.update_mask, {"trace_days"}, "trace_days only")   # nothing given: no change
    if "trace_days" in paths:
        was = x.c.execute("SELECT trace_days FROM workspaces WHERE id = ?", (x.w.id,)).fetchone()[0]
        if was != req.changes.trace_days:
            with core_db.transaction(x.c):
                x.c.execute("UPDATE workspaces SET trace_days = ? WHERE id = ?", (req.changes.trace_days, x.w.id))
                audit.by(x.c, x.p, "workspace.update", f"ws_{x.w.id}",
                         {"trace_days": {"from": was, "to": req.changes.trace_days}}, workspace_id=x.w.id)
    w = v1_people.get_workspace(w=x.w)
    return workspaces_service_pb2.UpdateWorkspaceResponse(workspace=workspace_pb(w, trace_days(x.c, [w])))


STORAGE = {"local": workspaces_pb2.WorkspaceStatus.STORAGE_LOCAL, "s3": workspaces_pb2.WorkspaceStatus.STORAGE_S3}
DATABASE = {"sqlite": workspaces_pb2.WorkspaceStatus.DATABASE_SQLITE,
            "postgres": workspaces_pb2.WorkspaceStatus.DATABASE_POSTGRES}


def GetWorkspaceStatus(req: workspaces_service_pb2.GetWorkspaceStatusRequest,
                       x: Call) -> workspaces_service_pb2.GetWorkspaceStatusResponse:
    s = v1_people.status(x.request, w=x.w, c=x.c)
    n = s.counts
    out = workspaces_pb2.WorkspaceStatus(
        version=s.version, api=s.api, storage=STORAGE.get(s.storage, 0), database=DATABASE.get(s.database, 0),
        time=stamp(s.time), counts=workspaces_pb2.WorkspaceStatus.Counts(
            files=n.files, versions=n.versions, open_notes=n.open_notes, open_jobs=n.open_jobs,
            bytes_stored=n.bytes_stored))
    return workspaces_service_pb2.GetWorkspaceStatusResponse(workspace_status=out)


def ListApiCalls(req: workspaces_service_pb2.ListApiCallsRequest, x: Call) -> workspaces_service_pb2.ListApiCallsResponse:
    rows = v1_people.list_api_calls(req.days if req.HasField("days") else 1, w=x.w, c=x.c)
    items, page = paged(rows, req.page)
    out = []
    for r in items:
        y, m, d = (int(part) for part in r.day.split("-"))
        out.append(workspaces_pb2.ApiCall(day=date_pb2.Date(year=y, month=m, day=d), method=r.method, route=r.route,
                                          caller=r.caller, kind=TOKENS.get(r.kind, 0), count=r.count,
                                          last_at=stamp(r.last_at)))
    return workspaces_service_pb2.ListApiCallsResponse(api_calls=out, page=page)


# an action whose target the audit keeps by name: the kind it names (machine.approve's mac-m4, extension.install's rota)
TARGET_NAMED = {"machine": "machine", "node": "machine", "extension": "extension", "secret": "secret",
                "project": "project"}


@cache
def target_fields() -> dict[str, str]:
    """ObjectRef's field for each kind's id prefix: post for post_12, device for dev_3, workflow for flow_5."""
    return {p: f.name for f in refs_pb2.ObjectRef.DESCRIPTOR.fields if f.message_type is not None
            and (p := f.message_type.GetOptions().Extensions[options_pb2.id_prefix])}


def target_pb(action: str, target: str) -> refs_pb2.ObjectRef | None:
    """An audit row's target, which the audit keeps as text (an id, @handle, member:N, or a name its action's kind
    says), as an ObjectRef; None for text no Ref names (a token's name, an extension's file)."""
    def ref(field: str, **half) -> refs_pb2.ObjectRef:
        cls = getattr(refs_pb2, refs_pb2.ObjectRef.DESCRIPTOR.fields_by_name[field].message_type.name)
        return refs_pb2.ObjectRef(**{field: cls(**half)})
    if target.startswith("@"):
        return ref("member", name=target[1:])
    if target.startswith("member:") and target[7:].isdigit():
        return ref("member", id=f"mem_{target[7:]}")
    if (m := re.fullmatch(r"([a-z]+)_[1-9][0-9]*", target)) and (field := target_fields().get(m.group(1))):
        return ref(field, id=target)
    if action.startswith("github.") and re.fullmatch(r"[\w.-]+/[\w.-]+", target):   # a repo: its link
        return refs_pb2.ObjectRef(url=f"https://github.com/{target}")
    if (field := TARGET_NAMED.get(action.split(".", 1)[0])) is not None:
        named = "name" in refs_pb2.ObjectRef.DESCRIPTOR.fields_by_name[field].message_type.fields_by_name
        return ref(field, **({"name": target} if named else {"id": target}))   # (an extension's id is its name)
    return None


def ListAuditEvents(req: workspaces_service_pb2.ListAuditEventsRequest,
                    x: Call) -> workspaces_service_pb2.ListAuditEventsResponse:
    """The audit, newest first: `after` is the `next` of the page before (an audit row's cursor), as /v1 pages it."""
    if req.page.HasField("limit") and not 1 <= req.page.limit <= 500:
        raise ApiError(422, "invalid_request", "page.limit: 1 to 500")
    got = v1_people.list_audit(req.page.after if req.page.HasField("after") else None,
                               req.page.limit if req.page.HasField("limit") else 100, w=x.w, c=x.c)
    ids = handle_ids(x.c, sorted({a.by for a in got.items if a.by}))
    out = workspaces_service_pb2.ListAuditEventsResponse()
    for a in got.items:
        e = out.audit_events.add(at=stamp(a.at), by_kind=TOKENS.get(a.by_kind, 0), action=a.action)
        if a.target and (target := target_pb(a.action, a.target)) is not None:
            e.target.CopyFrom(target)
        if a.by and a.by in ids:
            e.by.id = ids[a.by]
        if a.app:
            e.app.id = a.app
        if a.detail:
            json_format.ParseDict(a.detail, e.detail)
    out.linked.CopyFrom(convert.linked(x, *out.audit_events))
    if got.next:
        out.page.next = got.next
    return out


# ---------------------------------------------------------------- members and profiles


def ListMembers(req: people_service_pb2.ListMembersRequest, x: Call) -> people_service_pb2.ListMembersResponse:
    rows = v1_people.list_members(x.request, w=x.w, c=x.c)
    if req.HasField("kind"):
        rows = [m for m in rows if KINDS.get(m.kind) == req.kind]
    items, page = paged(rows, req.page)
    listed = members(x, items)   # an agent session's parent off this page comes as a summary beside them
    return people_service_pb2.ListMembersResponse(members=listed, page=page, linked=convert.linked(x, *listed))


def GetMember(req: people_service_pb2.GetMemberRequest, x: Call) -> people_service_pb2.GetMemberResponse:
    m = v1_people.member_row(x.c, x.ctx, x.w, handle_of(x, req.member))
    member = members(x, [m])[0]
    return people_service_pb2.GetMemberResponse(member=member, linked=convert.linked(x, member))


def UpdateMember(req: people_service_pb2.UpdateMemberRequest, x: Call) -> people_service_pb2.UpdateMemberResponse:
    from ..server.v1.models import MemberChanges

    paths = given(req.changes, req.update_mask, {"unlock_all"},
                  "only unlock_all changes here (each member changes their own name, handle and description)")
    body = MemberChanges(unlock_all=req.changes.unlock_all if "unlock_all" in paths else None)
    m = v1_people.edit_member(handle_of(x, req.member), body, x.request, w=x.w, p=x.p, c=x.c)
    return people_service_pb2.UpdateMemberResponse(member=members(x, [m])[0])


def CreateMember(req: people_service_pb2.CreateMemberRequest, x: Call) -> people_service_pb2.CreateMemberResponse:
    from ..server import robots
    from ..server import workflows as wf

    if not wf.owner(x.c, x.w.id, x.p.member_id):
        raise ApiError(403, "forbidden", "only the workspace's owners make its robots")
    try:
        with core_db.transaction(x.c):
            rid = robots.workspace_robot(x.c, x.w.id, req.handle, req.name.strip(), x.p.member_id)
            audit.by(x.c, x.p, "robot.create", f"@{req.handle}", {"member": rid, "name": req.name.strip()}, x.w.id)
    except robots.Taken as e:
        raise ApiError(409, "conflict", str(e)) from None
    return people_service_pb2.CreateMemberResponse(member=members(x, [v1_people.member_row(x.c, x.ctx, x.w,
                                                                                          req.handle)])[0])


def GetProfile(req: people_service_pb2.GetProfileRequest, x: Call) -> people_service_pb2.GetProfileResponse:
    if req.page.HasField("limit") and not 1 <= req.page.limit <= 100:
        raise ApiError(422, "invalid_request", "page.limit: 1 to 100")
    got = v1_conv.get_profile(handle_of(x, req.member), req.page.after if req.page.HasField("after") else None,
                         req.page.limit if req.page.HasField("limit") else 30, w=x.w, p=x.p, c=x.c, x=x.ctx)
    s = got.stats
    profile = workspaces_pb2.Profile(member=refs_pb2.MemberRef(id=got.member.id), posts=s.posts,
                                     channels_made=s.channels_made)
    if s.first_post_at:
        profile.first_post_at.CopyFrom(stamp(s.first_post_at))
    if s.last_post_at:
        profile.last_post_at.CopyFrom(stamp(s.last_post_at))
    posts, activity = posts_pb(x.c, [item.post for item in got.posts])
    out = people_service_pb2.GetProfileResponse(profile=profile, member=members(x, [got.member])[0], posts=posts,
                                                activity=activity)
    for ch in s.channels:
        out.profile.channels.add(channel=refs_pb2.ChannelRef(id=ch["id"]), posts=ch["posts"])
    out.linked.CopyFrom(convert.linked(x, out.profile, *out.posts))
    if got.next:
        out.page.next = got.next
    return out


IMPLS = {
    **{f"WorkspaceService.{fn.__name__}": fn for fn in (ListWorkspaces, GetWorkspace, UpdateWorkspace,
                                                        GetWorkspaceStatus)},
    "ApiCallService.ListApiCalls": ListApiCalls,
    "AuditEventService.ListAuditEvents": ListAuditEvents,
    **{f"MemberService.{fn.__name__}": fn for fn in (ListMembers, GetMember, UpdateMember, CreateMember)},
    "ProfileService.GetProfile": GetProfile,
}
