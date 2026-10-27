"""Projects on /v1 (docs/dev/projects.md section 7; MB-14): items, moves, rank, sprints, milestones.

Members and agents read and change items; guests only read; nodes neither. State changes only by a
move, and each move is in the item's evidence log, undoable. Changes go out as events (item.created,
item.updated, item.moved) for the whole workspace.
"""

from __future__ import annotations

import re
import sqlite3

from fastapi import APIRouter, Depends, Header, Query, Response

from .. import answer, audit
from .. import db as core_db
from .. import projects as pj
from .. import refs as refs_, text_refs
from ..project_evidence import after_move
from .common import ApiError, Workspace, conn, decode, encode, iso, moment, not_found, workspace
from .conversations import actor, core, once, posts_out, threads_out
from .models import (ItemChanges, ItemOut, ItemThreadOut, MilestoneOut, MoveOut, NewItem, NewMilestone, NewMove,
                     NewSprint, Page, PostInThread, RankChange, SprintOut, TextRefOut)

router = APIRouter()


def marks(ids) -> str:
    return ",".join("?" * len(ids))


NUMBER = re.compile(r"(?:([A-Za-z][A-Za-z0-9]*)-)?(\d+)")


def like(word: str) -> str:
    """A LIKE pattern for a word anywhere, its own % and _ taken literally."""
    return "%" + word.replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_") + "%"


def search(q: str) -> tuple[list[str], list, str, list]:
    """Task search (James, thread 2141 [4470]: the CLI's `pointman tasks search` and the apps' inline menu).
    A number, or a ref (MB-28), matches refs by their characters as typed: MB-28 itself first, then
    MB-280 to MB-289 and so on. Words match titles, refs, labels and bodies, each word somewhere. Open
    items come first; then, for words, those with more of them in the title, then the latest changed.
    Returns (where, args, order by, its args)."""
    q = q.strip()
    open_first = f"CASE WHEN i.category IN ({marks(pj.OPEN)}) THEN 0 ELSE 1 END"
    number = NUMBER.fullmatch(q)
    if number:
        key, n = number.group(1), number.group(2)
        if key:       # MB-28: that ref (or the item that had it, MB-625), then the ones it starts (MB-280...)
            ref = f"{key.upper()}-{n}"
            past = "i.id IN (SELECT r.item_id FROM item_refs r WHERE r.workspace_id = i.workspace_id AND r.ref = ?)"
            return ([f"(UPPER(i.ref) LIKE ? OR {past})"], [f"{ref}%", ref],
                    f"CASE WHEN UPPER(i.ref) = ? OR {past} THEN 0 ELSE 1 END, {open_first}, LENGTH(i.ref), i.ref, i.id",
                    [ref, ref, *pj.OPEN])
        where, args, exact = "i.ref LIKE ?", f"%-{n}%", ("i.ref LIKE ?", f"%-{n}")   # 28: MB-28, any project's 28…
        return ([where], [args], f"CASE WHEN {exact[0]} THEN 0 ELSE 1 END, {open_first}, LENGTH(i.ref), i.ref, i.id",
                [exact[1], *pj.OPEN])
    words = re.findall(r"\w+", q.lower())[:8]
    if not words:
        return [], [], "i.rank, i.id", []
    where, args, in_title = [], [], []
    for w in words:
        where.append("(i.title ILIKE ? OR COALESCE(i.ref, '') ILIKE ? OR COALESCE(i.labels, '') ILIKE ? "
                     "OR COALESCE(i.body, '') ILIKE ?)")
        args += [like(w)] * 4
        in_title.append("CASE WHEN i.title ILIKE ? THEN 1 ELSE 0 END")
    order = f"{open_first}, ({' + '.join(in_title)}) DESC, i.updated_at DESC, i.id"
    return where, args, order, [*pj.OPEN, *(like(w) for w in words)]


def writer(w: Workspace, p) -> None:
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests read projects; members and agents change them")


def errors(fn):
    """Core's project errors in /v1's shape."""
    try:
        return fn()
    except pj.Conflict as e:
        raise ApiError(409, "conflict", f"{e} (revision {e.revision})", {"ETag": str(e.revision)}) from None
    except pj.ProjectError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    except LookupError as e:
        raise ApiError(404, "not_found", str(e)) from None


def item_row(c: sqlite3.Connection, w: Workspace, key: str) -> dict:
    try:
        return pj.item(c, w.id, key)
    except LookupError:
        raise not_found("item") from None


def member_id(c: sqlite3.Connection, w: Workspace, handle: str | None) -> int | None:
    if not handle:
        return None
    row = c.execute("""SELECT m.id FROM members m JOIN workspace_members wm ON wm.member_id = m.id
                       WHERE wm.workspace_id = ? AND m.handle = ?""", (w.id, handle.lstrip("@").lower())).fetchone()
    if row is None:
        raise ApiError(400, "invalid_request", f"no member @{handle.lstrip('@')} in this workspace")
    return row[0]


def sprint_id(c: sqlite3.Connection, w: Workspace, name: str | None) -> int | None:
    if not name:
        return None
    row = c.execute("SELECT id FROM sprints WHERE workspace_id = ? AND name = ? ORDER BY id DESC", (w.id, name)).fetchone()
    if row is None:
        raise ApiError(400, "invalid_request", f"no sprint {name!r}")
    return row[0]


def milestone_id(c: sqlite3.Connection, project_id: int | None, slug: str | None) -> int | None:
    if not slug:
        return None
    row = c.execute("SELECT id FROM milestones WHERE project_id = ? AND slug = ?", (project_id, slug)).fetchone()
    if row is None:
        raise ApiError(400, "invalid_request", f"no milestone {slug!r} in this project")
    return row[0]


def items_out(c: sqlite3.Connection, rows: list[dict], reader: int | None = None) -> list[ItemOut]:
    """In a fixed number of queries, however many items."""
    if not rows:
        return []
    answer.items(rows)     # (for a typed answer's: answer.py)
    ids = [r["id"] for r in rows]
    people: dict[int, dict[str, list[str]]] = {}
    for r in c.execute(f"""SELECT p.item_id, p.role, m.handle FROM item_people p JOIN members m ON m.id = p.member_id
                           WHERE p.item_id IN ({marks(ids)}) ORDER BY m.handle""", ids):
        people.setdefault(r["item_id"], {}).setdefault(r["role"], []).append(r["handle"])
    rels: dict[int, dict[str, list[str]]] = {}
    for r in c.execute(f"""SELECT l.item_id, l.kind, l.url, t.id AS tid, t.ref FROM item_links l
                           LEFT JOIN items t ON t.id = l.target_id WHERE l.item_id IN ({marks(ids)}) ORDER BY l.id""", ids):
        rels.setdefault(r["item_id"], {}).setdefault(r["kind"], []).append(
            r["url"] if r["kind"] == "link" else (r["ref"] or f"item_{r['tid']}"))
    who = [r[k] for r in rows for k in ("owner_id", "lead_id") if r[k]]
    owners = {r[0]: r[1] for r in c.execute(f"SELECT id, handle FROM members WHERE id IN ({marks(who)})", who)} \
        if who else {}
    projects = {r[0]: r[1] for r in c.execute(
        f"SELECT id, ref FROM items WHERE id IN ({marks(ids)})", [r["project_id"] for r in rows])} \
        if any(r["project_id"] for r in rows) else {}
    sprints = {r[0]: r[1] for r in c.execute(
        f"SELECT id, name FROM sprints WHERE id IN ({marks(ids)})", [r["sprint_id"] for r in rows])} \
        if any(r["sprint_id"] for r in rows) else {}
    milestones = {r[0]: r[1] for r in c.execute(
        f"SELECT id, slug FROM milestones WHERE id IN ({marks(ids)})", [r["milestone_id"] for r in rows])} \
        if any(r["milestone_id"] for r in rows) else {}
    progress = _progress(c, rows)
    working = _working(c, rows)
    started = _started(c, rows)
    posts = pj.post_counts(c, ids)
    found = text_refs.load(c, "item", ids)
    named = refs_.Refs(c, rows[0]["workspace_id"], reader)   # without a reader, DMs' threads and posts stay closed
    for fs in found.values():
        for f in fs:
            named.want(f["kind"], f["target"])
    if found:
        named.resolve()
    kinds: dict[tuple[int, str], dict] = {}
    out = []
    for r in rows:
        k = kinds.get((r["workspace_id"], r["kind"]))
        if k is None:
            try:
                k = kinds[(r["workspace_id"], r["kind"])] = pj.kind(c, r["workspace_id"], r["kind"])
            except pj.ProjectError:
                k = {"done_when": [], "stale_after": None}
        attention = pj.attention(c, r, pj.days(k.get("stale_after")))
        if working.get(r["id"]):
            attention.append("working")
        out.append(ItemOut(
            id=encode("item", r["id"]), ref=r["ref"], slug=r["slug"], level=r["level"], kind=r["kind"], title=r["title"], body=r["body"],
            state=r["state"], category=r["category"], outcome=r["outcome"], held=r["held"],
            owner=owners.get(r["owner_id"]), lead=owners.get(r["lead_id"]), team=r["team"], goal=r["goal"], doers=people.get(r["id"], {}).get("doer", []),
            reviewers=people.get(r["id"], {}).get("reviewer", []), parent=encode("item", r["parent_id"]),
            project=projects.get(r["project_id"]), sprint=sprints.get(r["sprint_id"]),
            milestone=milestones.get(r["milestone_id"]), needs=rels.get(r["id"], {}).get("needs", []),
            relates=rels.get(r["id"], {}).get("relates", []), duplicates=rels.get(r["id"], {}).get("duplicates", []),
            links=rels.get(r["id"], {}).get("link", []),
            done_when=core_db.loads(r["done_when"]) or k.get("done_when") or [], priority=r["priority"],
            estimate=r["estimate"], start=r["start"], target=r["target"], deadline=r["deadline"], why=r["why"], appetite=r["appetite"],
            hill=r["hill"], labels=core_db.loads(r["labels"]) or [], rank=r["rank"], x=core_db.loads(r["extra"]) or {},
            body_refs=[TextRefOut(at=[f["start"], f["stop"]], written=f["written"],
                                  ref=named.named(f["kind"], f["target"], f["written"])) for f in found.get(r["id"], [])],
            attention=attention, ready=r["category"] in pj.OPEN and not r["held"] and "blocked" not in attention,
            auto=bool(r["auto"]), post_count=posts.get(r["id"], 0),
            working=sorted(working.get(r["id"], ())), progress=progress.get(r["id"]),
            thread=encode("thread", r["thread_id"]), channel=encode("channel", r["channel_id"]),
            revision=r["revision"], created_at=iso(r["created_at"]), updated_at=iso(r["updated_at"]),
            started_at=iso(started.get(r["id"])), closed_at=iso(r["closed_at"]), archived_at=iso(r["archived_at"])))
    return out


def _progress(c: sqlite3.Connection, rows: list[dict]) -> dict[int, dict[str, int]]:
    """Epics: the tasks under them, however deep; projects: their tasks; initiatives: their projects.
    By category, in a fixed number of queries."""
    out: dict[int, dict[str, int]] = {}
    epics = [r["id"] for r in rows if r["level"] == "epic"]
    if epics:
        for root, cat, n in c.execute(
                f"""WITH RECURSIVE tree(root, id, depth) AS (
                        SELECT parent_id, id, 1 FROM items WHERE parent_id IN ({marks(epics)})
                        UNION ALL SELECT t.root, i.id, t.depth + 1 FROM items i JOIN tree t ON i.parent_id = t.id
                        WHERE t.depth < 50)
                    SELECT t.root, i.category, COUNT(*) FROM tree t JOIN items i ON i.id = t.id
                    WHERE i.level = 'task' GROUP BY t.root, i.category""", epics):
            out.setdefault(root, {})[cat] = n
    for level, col, under in (("project", "project_id", "task"), ("initiative", "parent_id", "project")):
        ids = [r["id"] for r in rows if r["level"] == level]
        if ids:
            for root, cat, n in c.execute(f"""SELECT {col}, category, COUNT(*) FROM items WHERE {col} IN ({marks(ids)})
                                             AND level = ? GROUP BY {col}, category""", (*ids, under)):
                out.setdefault(root, {})[cat] = n
    for r in rows:
        if r["level"] != "task":
            out.setdefault(r["id"], {})
    return out


STARTED = ("active", "review", "done")


def _started(c: sqlite3.Connection, rows: list[dict]) -> dict[int, float]:
    """When work on each item actually began (a Gantt bar's real left end; closed_at is its right):
    its first move to active, review or done that wasn't undone, else when it was made, if it was made
    active or in review (its first move left one of those, or it has no moves and is in one)."""
    made_in: dict[int, str | None] = {}
    out: dict[int, float] = {}
    for m in c.execute(f"""SELECT item_id, from_category, to_category, undone_at, undo_of, at FROM item_moves
                           WHERE item_id IN ({marks(rows)}) AND to_ref IS NULL ORDER BY item_id, id""",
                       [r["id"] for r in rows]):   # a move to another project (to_ref, MB-625) didn't start it
        made_in.setdefault(m["item_id"], m["from_category"])
        if m["to_category"] in STARTED and m["undone_at"] is None and m["undo_of"] is None:
            out.setdefault(m["item_id"], m["at"])
    for r in rows:
        if made_in.get(r["id"], r["category"]) in ("active", "review"):
            out[r["id"]] = r["created_at"]
    return out


def _working(c: sqlite3.Connection, rows: list[dict]) -> dict[int, set[str]]:
    """Who's at work on each item now: a live run in its thread, or one that changed it (item_runs)."""
    out: dict[int, set[str]] = {}
    ids = [r["id"] for r in rows]
    for iid, handle in c.execute(f"""SELECT ir.item_id, m.handle FROM item_runs ir JOIN agent_runs r ON r.id = ir.run_id
                                     JOIN members m ON m.id = r.member_id
                                     WHERE r.status = 'running' AND ir.item_id IN ({marks(ids)})""", ids):
        out.setdefault(iid, set()).add(handle)
    threads = {r["thread_id"]: r["id"] for r in rows if r["thread_id"]}
    if threads:
        for tid, handle in c.execute(f"""SELECT r.thread_id, m.handle FROM agent_runs r JOIN members m ON m.id = r.member_id
                                         WHERE r.status = 'running' AND r.thread_id IN ({marks(threads)})""",
                                     list(threads)):
            out.setdefault(threads[tid], set()).add(handle)
    return out


def one(c: sqlite3.Connection, w: Workspace, iid: int, reader: int | None = None) -> ItemOut:
    return items_out(c, [pj.item(c, w.id, iid)], reader)[0]


def items_by_id(c: sqlite3.Connection, ids: list[int]) -> dict[int, ItemOut]:
    if not ids:
        return {}
    rows = [dict(r) for r in c.execute(f"SELECT * FROM items WHERE id IN ({marks(ids)})", ids)]
    return {int(i.id[5:]): i for i in items_out(c, rows)}


def move_out(c: sqlite3.Connection, m) -> MoveOut:
    by = c.execute("SELECT handle FROM members WHERE id = ?", (m["by_id"],)).fetchone() if m["by_id"] else None
    return MoveOut(id=encode("move", m["id"]), item=encode("item", m["item_id"]), from_state=m["from_state"],
                   to_state=m["to_state"], from_category=m["from_category"], to_category=m["to_category"],
                   by=by[0] if by else None, reason=m["reason"], evidence=core_db.loads(m["evidence"]), at=iso(m["at"]),
                   undone_at=iso(m["undone_at"]), undo_of=encode("move", m["undo_of"]), from_ref=m["from_ref"],
                   to_ref=m["to_ref"])


def moves_by_id(c: sqlite3.Connection, ids: list[int]) -> dict[int, MoveOut]:
    if not ids:
        return {}
    return {r["id"]: move_out(c, r) for r in c.execute(f"SELECT * FROM item_moves WHERE id IN ({marks(ids)})", ids)}


# ---------------------------------------------------------------- items


@router.get("/workspaces/{ws}/items", response_model=Page[ItemOut], tags=["projects"])
def list_items(project: str | None = None, level: str | None = None, kind: str | None = None,
               category: str | None = None, owner: str | None = None, doer: str | None = None,
               sprint: str | None = None, milestone: str | None = None, parent: str | None = None,
               ready: bool | None = Query(None, description="only open items that aren't held or blocked"),
               mine: bool = Query(False, description="only items you own or do"),
               open: bool = Query(False, description="only open items (not done or cancelled)"),
               q: str | None = Query(None, max_length=200, description="search: a number or ref (MB-28) matches "
                                     "refs as typed, words match titles, refs, labels and bodies; best first, "
                                     "open first, in one page"),
               closed_since: str | None = Query(None, description="ISO 8601: only items closed (done or dropped) "
                                                "since then"),
               after: str | None = None, limit: int = Query(100, ge=1, le=500), w: Workspace = Depends(workspace),
               p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Items in the manual order (rank). Filter by project (key), level, kind, category, owner or doer
    (handle), sprint, milestone (slug), parent; `ready` for what nothing holds up; `mine`; `open`;
    `closed_since`. With `q`, the best matches first instead, in one page. An archived project and its items
    (MB-537) are listed only by its key: `project`, or `parent` under it."""
    where, args = ["i.workspace_id = ?"], [w.id]
    if not project and not parent:
        where.append(pj.LIVE)
    if project:
        where.append("i.project_id = ?")
        args.append(item_row(c, w, project)["id"])
    for col, val in (("i.level", level), ("i.kind", kind), ("i.category", category)):
        if val:
            where.append(f"{col} = ?")
            args.append(val)
    if owner:
        where.append("i.owner_id = ?")
        args.append(member_id(c, w, owner))
    if doer:
        where.append("i.id IN (SELECT item_id FROM item_people WHERE role = 'doer' AND member_id = ?)")
        args.append(member_id(c, w, doer))
    if mine:
        where.append("(i.owner_id = ? OR i.id IN (SELECT item_id FROM item_people WHERE role = 'doer' AND member_id = ?))")
        args += [p.member_id, p.member_id]
    if sprint:
        where.append("i.sprint_id = ?")
        args.append(sprint_id(c, w, sprint))
    if milestone:
        where.append("i.milestone_id IN (SELECT id FROM milestones WHERE slug = ? AND workspace_id = ?)")
        args += [milestone, w.id]
    if parent:
        where.append("i.parent_id = ?")
        args.append(item_row(c, w, parent)["id"])
    if ready:
        where.append(f"""i.category IN ({marks(pj.OPEN)}) AND i.held IS NULL AND NOT EXISTS (
                         SELECT 1 FROM item_links l JOIN items t ON t.id = l.target_id
                         WHERE l.item_id = i.id AND l.kind = 'needs' AND t.category IN ({marks(pj.OPEN)}))""")
        args += [*pj.OPEN, *pj.OPEN]
    if open:
        where.append(f"i.category IN ({marks(pj.OPEN)})")
        args += list(pj.OPEN)
    if (closed := moment("closed_since", closed_since)) is not None:
        where.append("i.closed_at >= ?")
        args.append(closed)
    if q is not None and q.strip():
        found, found_args, order, order_args = search(q)
        rows = [dict(r) for r in c.execute(f"SELECT i.* FROM items i WHERE {' AND '.join(where + found)} "
                                           f"ORDER BY {order} LIMIT ?", (*args, *found_args, *order_args, limit))]
        return Page[ItemOut](items=items_out(c, rows, p.member_id), next=None)
    if after:
        last = item_row(c, w, after)
        where.append("(i.rank > ? OR (i.rank = ? AND i.id > ?))")
        args += [last["rank"], last["rank"], last["id"]]
    rows = [dict(r) for r in c.execute(f"SELECT i.* FROM items i WHERE {' AND '.join(where)} ORDER BY i.rank, i.id "
                                       f"LIMIT ?", (*args, limit + 1))]
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[ItemOut](items=items_out(c, rows, p.member_id), next=encode("item", rows[-1]["id"]) if more else None)


@router.post("/workspaces/{ws}/items", response_model=ItemOut, status_code=201, tags=["projects"])
def new_item(body: NewItem, idempotency_key: str | None = Header(None), w: Workspace = Depends(workspace),
             p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """A new initiative, project (with its key), epic or task (under its parent; it gets the next ref
    in its project)."""
    writer(w, p)
    if body.auto and body.level != "project":
        raise ApiError(400, "invalid_request", "auto mode is a project's")

    def make():
        parent = item_row(c, w, body.parent)["id"] if body.parent else None
        project_id = None
        if parent is not None:
            pr = pj.item(c, w.id, parent)
            project_id = pr["id"] if pr["level"] == "project" else pr["project_id"]
        iid = errors(lambda: pj.create(
            c, w.id, p.member_id, level=body.level, title=body.title, kind_name=body.kind, key=body.key, ref=body.ref,
            state=body.state, parent_id=parent, slug=body.slug, body=body.body, owner_id=member_id(c, w, body.owner),
            lead_id=member_id(c, w, body.lead), team=body.team, goal=body.goal,
            doers=[member_id(c, w, h) for h in body.doers], reviewers=[member_id(c, w, h) for h in body.reviewers],
            needs=[item_row(c, w, n)["id"] for n in body.needs], links=body.links,
            sprint_id=sprint_id(c, w, body.sprint), milestone_id=milestone_id(c, project_id, body.milestone),
            priority=body.priority, estimate=body.estimate, start=body.start, target=body.target, deadline=body.deadline, why=body.why,
            appetite=body.appetite, hill=body.hill, held=body.held, labels=body.labels, done_when=body.done_when,
            extra=body.x, **({"auto": True} if body.auto else {})))
        pj.touched(c, p.member_id, [iid])
        return one(c, w, iid, p.member_id).model_dump()
    return once(c, p, idempotency_key, make)


@router.get("/workspaces/{ws}/items/{item}", response_model=ItemOut, tags=["projects"])
def get_item(item: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """One item, by id (item_412) or ref (MB-14, a project's key)."""
    return items_out(c, [item_row(c, w, item)], p.member_id)[0]


@router.patch("/workspaces/{ws}/items/{item}", response_model=ItemOut, tags=["projects"])
def edit_item(item: str, body: ItemChanges, if_match: str | None = Header(None), w: Workspace = Depends(workspace),
              p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Change an item's fields (never its state: that's a move). With If-Match (its revision), only if
    nobody changed it since; a stale one is 409 conflict, with the current revision. `project` (or a `parent` in
    another project) moves a task or epic there with everything under it, keeping its id (MB-625)."""
    writer(w, p)
    it = item_row(c, w, item)
    sent = body.model_fields_set
    to, parent = None, None    # the project it moves to, and its parent there
    if "project" in sent:
        if not body.project:
            raise ApiError(400, "invalid_request", "project: the key of the project it moves to (GTM)")
        to = item_row(c, w, body.project)
        if to["level"] != "project":
            raise ApiError(400, "invalid_request", f"project: {to['ref']} isn't a project; give a key like GTM")
    if "parent" in sent and body.parent and it["level"] in ("epic", "task"):
        parent = item_row(c, w, body.parent)
        if parent["project_id"] is not None:   # (an initiative isn't in one: update refuses it as a parent)
            there = parent if parent["level"] == "project" else item_row(c, w, parent["project_id"])
            if to is not None and there["id"] != to["id"]:
                raise ApiError(400, "invalid_request", f"parent: {parent['ref']} isn't in {to['ref']}")
            if there["id"] != it["project_id"]:
                to = there                     # a parent in another project moves it there
    if to is not None and to["id"] == it["project_id"]:
        to = None                           # it's there already: only its parent changes, if given
    sent = sent - {"project", "parent"} if to is not None else sent - {"project"}
    changes = {}
    for f in ("title", "kind", "slug", "team", "goal", "body", "priority", "estimate", "start", "target", "deadline", "why", "appetite", "hill", "held",
              "labels", "done_when"):
        if f in sent:
            changes[f] = getattr(body, f)
    if "x" in sent:
        changes["extra"] = body.x
    if "auto" in sent:
        if it["level"] != "project":
            raise ApiError(400, "invalid_request", "auto mode is a project's: set it on the project (its key)")
        changes["auto"] = bool(body.auto)
    if "owner" in sent:
        changes["owner_id"] = member_id(c, w, body.owner)
    if "lead" in sent:
        changes["lead_id"] = member_id(c, w, body.lead)
    if "parent" in sent:
        changes["parent_id"] = item_row(c, w, body.parent)["id"] if body.parent else None
    if "sprint" in sent:
        changes["sprint_id"] = sprint_id(c, w, body.sprint)
    if "milestone" in sent:
        changes["milestone_id"] = milestone_id(c, (to or {}).get("id", it["project_id"]), body.milestone)
    if "channel" in sent:
        if it["level"] != "project":
            raise ApiError(400, "invalid_request", "a project names the channel its items' threads go in")
        cid = decode("channel", body.channel) if body.channel else None
        if cid is not None and not c.execute("""SELECT 1 FROM channels WHERE id = ? AND workspace_id = ?
                                                AND kind = 'channel' AND deleted_at IS NULL""", (cid, w.id)).fetchone():
            raise ApiError(400, "invalid_request", "a channel in this workspace (not a DM)")
        changes["channel_id"] = cid
    people = {r: [member_id(c, w, h) for h in getattr(body, r + "s")] for r in ("doer", "reviewer") if r + "s" in sent}
    people = {k + "s": v for k, v in people.items()}
    relations = {r: [item_row(c, w, x)["id"] for x in getattr(body, r)] for r in ("needs", "relates", "duplicates")
                 if r in sent}
    if "links" in sent:
        relations["links"] = body.links or []
    adding = {"links_add", "links_remove"} & sent
    if adding and "links" in sent:
        raise ApiError(400, "invalid_request", "links replaces them all; links_add and links_remove change some: "
                                               "one or the other")
    revision = int(if_match.strip('"')) if if_match and if_match.strip('"').isdigit() else None
    with core_db.transaction(c):
        if to is not None:
            if revision is not None and revision != it["revision"]:
                raise ApiError(409, "conflict", f"changed since revision {revision}: it's at {it['revision']} "
                                                f"(revision {it['revision']})", {"ETag": str(it["revision"])})
            moved = errors(lambda: pj.transfer(c, it, to, p.member_id,
                                               parent=parent if parent and parent["level"] != "project" else None))
            audit.by(c, p, "item.transfer", encode("item", it["id"]),
                     {"to": to["ref"], "refs": {m["from_ref"]: m["to_ref"] for m in moved}}, w.id)
            it, revision = pj.item(c, w.id, it["id"]), None
        if adding:
            # what it has now, read under its row's lock, so two adding at once both keep theirs (talkext, thread
            # 6914 [16484]: agents add their pages to the tasks they cover)
            c.execute("SELECT id FROM items WHERE id = ? FOR UPDATE", (it["id"],))
            have = [r[0] for r in c.execute("SELECT url FROM item_links WHERE item_id = ? AND kind = 'link' ORDER BY id",
                                            (it["id"],))]
            gone = set(body.links_remove or [])
            relations["links"] = [u for u in dict.fromkeys([*have, *(body.links_add or [])]) if u not in gone]
        errors(lambda: pj.update(c, it, p.member_id, changes, revision=revision, people=people or None,
                                 relations=relations or None))
        pj.touched(c, p.member_id, [it["id"]])
    return one(c, w, it["id"], p.member_id)


@router.delete("/workspaces/{ws}/items/{item}", status_code=204, tags=["projects"])
def delete_item(item: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Delete an item for good: owners and admins only, audited. (Taking it out of a file drops it.)"""
    if w.role not in ("owner", "admin") or p.token_kind != "app":
        raise ApiError(403, "forbidden", "a workspace's owners and admins delete items, through an app")
    it = item_row(c, w, item)
    with core_db.transaction(c):
        errors(lambda: pj.delete(c, it, p))
    return Response(status_code=204)


# ---------------------------------------------------------------- moves, the evidence log, rank


@router.post("/workspaces/{ws}/items/{item}/moves", response_model=MoveOut, status_code=201, tags=["projects"])
def move_item(item: str, body: NewMove, idempotency_key: str | None = Header(None), w: Workspace = Depends(workspace),
              p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """The only way an item's state changes: to a state of its kind, or a category. Logged with who
    and why; closing it sets its outcome. Closed as a duplicate, it names its original: `duplicate_of`, or a
    duplicates link it has already (MB-576; James, thread 2141 [17201])."""
    writer(w, p)
    it = item_row(c, w, item)
    original = item_row(c, w, body.duplicate_of)["id"] if body.duplicate_of else None
    if body.outcome == "duplicate" and original is None and not c.execute(
            "SELECT 1 FROM item_links WHERE item_id = ? AND kind = 'duplicates'", (it["id"],)).fetchone():
        raise ApiError(400, "invalid_request", "a duplicate names its original: duplicate_of, a ref like MB-12")

    def make():
        mid = errors(lambda: pj.move(c, it, body.to, p.member_id, reason=body.reason, outcome=body.outcome,
                                     duplicate_of=original))
        after_move(c, pj.item(c, w.id, it["id"]), p.member_id)   # the last open child closes its parent
        pj.touched(c, p.member_id, [it["id"]])
        return move_out(c, c.execute("SELECT * FROM item_moves WHERE id = ?", (mid,)).fetchone()).model_dump()
    return once(c, p, idempotency_key, make)


@router.post("/workspaces/{ws}/moves/{move}/undo", response_model=MoveOut, status_code=201, tags=["projects"])
def undo_move(move: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Put the item back where that move took it from, if nothing has moved it since."""
    writer(w, p)
    with core_db.transaction(c):
        back = errors(lambda: pj.undo(c, w.id, decode("move", move), p.member_id))
        moved = c.execute("SELECT item_id FROM item_moves WHERE id = ?", (back,)).fetchone()[0]
        after_move(c, pj.item(c, w.id, moved), p.member_id)
        pj.touched(c, p.member_id, [moved])
    return move_out(c, c.execute("SELECT * FROM item_moves WHERE id = ?", (back,)).fetchone())


@router.post("/workspaces/{ws}/items/{item}/thread", response_model=ItemThreadOut, tags=["projects"])
def item_thread(item: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """The item's own thread, made the first time it's asked for (in its project's channel, else
    #projects), titled with its ref: its talk, PRs and agents' runs. Read and reply with the thread routes."""
    it = item_row(c, w, item)
    if it["thread_id"] is None and w.role == "guest":
        raise ApiError(403, "forbidden", "guests read items' threads once someone has started them")
    with core_db.transaction(c):
        tid = pj.thread_for(c, pj.item(c, w.id, it["id"]), p.member_id)
    return ItemThreadOut(item=encode("item", it["id"]), thread=encode("thread", tid))


@router.get("/workspaces/{ws}/items/{item}/posts", response_model=Page[PostInThread], tags=["projects"])
def item_posts(item: str, after: str | None = None, limit: int = Query(50, ge=1, le=200),
               elsewhere: bool = Query(False, description="only posts outside the item's own thread (its card shows "
                                                          "that thread already): post_count counts these"),
               w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
               x=Depends(core)):
    """The posts about an item (create_post's task, /v1's `item`, its own thread's, and those whose text names
    it: MB-618), newest first, each with its thread: in channels, as its card lists them (a DM's post can carry or
    name it, but isn't listed). `next`, passed as `after`, is the page before."""
    it = item_row(c, w, item)
    before = decode("post", after) if after else None
    pairs, args = pj.about([it["id"]])
    rows = c.execute(f"""SELECT m.* FROM ({pairs}) a JOIN messages m ON m.id = a.post_id
                         JOIN items i ON i.id = a.item_id WHERE {pj.LISTED}
                         {"AND " + pj.ELSEWHERE if elsewhere else ""} {"AND m.id < ?" if before else ""}
                         ORDER BY m.id DESC LIMIT ?""",
                     (*args, *([before] if before else []), limit + 1)).fetchall()
    more = len(rows) > limit
    rows = rows[:limit]
    roots = {r["thread_id"] or r["id"] for r in rows}
    threads = {decode("thread", t.id): t for t in threads_out(c, x, p.member_id, c.execute(
        f"SELECT * FROM messages WHERE id IN ({marks(roots)})", list(roots)).fetchall())} if roots else {}
    return Page[PostInThread](items=[PostInThread(post=post, thread=threads[r["thread_id"] or r["id"]])
                                     for r, post in zip(rows, posts_out(c, x, p.member_id, rows))],
                              next=encode("post", rows[-1]["id"]) if more else None)


@router.get("/workspaces/{ws}/items/{item}/evidence", response_model=list[MoveOut], tags=["projects"])
def evidence(item: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Every move the item has made, newest first: who or what moved it, why, on what evidence."""
    it = item_row(c, w, item)
    return [move_out(c, m) for m in c.execute("SELECT * FROM item_moves WHERE item_id = ? ORDER BY id DESC", (it["id"],))]


@router.post("/workspaces/{ws}/items/{item}/rank", response_model=ItemOut, tags=["projects"])
def rank_item(item: str, body: RankChange, w: Workspace = Depends(workspace), p=Depends(actor),
              c: sqlite3.Connection = Depends(conn)):
    """Put an item just before or just after another, in the one manual order boards and backlogs use."""
    writer(w, p)
    it = item_row(c, w, item)
    before = item_row(c, w, body.before) if body.before else None
    after = item_row(c, w, body.after) if body.after else None
    with core_db.transaction(c):
        rank = errors(lambda: pj.rank_near(c, it, before=before, after=after))
        c.execute("UPDATE items SET rank = ?, revision = revision + 1, updated_at = ? WHERE id = ?",
                  (rank, core_db.now(), it["id"]))
        pj.touched(c, p.member_id, [it["id"]])
    return one(c, w, it["id"], p.member_id)


# ---------------------------------------------------------------- sprints and milestones


@router.get("/workspaces/{ws}/sprints", response_model=list[SprintOut], tags=["projects"])
def list_sprints(team: str | None = None, w: Workspace = Depends(workspace), p=Depends(actor),
                 c: sqlite3.Connection = Depends(conn)):
    rows = c.execute(f"SELECT * FROM sprints WHERE workspace_id = ? {'AND team = ?' if team else ''} ORDER BY start",
                     (w.id, team) if team else (w.id,)).fetchall()
    return [SprintOut(id=encode("sprint", r["id"]), team=r["team"], name=r["name"], start=r["start"], finish=r["finish"])
            for r in rows]


@router.post("/workspaces/{ws}/sprints", response_model=SprintOut, status_code=201, tags=["projects"])
def new_sprint(body: NewSprint, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    writer(w, p)
    if why := pj.sprint_dates_problem(body.start, body.finish):
        raise ApiError(400, "invalid_request", why)
    if c.execute("SELECT 1 FROM sprints WHERE workspace_id = ? AND team = ? AND name = ?", (w.id, body.team, body.name)).fetchone():
        raise ApiError(409, "conflict", f"{body.team} already has {body.name!r}")
    sid = c.execute("""INSERT INTO sprints (workspace_id, team, name, start, finish, created_at) VALUES (?, ?, ?, ?, ?, ?)
                       RETURNING id""", (w.id, body.team, body.name, body.start, body.finish, core_db.now())).fetchone()[0]
    return SprintOut(id=encode("sprint", sid), team=body.team, name=body.name, start=body.start, finish=body.finish)


@router.get("/workspaces/{ws}/milestones", response_model=list[MilestoneOut], tags=["projects"])
def list_milestones(project: str | None = None, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn)):
    pid = item_row(c, w, project)["id"] if project else None
    rows = c.execute(f"""SELECT m.*, i.ref AS project_ref FROM milestones m JOIN items i ON i.id = m.project_id
                         WHERE m.workspace_id = ? {'AND m.project_id = ?' if pid else ''} ORDER BY m.target, m.id""",
                     (w.id, pid) if pid else (w.id,)).fetchall()
    return [MilestoneOut(id=encode("milestone", r["id"]), project=r["project_ref"], slug=r["slug"], title=r["title"],
                         target=r["target"], deadline=r["deadline"], why=r["why"], body=r["body"]) for r in rows]


@router.post("/workspaces/{ws}/milestones", response_model=MilestoneOut, status_code=201, tags=["projects"])
def new_milestone(body: NewMilestone, w: Workspace = Depends(workspace), p=Depends(actor),
                  c: sqlite3.Connection = Depends(conn)):
    writer(w, p)
    proj = item_row(c, w, body.project)
    if proj["level"] != "project":
        raise ApiError(400, "invalid_request", "a milestone belongs to a project")
    if c.execute("SELECT 1 FROM milestones WHERE project_id = ? AND slug = ?", (proj["id"], body.slug)).fetchone():
        raise ApiError(409, "conflict", f"{proj['ref']} already has {body.slug!r}")
    mid = c.execute("""INSERT INTO milestones (workspace_id, project_id, slug, title, target, deadline, why, body,
                                              created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                    (w.id, proj["id"], body.slug, body.title, body.target, body.deadline, body.why, body.body,
                     core_db.now())).fetchone()[0]
    return MilestoneOut(id=encode("milestone", mid), project=proj["ref"], slug=body.slug, title=body.title,
                        target=body.target, deadline=body.deadline, why=body.why, body=body.body)
