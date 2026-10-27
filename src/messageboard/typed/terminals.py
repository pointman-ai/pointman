"""terminals_service.proto's QuestionService and TerminalService in core (TYPES-5): each call is today's /v1 route
underneath (v1/terminals.py), answered as the .proto's messages. /v1's handles become MemberIds; its list of open
terminals, answered whole, is paged here."""

from __future__ import annotations

import asyncio
import re
import time

from pointman.v1 import common_pb2, refs_pb2, terminals_pb2, terminals_service_pb2

from ..server import db, pane_agents, terminals
from ..server.v1 import terminals as v1_term
from ..server.v1.common import ApiError
from ..server.v1.models import NewTerminal, QuestionAnswer
from .panes import for_person, on_device
from .permissions import signed
from .routes import Call
from .v1bits import link, checked, handle_of, members, paged, stamp, value, word

Question, Terminal = terminals_pb2.Question, terminals_pb2.Terminal


def question_pb(c, q) -> tuple[terminals_pb2.Question, common_pb2.Linked]:
    ids, summaries = members(c, [q.answered_by])
    out = Question(id=q.id, text=q.text, kind=value(Question.Kind, q.kind),
                   options=[Question.Option(key=o.key, label=o.label) for o in q.options],
                   state=value(Question.State, q.state, "STATE_"))
    if q.answered_by in ids:
        out.answered_by.CopyFrom(ids[q.answered_by])
    if q.answered_at:
        out.answered_at.CopyFrom(stamp(q.answered_at))
    for name in ("answer", "pane"):
        if getattr(q, name) is not None:
            setattr(out, name, getattr(q, name))
    if q.machine is not None:
        out.machine.name = q.machine
    return out, common_pb2.Linked(members=summaries)


def terminal_pb(t, ids) -> terminals_pb2.Terminal:
    out = Terminal(id=t.id, machine=refs_pb2.MachineRef(name=t.machine), kind=value(Terminal.Kind, t.kind),
                   opened_at=stamp(t.opened_at))
    if t.handle in ids:
        out.agent.CopyFrom(ids[t.handle])
    for name in ("folder", "command"):
        if getattr(t, name) is not None:
            setattr(out, name, getattr(t, name))
    if t.device is not None:
        out.device.CopyFrom(Terminal.Device(name=t.device.name, current=t.device.current,
                                            **({"id": refs_pb2.DeviceRef(id=t.device.id)} if t.device.id else {})))
    return out


def GetQuestion(req: terminals_service_pb2.GetQuestionRequest, x: Call):
    q, linked = question_pb(x.c, v1_term.get_question(req.question.id, w=x.w, p=x.p, c=x.c))
    return link(x, terminals_service_pb2.GetQuestionResponse(question=q, linked=linked))


def AnswerQuestion(req: terminals_service_pb2.AnswerQuestionRequest, x: Call):
    body = checked(QuestionAnswer, key=req.key, signed=signed(req.signed) if req.HasField("signed") else None)
    q, linked = question_pb(x.c, v1_term.answer_question(req.question.id, body, x.request, w=x.w, p=x.p, c=x.c))
    return link(x, terminals_service_pb2.AnswerQuestionResponse(question=q, linked=linked))


def CreateTerminal(req: terminals_service_pb2.CreateTerminalRequest, x: Call):
    one = lambda name: getattr(req, name) if req.HasField(name) else None   # noqa: E731
    body = checked(NewTerminal, machine=req.machine.name, kind=word(req.kind, Terminal.Kind),
                   handle=handle_of(x.c, req.agent) if req.HasField("agent") else None,
                   folder=one("folder"), command=one("command"), cols=req.cols, rows=req.rows,
                   sealed_key=req.sealed_key, open_id=one("open_id"),
                   signed=signed(req.signed) if req.HasField("signed") else None,
                   driver=handle_of(x.c, req.driver) if req.HasField("driver") else None,
                   driver_until=req.driver_until.seconds if req.HasField("driver_until") else None,
                   driver_mode=Terminal.DriverMode.Name(req.driver_mode).removeprefix("DRIVER_MODE_").lower()
                   if req.HasField("driver_mode") else "type",
                   pane_ref=one("pane_ref"))
    t = v1_term.open_terminal(body, x.request, w=x.w, p=x.p, c=x.c)
    ids, summaries = members(x.c, [t.handle])
    return link(x, terminals_service_pb2.CreateTerminalResponse(terminal=terminal_pb(t, ids),
                                                        linked=common_pb2.Linked(members=summaries)))


def ListTerminals(req: terminals_service_pb2.ListTerminalsRequest, x: Call):
    every = v1_term.list_terminals(True, w=x.w, p=x.p, c=x.c)
    some, more = paged(every, lambda t: t.id, req.page, 50, 200)
    ids, summaries = members(x.c, [t.handle for t in some])
    out = terminals_service_pb2.ListTerminalsResponse(terminals=[terminal_pb(t, ids) for t in some],
                                                      linked=common_pb2.Linked(members=summaries))
    if more:
        out.page.next = more
    return link(x, out)


def DeleteTerminal(req: terminals_service_pb2.DeleteTerminalRequest, x: Call):
    v1_term.close_terminal(req.terminal.id, x.request, w=x.w, p=x.p, c=x.c)
    return terminals_service_pb2.DeleteTerminalResponse()


# ---------------------------------------------------------------- a shell on an agent's person's screen (TYPES-14)
# The terminal tools' work (terminal_send, terminal_read, terminal_wait), moved here from server/mcp_tools.py as it
# was: the tools call these until SendTerminal, ReadTerminal and WaitTerminal are typed, whose implementations they then
# are. A shell is one on the screen of the person the agent works for (typed/panes.for_person) that they let it read or
# type in; its node does the typing and reading (terminal_drive), and what's typed or read goes no further than the
# answer.

MAX_SEND = 4096           # characters a send types at once
MAX_WAIT = 50             # seconds a wait waits at most (a tool call's own limit is about a minute)
OPEN_WAIT = 8.0           # seconds a call waits for a shell just put on their screen to open
DRIVE_GRACE = 5.0         # seconds beyond a drive's own wait for its node to answer
NOT_RUST_REGEX = re.compile(r"\(\?<?[=!]|\\[1-9]")
DRIVE_KEY = re.compile(r"(?:[CMS]-)*[A-Za-z0-9]{1,12}|F[0-9]{1,2}")   # tmux's key names: Enter, Tab, C-c, Up…


def shell_at(x: Call, address: str):
    """The terminal of the shell at that address on the person's screen."""
    person, ws, handle = for_person(x)
    on, (address,) = on_device(x, person, None, address)
    try:
        pane = pane_agents.pane_at(x.c, person, ws, address, on)
    except pane_agents.Refused as e:
        raise ApiError(409, "refused", e.message) from None
    if pane.get("kind") != "terminal" or (pane.get("terminal") or {}).get("kind") != "shell":
        raise ApiError(409, "conflict", f"{address} isn't a shell: read_layout says which panes are")
    term = terminals.driven(x.c, ws, person, pane.get("ref"))
    if term is None:
        raise ApiError(409, "not_open", f"the shell at {address} isn't open yet: @{handle}'s app opens it once it's on "
                                        "their screen (terminal_wait gives it a moment)")
    return term


async def drive(x: Call, address: str, op: str, params: dict, wait: float) -> dict:
    """terminal.drive on the node holding the shell, and its result: {text}, and for a wait {matched}."""
    changes = x.ctx.changes
    deadline = time.monotonic() + OPEN_WAIT
    while True:                         # a shell just put on their screen takes the app a moment to open
        seen = changes.version
        try:
            term = shell_at(x, address)
            break
        except ApiError as e:
            if e.code != "not_open" or time.monotonic() > deadline:
                raise
            await changes.wait(seen, min(deadline - time.monotonic(), 0.5))
    try:
        rid = terminals.drive(x.c, term, x.p, op, params)
    except terminals.Refused as e:
        raise ApiError(403, "forbidden", e.message) from None
    # straight to the node and back, in this process: the node's claim is woken now, and its report wakes this wait,
    # neither waiting on the change feed's burst window (James, 7347 [7420]: fast)
    answered = terminals.drive_waits.add(rid)
    try:
        if kick := getattr(getattr(x.ctx, "streams", None), "kick_jobs", None):
            await kick()
        deadline = time.monotonic() + wait + DRIVE_GRACE
        while True:
            seen = changes.jobs
            r = x.c.execute("SELECT status, message, result FROM requests WHERE id = ?", (rid,)).fetchone()
            if r["status"] in ("done", "failed", "cancelled"):
                break
            left = deadline - time.monotonic()
            if left <= 0:
                x.c.execute("""UPDATE requests SET status = 'cancelled', updated_at = ? WHERE id = ?
                               AND status IN ('queued', 'running')""", (db.now(), rid))
                terminals.forget_drive(x.c, rid)
                raise ApiError(504, "timeout", f"{term['machine']}'s node didn't answer in time: is it online?")
            feed = asyncio.ensure_future(changes.until(lambda: changes.jobs > seen, min(left, 1.0)))
            direct = asyncio.ensure_future(answered.wait())
            _, pending = await asyncio.wait({feed, direct}, return_when=asyncio.FIRST_COMPLETED)
            for task in pending:
                task.cancel()
    finally:
        terminals.drive_waits.drop(rid)
    terminals.forget_drive(x.c, rid)        # what was typed and read goes no further than this answer
    if r["status"] != "done":
        raise ApiError(422, "failed", r["message"] or f"the node couldn't {op} there")
    result = db.loads(r["result"], {}) or {}
    return {"text": str(result.get("text") or "").rstrip(), "matched": bool(result.get("matched"))}


async def send(x: Call, *, address: str, text: str | None = None, keys=None) -> dict:
    """terminal_send: `text` typed as it is, then `keys` pressed in order; the screen a moment after."""
    if not text and not keys:
        raise ApiError(422, "invalid_request", "give text, keys, or both")
    if text is not None and len(text) > MAX_SEND:
        raise ApiError(422, "invalid_request", f"at most {MAX_SEND} characters at once")
    bad = [k for k in keys or [] if not DRIVE_KEY.fullmatch(k)]
    if bad or len(keys or []) > 64:
        raise ApiError(422, "invalid_request", f"not keys: {', '.join(bad) or 'more than 64'} (Enter, Tab, Up, C-c…)")
    return await drive(x, address, "send", {"text": text or "", "keys": list(keys or [])}, 5)


async def read(x: Call, *, address: str, lines: int = 40) -> dict:
    """terminal_read: its last `lines` lines (the screen and its scrollback, at most 1000)."""
    return await drive(x, address, "read", {"lines": max(1, min(int(lines), 1000))}, 5)


async def wait(x: Call, *, address: str, pattern: str, timeout: int = 30) -> dict:
    """terminal_wait: until its last lines show `pattern` (a regex the node's Rust regex takes), at most MAX_WAIT
    seconds. {text, matched, timeout}."""
    try:
        re.compile(pattern)
    except re.error as e:
        raise ApiError(422, "invalid_request", f"pattern: {e}") from None
    if NOT_RUST_REGEX.search(pattern):          # the node matches with Rust's regex
        raise ApiError(422, "invalid_request", "pattern: no lookarounds or backreferences (the node's regex has "
                                               "neither)")
    timeout = max(1, min(int(timeout), MAX_WAIT))
    return await drive(x, address, "wait", {"pattern": pattern, "timeout": timeout}, timeout) | {"timeout": timeout}


async def SendTerminal(req: terminals_service_pb2.SendTerminalRequest, x: Call):
    got = await send(x, address=req.address, text=req.text if req.HasField("text") else None, keys=list(req.keys))
    return terminals_service_pb2.SendTerminalResponse(screen=got["text"])


async def ReadTerminal(req: terminals_service_pb2.ReadTerminalRequest, x: Call):
    got = await read(x, address=req.address, lines=req.lines if req.HasField("lines") else 40)
    return terminals_service_pb2.ReadTerminalResponse(screen=got["text"])


async def WaitTerminal(req: terminals_service_pb2.WaitTerminalRequest, x: Call):
    timeout = req.timeout.ToTimedelta().total_seconds() if req.HasField("timeout") else 30
    got = await wait(x, address=req.address, pattern=req.pattern, timeout=max(1, round(timeout)))
    return terminals_service_pb2.WaitTerminalResponse(seen=got["matched"], screen=got["text"])


IMPLS = {**{f"QuestionService.{fn.__name__}": fn for fn in (GetQuestion, AnswerQuestion)},
         **{f"TerminalService.{fn.__name__}": fn for fn in (CreateTerminal, ListTerminals, DeleteTerminal, SendTerminal,
                                                            ReadTerminal, WaitTerminal)}}
