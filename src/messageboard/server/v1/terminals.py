"""Questions and terminals on /v1 (terminals.py, docs/dev/terminals.md; MB-259): a node sends what a
resident agent's pane is blocked on, and says when it's gone; an owner answers it with a tap, or opens a
terminal on a machine (an agent's session, or a shell). Owners only, through a device's own app (a token
paired from a device, pairing.py): other people, other tokens, agents and nodes are refused with 403. A
node must be bound to the machine it speaks for and be the workspace's. A terminal's frames go on the
stream (stream.py), never here."""

from __future__ import annotations

import time
import sqlite3

from fastapi import APIRouter, Depends, Query, Request, Response

from .. import audit, devices, node_binding, pairing, panes, sessions, terminals
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, not_found, person, workspace
from .panes import device_out as pane_device
from .models import (DeviceOut, DeviceSettings, DeviceSigned, NewDevice, NewMachineKey, NewQuestion, NewTerminal,
                     PaneDevice, QuestionAnswer, QuestionMade, QuestionOption, QuestionOut, QuestionPatch, Signed,
                     TerminalDevice, TerminalOut)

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
    rows = c.execute(f"""SELECT q.*, mc.name AS machine, m.handle AS by_handle FROM questions q
                         JOIN machines mc ON mc.id = q.machine_id LEFT JOIN members m ON m.id = q.answered_by
                         WHERE q.message_id IN ({','.join('?' * len(message_ids))})""", message_ids).fetchall()
    return {r["message_id"]: question_out(r, r["by_handle"]) for r in rows}


def question_row(c: sqlite3.Connection, workspace_id: int, question: str):
    row = c.execute(terminals.QUESTION + " WHERE q.id = ? AND q.workspace_id = ?",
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
    channel of its running run (else its latest: the session is the agent's, in no channel of its own).
    The same question again from the same pane is the card already there."""
    machine = sessions.clean_machine(body.machine or request.headers.get("x-mb-machine")
                                     or node_binding.machine_of(c, p.token_id))
    if not machine:
        raise ApiError(400, "invalid_request", "machine: which machine the session is on")
    speaks_for(c, p, machine)
    if not terminals.PANE.fullmatch(body.pane):
        raise ApiError(400, "invalid_request", "pane: the session's pane id (letters, digits, : . _ -)")
    ws = audit.workspace_of(c, p.member_id)
    agent = terminals.agent_in(c, ws, body.handle)
    if agent is None:
        raise not_found("agent")
    if not terminals.on_machine(c, agent, machine):
        raise ApiError(403, "forbidden", f"@{agent['handle']} doesn't run on {machine}")
    ch = terminals.run_channel(c, ws, agent)
    if ch is None:
        raise ApiError(404, "not_found", f"@{agent['handle']} has had no run here, so no channel to ask in")
    try:
        options = terminals.clean_options([o.model_dump() for o in body.options])
        qid, new = terminals.ask(c, workspace_id=ws, machine=machine, agent=agent, channel=ch, pane=body.pane,
                                 kind=body.kind, text=terminals.clean_text(body.text), options=options)
    except terminals.Refused as e:
        raise refused(e) from None
    q = c.execute("SELECT * FROM questions WHERE id = ?", (qid,)).fetchone()
    if new:
        # the words stay in the channel: a push goes through Apple, so it only says who's waiting
        ctx = request.app.state.ctx
        title = f"@{agent['handle']} " + ("needs your permission" if body.kind == "permission" else "has a question")
        for member_id in terminals.owners(c, ws):
            ctx.notifier.send_async(conn_factory=lambda: core_db.connect(ctx.db_path), title=title,
                                    body="Open the channel to answer", member_id=member_id,
                                    data={"channel_id": ch["id"], "message_id": q["message_id"]})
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
    the stream."""
    owner(c, w, p)
    streams = request.app.state.ctx.streams
    machine = sessions.clean_machine(body.machine)
    if not machine or not streams.takes(machine, terminals.OPEN_KIND, w.id):
        raise ApiError(409, "conflict", f"{machine}'s node isn't on the stream to open terminals")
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
    if body.command is not None:                  # a line the shell runs: only as a device signed it (EXT-16)
        if body.signed is None:
            raise ApiError(400, "invalid_request", "command: only a signed open runs one")
        expected["command"] = body.command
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
    if body.pane_ref:     # this app's own shell for the pane froze, so it opens it again: the old one goes first
        for r in c.execute("""SELECT id FROM terminals WHERE member_id = ? AND pane_ref = ? AND token_id = ?
                              AND closed_at IS NULL""", (p.member_id, body.pane_ref, p.token_id)).fetchall():
            streams.terminals.close_now(r["id"], "opened again")
    try:
        tid, rid, at = terminals.open_terminal(c, p=p, workspace_id=w.id, machine=machine, kind=body.kind,
                                               handle=handle, folder=folder, cols=body.cols,
                                               rows=body.rows, sealed_key=body.sealed_key, open_id=body.open_id,
                                               signed=body.signed.model_dump() if body.signed else None,
                                               device=device, driver=driver, driver_until=until,
                                               driver_mode=body.driver_mode if driver else None,
                                               pane_ref=body.pane_ref, command=body.command)
    except terminals.Refused as e:
        raise refused(e) from None
    streams.terminals.add(tid, p.member_id, p.token_id, machine, rid, signed=device is not None, kind=body.kind)
    return TerminalOut(id=encode("terminal", tid), machine=machine, kind=body.kind, handle=handle,
                       folder=folder, command=body.command, opened_at=iso(at), device=opened_by(c, p, p.token_id))


def opened_by(c: sqlite3.Connection, p, token_id: int | None) -> TerminalDevice | None:
    """The device whose app opened a terminal: its device key's name, else the app's; None once the app is gone."""
    d = panes.device_of(c, p.member_id, token_id)
    if d is not None:
        return TerminalDevice(id=encode("device", d["id"]), name=d["name"], current=token_id == p.token_id)
    app = c.execute("SELECT name FROM tokens WHERE id = ?", (token_id,)).fetchone() if token_id else None
    return TerminalDevice(name=app["name"], current=token_id == p.token_id) if app else None


@router.get("/workspaces/{ws}/terminals", response_model=list[TerminalOut], tags=["terminals"])
def list_terminals(open_: bool = Query(False, alias="open", description="1: those open now (the only list there is)"),
                   w: Workspace = Depends(workspace), p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """Your terminals open now in this workspace, oldest first, opened from any of your devices: `device`
    says which (`current` when it was this app, the only one holding its key). A relaunched app reattaches
    the shells whose keys it kept (docs/dev/terminals.md, Coming back to a shell). Owners only, through a
    device's app."""
    owner(c, w, p, "list their terminals")
    if not open_:
        raise ApiError(400, "invalid_request", "open=1: only terminals open now are listed")
    rows = c.execute("""SELECT t.id, mc.name AS machine, t.kind, a.handle, t.folder, t.command, t.opened_at, t.token_id
                        FROM terminals t JOIN machines mc ON mc.id = t.machine_id
                        LEFT JOIN members a ON a.id = t.agent_id
                        WHERE t.workspace_id = ? AND t.member_id = ? AND t.closed_at IS NULL ORDER BY t.id""",
                     (w.id, p.member_id)).fetchall()
    return [TerminalOut(id=encode("terminal", r["id"]), machine=r["machine"], kind=r["kind"], handle=r["handle"],
                        folder=r["folder"], command=r["command"], opened_at=iso(r["opened_at"]),
                        device=opened_by(c, p, r["token_id"]))
            for r in rows]


@router.delete("/workspaces/{ws}/terminals/{term}", status_code=204, tags=["terminals"])
def close_terminal(term: str, request: Request, w: Workspace = Depends(workspace), p=Depends(caller),
                   c: sqlite3.Connection = Depends(conn)):
    """Close one of your terminals, from any of your devices: a shell stays open while no app looks, so one
    left on another device (or by an app signed out since) closes here. Its node and its app hear `close`
    and `closed`. Owners only, through a device's app; audited. 404 for one that isn't yours and open."""
    owner(c, w, p, "close terminals")
    row = c.execute("""SELECT id, token_id FROM terminals WHERE id = ? AND workspace_id = ? AND member_id = ?
                       AND closed_at IS NULL""", (decode("terminal", term), w.id, p.member_id)).fetchone()
    if row is None:
        raise not_found("terminal")
    request.app.state.ctx.streams.terminals.close_now(
        row["id"], "closed in the app" if row["token_id"] == p.token_id else "closed from another device")
    return Response(status_code=204)


# ---------------------------------------------------------------- device keys (devices.py, MB-272)


def device_out(d: dict, token_id: int | None, roots: dict[str, list[str]], apps: set[int] = frozenset()) -> DeviceOut:
    """`apps`: the person's app sign-ins (app_tokens), each device's own named as `app` while it's there."""
    app = encode("app", d["token_id"]) if d["kind"] != devices.MACHINE and d["token_id"] in apps else None
    return DeviceOut(id=encode("device", d["id"]), name=d["name"], key=d["public_key"], fingerprint=d["fingerprint"],
                     created_at=iso(d["created_at"]), current=d["token_id"] == token_id, shares=d["share_panes"],
                     state=devices.state(d, roots), approved_by=d["approved_by"], roots_on=roots.get(d["fingerprint"], []),
                     kind=d["kind"], app=app)


def app_tokens(c: sqlite3.Connection, member_id: int) -> set[int]:
    """This person's app sign-ins, as GET /v1/apps lists them (loupe, thread 9175 [9208])."""
    return {r["id"] for r in c.execute("SELECT id FROM tokens WHERE member_id = ? AND kind = 'app'", (member_id,))}


def node_device(d: dict, roots: dict[str, list[str]]) -> dict:
    """A device as a node sees it (devices.of's, with its person's handle), whether it's in as GET /v1/me/devices
    has it."""
    return {"id": encode("device", d["id"]), "fingerprint": d["fingerprint"], "key": d["public_key"], "name": d["name"],
            "handle": d["handle"], "kind": d["kind"], "state": devices.state(d, roots), "approved_by": d["approved_by"],
            "roots_on": roots.get(d["fingerprint"], [])}


def listed(c: sqlite3.Connection, d: dict, ws: int) -> dict:
    """One device as GET /v1/node/devices lists it."""
    return node_device(next(x for x in devices.of(c, [d["member_id"]]) if x["id"] == d["id"]), devices.roots(c, {ws}))


def a_device(c: sqlite3.Connection, p) -> None:
    if not pairing.is_device(c, p.token_id):
        raise ApiError(403, "forbidden", "only an app paired as a device registers or removes device keys")


@router.post("/me/devices", response_model=DeviceOut, tags=["you"])
def add_device(body: NewDevice, request: Request, response: Response, p=Depends(person),
               c: sqlite3.Connection = Depends(conn)):
    """This app's own key, made in its Secure Enclave (only its public half comes here): it's in at once, on
    every machine of every workspace you're in (VEL-100; James, thread 1018 [52585]). The same key again is the
    same device; one you took out (…/leave) or removed (DELETE …) is in again only from a new sign-in, or once a
    device that's in lets it in. A new one that's in is a push to your devices, so a device you don't know shows
    (James, thread 1018 [8594]), unless it's a key this sign-in already has a device for (an app replacing its
    key). A device's app only; audited."""
    a_device(c, p)
    try:
        with core_db.transaction(c):
            d, new = devices.add(c, p.member_id, p.token_id, " ".join(body.name.split()), body.key, body.kind)
            if new:
                audit.by(c, p, "device.added", encode("device", d["id"]), {"name": d["name"], "fingerprint": d["fingerprint"]})
    except devices.Refused as e:
        raise ApiError(e.status, "invalid_request" if e.status == 400 else "conflict", e.message) from None
    replacing = p.token_id is not None and c.execute(
        "SELECT 1 FROM devices WHERE member_id = ? AND token_id = ? AND id <> ?", (p.member_id, p.token_id, d["id"])
    ).fetchone() is not None
    if new and not replacing and d["left_at"] is None:
        # the name only: a push goes through Apple
        ctx = request.app.state.ctx
        ctx.notifier.send_async(conn_factory=lambda: core_db.connect(ctx.db_path), title=f"{d['name']} is in",
                                body="A new device signed in as you. Not yours? Remove it in Settings › Devices.",
                                member_id=p.member_id, data={"device": encode("device", d["id"])})
    response.status_code = 201 if new else 200
    return device_out(d, p.token_id, devices.roots_of(c, p.member_id), app_tokens(c, p.member_id))


@router.get("/me/devices", response_model=list[DeviceOut], tags=["you"])
def list_devices(p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Your devices' keys, oldest first, each with whether it's in: a root (pinned on a machine), joined (in,
    as every device you register is) or waiting (taken out, until it's let in or signed in again). A change is a
    `device.updated` event."""
    roots, apps = devices.roots_of(c, p.member_id), app_tokens(c, p.member_id)
    return [device_out(d, p.token_id, roots, apps) for d in devices.of(c, [p.member_id])]


@router.delete("/me/devices/{device}", status_code=204, tags=["you"])
def remove_device(device: str, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Forget one of your devices' keys here: it's out at once on every machine that didn't pin it, and nothing
    else leaves with it. Its app, while it's still signed in, registers it again, out (waiting), as a device you
    took out is: in again only once one that's in lets it in, or it's signed in again (devices.forget). Nodes that
    pinned it keep it until it's unpinned there (`pointman devices remove`). A device's app only; audited."""
    a_device(c, p)
    with core_db.transaction(c):
        row = devices.forget(c, p.member_id, decode("device", device))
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
    """The workspace owners' device keys, machines' among them, for `pointman init` to pin the network's first
    device (core can't pin one: the person checks its fingerprint there) and `sudo pointman devices add` to
    name one, each with whether it's in, as GET /v1/me/devices has it."""
    ws = audit.workspace_of(c, p.member_id)
    roots = devices.roots(c, {ws})
    return {"ws": encode("workspace", ws),
            "devices": [node_device(d, roots) for d in devices.of(c, terminals.owners(c, ws))]}


@router.post("/node/devices", include_in_schema=False)
def register_machine(body: NewMachineKey, request: Request, response: Response, p=Depends(node),
                     c: sqlite3.Connection = Depends(conn)) -> dict:
    """This machine's own key, made by `sudo pointman machine key` (only its public half comes here): one of the
    workspace owner's devices (the first owner's, when there are several), kind machine, named after the machine
    this node's token speaks for (so a node can't ask to join under another device's name). It's in at once only
    while the owner has no device that's in, and not when it was removed on this token; else it waits for one of
    their devices to let it in (MB-1109: agents can read the node's token). A new one that's in is a push to the
    owner's devices ("studio is in"). The same
    key again is the same device (200). The device as GET /v1/node/devices lists it; audited."""
    machine = sessions.clean_machine(body.name)
    if machine is None:
        raise ApiError(400, "invalid_request", "name: the machine's name")
    speaks_for(c, p, machine)
    ws = audit.workspace_of(c, p.member_id)
    owners = terminals.owners(c, ws)
    if not owners:
        raise ApiError(409, "conflict", "the workspace has no owner for the machine to join")
    try:
        with core_db.transaction(c):
            d, new = devices.add_machine(c, owners[0], p.token_id, machine, body.key)
            if new:
                audit.by(c, p, "device.added", encode("device", d["id"]),
                         {"name": machine, "fingerprint": d["fingerprint"], "kind": devices.MACHINE}, ws)
    except devices.Refused as e:
        raise refused_device(e) from None
    if new and d["left_at"] is None:
        # the name only: a push goes through Apple
        ctx = request.app.state.ctx
        ctx.notifier.send_async(conn_factory=lambda: core_db.connect(ctx.db_path), title=f"{machine} is in",
                                body="A new machine joined your network. Not yours? Remove it in Settings › Devices.",
                                member_id=owners[0], data={"device": encode("device", d["id"])})
    response.status_code = 201 if new else 200
    return listed(c, d, ws)


# ---------------------------------------------------------------- one check per device: joins and leaves (N2)


def own_device(c: sqlite3.Connection, member_id: int, device: str) -> dict:
    row = c.execute("SELECT * FROM devices WHERE id = ? AND member_id = ?", (decode("device", device), member_id)
                    ).fetchone()
    if row is None:
        raise not_found("device")
    return dict(row)


def owner_of(c: sqlite3.Connection, member_id: int, ws: str) -> int:
    """The workspace a join or leave is for, by its payload's `ws`: the person whose devices they are must be one
    of its owners."""
    row = c.execute("SELECT role FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                    (wid := decode("workspace", ws), member_id)).fetchone()
    if row is None or row["role"] != "owner":
        raise ApiError(403, "forbidden", "only the workspace's owners let devices in, or take them out")
    return wid


def refused_device(e: devices.Refused) -> ApiError:
    return ApiError(e.status, {403: "forbidden", 404: "not_found", 409: "conflict"}.get(e.status, "invalid_request"),
                    e.message)


@router.post("/me/devices/{device}/join", response_model=DeviceOut, tags=["you"])
def join_device(device: str, body: DeviceSigned, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Let one of your devices with no join yet in (one you took out, back; or one that's in, to replace the
    key that signs it), from another that's in: `signed` is `device.join` with its `ws`,
    `device` (the fingerprint), `key` and `name`, and no `machine`: it holds on every machine. Core checks
    the signature and that the signer is one of your devices that's in, then keeps the join; nodes from before
    VEL-100 check the chain of joins back to one of their own roots (GET /v1/node/devices/{fingerprint}/chain).
    409 once it has a join. A join signed by the same
    sign-in's old key is a key replaced: the new device takes the old one's layouts, `share_panes`, kind and
    name in pane addresses and settings, and the old one stays, unused. Owners only, through a device's app;
    audited."""
    a_device(c, p)
    target = own_device(c, p.member_id, device)
    let_in(c, p, p.member_id, target, body.signed)
    return device_out(own_device(c, p.member_id, device), p.token_id, devices.roots_of(c, p.member_id),
                      app_tokens(c, p.member_id))


def let_in(c: sqlite3.Connection, p, member_id: int, target: dict, signed: Signed, ws_id: int | None = None) -> None:
    """A join for one of this person's devices, checked and kept (devices.join) and audited, from a device's app
    or a machine's node (whose workspace, `ws_id`, it must be for)."""
    try:
        ws = devices.payload_ws(signed)
        wid = owner_of(c, member_id, ws)
        if ws_id is not None and wid != ws_id:
            raise ApiError(403, "forbidden", "signed.payload: ws: this node's workspace")
        with core_db.transaction(c):
            signer, old = devices.join(c, member_id, target, signed, ws, wid)
            audit.by(c, p, "device.joined", encode("device", target["id"]),
                     {"name": target["name"], "fingerprint": target["fingerprint"], "by": signer,
                      **({"replaces": signer} if old else {})}, wid)
    except devices.Refused as e:
        raise refused_device(e) from None


@router.post("/node/devices/{device}/join", include_in_schema=False)
def machine_lets_in(device: str, body: DeviceSigned, p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """`sudo pointman devices add`: let one of the machine's owner's devices with no join yet in, with
    `device.join` signed by this node's own machine key (POST /v1/node/devices), which must be in. Otherwise
    checked and kept as POST /v1/me/devices/{device}/join is, and chains run through the machine as through any
    device. The device as GET /v1/node/devices lists it; audited."""
    key = devices.machine_key(c, p.token_id, body.signed.device)
    if key is None:
        raise ApiError(403, "forbidden", "signed.device: not this machine's own key (POST /v1/node/devices registers it)")
    target = own_device(c, key["member_id"], device)
    ws = audit.workspace_of(c, p.member_id)
    let_in(c, p, key["member_id"], target, body.signed, ws)
    return listed(c, target, ws)


@router.post("/me/devices/{device}/leave", response_model=DeviceOut, tags=["you"])
def leave_device(device: str, body: DeviceSigned, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Take one of your devices out everywhere (a lost phone, say): `signed` is `device.leave` with its `ws`
    and `device`, from any of your devices that's in, this one too. It's out (waiting) until one that's in lets
    it in again or it's signed in again, and nothing else leaves with it; a `device.updated`. Its app stays
    signed in until you sign it out (DELETE /v1/me/apps/{app}). A device pinned on a machine stays a root there
    until it's unpinned (`pointman devices remove`). 409 when it's out already. Owners only, through a device's
    app; audited."""
    a_device(c, p)
    target = own_device(c, p.member_id, device)
    try:
        ws = devices.payload_ws(body.signed)
        wid = owner_of(c, p.member_id, ws)
        with core_db.transaction(c):
            signer, gone = devices.leave(c, p.member_id, target, body.signed, ws, wid)
            audit.by(c, p, "device.left", device, {"name": target["name"], "fingerprint": target["fingerprint"],
                                                   "by": signer, "left": [d["fingerprint"] for d in gone]}, wid)
    except devices.Refused as e:
        raise refused_device(e) from None
    return device_out(own_device(c, p.member_id, device), p.token_id, devices.roots_of(c, p.member_id),
                      app_tokens(c, p.member_id))


@router.get("/node/devices/{fingerprint}", include_in_schema=False)
def node_device_key(fingerprint: str, p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """A device a node hasn't pinned, as it trusts it (VEL-100): `{"device": {fingerprint, key, name}}` when it's
    one of the node's workspace owners' (as the chain route has them) and isn't taken out, else 404. The node checks
    that the key is the fingerprint's and that what it signed verifies under it, and asks again after a minute."""
    d = devices.vouch(c, terminals.owners(c, audit.workspace_of(c, p.member_id)), fingerprint)
    if d is None:
        raise ApiError(404, "not_found", f"{fingerprint} isn't a device of this workspace's owners that's in")
    return {"device": {"fingerprint": d["fingerprint"], "key": d["public_key"], "name": d["name"]}}


@router.get("/node/devices/{fingerprint}/chain", include_in_schema=False, deprecated=True)
def device_chain(fingerprint: str, p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """For nodes from before VEL-100 only, which ask for chains (nixos is upgraded by hand): remove once every
    node asks GET /v1/node/devices/{fingerprint} instead. A device's chain of joins for the calling node's
    machine: its join first, then its approver's, and so on, ending at a join signed by one of the machine's
    roots (its heartbeat's `devices`). The node checks every link itself. The workspace owners' devices only;
    404 when the device has no join (every device registered since VEL-100), or no chain ends at this machine
    (at most 8 links, no device twice)."""
    machine = node_binding.machine_of(c, p.token_id)
    if machine is None:
        raise ApiError(403, "forbidden", "this node's token speaks for no machine yet")
    ws = audit.workspace_of(c, p.member_id)
    fp = devices.normalized(fingerprint)
    links = fp and devices.chain(c, terminals.owners(c, ws), encode("workspace", ws), fp,
                                 set(devices.pinned_on(c, [machine]).get(machine, [])))
    if not links:
        raise ApiError(404, "not_found", f"{fingerprint} hasn't joined with a chain back to a device {machine} pinned")
    return {"chain": links}
