"""Today as sections of blocks, and your todos (docs/dev/today.md; James, thread 7945 [7946], [7950]).

- **Your todos** (`/v1/me/todos`, todos.py): by day in your time zone, the history's days, and changes.
- **Today** (`GET …/today`): the sections you chose (`app.today.sections`), in your order. Core builds its own
  as blocks, drawn by Today's own views exactly as Today draws them now: the rings, what's waiting on you,
  your todos, what's done today, and the posts you pinned (MB-624) if you add it. An extension's section is the
  blocks pane its node reports with it (stream.py), which the app opens.
- **Inputs** (`POST …/today/input`): a tick, a swipe, an added todo, an unpin, as a block's input; 422 `refused`
  when not.
- **`today.updated`** (pg.SCHEMA's triggers) names the sections that changed; its id is Today's `version`, so the
  app reads just those again (`?sections=`).
"""

from __future__ import annotations

import re
import sqlite3
from dataclasses import dataclass
from datetime import datetime
from functools import cached_property

from fastapi import APIRouter, Depends, Query, Response

from .. import board, decisions, panes, person_config, post_pins, todos
from .. import db as core_db
from .common import ApiError, Workspace, conn, decode, encode, iso, person, workspace
from .conversations import authors_of, core, post_row, waiting_items
from .models import (NewTodo, TodayAvailable, TodayInput, TodayOut, TodayPane, TodaySection, TodoChanges, TodoDayCount,
                     TodoDayOut, TodoOut)

router = APIRouter()

CORE = ("rings", "needs_you", "todos", "done", "pinned")
DEFAULT = ("rings", "needs_you", "todos", "done")        # app.today.sections not set: Pinned is added as you choose
TITLES = {"rings": None, "needs_you": "Waiting on you", "todos": "Todos", "done": "Done today", "pinned": "Pinned"}
SETTING = "app.today.sections"
SECTION = re.compile(r"ext:([a-z0-9][a-z0-9_-]{0,63})/([a-z0-9][a-z0-9_-]{0,63})")
LEAD = re.compile(r"^(\s|\*|_|@[A-Za-z0-9_-]+[,:]?)*")
DONE_SWIPE = [{"id": "done", "title": "Done", "tone": "good"}]
UNPIN_SWIPE = [{"id": "unpin", "title": "Unpin", "tone": "bad"}]
KINDS = {"decision": ("hand.point.up.left.fill", "bad", "Decision"), "stuck": ("hourglass", "bad", "Stuck"),
         "offline": ("wifi.slash", "bad", "Offline")}
QUESTION = ("questionmark.bubble.fill", "bad", "Question")


def refused(e: todos.Refused) -> ApiError:
    return ApiError(e.status, "not_found" if e.status == 404 else "invalid_request", e.message)


def no(why: str) -> ApiError:
    """Core says no to an input: the app puts back what it showed, and says why."""
    return ApiError(422, "refused", why, more={"refused": {"reason": why}})


def zone(tz: str):
    try:
        return todos.zone(tz)
    except todos.Refused as e:
        raise refused(e) from None


def todo_out(r) -> TodoOut:
    return TodoOut(id=encode("todo", r["id"]), text=r["text"], link=r["link"], position=r["position"],
                   created_at=iso(r["created_at"]), done_at=iso(r["done_at"]))


def first_line(body: str) -> str:
    return next((line for line in (body or "").split("\n") if line), "")


def is_result(body: str) -> bool:
    """A result leads its first line with ✅, after any @mentions or bold ("✅ Fixed…", "@james ✅ the Mac's…",
    "**✅ Fixed:**"), as Today has counted them (MB-27). pg.SCHEMA's events_today trigger matches the same."""
    return LEAD.sub("", first_line(body), count=1).startswith("✅")


def count(n: int, noun: str) -> str:
    return f"{n} {noun}{'' if n == 1 else 's'}"


# ---------------------------------------------------------------- your todos


@router.get("/me/todos", response_model=TodoDayOut, tags=["today"])
def list_todos(tz: str = Query(description="your time zone, an IANA one (Europe/London)"),
               day: str | None = Query(None, description="YYYY-MM-DD (default: today where you are)"),
               p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Your todos on a day. Today: every open one, whenever it was made, then those done today. A past day:
    those open at its end, then those done in it. Each in your order."""
    z = zone(tz)
    try:
        d = todos.day_of(day, z)
    except todos.Refused as e:
        raise refused(e) from None
    open_, done = todos.of_day(c, p.member_id, d, z)
    return TodoDayOut(day=d.isoformat(), open=[todo_out(r) for r in open_], done=[todo_out(r) for r in done])


@router.get("/me/todos/days", response_model=list[TodoDayCount], tags=["today"])
def list_todo_days(tz: str = Query(description="your time zone, an IANA one (Europe/London)"),
                   before: str | None = Query(None, description="YYYY-MM-DD: the days before it (default: up to "
                                                                "today)"),
                   limit: int = Query(30, ge=1, le=366), p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """The days in your todos' history, newest first, for the day picker: how many were done each day and how
    many were open at its end. Days with neither are left out."""
    z = zone(tz)
    try:
        b = todos.day_of(before, z) if before is not None else None
    except todos.Refused as e:
        raise refused(e) from None
    return [TodoDayCount(day=d.isoformat(), done=n, open=o) for d, n, o in todos.days(c, p.member_id, z, b, limit)]


def todo_id(value: str | None, name: str) -> int | None:
    if value is None:
        return None
    try:
        return decode("todo", value)
    except ApiError:
        raise ApiError(422, "invalid_request", f"{name}: not one of your todos") from None


@router.post("/me/todos", response_model=TodoOut, status_code=201, tags=["today"])
def new_todo(body: NewTodo, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """A todo, after the last of yours (or after `after`). Your apps get `today.updated`."""
    try:
        return todo_out(todos.add(c, p.member_id, body.text, body.link, todo_id(body.after, "after")))
    except todos.Refused as e:
        raise refused(e) from None


@router.patch("/me/todos/{todo}", response_model=TodoOut, tags=["today"])
def edit_todo(todo: str, body: TodoChanges, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Change its text or link, tick or untick it (`done`), or move it before or after another of yours."""
    changes = {"done": body.done, "before": todo_id(body.before, "before"), "after": todo_id(body.after, "after")}
    if body.text is not None:
        changes["text"] = body.text
    if "link" in body.model_fields_set:            # null clears it
        changes["link"] = body.link
    try:
        return todo_out(todos.change(c, p.member_id, decode("todo", todo), changes))
    except todos.Refused as e:
        raise refused(e) from None


@router.delete("/me/todos/{todo}", status_code=204, tags=["today"])
def delete_todo(todo: str, p=Depends(person), c: sqlite3.Connection = Depends(conn)):
    """Gone, from history too."""
    try:
        todos.delete(c, p.member_id, decode("todo", todo))
    except todos.Refused as e:
        raise refused(e) from None
    return Response(status_code=204)


# ---------------------------------------------------------------- Today


def version(c: sqlite3.Connection, workspace_id: int, member_id: int) -> int:
    """The newest today.updated this person can see here (as events.read decides), or 0."""
    row = c.execute("""SELECT MAX(e.id) FROM events e LEFT JOIN channels ch ON ch.id = e.channel_id
                       WHERE e.workspace_id = ? AND e.kind = 'today.updated'
                         AND (e.member_id IS NULL OR e.member_id = ?)
                         AND (e.channel_id IS NULL OR ch.kind = 'channel'
                              OR ch.id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))""",
                    (workspace_id, member_id, member_id)).fetchone()
    return row[0] or 0


def extension_sections(x, workspace_id: int) -> dict[str, dict]:
    """`ext:<extension>/<id>` → what the workspace's nodes running that extension now report of it (its
    `[[today]]`), the first machine's by name where two say it."""
    streams = getattr(x, "streams", None)
    out: dict[str, dict] = {}
    for n in sorted(streams.nodes.values() if streams is not None else [], key=lambda n: n.machine or ""):
        if not (n.machine and n.bound and n.workspace_id == workspace_id):
            continue
        for e in n.extensions:
            if not panes.runs_extension(n, e["id"]):
                continue
            for t in e.get("today") or []:
                out.setdefault(f"ext:{e['id']}/{t['id']}", {"extension": e["id"], **t})
    return out


def chosen(c: sqlite3.Connection, p, exts: dict[str, dict]) -> list[str]:
    """Your sections in your order (app.today.sections as this device ends up with it, config.md's layers; not
    set: core's first four), each once, those there are now."""
    device = person_config.device_of(c, p.member_id, p.token_id)
    got = person_config.get(c, p.member_id, device=device)["values"].get(SETTING)
    ids = got if isinstance(got, list) else list(DEFAULT)
    return [s for s in dict.fromkeys(i for i in ids if isinstance(i, str)) if s in CORE or s in exts]


@dataclass
class Day:
    """What core's sections are built from, each read once whichever sections ask."""
    c: sqlite3.Connection
    x: object
    w: Workspace
    p: object
    z: object
    day: object = None
    start: float = 0

    def __post_init__(self):
        self.day = datetime.now(self.z).date()
        self.start = todos.midnight(self.day, self.z)

    @cached_property
    def waiting(self):
        """(Needs you, Asked of you), read together."""
        return waiting_items(self.c, self.x, self.p.member_id, self.w.id)

    @property
    def needs(self):
        return self.waiting[0]


def tally(counts: list[tuple[int, str]]) -> str:
    """A ring's line: "nothing", "decision, stuck run" (one of each), or "2 decisions, 1 stuck run"."""
    counts = [(k, noun) for k, noun in counts if k > 0]
    if not counts:
        return "nothing"
    if len(counts) > 1 and all(k == 1 for k, _ in counts):
        return ", ".join(noun for _, noun in counts)
    return ", ".join(count(k, noun) for k, noun in counts)


def rings(d: Day) -> list[dict]:
    """Needs you, Asked, agents at work and machines, as Today's four rings count them. Needs you counts what an
    agent can't go on without, in red; Asked what's been asked of you, lower, in orange (MB-849)."""
    needs, asks = d.waiting
    n, decided = len(needs), sum(1 for i in needs if i.kind == "decision")
    detail = tally([(decided, "decision"), (n - decided, "stuck run")])
    a, questions = len(asks), sum(1 for i in asks if i.kind == "question")
    # orange: blocks' warn tone, which the apps draw in the theme's warm
    asked = {"type": "ring", "id": "ring.asked", "value": a, "fill": min(1, a / 3), "tone": "warn", "title": "Asked",
             "detail": tally([(a - questions, "request"), (questions, "question")]), "link": "messageboard://asked"}
    # agents at work now, of those at work today (started since midnight, or still going)
    busy, today = set(), set()
    for r in d.c.execute("""SELECT m.handle, r.status IN ('running', 'cancelling') AS busy
                            FROM agent_runs r JOIN members m ON m.id = r.member_id JOIN channels c ON c.id = r.channel_id
                            WHERE c.workspace_id = ? AND c.deleted_at IS NULL AND (c.kind = 'channel'
                                  OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))
                              AND (r.status IN ('running', 'cancelling') OR r.started_at >= ?)""",
                         (d.w.id, d.p.member_id, d.start)):
        today.add(r["handle"])
        if r["busy"]:
            busy.add(r["handle"])
    # the nodes online, of all the workspace's: what runs agents, not the computers they're on (James, 649 [15908])
    from .people import nodes_out
    nodes = nodes_out(d.c, d.x, d.w.id)
    online, every = sum(1 for node in nodes if node.online), len(nodes)
    working = {"type": "ring", "id": "ring.working", "value": len(busy), "tone": "info", "title": "Agents at work",
               "fill": len(busy) / len(today) if today else 0,
               "detail": f"{len(busy)} busy" if busy else "none right now", "link": "messageboard://working"}
    if today:
        working["of"] = len(today)
    node_ring = {"type": "ring", "id": "ring.nodes", "value": online, "tone": "good", "title": "Nodes",
                 "fill": online / every if every else 0,
                 "detail": f"{online} of {every} online" if every else "none yet", "link": "messageboard://machines"}
    if every:
        node_ring["of"] = every
    return [{"type": "stack", "id": "rings", "axis": "h", "children": [
        {"type": "ring", "id": "ring.needs_you", "value": n, "fill": min(1, n / 3), "tone": "bad",
         "title": "Needs you", "detail": detail, "link": "messageboard://inbox"}, asked, working, node_ring]}]


def needs_you(d: Day) -> list[dict]:
    """The first three things waiting on you, as Waiting on you's cards, each swiped to Done."""
    shown = d.needs[:3]
    if not shown:
        return [{"type": "empty", "id": "needs_you", "title": "Nothing's waiting on you."}]
    chans = {decode("channel", i.post.channel) for i in shown}
    where = {r["id"]: "DM" if r["kind"] == "dm" else f"#{r['name']}" for r in d.c.execute(
        f"SELECT id, kind, name FROM channels WHERE id IN ({','.join('?' * len(chans))})", list(chans))}
    items = []
    for i in shown:
        icon, tone, badge = KINDS.get(i.kind, QUESTION)
        thread, post = decode("thread", i.thread.id), decode("post", i.post.id)
        item = {"id": i.post.id, "title": i.thread.title or f"Thread {thread}", "subtitle": i.post.text,
                "avatar": i.post.author.handle, "at": i.post.created_at, "icon": icon, "tone": tone, "badge": badge,
                "link": f"messageboard://thread/{thread}?post={post}", "swipe": DONE_SWIPE}
        if ctx := where.get(decode("channel", i.post.channel)):
            item["context"] = ctx
        if i.post.decision is not None:
            item["note"] = "   ".join(f"{k}. {o}" for k, o in enumerate(i.post.decision.options, 1))
        items.append(item)
    return [{"type": "list", "id": "needs_you", "style": "cards", "items": items}]


def todo_list(d: Day) -> list[dict]:
    open_, done = todos.of_day(d.c, d.p.member_id, d.day, d.z)
    items = []
    for r in open_ + done:
        item = {"id": encode("todo", r["id"]), "text": r["text"], "done": r["done_at"] is not None}
        if r["link"]:
            item["link"] = r["link"]
        items.append(item)
    return [{"type": "checklist", "id": "todos", "items": items, "add": {"placeholder": "Add a todo"},
             "reorder": True}]


def done_today(d: Day) -> list[dict]:
    """Today's ✅ results to you and the tasks closed today, newest first."""
    posts = [r for r, _ in board.inbox(d.c, d.p.member_id, since=0, limit=500, newest_first=True,
                                       workspace_id=d.w.id, posted_since=d.start) if is_result(r["body"])]
    authors = authors_of(d.c, [r["author_id"] for r in posts])
    found = []
    for r in {r["id"]: r for r in posts}.values():
        found.append((r["created_at"], {
            "id": encode("post", r["id"]), "title": first_line(r["body"])[:500],
            "avatar": authors[r["author_id"]]["handle"] if r["author_id"] in authors else None,
            "at": iso(r["created_at"]),
            "link": f"messageboard://thread/{r['thread_id'] or r['id']}?post={r['id']}"}))
    for r in d.c.execute("""SELECT i.id, i.ref, i.title, i.closed_at, m.handle FROM items i
                            LEFT JOIN members m ON m.id = i.owner_id
                            WHERE i.workspace_id = ? AND i.level = 'task' AND i.category = 'done' AND i.closed_at >= ?
                            ORDER BY i.closed_at DESC LIMIT 500""", (d.w.id, d.start)):
        item = {"id": encode("item", r["id"]), "title": f"{r['ref']} · {r['title']}" if r["ref"] else r["title"],
                "icon": "checkmark.circle.fill", "tone": "good", "at": iso(r["closed_at"]),
                "link": f"messageboard://item/{r['ref'] or encode('item', r['id'])}"}
        if r["handle"]:
            item["avatar"] = r["handle"]
        found.append((r["closed_at"], item))
    items = [{k: v for k, v in item.items() if v is not None} for _, item in sorted(found, key=lambda f: -f[0])]
    return [{"type": "list", "id": "done", "style": "lines", "limit": 5, "items": items}]


def pinned(d: Day) -> list[dict]:
    """Your newest pins (MB-624), each opening its post or, for a side pin, its side thread, swiped or deleted to
    unpin; then All pinned, which opens the Pinned panel."""
    rows = post_pins.mine(d.c, d.p.member_id, d.w.id, post_pins.TODAY)
    if not rows:
        return [{"type": "empty", "id": "pinned", "title": "Nothing pinned yet.",
                 "note": "Pin a post from its menu to keep it here."}]
    items = []
    for row, pin in zip(rows, post_pins.out(d.c, d.w.id, d.p.member_id, rows)):
        title = pin["excerpt"] or ("Deleted post" if post_pins.gone(row) else "A post with no text")
        item = {"id": encode("post", row["post_id"]), "title": title,
                "subtitle": f"{pin['thread']['label']} · {pin['channel']['label']}", "icon": "pin.fill",
                "at": iso(row["pinned_at"]), "link": post_pins.link(row), "swipe": UNPIN_SWIPE}
        if pin["author"]["state"] != "missing":
            item["avatar"] = pin["author"]["label"].removeprefix("@")
        items.append(item)
    return [{"type": "list", "id": "pinned", "style": "rows", "items": items},
            {"type": "text", "id": "pinned.all", "markdown": "[All pinned](pointman://pinned)"}]


BUILD = {"rings": rings, "needs_you": needs_you, "todos": todo_list, "done": done_today, "pinned": pinned}


def section(d: Day, sid: str, exts: dict[str, dict]) -> TodaySection:
    if sid in exts:
        e = exts[sid]
        return TodaySection(id=sid, title=e["title"],
                            pane=TodayPane(extension=e["extension"], pane=e["pane"], target=e["target"]))
    return TodaySection(id=sid, title=TITLES[sid], blocks=BUILD[sid](d))


def build(c: sqlite3.Connection, x, w: Workspace, p, tz: str, sections: str | None = None,
          available: bool = False) -> TodayOut:
    """Today for this person: its version first, then the sections asked for (all of theirs without
    `sections`), in their order."""
    z = zone(tz)
    v = version(c, w.id, p.member_id)
    exts = extension_sections(x, w.id)
    order = chosen(c, p, exts)
    if sections is not None:
        wanted = {s.strip() for s in sections.split(",") if s.strip()}
        order = [s for s in order if s in wanted]
    d = Day(c, x, w, p, z)
    out = TodayOut(day=d.day.isoformat(), version=v, sections=[section(d, s, exts) for s in order])
    if available:
        out.available = [TodayAvailable(id=s, title=TITLES[s] or "Rings", from_="core") for s in CORE] + \
                        [TodayAvailable(id=s, title=e["title"], from_=e["extension"]) for s, e in exts.items()]
    return out


@router.get("/workspaces/{ws}/today", response_model=TodayOut, tags=["today"])
def get_today(tz: str = Query(description="your time zone, an IANA one (Europe/London): where today starts"),
              sections: str | None = Query(None, description="just these, comma-separated (those a today.updated "
                                                             "named); the rest are left out"),
              available: bool = Query(False, description="also every section you could add"),
              w: Workspace = Depends(workspace), p=Depends(person), c: sqlite3.Connection = Depends(conn),
              x=Depends(core)):
    """Today as sections, in your order (app.today.sections): core's with their blocks, an extension's with
    the pane the app opens for it. `version` is read first: what changes while this is built comes as a
    `today.updated` after it."""
    return build(c, x, w, p, tz, sections, available)


# ---------------------------------------------------------------- inputs


@router.post("/workspaces/{ws}/today/input", response_model=TodaySection, tags=["today"])
def today_input(body: TodayInput, tz: str = Query(description="your time zone (where today starts)"),
                w: Workspace = Depends(workspace), p=Depends(person), c: sqlite3.Connection = Depends(conn),
                x=Depends(core)):
    """What you did on one of core's sections, as a block's input: on `todos` check, uncheck, add, edit, move
    and delete; on `needs_you` swipe (done); on `pinned` swipe (unpin) or delete. Answers that section again, or 422
    with `refused` and why."""
    z = zone(tz)
    i = body.input
    if body.section == "todos":
        try:
            item = decode("todo", i.item) if i.item is not None else None
        except ApiError:
            raise no("That todo is gone.") from None
        if i.kind != "add" and item is None:
            raise no(f"{i.kind} needs the todo it's for (item).")
        try:
            if i.kind in ("check", "uncheck"):
                todos.change(c, p.member_id, item, {"done": i.kind == "check"})
            elif i.kind == "add":
                todos.add(c, p.member_id, i.text or "", after=todo_id(i.after, "after"))
            elif i.kind == "edit":
                todos.change(c, p.member_id, item, {"text": i.text or ""})
            elif i.kind == "move":
                todos.change(c, p.member_id, item, {"before": todo_id(i.before, "before"),
                                                    "after": todo_id(i.after, "after")})
            elif i.kind == "delete":
                todos.delete(c, p.member_id, item)
            else:
                raise no(f"Todos don't take {i.kind}.")
        except todos.Refused as e:
            raise no("That todo is gone." if e.status == 404 else e.message) from None
        except ApiError as e:
            if e.code == "refused":
                raise
            raise no(e.message) from None
    elif body.section == "needs_you":
        if i.kind != "swipe" or i.action != "done":
            raise no("What's waiting on you takes only a swipe to Done.")
        try:
            row = post_row(c, w, p, i.item or "")
        except ApiError:
            raise no("That post is gone.") from None
        decisions.mark_done(c, p.member_id, row["id"], by_person=True)
        decisions.refresh(c, [p.member_id])          # needs_you.changed and today.updated for their other apps
    elif body.section == "pinned":
        if not (i.kind == "delete" or (i.kind == "swipe" and i.action == "unpin")):
            raise no("Pinned takes only an unpin: a swipe or delete.")
        try:
            post = decode("post", i.item or "")
        except ApiError:
            raise no("That pin is gone.") from None
        with core_db.transaction(c):
            post_pins.unpin(c, p.member_id, post, w.id)     # gone already (another device): gone is what was asked
    else:
        raise no(f"{body.section} takes no input here.")
    d = Day(c, x, w, p, z)
    return section(d, body.section, {})
