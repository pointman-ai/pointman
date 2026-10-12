"""Questions and terminals on /v1 (terminals.py, docs/dev/terminals.md; MB-259): a node sends what a
resident agent's pane is blocked on, and says when it's gone; an owner answers it with a tap, or opens a
terminal on a machine (an agent's session, or a shell). Owners only, through a device's own app (a token
paired from a device, pairing.py): other people, other tokens, agents and nodes are refused with 403. A
node must be bound to the machine it speaks for and be the workspace's. A terminal's frames go on the
stream (stream.py), never here."""

from __future__ import annotations

import json
import time
import sqlite3

from fastapi import APIRouter, Depends, Request, Response

from .. import audit, devices, node_binding, pairing, panes, sessions, terminals
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, not_found, person, workspace
from .jobs import job_out
from .panes import device_out as pane_device
from .models import (DeviceApproval, DeviceOut, DeviceSettings, JobOut, NewDevice, NewQuestion, NewTerminal, PaneDevice,
                     QuestionAnswer, QuestionMade, QuestionOption, QuestionOut, QuestionPatch, Signed, TerminalOut)

router = APIRouter()


def node(p=Depends(caller)):
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "a node sends its sessions' questions, with its node's token")
    return p


def owner(c: sqlite3.Connection, w: Workspace, p, what: str = "answer sessions' questions and open terminals") -> None:
    if p.token_kind != "app" or w.role != "owner":
        raise ApiError(403, "forbidden", f"only the workspace's owners {what}, through an app")
    if not pairing.is_device(c, p.token_id):
        # a token made over the API (the admin token in a Mac's agent.toml, which agents there can read)
        # isn't a device's (security review 2026-10-07, B2)
        raise ApiError(403, "forbidden", f"only an app paired as a device can {what}: pair this one from a device "
                                         "that is (Settings › Apps), or mark it with `pointman core token device <name>` "
                                         "where core runs")


def refused(e: terminals.Refused) -> ApiError:
    return ApiError(e.status, e.code, e.message)


def checked(c: sqlite3.Connection, p, signed: Signed | None, expected: dict) -> str | None:
    """A signed request's device (its fingerprint), once core has checked the signature and that it says
    what's asked; None for an unsigned one (the node decides, with require_signed)."""
    if signed is None:
        return None
    try:
        return devices.check(c, p.member_id, signed, expected)
    except devices.Refused as e:
        raise ApiError(e.status, "invalid_request", e.message) from None


def speaks_for(c: sqlite3.Connection, p, machine: str) -> None:
    """The node's token speaks for this machine, strictly here whatever MB_NODE_BINDING says: bound to it
    (the first time, now), never another (security review 2026-10-07, B4)."""
    try:
        node_binding.check(c, p, machine)
    except node_binding.Mismatch as e:
        raise ApiError(403, "forbidden", str(e)) from None
    if node_binding.machine_of(c, p.token_id) != machine:
        raise ApiError(403, "forbidden", f"this node's token speaks for {node_binding.machine_of(c, p.token_id)}, "
                                         f"not {machine}")


def question_out(r, answered_by: str | None) -> QuestionOut:
    return QuestionOut(id=encode("question", r["id"]), text=r["text"], kind=r["kind"],
                       options=[QuestionOption(**o) for o in core_db.loads(r["options"], [])], state=r["state"],
                       answered_by=answered_by, answer=r["answer"], answered_at=iso(r["answered_at"]),
                       machine=r["machine"], pane=r["pane"])


def questions_out(c: sqlite3.Connection, message_ids: list[int]) -> dict[int, QuestionOut]:
    """The questions these posts are cards of, by post: one query, however many."""
    if not message_ids:
        return {}
    rows = c.execute(f"""SELECT q.*, m.handle AS by_handle FROM questions q LEFT JOIN members m ON m.id = q.answered_by
                         WHERE q.message_id IN ({','.join('?' * len(message_ids))})""", message_ids).fetchall()
    return {r["message_id"]: question_out(r, r["by_handle"]) for r in rows}


def question_row(c: sqlite3.Connection, workspace_id: int, question: str):
    row = c.execute("SELECT * FROM questions WHERE id = ? AND workspace_id = ?",
                    (decode("question", question), workspace_id)).fetchone()
    if row is None:
        raise not_found("question")
    return row


def one(c: sqlite3.Connection, qid: int) -> QuestionOut:
    r = c.execute("SELECT * FROM questions WHERE id = ?", (qid,)).fetchone()
    return questions_out(c, [r["message_id"]])[r["message_id"]]


@router.post("/node/questions", response_model=QuestionMade, include_in_schema=False)
def ask_question(body: NewQuestion, request: Request, p=Depends(node), c: sqlite3.Connection = Depends(conn)):
    """A resident agent's pane is blocked on this: a card by the agent, for an owner to answer, in the
    thread of its running run (else its latest: the session is the agent's, in no thread of its own).
    The same question again from the same pane is the card already there."""
    machine = sessions.clean_machine(body.machine or request.headers.get("x-mb-machine")
                                     or node_binding.machine_of(c, p.token_id))
    if not machine:
        raise ApiError(400, "invalid_request", "machine: which machine the session is on")
    speaks_for(c, p, machine)
    if not terminals.PANE.fullmatch(body.pane):
        raise ApiError(400, "invalid_request", "pane: herdr's pane id (letters, digits, : . _ -)")
    ws = audit.workspace_of(c, p.member_id)
    agent = terminals.agent_in(c, ws, body.handle)
    if agent is None:
        raise not_found("agent")
    if not terminals.on_machine(c, agent, machine):
        raise ApiError(403, "forbidden", f"@{agent['handle']} doesn't run on {machine}")
    root = terminals.run_thread(c, ws, agent)
    if root is None:
        raise ApiError(404, "not_found", f"@{agent['handle']} has had no run here, so no thread to ask in")
    try:
        options = terminals.clean_options([o.model_dump() for o in body.options])
        qid, new = terminals.ask(c, workspace_id=ws, machine=machine, agent=agent, root=root, pane=body.pane,
                                 kind=body.kind, text=terminals.clean_text(body.text), options=options)
    except terminals.Refused as e:
        raise refused(e) from None
    q = c.execute("SELECT * FROM questions WHERE id = ?", (qid,)).fetchone()
    if new:
        # the words stay in the thread: a push goes through Apple, so it only says who's waiting
        ctx = request.app.state.ctx
        title = f"@{agent['handle']} " + ("needs your permission" if body.kind == "permission" else "has a question")
        for member_id in terminals.owners(c, ws):
            ctx.notifier.send_async(conn_factory=lambda: core_db.connect(ctx.db_path), title=title,
                                    body="Open the thread to answer", member_id=member_id,
                                    data={"thread_id": root["id"], "message_id": q["message_id"]})
    return QuestionMade(id=encode("question", qid), post=encode("post", q["message_id"]), state=q["state"])


@router.patch("/node/questions/{question}", response_model=QuestionMade, include_in_schema=False)
def question_gone(question: str, body: QuestionPatch, p=Depends(node), c: sqlite3.Connection = Depends(conn)):
    """The pane isn't blocked any more: an open question is gone (an answered one stays answered)."""
    q = question_row(c, audit.workspace_of(c, p.member_id), question)
    speaks_for(c, p, q["machine"])
    terminals.gone(c, q)
    q = c.execute("SELECT * FROM questions WHERE id = ?", (q["id"],)).fetchone()
    return QuestionMade(id=encode("question", q["id"]), post=encode("post", q["message_id"]), state=q["state"])


@router.get("/workspaces/{ws}/questions/{question}", response_model=QuestionOut, tags=["terminals"])
def get_question(question: str, w: Workspace = Depends(workspace), p=Depends(caller),
                 c: sqlite3.Connection = Depends(conn)):
    """A question card as it is now (the same as its post's `question`)."""
    q = question_row(c, w.id, question)
    if not c.execute("""SELECT 1 FROM channels WHERE id = ? AND (kind = 'channel'
                        OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))""",
                     (q["channel_id"], p.member_id)).fetchone():
        raise not_found("question")
    return one(c, q["id"])


@router.post("/workspaces/{ws}/questions/{question}/answer", response_model=QuestionOut, tags=["terminals"])
def answer_question(question: str, body: QuestionAnswer, request: Request, w: Workspace = Depends(workspace),
                    p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """Answer what an agent's session is waiting on: its node types the key into the pane. Owners only;
    audited (who, where, which key). 409 once it isn't open, or while the machine's node isn't there to
    type it."""
    owner(c, w, p)
    q = question_row(c, w.id, question)
    if q["state"] != "open":
        raise ApiError(409, "conflict", "that question isn't open any more")
    if not request.app.state.ctx.streams.takes(q["machine"], terminals.ANSWER_KIND, w.id):
        raise ApiError(409, "conflict", f"{q['machine']}'s node isn't on the stream to type the answer: try again "
                                        "when it's back")
    device = checked(c, p, body.signed, {"op": terminals.ANSWER_KIND, "ws": encode("workspace", w.id),
                                         "machine": q["machine"], "question": encode("question", q["id"]),
                                         "pane": q["pane"], "key": body.key})
    try:
        terminals.answer(c, q, body.key, p, w.id, body.signed.model_dump() if body.signed else None, device)
    except terminals.Refused as e:
        raise refused(e) from None
    return one(c, q["id"])


@router.post("/workspaces/{ws}/terminals", response_model=TerminalOut, status_code=201, tags=["terminals"])
def open_terminal(body: NewTerminal, request: Request, w: Workspace = Depends(workspace), p=Depends(caller),
                  c: sqlite3.Connection = Depends(conn)):
    """Open a terminal on a machine: an agent's session (read-only until the app sends `keys on`) or a
    shell. Its frames then go on the stream with the id this answers (docs/dev/terminals.md). Owners only,
    after Face ID or Touch ID in the app; audited, never its content. 409 when the machine's node isn't on
    the stream with terminals switched on."""
    owner(c, w, p)
    streams = request.app.state.ctx.streams
    machine = sessions.clean_machine(body.machine)
    if not machine or not streams.takes(machine, terminals.OPEN_KIND, w.id):
        raise ApiError(409, "conflict", f"{machine}'s node isn't on the stream with terminals switched on "
                                        "(node-allow.toml's `terminals`)")
    if not terminals.sealed_key_ok(body.sealed_key):
        raise ApiError(400, "invalid_request", "sealed_key: a 32-byte key sealed to the machine's key (vault v1)")
    handle = folder = None
    if body.kind == "session":
        agent = terminals.agent_in(c, w.id, body.handle or "")
        if agent is None:
            raise not_found("agent")
        if not terminals.on_machine(c, agent, machine):
            raise ApiError(400, "invalid_request", f"@{agent['handle']} doesn't run on {machine}")
        handle = agent["handle"]
    else:
        folder = (body.folder or "").strip() or None
        if folder and ("\x00" in folder or "\n" in folder):
            raise ApiError(400, "invalid_request", "folder")
    if body.signed is not None and body.open_id is None:
        raise ApiError(400, "invalid_request", "open_id: a signed open names one")
    expected = {"op": terminals.OPEN_KIND, "ws": encode("workspace", w.id), "machine": machine, "kind": body.kind,
                "handle": handle, "folder": folder, "open_id": body.open_id,
                "sealed_key_sha256": devices.sealed_key_sha256(body.sealed_key)}
    driver = until = None
    if body.driver is not None:                   # an agent let type in it (docs/dev/agent-terminals.md)
        if body.kind != "shell":
            raise ApiError(400, "invalid_request", "driver: only a shell has an agent typing in it")
        agent = terminals.agent_in(c, w.id, body.driver)
        if agent is None:
            raise not_found("agent")
        driver, until = agent["handle"], body.driver_until or int(time.time()) + terminals.DRIVER_SECONDS
        if not time.time() < until <= time.time() + terminals.MAX_SECONDS:
            raise ApiError(400, "invalid_request", "driver_until: unix seconds, within the next 8 hours")
        if body.signed is not None:               # the node takes a driver only from a signature (or a sealed control)
            expected |= {"driver": driver, "driver_until": until, "driver_mode": body.driver_mode}
    device = checked(c, p, body.signed, expected)
    try:
        tid, rid, at = terminals.open_terminal(c, p=p, workspace_id=w.id, machine=machine, kind=body.kind,
                                               handle=handle, folder=folder, cols=body.cols,
                                               rows=body.rows, sealed_key=body.sealed_key, open_id=body.open_id,
                                               signed=body.signed.model_dump() if body.signed else None,
                                               device=device, driver=driver, driver_until=until,
                                               driver_mode=body.driver_mode if driver else None,
                                               pane_ref=body.pane_ref)
    except terminals.Refused as e:
        raise refused(e) from None
    streams.terminals.add(tid, p.member_id, p.token_id, machine, rid, signed=device is not None)
    return TerminalOut(id=encode("terminal", tid), machine=machine, kind=body.kind, handle=handle,
                       folder=folder, opened_at=iso(at))


# ---------------------------------------------------------------- device keys (devices.py, MB-272)


def device_out(d: dict, token_id: int | None) -> DeviceOut:
    return DeviceOut(id=encode("device", d["id"]), name=d["name"], key=d["public_key"], fingerprint=d["fingerprint"],
                     created_at=iso(d["created_at"]), current=d["token_id"] == token_id, shares=d["share_panes"])


def a_device(c: sqlite3.Connection, p) -> None:
    if not pairing.is_device(c, p.token_id):
        raise ApiError(403, "forbidden", "only an app paired as a device registers or removes device keys")


@router.post("/me/devices", response_model=DeviceOut, tags=["you"])
def add_device(body: NewDevice, response: Response, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """This app's own key, made in its Secure Enclave (only its public half comes here): a node trusts it
    once it's pinned on that machine by its fingerprint. The same key again is the same device. A device's
    app only; audited."""
    a_device(c, p)
    try:
        with core_db.transaction(c):
            d, new = devices.add(c, p.member_id, p.token_id, " ".join(body.name.split()), body.key, body.kind)
            if new:
                audit.by(c, p, "device.added", encode("device", d["id"]), {"name": d["name"], "fingerprint": d["fingerprint"]})
    except devices.Refused as e:
        raise ApiError(e.status, "invalid_request" if e.status == 400 else "conflict", e.message) from None
    response.status_code = 201 if new else 200
    return device_out(d, p.token_id)


@router.get("/me/devices", response_model=list[DeviceOut], tags=["you"])
def list_devices(p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Your devices' keys, oldest first."""
    return [device_out(d, p.token_id) for d in devices.of(c, [p.member_id])]


@router.delete("/me/devices/{device}", status_code=204, tags=["you"])
def remove_device(device: str, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Forget one of your devices' keys here. Nodes that pinned it keep it until it's unpinned there
    (`pointman devices remove`). A device's app only; audited."""
    a_device(c, p)
    with core_db.transaction(c):
        row = c.execute("DELETE FROM devices WHERE id = ? AND member_id = ? RETURNING name, fingerprint",
                        (decode("device", device), p.member_id)).fetchone()
        if row is None:
            raise not_found("device")
        audit.by(c, p, "device.removed", device, {"name": row["name"], "fingerprint": row["fingerprint"]})
    return Response(status_code=204)


@router.put("/me/devices/{device}", response_model=PaneDevice, tags=["you"])
def set_device(device: str, body: DeviceSettings, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """One of your devices' settings: `share_panes` (James, thread 7235). Each device keeps its own panes
    unless you share them: on, it moves onto the layout your devices that share use (its own becomes it when
    there's none yet); off, it gets a copy of that as its own. Its apps get `layout.updated`. Yours only;
    audited."""
    with core_db.transaction(c):
        d, changed = panes.share(c, p.member_id, decode("device", device), body.share_panes)
        if d is None:
            raise not_found("device")
        if changed:
            audit.by(c, p, "device.share_panes", device, {"name": d["name"], "shares": d["share_panes"]})
    return pane_device(d)


@router.get("/node/devices", include_in_schema=False)
def node_devices(p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """The workspace owners' device keys, for `pointman devices add <fingerprint>` to pin the one
    the person names on the machine. Core can't pin one: the person types its fingerprint there."""
    ws = audit.workspace_of(c, p.member_id)
    return {"ws": encode("workspace", ws),
            "devices": [{"fingerprint": d["fingerprint"], "key": d["public_key"], "name": d["name"],
                         "handle": d["handle"]} for d in devices.of(c, terminals.owners(c, ws))]}


# ---------------------------------------------------------------- a trusted device approves another (D2)


def machine_here(c: sqlite3.Connection, w: Workspace, machine: str) -> str:
    """A machine of this workspace's, by name: one whose node speaks for it or sent its key."""
    m = sessions.clean_machine(machine)
    if not m or node_binding.workspace_of_machine(c, m) != w.id or not c.execute(
            "SELECT 1 FROM node_machines WHERE machine = ? UNION ALL SELECT 1 FROM machine_keys WHERE machine = ?",
            (m, m)).fetchone():
        raise not_found("machine")
    return m


def device_job(c: sqlite3.Connection, request: Request, w: Workspace, p, machine: str, kind: str, signed: Signed,
               fingerprint) -> JobOut:
    """Send a machine's node a device approval, signed by one of the person's devices it trusts, unchanged.
    Core reads only what routes it (op, ws, machine, device) and checks the signature, so a mistake shows
    at once: the node's checks are the ones that count (docs/dev/terminals-signing.md, D1–D2)."""
    owner(c, w, p, "trust devices on machines")
    machine = machine_here(c, w, machine)
    if not isinstance(fingerprint, str) or not devices.FINGERPRINT.fullmatch(fingerprint):
        raise ApiError(400, "invalid_request", "device: the fingerprint of the device to trust or stop trusting "
                                               "there, as Settings › This device shows it (XXXX-XXXX-XXXX-XXXX)")
    whose = {r[0] for r in c.execute("SELECT member_id FROM devices WHERE fingerprint = ?", (fingerprint,))}
    if whose and p.member_id not in whose:
        raise ApiError(403, "forbidden", "that's someone else's device: only its own person trusts it on a machine, "
                                         "or stops trusting it")
    if kind == devices.ALLOW_KIND and not whose:
        # its node takes the key from core's list by this fingerprint (GET /v1/node/devices)
        raise ApiError(400, "invalid_request", "device: not one of your devices (its app registers it, "
                                               "POST /v1/me/devices)")
    signer = checked(c, p, signed, {"op": kind, "ws": encode("workspace", w.id), "machine": machine,
                                    "device": fingerprint})
    if not request.app.state.ctx.streams.takes(machine, kind, w.id):
        raise ApiError(409, "conflict", f"{machine}'s node isn't on the stream taking device approvals: try again when "
                                        f"it's back, or run `pointman devices add {fingerprint}` on {machine}")
    with core_db.transaction(c):
        rid = terminals.queue(c, kind, {"signed": signed.model_dump()}, machine, p, w.id)
        audit.by(c, p, f"{kind}_asked", fingerprint, {"machine": machine, "by": signer, "job": encode("job", rid)},
                 w.id)
    return job_out(c.execute("SELECT * FROM requests WHERE id = ?", (rid,)).fetchone())


@router.post("/workspaces/{ws}/machines/{machine}/devices", response_model=JobOut, status_code=202, tags=["terminals"])
def trust_device(machine: str, body: DeviceApproval, request: Request, w: Workspace = Depends(workspace),
                 p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """Trust one of your devices on a machine, from a device that machine trusts already: `signed` is
    `device.allow` with the new device's fingerprint, signed behind Face ID or Touch ID. The machine's
    node checks the signature, fetches the key by that fingerprint and pins it. The answer is the job:
    follow it as any job (GET …/jobs/{job}, `job.updated` events); its result says what the node did.
    Owners only, through a device's app; audited. 409 while the machine's node isn't on the stream taking
    device approvals (a signature is good for a minute, so it can't wait)."""
    try:
        fingerprint = json.loads(body.signed.payload).get("device")
    except (ValueError, AttributeError):
        fingerprint = None
    return device_job(c, request, w, p, machine, devices.ALLOW_KIND, body.signed, fingerprint)


@router.delete("/workspaces/{ws}/machines/{machine}/devices/{fingerprint}", response_model=JobOut, status_code=202,
               tags=["terminals"])
def untrust_device(machine: str, fingerprint: str, body: DeviceApproval, request: Request,
                   w: Workspace = Depends(workspace), p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """Stop trusting a device on a machine (a lost phone, say), from one it trusts: `signed` is
    `device.remove` with that fingerprint. The node unpins it, unless it's the last one there. Answered,
    and refused, as trusting one is."""
    return device_job(c, request, w, p, machine, devices.REMOVE_KIND, body.signed, fingerprint)
