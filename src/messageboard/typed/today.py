"""today_service.proto's TodoService and TodayService in core (TYPES-5): each call is today's /v1 route underneath
(server/v1/today.py), answered as the .proto's messages. Today's sections are built once, by /v1, as blocks v2; here
each becomes blocks.proto's family: a ring a Chart stat drawn as a ring, a list a List, the todos an Input checklist,
the rings' row a Layout stack. A section's blocks keep their names (todos, ring.nodes) in Block.name, since core gives
them no ids, and a card's avatar (a handle) is its member, with their summary in Linked."""

from __future__ import annotations

from google.protobuf import struct_pb2
from google.type import date_pb2

from pointman.v1 import blocks_pb2, common_pb2, ids_pb2, people_pb2, today_pb2, today_service_pb2

from ..server.v1 import today as v1_today
from ..server.v1.common import ApiError, encode
from ..server.v1.models import NewTodo, TodayInput, TodayInputEvent, TodoChanges
from .posts import stamp
from .routes import Call

TONES = {"neutral": blocks_pb2.TONE_NEUTRAL, "good": blocks_pb2.TONE_GOOD, "warn": blocks_pb2.TONE_WARN,
         "bad": blocks_pb2.TONE_BAD, "info": blocks_pb2.TONE_INFO}
STYLES = {"rows": blocks_pb2.List.STYLE_ROWS, "cards": blocks_pb2.List.STYLE_CARDS,
          "lines": blocks_pb2.List.STYLE_LINES, "timeline": blocks_pb2.List.STYLE_TIMELINE}
KINDS = {"human": people_pb2.Member.KIND_PERSON, "agent": people_pb2.Member.KIND_AGENT}
CHANGES = {"text", "link"}   # what an update's mask may name: the rest of a todo is core's
MOST_DAYS = 366


def day_pb(text: str) -> date_pb2.Date:
    y, m, d = (int(n) for n in text.split("-"))
    return date_pb2.Date(year=y, month=m, day=d)


def day_text(d: date_pb2.Date) -> str:
    return f"{d.year:04d}-{d.month:02d}-{d.day:02d}"


def todo_pb(t) -> today_pb2.Todo:
    out = today_pb2.Todo(id=ids_pb2.TodoId(value=t.id), text=t.text, position=t.position,
                         created_at=stamp(t.created_at))
    if t.link is not None:
        out.link = t.link
    if t.done_at:
        out.done_at.CopyFrom(stamp(t.done_at))
    return out


# ---------------------------------------------------------------- Today's blocks


def handles(blocks: list[dict]) -> set[str]:
    """Every avatar the blocks show, in stacks too."""
    out = set()
    for b in blocks:
        out |= {i["avatar"] for i in b.get("items", []) if i.get("avatar")} | handles(b.get("children", []))
    return out


def members(x: Call, wanted: set[str]) -> dict[str, people_pb2.MemberSummary]:
    """The members those handles are, as Linked's summaries."""
    if not wanted:
        return {}
    rows = x.c.execute(f"SELECT id, handle, name, kind FROM members WHERE handle IN ({','.join('?' * len(wanted))})",
                       sorted(wanted)).fetchall()
    return {r["handle"]: people_pb2.MemberSummary(id=ids_pb2.MemberId(value=encode("member", r["id"])),
                                                   kind=KINDS.get(r["kind"], 0), handle=r["handle"], name=r["name"])
            for r in rows}


def ring_pb(b: dict, out: blocks_pb2.Chart) -> None:
    """A ring: a stat of its value, its detail the label under it, drawn as a ring against `of`, or filled by its own
    fill where it has none (Needs you's: a third for each)."""
    out.type = blocks_pb2.Chart.TYPE_STAT
    out.title = b["title"]
    out.data.columns.extend(["value", "detail"])
    out.data.rows.add().extend([b["value"], b.get("detail", "")])
    out.encoding.y.field, out.encoding.y.type = "value", blocks_pb2.Chart.FIELD_TYPE_QUANTITATIVE
    out.encoding.label.field, out.encoding.label.type = "detail", blocks_pb2.Chart.FIELD_TYPE_NOMINAL
    out.options.ring = True
    if b.get("of"):
        out.options.max = b["of"]
    if not b.get("of") or abs(b["fill"] - b["value"] / b["of"]) > 1e-9:
        out.options.fill = b["fill"]
    out.tone = TONES.get(b.get("tone"), blocks_pb2.TONE_UNSPECIFIED)
    if b.get("link"):
        out.link = b["link"]


def item_pb(i: dict, who: dict[str, people_pb2.MemberSummary]) -> blocks_pb2.List.Item:
    out = blocks_pb2.List.Item(id=i["id"], title=i.get("title") or "", tone=TONES.get(i.get("tone"), 0))
    for k in ("subtitle", "link", "badge", "icon", "context", "note"):
        if i.get(k) is not None:
            setattr(out, k, i[k])
    if i.get("at"):
        out.at.CopyFrom(stamp(i["at"]))
    if i.get("avatar") in who:
        out.who.CopyFrom(who[i["avatar"]].id)
    out.swipe.extend(blocks_pb2.Input.Actions.Button(id=s["id"], title=s["title"], tone=TONES.get(s.get("tone"), 0))
                     for s in i.get("swipe") or [])
    return out


def block_pb(b: dict, who: dict[str, people_pb2.MemberSummary]) -> blocks_pb2.Block:
    """One of Today's blocks (blocks v2, today.md) as blocks.proto's, named as the section named it."""
    out, kind = blocks_pb2.Block(), b.get("type")
    if b.get("id"):
        out.name = b["id"]
    if kind == "stack":
        out.layout.stack.horizontal = b.get("axis") == "h"
        out.layout.stack.children.extend(block_pb(child, who) for child in b.get("children", []))
    elif kind == "ring":
        ring_pb(b, out.chart)
    elif kind == "list":
        out.list.style = STYLES.get(b.get("style", "rows"), blocks_pb2.List.STYLE_ROWS)
        if b.get("limit") is not None:
            out.list.limit = b["limit"]
        out.list.items.extend(item_pb(i, who) for i in b.get("items", []))
    elif kind == "checklist":
        out.input.checklist.add = bool(b.get("add"))
        if (b.get("add") or {}).get("placeholder"):
            out.input.checklist.placeholder = b["add"]["placeholder"]
        out.input.checklist.reorder = bool(b.get("reorder"))
        for i in b.get("items", []):
            row = out.input.checklist.items.add(id=i["id"], text=i["text"], done=bool(i.get("done")))
            if i.get("link"):
                row.link = i["link"]
    elif kind == "empty":
        out.empty.title = b.get("title") or ""
        if b.get("note") is not None:
            out.empty.note = b["note"]
    elif kind == "text":
        out.text.markdown = b.get("markdown") or ""
    else:   # a kind Today hasn't had before: said, not dropped silently
        out.empty.title = "Not shown here yet"
        out.empty.note = f"Today's {kind} block isn't typed yet: read it through /v1."
    return out


def section_pb(s, who: dict[str, people_pb2.MemberSummary]) -> today_pb2.TodaySection:
    out = today_pb2.TodaySection(id=s.id, blocks=[block_pb(b, who) for b in s.blocks or []])
    if s.title is not None:
        out.title = s.title
    if s.pane is not None:
        out.pane.extension.value, out.pane.pane = s.pane.extension, s.pane.pane
        out.pane.target.CopyFrom(struct_pb2.Struct())
        out.pane.target.update(s.pane.target or {})
    return out


def linked(who: dict[str, people_pb2.MemberSummary]) -> common_pb2.Linked:
    return common_pb2.Linked(members=sorted(who.values(), key=lambda m: m.handle))


# ---------------------------------------------------------------- your todos


def ListTodos(req: today_service_pb2.ListTodosRequest, x: Call) -> today_service_pb2.ListTodosResponse:
    got = v1_today.list_todos(tz=req.tz, day=day_text(req.day) if req.HasField("day") else None, p=x.p, c=x.c)
    return today_service_pb2.ListTodosResponse(day=day_pb(got.day), open=[todo_pb(t) for t in got.open],
                                               done=[todo_pb(t) for t in got.done])


def CreateTodo(req: today_service_pb2.CreateTodoRequest, x: Call) -> today_service_pb2.CreateTodoResponse:
    # (unchecked: todos.add says what's wrong with the text or link in its own words, as /v1 does)
    body = NewTodo.model_construct(text=req.todo.text, link=req.todo.link if req.todo.HasField("link") else None,
                                   after=req.after.value if req.HasField("after") else None)
    return today_service_pb2.CreateTodoResponse(todo=todo_pb(v1_today.new_todo(body, p=x.p, c=x.c)))


def UpdateTodo(req: today_service_pb2.UpdateTodoRequest, x: Call) -> today_service_pb2.UpdateTodoResponse:
    paths = set(req.update_mask.paths) or {f.name for f, _ in req.changes.ListFields()}
    if paths - CHANGES:
        raise ApiError(422, "invalid_request", f"update_mask: a todo's text and link change here, not "
                                               f"{', '.join(sorted(paths - CHANGES))}")
    changes = {"done": req.done if req.HasField("done") else None,
               "before": req.before.value if req.HasField("before") else None,
               "after": req.after.value if req.HasField("after") else None}
    if "text" in paths:
        changes["text"] = req.changes.text
    if "link" in paths:   # named and not given, or given empty: cleared
        changes["link"] = req.changes.link or None
    body = TodoChanges.model_construct(**changes)
    return today_service_pb2.UpdateTodoResponse(todo=todo_pb(v1_today.edit_todo(req.todo.value, body, p=x.p, c=x.c)))


def DeleteTodo(req: today_service_pb2.DeleteTodoRequest, x: Call) -> today_service_pb2.DeleteTodoResponse:
    v1_today.delete_todo(req.todo.value, p=x.p, c=x.c)
    return today_service_pb2.DeleteTodoResponse()


def ListTodoDays(req: today_service_pb2.ListTodoDaysRequest, x: Call) -> today_service_pb2.ListTodoDaysResponse:
    limit = req.page.limit if req.page.HasField("limit") else 30
    if not 1 <= limit <= MOST_DAYS:
        raise ApiError(422, "invalid_request", f"page.limit: 1 to {MOST_DAYS} days")
    before = req.page.after if req.page.HasField("after") else None
    got = v1_today.list_todo_days(tz=req.tz, before=before, limit=limit + 1, p=x.p, c=x.c)
    out = today_service_pb2.ListTodoDaysResponse(todo_days=[
        today_pb2.TodoDay(day=day_pb(d.day), done=d.done, open=d.open) for d in got[:limit]])
    if len(got) > limit:   # more before it: the next page starts the day before the last given
        out.page.next = got[limit - 1].day
    return out


# ---------------------------------------------------------------- Today


def GetToday(req: today_service_pb2.GetTodayRequest, x: Call) -> today_service_pb2.GetTodayResponse:
    got = v1_today.get_today(tz=req.tz, sections=",".join(req.sections) if req.sections else None,
                             available=req.available, w=x.w, p=x.p, c=x.c, x=x.ctx)
    who = members(x, handles([b for s in got.sections for b in s.blocks or []]))
    today = today_pb2.Today(day=day_pb(got.day), sections=[section_pb(s, who) for s in got.sections])
    if got.version:
        today.version.value = encode("event", got.version)
    out = today_service_pb2.GetTodayResponse(today=today, linked=linked(who))
    for a in got.available or []:
        avail = out.available.add(id=a.id, title=a.title or "")
        if a.from_ != "core":
            avail.extension.value = a.from_
    return out


def InputTodaySection(req: today_service_pb2.InputTodaySectionRequest,
                      x: Call) -> today_service_pb2.InputTodaySectionResponse:
    kind = req.input.WhichOneof("kind")
    did = getattr(req.input, kind)
    fields = did.DESCRIPTOR.fields_by_name
    event = {"kind": kind, **{k: getattr(did, k) for k in ("item", "text", "action") if k in fields},
             **{k: getattr(did, k) for k in ("before", "after") if k in fields and did.HasField(k)}}
    body = TodayInput(section=req.today_section, block=req.block, input=TodayInputEvent(**event))
    got = v1_today.today_input(body, tz=req.tz, w=x.w, p=x.p, c=x.c, x=x.ctx)
    who = members(x, handles(got.blocks or []))
    return today_service_pb2.InputTodaySectionResponse(today_section=section_pb(got, who), linked=linked(who))


IMPLS = {**{f"TodoService.{fn.__name__}": fn for fn in (ListTodos, CreateTodo, UpdateTodo, DeleteTodo, ListTodoDays)},
         **{f"TodayService.{fn.__name__}": fn for fn in (GetToday, InputTodaySection)}}
