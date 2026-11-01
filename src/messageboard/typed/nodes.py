"""nodes_service.proto's calls in core (TYPES-5): nodes, machines' keys and nodes' health, each over today's /v1
route functions (server/v1/people.py's nodes and machines, server/v1/health.py)."""

from __future__ import annotations

from pointman.v1 import refs_pb2, nodes_pb2, nodes_service_pb2 as svc

from ..server import names
from ..server.v1.common import ApiError
from ..server.v1 import health as v1_health, people as v1_people
from ..server.v1.models import HealthCheck, HealthFix, MachineDecision
from .agents import body, enum, member_id, member_ids, page, paged, put, word
from .convert import linked, stamp
from .routes import Call

Node = nodes_pb2.Node


def node_pb(c, n, agents: dict[str, str] | None = None) -> nodes_pb2.Node:
    """Today's NodeOut as a Node; `agents`: member_ids of its sessions' handles, read for a whole list at once."""
    out = Node(id=n.id, name=n.name, online=n.online, opens=n.opens,
               via=enum(Node.Via, n.via), kinds=n.kinds)
    if n.machine:
        out.machine.name = n.machine
    for f in ("platform", "version", "disk_free_gb"):
        put(out, f, getattr(n, f))
    put(out, "last_seen_at", stamp(n.last_seen_at))
    for e in n.extensions:
        ext = out.extensions.add(id=str(e.get("id")))
        put(ext, "version", e.get("version"))
        put(ext, "state", e.get("state"))
        for f in e.get("credentials") or []:
            cred = ext.credentials.add(id=f["id"], needed=f.get("needed", 0), have=f.get("have", 0),
                                       sign_in=bool(f.get("sign_in")))
            for k in ("title", "help", "value", "placeholder"):
                put(cred, k, f.get(k))
            if f.get("item"):          # the vault item it stores, by its name (refs.fill adds its id)
                cred.secret.name = f["item"]
    if n.publishing is not None:
        q = n.publishing
        pub = out.publishing
        for f in ("root", "waiting", "queued", "published", "failed"):
            put(pub, f, getattr(q, f))
        for a in q.active:
            act = pub.active.add()
            for f in ("path", "stage", "progress"):
                put(act, f, getattr(a, f))
            put(act, "started_at", stamp(a.started_at))
        for f in q.failures:
            fail = pub.failures.add(path=f.path)
            put(fail, "error", f.error)
            put(fail, "attempts", f.attempts)
    if agents is None:
        agents = member_ids(c, [s.handle for s in n.sessions])
    for s in n.sessions:
        rs = out.sessions.add(state=enum(Node.ResidentSession.State, s.state))
        if s.handle in agents:
            rs.agent.id = agents[s.handle]
        put(rs, "state_since", stamp(s.state_since))
    for u in n.usage:
        su = out.usage.add(who=u.who, agent=u.agent, scratch_partial=u.scratch_partial)
        for f in ("ram_mb", "procs", "scratch_mb"):
            put(su, f, getattr(u, f))
        put(su, "seen_at", stamp(u.seen_at))
        for name, mb in u.top:
            su.top.add(name=str(name), mb=float(mb))
    return out


def ListNodes(req: svc.ListNodesRequest, x: Call) -> svc.ListNodesResponse:
    got, nxt = page(v1_people.list_nodes(x.request, w=x.w, c=x.c), req.page, key=lambda n: n.id)
    # the sessions' agents in one statement for the page, not one a node (VEL-9)
    agents = member_ids(x.c, [s.handle for n in got for s in n.sessions])
    nodes = [node_pb(x.c, n, agents) for n in got]
    return paged(svc.ListNodesResponse(nodes=nodes, linked=linked(x, *nodes)), nxt)


def machine_pb(c, k) -> nodes_pb2.Machine:
    """Today's MachineKeyOut as a Machine: its own name, and its id once core has heard of it (TYPES-19's machines)."""
    out = nodes_pb2.Machine(name=k.machine, state=enum(nodes_pb2.Machine.State, k.status),
                            fingerprint=k.fingerprint, devices=k.devices)
    if (n := names.machine_number(c, k.machine, make=False)) is not None:
        out.id = f"machine_{n}"
    put(out, "approved_fingerprint", k.approved_fingerprint)
    put(out, "sent_at", stamp(k.sent_at))
    put(out, "approved_at", stamp(k.approved_at))
    put(out, "approved_by", member_id(c, k.approved_by))
    put(out, "key", k.key)
    return out


def ListMachines(req: svc.ListMachinesRequest, x: Call) -> svc.ListMachinesResponse:
    got, nxt = page(v1_people.list_machines(w=x.w, p=x.p, c=x.c), req.page, key=lambda k: k.machine)
    machines = [machine_pb(x.c, k) for k in got]
    return paged(svc.ListMachinesResponse(machines=machines, linked=linked(x, *machines)), nxt)


def ApproveMachine(req: svc.ApproveMachineRequest, x: Call) -> svc.ApproveMachineResponse:
    k = v1_people.approve_machine(req.machine.name, body(MachineDecision, fingerprint=req.fingerprint),
                                  w=x.w, p=x.p, c=x.c)
    m = machine_pb(x.c, k)
    return svc.ApproveMachineResponse(machine=m, linked=linked(x, m))


def RejectMachine(req: svc.RejectMachineRequest, x: Call) -> svc.RejectMachineResponse:
    v1_people.reject_machine(req.machine.name, w=x.w, p=x.p, c=x.c)
    return svc.RejectMachineResponse()


def health_pb(c, n) -> nodes_pb2.Health:
    """Today's NodeHealthOut as a Health."""
    H = nodes_pb2.Health
    out = H(machine=refs_pb2.MachineRef(name=n.machine), stale=n.stale, summary=n.summary)
    put(out, "reported_at", stamp(n.reported_at))
    people = member_ids(c, [q.for_ for q in n.parts if q.for_])
    for q in n.parts:
        part = out.parts.add(id=q.id, kind=q.kind, state=enum(H.Part.State, q.state),
                             needs=[enum(H.Action, a) for a in q.needs])
        for f in ("parent", "name", "version", "latest", "why", "want", "pending"):
            put(part, f, getattr(q, f))
        if q.for_ and q.for_.lstrip("@").lower() in people:
            part.person.id = people[q.for_.lstrip("@").lower()]
    return out


def jobs_pb(jobs) -> list[nodes_pb2.HealthJob]:
    out = []
    for j in jobs:
        h = nodes_pb2.HealthJob(job=refs_pb2.JobRef(id=j.job), machine=refs_pb2.MachineRef(name=j.machine),
                                action=enum(nodes_pb2.Health.Action, j.action))
        put(h, "part", j.part)
        out.append(h)
    return out


def ListHealth(req: svc.ListHealthRequest, x: Call) -> svc.ListHealthResponse:
    got = v1_health.health(x.request, machine=req.machine.name if req.HasField("machine") else None, all=req.all,
                           w=x.w, p=x.p, c=x.c)
    got, nxt = page(got, req.page, key=lambda n: n.machine)
    health = [health_pb(x.c, n) for n in got]
    return paged(svc.ListHealthResponse(health=health, linked=linked(x, *health)), nxt)


def FixHealth(req: svc.FixHealthRequest, x: Call) -> svc.FixHealthResponse:
    b = body(HealthFix, items=[{"machine": f.machine.name, "part": f.part,
                                "action": word(nodes_pb2.Health.Action, f.action), "force": f.force}
                               for f in req.fixes])
    return svc.FixHealthResponse(jobs=jobs_pb(v1_health.health_fix(b, x.request, w=x.w, p=x.p, c=x.c)))


def CheckHealth(req: svc.CheckHealthRequest, x: Call) -> svc.CheckHealthResponse:
    b = body(HealthCheck, machine=req.machine.name if req.HasField("machine") else None)
    return svc.CheckHealthResponse(jobs=jobs_pb(v1_health.health_check(b, w=x.w, p=x.p, c=x.c)))


def UpdateNodeSettings(req: svc.UpdateNodeSettingsRequest, x: Call) -> svc.UpdateNodeSettingsResponse:
    raise ApiError(501, "not_implemented", "UpdateNodeSettings comes with MB-782's core half")


def KeepAwakeSession(req: svc.KeepAwakeSessionRequest, x: Call) -> svc.KeepAwakeSessionResponse:
    raise ApiError(501, "not_implemented", "KeepAwakeSession comes with MB-782's core half")


IMPLS = {f"{service}.{fn.__name__}": fn for service, fns in (
    ("NodeService", (ListNodes, UpdateNodeSettings, KeepAwakeSession)), ("MachineService", (ListMachines, ApproveMachine, RejectMachine)),
    ("HealthService", (ListHealth, FixHealth, CheckHealth))) for fn in fns}
