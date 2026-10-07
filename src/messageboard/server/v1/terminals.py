"""Questions and terminals on /v1 (terminals.py, docs/dev/terminals.md; MB-259): a node sends what a
resident agent's pane is blocked on, and says when it's gone; an owner answers it with a tap, or opens a
terminal on a machine (an agent's session, or a shell). Owners only, through a device's own app (a token
paired from a device, pairing.py): other people, other tokens, agents and nodes are refused with 403. A
node must be bound to the machine it speaks for and be the workspace's. A terminal's frames go on the
stream (stream.py), never here."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Request

from .. import audit, node_binding, pairing, sessions, terminals
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, not_found, workspace
from .models import (NewQuestion, NewTerminal, QuestionAnswer, QuestionMade, QuestionOption, QuestionOut,
                     QuestionPatch, TerminalOut)

router = APIRouter()


def node(p=Depends(caller)):
    if not node_binding.is_node(p):
        raise ApiError(403, "forbidden", "a node sends its sessions' questions, with its node's token")
    return p


def owner(c: sqlite3.Connection, w: Workspace, p) -> None:
    if p.token_kind != "app" or w.role != "owner":
        raise ApiError(403, "forbidden", "only the workspace's owners answer sessions' questions and open "
                                         "terminals, through an app")
    if not pairing.is_device(c, p.token_id):
        # a token made over the API (the admin token in a Mac's agent.toml, which agents there can read)
        # isn't a device's (security review 2026-10-07, B2)
        raise ApiError(403, "forbidden", "only an app paired as a device answers sessions' questions and opens "
                                         "terminals: pair this one from a device that is (Settings › Apps), or "
                                         "mark it with `pointman token device <name>` where core runs")


def refused(e: terminals.Refused) -> ApiError:
    return ApiError(e.status, e.code, e.message)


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
                       answered_by=answered_by, answer=r["answer"], answered_at=iso(r["answered_at"]))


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
    """A resident agent's pane is blocked on this: a card in its thread, by the agent, for an owner to
    answer. The same question again from the same pane is the card already there."""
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
    thread = terminals.thread_number(body.thread)
    root = terminals.root_in(c, ws, thread) if thread is not None else None
    if root is None:
        raise not_found("thread")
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
    try:
        terminals.answer(c, q, body.key, p, w.id)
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
    handle = thread = folder = None
    if body.kind == "session":
        agent = terminals.agent_in(c, w.id, body.handle or "")
        if agent is None:
            raise not_found("agent")
        if not terminals.on_machine(c, agent, machine):
            raise ApiError(400, "invalid_request", f"@{agent['handle']} doesn't run on {machine}")
        handle = agent["handle"]
        if body.thread is not None:
            n = terminals.thread_number(body.thread)
            root = terminals.root_in(c, w.id, n) if n is not None else None
            if root is None:
                raise not_found("thread")
            thread = root["id"]
    else:
        folder = (body.folder or "").strip() or None
        if folder and ("\x00" in folder or "\n" in folder):
            raise ApiError(400, "invalid_request", "folder")
    try:
        tid, rid, at = terminals.open_terminal(c, p=p, workspace_id=w.id, machine=machine, kind=body.kind,
                                               handle=handle, thread=thread, folder=folder, cols=body.cols,
                                               rows=body.rows, sealed_key=body.sealed_key)
    except terminals.Refused as e:
        raise refused(e) from None
    streams.terminals.add(tid, p.member_id, p.token_id, machine, rid)
    return TerminalOut(id=encode("terminal", tid), machine=machine, kind=body.kind, handle=handle,
                       thread=encode("thread", thread), folder=folder, opened_at=iso(at))
