"""Workflows on /v1 (docs/dev/workflows.md; FLOW-3): each as its TOML file with its revision, the schema the editor
reads, its webhook's secret, what its trigger saw and the runs it started; and the address webhooks reach it by.
A workflow is switched on only by a person's save, and runs as them; an agent's save is a draft.
"""

from __future__ import annotations

import json
import sqlite3
from typing import Annotated

from fastapi import APIRouter, Depends, Header, Query, Request, Response

from .. import db as core_db
from .. import workflows as wf
from .common import ApiError, Workspace, conn, iso, limited, not_found, workspace
from .conversations import actor
from .models import WorkflowAskOnIn, WorkflowEventOut, WorkflowFileIn, WorkflowFileOut, WorkflowOut, WorkflowRunOut, \
    WorkflowSaved, WorkflowSecret, WorkflowSenderKeyIn, WorkflowTestIn

router = APIRouter()
WRONG_ADDRESSES = (0.2, 10.0)      # per address: a workflow's secret can't be guessed by trying many (as GitHub's)


class _DryRun(Exception):
    def __init__(self, out: dict):
        super().__init__("dry run")
        self.out = out


def named(c: sqlite3.Connection, w: Workspace, name: str):
    row = wf.get(c, w.id, name) if wf.NAME.fullmatch(name) else None
    if row is None:
        raise not_found("workflow")
    return row


def person_only(p, w: Workspace, why: str) -> None:
    """A member's own: never an agent's or a robot's, nor a guest's (patchbay's review, #security 18010 [18471])."""
    if p.kind != "human" or w.role == "guest":
        raise ApiError(403, "forbidden", why)


def workflow_out(c: sqlite3.Connection, row) -> WorkflowOut:
    try:
        w = wf.parse(row["text"])
        title, kind = w.name, w.trigger.get("kind")
    except wf.Problems:
        title, kind = row["name"], None
    last = c.execute("SELECT id, state, started_at FROM workflow_runs WHERE workflow_id = ? ORDER BY id DESC LIMIT 1",
                     (row["id"],)).fetchone()
    return WorkflowOut(name=row["name"], title=title, on=row["enabled"], trigger=kind, revision=row["revision"],
                       live_revision=row["live_revision"] if row["enabled"] else None, updated_at=iso(row["updated_at"]), last_run=last["state"] if last else None,
                       last_run_at=iso(last["started_at"]) if last else None)


@router.get("/workspaces/{ws}/workflows", response_model=list[WorkflowOut], tags=["workflows"])
def list_workflows(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """The workspace's workflows, by name: whether each is on, its trigger, its last run."""
    return [workflow_out(c, r) for r in wf.listed(c, w.id)]


@router.get("/workspaces/{ws}/workflows/schema", tags=["workflows"])
def workflow_schema(w: Workspace = Depends(workspace), p=Depends(actor)) -> dict:
    """What a workflow can say, as data: each trigger and step, their fields, and the fields each step gives to the
    steps after it (the editor's `{{ }}` picker reads it)."""
    return wf.SCHEMA


@router.get("/workspaces/{ws}/workflows/{name}/toml", response_model=WorkflowFileOut, tags=["workflows"])
def get_workflow_file(name: str, response: Response,
                      revision: Annotated[int | None, Query(ge=1, description="a kept revision: the newest when left "
                                                                             "out")] = None,
                      w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """A workflow's file as it is now, or a kept revision (`?revision=`: the live one beside an agent's draft, for the
    editor's diff; flowapps, #security 18010 [18653]), with who saved it. Send the newest `revision` back as If-Match
    with your edit."""
    row = named(c, w, name)
    n = revision or row["revision"]
    kept = c.execute("""SELECT r.text, m.handle FROM workflow_revisions r LEFT JOIN members m ON m.id = r.saved_by
                        WHERE r.workflow_id = ? AND r.revision = ?""", (row["id"], n)).fetchone()
    if kept is None and revision is not None:
        raise not_found("revision")
    response.headers["ETag"] = str(n)
    return WorkflowFileOut(name=row["name"], revision=n, text=kept["text"] if kept else row["text"], on=row["enabled"],
                           live_revision=row["live_revision"] if row["enabled"] else None,
                           saved_by=kept["handle"] if kept else None, has_secret=bool(row["secret_salt"]))


@router.put("/workspaces/{ws}/workflows/{name}/toml", response_model=WorkflowSaved, tags=["workflows"])
def put_workflow_file(name: str, body: WorkflowFileIn, response: Response, if_match: str | None = Header(None),
                      dry_run: Annotated[bool, Query(description="check it: the same answer, nothing saved")] = False,
                      w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Save a workflow's file (making it, if the name is new), checked whole: a 422 lists every problem with where it
    is. With If-Match (the revision you read), refused (409) when it's changed since. Only a person's save switches
    it on or off: with `on = true` that revision then runs, as them. An agent's save is a draft (`draft: true`) that
    switches nothing: one that's on keeps running the revision a person saved, and that person is told. Its `run_as`
    names an extension's robot its runs act as, and only the workspace's owners put a change to it live (403;
    FLOW-29), audited: anyone else's is a draft, or saved off, for an owner to switch on."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests read workflows; members and agents write them")
    if not wf.NAME.fullmatch(name):
        raise ApiError(422, "invalid_request", "name: lowercase letters, digits and -, starting with a letter "
                                               "(up to 48)")
    tag = (if_match or "").strip().strip('"')
    if tag and not tag.isdigit():
        raise ApiError(400, "invalid_request", "If-Match: the file's revision, a number")
    try:
        with core_db.transaction(c):
            out = wf.save(c, w.id, name, body.text, member_id=p.member_id, person=p.kind == "human",
                          revision=int(tag) if tag else None)
            if dry_run:
                raise _DryRun(out)
            if out["run_as"]:       # an owner's save changed who it runs as (FLOW-29)
                from .. import audit
                was, now = out["run_as"]
                audit.by(c, p, "workflow.run_as", f"flow_{out['id']}", {
                    "name": name, "revision": out["revision"], "from": f"@{was}" if was else None,
                    "to": f"@{now}" if now else None}, workspace_id=w.id)
    except _DryRun as d:
        return WorkflowSaved(name=name, revision=d.out["revision"], on=d.out["on"], draft=d.out["draft"],
                             live_revision=d.out["live"], saved=False)
    except wf.Problems as e:
        raise ApiError(422, "invalid_request", str(e)[:2000], more={"problems": e.problems}) from None
    except wf.Stale as e:
        raise ApiError(409, "conflict", str(e), {"ETag": str(e.revision)}, more={"revision": e.revision}) from None
    except wf.NotOwner as e:
        raise ApiError(403, "forbidden", str(e)) from None
    except wf.Refused as e:
        raise ApiError(409, "conflict", str(e)) from None
    response.headers["ETag"] = str(out["revision"])
    return WorkflowSaved(name=name, revision=out["revision"], on=out["on"], draft=out["draft"],
                         live_revision=out["live"], saved=True)


@router.delete("/workspaces/{ws}/workflows/{name}", status_code=204, tags=["workflows"])
def delete_workflow(name: str, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn)):
    """Delete a workflow, its revisions, what its trigger saw and its runs: an archived one, by the workspace's owners
    only (FLOW-28; James, #general 17856 [23723]), and not while a run of it is still going. Audited."""
    from .. import audit

    if p.kind != "human" or w.role != "owner":
        raise ApiError(403, "forbidden", "only the workspace's owners delete a workflow; archive it instead")
    row = named(c, w, name)
    if row["archived_at"] is None:
        raise ApiError(409, "conflict", f"{name} isn't archived: archive it first")
    if c.execute("SELECT 1 FROM workflow_runs WHERE workflow_id = ? AND state IN ('queued', 'running', 'waiting')",
                 (row["id"],)).fetchone():
        raise ApiError(409, "conflict", f"a run of {name} is still going: wait for it to finish")
    with core_db.transaction(c):
        wf.remove(c, w.id, name)
        audit.by(c, p, "workflow.delete", f"flow_{row['id']}", {"name": name}, workspace_id=w.id)
    return Response(status_code=204)


@router.post("/workspaces/{ws}/workflows/{name}/secret", response_model=WorkflowSecret, tags=["workflows"])
def new_workflow_secret(name: str, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
                        c: sqlite3.Connection = Depends(conn)):
    """A new secret for a webhook or canary workflow, shown this once, and the address deliveries go to. The old one
    stops working, so a new one is a member's to make. An agent may make only a workflow's first, to set its sender
    up (a canary's tokens) before a person switches it on; never a replacement, which would cut the sender off."""
    row = named(c, w, name)
    first = p.kind != "human"
    if not (first and w.role != "guest" and not row["secret_salt"]):
        person_only(p, w, "a member makes a workflow's new secret: the old address stops working")
    kind = wf.parse(wf.live_text(c, row)).trigger.get("kind")
    if kind not in ("webhook", "canary"):
        raise ApiError(409, "conflict", f"a {kind} trigger has no webhook to sign")
    with core_db.transaction(c):
        secret = wf.new_secret(c, row, request.app.state.ctx.derive, first=first)
    if secret is None:
        raise ApiError(409, "conflict", "it has a secret now: a new one is a member's to make")
    base = str(request.base_url).rstrip("/")
    return WorkflowSecret(secret=secret, url=f"{base}/v1/hooks/w/{row['id']}/{secret}")


@router.post("/workspaces/{ws}/workflows/{name}/ask-on", tags=["workflows"])
def ask_on(name: str, body: WorkflowAskOnIn, w: Workspace = Depends(workspace), p=Depends(actor),
           c: sqlite3.Connection = Depends(conn)) -> dict:
    """Ask a person to switch a workflow's newest revision on: @board sends them a decision card with what each step
    would do. Their "Switch it on" switches that revision on, as them; an agent can't answer it. The file must say
    `on = true`."""
    from .. import board, workflow_runs

    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests read workflows; members and agents ask")
    row = named(c, w, name)
    if row["archived_at"] is not None:
        raise ApiError(409, "conflict", f"{name} is archived: restore it first")
    person = board.member_by_handle(c, body.person.removeprefix("@").lower())
    role = c.execute("SELECT role FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                     (w.id, person["id"])).fetchone() if person else None
    if person is None or person["kind"] != "human" or role is None or role["role"] == "guest":
        raise ApiError(422, "invalid_request", f"person: @{body.person.removeprefix('@')} isn't a member here")
    try:
        with core_db.transaction(c):
            mid = workflow_runs.ask_on(c, row, dict(person), dict(board.member(c, p.member_id)))
    except wf.Problems as e:
        raise ApiError(422, "invalid_request", str(e)[:2000], more={"problems": e.problems}) from None
    return {"post": mid}


@router.put("/workspaces/{ws}/workflows/{name}/sender-key", status_code=204, tags=["workflows"])
def put_sender_key(name: str, body: WorkflowSenderKeyIn, request: Request, w: Workspace = Depends(workspace),
                   p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """The sender's own signing key, for a webhook whose sender makes its key (Stripe's `whsec_…`, most HMAC
    senders): its deliveries are then checked with it rather than the workflow's secret. Kept encrypted, never shown
    again; `key: null` takes it away. A member's to do."""
    person_only(p, w, "a member gives a sender's key")
    row = named(c, w, name)
    with core_db.transaction(c):
        wf.set_sender_key(c, row, body.key, request.app.state.ctx.derive)
    return Response(status_code=204)


@router.post("/workspaces/{ws}/workflows/{name}/test", tags=["workflows"])
def test_workflow(name: str, body: WorkflowTestIn, w: Workspace = Depends(workspace), p=Depends(actor),
                  c: sqlite3.Connection = Depends(conn)) -> dict:
    """A dry run: what each step would do with `event` (else the last event its trigger saw, else a sample), doing
    none of it, and each wire and node as a run records them. `text` tests an unsaved file instead of the saved
    one."""
    from .. import workflow_runs

    row = named(c, w, name) if body.text is None else None
    try:
        flow = wf.parse(body.text if body.text is not None else row["text"], sent=body.text is not None)
    except wf.Problems as e:
        raise ApiError(422, "invalid_request", str(e)[:2000], more={"problems": e.problems}) from None
    event = body.event
    if event is None and row is not None:
        last = c.execute("SELECT event FROM workflow_events WHERE workflow_id = ? ORDER BY id DESC LIMIT 1",
                         (row["id"],)).fetchone()
        event = core_db.loads(last[0], None) if last else None
    if event is None:
        event = workflow_runs.sample(flow, iso(core_db.now()))
    from .. import workflow_engine

    ran = workflow_engine.dry_run(flow, event)    # each wire and node, as the canvas draws them
    # (a chain's lines keep v1's wording)
    return {"event": event, "steps": workflow_runs.dry_run(flow, event) if flow.chain else ran["steps"],
            "wires": ran["wires"], "nodes": ran["nodes"]}


@router.get("/workspaces/{ws}/workflows/{name}/events", response_model=list[WorkflowEventOut], tags=["workflows"])
def workflow_events(name: str, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn)):
    """What its trigger saw lately (the last 50, a week), newest first, matched or not, and the run each started."""
    row = named(c, w, name)
    rows = c.execute("SELECT * FROM workflow_events WHERE workflow_id = ? ORDER BY id DESC LIMIT ?",
                     (row["id"], wf.KEEP_EVENTS)).fetchall()
    return [WorkflowEventOut(at=iso(r["at"]), matched=r["matched"], run=r["run_id"],
                             event=core_db.loads(r["event"], {})) for r in rows]


@router.get("/workspaces/{ws}/workflows/{name}/runs", response_model=list[WorkflowRunOut], tags=["workflows"])
def workflow_runs(name: str, limit: int = Query(50, ge=1, le=200), w: Workspace = Depends(workspace),
                  p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Its runs, newest first, each with where it is and its log."""
    row = named(c, w, name)
    rows = c.execute("SELECT * FROM workflow_runs WHERE workflow_id = ? ORDER BY id DESC LIMIT ?",
                     (row["id"], limit)).fetchall()
    return [run_out(r) for r in rows]


def run_out(r) -> WorkflowRunOut:
    return WorkflowRunOut(id=r["id"], state=r["state"], step=r["step"], revision=r["revision"],
                          started_at=iso(r["started_at"]), updated_at=iso(r["updated_at"]), error=r["error"],
                          skipped=r["skipped"], waiting=core_db.loads(r["waiting"], None),
                          log=core_db.loads(r["log"], []), event=core_db.loads(r["event"], {}))


@router.post("/hooks/w/{wid}/{secret}", status_code=202, tags=["workflows"], include_in_schema=False)
async def workflow_hook(wid: int, secret: str, request: Request, c: sqlite3.Connection = Depends(conn)):
    """A webhook for a workflow, at its secret address: checked (the address, and a signature when its trigger says),
    kept as what its trigger saw, and a run queued when it's on and its `where` holds. The same 404 for a workflow
    that isn't there and a secret that's wrong, and wrong ones from an address are rate limited. The body is read
    up to MAX_EVENT and no further, whatever Content-Length says (as /hooks/github)."""
    import asyncio

    declared = request.headers.get("content-length", "")
    if declared.isdigit() and int(declared) > wf.MAX_EVENT:
        raise ApiError(413, "too_large", f"a webhook's body is at most {wf.MAX_EVENT // 1024} KB")
    chunks, size = [], 0
    async for chunk in request.stream():
        size += len(chunk)
        if size > wf.MAX_EVENT:
            raise ApiError(413, "too_large", f"a webhook's body is at most {wf.MAX_EVENT // 1024} KB")
        chunks.append(chunk)
    body = b"".join(chunks)
    ctx = request.app.state.ctx
    here = ("workflow-hook", request.client.host if request.client else "?")
    row = await asyncio.to_thread(lambda: c.execute("SELECT * FROM workflows WHERE id = ?", (wid,)).fetchone())
    if row is None or not wf.secret_ok(row, secret, ctx.derive):
        limited(here, *WRONG_ADDRESSES, "deliveries to a wrong address")
        raise not_found("workflow")
    if row["archived_at"] is not None:
        raise not_found("workflow")         # archived (FLOW-28): its address starts nothing
    trigger = wf.parse(await asyncio.to_thread(wf.live_text, c, row)).trigger
    if trigger.get("kind") not in ("webhook", "canary"):
        raise not_found("workflow")
    key = wf.sender_key(row, ctx.derive) or secret
    if not wf.signed_ok(trigger, key, body, request.headers):
        limited(here, *WRONG_ADDRESSES, "unsigned deliveries")
        raise ApiError(401, "unauthenticated", "the delivery's signature doesn't check")
    try:
        event = json.loads(body) if body else {}
    except ValueError:
        event = {"body": body.decode(errors="replace")}
    if not isinstance(event, dict):
        event = {"body": event}

    def take():
        with core_db.transaction(c):
            return wf.saw(c, row, event)

    run = await asyncio.to_thread(take)
    return {"run": run}
