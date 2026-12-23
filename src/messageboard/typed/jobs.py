"""jobs_service.proto's calls in core (TYPES-5), each over today's /v1 route functions (server/v1/jobs.py). A job's
params and result are its kind's messages (TYPES-6), from and to today's JSON through jobparams.py."""

from __future__ import annotations

from jsonschema import Draft202012Validator
from pointman.v1 import refs_pb2, jobs_pb2, jobs_service_pb2 as svc

from ..server import ext_commands, names, node_binding, splits
from ..server.v1 import jobs as v1_jobs
from ..server.v1.common import ApiError
from ..server.v1.conversations import channel_row, once
from ..server.v1.models import JobOut, NewJob
from . import jobparams
from .agents import body, enum, member_id, paged, put, word
from .convert import linked, stamp
from .routes import Call


def node_id(c, name: str | None) -> refs_pb2.NodeRef | None:
    """The node that took a job, by its token's name (requests.claimed_by), as its id: node_<token>."""
    if not name:
        return None
    row = c.execute("SELECT id FROM tokens WHERE name = ? ORDER BY id DESC LIMIT 1", (name,)).fetchone()
    return refs_pb2.NodeRef(id=f"node_{row['id']}") if row else None


def job_pb(c, j) -> jobs_pb2.Job:
    """Today's JobOut (or its dict) as a Job."""
    j = JobOut.model_validate(j) if isinstance(j, dict) else j
    out = jobs_pb2.Job(id=j.id, kind=j.kind, state=enum(jobs_pb2.Job.State, j.status),
                       params=jobparams.params_pb(j.kind, j.params), result=jobparams.result_pb(j.kind, j.result),
                       created_at=stamp(j.created_at), updated_at=stamp(j.updated_at))
    put(out, "progress", j.progress)
    put(out, "message", j.message)
    if j.file:
        out.file.id = j.file
    if j.machine:
        out.machine.name = j.machine
    put(out, "requested_by", member_id(c, j.requested_by))
    put(out, "taken_by", node_id(c, j.taken_by))
    return out


def ListJobs(req: svc.ListJobsRequest, x: Call) -> svc.ListJobsResponse:
    limit = min(max(req.page.limit if req.page.HasField("limit") else 30, 1), 200)
    got = v1_jobs.list_jobs(status="open" if req.open else word(jobs_pb2.Job.State, req.state),
                            kind=req.kind if req.HasField("kind") else None,
                            after=req.page.after if req.page.HasField("after") else None, limit=limit,
                            w=x.w, p=x.p, c=x.c)
    jobs = [job_pb(x.c, j) for j in got.items]
    return paged(svc.ListJobsResponse(jobs=jobs, linked=linked(x, *jobs)), got.next)


def GetJob(req: svc.GetJobRequest, x: Call) -> svc.GetJobResponse:
    j = job_pb(x.c, v1_jobs.get_job(req.job.id, w=x.w, p=x.p, c=x.c))
    return svc.GetJobResponse(job=j, linked=linked(x, j))


def CreateJob(req: svc.CreateJobRequest, x: Call) -> svc.CreateJobResponse:
    given = req.job.params.WhichOneof("kind")
    want = jobparams.member(req.job.kind) if jobparams.built_in(req.job.kind) else jobparams.EXTENSION
    if given not in (None, want):
        raise ApiError(422, "invalid_request", f"job.params: {req.job.kind} takes {want}, not {given}")
    params = jobparams.params_dict(req.job.params)
    if req.HasField("channel"):
        # where an extension's command posts its result: a channel the caller sees, as /v1's channel_id
        if jobparams.built_in(req.job.kind):
            raise ApiError(422, "invalid_request", f"channel: {req.job.kind}'s own params say where it posts")
        params["channel_id"] = channel_row(x.c, x.w, x.p, req.channel.id)["id"]
    if not jobparams.built_in(req.job.kind):
        checked(req, params, x)
    if req.split:
        j = job_pb(x.c, split(req, params, x))
        return svc.CreateJobResponse(job=j, linked=linked(x, j))
    b = body(NewJob, kind=req.job.kind, params=params,
             machine=req.job.machine.name if req.job.HasField("machine") else None,
             waited_for=req.waited_for.ToTimedelta().total_seconds() if req.HasField("waited_for") else None)
    j = job_pb(x.c, v1_jobs.new_job(b, x.request, idempotency_key=req.request_id if req.HasField("request_id") else None,
                                    w=x.w, p=x.p, c=x.c))
    return svc.CreateJobResponse(job=j, linked=linked(x, j))


def checked(req: svc.CreateJobRequest, params: dict, x: Call) -> None:
    """An extension's command as its machines would take it, refused now rather than queued for nobody: params its
    JSON Schema allows, for a machine running the extension."""
    found = {c.kind: (m, c) for m in ext_commands.manifests(x.ctx.registry, x.c, x.w.id).values() for c in m.commands}
    if req.job.kind not in found:
        if req.job.kind in x.ctx.request_kinds:
            return                                                      # core's own: /v1 says what it takes
        raise ApiError(400, "invalid_request", f"unknown kind {req.job.kind!r}. Extensions' commands: "
                                               f"{', '.join(sorted(found)) or 'none'}")
    m, c = found[req.job.kind]
    if req.HasField("channel") and (why := no_channel(req.job.kind, c.params)) is not None:
        raise ApiError(422, "invalid_request", why)
    problem = next(Draft202012Validator(c.params).iter_errors(params), None)
    if problem is not None:
        raise ApiError(422, "invalid_request", f"job.params: {req.job.kind}: {problem.message}")
    if req.job.HasField("machine"):
        node_binding.known_machine_in(x.c, x.w.id, req.job.machine.name)     # another workspace's: no such (MB-1022)
    # a harness never runs as a process: its command goes where health has it (AGC-99)
    where = mine(x, ext_commands.machines_with(x.c, x.w.id, m.extension.id) if c.args is not None
                 else ext_commands.machines_running(x.c, m.extension.id))
    if req.job.HasField("machine") and req.job.machine.name not in where:
        raise ApiError(422, "invalid_request", f"job.machine: {req.job.machine.name} isn't running "
                                               f"{m.extension.name} right now. Machines that are: "
                                               f"{', '.join(where) or 'none'}")


def mine(x: Call, machines: list[str]) -> list[str]:
    """The machines of these in the caller's workspace."""
    return [m for m in machines if node_binding.workspace_of_machine(x.c, m) == x.w.id]


def no_channel(kind: str, schema: dict) -> str | None:
    """Why a job given a channel is refused, when its command never posts to one: its params are closed and have no
    channel_id. Only a command that posts its result itself takes one (resolve's, blender's); core posts nothing for
    a job. Its schema alone would only say that channel_id wasn't expected (EXT-110)."""
    if "channel_id" in (schema.get("properties") or {}) or schema.get("additionalProperties", True) is not False:
        return None
    return f"channel: {kind} doesn't post to a channel (its params have no channel_id): leave out channel"


def split(req: svc.CreateJobRequest, params: dict, x: Call) -> dict:
    """A render shared by every machine running its extension, as /v1's split (splits.py): the render,
    its parts queued."""
    if req.job.HasField("machine"):
        raise ApiError(422, "invalid_request", "split: a split render goes to every machine running it; leave out "
                                               "job.machine")
    if x.w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't ask machines for work")
    if req.job.kind not in splits.SPLITTABLE:
        raise ApiError(422, "invalid_request", f"split: only {', '.join(sorted(splits.SPLITTABLE))} can be split "
                                               "across machines")
    ext = next((m.extension.id for m in ext_commands.manifests(x.ctx.registry, x.c, x.w.id).values()
                if any(c.kind == req.job.kind for c in m.commands)), None)
    if ext is None:
        raise ApiError(400, "invalid_request", f"unknown kind {req.job.kind!r}: see GET /v1/extensions")
    where = sorted(mine(x, ext_commands.machines_running(x.c, ext)))

    def make():
        try:
            rid, _ = splits.create(x.c, kind=req.job.kind, params=params, by=x.p.handle, member_id=x.p.member_id,
                                   machines=where, workspace_id=x.w.id)
        except splits.SplitError as e:
            raise ApiError(422, "invalid_request", f"split: {e}") from None
        return v1_jobs.job_out(x.c.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone()).model_dump()
    return once(x.c, x.p, req.request_id if req.HasField("request_id") else None, make)


def CancelJob(req: svc.CancelJobRequest, x: Call) -> svc.CancelJobResponse:
    j = job_pb(x.c, v1_jobs.cancel_job(req.job.id, x.request, w=x.w, p=x.p, c=x.c))
    return svc.CancelJobResponse(job=j, linked=linked(x, j))


IMPLS = {f"JobService.{fn.__name__}": fn for fn in (ListJobs, GetJob, CreateJob, CancelJob)}
