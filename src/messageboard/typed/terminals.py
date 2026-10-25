"""terminals_service.proto's QuestionService and TerminalService in core (TYPES-5): each call is today's /v1 route
underneath (v1/terminals.py), answered as the .proto's messages. /v1's handles become MemberIds; its list of open
terminals, answered whole, is paged here."""

from __future__ import annotations

from pointman.v1 import common_pb2, ids_pb2, terminals_pb2, terminals_service_pb2

from ..server.v1 import terminals as v1_term
from ..server.v1.models import NewTerminal, QuestionAnswer
from .permissions import signed
from .routes import Call
from .v1bits import link, checked, handle_of, members, paged, stamp, value, word

Question, Terminal = terminals_pb2.Question, terminals_pb2.Terminal


def question_pb(c, q) -> tuple[terminals_pb2.Question, common_pb2.Linked]:
    ids, summaries = members(c, [q.answered_by])
    out = Question(id=ids_pb2.QuestionId(value=q.id), text=q.text, kind=value(Question.Kind, q.kind),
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
        out.machine.value = q.machine
    return out, common_pb2.Linked(members=summaries)


def terminal_pb(t, ids) -> terminals_pb2.Terminal:
    out = Terminal(id=ids_pb2.TerminalId(value=t.id), machine=ids_pb2.MachineId(value=t.machine), kind=value(Terminal.Kind, t.kind),
                   opened_at=stamp(t.opened_at))
    if t.handle in ids:
        out.agent.CopyFrom(ids[t.handle])
    for name in ("folder", "command"):
        if getattr(t, name) is not None:
            setattr(out, name, getattr(t, name))
    if t.device is not None:
        out.device.CopyFrom(Terminal.Device(name=t.device.name, current=t.device.current,
                                            **({"id": ids_pb2.DeviceId(value=t.device.id)} if t.device.id else {})))
    return out


def GetQuestion(req: terminals_service_pb2.GetQuestionRequest, x: Call):
    q, linked = question_pb(x.c, v1_term.get_question(req.question.value, w=x.w, p=x.p, c=x.c))
    return link(x, terminals_service_pb2.GetQuestionResponse(question=q, linked=linked))


def AnswerQuestion(req: terminals_service_pb2.AnswerQuestionRequest, x: Call):
    body = checked(QuestionAnswer, key=req.key, signed=signed(req.signed) if req.HasField("signed") else None)
    q, linked = question_pb(x.c, v1_term.answer_question(req.question.value, body, x.request, w=x.w, p=x.p, c=x.c))
    return link(x, terminals_service_pb2.AnswerQuestionResponse(question=q, linked=linked))


def CreateTerminal(req: terminals_service_pb2.CreateTerminalRequest, x: Call):
    one = lambda name: getattr(req, name) if req.HasField(name) else None   # noqa: E731
    body = checked(NewTerminal, machine=req.machine.value, kind=word(req.kind, Terminal.Kind),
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
    v1_term.close_terminal(req.terminal.value, x.request, w=x.w, p=x.p, c=x.c)
    return terminals_service_pb2.DeleteTerminalResponse()


IMPLS = {**{f"QuestionService.{fn.__name__}": fn for fn in (GetQuestion, AnswerQuestion)},
         **{f"TerminalService.{fn.__name__}": fn for fn in (CreateTerminal, ListTerminals, DeleteTerminal)}}
