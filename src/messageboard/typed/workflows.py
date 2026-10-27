"""workflows_service.proto's WorkflowService in core (TYPES-5): each call is today's /v1 route underneath
(server/v1/workflows.py), answered as the .proto's messages. A workflow is named by its id (flow_12) or its name
(canary), which /v1's routes take; runs and events are /v1's rows with their own ids, paged newest first. A file is a
graph (FLOW-9, docs/dev/workflow-graph.md): GetWorkflow answers it parsed, ValidateWorkflow checks one, and its
canvas layout is a record of its own."""

from __future__ import annotations

import json

from fastapi import Response
from google.protobuf import json_format, struct_pb2

from pointman.v1 import ids_pb2, workflows_pb2, workflows_service_pb2 as svc

from ..server import audit
from ..server import db as core_db
from ..server import workflow_graph as graph
from ..server import workflows as wf
from ..server.v1 import workflows as v1
from ..server.v1.common import ApiError, encode, iso, not_found
from ..server.v1.models import WorkflowAskOnIn, WorkflowFileIn, WorkflowOut, WorkflowSenderKeyIn, WorkflowTestIn
from .convert import linked as summaries, members_by_handle
from .jsonout import ints
from .posts import stamp
from .routes import Call

Workflow, WorkflowRun = workflows_pb2.Workflow, workflows_pb2.WorkflowRun
RUNS_PAGE, RUNS_MOST = 50, 200   # /v1's runs: 50 unless you say, at most 200
LAYOUT_MOST = 200                # places a layout keeps (a file has at most 50 nodes)


def number(value: str, what: str) -> int:
    """An id's number (flow_12 -> 12); protovalidate has checked its form, so only its size can be wrong."""
    n = value.split("_", 1)[1]
    if len(n) > 18:
        raise not_found(what)
    return int(n)


def word(enum, prefix: str, text: str | None) -> int:
    """A word from a file or a row as its enum's value (needs_you -> WORKFLOW_STEP_KIND_NEEDS_YOU); unspecified for
    one this core doesn't know (a later version's step)."""
    try:
        return enum.Value(prefix + (text or "").upper())
    except ValueError:
        return 0


def trigger(text: str | None) -> int:
    return word(workflows_pb2.WorkflowTriggerKind, "WORKFLOW_TRIGGER_KIND_", text)


def step_kind(text: str | None) -> int:
    return word(workflows_pb2.WorkflowStepKind, "WORKFLOW_STEP_KIND_", text)


def at(t: float | None):
    """A time core keeps (seconds since the epoch) as a Timestamp."""
    return stamp(iso(t)) if t is not None else None


def struct(value: dict | None) -> struct_pb2.Struct:
    out = struct_pb2.Struct()
    out.update(value or {})
    return out


def plain(value):
    """A Struct's JSON as a sender sent it, its whole numbers ints again (`{{ event.pr }}` fills in 42, not 42.0)."""
    return ints(value)


def name_of(x: Call, ref) -> str:
    """A WorkflowRef as /v1's routes take it: its name, an id looked up in the caller's workspace."""
    if ref.WhichOneof("kind") == "name":
        return ref.name
    row = x.c.execute("SELECT name FROM workflows WHERE id = ? AND workspace_id = ?",
                      (number(ref.id.value, "workflow"), x.w.id)).fetchone()
    if row is None:
        raise not_found("workflow")
    return row[0]


def live_manual(c, row) -> dict | None:
    """Its live revision's manual trigger (FLOW-22, workflows.manual), while it's on; None otherwise."""
    if not (row["enabled"] and row["live_revision"]):
        return None
    text = wf.live_text(c, row)
    if "trigger.manual" not in text:
        return None
    try:
        return wf.manual(wf.parse(text))
    except wf.Problems:
        return None


def may_start(x: Call, m: dict) -> bool:
    """One of its starters, or the workspace's owner or admin."""
    return getattr(x.w, "role", None) in ("owner", "admin") or (x.p.handle or "").lower() in m["starters"]


def manual_pb(x: Call, m: dict) -> workflows_pb2.WorkflowManualStart:
    Input = workflows_pb2.WorkflowManualStart.Input
    ids = members_by_handle(x.c, m["starters"])
    out = workflows_pb2.WorkflowManualStart(can_start=may_start(x, m),
                                            starters=[ids_pb2.MemberId(value=encode("member", ids[h]))
                                                      for h in m["starters"] if h in ids])
    for i in m["inputs"]:
        out.inputs.add(name=i["name"], type=word(Input.Type, "TYPE_", i.get("type", "text")),
                       required=bool(i.get("required")), **({"help": i["help"]} if i.get("help") else {}))
    return out


def workflow_pb(out: WorkflowOut, row=None, x: Call | None = None) -> workflows_pb2.Workflow:
    """/v1's WorkflowOut as a Workflow, with its id and secret from its row (none for a dry run's new one), and with
    `x` (the caller) its live manual trigger's form."""
    w = Workflow(name=out.name, title=out.title, on=out.on, trigger=trigger(out.trigger), revision=out.revision)
    if row is not None:
        w.id.value = f"flow_{row['id']}"
        w.has_secret = bool(row["secret_salt"])
    if out.live_revision is not None:
        w.live_revision = out.live_revision
    if out.updated_at:
        w.updated_at.CopyFrom(stamp(out.updated_at))
    if out.last_run:
        w.last_run = word(WorkflowRun.State, "STATE_", out.last_run)
        w.last_run_at.CopyFrom(stamp(out.last_run_at))
    if row is not None and row["rejected_revision"] is not None:
        w.rejected_revision = row["rejected_revision"]
    if row is not None and x is not None and (m := live_manual(x.c, row)) is not None:
        w.manual.CopyFrom(manual_pb(x, m))
    if row is not None and row["enabled"] and row["enabled_by"] is not None:
        w.switched_on_by.value = encode("member", row["enabled_by"])
    if row is not None and row["archived_at"] is not None:
        w.archived_at.CopyFrom(at(row["archived_at"]))
    return w


def diff_against_live(x: Call, row, text: str) -> workflows_pb2.WorkflowDiff | None:
    """What `text` changes against the revision of `row` that runs, unless it is that one or none runs."""
    if not (row["enabled"] and row["live_revision"]):
        return None
    live = x.c.execute("SELECT text FROM workflow_revisions WHERE workflow_id = ? AND revision = ?",
                       (row["id"], row["live_revision"])).fetchone()
    if live is None or live[0] == text:
        return None
    d = graph.diff(graph.read(live[0]).graph, graph.read(text).graph)
    return workflows_pb2.WorkflowDiff(
        against=row["live_revision"], **{k: [node_pb(n) for n in d[k]] for k in ("nodes_added", "nodes_removed",
                                                                                  "nodes_changed")},
        **{k: [wire_pb(w) for w in d[k]] for k in ("wires_added", "wires_removed")})


def run_pb(r, c=None) -> workflows_pb2.WorkflowRun:
    """A workflow_runs row as a WorkflowRun: /v1's run_out, its wait and log as messages; a graph's run with its
    wires and nodes, and the soonest of its parked branches as its wait (`c`, to read them)."""
    q = v1.run_out(r)
    if not q.waiting and r["machine"] is not None and c is not None and r["state"] == "waiting":
        w = c.execute("SELECT * FROM workflow_waits WHERE run_id = ? ORDER BY until NULLS LAST, id LIMIT 1",
                      (r["id"],)).fetchone()
        if w is not None:
            q.waiting = {"step": w["node"], "ask": w["ask"], "reply": w["reply"], "from": w["from_member"],
                         "until": w["until"]}
    run = WorkflowRun(id=ids_pb2.WorkflowRunId(value=f"flowrun_{q.id}"),
                      state=word(WorkflowRun.State, "STATE_", q.state), step=q.step, revision=q.revision,
                      started_at=stamp(q.started_at), updated_at=stamp(q.updated_at), skipped=q.skipped,
                      event=struct(q.event))
    if r["acts_as"] is not None:
        run.acts_as.value = encode("member", r["acts_as"])
    if q.error:
        run.error = q.error
    if q.waiting:   # {ask, step}, {reply, from, after, until, step} or {until, step}: workflow_runs.do
        wait = run.waiting
        wait.step = str(q.waiting.get("step") or "")
        if q.waiting.get("ask") is not None:
            wait.ask.value = encode("post", q.waiting["ask"])
        elif q.waiting.get("reply") is not None:
            wait.reply.value = encode("post", q.waiting["reply"])
        if q.waiting.get("from") is not None:
            getattr(wait, "from").value = encode("member", q.waiting["from"])
        if q.waiting.get("until") is not None:
            wait.until.CopyFrom(at(q.waiting["until"]))
    for e in q.log:
        ran = run.log.add(step=str(e.get("id") or ""), kind=step_kind(e.get("kind")))
        if e.get("at") is not None:
            ran.at.CopyFrom(at(e["at"]))
        if e.get("did"):
            ran.did = e["did"]
        if e.get("error"):
            ran.error = e["error"]
    run.wires.extend(wires_pb(core_db.loads(r["wires"], []) or []))
    run.nodes.extend(outcomes_pb(core_db.loads(r["nodes"], []) or []))
    return run


def page_of(page, prefix: str, default: int, most: int) -> tuple[int, int | None]:
    """A list's page: how many (refused outside 1..most, as /v1 refuses) and the id it goes on before."""
    limit = page.limit if page.HasField("limit") else default
    if not 1 <= limit <= most:
        raise ApiError(422, "invalid_request", f"page.limit: 1 to {most}")
    if not page.HasField("after"):
        return limit, None
    head, _, n = page.after.partition("_")
    if head != prefix or not (n.isascii() and n.isdigit()) or len(n) > 18:
        raise ApiError(400, "invalid_request", "page.after: the `next` of the page before")
    return limit, int(n)


def ListWorkflows(req: svc.ListWorkflowsRequest, x: Call) -> svc.ListWorkflowsResponse:
    # (v1.list_workflows is this, without the rows' ids)
    return svc.ListWorkflowsResponse(workflows=[workflow_pb(v1.workflow_out(x.c, r), r, x)
                                                for r in wf.listed(x.c, x.w.id, archived=req.archived)])


def node_pb(n: dict) -> workflows_pb2.WorkflowGraph.Node:
    node = workflows_pb2.WorkflowGraph.Node(id=n["id"], kind=n["kind"])
    # a TOML date or time isn't JSON: as its text
    getattr(node, "with").update(json.loads(json.dumps(n.get("with") or {}, default=str)))
    return node


def wire_pb(w: dict) -> workflows_pb2.WorkflowGraph.Wire:
    wire = workflows_pb2.WorkflowGraph.Wire(to=w["to"], data=w["data"], derived=w["derived"])
    setattr(wire, "from", w["from"])
    return wire


def graph_pb(g: dict) -> workflows_pb2.WorkflowGraph:
    """A graph as workflow_graph reads it, as a WorkflowGraph: its nodes, then its wires, the derived ones marked."""
    return workflows_pb2.WorkflowGraph(nodes=[node_pb(n) for n in g["nodes"]],
                                       wires=[wire_pb(w) for w in graph.wires(g)])


def problem_pb(p: dict) -> workflows_pb2.WorkflowProblem:
    return workflows_pb2.WorkflowProblem(code=p["code"], at=p["at"], message=p["message"], fix=p["fix"],
                                         warning=bool(p.get("warning")))


def GetWorkflow(req: svc.GetWorkflowRequest, x: Call) -> svc.GetWorkflowResponse:
    name = name_of(x, req.workflow)
    f = v1.get_workflow_file(name, Response(), req.revision if req.HasField("revision") else None,
                             w=x.w, p=x.p, c=x.c)
    row = v1.named(x.c, x.w, name)
    out = svc.GetWorkflowResponse(workflow=workflow_pb(v1.workflow_out(x.c, row), row, x),
                                  file=workflows_pb2.WorkflowFile(revision=f.revision, text=f.text),
                                  graph=graph_pb(graph.read(f.text).graph))
    saver = x.c.execute("SELECT saved_by FROM workflow_revisions WHERE workflow_id = ? AND revision = ?",
                        (row["id"], f.revision)).fetchone()
    if saver and saver[0] is not None:
        out.file.saved_by.value = encode("member", saver[0])
    if f.revision != row["live_revision"] and (d := diff_against_live(x, row, f.text)) is not None:
        out.diff.CopyFrom(d)
    out.linked.CopyFrom(summaries(x, out.workflow, out.file))
    return out


def SaveWorkflow(req: svc.SaveWorkflowRequest, x: Call) -> svc.SaveWorkflowResponse:
    name = name_of(x, req.workflow)
    text = req.text
    if req.HasField("steps"):       # a step list: kept as the graph it expands to (workflow-graph.md, section 7)
        if text:
            raise ApiError(422, "invalid_request", "text or steps: one of them")
        got = graph.read_steps(plain(json_format.MessageToDict(req.steps, preserving_proto_field_name=True)))
        if got.errors:
            raise ApiError(422, "invalid_request", "; ".join(f"{p['at']}: {p['message']}" for p in got.errors)[:2000],
                           more={"problems": got.problems})
        text = got.text
    elif not text:
        raise ApiError(422, "invalid_request", "text or steps: the file, or a step list")
    saved = v1.put_workflow_file(name, WorkflowFileIn(text=text), Response(),
                                 if_match=str(req.revision) if req.HasField("revision") else None, dry_run=req.dry_run,
                                 w=x.w, p=x.p, c=x.c)
    row = wf.get(x.c, x.w.id, name)
    w = workflow_pb(v1.workflow_out(x.c, row), row, x) if row is not None else Workflow(name=name)
    if not saved.saved:   # a dry run: as the save would leave it, its title and trigger from the file it checked
        flow = wf.parse(text, sent=True)
        w.title, w.trigger, w.revision, w.on = flow.name, trigger(flow.trigger.get("kind")), saved.revision, saved.on
        if saved.live_revision is None:
            w.ClearField("live_revision")
        else:
            w.live_revision = saved.live_revision
    out = svc.SaveWorkflowResponse(workflow=w, draft=saved.draft, saved=saved.saved,
                                   warnings=[problem_pb(p) for p in graph.read(text).warnings])
    if saved.draft and row is not None and (d := diff_against_live(x, row, wf.parse(text, sent=True).text)):
        out.diff.CopyFrom(d)
    return out


def RejectWorkflow(req: svc.RejectWorkflowRequest, x: Call) -> svc.RejectWorkflowResponse:
    v1.person_only(x.p, x.w, "a member turns down an agent's draft")
    name = name_of(x, req.workflow)
    v1.named(x.c, x.w, name)
    try:
        with core_db.transaction(x.c):
            wf.reject(x.c, x.w.id, name, req.revision, member_id=x.p.member_id,
                      why=req.why if req.HasField("why") else None)
    except wf.Rejected as e:
        raise ApiError(409, "conflict", str(e)) from None
    row = wf.get(x.c, x.w.id, name)
    return svc.RejectWorkflowResponse(workflow=workflow_pb(v1.workflow_out(x.c, row), row, x))


def DeleteWorkflow(req: svc.DeleteWorkflowRequest, x: Call) -> svc.DeleteWorkflowResponse:
    v1.delete_workflow(name_of(x, req.workflow), w=x.w, p=x.p, c=x.c)
    return svc.DeleteWorkflowResponse()


def TestWorkflow(req: svc.TestWorkflowRequest, x: Call) -> svc.TestWorkflowResponse:
    body = WorkflowTestIn(event=plain(json_format.MessageToDict(req.event)) if req.HasField("event") else None,
                          text=req.text if req.HasField("text") else None)
    got = v1.test_workflow(name_of(x, req.workflow), body, w=x.w, p=x.p, c=x.c)
    return svc.TestWorkflowResponse(event=struct(got["event"]), steps=[
        svc.TestWorkflowResponse.StepPreview(step=s["id"], kind=step_kind(s["kind"]), would=s["would"])
        for s in got["steps"]], wires=wires_pb(got["wires"]), nodes=outcomes_pb(got["nodes"]))


def wires_pb(wires: list[dict]) -> list:
    """Each wire a run took, as WireValues: a data wire's value always set (null too), an order wire's unset."""
    out = []
    for w in wires:
        one = workflows_pb2.WorkflowGraph.WireValue(iteration=w["iteration"])
        setattr(one.wire, "from", w["wire"]["from"])
        one.wire.to = w["wire"]["to"]
        if "value" in w:
            one.value.CopyFrom(json_format.ParseDict(w["value"], struct_pb2.Value()))
        out.append(one)
    return out


def outcomes_pb(nodes: list[dict]) -> list:
    return [workflows_pb2.WorkflowGraph.NodeOutcome(node=n["node"], iteration=n["iteration"], outcome=n["outcome"])
            for n in nodes]


def ProposeWorkflow(req: svc.ProposeWorkflowRequest, x: Call) -> svc.ProposeWorkflowResponse:
    name = name_of(x, req.workflow)
    if req.person.WhichOneof("kind") == "handle":
        handle = req.person.handle.removeprefix("@")
    else:
        m = x.c.execute("""SELECT m.handle FROM members m JOIN workspace_members wm ON wm.member_id = m.id
                           WHERE m.id = ? AND wm.workspace_id = ?""",
                        (number(req.person.id.value, "member"), x.w.id)).fetchone()
        if m is None:
            raise ApiError(422, "invalid_request", f"person: {req.person.id.value} isn't a member here")
        handle = m["handle"]
    got = v1.ask_on(name, WorkflowAskOnIn(person=handle), w=x.w, p=x.p, c=x.c)
    person = x.c.execute("SELECT id FROM members WHERE handle = ?", (handle.lower(),)).fetchone()
    out = svc.ProposeWorkflowResponse(post=ids_pb2.PostId(value=encode("post", got["post"])))
    if person:
        out.person.value = encode("member", person[0])
    out.linked.CopyFrom(summaries(x, out))
    return out


def RekeyWorkflow(req: svc.RekeyWorkflowRequest, x: Call) -> svc.RekeyWorkflowResponse:
    s = v1.new_workflow_secret(name_of(x, req.workflow), x.request, w=x.w, p=x.p, c=x.c)
    return svc.RekeyWorkflowResponse(workflow_secret=workflows_pb2.WorkflowSecret(secret=s.secret, url=s.url))


def UpdateWorkflowSenderKey(req: svc.UpdateWorkflowSenderKeyRequest,
                            x: Call) -> svc.UpdateWorkflowSenderKeyResponse:
    key = req.sender_key.key if req.sender_key.HasField("key") else None
    v1.put_sender_key(name_of(x, req.workflow), WorkflowSenderKeyIn(key=key), x.request, w=x.w, p=x.p, c=x.c)
    return svc.UpdateWorkflowSenderKeyResponse(sender_key=workflows_pb2.WorkflowSenderKey(set=key is not None))


def ListWorkflowEvents(req: svc.ListWorkflowEventsRequest, x: Call) -> svc.ListWorkflowEventsResponse:
    # (v1.workflow_events, with each row's id and a page: core keeps the last KEEP_EVENTS)
    row = v1.named(x.c, x.w, name_of(x, req.workflow))
    limit, before = page_of(req.page, "flowevt", wf.KEEP_EVENTS, wf.KEEP_EVENTS)
    rows = x.c.execute("""SELECT * FROM workflow_events WHERE workflow_id = ? AND id < ? ORDER BY id DESC LIMIT ?""",
                       (row["id"], before or 2 ** 62, limit + 1)).fetchall()
    out = svc.ListWorkflowEventsResponse()
    for r in rows[:limit]:
        e = out.events.add(id=ids_pb2.WorkflowEventId(value=f"flowevt_{r['id']}"), at=at(r["at"]),
                           matched=bool(r["matched"]), event=struct(core_db.loads(r["event"], {})))
        if r["run_id"] is not None:
            e.run.value = f"flowrun_{r['run_id']}"
    if len(rows) > limit:
        out.page.next = out.events[-1].id.value
    return out


def ListWorkflowRuns(req: svc.ListWorkflowRunsRequest, x: Call) -> svc.ListWorkflowRunsResponse:
    # (v1.workflow_runs, with a page)
    row = v1.named(x.c, x.w, name_of(x, req.workflow))
    limit, before = page_of(req.page, "flowrun", RUNS_PAGE, RUNS_MOST)
    rows = x.c.execute("SELECT * FROM workflow_runs WHERE workflow_id = ? AND id < ? ORDER BY id DESC LIMIT ?",
                       (row["id"], before or 2 ** 62, limit + 1)).fetchall()
    out = svc.ListWorkflowRunsResponse(runs=[run_pb(r, x.c) for r in rows[:limit]])
    out.linked.CopyFrom(summaries(x, *out.runs))
    if len(rows) > limit:
        out.page.next = out.runs[-1].id.value
    return out


def StartWorkflow(req: svc.StartWorkflowRequest, x: Call) -> svc.StartWorkflowResponse:
    """By hand (FLOW-22): a workflow that's on with a manual trigger, by one of its starters or the workspace's owners
    and admins, with its inputs checked; audited, and its run's event names who started it."""
    name = name_of(x, req.workflow)
    row = v1.named(x.c, x.w, name)
    m = live_manual(x.c, row)
    if m is None:
        raise ApiError(409, "conflict", f"{name} isn't started by hand: " + (
            "it's archived" if row["archived_at"] is not None else "it's off" if not row["enabled"]
            else "its trigger isn't manual"))
    if not may_start(x, m):
        who = ", ".join(f"@{h}" for h in m["starters"]) or "no one listed"
        raise ApiError(403, "forbidden", f"@{x.p.handle} can't start {name}: its starters are {who}, and the "
                                         "workspace's owners and admins")
    given = plain(json_format.MessageToDict(req.inputs)) if req.HasField("inputs") else {}
    try:
        inputs = wf.inputs_checked(m, given)
    except ValueError as e:
        field, why = e.args
        raise ApiError(422, "invalid_request", f"{field}: {why}") from None
    try:
        with core_db.transaction(x.c):
            run_id, new = wf.start(x.c, row, {**inputs, "by": x.p.handle}, member_id=x.p.member_id,
                                   request_id=req.request_id if req.HasField("request_id") else None)
            if new:
                audit.by(x.c, x.p, "workflow.start", f"flow_{row['id']}",
                         {"run": f"flowrun_{run_id}", "inputs": inputs}, workspace_id=x.w.id)
    except wf.Busy:
        raise ApiError(429, "rate_limited", f"{name} has started {wf.RUNS_PER_MINUTE} runs this minute: try again in "
                                            "a minute") from None
    run = x.c.execute("SELECT * FROM workflow_runs WHERE id = ?", (run_id,)).fetchone()
    return svc.StartWorkflowResponse(run=run_pb(run, x.c))


def SwitchWorkflow(req: svc.SwitchWorkflowRequest, x: Call) -> svc.SwitchWorkflowResponse:
    """On or off (FLOW-28), as the caller, a person or an agent: on, its runs act as them. Audited, with who and which
    revision."""
    if x.w.role == "guest":
        raise ApiError(403, "forbidden", "guests read workflows; members and agents switch them")
    name = name_of(x, req.workflow)
    row = v1.named(x.c, x.w, name)
    try:
        with core_db.transaction(x.c):
            did = wf.switch(x.c, row, on=req.on, member_id=x.p.member_id,
                            revision=req.revision if req.HasField("revision") else None)
            if did is not None:
                audit.by(x.c, x.p, "workflow.switch_on" if req.on else "workflow.switch_off", f"flow_{row['id']}", did,
                         workspace_id=x.w.id)
    except wf.Problems as e:
        raise ApiError(422, "invalid_request", str(e)[:2000], more={"problems": e.problems}) from None
    except ValueError as e:
        raise ApiError(422, "invalid_request", f"revision: {e}") from None
    except wf.NotOwner as e:
        raise ApiError(403, "forbidden", str(e)) from None
    except wf.Refused as e:
        raise ApiError(409, "conflict", str(e)) from None
    row = wf.get(x.c, x.w.id, name)
    return svc.SwitchWorkflowResponse(workflow=workflow_pb(v1.workflow_out(x.c, row), row, x))


def ArchiveWorkflow(req: svc.ArchiveWorkflowRequest, x: Call) -> svc.ArchiveWorkflowResponse:
    """Archived (FLOW-28), by a person or an agent: off, out of the list, kept. Audited."""
    if x.w.role == "guest":
        raise ApiError(403, "forbidden", "guests read workflows; members and agents archive them")
    name = name_of(x, req.workflow)
    row = v1.named(x.c, x.w, name)
    with core_db.transaction(x.c):
        if (did := wf.archive(x.c, row, member_id=x.p.member_id)) is not None:
            audit.by(x.c, x.p, "workflow.archive", f"flow_{row['id']}", did, workspace_id=x.w.id)
    row = wf.get(x.c, x.w.id, name)
    return svc.ArchiveWorkflowResponse(workflow=workflow_pb(v1.workflow_out(x.c, row), row, x))


def RestoreWorkflow(req: svc.RestoreWorkflowRequest, x: Call) -> svc.RestoreWorkflowResponse:
    """Back from the archive, still off (FLOW-28). Who may: as for archiving. Audited."""
    if x.w.role == "guest":
        raise ApiError(403, "forbidden", "guests read workflows; members and agents restore them")
    name = name_of(x, req.workflow)
    row = v1.named(x.c, x.w, name)
    with core_db.transaction(x.c):
        if wf.restore(x.c, row, member_id=x.p.member_id) is not None:
            audit.by(x.c, x.p, "workflow.restore", f"flow_{row['id']}", None, workspace_id=x.w.id)
    row = wf.get(x.c, x.w.id, name)
    return svc.RestoreWorkflowResponse(workflow=workflow_pb(v1.workflow_out(x.c, row), row, x))


def node_kinds() -> list:
    """Every kind of node in workflow_graph's catalog, with its ports (inputs, then outputs) and an example."""
    NodeKind = workflows_pb2.WorkflowSchema.NodeKind
    return [NodeKind(kind=kind, pure=k.pure, example=graph.example(kind), help=k.help, ports=[
        workflows_pb2.WorkflowPort(name=p.name, out=p.out, order=p.order, type="" if p.order else p.type,
                                   required=p.required, literal_only=p.literal_only, help=p.help)
        for p in (*k.ins, *k.outs)]) for kind, k in graph.CATALOG.items()]


def GetWorkflowSchema(req: svc.GetWorkflowSchemaRequest, x: Call) -> svc.GetWorkflowSchemaResponse:
    s = v1.workflow_schema(w=x.w, p=x.p)
    Schema = workflows_pb2.WorkflowSchema

    def fields(given: dict) -> list:   # {"text*": "the post, Markdown"}: a * marks a required one
        return [Schema.Field(name=k.rstrip("*"), required=k.endswith("*"), help=h) for k, h in given.items()]
    return svc.GetWorkflowSchemaResponse(workflow_schema=Schema(
        triggers=[Schema.Trigger(kind=trigger(k), fields=fields(t["fields"]), gives=t["gives"])
                  for k, t in s["triggers"].items()],
        steps=[Schema.Step(kind=step_kind(k), fields=fields(t["fields"]), gives=t["gives"])
               for k, t in s["steps"].items()],
        tests=s["tests"], board_events=s["board_events"], nodes=node_kinds()))


def ValidateWorkflow(req: svc.ValidateWorkflowRequest, x: Call) -> svc.ValidateWorkflowResponse:
    # a pure function of what's sent and the catalog: nothing read, nothing saved
    if req.WhichOneof("source") == "steps":
        got = graph.read_steps(plain(json_format.MessageToDict(req.steps, preserving_proto_field_name=True)))
    else:
        got = graph.read(req.text)
    return svc.ValidateWorkflowResponse(problems=[problem_pb(p) for p in got.problems], graph=graph_pb(got.graph),
                                        text=got.text)


def layout_pb(x: Call, workflow_id: int) -> workflows_pb2.WorkflowLayout:
    out = workflows_pb2.WorkflowLayout()
    row = x.c.execute("SELECT * FROM workflow_layouts WHERE workflow_id = ?", (workflow_id,)).fetchone()
    if row is None:
        return out
    for node, xy in sorted((core_db.loads(row["nodes"], {}) or {}).items()):
        out.nodes[node].x, out.nodes[node].y = xy["x"], xy["y"]
    if row["updated_by"] is not None:
        out.updated_by.value = encode("member", row["updated_by"])
    out.updated_at.CopyFrom(at(row["updated_at"]))
    return out


def GetWorkflowLayout(req: svc.GetWorkflowLayoutRequest, x: Call) -> svc.GetWorkflowLayoutResponse:
    row = v1.named(x.c, x.w, name_of(x, req.workflow))
    out = svc.GetWorkflowLayoutResponse(layout=layout_pb(x, row["id"]))
    out.linked.CopyFrom(summaries(x, out.layout))
    return out


def UpdateWorkflowLayout(req: svc.UpdateWorkflowLayoutRequest, x: Call) -> svc.UpdateWorkflowLayoutResponse:
    # no revision and no draft: a person's move and an agent's are the same (docs/dev/workflow-graph.md, section 8)
    if x.w.role == "guest":
        raise ApiError(403, "forbidden", "guests read workflows; members and agents move their nodes")
    row = v1.named(x.c, x.w, name_of(x, req.workflow))
    moved = {node: {"x": xy.x, "y": xy.y} for node, xy in req.layout.nodes.items()}
    with core_db.transaction(x.c):
        kept = x.c.execute("""INSERT INTO workflow_layouts (workflow_id, nodes, updated_by, updated_at)
                              VALUES (?, ?, ?, ?)
                              ON CONFLICT (workflow_id) DO UPDATE SET
                                  nodes = (CAST(workflow_layouts.nodes AS jsonb)
                                           || CAST(EXCLUDED.nodes AS jsonb))::text,
                                  updated_by = EXCLUDED.updated_by, updated_at = EXCLUDED.updated_at
                              RETURNING nodes""",
                           (row["id"], core_db.dumps(moved), x.p.member_id, core_db.now())).fetchone()
        if len(core_db.loads(kept[0], {}) or {}) > LAYOUT_MOST:
            raise ApiError(422, "invalid_request", f"layout.nodes: a layout keeps at most {LAYOUT_MOST} places")
    out = svc.UpdateWorkflowLayoutResponse(layout=layout_pb(x, row["id"]))
    out.linked.CopyFrom(summaries(x, out.layout))
    return out


IMPLS = {f"WorkflowService.{fn.__name__}": fn for fn in (
    ListWorkflows, GetWorkflow, SaveWorkflow, DeleteWorkflow, TestWorkflow, ProposeWorkflow, RekeyWorkflow,
    UpdateWorkflowSenderKey, ListWorkflowEvents, ListWorkflowRuns, GetWorkflowSchema, ValidateWorkflow,
    GetWorkflowLayout, UpdateWorkflowLayout, RejectWorkflow, StartWorkflow, SwitchWorkflow, ArchiveWorkflow,
    RestoreWorkflow)}
