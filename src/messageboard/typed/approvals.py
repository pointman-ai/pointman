"""approvals_service.proto's ApprovalService in core (TYPES-5): a person's own cards, listed, read, approved (signed by
one of their devices) or denied, each over today's /v1 route and answered as the .proto's Approval. Every field the
card's hash covers is carried as served, so a device can recompute it."""

from __future__ import annotations

from types import SimpleNamespace

from starlette.routing import Mount

from pointman.v1 import approvals_pb2, approvals_service_pb2 as svc, refs_pb2

from ..server.v1 import approvals as v1_approvals
from ..server.v1.common import encode
from ..server.v1.models import ApprovalSigned, Signed
from .attention import enum, with_linked, word
from .convert import members_by_handle, seconds, stamp
from .routes import Call

A = approvals_pb2.Approval


def need_pb(n: dict) -> A.Need:
    out = A.Need(id=n["id"], kind=enum(A.NeedKind, n.get("kind")), required=bool(n.get("required")),
                 state=enum(A.NeedState, n.get("state")))
    for name in ("why", "version", "name", "repo"):
        if n.get(name) is not None:
            setattr(out, name, n[name])
    if n.get("tier"):
        out.tier = enum(A.Tier, n["tier"])
    if n.get("action"):
        out.action = enum(A.NeedAction, n["action"])
    return out


def machines(a) -> list[refs_pb2.MachineRef]:
    """A card's machines, each by its name as the card's text has it (refs.fill adds their ids): an upgrade card's
    text is its label, each that has the profile joined with ", " (upgrades.ask), any other card's one machine's name.
    Joined again, their names are the text its hash and its signature cover (shipwright [25444])."""
    names = (a.machine.split(", ") if a.kind == "upgrade" else [a.machine]) if a.machine else []
    return [refs_pb2.MachineRef(name=n) for n in names]


def approval_pb(a, x: Call) -> approvals_pb2.Approval:
    """Today's ApprovalOut as an Approval. Its person is the caller: core shows a card to its person only."""
    out = A(id=a.id, kind=enum(A.Kind, a.kind),
            person=refs_pb2.MemberRef(id=encode("member", x.p.member_id)), machines=machines(a), asked_by=a.asked_by,
            command=a.command, summary=a.summary, routes=[A.Route(method=r.method, path=r.path) for r in a.routes],
            limit=a.limit, request_sha256=a.request_sha256, state=enum(A.State, a.state),
            created_at=stamp(a.created_at), expires_at=stamp(a.expires_at))
    for name in ("approved_at", "ends_at"):
        if getattr(a, name):
            getattr(out, name).CopyFrom(stamp(getattr(a, name)))
    if a.decided_by_device:
        out.decided_by_device = a.decided_by_device
    for c in a.calls:
        call = out.calls.add(method=c.method, path=c.path, at=stamp(c.at))
        if c.status is not None:
            call.status = c.status
    if a.lasts is not None:
        out.lasts.CopyFrom(seconds(a.lasts))
    if a.asker is not None:
        out.asker.CopyFrom(A.Asker(command=a.asker.command, tty=a.asker.tty, pid=a.asker.pid, at=a.asker.at))
    if a.setup is not None:
        s = a.setup
        # its agent by id (the spawn made it), so its summary is linked; by its handle should it be gone
        handle = s["agent"].lstrip("@")
        made = members_by_handle(x.c, [handle]).get(handle.lower())
        agent = refs_pb2.MemberRef(id=encode("member", made)) if made is not None else refs_pb2.MemberRef(name=handle)
        out.setup.CopyFrom(A.Setup(profile=refs_pb2.ExtensionRef(id=s["profile"]), version=s["version"], agent=agent,
                                   machine=refs_pb2.MachineRef(name=s["machine"]),
                                   needs=[need_pb(n) for n in s.get("needs") or []], rules=s.get("rules") or [],
                                   capabilities=s.get("capabilities") or []))
    if a.upgrade is not None:
        u, added = a.upgrade, a.upgrade.get("added") or {}
        out.upgrade.CopyFrom(A.Upgrade(profile=refs_pb2.ExtensionRef(id=u["profile"]), from_version=u["from"],
                                       to_version=u["to"],
                                       added=A.Added(dependencies=added.get("dependencies") or [],
                                                     rules=added.get("rules") or [],
                                                     capabilities=added.get("capabilities") or [])))
        if u.get("persona_diff") is not None:
            out.upgrade.persona_diff = u["persona_diff"]
    for step in a.plan or []:
        call = out.plan.add(method=step["method"], path=step["path"])
        if "body" in step:   # (no `body` for a call that sends none, as the hash has it)
            call.body.update(step["body"])
    return out


def v1_request(x: Call):
    """What /v1's approve reads of its request: core's state, and /v1's own app, where a setup or upgrade card's plan
    runs as the person (run_setup calls it in process). /next is mounted beside /v1, on the root's router."""
    v1 = next(r.app for r in x.request.scope["router"].routes if isinstance(r, Mount) and r.path == "/v1")
    return SimpleNamespace(app=v1)


def ListApprovals(req: svc.ListApprovalsRequest, x: Call) -> svc.ListApprovalsResponse:
    state = word(A.State, req.state) if req.HasField("state") else None
    page = v1_approvals.list_approvals(state, w=x.w, p=x.p, c=x.c)
    return with_linked(x, svc.ListApprovalsResponse(approvals=[approval_pb(a, x) for a in page.items]))


def GetApproval(req: svc.GetApprovalRequest, x: Call) -> svc.GetApprovalResponse:
    a = v1_approvals.get_approval(req.approval.id, w=x.w, p=x.p, c=x.c)
    return with_linked(x, svc.GetApprovalResponse(approval=approval_pb(a, x)))


async def ApproveApproval(req: svc.ApproveApprovalRequest, x: Call) -> svc.ApproveApprovalResponse:
    body = ApprovalSigned(signed=Signed(device=req.signed.device, payload=req.signed.payload,
                                        signature=req.signed.signature))
    a = await v1_approvals.approve(req.approval.id, body, v1_request(x), w=x.w, p=x.p)
    return with_linked(x, svc.ApproveApprovalResponse(approval=approval_pb(a, x)))


def DenyApproval(req: svc.DenyApprovalRequest, x: Call) -> svc.DenyApprovalResponse:
    a = v1_approvals.deny(req.approval.id, w=x.w, p=x.p, c=x.c)
    return with_linked(x, svc.DenyApprovalResponse(approval=approval_pb(a, x)))


IMPLS = {f"ApprovalService.{fn.__name__}": fn for fn in (ListApprovals, GetApproval, ApproveApproval, DenyApproval)}
