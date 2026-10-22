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
from .common import ApiError, Workspace, conn, iso, not_found, workspace
from .conversations import actor
from .models import WorkflowEventOut, WorkflowFileIn, WorkflowFileOut, WorkflowOut, WorkflowRunOut, WorkflowSaved, \
    WorkflowSecret, WorkflowTestIn

router = APIRouter()


class _DryRun(Exception):
    def __init__(self, out: dict):
        super().__init__("dry run")
        self.out = out


def named(c: sqlite3.Connection, w: Workspace, name: str):
    row = wf.get(c, w.id, name) if wf.NAME.fullmatch(name) else None
    if row is None:
        raise not_found("workflow")
    return row


def person_only(p, why: str) -> None:
    if p.kind == "agent":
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
                       updated_at=iso(row["updated_at"]), last_run=last["state"] if last else None,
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
def get_workflow_file(name: str, response: Response, w: Workspace = Depends(workspace), p=Depends(actor),
                      c: sqlite3.Connection = Depends(conn)):
    """A workflow's file as it is now. Send `revision` back as If-Match with your edit."""
    row = named(c, w, name)
    response.headers["ETag"] = str(row["revision"])
    return WorkflowFileOut(name=row["name"], revision=row["revision"], text=row["text"], on=row["enabled"])


@router.put("/workspaces/{ws}/workflows/{name}/toml", response_model=WorkflowSaved, tags=["workflows"])
def put_workflow_file(name: str, body: WorkflowFileIn, response: Response, if_match: str | None = Header(None),
                      dry_run: Annotated[bool, Query(description="check it: the same answer, nothing saved")] = False,
                      w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Save a workflow's file (making it, if the name is new), checked whole: a 422 lists every problem with where it
    is. With If-Match (the revision you read), refused (409) when it's changed since. `on = true` switches it on only
    from a person, and it then runs as them; an agent's save is a draft (`draft: true`), off until a person saves it
    on."""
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
            out = wf.save(c, w.id, name, body.text, member_id=p.member_id, person=p.kind != "agent",
                          revision=int(tag) if tag else None)
            if dry_run:
                raise _DryRun(out)
    except _DryRun as d:
        return WorkflowSaved(name=name, revision=d.out["revision"], on=d.out["on"], draft=d.out["draft"], saved=False)
    except wf.Problems as e:
        raise ApiError(422, "invalid_request", str(e)[:2000], more={"problems": e.problems}) from None
    except wf.Stale as e:
        raise ApiError(409, "conflict", str(e), {"ETag": str(e.revision)}, more={"revision": e.revision}) from None
    response.headers["ETag"] = str(out["revision"])
    return WorkflowSaved(name=name, revision=out["revision"], on=out["on"], draft=out["draft"], saved=True)


@router.delete("/workspaces/{ws}/workflows/{name}", status_code=204, tags=["workflows"])
def delete_workflow(name: str, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn)):
    """Delete a workflow, its revisions, what its trigger saw and its runs. A person's to do."""
    person_only(p, "a person deletes a workflow; an agent can save it off")
    named(c, w, name)
    with core_db.transaction(c):
        wf.remove(c, w.id, name)
    return Response(status_code=204)


@router.post("/workspaces/{ws}/workflows/{name}/secret", response_model=WorkflowSecret, tags=["workflows"])
def new_workflow_secret(name: str, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
                        c: sqlite3.Connection = Depends(conn)):
    """A new secret for a webhook or canary workflow, shown this once, and the address deliveries go to. The old one
    stops working. A person's to do."""
    person_only(p, "a person makes a workflow's secret: it's shown once")
    row = named(c, w, name)
    kind = (wf.parse(row["text"]).trigger.get("kind"))
    if kind not in ("webhook", "canary"):
        raise ApiError(409, "conflict", f"a {kind} trigger has no webhook to sign")
    with core_db.transaction(c):
        secret = wf.new_secret(c, row, request.app.state.ctx.derive)
    base = str(request.base_url).rstrip("/")
    return WorkflowSecret(secret=secret, url=f"{base}/v1/hooks/w/{row['id']}/{secret}")


@router.post("/workspaces/{ws}/workflows/{name}/test", tags=["workflows"])
def test_workflow(name: str, body: WorkflowTestIn, w: Workspace = Depends(workspace), p=Depends(actor),
                  c: sqlite3.Connection = Depends(conn)) -> dict:
    """A dry run: what each step would do with `event` (else the last event its trigger saw, else a sample), doing
    none of it. `text` tests an unsaved file instead of the saved one."""
    from .. import workflow_runs

    row = named(c, w, name) if body.text is None else None
    try:
        flow = wf.parse(body.text if body.text is not None else row["text"])
    except wf.Problems as e:
        raise ApiError(422, "invalid_request", str(e)[:2000], more={"problems": e.problems}) from None
    event = body.event
    if event is None and row is not None:
        last = c.execute("SELECT event FROM workflow_events WHERE workflow_id = ? ORDER BY id DESC LIMIT 1",
                         (row["id"],)).fetchone()
        event = core_db.loads(last[0], None) if last else None
    if event is None:
        event = workflow_runs.SAMPLES.get(flow.trigger.get("kind"), {"at": iso(core_db.now())})
    return {"event": event, "steps": workflow_runs.dry_run(flow, event)}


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
    that isn't there and a secret that's wrong."""
    import asyncio

    body = await request.body()
    if len(body) > wf.MAX_EVENT:
        raise ApiError(413, "too_large", f"a webhook's body is at most {wf.MAX_EVENT // 1024} KB")
    ctx = request.app.state.ctx
    row = await asyncio.to_thread(lambda: c.execute("SELECT * FROM workflows WHERE id = ?", (wid,)).fetchone())
    if row is None or not wf.secret_ok(row, secret, ctx.derive):
        raise not_found("workflow")
    trigger = wf.parse(row["text"]).trigger
    if trigger.get("kind") not in ("webhook", "canary"):
        raise not_found("workflow")
    if not wf.signed_ok(trigger, secret, body, request.headers):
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
