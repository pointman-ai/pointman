"""permissions_service.proto's PermissionService in core (TYPES-5): each call is today's /v1 route underneath
(v1/permissions.py), answered as the .proto's messages. /v1's handles become MemberIds, its list names an enum. A
rule for an agent's own session (CreatePermission without a list: TYPES-7) is request_permission's, through
mcp_access.request_permission: a decision on its post, with no id of its own."""

from __future__ import annotations

from starlette.responses import Response

from pointman.v1 import common_pb2, ids_pb2, permissions_pb2, permissions_service_pb2

from ..server import board, db, mcp_access, permissions
from ..server.v1 import permissions as v1_perm
from ..server.v1.common import ApiError, decode, encode
from ..server.v1.models import NewPermission, PermissionApproval, Signed
from .routes import Call
from .v1bits import link, checked, members, value

List = permissions_pb2.PermissionList
LISTS = {"permissions.allow": List.PERMISSION_LIST_ALLOW, "permissions.ask": List.PERMISSION_LIST_ASK,
         "permissions.deny": List.PERMISSION_LIST_DENY, "autoMode.allow": List.PERMISSION_LIST_AUTO_MODE_ALLOW,
         "autoMode.environment": List.PERMISSION_LIST_AUTO_MODE_ENVIRONMENT}
NAMES = {v: k for k, v in LISTS.items()}
State = permissions_pb2.Permission.State


def signed(s) -> Signed:
    """A typed Signed as /v1's, unchanged: the signature is over its payload's bytes."""
    return Signed(device=s.device, payload=s.payload, signature=s.signature)


def permission_pb(c, q) -> tuple[permissions_pb2.Permission, common_pb2.Linked]:
    """/v1's Permission as the type's, with the members it names."""
    ids, summaries = members(c, [q.asked_by, q.decided_by])
    out = permissions_pb2.Permission(id=ids_pb2.PermissionId(value=q.id), rule=q.rule, list=LISTS.get(q.list, 0),
                                     machine=ids_pb2.MachineId(value=q.machine), file=q.file, why=q.why,
                                     asked_by=ids.get(q.asked_by), state=value(State, q.state, "STATE_"))
    if q.decided_by in ids:
        out.decided_by.CopyFrom(ids[q.decided_by])
    for name in ("device", "result"):
        if getattr(q, name):
            setattr(out, name, getattr(q, name))
    return out, common_pb2.Linked(members=summaries)


def CreatePermission(req: permissions_service_pb2.CreatePermissionRequest, x: Call):
    if not req.HasField("list"):
        return session_rule(req, x)
    body = checked(NewPermission, rule=req.rule, list=NAMES[req.list], why=req.why, thread=req.thread.value,
                   machine=req.machine.value if req.HasField("machine") else None)
    q = v1_perm.request_permission(body, Response(), w=x.w, p=x.p, c=x.c)
    perm, linked = permission_pb(x.c, q)
    card = x.c.execute("SELECT message_id FROM permission_requests WHERE id = ?",
                       (decode("permission", q.id),)).fetchone()["message_id"]
    return link(x, permissions_service_pb2.CreatePermissionResponse(
        permission=perm, linked=linked, post=ids_pb2.PostId(value=encode("post", card))))


def session_rule(req: permissions_service_pb2.CreatePermissionRequest, x: Call):
    """request_permission without a list: a decision for the owners in the thread; allowed, the agent's session starts
    again with the rule."""
    me = board.member(x.c, x.p.member_id)
    if me["kind"] != "agent":
        raise ApiError(403, "forbidden", "list: a person asks for a rule in a machine's settings file; without a list "
                                         "it's an agent's own session's")
    if req.HasField("machine"):
        raise ApiError(422, "invalid_request", "machine: only with list, for a machine's settings file; your session's "
                                               "rule is for wherever you run")
    try:
        with db.transaction(x.c):
            mid = mcp_access.request_permission(x.c, x.p.member_id, req.rule, req.why,
                                                decode("thread", req.thread.value))
            board.in_thread(x.c, x.p.member_id, mid, "posting")
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    ids, summaries = members(x.c, [me["handle"]])
    perm = permissions_pb2.Permission(rule=db.loads(board.message(x.c, mid)["meta"], {})["permission"]["rule"],
                                      why=req.why, asked_by=ids[me["handle"]], state=State.STATE_OPEN)
    if machine := permissions.machine_of(me):
        perm.machine.value = machine
    return link(x, permissions_service_pb2.CreatePermissionResponse(
        permission=perm, linked=common_pb2.Linked(members=summaries), post=ids_pb2.PostId(value=encode("post", mid))))


def GetPermission(req: permissions_service_pb2.GetPermissionRequest, x: Call):
    perm, linked = permission_pb(x.c, v1_perm.get_permission(req.permission.value, w=x.w, p=x.p, c=x.c))
    return link(x, permissions_service_pb2.GetPermissionResponse(permission=perm, linked=linked))


def ApprovePermission(req: permissions_service_pb2.ApprovePermissionRequest, x: Call):
    q = v1_perm.approve_permission(req.permission.value, PermissionApproval(signed=signed(req.signed)),
                                   w=x.w, p=x.p, c=x.c)
    perm, linked = permission_pb(x.c, q)
    return link(x, permissions_service_pb2.ApprovePermissionResponse(permission=perm, linked=linked))


def DeclinePermission(req: permissions_service_pb2.DeclinePermissionRequest, x: Call):
    perm, linked = permission_pb(x.c, v1_perm.decline_permission(req.permission.value, w=x.w, p=x.p, c=x.c))
    return link(x, permissions_service_pb2.DeclinePermissionResponse(permission=perm, linked=linked))


async def ListPermissionRules(req: permissions_service_pb2.ListPermissionRulesRequest, x: Call):
    got = await v1_perm.list_permissions(req.machine.value, x.request, w=x.w, p=x.p)
    return permissions_service_pb2.ListPermissionRulesResponse(
        machine=ids_pb2.MachineId(value=got.machine), file=got.file,
        permission_rules=[permissions_pb2.PermissionRule(list=LISTS[name], rule=rule)
                          for name in LISTS for rule in got.lists.get(name, [])])


IMPLS = {f"PermissionService.{fn.__name__}": fn
         for fn in (CreatePermission, GetPermission, ApprovePermission, DeclinePermission, ListPermissionRules)}
