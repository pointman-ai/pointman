"""Approvals on /v1 (approvals.py; thread 10562 [11205], [11215], [11217]): a node asks to run a command as a
person, the person approves it signed from one of their devices, and the node's calls on its card run as them for
two minutes. The node's routes take its own token; the person's, an app signed in as them. A setup card (kind
`setup`, a spawn's: AP4, thread 7431 [13370]) is core's own: no node sees it, and once it's approved core runs its
calls itself, then tells the spawn. So is an upgrade card (kind `upgrade`, a profile's release that asks for more:
AP6, MB-404, upgrades.py), whose plan ends by approving the version. A read card (kind `read`, MB-549) is a node's,
for `pm`'s view: GET routes only, as the person, for `lasts` seconds (12 h at most) or until the node's done."""

from __future__ import annotations

import asyncio
import ipaddress
import json
import sqlite3

import httpx
from fastapi import APIRouter, Depends, Query, Request, Response

from .. import approvals, audit, board, devices, node_binding, sessions, settings, spawning, upgrades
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
        calls=[{**x, "at": iso(x["at"])} for x in a["calls"]], kind=a.get("kind") or "command", lasts=a.get("lasts"),
        asker=a.get("asker"),
        setup=a.get("setup"),
        upgrade=a.get("upgrade"), plan=approvals.plan_out(a["plan"]) if a.get("kind") in approvals.CORE_KINDS else None)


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
    """One this node asked for: another node's, or another machine's, is no such approval to it (nor core's own)."""
    a = approvals.get(c, decode("approval", aid), lock=lock)
    if a is None or a["machine"] != machine or a["asked_by"] != p.name or a["kind"] not in approvals.NODE_KINDS:
        raise ApiError(404, "not_found", "no such approval")
    return a


@router.post("/node/approvals", response_model=ApprovalOut, status_code=201, include_in_schema=False)
def node_ask(body: ApprovalAsk, request: Request, p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """A command on this machine asking to act as a person (an owner; the machine's owner when `person` is left
    out): a card on each of their devices, and a push, for 10 minutes. Routes that make a device, a pairing or a
    token, and admin's, the node's, auth's and approvals' own, are refused here. `kind: "read"` asks to read as
    them, GET routes only and no `limit`, for `lasts` seconds once approved (12 h at most, and when left out)."""
    machine, ws = _node(c, p, body.machine)
    ctx = request.app.state.ctx
    try:
        with core_db.transaction(c):
            who = approvals.person_for(c, ws, machine, body.person)
            a = approvals.ask(c, workspace_id=ws, person_id=who, machine=machine, asked_by=p.name,
                              command=body.command, summary=body.summary,
                              routes=[r.model_dump() for r in body.routes], limit=body.limit, kind=body.kind,
                              lasts=body.lasts, asker=body.asker.model_dump() if body.asker else None)
            audit.by(c, p, "approval.asked", encode("approval", a["id"]),
                     {"machine": machine, "command": a["command"], "routes": a["routes"], "limit": a["lim"],
                      **({"kind": a["kind"], "lasts": a["lasts"], "asker": a["asker"]}
                         if a["kind"] == approvals.READ else {})}, ws)
    except approvals.Refused as e:
        raise refused(e) from None
    asks = "read as you" if a["kind"] == approvals.READ else "act as you"
    ctx.notifier.send_async(conn_factory=lambda: core_db.connect(ctx.db_path), title=f"{machine} asks to {asks}",
                            body=a["summary"], member_id=a["person_id"], category="approval",
                            data={"approval": encode("approval", a["id"])})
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
    not_on_card, limit_reached or expired. A read card's, a GET, has no limit and writes nothing: it isn't kept
    on the card or audited one by one."""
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
    status, answer = await _as_person(request.app, token, body.method, body.path, body.body)
    if index < 0:
        return {"status": status, "body": answer}

    def end(c):
        with core_db.transaction(c):
            approvals.end_call(c, n, index, status)
            audit.by(c, p, "approval.call", encode("approval", n),
                     {"method": body.method.upper(), "path": body.path, "status": status}, ws)

    await asyncio.to_thread(own, end)
    return {"status": status, "body": answer}


@router.post("/node/approvals/{aid}/approve", response_model=ApprovalOut, include_in_schema=False)
async def machine_approves(aid: str, body: ApprovalSigned, request: Request, p=Depends(caller)):
    """`sudo pointman approve` on a board made by `pointman up` (MB_LOCAL_BOARD; any other core: 404): the machine's
    owner approves a card for this machine at the machine itself, signed as a device signs one, by this node's own
    machine key that's in (root's: only sudo signs with it; MB-1107). A card this node asked for, or a spawn's setup
    card for this machine; the machine key's owner's. Then as POST /workspaces/{ws}/approvals/{aid}/approve, audited
    with `on_machine` and the key's fingerprint."""
    if not settings.on("LOCAL_BOARD"):
        raise ApiError(404, "not_found", "Not Found")
    try:
        loopback = ipaddress.ip_address(request.client.host).is_loopback if request.client else False
    except ValueError:
        loopback = False
    if not loopback:
        raise ApiError(403, "forbidden", "only from this machine")
    db_path = request.app.state.ctx.db_path

    def decide(c):
        machine = node_binding.machine_of(c, p.token_id) if node_binding.is_node(p) else None
        if machine is None:
            raise ApiError(403, "forbidden", "this is a node's, with its node's token")
        key = devices.machine_key(c, p.token_id, body.signed.device)
        if key is None or key["left_at"] is not None:
            raise ApiError(403, "forbidden", "signed.device: not this machine's own key that's in")
        with core_db.transaction(c):
            a = approvals.get(c, decode("approval", aid), lock=True)
            if a is None or a["machine"] != machine or a["person_id"] != key["member_id"] or not (
                    a["kind"] == "setup" or (a["kind"] in approvals.NODE_KINDS and a["asked_by"] == p.name)):
                raise ApiError(404, "not_found", "no such approval")
            a = approvals.approve(c, a, key["member_id"], body.signed, encode("workspace", a["workspace_id"]))
            audit.by(c, p, "approval.approved", aid, {"device": a["decided_by_device"], "machine": a["machine"],
                                                      "command": a["command"], "on_machine": True}, a["workspace_id"])
            if a["kind"] == "setup":
                spawning.setup_approved(c, a)
        return a

    try:
        a = await asyncio.to_thread(_own, db_path, decide)
    except approvals.Refused as e:
        raise refused(e) from None
    if a["kind"] == "setup":
        a = await run_setup(request.app, db_path, a, p)
    return await asyncio.to_thread(_own, db_path, lambda c: out(c, a))


async def _as_person(app, token: str, method: str, path: str, body) -> tuple[int, object]:
    """One call on /v1, in process, with the approval's token of its person's: its status and its answer."""
    headers = {"authorization": f"Bearer {token}"}
    content = None
    if body is not None:
        headers["content-type"], content = "application/json", json.dumps(body)
    async with httpx.AsyncClient(transport=httpx.ASGITransport(app=app), base_url="http://approval.internal",
                                 timeout=60) as inner:
        resp = await inner.request(method.upper(), path[len("/v1"):], headers=headers, content=content)
    try:
        return resp.status_code, resp.json()
    except ValueError:
        return resp.status_code, resp.text or None


def _own(db_path, fn):
    c = core_db.connect(db_path)
    try:
        return fn(c)
    finally:
        c.close()


def _why(answer) -> str:
    """What a refused call's answer says, in a line."""
    if isinstance(answer, dict):
        err = answer.get("error")
        said = err.get("message") if isinstance(err, dict) else answer.get("detail")
        if said:
            return " ".join(str(said).split())[:160]
    return " ".join(str(answer or "").split())[:160]


async def run_setup(app, db_path, a: dict, p) -> dict:
    """A setup or upgrade card just approved (approvals.py): its planned calls, one by one, as its person, each counted
    on the card as a node's are; the first that's refused stops them. Then it's done, and its spawn hears how it went
    (spawning.setup_ran), or its upgrade (upgrades.ran). The card as it is then."""
    failed = None
    for step in a["plan"]:
        def start(c, step=step):
            with core_db.transaction(c):
                return approvals.start_call(c, approvals.get(c, a["id"], lock=True), step["method"], step["path"])

        try:
            token, index = await asyncio.to_thread(_own, db_path, start)
            status, answer = await _as_person(app, token, step["method"], step["path"], step.get("body"))
        except approvals.Refused as e:
            failed = f"{step['method']} {step['path']}: {e.message}"
            break
        except Exception as e:  # noqa: BLE001 - a call that broke ends the spawn, rather than leaving it waiting
            failed = f"{step['method']} {step['path']}: {type(e).__name__}: {e}"
            break

        def end(c, index=index, status=status, step=step):
            with core_db.transaction(c):
                approvals.end_call(c, a["id"], index, status)
                audit.by(c, p, "approval.call", encode("approval", a["id"]),
                         {"method": step["method"], "path": step["path"], "status": status}, a["workspace_id"])

        await asyncio.to_thread(_own, db_path, end)
        if status >= 400:
            failed = f"{step['method']} {step['path']} answered {status}: {_why(answer)}"
            break

    def finish(c):
        with core_db.transaction(c):
            got = approvals.done(c, approvals.get(c, a["id"], lock=True))
            (upgrades.ran if got["kind"] == "upgrade" else spawning.setup_ran)(c, got, failed)
            return got

    return await asyncio.to_thread(_own, db_path, finish)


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
async def approve(aid: str, body: ApprovalSigned, request: Request, w: Workspace = Depends(workspace),
                  p=Depends(person)):
    """Approve it, signed by one of your devices that's in: `signed.payload` is `{op: "approval", id,
    request_sha256, ws, machine, ts, nonce}`, its request_sha256 the card's. Then the node's calls on its routes run
    as you, up to its limit, for 2 minutes; audited with the device that signed. A setup or upgrade card's calls
    core runs at once, before it answers (`calls` has each one's status), and its spawn goes on (or its version is
    served)."""
    db_path = request.app.state.ctx.db_path

    def decide(c):
        with core_db.transaction(c):
            a = approvals.approve(c, _yours(c, w, p, aid, lock=True), p.member_id, body.signed, encode("workspace", w.id))
            audit.by(c, p, "approval.approved", aid, {"device": a["decided_by_device"], "machine": a["machine"],
                                                      "command": a["command"]}, w.id)
            if a["kind"] == "setup":
                spawning.setup_approved(c, a)       # another owner's card for the same spawn closes
            elif a["kind"] == "upgrade":
                upgrades.approved(c, a)             # or for the same upgrade
        return a

    try:
        a = await asyncio.to_thread(_own, db_path, decide)
    except approvals.Refused as e:
        raise refused(e) from None
    if a["kind"] in approvals.CORE_KINDS:
        a = await run_setup(request.app, db_path, a, p)
    return await asyncio.to_thread(_own, db_path, lambda c: out(c, a))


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
