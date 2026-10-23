"""permissions_service.proto's PermissionService in core (TYPES-5): each call is today's /v1 route underneath
(v1/permissions.py), answered as the .proto's messages. /v1's handles become MemberIds, its list names an enum."""

from __future__ import annotations

from starlette.responses import Response

from pointman.v1 import common_pb2, ids_pb2, permissions_pb2, permissions_service_pb2

from ..server.v1 import permissions as v1_perm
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
    body = checked(NewPermission, rule=req.rule, list=NAMES[req.list], why=req.why, thread=req.thread.value,
                   machine=req.machine.value if req.HasField("machine") else None)
    q = v1_perm.request_permission(body, Response(), w=x.w, p=x.p, c=x.c)
    perm, linked = permission_pb(x.c, q)
    return link(x, permissions_service_pb2.CreatePermissionResponse(permission=perm, linked=linked))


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
