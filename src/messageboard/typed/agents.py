"""agents_service.proto's calls in core (TYPES-5): the registry, runs, who's at work and who's available, each over
today's /v1 route functions (server/v1/agents.py), answered as the .proto's messages. An agent is named by its id or
handle. The helpers here (enums, paging over a whole list, /v1's request models) serve this area's other modules
too: jobs, syncs, nodes, github and extensions. What a response links comes from convert.linked, the one rule."""

from __future__ import annotations

from google.protobuf import json_format, struct_pb2
from pydantic import ValidationError

from pointman.v1 import agents_pb2, agents_service_pb2 as svc, refs_pb2, people_pb2

from ..server import agent_registry
from ..server.v1 import agents as v1_agents
from ..server.v1.common import ApiError, decode, encode, not_found
from ..server.v1.models import AgentChanges, AgentMove, AgentRegistration
from .convert import item_ref, items, linked, members_by_handle, stamp
from .routes import Call

LIMIT, MOST = 50, 200   # a page of a list /v1 answers whole: how many by default, and at most


# ---------------------------------------------------------------- what every module of this area uses

def put(msg, field: str, value) -> None:
    """Set an optional field when /v1 gave it: a scalar, or a message (a Timestamp, an id) copied in."""
    if value is None:
        return
    if hasattr(value, "DESCRIPTOR"):
        getattr(msg, field).CopyFrom(value)
    else:
        setattr(msg, field, value)


def enum(cls, word: str | None) -> int:
    """/v1's word for a kind or state (`needs_sign_in`) as the enum's value (STATE_NEEDS_SIGN_IN); 0 for a word the
    enum hasn't, so a newer core's value reads as unspecified rather than failing."""
    if not word:
        return 0
    prefix = cls.DESCRIPTOR.values[0].name.removesuffix("UNSPECIFIED")
    v = cls.DESCRIPTOR.values_by_name.get(prefix + word.upper().replace("-", "_").replace(" ", "_"))
    return v.number if v is not None else 0


def word(cls, value: int) -> str | None:
    """An enum's value as /v1's word (STATE_NEEDS_SIGN_IN: needs_sign_in); None for unspecified."""
    if not value:
        return None
    prefix = cls.DESCRIPTOR.values[0].name.removesuffix("UNSPECIFIED")
    return cls.DESCRIPTOR.values_by_number[value].name.removeprefix(prefix).lower()


def struct(value: dict | None) -> struct_pb2.Struct | None:
    if not value:
        return None
    s = struct_pb2.Struct()
    s.update(value)
    return s


def body(model, /, **given):
    """Today's request model for /v1's function, from what the typed request gave: one /v1 refuses is a 422, never a
    500 (the .proto's rules catch most first)."""
    try:
        return model.model_validate(given)
    except ValidationError as e:
        problems = "; ".join(f"{'.'.join(str(p) for p in err['loc'])}: {err['msg']}" for err in e.errors())
        raise ApiError(422, "invalid_request", problems) from None


def page(items: list, req_page, key=None, default: int = LIMIT) -> tuple[list, str | None]:
    """One page of a list /v1 answers whole: after `req_page.after` (the key of the last one seen; with no key, how
    many were seen), at most `limit`. Returns the page and the next page's `after`, None on the last."""
    limit = min(max(req_page.limit if req_page.HasField("limit") else default, 1), MOST)
    start = 0
    if req_page.HasField("after"):
        after = req_page.after
        if key is None:
            if not after.isdigit():
                raise ApiError(400, "invalid_request", "page.after: the `next` of the last page")
            start = int(after)
        else:
            keys = [key(i) for i in items]
            if after not in keys:
                raise ApiError(400, "invalid_request", "page.after: the `next` of the last page")
            start = keys.index(after) + 1
    got = items[start:start + limit]
    more = start + limit < len(items)
    if not more:
        return got, None
    return got, (key(got[-1]) if key is not None else str(start + limit))


def paged(out, nxt: str | None):
    if nxt:
        out.page.next = nxt
    return out


def member_ids(c, handles) -> dict[str, str]:
    """Handles (with or without the @) to their members' ids: mem_7."""
    return {h: encode("member", n) for h, n in members_by_handle(c, handles).items()}


def member_id(c, handle: str | None) -> refs_pb2.MemberRef | None:
    if not handle:
        return None
    got = member_ids(c, [handle]).get(handle.lstrip("@").lower())
    return refs_pb2.MemberRef(id=got) if got else None


def handle_of(c, ref: refs_pb2.MemberRef, what: str = "agent") -> str:
    """A MemberRef as the handle /v1's routes take."""
    if ref.name:
        return ref.name.lower()
    row = c.execute("SELECT handle FROM members WHERE id = ?", (decode("member", ref.id),)).fetchone()
    if row is None:
        raise not_found(what)
    return row["handle"]


# ---------------------------------------------------------------- the registry

TOOLS = {"board": agents_pb2.Agent.TOOLS_BOARD, "all": agents_pb2.Agent.TOOLS_ALL}


def agent_pb(c, a, ids: dict[str, str] | None = None) -> agents_pb2.Agent:
    """Today's AgentOut as an Agent; `ids`: member_ids of the handles it names, read for a whole list at once."""
    out = agents_pb2.Agent(id=a.id, handle=a.handle, name=a.name,
                           harness=refs_pb2.ExtensionRef(id=a.harness), tools=TOOLS.get(a.mcp, 0), resident=a.resident,
                           behaviors=[refs_pb2.ExtensionRef(id=b) for b in a.behaviors], mcp_servers=a.mcp_servers,
                           permissions=a.permissions, voice_speed=a.voice_speed,
                           source=enum(agents_pb2.Agent.Source, a.source), wakes=a.wakes)
    put(out, "description", a.description)
    if a.machine:
        out.machine.name = a.machine
    put(out, "folder", a.folder)
    put(out, "model", a.model)
    if a.limits.max_minutes is not None:
        out.limits.max_duration.FromNanoseconds(int(a.limits.max_minutes * 60e9))
    put(out.limits, "max_budget_usd", a.limits.max_budget_usd)
    if a.limits.max_runs_per_hour is not None:
        out.limits.max_runs_per_hour = int(a.limits.max_runs_per_hour)
    if a.profile:
        out.profile.id = a.profile
    put(out, "notes", a.notes)
    put(out, "voice", a.voice)
    put(out, "updated_at", stamp(a.updated_at))
    if ids is None:
        put(out, "updated_by", member_id(c, a.updated_by))
    elif a.updated_by and (got := ids.get(a.updated_by.lstrip("@").lower())):
        out.updated_by.id = got
    return out


def filters(req) -> dict:
    """ListAgents' and CountAgents' filters, as agent_registry.filtered takes them (AGC-107)."""
    return {"harness": req.harness.id if req.HasField("harness") else None,
            "model": req.model if req.HasField("model") else None,
            "machine": req.machine.name if req.HasField("machine") else None,
            "profile": req.profile.id if req.HasField("profile") else None, "all": req.all}


def ListAgents(req: svc.ListAgentsRequest, x: Call) -> svc.ListAgentsResponse:
    got, nxt = page(v1_agents.agent_rows(x.c, x.w.id, **filters(req)), req.page, key=lambda r: r["handle"])
    # who last changed each, in one statement for the page, not one an agent (VEL-9: 30 of its 48)
    ids = member_ids(x.c, [r["editor"] for r in got if r["editor"]])
    agents = []
    for r in got:
        agents.append(agent_pb(x.c, v1_agents.agent_out(r), ids))
        put(agents[-1], "despawned_at", stamp(r["despawned_at"]))
    return paged(svc.ListAgentsResponse(agents=agents, linked=linked(x, *agents)), nxt)


BY = {svc.CountAgentsRequest.AGENT_FIELD_HARNESS: "harness", svc.CountAgentsRequest.AGENT_FIELD_MODEL: "model",
      svc.CountAgentsRequest.AGENT_FIELD_MACHINE: "machine", svc.CountAgentsRequest.AGENT_FIELD_PROFILE: "profile"}


def CountAgents(req: svc.CountAgentsRequest, x: Call) -> svc.CountAgentsResponse:
    got = agent_registry.counts(x.c, x.w.id, BY[req.by], **filters(req))
    return svc.CountAgentsResponse(counts=[svc.AgentCount(value=v, agents=n) for v, n in got],
                                   total=sum(n for _, n in got))


def GetAgent(req: svc.GetAgentRequest, x: Call) -> svc.GetAgentResponse:
    a = agent_pb(x.c, v1_agents.get_agent(handle_of(x.c, req.agent), w=x.w, p=x.p, c=x.c))
    return svc.GetAgentResponse(agent=a, linked=linked(x, a))


# the settings an update may change, by the .proto's name: /v1's name for each, and its value from the typed one
SETTINGS = {
    "machine": ("machine", lambda m: m.machine.name if m.HasField("machine") else None),
    "folder": ("folder", lambda m: m.folder if m.HasField("folder") else None),
    "harness": ("harness", lambda m: m.harness.id if m.HasField("harness") else None),
    "model": ("model", lambda m: m.model if m.HasField("model") else None),
    "tools": ("mcp", lambda m: word(agents_pb2.Agent.Tools, m.tools) if m.HasField("tools") else None),
    "resident": ("resident", lambda m: m.resident if m.HasField("resident") else None),
    "permissions": ("permissions", lambda m: list(m.permissions)),
    "profile": ("profile", lambda m: m.profile.id if m.HasField("profile") else None),
    "notes": ("notes", lambda m: m.notes if m.HasField("notes") else None),
    "voice": ("voice", lambda m: m.voice if m.HasField("voice") else None),
    "voice_speed": ("voice_speed", lambda m: m.voice_speed if m.HasField("voice_speed") else None),
}
LIMITS = {"max_duration": ("max_minutes", lambda m: m.max_duration.ToNanoseconds() / 60e9
                                                    if m.HasField("max_duration") else None),
          "max_budget_usd": ("max_budget_usd", lambda m: m.max_budget_usd if m.HasField("max_budget_usd") else None),
          "max_runs_per_hour": ("max_runs_per_hour",
                                lambda m: m.max_runs_per_hour if m.HasField("max_runs_per_hour") else None)}


def given(msg, names) -> list[str]:
    """The fields of `msg` a request gave, when it sends no update_mask: those with a value (a list, when it isn't
    empty)."""
    out = []
    for name in names:
        f = msg.DESCRIPTOR.fields_by_name[name]
        if f.is_repeated:
            if len(getattr(msg, name)):
                out.append(name)
        elif msg.HasField(name):
            out.append(name)
    return out


def changes_of(req: svc.UpdateAgentRequest) -> dict:
    """UpdateAgent's changes as /v1's AgentChanges: each field in the mask (or given), its value or None to clear it."""
    m = req.changes
    paths = list(req.update_mask.paths) if req.HasField("update_mask") else \
        given(m, SETTINGS) + (["limits"] if m.HasField("limits") else [])
    out: dict = {}
    for path in paths:
        if path == "limits" or path.startswith("limits."):
            which = LIMITS if path == "limits" else {path[7:]: LIMITS.get(path[7:])}
            limits = out.setdefault("limits", {})
            for rule in which.values():
                if rule is None:
                    raise ApiError(400, "invalid_request", f"update_mask: {path} isn't a setting")
                limits[rule[0]] = rule[1](m.limits)
            continue
        if path not in SETTINGS:
            raise ApiError(400, "invalid_request", f"update_mask: {path} isn't a setting an update changes")
        key, value = SETTINGS[path]
        out[key] = value(m)
    return out


def UpdateAgent(req: svc.UpdateAgentRequest, x: Call) -> svc.UpdateAgentResponse:
    handle = handle_of(x.c, req.agent)
    changes = changes_of(req)
    if req.permissions_add or req.permissions_remove:   # what others put there stays
        have = changes.get("permissions")
        if have is None:
            have = v1_agents.get_agent(handle, w=x.w, p=x.p, c=x.c).permissions
        gone = set(req.permissions_remove)
        changes["permissions"] = [r for r in dict.fromkeys([*have, *req.permissions_add]) if r not in gone]
    a = agent_pb(x.c, v1_agents.edit_agent(handle, body(AgentChanges, **changes), x.request, w=x.w, p=x.p, c=x.c))
    return svc.UpdateAgentResponse(agent=a, linked=linked(x, a))


def RegisterAgent(req: svc.RegisterAgentRequest, x: Call) -> svc.RegisterAgentResponse:
    b = body(AgentRegistration, machine=req.machine.name, folder=req.folder,
             harness=req.harness.id if req.HasField("harness") else None,
             model=req.model if req.HasField("model") else None,
             resident=req.resident if req.HasField("resident") else None,
             session_id=req.session_id if req.HasField("session_id") else None)
    a = agent_pb(x.c, v1_agents.register_agent(handle_of(x.c, req.agent), b, w=x.w, p=x.p, c=x.c))
    return svc.RegisterAgentResponse(agent=a, linked=linked(x, a))


def MoveAgent(req: svc.MoveAgentRequest, x: Call) -> svc.MoveAgentResponse:
    from .jobs import job_pb
    b = body(AgentMove, **{"from": req.from_machine.name if req.HasField("from_machine") else None,
                           "to": req.to_machine.name if req.HasField("to_machine") else None,
                           "folder": req.folder if req.HasField("folder") else None, "dry_run": req.dry_run,
                           "signed": json_format.MessageToDict(req.signed) if req.HasField("signed") else None})
    j = job_pb(x.c, v1_agents.move_agent(handle_of(x.c, req.agent), b, x.request, w=x.w, p=x.p, c=x.c))
    return svc.MoveAgentResponse(job=j, linked=linked(x, j))


def GetAgentSession(req: svc.GetAgentSessionRequest, x: Call) -> svc.GetAgentSessionResponse:
    s = v1_agents.agent_session(handle_of(x.c, req.agent), w=x.w, p=x.p, c=x.c)
    out = people_pb2.AgentSession(agent=member_id(x.c, s.handle))   # (people.proto's, one for every area)
    put(out, "session_id", s.session_id)
    put(out, "folder", s.folder)
    if s.machine:
        out.machine.name = s.machine
    put(out, "open", s.open)
    return svc.GetAgentSessionResponse(session=out, linked=linked(x, out))


def ListUnregisteredAgents(req: svc.ListUnregisteredAgentsRequest, x: Call) -> svc.ListUnregisteredAgentsResponse:
    got, nxt = page(v1_agents.unregistered_agents(w=x.w, p=x.p, c=x.c), req.page, key=lambda a: a.id)
    out = svc.ListUnregisteredAgentsResponse()
    for a in got:
        u = out.agents.add(id=a.id, handle=a.handle, session=a.session, open=a.open)
        if a.machine:
            u.machine.name = a.machine
        put(u, "folder", a.folder)
        put(u, "last_post_at", stamp(a.last_post_at))
        put(u, "renamed_at", stamp(a.renamed_at))
    return paged(out, nxt)


# ---------------------------------------------------------------- runs

def run_item(c, it, known: dict | None = None) -> agents_pb2.RunItem:
    """/v1's RunItemOut (item_412) as the item's typed id, by its level; its summary comes in linked. `known`: the
    page's items, read once for all of them (items_of), so a list costs the same however many runs have one."""
    n = decode("item", it.id)
    out = agents_pb2.RunItem(how=enum(agents_pb2.RunItem.How, it.how))
    if (o := (known if known is not None else items(c, [n])).get(n)) is not None:
        out.item.CopyFrom(item_ref(o))
    return out


def items_of(c, rows) -> dict:
    """The items a page of runs (or of who's at work) is on, in one read."""
    return items(c, sorted({decode("item", r.item.id) for r in rows if r.item is not None}))


def run_pb(c, r, known: dict | None = None) -> agents_pb2.Run:
    """Today's RunOut as a Run."""
    out = agents_pb2.Run(id=r.id, agent=refs_pb2.MemberRef(id=r.agent.id),
                         state=enum(agents_pb2.Run.State, r.status), started_at=stamp(r.started_at))
    if r.channel:
        out.channel.id = r.channel
    if r.trigger:
        out.trigger.id = r.trigger
    put(out, "finished_at", stamp(r.finished_at))
    for f in ("activity", "steps", "summary", "error", "cost_usd"):
        put(out, f, getattr(r, f))
    if r.item is not None:
        out.item.CopyFrom(run_item(c, r.item, known))
    return out


def ListRuns(req: svc.ListRunsRequest, x: Call) -> svc.ListRunsResponse:
    limit = min(max(req.page.limit if req.page.HasField("limit") else 30, 1), 100)
    got = v1_agents.list_runs(active=req.active, channel=req.channel.id if req.HasField("channel") else None,
                              agent=handle_of(x.c, req.agent) if req.HasField("agent") else None,
                              after=req.page.after if req.page.HasField("after") else None, limit=limit,
                              since=req.since.ToJsonString() if req.HasField("since") else None,
                              w=x.w, p=x.p, c=x.c)
    known = items_of(x.c, got.items)
    runs = [run_pb(x.c, r, known) for r in got.items]
    return paged(svc.ListRunsResponse(runs=runs, linked=linked(x, *runs)), got.next)


def GetRun(req: svc.GetRunRequest, x: Call) -> svc.GetRunResponse:
    run = run_pb(x.c, v1_agents.get_run(req.run.id, w=x.w, p=x.p, c=x.c))
    return svc.GetRunResponse(run=run, linked=linked(x, run))


def StopRun(req: svc.StopRunRequest, x: Call) -> svc.StopRunResponse:
    run = run_pb(x.c, v1_agents.stop_run(req.run.id, w=x.w, p=x.p, c=x.c))
    return svc.StopRunResponse(run=run, linked=linked(x, run))


def ListRunActivity(req: svc.ListRunActivityRequest, x: Call) -> svc.ListRunActivityResponse:
    got, nxt = page(v1_agents.run_activity(req.run.id, w=x.w, p=x.p, c=x.c), req.page)
    out = svc.ListRunActivityResponse()
    for a in got:
        put(out.activity.add(at=stamp(a.at), activity=a.activity), "steps", a.steps)
    return paged(out, nxt)


# ---------------------------------------------------------------- at work, and available

def at_work_pb(c, a, known: dict | None = None) -> agents_pb2.AtWork:
    out = agents_pb2.AtWork(agent=refs_pb2.MemberRef(id=a.agent.id), how=enum(agents_pb2.AtWork.How, a.how),
                            state=enum(agents_pb2.AtWork.State, a.state))
    if a.machine:
        out.machine.name = a.machine
    if a.run:
        out.run.id = a.run
    if a.channel:
        out.channel.id = a.channel
    put(out, "activity", a.activity)
    put(out, "since", stamp(a.since))
    put(out, "active_at", stamp(a.active_at))
    if a.item is not None:
        out.item.CopyFrom(run_item(c, a.item, known))
    for r in a.recent:
        out.recent.add(text=r.text, at=stamp(r.at))
    return out


def ListAtWork(req: svc.ListAtWorkRequest, x: Call) -> svc.ListAtWorkResponse:
    got, nxt = page(v1_agents.list_at_work(w=x.w, p=x.p, c=x.c), req.page)
    known = items_of(x.c, got)
    rows = [at_work_pb(x.c, a, known) for a in got]
    return paged(svc.ListAtWorkResponse(at_work=rows, linked=linked(x, *rows)), nxt)


def GetAtWork(req: svc.GetAtWorkRequest, x: Call) -> svc.GetAtWorkResponse:
    a = at_work_pb(x.c, v1_agents.get_at_work(handle_of(x.c, req.agent, "agent at work"), w=x.w, p=x.p, c=x.c))
    return svc.GetAtWorkResponse(at_work=a, linked=linked(x, a))


def available_pb(a) -> agents_pb2.Available:
    """Today's AvailableOut as an Available (GetChannel's include_available too), with whether its account is out of
    usage and until when (its `limited`, board.available_members' read of unheard.limits)."""
    m = agents_pb2.Available(member=refs_pb2.MemberRef(id=a.member.id), status=enum(agents_pb2.Available.Status, a.status),
                             score=a.score)
    for f in ("registered", "activity", "description", "mention"):
        put(m, f, getattr(a, f))
    if a.machine:
        m.machine.name = a.machine
    for f in ("last_active_at", "in_channel_at"):
        put(m, f, stamp(getattr(a, f)))
    if a.last_post is not None:
        m.last_post.channel.id = a.last_post.channel
        put(m.last_post, "at", stamp(a.last_post.at))
    if a.limited is not None:
        m.out_of_usage = True
        put(m, "out_of_usage_until", stamp(a.limited.get("resets_at")))
    return m


def ListAvailable(req: svc.ListAvailableRequest, x: Call) -> svc.ListAvailableResponse:
    got, nxt = page(v1_agents.list_available(channel=req.channel.id if req.HasField("channel") else None,
                                             w=x.w, p=x.p, c=x.c), req.page, key=lambda a: a.member.id)
    out = svc.ListAvailableResponse(available=[available_pb(a) for a in got])
    out.linked.CopyFrom(linked(x, *out.available))
    return paged(out, nxt)


IMPLS = {f"{service}.{fn.__name__}": fn for service, fns in (
    ("AgentService", (ListAgents, CountAgents, GetAgent, UpdateAgent, RegisterAgent, MoveAgent, GetAgentSession,
                      ListUnregisteredAgents)),
    ("RunService", (ListRuns, GetRun, StopRun, ListRunActivity)),
    ("AtWorkService", (ListAtWork, GetAtWork)),
    ("AvailableService", (ListAvailable,))) for fn in fns}

