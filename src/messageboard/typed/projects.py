"""projects_service.proto's calls in core (TYPES-5): tasks, epics, projects and initiatives, their moves, sprints,
milestones and files, each call today's /v1 route underneath (server/v1/items.py, project_files.py), answered as the
.proto's messages.

/v1 has one item type for all four levels, named by handles, refs, keys, sprint names and milestone slugs; the typed
calls have a resource per level, named by ids. A level's calls refuse another level's item as not there (GetTask on
an epic is a 404). Ids share their number with /v1's (task_412 is item_412), and what an item links comes back as
ids, read from its rows, with the summaries pills draw in `linked`: convert.linked's one rule for every area, only
what the reader may see."""

from __future__ import annotations

import datetime as dt
import json
from dataclasses import dataclass
from typing import Callable

import pydantic
from fastapi import Response
from google.protobuf import field_mask_pb2, json_format, timestamp_pb2
from google.type import date_pb2

from pointman.v1 import common_pb2, ids_pb2, projects_pb2 as pr
from pointman.v1 import projects_service_pb2 as ps
from pointman.v1 import text_pb2

from ..server import answer, db as core_db, projects as pj
from ..server.v1 import items as v1_items, project_files as v1_files
from ..server.v1.common import ApiError, not_found
from ..server.v1.models import (ConnectProject, ItemChanges, ItemOut, MilestoneOut, MoveOut, NewItem, NewMilestone,
                                NewMove, NewSprint, ProjectFileIn, RankChange, SprintOut)
from .convert import labelled, linked as summaries
from .routes import Call

LEVELS = ("task", "epic", "project", "initiative")
PREFIX = {"task": "task", "epic": "epic", "project": "project", "initiative": "init"}   # their ids' (ids.proto)
FIELD = {"task": "task", "epic": "epic", "project": "project", "initiative": "initiative"}   # ItemRef's and ObjectId's
CATEGORIES = ("triage", "backlog", "todo", "active", "review", "done", "dropped")
EVERY = field_mask_pb2.FieldMask()   # no mask: the fields given


def marks(ids) -> str:
    return ",".join("?" * len(ids))


def number(value: str) -> int:
    return int(value.rsplit("_", 1)[1])


def stamp(at: str | None) -> timestamp_pb2.Timestamp | None:
    if not at:
        return None
    t = timestamp_pb2.Timestamp()
    t.FromJsonString(at)
    return t


def day(text: str | None) -> date_pb2.Date | None:
    """YYYY-MM-DD as a Date."""
    if not text:
        return None
    y, m, d = (int(x) for x in text.split("-"))
    return date_pb2.Date(year=y, month=m, day=d)


def ymd(d: date_pb2.Date, where: str = "date") -> str:
    """A Date as YYYY-MM-DD: one that's no day on the calendar (month 13, 30 February) is a 422, not a file that
    can't be written (v1tests-c, thread 20439 [20807])."""
    try:
        return dt.date(d.year, d.month, d.day).isoformat()
    except ValueError as e:
        raise ApiError(422, "invalid_request", f"{where}: {d.year:04d}-{d.month:02d}-{d.day:02d} is no day ({e})") \
            from None


def word(enum_value: int, enum) -> str:
    """An enum's value as /v1's word: PRIORITY_HIGH -> high."""
    name = enum.Name(enum_value)
    return name.split("_", 1)[1].lower() if enum_value else ""


def enum_of(text: str | None, enum, prefix: str) -> int:
    return enum.Value(f"{prefix}_{text.upper()}") if text else 0


def body(model, **fields):
    """A /v1 request body, its checks refused as /v1 refuses them (422, the field and why)."""
    try:
        return model(**fields)
    except pydantic.ValidationError as e:
        first = e.errors()[0]
        raise ApiError(422, "invalid_request", f"{'.'.join(str(x) for x in first['loc'])}: {first['msg']}") from None


def as_item(out) -> ItemOut:
    return ItemOut.model_validate(out) if isinstance(out, dict) else out


# ---------------------------------------------------------------- names in, as /v1 takes them


# the level an id or ref of each type names (ids.proto); an ItemRef names any
LEVEL_OF = {f"{name}{kind}": name.lower() for name in ("Task", "Epic", "Project", "Initiative") for kind in ("Id", "Ref")}


@dataclass
class Names:
    """What a request names, as /v1 names it: an item by `item_<n>` or its ref, a member by handle, a sprint by name,
    a milestone by slug."""
    c: object
    workspace_id: int

    def item(self, ref) -> str:
        """A TaskRef, EpicRef, ProjectRef, InitiativeId, ItemRef or a level's id, as /v1's item key. One a level's type
        names is that level's: a task's needs naming an epic, or a project's own item as an epic, isn't there (404),
        as a level's call on another level's item isn't (found). An item that isn't there at all is /v1's to say."""
        if ref.DESCRIPTOR.name.endswith("Id"):
            key = f"item_{number(ref.value)}"
        else:
            got = getattr(ref, ref.WhichOneof(ref.DESCRIPTOR.oneofs[0].name))
            if not isinstance(got, str):
                return self.item(got)               # an id: its own type names its level (an ItemRef's task, epic…)
            key = got
        level = LEVEL_OF.get(ref.DESCRIPTOR.name)
        if level is not None:
            try:
                if pj.item(self.c, self.workspace_id, key)["level"] != level:
                    raise not_found(level)
            except LookupError:
                pass
        return key

    def handle(self, ref) -> str:
        """A MemberRef or MemberId as a handle."""
        if ref.DESCRIPTOR.name == "MemberRef" and ref.WhichOneof("kind") == "handle":
            return ref.handle.lstrip("@").lower()
        mid = number(ref.id.value if ref.DESCRIPTOR.name == "MemberRef" else ref.value)
        row = self.c.execute("""SELECT m.handle FROM members m JOIN workspace_members wm ON wm.member_id = m.id
                                WHERE m.id = ? AND wm.workspace_id = ?""", (mid, self.workspace_id)).fetchone()
        if row is None:
            raise ApiError(400, "invalid_request", f"no member mem_{mid} in this workspace")
        return row[0]

    def sprint(self, sid: ids_pb2.SprintId) -> str:
        row = self.c.execute("SELECT name FROM sprints WHERE id = ? AND workspace_id = ?",
                             (number(sid.value), self.workspace_id)).fetchone()
        if row is None:
            raise ApiError(400, "invalid_request", f"no sprint {sid.value}")
        return row[0]

    def milestone(self, mid: ids_pb2.MilestoneId) -> str:
        row = self.c.execute("SELECT slug FROM milestones WHERE id = ? AND workspace_id = ?",
                             (number(mid.value), self.workspace_id)).fetchone()
        if row is None:
            raise ApiError(400, "invalid_request", f"no milestone {mid.value}")
        return row[0]


def found(x: Call, level: str, key: str) -> ItemOut:
    """The item a level's call names, through /v1's get_item; another level's is not there."""
    it = v1_items.get_item(key, w=x.w, p=x.p, c=x.c)
    if it.level != level:
        raise not_found(level)
    return it


# ---------------------------------------------------------------- items out, typed


class Typed:
    """Today's items as typed messages, with the summaries of what they link: the ids come from their rows, in a fixed
    number of queries however many items."""

    COLUMNS = ("id", "level", "owner_id", "lead_id", "parent_id", "project_id", "sprint_id", "milestone_id",
               "channel_id", "thread_id")

    def __init__(self, c, items: list[ItemOut], sources: dict[int, tuple | None] | None = None):
        """`sources`: projects' sources read already (a project's extension, open and target; None: core's own)."""
        self.c, self.items, self.sources = c, items, sources or {}
        ids = [number(i.id) for i in items]
        have = answer.rows()     # the rows today's items_out read (answer.py): not read again (TYPES-15)
        if have is not None and all(n in have.items and all(k in have.items[n] for k in self.COLUMNS) for n in ids):
            self.rows = {n: {k: have.items[n][k] for k in self.COLUMNS} for n in ids}
        else:
            self.rows = {r["id"]: dict(r) for r in c.execute(
                f"SELECT {', '.join(self.COLUMNS)} FROM items WHERE id IN ({marks(ids)})", ids)} if ids else {}
        self.people: dict[int, dict[str, list[int]]] = {}
        self.links: dict[int, dict[str, list[int]]] = {}
        if ids:
            for r in c.execute(f"""SELECT p.item_id, p.role, p.member_id FROM item_people p JOIN members m
                                   ON m.id = p.member_id WHERE p.item_id IN ({marks(ids)}) ORDER BY m.handle""", ids):
                self.people.setdefault(r[0], {}).setdefault(r[1], []).append(r[2])
            for r in c.execute(f"""SELECT item_id, kind, target_id FROM item_links WHERE item_id IN ({marks(ids)})
                                   AND kind <> 'link' AND target_id IS NOT NULL ORDER BY id""", ids):
                self.links.setdefault(r[0], {}).setdefault(r[1], []).append(r[2])
        handles = {h for i in items for h in i.working}
        self.handle_ids = {r[1]: r[0] for r in c.execute(
            f"SELECT id, handle FROM members WHERE handle IN ({marks(handles)})", list(handles))} if handles else {}
        self.past: dict[int, list[str]] = {}   # refs a move to another project left behind (MB-625)
        if ids:
            for r in c.execute(f"SELECT item_id, ref FROM item_refs WHERE item_id IN ({marks(ids)}) ORDER BY until", ids):
                self.past.setdefault(r[0], []).append(r[1])
        self.children: dict[int, list[int]] = {}
        inits = [n for n, r in self.rows.items() if r["level"] == "initiative"]
        if inits:
            for r in c.execute(f"""SELECT parent_id, id FROM items WHERE parent_id IN ({marks(inits)})
                                   AND level = 'project' ORDER BY rank, id""", inits):
                self.children.setdefault(r[0], []).append(r[1])
        named = {f.ref.id for i in items for f in i.body_refs if f.ref.kind in ("item", "project")}
        linked = {t for r in self.rows.values() for t in (r["parent_id"], r["project_id"]) if t} | \
            {t for ls in self.links.values() for ts in ls.values() for t in ts} | \
            {int(x.split("_")[1]) for x in named if x.startswith("item_") and x[5:].isdigit()}
        self.levels = {r[0]: r[1] for r in c.execute(
            f"SELECT id, level FROM items WHERE id IN ({marks(linked)})", list(linked))} if linked else {}
        self.levels.update({n: r["level"] for n, r in self.rows.items()})

    def member(self, mid: int | None) -> ids_pb2.MemberId | None:
        if mid is None:
            return None
        return ids_pb2.MemberId(value=f"mem_{mid}")

    def item_id(self, iid: int, level: str | None = None):
        level = level or self.levels.get(iid)
        return getattr(ids_pb2, {"task": "TaskId", "epic": "EpicId", "project": "ProjectId",
                                 "initiative": "InitiativeId"}[level])(value=f"{PREFIX[level]}_{iid}")

    def item_ref(self, iid: int) -> pr.ItemRef:
        level = self.levels.get(iid, "task")
        return pr.ItemRef(**{FIELD[level]: self.item_id(iid, level)})

    def text_ref(self, f) -> text_pb2.TextRef:
        out = text_pb2.TextRef(start=f.at[0], end=f.at[1], written=f.written,
                               state=text_pb2.TextRef.State.Value(f"STATE_{f.ref.state.upper()}"))
        kind, rid = f.ref.kind, f.ref.id
        obj = None
        if kind in ("item", "project") and rid.startswith("item_") and number(rid) in self.levels:
            n = number(rid)
            level = self.levels[n]
            obj = ids_pb2.ObjectId(**{FIELD[level]: self.item_id(n, level)})
        elif kind in ("person", "agent") and rid.startswith("mem_"):
            obj = ids_pb2.ObjectId(member=self.member(number(rid)))
        elif kind in ("channel", "thread", "post", "file") and "_" in rid:   # (refs.py's ids are ids.proto's)
            obj = ids_pb2.ObjectId(**{kind: getattr(ids_pb2, kind.capitalize() + "Id")(value=rid)})
        elif kind == "milestone" and rid.startswith("milestone_"):
            obj = ids_pb2.ObjectId(milestone=ids_pb2.MilestoneId(value=f"ms_{number(rid)}"))
        elif kind == "link":
            obj = ids_pb2.ObjectId(url=f.ref.url)
        if obj is not None and f.ref.state != "no_access":
            out.object.CopyFrom(obj)
        if f.ref.state != "no_access":
            labelled(out, f.ref.label)
        return out

    def work(self, i: ItemOut) -> pr.Work:
        n = number(i.id)
        row, people, links = self.rows[n], self.people.get(n, {}), self.links.get(n, {})
        w = pr.Work(title=i.title, kind=i.kind, state=pr.State(kind=i.kind, name=i.state,
                                                               category=enum_of(i.category, pr.Category, "CATEGORY")),
                    doers=[self.member(m) for m in people.get("doer", [])],
                    reviewers=[self.member(m) for m in people.get("reviewer", [])],
                    labels=list(i.labels), needs=[self.item_ref(t) for t in links.get("needs", [])],
                    relates=[self.item_ref(t) for t in links.get("relates", [])], links=list(i.links),
                    done_when=list(i.done_when), created_at=stamp(i.created_at), updated_at=stamp(i.updated_at),
                    revision=i.revision, ready=i.ready, post_count=i.post_count,
                    attention=[enum_of(a, pr.Attention, "ATTENTION") for a in i.attention],
                    working=[ids_pb2.MemberId(value=f"mem_{self.handle_ids[h]}") for h in i.working
                             if h in self.handle_ids],
                    body_refs=[self.text_ref(f) for f in i.body_refs])
        for name in ("body", "why", "held", "slug", "appetite"):
            if getattr(i, name) is not None:
                setattr(w, name, getattr(i, name))
        if i.outcome:
            w.outcome = enum_of(i.outcome, pr.Outcome, "OUTCOME")
        if row["owner_id"]:
            w.owner.CopyFrom(self.member(row["owner_id"]))
        for name in ("start", "target", "deadline"):
            if getattr(i, name):
                getattr(w, name).CopyFrom(day(getattr(i, name)))
        if i.hill:
            w.hill = enum_of(i.hill, pr.Hill, "HILL")
        if i.x:
            w.x.update(i.x)
        for name in ("closed_at", "started_at"):
            if getattr(i, name):
                getattr(w, name).CopyFrom(stamp(getattr(i, name)))
        if row["thread_id"]:
            w.thread.value = f"thr_{row['thread_id']}"
        return w

    def progress(self, i: ItemOut) -> pr.Progress:
        return pr.Progress(**{k: v for k, v in (i.progress or {}).items() if k in CATEGORIES})

    def under(self, i: ItemOut) -> tuple[str | None, int | None]:
        parent = self.rows[number(i.id)]["parent_id"]
        return (self.levels.get(parent), parent) if parent else (None, None)

    def task(self, i: ItemOut) -> pr.Task:
        n, row = number(i.id), self.rows[number(i.id)]
        t = pr.Task(id=ids_pb2.TaskId(value=f"task_{n}"), ref=i.ref or "", work=self.work(i), rank=i.rank,
                    past_refs=self.past.get(n, []))
        if row["project_id"]:
            t.project.CopyFrom(self.item_id(row["project_id"], "project"))
        level, parent = self.under(i)
        if level == "epic":
            t.epic.CopyFrom(self.item_id(parent, "epic"))
        elif level == "task":
            t.parent_task.CopyFrom(self.item_id(parent, "task"))
        if row["sprint_id"]:
            t.sprint.value = f"sprint_{row['sprint_id']}"
        if row["milestone_id"]:
            t.milestone.value = f"ms_{row['milestone_id']}"
        if dups := self.links.get(n, {}).get("duplicates"):
            t.duplicate_of.CopyFrom(self.item_id(dups[0], "task"))
        if i.priority:
            t.priority = enum_of(i.priority, pr.Task.Priority, "PRIORITY")
        if i.estimate is not None:
            t.estimate = i.estimate
        return t

    def epic(self, i: ItemOut) -> pr.Epic:
        n, row = number(i.id), self.rows[number(i.id)]
        e = pr.Epic(id=ids_pb2.EpicId(value=f"epic_{n}"), ref=i.ref or "", work=self.work(i), rank=i.rank,
                    progress=self.progress(i), past_refs=self.past.get(n, []))
        if row["project_id"]:
            e.project.CopyFrom(self.item_id(row["project_id"], "project"))
        level, parent = self.under(i)
        if level == "epic":
            e.parent_epic.CopyFrom(self.item_id(parent, "epic"))
        if row["sprint_id"]:
            e.sprint.value = f"sprint_{row['sprint_id']}"
        if row["milestone_id"]:
            e.milestone.value = f"ms_{row['milestone_id']}"
        if i.priority:
            e.priority = enum_of(i.priority, pr.Task.Priority, "PRIORITY")
        if i.estimate is not None:
            e.estimate = i.estimate
        return e

    def project(self, i: ItemOut) -> pr.Project:
        n, row = number(i.id), self.rows[number(i.id)]
        p = pr.Project(id=ids_pb2.ProjectId(value=f"project_{n}"), key=i.ref or "", work=self.work(i),
                       auto=i.auto, rank=i.rank, progress=self.progress(i))
        if row["lead_id"]:
            p.lead.CopyFrom(self.member(row["lead_id"]))
        if row["channel_id"]:
            p.channel.value = f"ch_{row['channel_id']}"
        level, parent = self.under(i)
        if level == "initiative":
            p.initiative.CopyFrom(self.item_id(parent, "initiative"))
        for name in ("goal", "team"):
            if getattr(i, name):
                setattr(p, name, getattr(i, name))
        if i.priority:
            p.priority = enum_of(i.priority, pr.Task.Priority, "PRIORITY")
        if i.archived_at:
            p.archived_at.CopyFrom(stamp(i.archived_at))
        src = self.sources[n] if n in self.sources else \
            self.c.execute("SELECT extension, open, target FROM project_sources WHERE item_id = ?", (n,)).fetchone()
        if src is not None:
            p.source.extension, p.source.open = src[0], src[1]
            p.source.target.update(core_db.loads(src[2], {}) or {})
        return p

    def initiative(self, i: ItemOut) -> pr.Initiative:
        n = number(i.id)
        out = pr.Initiative(id=ids_pb2.InitiativeId(value=f"init_{n}"), work=self.work(i), rank=i.rank,
                            progress=self.progress(i),
                            projects=[self.item_id(p, "project") for p in self.children.get(n, [])])
        if i.goal:
            out.goal = i.goal
        if i.priority:
            out.priority = enum_of(i.priority, pr.Task.Priority, "PRIORITY")
        return out

    def of(self, i: ItemOut):
        return getattr(self, i.level)(i)


def one(x: Call, level: str, it: ItemOut):
    """A level's resource and what it links."""
    res = Typed(x.c, [it]).of(it)
    return res, summaries(x, res)


def again(x: Call, level: str, iid: int):
    return one(x, level, found(x, level, f"item_{iid}"))


# ---------------------------------------------------------------- fields in, as /v1 takes them

# a typed field's path -> /v1's field, per level (a message's own, then its Work's)
WORK = ("title", "body", "kind", "owner", "doers", "reviewers", "labels", "needs", "relates", "links", "done_when",
        "start", "target", "deadline", "why", "held", "slug", "appetite", "hill", "x")
OWN = {"task": ("epic", "parent_task", "sprint", "milestone", "duplicate_of", "priority", "estimate"),
       "epic": ("milestone", "parent_epic", "sprint", "priority", "estimate"),
       "project": ("key", "lead", "channel", "goal", "auto", "initiative", "team", "priority", "source"),
       "initiative": ("goal", "priority")}
PARENTS = ("epic", "parent_task", "parent_epic", "initiative")


def given(msg, mask) -> list[str]:
    """The fields to change: the mask's paths, else those set (an optional or a message present, a list or a scalar
    not empty)."""
    if mask.paths:
        return list(mask.paths)
    out = []
    for name in OWN_ALL:
        holder, field = (msg.work, name) if name in WORK else (msg, name)
        if field not in holder.DESCRIPTOR.fields_by_name:
            continue
        f = holder.DESCRIPTOR.fields_by_name[field]
        if f.is_repeated:
            here = len(getattr(holder, field)) > 0
        elif f.has_presence:
            here = holder.HasField(field)
        else:
            here = bool(getattr(holder, field))
        if here:
            out.append(("work." if name in WORK else "") + name)
    return out


OWN_ALL = WORK + tuple(dict.fromkeys(f for fs in OWN.values() for f in fs))


def v1_fields(names: Names, level: str, msg, paths: list[str], creating: bool) -> dict:
    """The fields `paths` names, as /v1's NewItem or ItemChanges takes them (None clears)."""
    out: dict = {}
    for path in paths:
        name = path.removeprefix("work.")
        if name not in WORK and name not in OWN[level]:
            raise ApiError(400, "invalid_request", f"update_mask: a {level} has no {path}")
        holder = msg.work if name in WORK else msg
        f = holder.DESCRIPTOR.fields_by_name[name]
        here = (len(getattr(holder, name)) > 0) if f.is_repeated else \
            holder.HasField(name) if f.has_presence else bool(getattr(holder, name))
        value = getattr(holder, name)
        if name in ("owner", "lead"):
            out[name] = names.handle(value) if here else None
        elif name in ("doers", "reviewers"):
            out[name] = [names.handle(m) for m in value]
        elif name in ("needs", "relates"):
            out[name] = [names.item(r) for r in value]
        elif name in ("start", "target", "deadline"):
            out[name] = ymd(value, name) if here else None
        elif name == "hill":
            out[name] = word(value, pr.Hill) or None
        elif name == "priority":
            out[name] = word(value, pr.Task.Priority) or None
        elif name == "x":
            out[name] = json_format.MessageToDict(value) if here else ({} if creating else None)
        elif name in PARENTS:
            if here:
                out["parent"] = names.item(value)
            elif "parent" not in out:
                out["parent"] = None
        elif name == "sprint":
            out[name] = names.sprint(value) if here else None
        elif name == "milestone":
            out[name] = names.milestone(value) if here else None
        elif name == "duplicate_of":
            out["duplicates"] = [names.item(value)] if here else []
        elif name == "channel":
            out[name] = value.value if here else None
        elif name == "source":
            continue   # (a project's source is given when it's made: CreateProject)
        elif f.is_repeated:
            out[name] = list(value)
        else:
            out[name] = value if here or not f.has_presence else None
    if out.get("parent") is None and "parent" in out and creating:
        out.pop("parent")
    return out


def changes(names: Names, level: str, req, current: Typed) -> dict:
    """An Update request's fields, with its lists' adds and removes worked out against what the item has now."""
    paths = given(req.changes, req.update_mask)
    if "key" in [p.removeprefix("work.") for p in paths]:
        raise ApiError(400, "invalid_request", "a project's key doesn't change")
    if "source" in paths:
        raise ApiError(400, "invalid_request", "a project's source is set when it's made")
    if level == "task" and {"epic", "parent_task"} <= set(paths) and req.changes.HasField("epic") \
            and req.changes.HasField("parent_task"):
        raise ApiError(400, "invalid_request", "a task goes under an epic or another task, not both")
    out = v1_fields(names, level, req.changes, paths, creating=False)
    it = current.items[0]
    now = current.work(it)
    for base in ("links", "labels", "doers", "reviewers", "needs", "relates"):
        add, remove = getattr(req, f"{base}_add"), getattr(req, f"{base}_remove")
        if not add and not remove:
            continue
        if base in out:
            raise ApiError(400, "invalid_request", f"{base} replaces them all; {base}_add and {base}_remove change "
                                                   "some: one or the other")
        if base == "links":   # /v1 adds links under the item's lock itself
            out["links_add"], out["links_remove"] = list(add) or None, list(remove) or None
            continue
        if base in ("labels",):
            have, adding, taking = list(it.labels), list(add), set(remove)
        elif base in ("doers", "reviewers"):
            have = [names.handle(m) for m in getattr(now, base)]
            adding, taking = [names.handle(m) for m in add], {names.handle(m) for m in remove}
        else:
            have = [names.item(r) for r in getattr(now, base)]
            adding, taking = [names.item(r) for r in add], {names.item(r) for r in remove}
        out[base] = [v for v in dict.fromkeys([*have, *adding]) if v not in taking]
    return out


# ---------------------------------------------------------------- one level's calls, made for each level

LIST_FIELDS = {"task": "tasks", "epic": "epics", "project": "projects", "initiative": "initiatives"}
REF_FIELD = {"task": "task", "epic": "epic", "project": "project", "initiative": "initiative"}
NAME = {"task": "Task", "epic": "Epic", "project": "Project", "initiative": "Initiative"}


def page_of(req) -> tuple[str | None, int]:
    after = req.page.after if req.page.HasField("after") else None
    limit = req.page.limit if req.page.HasField("limit") else 100
    if not 1 <= limit <= 500:
        raise ApiError(422, "invalid_request", "page.limit: 1 to 500",
                       more={"violations": [{"field": "page.limit", "message": "1 to 500"}]})
    return after, limit


def listed(level: str) -> Callable:
    def call(req, x: Call):
        names = Names(x.c, x.w.id)
        resp = getattr(ps, f"List{NAME[level]}sResponse" if level != "initiative" else "ListInitiativesResponse")()
        after, limit = page_of(req)
        q = dict(level=level, kind=None, category=None, owner=None, doer=None, sprint=None, milestone=None,
                 parent=None, ready=None, mine=False, open=not req.closed, q=None, closed_since=None, project=None)
        if req.HasField("query"):
            q["q"] = req.query
        if req.HasField("category"):
            q["category"] = word(req.category, pr.Category)
            q["open"] = False   # a closed category is asked for by name
        if level in ("task", "epic") and req.HasField("project"):
            q["project"] = names.item(req.project)
        for name in ("epic", "parent_task", "parent_epic"):
            if name in req.DESCRIPTOR.fields_by_name and req.HasField(name):
                q["parent"] = names.item(getattr(req, name))
        if level == "task":
            if req.HasField("sprint"):
                q["sprint"] = names.sprint(req.sprint)
            if req.HasField("kind"):
                q["kind"] = req.kind
            q["ready"] = req.ready or None
            if req.HasField("closed_since"):
                q["closed_since"] = req.closed_since.ToJsonString()
                q["open"] = False
        if level in ("task", "epic") and req.HasField("milestone"):
            q["milestone"] = names.milestone(req.milestone)
        runs = [q]
        if req.HasField("member"):
            handle = names.handle(req.member)
            me = x.c.execute("SELECT handle FROM members WHERE id = ?", (x.p.member_id,)).fetchone()[0]
            runs = [{**q, "mine": True}] if handle == me else [{**q, "owner": handle}, {**q, "doer": handle}]
        pages = [v1_items.list_items(**r, after=after, limit=limit, w=x.w, p=x.p, c=x.c) for r in runs]
        got = {i.id: i for pg in pages for i in pg.items}
        rows = list(got.values())
        if len(pages) > 1 and q["q"] is None:   # owner's and doer's, merged in the one order
            rows.sort(key=lambda i: (i.rank, number(i.id)))
        more = any(pg.next for pg in pages) or len(rows) > limit
        rows = rows[:limit]
        t = Typed(x.c, rows)
        getattr(resp, LIST_FIELDS[level]).extend(t.of(i) for i in rows)
        resp.linked.CopyFrom(summaries(x, *getattr(resp, LIST_FIELDS[level])))
        if more and rows and q["q"] is None:
            resp.page.next = rows[-1].id
        return resp
    return call


def got(level: str) -> Callable:
    def call(req, x: Call):
        res, linked = one(x, level, found(x, level, Names(x.c, x.w.id).item(getattr(req, REF_FIELD[level]))))
        return getattr(ps, f"Get{NAME[level]}Response")(**{REF_FIELD[level]: res, "linked": linked})
    return call


def created(level: str) -> Callable:
    def call(req, x: Call):
        names = Names(x.c, x.w.id)
        msg = getattr(req, REF_FIELD[level])
        fields = v1_fields(names, level, msg, given(msg, EVERY), creating=True)
        relates = fields.pop("relates", None)
        fields.pop("duplicates", None)
        if level in ("task", "epic"):
            project = v1_items.item_row(x.c, x.w, names.item(req.project))
            if project["level"] != "project":
                raise not_found("project")
            if "parent" in fields:
                under = v1_items.item_row(x.c, x.w, fields["parent"])
                if under["project_id"] != project["id"]:
                    raise ApiError(400, "invalid_request", f"{under['ref']} is in another project, not "
                                                           f"{project['ref']}")
            else:
                fields["parent"] = f"item_{project['id']}"
        if level == "task" and msg.HasField("epic") and msg.HasField("parent_task"):
            raise ApiError(400, "invalid_request", "a task goes under an epic or another task, not both")
        if req.HasField("state"):
            fields["state"] = req.state
        if level == "project" and msg.HasField("source"):
            return connected(req, x, names, fields)
        out = as_item(v1_items.new_item(body(NewItem, level=level, **fields), idempotency_key=None,
                                        w=x.w, p=x.p, c=x.c))
        if relates:
            out = v1_items.edit_item(out.id, body(ItemChanges, relates=relates), if_match=None, w=x.w, p=x.p, c=x.c)
        res, linked = one(x, level, out)
        return getattr(ps, f"Create{NAME[level]}Response")(**{REF_FIELD[level]: res, "linked": linked})
    return call


def connected(req, x: Call, names: Names, fields: dict):
    """A project an extension serves (CreateProject with a source): /v1's connect, then the rest of its fields."""
    src = req.project.source
    source = {"extension": src.extension, "open": src.open or "board", "target": json_format.MessageToDict(src.target)}
    made = v1_files.connect_project(body(ConnectProject, key=fields.pop("key", ""), name=fields.pop("title", None),
                                         source=source), w=x.w, p=x.p, c=x.c)
    fields.pop("x", None)
    if fields := {k: v for k, v in fields.items() if v not in (None, [], {})}:
        v1_items.edit_item(made.key, body(ItemChanges, **fields), if_match=None, w=x.w, p=x.p, c=x.c)
    res, linked = one(x, "project", found(x, "project", made.key))
    return ps.CreateProjectResponse(project=res, linked=linked)


def updated(level: str) -> Callable:
    def call(req, x: Call):
        names = Names(x.c, x.w.id)
        it = found(x, level, names.item(getattr(req, REF_FIELD[level])))
        fields = changes(names, level, req, Typed(x.c, [it]))
        out = v1_items.edit_item(it.id, body(ItemChanges, **fields),
                                 if_match=str(req.revision) if req.HasField("revision") else None,
                                 w=x.w, p=x.p, c=x.c)
        res, linked = one(x, level, as_item(out))
        return getattr(ps, f"Update{NAME[level]}Response")(**{REF_FIELD[level]: res, "linked": linked})
    return call


def deleted(level: str) -> Callable:
    def call(req, x: Call):
        it = found(x, level, Names(x.c, x.w.id).item(getattr(req, REF_FIELD[level])))
        if level == "project" and x.c.execute("SELECT 1 FROM project_sources WHERE item_id = ?",
                                              (number(it.id),)).fetchone():
            v1_files.disconnect_project(it.ref, w=x.w, p=x.p, c=x.c)   # an extension's: off the panes
        else:
            v1_items.delete_item(it.id, w=x.w, p=x.p, c=x.c)
        return getattr(ps, f"Delete{NAME[level]}Response")()
    return call


def transitioned(level: str) -> Callable:
    def call(req, x: Call):
        names = Names(x.c, x.w.id)
        it = found(x, level, names.item(getattr(req, REF_FIELD[level])))
        move = MoveOut.model_validate(v1_items.move_item(it.id, body(
            NewMove, to=req.to, reason=req.reason if req.HasField("reason") else None,
            outcome=word(req.outcome, pr.Outcome) or None,
            duplicate_of=names.item(req.duplicate_of) if req.HasField("duplicate_of") else None),
            idempotency_key=None, w=x.w, p=x.p, c=x.c))
        if req.HasField("evidence"):   # what shows it, kept on the move as an outside event's link is
            with core_db.transaction(x.c):
                x.c.execute("UPDATE item_moves SET evidence = ? WHERE id = ?",
                            (core_db.dumps({"url": req.evidence}), number(move.id)))
            move.evidence = {"url": req.evidence}
        res, _ = again(x, level, number(it.id))
        made = Moves(x.c, [move]).move(move)
        return getattr(ps, f"Transition{NAME[level]}Response")(**{REF_FIELD[level]: res}, move=made,
                                                                linked=summaries(x, res, made))
    return call


def ranked(level: str) -> Callable:
    def call(req, x: Call):
        names = Names(x.c, x.w.id)
        it = found(x, level, names.item(getattr(req, REF_FIELD[level])))
        out = v1_items.rank_item(it.id, body(RankChange, before=names.item(req.before) if req.HasField("before") else None,
                                             after=names.item(req.after) if req.HasField("after") else None),
                                 w=x.w, p=x.p, c=x.c)
        res, linked = one(x, level, as_item(out))
        return getattr(ps, f"Rank{NAME[level]}Response")(**{REF_FIELD[level]: res, "linked": linked})
    return call


def discussed(level: str) -> Callable:
    def call(req, x: Call):
        it = found(x, level, Names(x.c, x.w.id).item(getattr(req, REF_FIELD[level])))
        v1_items.item_thread(it.id, w=x.w, p=x.p, c=x.c)
        res, linked = again(x, level, number(it.id))
        return getattr(ps, f"Discuss{NAME[level]}Response")(**{REF_FIELD[level]: res, "linked": linked})
    return call


def MoveTask(req: ps.MoveTaskRequest, x: Call) -> ps.MoveTaskResponse:
    """/v1's item PATCH with `project` (MB-625): the same id, a ref there, the old one still opening it."""
    names = Names(x.c, x.w.id)
    it = found(x, "task", names.item(req.task))
    fields = {"project": names.item(req.to), **({"parent": names.item(req.epic)} if req.HasField("epic") else {})}
    out = v1_items.edit_item(it.id, body(ItemChanges, **fields), if_match=revision(req), w=x.w, p=x.p, c=x.c)
    res, linked = one(x, "task", as_item(out))
    return ps.MoveTaskResponse(task=res, linked=linked)


def MoveEpic(req: ps.MoveEpicRequest, x: Call) -> ps.MoveEpicResponse:
    """MoveTask's, for an epic: every task under it goes with it (MB-625)."""
    names = Names(x.c, x.w.id)
    it = found(x, "epic", names.item(req.epic))
    out = v1_items.edit_item(it.id, body(ItemChanges, project=names.item(req.to)), if_match=revision(req),
                             w=x.w, p=x.p, c=x.c)
    res, linked = one(x, "epic", as_item(out))
    return ps.MoveEpicResponse(epic=res, linked=linked)


def revision(req) -> str | None:
    """A move's `revision`, as /v1's If-Match: a stale one is refused (409)."""
    return str(req.revision) if req.HasField("revision") else None


# ---------------------------------------------------------------- projects' own


def ArchiveProject(req: ps.ArchiveProjectRequest, x: Call) -> ps.ArchiveProjectResponse:
    it = found(x, "project", Names(x.c, x.w.id).item(req.project))
    v1_files.archive_project(it.ref, w=x.w, p=x.p, c=x.c)
    res, linked = again(x, "project", number(it.id))
    return ps.ArchiveProjectResponse(project=res, linked=linked)


def RestoreProject(req: ps.RestoreProjectRequest, x: Call) -> ps.RestoreProjectResponse:
    it = found(x, "project", Names(x.c, x.w.id).item(req.project))
    v1_files.restore_project(it.ref, w=x.w, p=x.p, c=x.c)
    res, linked = again(x, "project", number(it.id))
    return ps.RestoreProjectResponse(project=res, linked=linked)


def ListProjects(req: ps.ListProjectsRequest, x: Call) -> ps.ListProjectsResponse:
    # /v1's list (project_sources.listing), each with its item and where its board comes from, in one statement
    rows = [dict(r) for r in x.c.execute(
        f"""SELECT i.*, s.item_id AS source_of, s.extension AS source_extension, s.open AS source_open,
                   s.target AS source_target
            FROM items i LEFT JOIN project_sources s ON s.item_id = i.id
            WHERE i.workspace_id = ? AND i.level = 'project' AND i.archived_at IS {'NOT NULL' if req.archived else 'NULL'}
            ORDER BY i.ref""", (x.w.id,))]
    sources = {r["id"]: (r["source_extension"], r["source_open"], r["source_target"]) if r["source_of"] else None
               for r in rows}
    items = v1_items.items_out(x.c, [{k: v for k, v in r.items() if not k.startswith("source_")} for r in rows],
                               x.p.member_id)
    t = Typed(x.c, items, sources)
    projects = [t.project(i) for i in items]
    return ps.ListProjectsResponse(projects=projects, linked=summaries(x, *projects))


# ---------------------------------------------------------------- moves


class Moves:
    """Today's moves as typed ones: their items' levels and kinds, and who made them, in a fixed number of queries."""

    def __init__(self, c, moves: list[MoveOut]):
        self.c = c
        items = sorted({number(m.item) for m in moves})
        rows = c.execute(f"SELECT id, level, kind, workspace_id FROM items WHERE id IN ({marks(items)})",
                         items).fetchall() if items else []
        self.items = {r[0]: (r[1], r[2]) for r in rows}
        self.ws = {r[0]: r[3] for r in rows}
        # a move to another project (MB-625): the projects its refs before and after are under, by their keys
        keys = sorted({ref_key(ref) for m in moves for ref in (m.from_ref, m.to_ref) if ref})
        self.projects = {(r[1], r[2]): r[0] for r in c.execute(
            f"SELECT id, workspace_id, ref FROM items WHERE level = 'project' AND ref IN ({marks(keys)})",
            keys)} if keys else {}
        handles = sorted({m.by for m in moves if m.by})
        self.by = {r[1]: r[0] for r in c.execute(
            f"SELECT id, handle FROM members WHERE handle IN ({marks(handles)})", handles)} if handles else {}
        self.typed = Typed(c, [])

    def move(self, m: MoveOut) -> pr.Move:
        n = number(m.item)
        level, kind = self.items.get(n, ("task", ""))
        out = pr.Move(id=ids_pb2.MoveId(value=m.id), at=stamp(m.at),
                      to_state=pr.State(kind=kind, name=m.to_state,
                                        category=enum_of(m.to_category, pr.Category, "CATEGORY")))
        self.typed.levels[n] = level
        out.item.CopyFrom(self.typed.item_ref(n))
        if m.from_state:
            out.from_state.CopyFrom(pr.State(kind=kind, name=m.from_state,
                                             category=enum_of(m.from_category, pr.Category, "CATEGORY")))
        if m.by and m.by in self.by:
            out.by.CopyFrom(self.typed.member(self.by[m.by]))
        if m.reason:
            out.reason = m.reason
        ev = dict(m.evidence or {})
        if url := ev.pop("url", None):
            out.evidence = url
        if event := ev.pop("event", None):
            out.event = event
        if ev:
            out.detail.update(ev)
        if m.undone_at:
            out.undone_at.CopyFrom(stamp(m.undone_at))
        if m.undo_of:
            out.undo_of.value = m.undo_of
        if m.from_ref:
            out.old_ref = m.from_ref
        for ref, field in ((m.from_ref, "from_project"), (m.to_ref, "to_project")):
            if ref and (pid := self.projects.get((self.ws.get(n), ref_key(ref)))) is not None:
                getattr(out, field).value = f"project_{pid}"
        return out


def ref_key(ref: str) -> str:
    """A ref's project key: MB-12's MB."""
    return ref.rpartition("-")[0] or ref


def ListMoves(req: ps.ListMovesRequest, x: Call) -> ps.ListMovesResponse:
    which = req.WhichOneof("item")
    it = found(x, which, Names(x.c, x.w.id).item(getattr(req, which)))
    moves = v1_items.evidence(it.id, w=x.w, p=x.p, c=x.c)
    m = Moves(x.c, moves)
    out = [m.move(o) for o in moves]
    return ps.ListMovesResponse(moves=out, linked=summaries(x, *out))


def UndoMove(req: ps.UndoMoveRequest, x: Call) -> ps.UndoMoveResponse:
    out = v1_items.undo_move(req.move.value, w=x.w, p=x.p, c=x.c)
    m = Moves(x.c, [out])
    back = m.move(out)
    return ps.UndoMoveResponse(move=back, linked=summaries(x, back))


# ---------------------------------------------------------------- sprints and milestones


def sprint_pb(s: SprintOut) -> pr.Sprint:
    return pr.Sprint(id=ids_pb2.SprintId(value=s.id), name=s.name, team=s.team, start=day(s.start),
                     finish=day(s.finish))


def ListSprints(req: ps.ListSprintsRequest, x: Call) -> ps.ListSprintsResponse:
    got = v1_items.list_sprints(req.team if req.HasField("team") else None, w=x.w, p=x.p, c=x.c)
    return ps.ListSprintsResponse(sprints=[sprint_pb(s) for s in got])


def CreateSprint(req: ps.CreateSprintRequest, x: Call) -> ps.CreateSprintResponse:
    s = req.sprint
    for name in ("start", "finish"):
        if not s.HasField(name):
            raise ApiError(422, "invalid_request", f"sprint.{name}: its {'first' if name == 'start' else 'last'} day")
    out = v1_items.new_sprint(body(NewSprint, team=s.team, name=s.name, start=ymd(s.start, "sprint.start"),
                                        finish=ymd(s.finish, "sprint.finish")),
                              w=x.w, p=x.p, c=x.c)
    return ps.CreateSprintResponse(sprint=sprint_pb(out), linked=common_pb2.Linked())


def milestones(x: Call, got: list[MilestoneOut]) -> tuple[list[pr.Milestone], common_pb2.Linked]:
    keys = sorted({m.project for m in got})
    projects = {r[1]: r[0] for r in x.c.execute(
        f"SELECT id, ref FROM items WHERE workspace_id = ? AND level = 'project' AND ref IN ({marks(keys)})",
        (x.w.id, *keys))} if keys else {}
    t = Typed(x.c, [])
    out = []
    for m in got:
        ms = pr.Milestone(id=ids_pb2.MilestoneId(value=f"ms_{number(m.id)}"), title=m.title, slug=m.slug)
        if m.project in projects:
            ms.project.CopyFrom(t.item_id(projects[m.project], "project"))
        for name in ("target", "deadline"):
            if getattr(m, name):
                getattr(ms, name).CopyFrom(day(getattr(m, name)))
        for name in ("why", "body"):
            if getattr(m, name) is not None:
                setattr(ms, name, getattr(m, name))
        out.append(ms)
    return out, summaries(x, *out)


def ListMilestones(req: ps.ListMilestonesRequest, x: Call) -> ps.ListMilestonesResponse:
    project = Names(x.c, x.w.id).item(req.project) if req.HasField("project") else None
    out, linked = milestones(x, v1_items.list_milestones(project, w=x.w, p=x.p, c=x.c))
    return ps.ListMilestonesResponse(milestones=out, linked=linked)


def CreateMilestone(req: ps.CreateMilestoneRequest, x: Call) -> ps.CreateMilestoneResponse:
    m = req.milestone
    made = v1_items.new_milestone(body(
        NewMilestone, project=Names(x.c, x.w.id).item(req.project), slug=m.slug, title=m.title,
        target=ymd(m.target, "milestone.target") if m.HasField("target") else None,
        deadline=ymd(m.deadline, "milestone.deadline") if m.HasField("deadline") else None,
        why=m.why if m.HasField("why") else None, body=m.body if m.HasField("body") else None), w=x.w, p=x.p, c=x.c)
    out, linked = milestones(x, [made])
    return ps.CreateMilestoneResponse(milestone=out[0], linked=linked)


# ---------------------------------------------------------------- files


def change_pb(op: dict) -> pr.FileChange:
    name = "OP_" + op["op"].upper().replace(".", "_")
    out = pr.FileChange(op=pr.FileChange.Op.Value(name) if name in pr.FileChange.Op.keys() else 0)
    for name in ("ref", "slug", "name", "to"):
        if op.get(name):
            setattr(out, name, op[name])
    if op.get("level"):
        out.level = pr.Kind.Level.Value("LEVEL_" + op["level"].upper())
    if op.get("outcome"):
        out.outcome = enum_of(op["outcome"], pr.Outcome, "OUTCOME")
    if op.get("fields"):
        out.fields.update(json.loads(json.dumps(op["fields"], default=str)))   # (a file's dates are dates)
    out.sprints.extend(op.get("sprints") or [])
    return out


def applied(resp_cls, file, out: dict, saved: bool):
    return resp_cls(file=file, changes=[change_pb(o) for o in out["operations"]], saved=saved,
                    created={k: v for k, v in (out.get("created") or {}).items() if v}, linked=common_pb2.Linked())


def project_key(x: Call, ref: pr.ProjectRef) -> str:
    """A project's key: as given, or its id's project's."""
    if ref.WhichOneof("kind") == "key":
        return ref.key
    return found(x, "project", f"item_{number(ref.id.value)}").ref


def GetProjectFile(req: ps.GetProjectFileRequest, x: Call) -> ps.GetProjectFileResponse:
    out = v1_files.get_project_file(project_key(x, req.project), Response(), w=x.w, p=x.p, c=x.c)
    return ps.GetProjectFileResponse(file=pr.ProjectFile(key=out.project, text=out.text, revision=out.revision),
                                     linked=common_pb2.Linked())


def UpdateProjectFile(req: ps.UpdateProjectFileRequest, x: Call) -> ps.UpdateProjectFileResponse:
    key = project_key(x, req.project)
    out = v1_files.put_project_file(key, body(ProjectFileIn, text=req.text), Response(),
                                    if_match=str(req.revision) if req.HasField("revision") else None,
                                    dry_run=req.dry_run, w=x.w, p=x.p, c=x.c)
    return applied(ps.UpdateProjectFileResponse, pr.ProjectFile(key=out["project"], text=out["text"],
                                                                revision=out["revision"]), out, not req.dry_run)


def GetWorkspaceFile(req: ps.GetWorkspaceFileRequest, x: Call) -> ps.GetWorkspaceFileResponse:
    out = v1_files.get_workspace_file(Response(), w=x.w, p=x.p, c=x.c)
    return ps.GetWorkspaceFileResponse(file=pr.WorkspaceFile(text=out.text, revision=out.revision),
                                       linked=common_pb2.Linked())


def UpdateWorkspaceFile(req: ps.UpdateWorkspaceFileRequest, x: Call) -> ps.UpdateWorkspaceFileResponse:
    out = v1_files.put_workspace_file(body(ProjectFileIn, text=req.text), Response(),
                                      if_match=str(req.revision) if req.HasField("revision") else None,
                                      dry_run=req.dry_run, w=x.w, p=x.p, c=x.c)
    return applied(ps.UpdateWorkspaceFileResponse, pr.WorkspaceFile(text=out["text"], revision=out["revision"]), out,
                   not req.dry_run)


IMPLS: dict[str, Callable] = {}
for _level in LEVELS:
    _svc, _n = f"{NAME[_level]}Service", NAME[_level]
    _plural = "Initiatives" if _level == "initiative" else f"{_n}s"
    IMPLS.update({f"{_svc}.List{_plural}": listed(_level), f"{_svc}.Get{_n}": got(_level),
                  f"{_svc}.Create{_n}": created(_level), f"{_svc}.Update{_n}": updated(_level),
                  f"{_svc}.Delete{_n}": deleted(_level), f"{_svc}.Transition{_n}": transitioned(_level),
                  f"{_svc}.Rank{_n}": ranked(_level), f"{_svc}.Discuss{_n}": discussed(_level)})
IMPLS["ProjectService.ListProjects"] = ListProjects
IMPLS.update({f"{svc}.{fn.__name__}": fn for svc, fns in (
    ("TaskService", (MoveTask,)), ("EpicService", (MoveEpic,)), ("ProjectService", (ArchiveProject, RestoreProject)),
    ("MoveService", (ListMoves, UndoMove)),
    ("SprintService", (ListSprints, CreateSprint)), ("MilestoneService", (ListMilestones, CreateMilestone)),
    ("ProjectFileService", (GetProjectFile, UpdateProjectFile)),
    ("WorkspaceFileService", (GetWorkspaceFile, UpdateWorkspaceFile))) for fn in fns})
