"""agents_service.proto's calls in core (TYPES-5): the registry, runs, who's at work and who's available, each over
today's /v1 route functions (server/v1/agents.py), answered as the .proto's messages. An agent is named by its id or
handle. The helpers here (times, enums, paging over a whole list, the summaries a response links) serve this area's
other modules too: jobs, syncs, nodes, github and extensions."""

from __future__ import annotations

from google.protobuf import json_format, struct_pb2, timestamp_pb2
from pydantic import ValidationError

from pointman.v1 import agents_pb2, agents_service_pb2 as svc, common_pb2, ids_pb2, people_pb2, projects_pb2

from ..server.v1 import agents as v1_agents
from ..server.v1.common import ApiError, decode, encode, not_found
from ..server.v1.models import AgentChanges, AgentMove, AgentRegistration
from .routes import Call

LIMIT, MOST = 50, 200   # a page of a list /v1 answers whole: how many by default, and at most


# ---------------------------------------------------------------- what every module of this area uses

def stamp(at) -> timestamp_pb2.Timestamp | None:
    """A time as /v1 gives it (ISO 8601, or seconds since 1970) as a Timestamp; None for none."""
    if at is None or at == "":
        return None
    t = timestamp_pb2.Timestamp()
    if isinstance(at, (int, float)):
        t.FromNanoseconds(int(at * 1e9))
    else:
        t.FromJsonString(at)
    return t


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


def plain(s: struct_pb2.Struct) -> dict:
    return json_format.MessageToDict(s)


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
    names = sorted({h.lstrip("@").lower() for h in handles if h})
    if not names:
        return {}
    rows = c.execute(f"SELECT id, handle FROM members WHERE handle IN ({','.join('?' * len(names))})", names)
    return {r["handle"]: encode("member", r["id"]) for r in rows}


def member_id(c, handle: str | None) -> ids_pb2.MemberId | None:
    if not handle:
        return None
    got = member_ids(c, [handle]).get(handle.lstrip("@").lower())
    return ids_pb2.MemberId(value=got) if got else None


def handle_of(c, ref: people_pb2.MemberRef, what: str = "agent") -> str:
    """A MemberRef as the handle /v1's routes take."""
    if ref.WhichOneof("kind") == "handle":
        return ref.handle.lstrip("@").lower()
    row = c.execute("SELECT handle FROM members WHERE id = ?", (decode("member", ref.id.value),)).fetchone()
    if row is None:
        raise not_found(what)
    return row["handle"]


class Links:
    """What a response's messages link, gathered as they're made, then its Linked: each once."""

    def __init__(self, c, workspace_id: int):
        self.c, self.workspace_id = c, workspace_id
        self.members: dict[str, people_pb2.MemberSummary] = {}
        self.threads: dict[str, object] = {}
        self.items: set[int] = set()

    def author(self, a) -> ids_pb2.MemberId:
        """/v1's AuthorOut: its id, with its summary kept."""
        if a.id not in self.members:
            self.members[a.id] = people_pb2.MemberSummary(
                id=ids_pb2.MemberId(value=a.id), handle=a.handle, name=a.name,
                kind=people_pb2.Member.KIND_AGENT if a.kind == "agent" else people_pb2.Member.KIND_PERSON)
        return ids_pb2.MemberId(value=a.id)

    def thread(self, thread: str | None, title: str | None, channel: str | None) -> None:
        from pointman.v1 import conversations_pb2
        if thread and title is not None and thread not in self.threads:
            t = conversations_pb2.ThreadSummary(id=ids_pb2.ThreadId(value=thread), title=title)
            if channel:
                t.channel.value = channel
            self.threads[thread] = t

    def item(self, item_id: str) -> projects_pb2.ItemRef:
        """A project item (/v1's item_412) as its typed id, by its level; its summary comes in linked."""
        n = decode("item", item_id)
        row = self.c.execute("SELECT level FROM items WHERE id = ?", (n,)).fetchone()
        level = row["level"] if row else "task"
        self.items.add(n)
        prefix = {"initiative": "init"}.get(level, level)
        out = projects_pb2.ItemRef()
        getattr(out, level).value = f"{prefix}_{n}"
        return out

    def linked(self) -> common_pb2.Linked:
        out = common_pb2.Linked(members=list(self.members.values()), threads=list(self.threads.values()))
        if self.items:
            ids = sorted(self.items)
            for r in self.c.execute(f"SELECT id, level, kind, ref, title, state, category FROM items WHERE "
                                    f"workspace_id = ? AND id IN ({','.join('?' * len(ids))})", [self.workspace_id, *ids]):
                state = projects_pb2.State(kind=r["kind"], name=r["state"],
                                           category=enum(projects_pb2.Category, r["category"]))
                if r["level"] == "task":
                    out.tasks.append(projects_pb2.TaskSummary(id=ids_pb2.TaskId(value=f"task_{r['id']}"),
                                                              ref=r["ref"] or "", title=r["title"], state=state))
                elif r["level"] == "epic":
                    out.epics.append(projects_pb2.EpicSummary(id=ids_pb2.EpicId(value=f"epic_{r['id']}"),
                                                              ref=r["ref"] or "", title=r["title"], state=state))
                elif r["level"] == "project":
                    out.projects.append(projects_pb2.ProjectSummary(id=ids_pb2.ProjectId(value=f"project_{r['id']}"),
                                                                    key=r["ref"] or "", title=r["title"]))
        return out


# ---------------------------------------------------------------- the registry

TOOLS = {"board": agents_pb2.Agent.TOOLS_BOARD, "all": agents_pb2.Agent.TOOLS_ALL}


def agent_pb(c, a) -> agents_pb2.Agent:
    """Today's AgentOut as an Agent."""
    out = agents_pb2.Agent(id=ids_pb2.MemberId(value=a.id), handle=a.handle, name=a.name,
                           client=enum(agents_pb2.Client, a.client), tools=TOOLS.get(a.mcp, 0), resident=a.resident,
                           behaviors=[ids_pb2.ExtensionId(value=b) for b in a.behaviors], mcp_servers=a.mcp_servers,
                           permissions=a.permissions, voice_speed=a.voice_speed,
                           source=enum(agents_pb2.Agent.Source, a.source), wakes=a.wakes)
    put(out, "description", a.description)
    if a.machine:
        out.machine.value = a.machine
    put(out, "folder", a.folder)
    put(out, "model", a.model)
    if a.limits.max_minutes is not None:
        out.limits.max_duration.FromNanoseconds(int(a.limits.max_minutes * 60e9))
    put(out.limits, "max_budget_usd", a.limits.max_budget_usd)
    if a.limits.max_runs_per_hour is not None:
        out.limits.max_runs_per_hour = int(a.limits.max_runs_per_hour)
    if a.profile:
        out.profile.value = a.profile
    put(out, "notes", a.notes)
    put(out, "voice", a.voice)
    put(out, "updated_at", stamp(a.updated_at))
    put(out, "updated_by", member_id(c, a.updated_by))
    return out


def ListAgents(req: svc.ListAgentsRequest, x: Call) -> svc.ListAgentsResponse:
    got, nxt = page(v1_agents.list_agents(w=x.w, p=x.p, c=x.c), req.page, key=lambda a: a.handle)
    return paged(svc.ListAgentsResponse(agents=[agent_pb(x.c, a) for a in got], linked=common_pb2.Linked()), nxt)


def GetAgent(req: svc.GetAgentRequest, x: Call) -> svc.GetAgentResponse:
    a = v1_agents.get_agent(handle_of(x.c, req.agent), w=x.w, p=x.p, c=x.c)
    return svc.GetAgentResponse(agent=agent_pb(x.c, a), linked=common_pb2.Linked())


# the settings an update may change, by the .proto's name: /v1's name for each, and its value from the typed one
SETTINGS = {
    "machine": ("machine", lambda m: m.machine.value if m.HasField("machine") else None),
    "folder": ("folder", lambda m: m.folder if m.HasField("folder") else None),
    "client": ("client", lambda m: word(agents_pb2.Client, m.client) if m.HasField("client") else None),
    "model": ("model", lambda m: m.model if m.HasField("model") else None),
    "tools": ("mcp", lambda m: word(agents_pb2.Agent.Tools, m.tools) if m.HasField("tools") else None),
    "resident": ("resident", lambda m: m.resident if m.HasField("resident") else None),
    "permissions": ("permissions", lambda m: list(m.permissions)),
    "profile": ("profile", lambda m: m.profile.value if m.HasField("profile") else None),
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
    a = v1_agents.edit_agent(handle, body(AgentChanges, **changes), x.request, w=x.w, p=x.p, c=x.c)
    return svc.UpdateAgentResponse(agent=agent_pb(x.c, a), linked=common_pb2.Linked())


def RegisterAgent(req: svc.RegisterAgentRequest, x: Call) -> svc.RegisterAgentResponse:
    b = body(AgentRegistration, machine=req.machine.value, folder=req.folder,
             client=word(agents_pb2.Client, req.client) if req.HasField("client") else None,
             model=req.model if req.HasField("model") else None,
             resident=req.resident if req.HasField("resident") else None,
             session_id=req.session_id if req.HasField("session_id") else None)
    a = v1_agents.register_agent(handle_of(x.c, req.agent), b, w=x.w, p=x.p, c=x.c)
    return svc.RegisterAgentResponse(agent=agent_pb(x.c, a), linked=common_pb2.Linked())


def MoveAgent(req: svc.MoveAgentRequest, x: Call) -> svc.MoveAgentResponse:
    from .jobs import job_pb
    b = body(AgentMove, **{"from": req.from_machine.value if req.HasField("from_machine") else None,
                           "to": req.to_machine.value if req.HasField("to_machine") else None,
                           "folder": req.folder if req.HasField("folder") else None, "dry_run": req.dry_run,
                           "signed": json_format.MessageToDict(req.signed) if req.HasField("signed") else None})
    j = v1_agents.move_agent(handle_of(x.c, req.agent), b, x.request, w=x.w, p=x.p, c=x.c)
    return svc.MoveAgentResponse(job=job_pb(x.c, j), linked=common_pb2.Linked())


def GetAgentSession(req: svc.GetAgentSessionRequest, x: Call) -> svc.GetAgentSessionResponse:
    s = v1_agents.agent_session(handle_of(x.c, req.agent), w=x.w, p=x.p, c=x.c)
    out = agents_pb2.AgentSession(agent=member_id(x.c, s.handle))
    put(out, "session_id", s.session_id)
    put(out, "folder", s.folder)
    if s.machine:
        out.machine.value = s.machine
    put(out, "open", s.open)
    return svc.GetAgentSessionResponse(session=out, linked=common_pb2.Linked())


def ListUnregisteredAgents(req: svc.ListUnregisteredAgentsRequest, x: Call) -> svc.ListUnregisteredAgentsResponse:
    got, nxt = page(v1_agents.unregistered_agents(w=x.w, p=x.p, c=x.c), req.page, key=lambda a: a.id)
    out = svc.ListUnregisteredAgentsResponse()
    for a in got:
        u = out.agents.add(id=ids_pb2.MemberId(value=a.id), handle=a.handle, session=a.session, open=a.open)
        if a.machine:
            u.machine.value = a.machine
        put(u, "folder", a.folder)
        put(u, "last_post_at", stamp(a.last_post_at))
        put(u, "renamed_at", stamp(a.renamed_at))
    return paged(out, nxt)


# ---------------------------------------------------------------- runs

def run_item(links: Links, it) -> agents_pb2.RunItem:
    return agents_pb2.RunItem(item=links.item(it.id), how=enum(agents_pb2.RunItem.How, it.how))


def run_pb(links: Links, r) -> agents_pb2.Run:
    """Today's RunOut as a Run."""
    out = agents_pb2.Run(id=ids_pb2.RunId(value=r.id), agent=links.author(r.agent),
                         state=enum(agents_pb2.Run.State, r.status), channel=ids_pb2.ChannelId(value=r.channel),
                         started_at=stamp(r.started_at))
    if r.thread:
        out.thread.value = r.thread
    if r.trigger:
        out.trigger.value = r.trigger
    put(out, "finished_at", stamp(r.finished_at))
    for f in ("activity", "steps", "summary", "error", "cost_usd"):
        put(out, f, getattr(r, f))
    if r.item is not None:
        out.item.CopyFrom(run_item(links, r.item))
    return out


def ListRuns(req: svc.ListRunsRequest, x: Call) -> svc.ListRunsResponse:
    limit = min(max(req.page.limit if req.page.HasField("limit") else 30, 1), 100)
    got = v1_agents.list_runs(active=req.active, channel=req.channel.value if req.HasField("channel") else None,
                              agent=handle_of(x.c, req.agent) if req.HasField("agent") else None,
                              after=req.page.after if req.page.HasField("after") else None, limit=limit,
                              since=req.since.ToJsonString() if req.HasField("since") else None,
                              w=x.w, p=x.p, c=x.c)
    links = Links(x.c, x.w.id)
    runs = [run_pb(links, r) for r in got.items]
    return paged(svc.ListRunsResponse(runs=runs, linked=links.linked()), got.next)


def GetRun(req: svc.GetRunRequest, x: Call) -> svc.GetRunResponse:
    links = Links(x.c, x.w.id)
    run = run_pb(links, v1_agents.get_run(req.run.value, w=x.w, p=x.p, c=x.c))
    return svc.GetRunResponse(run=run, linked=links.linked())


def StopRun(req: svc.StopRunRequest, x: Call) -> svc.StopRunResponse:
    links = Links(x.c, x.w.id)
    run = run_pb(links, v1_agents.stop_run(req.run.value, w=x.w, p=x.p, c=x.c))
    return svc.StopRunResponse(run=run, linked=links.linked())


def ListRunActivity(req: svc.ListRunActivityRequest, x: Call) -> svc.ListRunActivityResponse:
    got, nxt = page(v1_agents.run_activity(req.run.value, w=x.w, p=x.p, c=x.c), req.page)
    out = svc.ListRunActivityResponse()
    for a in got:
        put(out.activity.add(at=stamp(a.at), activity=a.activity), "steps", a.steps)
    return paged(out, nxt)


# ---------------------------------------------------------------- at work, and available

def at_work_pb(links: Links, a) -> agents_pb2.AtWork:
    out = agents_pb2.AtWork(agent=links.author(a.agent), how=enum(agents_pb2.AtWork.How, a.how),
                            state=enum(agents_pb2.AtWork.State, a.state))
    if a.machine:
        out.machine.value = a.machine
    if a.run:
        out.run.value = a.run
    if a.channel:
        out.channel.value = a.channel
    if a.thread:
        out.thread.value = a.thread
        links.thread(a.thread, a.thread_title, a.channel)
    put(out, "activity", a.activity)
    put(out, "since", stamp(a.since))
    put(out, "active_at", stamp(a.active_at))
    if a.item is not None:
        out.item.CopyFrom(run_item(links, a.item))
    for r in a.recent:
        out.recent.add(text=r.text, at=stamp(r.at))
    return out


def ListAtWork(req: svc.ListAtWorkRequest, x: Call) -> svc.ListAtWorkResponse:
    links = Links(x.c, x.w.id)
    got, nxt = page(v1_agents.list_at_work(w=x.w, p=x.p, c=x.c), req.page)
    return paged(svc.ListAtWorkResponse(at_work=[at_work_pb(links, a) for a in got], linked=links.linked()), nxt)


def GetAtWork(req: svc.GetAtWorkRequest, x: Call) -> svc.GetAtWorkResponse:
    links = Links(x.c, x.w.id)
    a = v1_agents.get_at_work(handle_of(x.c, req.agent, "agent at work"), w=x.w, p=x.p, c=x.c)
    return svc.GetAtWorkResponse(at_work=at_work_pb(links, a), linked=links.linked())


def ListAvailable(req: svc.ListAvailableRequest, x: Call) -> svc.ListAvailableResponse:
    links = Links(x.c, x.w.id)
    got, nxt = page(v1_agents.list_available(thread=req.thread.value if req.HasField("thread") else None,
                                             channel=req.channel.value if req.HasField("channel") else None,
                                             w=x.w, p=x.p, c=x.c), req.page, key=lambda a: a.member.id)
    out = svc.ListAvailableResponse()
    for a in got:
        m = out.available.add(member=links.author(a.member), status=enum(agents_pb2.Available.Status, a.status),
                              score=a.score)
        for f in ("registered", "activity", "description"):
            put(m, f, getattr(a, f))
        if a.machine:
            m.machine.value = a.machine
        for f in ("last_active_at", "in_thread_at", "in_channel_at"):
            put(m, f, stamp(getattr(a, f)))
        if a.last_post is not None:
            m.last_post.channel.value = a.last_post.channel
            m.last_post.thread.value = a.last_post.thread
            put(m.last_post, "at", stamp(a.last_post.at))
            links.thread(a.last_post.thread, a.last_post.title, a.last_post.channel)
    out.linked.CopyFrom(links.linked())
    return paged(out, nxt)


IMPLS = {f"{service}.{fn.__name__}": fn for service, fns in (
    ("AgentService", (ListAgents, GetAgent, UpdateAgent, RegisterAgent, MoveAgent, GetAgentSession,
                      ListUnregisteredAgents)),
    ("RunService", (ListRuns, GetRun, StopRun, ListRunActivity)),
    ("AtWorkService", (ListAtWork, GetAtWork)),
    ("AvailableService", (ListAvailable,))) for fn in fns}

