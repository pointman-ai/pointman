"""nodes_service.proto's calls in core (TYPES-5): nodes, machines' keys and nodes' health, each over today's /v1
route functions (server/v1/people.py's nodes and machines, server/v1/health.py)."""

from __future__ import annotations

import logging
import time

from google.protobuf import field_mask_pb2, json_format, timestamp_pb2
from pointman.v1 import jobs_pb2, node_settings_pb2, refs_pb2, nodes_pb2, nodes_service_pb2 as svc

from ..server import audit, db, names, node_binding, node_settings
from ..server.v1.common import ApiError, not_found
from ..server.v1 import health as v1_health, jobs as v1_jobs, people as v1_people
from ..server.v1.models import HealthCheck, HealthFix, MachineDecision
from . import jobparams
from .agents import body, enum, member_id, member_ids, page, paged, put, word
from .convert import linked, stamp
from .jobs import job_pb
from .routes import Call
from .secrets import finished

log = logging.getLogger(__name__)

Node = nodes_pb2.Node


def node_pb(c, n, agents: dict[str, str] | None = None, kept: dict | None = None,
            workspace_id: int | None = None) -> nodes_pb2.Node:
    """Today's NodeOut as a Node; `agents`: member_ids of its sessions' handles, read for a whole list at once. Its
    settings, settings_version and awake are its machine's as last reported (node_settings.kept, MB-782): `kept` for a
    whole list at once, else read here for `workspace_id`'s."""
    out = Node(id=n.id, name=n.name, online=n.online, opens=n.opens,
               via=enum(Node.Via, n.via), kinds=n.kinds)
    if n.machine:
        out.machine.name = n.machine
        if kept is None and workspace_id is not None:
            kept = node_settings.kept(c, workspace_id, [n.machine])
        if k := (kept or {}).get(n.machine):
            settings_into(out, k)
    for f in ("platform", "version", "disk_free_gb"):
        put(out, f, getattr(n, f))
    put(out, "last_seen_at", stamp(n.last_seen_at))
    for e in n.extensions:
        ext = out.extensions.add(id=str(e.get("id")))
        put(ext, "version", e.get("version"))
        put(ext, "state", e.get("state"))
        for f in e.get("credentials") or []:
            cred = ext.credentials.add(id=f["id"], needed=f.get("needed", 0), have=f.get("have", 0),
                                       sign_in=bool(f.get("sign_in")), open=f.get("open") is True)
            for k in ("title", "help", "value", "placeholder"):
                put(cred, k, f.get(k))
            if f.get("item"):          # the vault item it stores, by its name (refs.fill adds its id)
                cred.secret.name = f["item"]
            for v in f.get("fields") or []:    # the values it asks for one by one (MB-912), as people.py kept them
                field = cred.fields.add(name=v["name"], plain=v.get("plain") is True, optional=v.get("optional") is True)
                for k in ("title", "value", "placeholder"):
                    put(field, k, v.get(k))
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


def settings_into(out: nodes_pb2.Node, k: dict) -> None:
    """A machine's node.toml as core keeps it (node_settings.kept) on its Node. One that won't read (a later node's
    value this core hasn't) leaves that part unset rather than failing the list."""
    for f, value in (("settings", k["settings"]), ("awake", k["awake"])):
        if value is not None:
            try:
                json_format.ParseDict(value, getattr(out, f), ignore_unknown_fields=True)
            except json_format.ParseError:
                out.ClearField(f)
                log.warning("nodes: %s's kept %s didn't read", out.machine.name, f)
    put(out, "settings_version", k["version"])


def ListNodes(req: svc.ListNodesRequest, x: Call) -> svc.ListNodesResponse:
    got, nxt = page(v1_people.list_nodes(x.request, w=x.w, c=x.c), req.page, key=lambda n: n.id)
    # the sessions' agents in one statement for the page, not one a node (VEL-9), and their machines' settings
    agents = member_ids(x.c, [s.handle for n in got for s in n.sessions])
    kept = node_settings.kept(x.c, x.w.id, [n.machine for n in got])
    nodes = [node_pb(x.c, n, agents, kept) for n in got]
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


# ---------------------------------------------------------------- node.toml from the apps and agents (MB-782)

KIND = node_settings.KIND
WAIT = 10              # seconds core waits for an online node to write the file before it answers with the job
SESSION = "keep_awake.session"
TOO_OLD = node_settings.TOO_OLD
CONFLICT = "node.toml changed since you read it: read it again"
MAX_PATHS = 50         # NodeSettingsUpdateParams.update_mask's limit


def mask_paths(req: svc.UpdateNodeSettingsRequest) -> list[str]:
    """update_mask's paths, each one of NodeSettings' (keep_awake.mode, keep_awake.session): into a table, never into a
    list or a time. Without a mask (the CLI and slash twins send none), the settings `settings` gives, as other
    updates take them: a table whose every key can be told unset (keep_awake) by its keys, the rest whole."""
    paths = list(dict.fromkeys(req.update_mask.paths)) or given_paths(req.settings)
    if not paths:
        raise ApiError(400, "invalid_request", "update_mask: say which settings to change (keep_awake.mode, "
                                               "keep_awake.session…)")
    if len(paths) > MAX_PATHS:
        raise ApiError(400, "invalid_request", f"update_mask: at most {MAX_PATHS} paths")
    for path in paths:
        m = node_settings_pb2.NodeSettings.DESCRIPTOR
        parts = path.split(".")
        for i, part in enumerate(parts):
            f = m.fields_by_name.get(part) if m is not None else None
            if f is None or (i < len(parts) - 1 and not table(f)):
                raise ApiError(400, "invalid_request", f"update_mask: {path} isn't one of node.toml's settings "
                                                       "(keep_awake.mode, keep_awake.session…)")
            m = f.message_type
    return paths


def table(f) -> bool:
    """A field that's one of node.toml's tables, whose keys a path can name: a message of ours, not a list of them."""
    return f.message_type is not None and not f.is_repeated and f.message_type.full_name.startswith("pointman.v1.") \
        and not f.message_type.name.endswith("Ref")


def given_paths(msg, prefix: str = "") -> list[str]:
    """The paths of the settings `msg` gives: into a table whose every key can be told unset, its keys given."""
    out = []
    for f, value in msg.ListFields():
        if table(f) and all(g.has_presence or g.is_repeated for g in f.message_type.fields):
            out += given_paths(value, f"{prefix}{f.name}.") or [prefix + f.name]
        else:
            out.append(prefix + f.name)
    return out


def machine_here(x: Call, machine: str) -> None:
    """404 for a machine of another workspace."""
    if node_binding.workspace_of_machine(x.c, machine) != x.w.id:
        raise not_found("machine")


def may_change(x: Call, machine: str) -> None:
    """The person who approved the machine's key, and the workspace's owners (agents can't: CALLER_PERSON)."""
    if x.w.role == "owner":
        return
    row = x.c.execute("SELECT approved_by FROM machine_keys WHERE machine_id = ?",
                      (names.machine_number(x.c, machine, make=False),)).fetchone()
    approver = (row["approved_by"] or "").lstrip("@").lower() if row else ""
    if approver and approver == x.p.handle.lower():
        return
    who = f"@{approver}, who approved its key, and the workspace's owners" if approver else "the workspace's owners"
    raise ApiError(403, "forbidden", f"only {who} change {machine}'s settings")


async def change(x: Call, machine: str, settings: node_settings_pb2.NodeSettings, paths: list[str],
                 version: str | None):
    """The node.settings.update job for the machine's node, and it as it stands once the node has written the file
    (WAIT seconds at most), or at once for an offline node, which takes it when it's back: (its row, its result). The
    file as written is kept as the node's report is, at once. A conflict is a 409, any other failure a 422."""
    streams = getattr(x.ctx, "streams", None)
    there = [n for n in list(streams.nodes.values()) if n.machine == machine] if streams is not None else []
    if there and not any(KIND in n.kinds for n in there):
        raise ApiError(422, "failed", TOO_OLD)
    if version is not None and node_settings.unfinished(x.c, x.w.id, machine):
        # an earlier change hasn't finished (queued for an offline machine, or running past WAIT on a slow one) and
        # writes the file first, so one made from the version read before it would come back a conflict after the
        # app was told it's on its way: it goes over whatever that one writes, kept to its own fields by its mask.
        # Only the first is checked, so a hand edit to these fields meanwhile is overwritten: a choice, not a slip
        version = None
    params = jobs_pb2.NodeSettingsUpdateParams(update_mask=paths)
    if settings.ListFields():                  # none: every path named comes off the file
        params.settings.CopyFrom(settings)
    if version is not None:
        params.version = version
    today = jobparams.params(KIND, jobparams.params_dict(jobs_pb2.JobParams(node_settings_update=params)))
    with db.transaction(x.c):
        t = db.now()
        rid = x.c.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                   created_at, updated_at)
                             VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                          (KIND, db.dumps(today), x.p.handle, x.p.member_id, names.known_machine(x.c, machine), x.w.id,
                           t, t)).fetchone()[0]
        audit.by(x.c, x.p, KIND, f"job_{rid}", {"machine": machine, "update_mask": paths}, x.w.id)
    if there:
        if kick := getattr(streams, "kick_jobs", None):    # its node's claim woken now, not at the feed's next look
            await kick()
        row = await finished(x, rid, WAIT)
    else:
        row = x.c.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone()
    got = jobparams.result_pb(KIND, db.loads(row["result"]))
    result = got.node_settings_update if got is not None and got.HasField("node_settings_update") else None
    if row["status"] == "failed":
        if result is not None and result.conflict:
            written(x, machine, result)         # the file as it is now, so a read again has it at once
            raise ApiError(409, "conflict", CONFLICT)
        raise ApiError(422, "failed", row["message"] or f"{machine}'s node couldn't change its settings")
    if row["status"] == "done" and result is not None:
        written(x, machine, result)
    else:
        result = None
    return row, result


def written(x: Call, machine: str, r: jobs_pb2.NodeSettingsUpdateResult) -> None:
    """The file as the node says it wrote it, as core's copy (node_settings.py), and node.updated for the apps."""
    with db.transaction(x.c):
        node_settings.keep(x.c, x.w.id, machine,
                           settings=node_settings.as_json(r.settings) if r.HasField("settings") else None,
                           version=r.version or None,
                           awake=node_settings.as_json(r.awake) if r.HasField("awake") else None)
        v1_people.refresh_nodes(x.c, x.ctx, [x.w.id])


def node_of(x: Call, machine: str) -> nodes_pb2.Node | None:
    """The machine's node as the workspace's list has it, its settings as core keeps them."""
    for n in v1_people.nodes_out(x.c, x.ctx, x.w.id):
        if n.machine == machine:
            return node_pb(x.c, n, workspace_id=x.w.id)
    return None


async def UpdateNodeSettings(req: svc.UpdateNodeSettingsRequest, x: Call) -> svc.UpdateNodeSettingsResponse:
    machine = req.machine.name
    machine_here(x, machine)
    may_change(x, machine)
    paths = mask_paths(req)
    settings = node_settings_pb2.NodeSettings()
    field_mask_pb2.FieldMask(paths=paths).MergeMessage(req.settings, settings)   # only what the mask names is sent
    if settings.keep_awake.HasField("session"):        # a session written is always its writer's
        settings.keep_awake.session.by.CopyFrom(refs_pb2.MemberRef(name=x.p.handle))
        if not {"keep_awake", SESSION, f"{SESSION}.by"} & set(paths):     # (a mask of only its why, say)
            paths.append(f"{SESSION}.by")
    row, _ = await change(x, machine, settings, paths, req.version)
    job, node = job_pb(x.c, v1_jobs.job_out(row)), node_of(x, machine)
    out = svc.UpdateNodeSettingsResponse(job=job, linked=linked(x, job, node))
    if node is not None:
        out.node.CopyFrom(node)
    return out


async def KeepAwakeSession(req: svc.KeepAwakeSessionRequest, x: Call) -> svc.KeepAwakeSessionResponse:
    if req.HasField("machine"):
        machine = req.machine.name
    else:                               # the agent's own: the machine its session runs on
        row = x.c.execute(f"SELECT {names.machine_named('machine_id')} FROM members WHERE id = ?",
                          (x.p.member_id,)).fetchone()
        machine = row["machine"] if row else None
        if not machine:
            raise ApiError(404, "not_found", "core doesn't know which machine you run on: name one (machine)")
    machine_here(x, machine)
    settings = node_settings_pb2.NodeSettings()
    s = settings.keep_awake.session
    s.awake, s.why = True, req.why
    s.until.CopyFrom(timestamp_pb2.Timestamp(seconds=round(time.time() + req.hours * 3600)))
    s.by.name = x.p.handle
    row, result = await change(x, machine, settings, [SESSION], None)
    job, node = job_pb(x.c, v1_jobs.job_out(row)), node_of(x, machine)
    out = svc.KeepAwakeSessionResponse(job=job)
    if result is not None and result.settings.keep_awake.HasField("session"):
        out.session.machine.name = machine
        out.session.session.CopyFrom(result.settings.keep_awake.session)
    if node is not None:
        out.node.CopyFrom(node)
    out.linked.CopyFrom(linked(x, out.session if out.HasField("session") else None, job, node))
    return out


IMPLS = {f"{service}.{fn.__name__}": fn for service, fns in (
    ("NodeService", (ListNodes, UpdateNodeSettings, KeepAwakeSession)), ("MachineService", (ListMachines, ApproveMachine, RejectMachine)),
    ("HealthService", (ListHealth, FixHealth, CheckHealth))) for fn in fns}
