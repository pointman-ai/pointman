"""Approvals on /v1 (approvals.py; thread 10562 [11205], [11215], [11217]): a node asks to run a command as a
person, the person approves it signed from one of their devices, and the node's calls on its card run as them for
two minutes. The node's routes take its own token; the person's, an app signed in as them."""

from __future__ import annotations

import asyncio
import json
import sqlite3

import httpx
from fastapi import APIRouter, Depends, Query, Request, Response

from .. import approvals, audit, board, node_binding, sessions
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, person, workspace
from .models import ApprovalAsk, ApprovalCallIn, ApprovalOut, ApprovalSigned, ApprovalsPage

router = APIRouter()


def out(c: sqlite3.Connection, a: dict) -> ApprovalOut:
    who = board.member(c, a["person_id"])
    return ApprovalOut(
        id=encode("approval", a["id"]), person=who["handle"] if who else "?", machine=a["machine"],
        asked_by=a["asked_by"], command=a["command"], summary=a["summary"], routes=a["routes"], limit=a["lim"],
        request_sha256=approvals.card_sha256(a), state=a["state"], created_at=iso(a["created_at"]),
        expires_at=iso(a["expires_at"]), approved_at=iso(a["approved_at"]), ends_at=iso(a["ends_at"]),
        decided_by_device=a["decided_by_device"],
        calls=[{**x, "at": iso(x["at"])} for x in a["calls"]])


def refused(e: approvals.Refused) -> ApiError:
    return ApiError(e.status, e.code, e.message)


# ---------------------------------------------------------------- a node's


def _node(c: sqlite3.Connection, p, machine: str) -> tuple[str, int]:
    """The node's machine, bound to its token, and that machine's workspace."""
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "this is a node's, with its node's token")
    machine = sessions.clean_machine(machine)
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    return machine, node_binding.workspace_of_machine(c, machine)


def _asked(c: sqlite3.Connection, p, machine: str, aid: str, *, lock: bool = False) -> dict:
    """One this node asked for: another node's, or another machine's, is no such approval to it."""
    a = approvals.get(c, decode("approval", aid), lock=lock)
    if a is None or a["machine"] != machine or a["asked_by"] != p.name:
        raise ApiError(404, "not_found", "no such approval")
    return a


@router.post("/node/approvals", response_model=ApprovalOut, status_code=201, include_in_schema=False)
def node_ask(body: ApprovalAsk, request: Request, p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """A command on this machine asking to act as a person (an owner; the machine's owner when `person` is left
    out): a card on each of their devices, and a push, for 10 minutes. Routes that make a device, a pairing or a
    token, and admin's, the node's, auth's and approvals' own, are refused here."""
    machine, ws = _node(c, p, body.machine)
    ctx = request.app.state.ctx
    try:
        with core_db.transaction(c):
            who = approvals.person_for(c, ws, machine, body.person)
            a = approvals.ask(c, workspace_id=ws, person_id=who, machine=machine, asked_by=p.name,
                              command=body.command, summary=body.summary,
                              routes=[r.model_dump() for r in body.routes], limit=body.limit)
            audit.by(c, p, "approval.asked", encode("approval", a["id"]),
                     {"machine": machine, "command": a["command"], "routes": a["routes"], "limit": a["lim"]}, ws)
    except approvals.Refused as e:
        raise refused(e) from None
    ctx.notifier.send_async(conn_factory=lambda: core_db.connect(ctx.db_path), title=f"{machine} asks to act as you",
                            body=a["summary"], member_id=a["person_id"],
                            data={"approval": encode("approval", a["id"]), "aps": {"category": "approval"}})
    return out(c, a)


@router.get("/node/approvals/{aid}", response_model=ApprovalOut, include_in_schema=False)
def node_approval(aid: str, machine: str = Query(min_length=1, max_length=64), p=Depends(caller),
                  c: sqlite3.Connection = Depends(conn)):
    """One this node asked for, as it is now (the node asks again while it's pending)."""
    machine, _ = _node(c, p, machine)
    with core_db.transaction(c):
        return out(c, approvals.current(c, _asked(c, p, machine, aid, lock=True)))


@router.post("/node/approvals/{aid}/done", status_code=204, include_in_schema=False)
def node_done(aid: str, machine: str = Query(min_length=1, max_length=64), p=Depends(caller),
              c: sqlite3.Connection = Depends(conn)):
    """The command finished: no more calls on it."""
    machine, _ = _node(c, p, machine)
    with core_db.transaction(c):
        approvals.done(c, _asked(c, p, machine, aid, lock=True))
    return Response(status_code=204)


@router.post("/node/approvals/{aid}/calls", include_in_schema=False)
async def node_call(aid: str, body: ApprovalCallIn, request: Request, p=Depends(caller)) -> dict:
    """A call as the person, while it's approved and live, on one of its card's routes and under its limit: core
    runs it on /v1 as them and answers `{status, body}`, and it goes on the card. Else 403: not_approved,
    not_on_card, limit_reached or expired."""
    db_path = request.app.state.ctx.db_path

    def own(fn):
        c = core_db.connect(db_path)
        try:
            return fn(c)
        finally:
            c.close()

    def start(c):
        machine, ws = _node(c, p, body.machine)
        with core_db.transaction(c):
            a = _asked(c, p, machine, aid, lock=True)
            token, index = approvals.start_call(c, a, body.method, body.path)
        return a["id"], ws, token, index

    try:
        n, ws, token, index = await asyncio.to_thread(own, start)
    except approvals.Refused as e:
        raise refused(e) from None
    headers = {"authorization": f"Bearer {token}"}
    content = None
    if body.body is not None:
        headers["content-type"], content = "application/json", json.dumps(body.body)
    async with httpx.AsyncClient(transport=httpx.ASGITransport(app=request.app), base_url="http://approval.internal",
                                 timeout=60) as inner:
        resp = await inner.request(body.method.upper(), body.path[len("/v1"):], headers=headers, content=content)
    try:
        answer = resp.json()
    except ValueError:
        answer = resp.text or None

    def end(c):
        with core_db.transaction(c):
            approvals.end_call(c, n, index, resp.status_code)
            audit.by(c, p, "approval.call", encode("approval", n),
                     {"method": body.method.upper(), "path": body.path, "status": resp.status_code}, ws)

    await asyncio.to_thread(own, end)
    return {"status": resp.status_code, "body": answer}


# ---------------------------------------------------------------- the person's


def _yours(c: sqlite3.Connection, w: Workspace, p, aid: str, *, lock: bool = False) -> dict:
    a = approvals.get(c, decode("approval", aid), lock=lock)
    if a is None or a["workspace_id"] != w.id or a["person_id"] != p.member_id:
        raise ApiError(404, "not_found", "no such approval")
    return a


@router.get("/workspaces/{ws}/approvals", response_model=ApprovalsPage, tags=["approvals"])
def list_approvals(state: str | None = Query(None, pattern="^(pending|approved|denied|expired|done)$"),
                   w: Workspace = Depends(workspace), p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Commands on machines asking to act as you, newest first (`state=pending`: those waiting on you)."""
    rows = c.execute("SELECT id FROM approvals WHERE workspace_id = ? AND person_id = ? ORDER BY id DESC LIMIT 100",
                     (w.id, p.member_id)).fetchall()
    with core_db.transaction(c):
        got = [approvals.current(c, approvals.get(c, r["id"], lock=True)) for r in rows]
    return ApprovalsPage(items=[out(c, a) for a in got if state is None or a["state"] == state])


@router.get("/workspaces/{ws}/approvals/{aid}", response_model=ApprovalOut, tags=["approvals"])
def get_approval(aid: str, w: Workspace = Depends(workspace), p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    with core_db.transaction(c):
        return out(c, approvals.current(c, _yours(c, w, p, aid, lock=True)))


@router.post("/workspaces/{ws}/approvals/{aid}/approve", response_model=ApprovalOut, tags=["approvals"])
def approve(aid: str, body: ApprovalSigned, w: Workspace = Depends(workspace), p=Depends(person),
            c: sqlite3.Connection = Depends(conn)):
    """Approve it, signed by one of your devices that's in: `signed.payload` is `{op: "approval", id,
    request_sha256, ws, machine, ts, nonce}`, its request_sha256 the card's. Then the node's calls on its routes run
    as you, up to its limit, for 2 minutes; audited with the device that signed."""
    try:
        with core_db.transaction(c):
            a = approvals.approve(c, _yours(c, w, p, aid, lock=True), p.member_id, body.signed, encode("workspace", w.id))
            audit.by(c, p, "approval.approved", aid, {"device": a["decided_by_device"], "machine": a["machine"],
                                                      "command": a["command"]}, w.id)
    except approvals.Refused as e:
        raise refused(e) from None
    return out(c, a)


@router.post("/workspaces/{ws}/approvals/{aid}/deny", response_model=ApprovalOut, tags=["approvals"])
def deny(aid: str, w: Workspace = Depends(workspace), p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Turn it down (no signature needed: it grants nothing)."""
    try:
        with core_db.transaction(c):
            a = approvals.deny(c, _yours(c, w, p, aid, lock=True))
            audit.by(c, p, "approval.denied", aid, {"machine": a["machine"], "command": a["command"]}, w.id)
    except approvals.Refused as e:
        raise refused(e) from None
    return out(c, a)
