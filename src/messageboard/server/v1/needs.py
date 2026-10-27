"""Needs you records over /v1 (needs.py, docs/dev/needs-you.md; MB-413): a node reports its whole set, a person reads
theirs and marks a done one seen, or dismisses one whatever its state. A change is a needs_you.changed for the
people it's for."""

from __future__ import annotations

import json
import sqlite3
from urllib.parse import parse_qs, urlsplit

from fastapi import APIRouter, Depends, Response

from .. import alerts, audit, decisions, needs, node_binding, waking
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, encode, iso, person, workspace
from .models import NeedRecordOut, NeedSeen, NeedsReport

router = APIRouter()


def a_node(p=Depends(caller)):
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "a node reports its records, with its node's token")
    return p


def refused(e: needs.Refused) -> ApiError:
    return ApiError(e.status, "invalid_request" if e.status == 400 else "conflict", e.message)


def about(r: dict, action: dict | None) -> dict:
    """What a record is about, so the apps can open it (MB-611, refposts in thread 2141 [18755]): the node or the
    agent its source is (`node:<name>`, `agent:<handle>`), the agent a node's session record names
    (`<machine>/sessions/<handle>/…`), and the thread and post its button opens. Nothing is read off an id's first
    segment, so a new family of records never shows a node that isn't one (loupe, [18771])."""
    source, parts = r.get("source") or "", r["id"].split("/")
    agent = node = thread = post = None
    if source.startswith("node:"):
        node = source[5:] or None
        agent = parts[2] if len(parts) > 2 and parts[1] == "sessions" else None
    elif source.startswith("agent:"):
        agent = source[6:] or None
    url = urlsplit(str((action or {}).get("open") or ""))
    if url.scheme == "pointman" and url.netloc == "thread" and url.path.strip("/").isdigit():
        thread = encode("thread", int(url.path.strip("/")))
        at = parse_qs(url.query).get("post", [""])[0]
        post = encode("post", int(at)) if at.isdigit() and len(at) <= 18 else None
    return {"agent": agent, "node": node, "thread": thread, "post": post}


def workflow_of(r: dict) -> str | None:
    """The workflow a record of workflows' is from, by name: `workflows/<name>`, `…/draft`, `…/<run>…` (MB-657)."""
    parts = r["id"].split("/")
    return parts[1] if (r.get("source") or "") == "workflows" and len(parts) > 1 and parts[0] == "workflows" else None


def record_out(r: dict, flows: dict[str, int] | None = None) -> NeedRecordOut:
    """A record as /v1 sends it; `flows`: the workspace's workflows by name, for the one it's from (records_out)."""
    action = json.loads(r["action"]) if r["action"] else None
    flow = (flows or {}).get(workflow_of(r) or "")
    return NeedRecordOut(id=r["id"], state=r["state"], kind=r["kind"], app=r["app"], title=r["title"], msg=r["msg"],
                         progress=r["progress"], action=action, version=r["version"], alert=alerts.record(r["state"]),
                         updated_at=iso(r["updated_at"]), workflow=f"flow_{flow}" if flow else None,
                         **about(r, action))


def records_out(c, workspace_id: int, rows: list[dict]) -> list[NeedRecordOut]:
    """Records as /v1 sends them, each with the workflow it's from: one statement for them all, however many."""
    names = sorted({n for r in rows if (n := workflow_of(r))})
    flows = {x["name"]: x["id"] for x in c.execute(
        f"SELECT id, name FROM workflows WHERE workspace_id = ? AND name IN ({','.join('?' * len(names))})",
        (workspace_id, *names))} if names else {}
    return [record_out(r, flows) for r in rows]


@router.put("/node/needs", include_in_schema=False)
def node_needs(body: NeedsReport, p=Depends(a_node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """This node's whole set of records, every id under its machine (`<machine>/…`): what it sends is kept, what it
    leaves out is gone. `refused`: the records that weren't right, each with why; the rest are kept. A set that
    isn't newer than the last, by (`incarnation`, `rev`), is ignored (`stale`, with `newer`: the last one's)."""
    machine = node_binding.machine_of(c, p.token_id)
    if not machine:
        raise ApiError(403, "forbidden", "this node's token speaks for no machine yet")
    if machine in needs.RESERVED:
        raise ApiError(403, "forbidden", f"a machine named {machine} can't report records: {machine}/ isn't a machine's")
    ws = audit.workspace_of(c, p.member_id)
    try:
        with core_db.transaction(c):
            if (newer := needs.take_rev(c, ws, machine, body.incarnation, body.rev)) is not None:
                return {"refused": [], "stale": True, "newer": newer}
            records = needs.fill_for(c, ws, machine, body.records)
            folders = f"{machine}/{waking.FOLDERS}"
            held = "SELECT 1 FROM needs_records WHERE workspace_id = ? AND id = ?"
            out = c.execute(held, (ws, folders)).fetchone()
            touched, refused_ = needs.replace_set(c, ws, machine, records, f"node:{machine}")
            if out and not c.execute(held, (ws, folders)).fetchone():
                waking.folders_answer(c, machine)     # its agents' folders answer: what they gave back wakes them
            if touched:
                decisions.refresh(c, sorted(touched))
    except needs.Refused as e:
        raise refused(e) from None
    return {"refused": refused_, "stale": False}


@router.get("/workspaces/{ws}/needs-you/records", response_model=list[NeedRecordOut], tags=["attention"])
def my_records(w: Workspace = Depends(workspace), p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Records waiting on you, newest first: blocked and error ones, and done ones you haven't seen since they
    changed (docs/dev/needs-you.md). A change is a needs_you.changed."""
    return records_out(c, w.id, needs.for_member(c, p.member_id, w.id))


@router.post("/workspaces/{ws}/needs-you/records/{rid:path}/seen", status_code=204, tags=["attention"])
def record_seen(rid: str, body: NeedSeen, w: Workspace = Depends(workspace), p=Depends(person),
                c: sqlite3.Connection = Depends(conn)):
    """You've seen this version of a record: a done one leaves your Needs you until it changes."""
    try:
        if not needs.mark_seen(c, p.member_id, w.id, rid, body.version):
            raise ApiError(404, "not_found", "no such record of yours")
    except needs.Refused as e:
        raise refused(e) from None
    decisions.refresh(c, [p.member_id])          # needs_you.changed for their other apps, at once
    return Response(status_code=204)


@router.post("/workspaces/{ws}/needs-you/records/{rid:path}/dismiss", status_code=204, tags=["attention"])
def record_dismiss(rid: str, body: NeedSeen, w: Workspace = Depends(workspace), p=Depends(person),
                   c: sqlite3.Connection = Depends(conn)):
    """Take a record off your Needs you without acting, whatever its state (blocked, error or done; MB-616): it's
    hidden from you until it changes past this version."""
    try:
        if not needs.dismiss(c, p.member_id, w.id, rid, body.version):
            raise ApiError(404, "not_found", "no such record of yours")
    except needs.Refused as e:
        raise refused(e) from None
    decisions.refresh(c, [p.member_id])          # needs_you.changed for their other apps, at once
    return Response(status_code=204)
