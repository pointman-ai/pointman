"""workspaces_service.proto and people_service.proto in core (TYPES-5): the workspaces you're in, core's status, who
still calls /api, the audit, members and their profiles. Each call is today's /v1 route underneath, answered as the
.proto's messages. Lists /v1 answers whole are paged here, `after` being how many came before."""

from __future__ import annotations

from google.protobuf import json_format
from google.type import date_pb2

from pointman.v1 import (
    common_pb2,
    conversations_pb2,
    ids_pb2,
    people_pb2,
    people_service_pb2,
    workspaces_pb2,
    workspaces_service_pb2,
)

from ..server.v1 import conversations as v1_conv
from ..server.v1 import people as v1_people
from ..server.v1.common import ApiError, not_found
from .posts import post_pb, stamp
from .routes import Call

KINDS = {"human": people_pb2.Member.KIND_PERSON, "agent": people_pb2.Member.KIND_AGENT}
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


def workspace_pb(w) -> conversations_pb2.Workspace:
    """Today's WorkspaceOut (or the routes' Workspace) as a Workspace, with your role."""
    wid = w.id if isinstance(w.id, str) else f"ws_{w.id}"
    return conversations_pb2.Workspace(id=ids_pb2.WorkspaceId(value=wid), slug=w.slug, name=w.name,
                                       role=ROLES.get(w.role, people_pb2.Member.ROLE_UNSPECIFIED))


def member_pb(m, unlock_all: bool | None = None, parents: dict[str, str] | None = None) -> people_pb2.Member:
    """Today's MemberOut as a Member: `parents` has the ids of agents' sessions' parents, by handle."""
    out = people_pb2.Member(id=ids_pb2.MemberId(value=m.id), kind=KINDS.get(m.kind, 0), handle=m.handle, name=m.name,
                            role=ROLES.get(m.role, 0), online=m.online)
    if m.description is not None:
        out.description = m.description
    if m.last_seen_at:
        out.last_seen_at.CopyFrom(stamp(m.last_seen_at))
    if m.avatar_url:
        out.avatar_url = m.avatar_url
    if m.session is not None:
        s = out.session
        s.agent.value, s.open = m.id, m.session.open
        if m.session.machine:
            s.machine.value = m.session.machine
            out.machine.value = m.session.machine
        if m.session.folder:
            s.folder = m.session.folder
        if m.session.parent and (parent := (parents or {}).get(m.session.parent)):
            s.parent.value = parent
    if unlock_all is not None:
        out.unlock_all = unlock_all
    return out


def handle_ids(c, handles: list[str]) -> dict[str, str]:
    """Members' ids by handle."""
    if not handles:
        return {}
    marks = ",".join("?" * len(handles))
    return {r["handle"]: f"mem_{r['id']}" for r in c.execute(f"SELECT id, handle FROM members WHERE handle IN ({marks})",
                                                             handles)}


def unlocked(c, ids: list[str]) -> dict[str, bool]:
    """Whether everything the apps unlock is open to each of these members (mem_7)."""
    if not ids:
        return {}
    numbers = [int(i.split("_", 1)[1]) for i in ids]
    marks = ",".join("?" * len(numbers))
    return {f"mem_{r['id']}": bool(r["unlock_all"])
            for r in c.execute(f"SELECT id, unlock_all FROM members WHERE id IN ({marks})", numbers)}


def members(x: Call, rows) -> list[people_pb2.Member]:
    """Today's MemberOuts as Members, with what MemberOut leaves out: unlock_all, and sessions' parents' ids."""
    flags = unlocked(x.c, [m.id for m in rows])
    parents = handle_ids(x.c, sorted({m.session.parent for m in rows if m.session is not None and m.session.parent}))
    return [member_pb(m, flags.get(m.id, False), parents) for m in rows]


def summaries(x: Call, ids: set[str]) -> list[people_pb2.MemberSummary]:
    """What the pills of these members (mem_7) draw: the workspace's members only, so a stray id never brings in
    another workspace's name."""
    if not ids:
        return []
    numbers = sorted(int(i.split("_", 1)[1]) for i in ids)
    marks = ",".join("?" * len(numbers))
    out = []
    for r in x.c.execute(f"""SELECT m.id, m.handle, m.name, m.kind, m.avatar_sha FROM members m
                             JOIN workspace_members w ON w.member_id = m.id AND w.workspace_id = ?
                             WHERE m.id IN ({marks}) ORDER BY m.id""", (x.w.id, *numbers)):
        s = people_pb2.MemberSummary(id=ids_pb2.MemberId(value=f"mem_{r['id']}"), kind=KINDS.get(r["kind"], 0),
                                     handle=r["handle"], name=r["name"])
        if r["avatar_sha"]:
            s.avatar_url = x.ctx.media_url(r["avatar_sha"], "avatar.webp")
        out.append(s)
    return out


def handle_of(x: Call, ref: people_pb2.MemberRef) -> str:
    """A MemberRef's handle: as given, or its id's."""
    if ref.WhichOneof("kind") == "handle":
        return ref.handle.lstrip("@").lower()
    row = x.c.execute("SELECT handle FROM members WHERE id = ?", (int(ref.id.value.split("_", 1)[1]),)).fetchone()
    if row is None:
        raise not_found("member")
    return row["handle"]


# ---------------------------------------------------------------- workspaces


def ListWorkspaces(req: workspaces_service_pb2.ListWorkspacesRequest, x: Call) -> workspaces_service_pb2.ListWorkspacesResponse:
    items, page = paged(v1_people.list_workspaces(p=x.p, c=x.c), req.page)
    return workspaces_service_pb2.ListWorkspacesResponse(workspaces=[workspace_pb(w) for w in items], page=page)


def GetWorkspace(req: workspaces_service_pb2.GetWorkspaceRequest, x: Call) -> workspaces_service_pb2.GetWorkspaceResponse:
    return workspaces_service_pb2.GetWorkspaceResponse(workspace=workspace_pb(v1_people.get_workspace(w=x.w)))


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
        e = out.audit_events.add(at=stamp(a.at), by_kind=TOKENS.get(a.by_kind, 0), action=a.action, target=a.target)
        if a.by and a.by in ids:
            e.by.value = ids[a.by]
        if a.app:
            e.app.value = a.app
        if a.detail:
            json_format.ParseDict(a.detail, e.detail)
    out.linked.members.extend(summaries(x, set(ids.values())))
    if got.next:
        out.page.next = got.next
    return out


# ---------------------------------------------------------------- members and profiles


def ListMembers(req: people_service_pb2.ListMembersRequest, x: Call) -> people_service_pb2.ListMembersResponse:
    rows = v1_people.list_members(x.request, w=x.w, c=x.c)
    if req.HasField("kind"):
        rows = [m for m in rows if KINDS.get(m.kind) == req.kind]
    items, page = paged(rows, req.page)
    return people_service_pb2.ListMembersResponse(members=members(x, items), page=page)


def GetMember(req: people_service_pb2.GetMemberRequest, x: Call) -> people_service_pb2.GetMemberResponse:
    m = v1_people.member_row(x.c, x.ctx, x.w, handle_of(x, req.member))
    return people_service_pb2.GetMemberResponse(member=members(x, [m])[0], linked=common_pb2.Linked())


def UpdateMember(req: people_service_pb2.UpdateMemberRequest, x: Call) -> people_service_pb2.UpdateMemberResponse:
    from ..server.v1.models import MemberChanges

    paths = given(req.changes, req.update_mask, {"unlock_all"},
                  "only unlock_all changes here (each member changes their own name, handle and description)")
    body = MemberChanges(unlock_all=req.changes.unlock_all if "unlock_all" in paths else None)
    m = v1_people.edit_member(handle_of(x, req.member), body, x.request, w=x.w, p=x.p, c=x.c)
    return people_service_pb2.UpdateMemberResponse(member=members(x, [m])[0])


def GetProfile(req: people_service_pb2.GetProfileRequest, x: Call) -> people_service_pb2.GetProfileResponse:
    if req.page.HasField("limit") and not 1 <= req.page.limit <= 100:
        raise ApiError(422, "invalid_request", "page.limit: 1 to 100")
    got = v1_conv.get_profile(handle_of(x, req.member), req.page.after if req.page.HasField("after") else None,
                              req.page.limit if req.page.HasField("limit") else 30, w=x.w, p=x.p, c=x.c, x=x.ctx)
    s = got.stats
    profile = workspaces_pb2.Profile(member=ids_pb2.MemberId(value=got.member.id), posts=s.posts, threads=s.threads)
    if s.first_post_at:
        profile.first_post_at.CopyFrom(stamp(s.first_post_at))
    if s.last_post_at:
        profile.last_post_at.CopyFrom(stamp(s.last_post_at))
    out = people_service_pb2.GetProfileResponse(profile=profile, member=members(x, [got.member])[0])
    channels: dict[str, conversations_pb2.ChannelSummary] = {}
    for ch in s.channels:
        out.profile.channels.add(channel=ids_pb2.ChannelId(value=ch["id"]), posts=ch["posts"])
        channels[ch["id"]] = conversations_pb2.ChannelSummary(id=ids_pb2.ChannelId(value=ch["id"]),
                                                              kind=conversations_pb2.Channel.KIND_CHANNEL, name=ch["name"])
    threads: dict[str, conversations_pb2.ThreadSummary] = {}
    authors = set()
    for item in got.posts:
        post = post_pb(item.post)
        out.posts.append(post)
        authors.add(post.author.value)
        if item.channel_id and item.channel_id not in channels:
            summary = conversations_pb2.ChannelSummary(
                id=ids_pb2.ChannelId(value=item.channel_id),
                kind=conversations_pb2.Channel.KIND_CHANNEL if item.channel else conversations_pb2.Channel.KIND_DM)
            if item.channel:
                summary.name = item.channel
            channels[item.channel_id] = summary
        if post.thread.value not in threads:
            threads[post.thread.value] = conversations_pb2.ThreadSummary(
                id=post.thread, title=item.thread_title or "",
                channel=ids_pb2.ChannelId(value=item.channel_id) if item.channel_id else None)
    out.linked.members.extend(summaries(x, authors))
    out.linked.channels.extend(channels.values())
    out.linked.threads.extend(threads.values())
    if got.next:
        out.page.next = got.next
    return out


IMPLS = {
    **{f"WorkspaceService.{fn.__name__}": fn for fn in (ListWorkspaces, GetWorkspace, GetWorkspaceStatus)},
    "ApiCallService.ListApiCalls": ListApiCalls,
    "AuditEventService.ListAuditEvents": ListAuditEvents,
    **{f"MemberService.{fn.__name__}": fn for fn in (ListMembers, GetMember, UpdateMember)},
    "ProfileService.GetProfile": GetProfile,
}
