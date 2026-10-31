"""Projects in core (docs/dev/projects.md, pm's spec; MB-14): one item type for initiatives, projects,
epics and tasks, with status in three parts (the kind's state name, a fixed category, an outcome when
closed), moves as the only way to change state (each logged, with its reason and evidence, and
undoable), a manual order (rank), and dated groups (sprints, milestones).

- **Levels** are fixed and decide what holds what: initiative > project > epic > task (a task under a
  task is a subtask).
- **Kinds** are templates within a level (task, bug, feature…): their states, each mapped onto one of
  CATEGORIES, and when they count as done. The built-in ones are KINDS; a workspace can add or change
  kinds (the `kinds` table).
- **Refs** are global keys: a project's key (`MB`), and `MB-14` for what's in it (or a leading tool's
  own id, `ALA-1893`). Ids (`item_412`) never change; refs can, and a ref an item had stays in `item_refs`, so it
  still opens it after a live ref (MB-625). A ref is handed out once.
- **Moves** are the only way state changes, by hand or on evidence, and each is in `item_moves`. A task or epic
  moved to another project (`transfer`) is in it too, with its refs before and after, its state unchanged.
"""

from __future__ import annotations

import datetime as dt
import json
import re

from ..projects import model as spec
from . import audit, board, db, names

# the model's words are the file syntax's (messageboard/projects, pm's): one list, so a field or a
# state means the same in core, in files and in the tool maps
LEVELS = spec.LEVELS
PARENTS = {"initiative": (), "project": ("initiative",), "epic": ("project", "epic"),   # sub-epics (Spark's umbrellas)
           "task": ("project", "epic", "task")}
CATEGORIES = spec.CATEGORIES
OPEN = spec.OPEN_CATEGORIES
OUTCOMES = spec.OUTCOMES
PRIORITIES = spec.PRIORITIES
HILLS = spec.HILL
REF, KEY, SLUG = spec.REF, spec.KEY, spec.SLUG
KINDS = spec.KINDS

class ProjectError(ValueError):
    pass


SPRINT_YEARS = 10       # a sprint starts and finishes within this many years of today


def sprint_dates_problem(start: str, finish: str, today: dt.date | None = None) -> str | None:
    """Why a sprint can't have these dates, else None: real dates (YYYY-MM-DD), each within SPRINT_YEARS of
    today, the finish on or after the start. The apps draw a sprint's burn-up a day at a time, and one from
    0001 to 9999 was 3.6 million days on the main thread (iobugs, thread 7376)."""
    try:
        first, last = dt.date.fromisoformat(start), dt.date.fromisoformat(finish)
    except (TypeError, ValueError):
        return f"a sprint's dates are real days, like 2026-10-12 (not {start!r} to {finish!r})"
    today = today or dt.date.today()
    today = today.replace(day=min(today.day, 28))      # (a 29 February has none 10 years on)
    early, late = today.replace(year=today.year - SPRINT_YEARS), today.replace(year=today.year + SPRINT_YEARS)
    if not (early <= first <= late and early <= last <= late):
        return f"a sprint starts and finishes within {SPRINT_YEARS} years of today ({early} to {late}), not {start} to {finish}"
    if last < first:
        return "a sprint finishes on or after the day it starts"
    return None


ESTIMATE_MAX = 1000     # an item's estimate is 0 to this (points or hours: no tracker comes near it)


def estimate_problem(value) -> str | None:
    """Why an item can't have this estimate, else None (none is fine): a real number from 0 to ESTIMATE_MAX.
    The apps draw it on the item's card, and 1e19 crashed them (iobugs, thread 7376)."""
    if value is None or board.within(value, 0, ESTIMATE_MAX):
        return None
    return f"estimate: a number from 0 to {ESTIMATE_MAX}"


class Conflict(ProjectError):
    def __init__(self, message: str, revision: int):
        super().__init__(message)
        self.revision = revision


# ---------------------------------------------------------------- kinds


def kind(conn, workspace_id: int, name: str) -> dict:
    """A kind, with its `like` resolved: level, states, done_when, stale_after."""
    asked, seen = name, set()
    spec: dict = {}
    while name and name not in seen:
        seen.add(name)
        row = conn.execute("SELECT spec FROM kinds WHERE workspace_id = ? AND name = ?", (workspace_id, name)).fetchone()
        mine = json.loads(row[0]) if row else KINDS.get(name)
        if mine is None:
            raise ProjectError(f"no kind {name!r}")
        spec = {**mine, **spec}
        name = mine.get("like")
    spec.pop("like", None)
    if spec.get("level") not in LEVELS or not spec.get("states"):
        raise ProjectError(f"kind {asked!r} needs a level and states")
    return spec


def state_for(k: dict, to: str) -> dict:
    """A state of the kind by its name, or the kind's first state in a category."""
    for s in k["states"]:
        if s["name"].lower() == to.lower():
            return s
    for s in k["states"]:
        if s["category"] == to:
            return s
    raise ProjectError(f"no state {to!r} here: " + ", ".join(s["name"] for s in k["states"]))


def first_state(k: dict) -> dict:
    """Where a new item starts: the kind's backlog (or todo) state, else its first."""
    for cat in ("backlog", "todo"):
        for s in k["states"]:
            if s["category"] == cat:
                return s
    return k["states"][0]


# ---------------------------------------------------------------- rank (a fractional order)

DIGITS = "0123456789abcdefghijklmnopqrstuvwxyz"


def between(a: str | None, b: str | None) -> str:
    """A rank strictly between a and b, as a string that sorts between them (None: an open end).
    It never ends in "0", so there's always room on both sides."""
    a = a or ""
    if b is not None and a >= b:
        raise ProjectError("ranks out of order")
    out, i, upper = [], 0, b
    while True:
        da = DIGITS.index(a[i]) if i < len(a) else 0
        db_ = len(DIGITS) if upper is None else (DIGITS.index(upper[i]) if i < len(upper) else 0)
        if da == db_:
            out.append(DIGITS[da])
            i += 1
            continue
        m = (da + db_) // 2
        if m > da:
            out.append(DIGITS[m])
            return "".join(out)
        out.append(DIGITS[da])      # next to each other here: stay level with a and go a place further
        i += 1
        upper = None


def last_rank(conn, workspace_id: int) -> str | None:
    row = conn.execute("SELECT MAX(rank) FROM items WHERE workspace_id = ?", (workspace_id,)).fetchone()
    return row[0]


def rank_near(conn, item: dict, *, before: dict | None = None, after: dict | None = None) -> str:
    """Move an item just before or just after another (in the workspace's one order)."""
    ws = item["workspace_id"]
    if before is not None:
        prev = conn.execute("SELECT MAX(rank) FROM items WHERE workspace_id = ? AND rank < ? AND id != ?",
                            (ws, before["rank"], item["id"])).fetchone()[0]
        return between(prev, before["rank"])
    if after is not None:
        nxt = conn.execute("SELECT MIN(rank) FROM items WHERE workspace_id = ? AND rank > ? AND id != ?",
                           (ws, after["rank"], item["id"])).fetchone()[0]
        return between(after["rank"], nxt)
    raise ProjectError("say before or after which item")


# ---------------------------------------------------------------- items


FIELDS = ("title", "body", "held", "owner_id", "priority", "estimate", "start", "target", "deadline", "why", "appetite",
          "hill", "labels", "done_when", "extra", "sprint_id", "milestone_id", "parent_id", "kind", "slug",
          "lead_id", "team", "goal", "channel_id", "auto")
DATE = re.compile(r"^\d{4}-\d{2}-\d{2}$")


def item(conn, workspace_id: int, key: str | int, *, past: bool = True) -> dict:
    """An item by id (int, or `item_412`) or by ref (`MB-14`, a project's key `MB`). A ref it had before
    (item_refs: it moved to another project, or Linear renamed it, MB-625) finds it too, after live refs, so a
    project key used again wins with its own tasks; `past=False` reads live refs only."""
    if isinstance(key, int) or (isinstance(key, str) and key.startswith("item_") and key[5:].isdigit()):
        row = conn.execute("SELECT * FROM items WHERE id = ? AND workspace_id = ?",
                           (int(key) if isinstance(key, int) else int(key[5:]), workspace_id)).fetchone()
    else:
        ref = str(key).upper()
        row = conn.execute("SELECT * FROM items WHERE ref = ? AND workspace_id = ?", (ref, workspace_id)).fetchone()
        if row is None and past:
            row = conn.execute("""SELECT i.* FROM item_refs r JOIN items i ON i.id = r.item_id
                                  WHERE r.workspace_id = ? AND r.ref = ?""", (workspace_id, ref)).fetchone()
    if row is None:
        raise LookupError(f"no item {key}")
    return dict(row)


def ref_item(conn, workspace_id: int, ref: str) -> int | None:
    """The item a ref names, by its live ref, else by one it had before (item_refs, MB-625); None if neither."""
    row = conn.execute("SELECT id FROM items WHERE workspace_id = ? AND ref = ?", (workspace_id, ref)).fetchone() or \
        conn.execute("SELECT item_id FROM item_refs WHERE workspace_id = ? AND ref = ?", (workspace_id, ref)).fetchone()
    return row[0] if row else None


def retire_ref(conn, workspace_id: int, ref: str | None, item_id: int) -> None:
    """Keep a ref an item no longer has (it moved, or Linear renamed it), so text and links written with it still
    open it (MB-625). Inside the caller's transaction."""
    if ref:
        conn.execute("""INSERT INTO item_refs (workspace_id, ref, item_id, until) VALUES (?, ?, ?, ?)
                        ON CONFLICT (workspace_id, ref) DO UPDATE SET item_id = excluded.item_id, until = excluded.until""",
                     (workspace_id, ref, item_id, db.now()))


def _next_ref(conn, project: dict) -> str:
    """The project's next ref (GTM-8), past any an item has or had: a ref is handed out once (MB-625)."""
    while True:
        n = conn.execute("UPDATE items SET counter = counter + 1 WHERE id = ? RETURNING counter",
                         (project["id"],)).fetchone()[0]
        ref = f"{project['ref']}-{n}"
        if ref_item(conn, project["workspace_id"], ref) is None:
            return ref


def _taken(conn, workspace_id: int, level: str, project_id: int | None, slug: str, but: int | None = None) -> bool:
    """A slug names one item in its file: an epic or task in its project, a project or initiative in
    the workspace."""
    if level in ("epic", "task"):
        row = conn.execute("""SELECT 1 FROM items WHERE project_id = ? AND level IN ('epic', 'task') AND slug = ?
                              AND id != ?""", (project_id, slug, but or 0)).fetchone()
    else:
        row = conn.execute("SELECT 1 FROM items WHERE workspace_id = ? AND level = ? AND slug = ? AND id != ?",
                           (workspace_id, level, slug, but or 0)).fetchone()
    return row is not None


def _slug_for(conn, workspace_id: int, level: str, project_id: int | None, title: str) -> str:
    """A slug from the title, free in its file: "Core model" → core-model (then core-model-2…)."""
    base = re.sub(r"[^a-z0-9]+", "-", title.lower()).strip("-")[:40].strip("-") or level
    slug, n = base, 1
    while _taken(conn, workspace_id, level, project_id, slug):
        n += 1
        slug = f"{base}-{n}"
    return slug


def _check(conn, workspace_id: int, level: str, fields: dict) -> dict:
    """Fields as stored, or ProjectError saying which one and why."""
    out = dict(fields)
    if "priority" in out and out["priority"] not in (None, *PRIORITIES):
        raise ProjectError(f"priority: one of {', '.join(PRIORITIES)}")
    if "hill" in out and out["hill"] not in (None, *HILLS):
        raise ProjectError(f"hill: one of {', '.join(HILLS)}")
    if "slug" in out and (out["slug"] is None or not SLUG.match(out["slug"])):
        raise ProjectError("slug: lowercase letters, digits, dashes and underscores (core-model)")
    if out.get("slug") and names.id_shaped(out["slug"]):          # an initiative's slug is its name (TYPES-19)
        raise ProjectError("slug: " + names.shaped(out["slug"]))
    if "estimate" in out and (why := estimate_problem(out["estimate"])):
        raise ProjectError(why)
    for d in ("start", "target", "deadline"):
        if out.get(d) is not None and not DATE.match(str(out[d])):
            raise ProjectError(f"{d}: a date, YYYY-MM-DD")
    for j in ("labels", "done_when", "extra"):
        if j in out:
            out[j] = db.dumps(out[j]) if out[j] not in (None, [], {}) else None
    if "parent_id" in out and out["parent_id"] is not None:
        parent = conn.execute("SELECT level FROM items WHERE id = ? AND workspace_id = ?",
                              (out["parent_id"], workspace_id)).fetchone()
        if parent is None:
            raise ProjectError("no such parent")
        if parent["level"] not in PARENTS[level]:
            raise ProjectError(f"a {level} goes under " + (" or ".join(PARENTS[level]) or "nothing"))
    return out


def create(conn, workspace_id: int, by: int | None, *, level: str, title: str, kind_name: str | None = None,
           key: str | None = None, ref: str | None = None, state: str | None = None, parent_id: int | None = None,
           doers: list[int] = (), reviewers: list[int] = (), needs: list[int] = (), links: list[str] = (),
           slug: str | None = None, outcome: str | None = None, **fields) -> int:
    """A new item. A project needs its key; anything under a project gets the next ref in it (or the
    `ref` its leading tool gave it). Inside the caller's transaction."""
    if level not in LEVELS:
        raise ProjectError(f"level: one of {', '.join(LEVELS)}")
    k = kind(conn, workspace_id, kind_name or level)
    if k["level"] != level:
        raise ProjectError(f"a {kind_name} is a {k['level']}, not a {level}")
    fields = _check(conn, workspace_id, level, {**fields, "parent_id": parent_id})
    if level in ("epic", "task") and parent_id is None:
        raise ProjectError(f"a {level} goes in a project: give its parent")
    project_id = None
    if level == "project":
        if not key or not KEY.match(key):
            raise ProjectError("a project needs a key: 2-10 capitals and digits, like MB")
        ref = key
    elif parent_id is not None:
        p = conn.execute("SELECT level, project_id, id FROM items WHERE id = ?", (parent_id,)).fetchone()
        project_id = p["id"] if p["level"] == "project" else p["project_id"]
    if level in ("epic", "task"):
        if ref is not None:
            if not REF.match(ref):
                raise ProjectError("ref: like ALA-1893")
        else:
            ref = _next_ref(conn, dict(conn.execute("SELECT id, workspace_id, ref FROM items WHERE id = ?",
                                                    (project_id,)).fetchone()))
    if ref and conn.execute("SELECT 1 FROM items WHERE workspace_id = ? AND ref = ?", (workspace_id, ref)).fetchone():
        raise ProjectError(f"{ref} is taken")
    if slug is not None:
        _check(conn, workspace_id, level, {"slug": slug})
        if _taken(conn, workspace_id, level, project_id, slug):
            raise ProjectError(f"slug {slug!r} is taken here")
    else:
        slug = _slug_for(conn, workspace_id, level, project_id, title)
    s = state_for(k, state) if state else first_state(k)
    closed = s["category"] in ("done", "dropped")
    if outcome is not None and (outcome not in OUTCOMES or not closed):
        raise ProjectError(f"outcome: one of {', '.join(OUTCOMES)}, for a done or dropped item")
    if closed:
        fields["outcome"] = outcome or ("completed" if s["category"] == "done" else "not_planned")
        fields["closed_at"] = db.now()
    t = db.now()
    if s["category"] == "todo":
        fields["todo_at"] = t        # made straight into Todo: auto mode's cooldown starts now (MB-534)
    cols = {k_: v for k_, v in fields.items()
            if (k_ in FIELDS or k_ in ("outcome", "closed_at", "todo_at")) and k_ != "kind"}
    iid = conn.execute(
        f"""INSERT INTO items (workspace_id, level, kind, ref, slug, project_id, title, state, category, rank,
                               created_by, created_at, updated_at{''.join(', ' + c for c in cols)})
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?{', ?' * len(cols)}) RETURNING id""",
        (workspace_id, level, kind_name or level, ref, slug, project_id, title, s["name"], s["category"],
         between(last_rank(conn, workspace_id), None), by, t, t, *cols.values())).fetchone()[0]
    if level == "project":
        conn.execute("UPDATE items SET project_id = id WHERE id = ?", (iid,))
    _people(conn, iid, doers, reviewers)
    _relations(conn, workspace_id, iid, needs=needs, links=links)
    if cols.get("body"):
        from . import text_refs   # what its text names (MB-613)
        text_refs.store(conn, workspace_id, "item", iid, cols["body"])
    return iid


def _people(conn, iid: int, doers, reviewers) -> None:
    if doers is not None:
        conn.execute("DELETE FROM item_people WHERE item_id = ? AND role = 'doer'", (iid,))
        for m in dict.fromkeys(doers):
            conn.execute("INSERT INTO item_people (item_id, member_id, role) VALUES (?, ?, 'doer')", (iid, m))
    if reviewers is not None:
        conn.execute("DELETE FROM item_people WHERE item_id = ? AND role = 'reviewer'", (iid,))
        for m in dict.fromkeys(reviewers):
            conn.execute("INSERT INTO item_people (item_id, member_id, role) VALUES (?, ?, 'reviewer')", (iid, m))


def _relations(conn, workspace_id: int, iid: int, *, needs=None, relates=None, duplicates=None, links=None) -> None:
    for kind_, targets in (("needs", needs), ("relates", relates), ("duplicates", duplicates)):
        if targets is None:
            continue
        conn.execute("DELETE FROM item_links WHERE item_id = ? AND kind = ?", (iid, kind_))
        for target in dict.fromkeys(targets):
            if target == iid:
                raise ProjectError("an item can't relate to itself")
            if not conn.execute("SELECT 1 FROM items WHERE id = ? AND workspace_id = ?", (target, workspace_id)).fetchone():
                raise ProjectError("no such item to relate to")
            conn.execute("INSERT INTO item_links (item_id, kind, target_id, created_at) VALUES (?, ?, ?, ?)",
                         (iid, kind_, target, db.now()))
    if links is not None:
        conn.execute("DELETE FROM item_links WHERE item_id = ? AND kind = 'link'", (iid,))
        for url in dict.fromkeys(links):
            conn.execute("INSERT INTO item_links (item_id, kind, url, created_at) VALUES (?, 'link', ?, ?)",
                         (iid, str(url)[:2000], db.now()))


def update(conn, it: dict, by: int | None, changes: dict, *, revision: int | None = None, people: dict | None = None,
           relations: dict | None = None) -> None:
    """Change an item's fields (never its state: that's a move). With `revision`, only if it's still
    that one (Conflict otherwise). Inside the caller's transaction."""
    if revision is not None and revision != it["revision"]:
        raise Conflict(f"changed since revision {revision}: it's at {it['revision']}", it["revision"])
    if "state" in changes:
        raise ProjectError("state changes by a move (POST …/items/{item}/moves)")
    if "kind" in changes and changes["kind"] != it["kind"]:
        k = kind(conn, it["workspace_id"], changes["kind"])
        if k["level"] != it["level"]:
            raise ProjectError(f"a {changes['kind']} is a {k['level']}, not a {it['level']}")
        state_for(k, it["state"]) if any(s["name"] == it["state"] for s in k["states"]) else None
    changes = _check(conn, it["workspace_id"], it["level"], changes)
    if changes.get("parent_id") is not None:   # never under itself, however far down
        up, steps = changes["parent_id"], 0
        while up is not None and steps < 100:
            if up == it["id"]:
                raise ProjectError("that would put it under itself")
            row = conn.execute("SELECT parent_id FROM items WHERE id = ?", (up,)).fetchone()
            up, steps = (row[0] if row else None), steps + 1
    if changes.get("slug") and changes["slug"] != it["slug"] and \
            _taken(conn, it["workspace_id"], it["level"], it["project_id"], changes["slug"], but=it["id"]):
        raise ProjectError(f"slug {changes['slug']!r} is taken here")
    cols = {k_: v for k_, v in changes.items() if k_ in FIELDS}
    if cols:
        conn.execute(f"UPDATE items SET {', '.join(k_ + ' = ?' for k_ in cols)} WHERE id = ?", (*cols.values(), it["id"]))
    if people:
        _people(conn, it["id"], people.get("doers"), people.get("reviewers"))
    if relations:
        _relations(conn, it["workspace_id"], it["id"], **relations)
    if cols or people or relations:
        conn.execute("UPDATE items SET revision = revision + 1, updated_at = ? WHERE id = ?", (db.now(), it["id"]))
    if "body" in cols:
        from . import text_refs   # what its text names (MB-613)
        text_refs.store(conn, it["workspace_id"], "item", it["id"], cols["body"] or "")
    if it["category"] == "todo" and (people or "owner_id" in cols or (relations and "needs" in relations)):
        # who it's for, or what it waits on, changed in Todo: auto mode's cooldown starts again (MB-534)
        conn.execute("UPDATE items SET todo_at = ? WHERE id = ?", (db.now(), it["id"]))
    if cols.get("auto") and not it["auto"]:
        from . import project_auto     # (it imports this module) what's ready already hears now

        project_auto.switched_on(conn, it["id"])


def move(conn, it: dict, to: str, by: int | None, *, reason: str | None = None, evidence: dict | None = None,
         outcome: str | None = None, undo_of: int | None = None, duplicate_of: int | None = None) -> int:
    """Change an item's state (the only way): to a state of its kind by name, or to a category (its
    kind's first state there). Closing it sets its outcome; closed as a duplicate, `duplicate_of` (an item's id) is
    its original, linked in the same step (MB-576). Logged; returns the move's id."""
    k = kind(conn, it["workspace_id"], it["kind"])
    s = state_for(k, to)
    if s["name"] == it["state"]:
        raise ProjectError(f"it's already {s['name']}")
    if outcome is not None and outcome not in OUTCOMES:
        raise ProjectError(f"outcome: one of {', '.join(OUTCOMES)}")
    closing = s["category"] in ("done", "dropped")
    outcome = (outcome or ("completed" if s["category"] == "done" else "not_planned")) if closing else None
    if duplicate_of is not None:
        if outcome != "duplicate":
            raise ProjectError("duplicate_of names the original of an item closed as a duplicate (outcome duplicate)")
        if duplicate_of == it["id"]:
            raise ProjectError("an item can't be a duplicate of itself")
        if not conn.execute("SELECT 1 FROM items WHERE id = ? AND workspace_id = ?",
                            (duplicate_of, it["workspace_id"])).fetchone():
            raise ProjectError("no such item to be a duplicate of")
    t = db.now()
    mid = conn.execute("""INSERT INTO item_moves (workspace_id, item_id, from_state, to_state, from_category, to_category,
                                                  by_id, reason, evidence, undo_of, at)
                          VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (it["workspace_id"], it["id"], it["state"], s["name"], it["category"], s["category"], by,
                        (reason or "")[:1000] or None, db.dumps(evidence) if evidence else None, undo_of,
                        t)).fetchone()[0]
    if reason:
        from . import text_refs   # what its reason names (MB-613)
        text_refs.store(conn, it["workspace_id"], "move", mid, reason[:1000])
    # into Todo: auto mode's cooldown starts (MB-534); out of it, it's kept, as no query reads it there
    todo_at = t if s["category"] == "todo" else it.get("todo_at")
    conn.execute("""UPDATE items SET state = ?, category = ?, outcome = ?, closed_at = ?, revision = revision + 1,
                    updated_at = ?, todo_at = ? WHERE id = ?""",
                 (s["name"], s["category"], outcome, t if closing else None, t, todo_at, it["id"]))
    if duplicate_of is not None and not conn.execute(
            "SELECT 1 FROM item_links WHERE item_id = ? AND kind = 'duplicates' AND target_id = ?",
            (it["id"], duplicate_of)).fetchone():
        conn.execute("INSERT INTO item_links (item_id, kind, target_id, created_at) VALUES (?, 'duplicates', ?, ?)",
                     (it["id"], duplicate_of, t))
    return mid


def transfer(conn, it: dict, to: dict, by: int | None, *, parent: dict | None = None) -> list[dict]:
    """Move a task or an epic to another project, with everything under it (MB-625). Each keeps its id, and so its
    history, posts, people, links and needs, and its state (kinds are the workspace's). Each gets the next ref
    there, and its old one stays in item_refs, so MB-12 still opens what's now GTM-7. Its parent is `parent` (an
    epic or task there) or the project; a sprint or milestone is the old project's, so it's cleared; a slug taken
    there gets -2. A mirror of the old project lets it go (mirror_released), and one of the new picks it up as
    new. Each one's history gets a move with its refs before and after. Inside the caller's transaction; returns
    [{id, from_ref, to_ref}], the item first."""
    if it["level"] not in ("epic", "task"):
        raise ProjectError("only a task or an epic moves to another project")
    if to["level"] != "project" or to["workspace_id"] != it["workspace_id"]:
        raise ProjectError(f"{to['ref']} isn't a project here")
    if to["id"] == it["project_id"]:
        raise ProjectError(f"it's in {to['ref']} already")
    if to.get("archived_at") is not None:
        raise ProjectError(f"{to['ref']} is archived: restore it first")
    if parent is not None:
        if parent["project_id"] != to["id"] or parent["level"] == "project":
            raise ProjectError(f"{parent['ref']} isn't an epic or task in {to['ref']}")
        if parent["level"] not in PARENTS[it["level"]]:
            raise ProjectError(f"a {it['level']} goes under " + " or ".join(PARENTS[it["level"]]))
    ws, t = it["workspace_id"], db.now()
    old = conn.execute("SELECT ref FROM items WHERE id = ?", (it["project_id"],)).fetchone()
    reason = f"Moved from {old[0] if old else '?'} to {to['ref']}"[:1000]
    under = [r[0] for r in conn.execute(
        """WITH RECURSIVE under(id, depth) AS (
               SELECT CAST(? AS BIGINT), 0
               UNION ALL SELECT i.id, u.depth + 1 FROM items i JOIN under u ON i.parent_id = u.id WHERE u.depth < 100)
           SELECT id FROM under ORDER BY depth, id""", (it["id"],))]
    moved = []
    for iid in under:
        row = dict(conn.execute("SELECT * FROM items WHERE id = ? FOR UPDATE", (iid,)).fetchone())
        ref, slug, n = _next_ref(conn, to), row["slug"], 1
        while _taken(conn, ws, row["level"], to["id"], slug, but=iid):
            n += 1
            slug = f"{row['slug']}-{n}"
        retire_ref(conn, ws, row["ref"], iid)
        top = iid == it["id"]
        conn.execute("""UPDATE items SET project_id = ?, ref = ?, slug = ?, parent_id = ?, sprint_id = NULL,
                        milestone_id = NULL, revision = revision + 1, updated_at = ? WHERE id = ?""",
                     (to["id"], ref, slug, (parent["id"] if parent else to["id"]) if top else row["parent_id"], t, iid))
        for m in conn.execute("SELECT tool, remote_id FROM mirror_items WHERE item_id = ?", (iid,)).fetchall():
            conn.execute("""INSERT INTO mirror_released (tool, remote_id, item_id, at) VALUES (?, ?, ?, ?)
                            ON CONFLICT (tool, remote_id) DO NOTHING""", (m["tool"], m["remote_id"], iid, t))
        conn.execute("DELETE FROM mirror_items WHERE item_id = ?", (iid,))
        conn.execute("DELETE FROM mirror_pending WHERE item_id = ?", (iid,))
        conn.execute("""INSERT INTO item_moves (workspace_id, item_id, from_state, to_state, from_category, to_category,
                                                by_id, reason, at, from_ref, to_ref)
                        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)""",
                     (ws, iid, row["state"], row["state"], row["category"], row["category"], by, reason, t, row["ref"],
                      ref))
        moved.append({"id": iid, "from_ref": row["ref"], "to_ref": ref})
    return moved


def undo(conn, workspace_id: int, move_id: int, by: int | None) -> int:
    """Put an item back where a move took it from, if nothing has moved it since. Logged as a move."""
    m = conn.execute("SELECT * FROM item_moves WHERE id = ? AND workspace_id = ?", (move_id, workspace_id)).fetchone()
    if m is None:
        raise LookupError("no such move")
    if m["undone_at"] is not None:
        raise ProjectError("that move was undone already")
    if m["to_ref"] is not None:
        raise ProjectError("a move to another project is undone by moving it back")
    it = item(conn, workspace_id, m["item_id"])
    if it["state"] != m["to_state"]:
        raise ProjectError(f"it's moved on since (it's {it['state']} now)")
    back = move(conn, it, m["from_state"], by, reason="undo", undo_of=move_id)
    conn.execute("UPDATE item_moves SET undone_at = ? WHERE id = ?", (db.now(), move_id))
    return back


# ---------------------------------------------------------------- archived projects (MB-537)

# an item whose project isn't archived (`i`: the item; a project is its own project_id, an initiative has none): the
# workspace-wide lists, task search and auto mode keep to these. Read by its key, an archived board still answers
LIVE = "NOT EXISTS (SELECT 1 FROM items a WHERE a.id = i.project_id AND a.archived_at IS NOT NULL)"


def archive_refusal(conn, it: dict, p, verb: str) -> str | None:
    """Why `p` can't archive (or restore: `verb`) this project, in a sentence to show as it is, else None: any person
    in the workspace may; an agent only one it owns (James, thread 2141 [16315]; shipwright [16328])."""
    if p.kind == "human" or (it["owner_id"] is not None and it["owner_id"] == p.member_id):
        return None
    owner = board.member(conn, it["owner_id"]) if it["owner_id"] else None
    return f"an agent can {verb} only a project it owns: " + (
        f"{it['ref']}'s owner is @{owner['handle']}" if owner else f"{it['ref']} has no owner")


def archive(conn, it: dict, by_principal) -> None:
    """Take a project out of the lists, task search and auto mode. Its rows stay as they are, read by its key, until
    it's restored. Inside the caller's transaction; audited. pg.SCHEMA's trigger adds project.archived. Only while it's
    live, checked by the write itself: of two at once (a double tap), the second is refused (shipwright, 2141 [16578])."""
    if not conn.execute("UPDATE items SET archived_at = ? WHERE id = ? AND archived_at IS NULL",
                        (db.now(), it["id"])).rowcount:
        raise ProjectError(f"{it['ref']} is archived already")
    audit.by(conn, by_principal, "project.archive", it["ref"], {"title": it["title"]}, it["workspace_id"])


def restore(conn, it: dict, by_principal) -> None:
    """Bring an archived project back as it was. Inside the caller's transaction; audited (project.restore), and
    pg.SCHEMA's trigger adds project.restored. Only while it's archived, checked by the write itself, as archive's is."""
    if not conn.execute("UPDATE items SET archived_at = NULL WHERE id = ? AND archived_at IS NOT NULL",
                        (it["id"],)).rowcount:
        raise ProjectError(f"{it['ref']} isn't archived")
    audit.by(conn, by_principal, "project.restore", it["ref"], {"title": it["title"]}, it["workspace_id"])


def delete(conn, it: dict, by_principal) -> None:
    """Gone for good, with its moves, evidence, people and relations (owners and admins only; audited)."""
    if conn.execute("SELECT 1 FROM items WHERE parent_id = ?", (it["id"],)).fetchone():
        raise ProjectError("it has items under it: move or delete those first")
    for sql in ("DELETE FROM item_people WHERE item_id = ?", "DELETE FROM item_links WHERE item_id = ? OR target_id = ?",
                "DELETE FROM item_moves WHERE item_id = ?", "DELETE FROM item_evidence WHERE item_id = ?",
                "DELETE FROM item_runs WHERE item_id = ?",
                "DELETE FROM items WHERE id = ?"):
        conn.execute(sql, (it["id"],) * sql.count("?"))
    audit.by(conn, by_principal, "item.delete", f"item_{it['id']}", {"ref": it["ref"], "title": it["title"]},
             it["workspace_id"])


# ---------------------------------------------------------------- who's at work, and where to talk


def touched(conn, member_id: int | None, item_ids) -> None:
    """Someone changed these items: if they're an agent with a live run, the items are its work, and
    show it at work on them (`working`) until the run ends."""
    ids = {i for i in item_ids if i}
    if not member_id or not ids:
        return
    for (run,) in conn.execute("SELECT id FROM agent_runs WHERE member_id = ? AND status = 'running'",
                               (member_id,)).fetchall():
        for iid in ids:
            conn.execute("""INSERT INTO item_runs (item_id, run_id, at) VALUES (?, ?, ?)
                            ON CONFLICT (item_id, run_id) DO NOTHING""", (iid, run, db.now()))


def _projects_channel(conn, workspace_id: int, by: int) -> int:
    """Where items' threads go when their project names no channel: #projects, made when first needed."""
    name = "projects" if workspace_id == 1 else f"projects-{workspace_id}"
    row = conn.execute("SELECT id FROM channels WHERE name = ? AND workspace_id = ? AND deleted_at IS NULL",
                       (name, workspace_id)).fetchone()
    if row:
        return row[0]
    cid = board.create_channel(conn, name, "Threads for project items: each item's talk, PRs and runs", by)
    conn.execute("UPDATE channels SET workspace_id = ? WHERE id = ?", (workspace_id, cid))
    return cid


def thread_for(conn, it: dict, by: int, *, first: str | None = None, meta: dict | None = None) -> int:
    """The item's own thread, made the first time it's asked for: in its project's channel (else
    #projects), titled with its ref, its body the first post (or `first`, with `meta`: auto mode's alert, so
    the body's @mentions don't wake anyone). Inside the caller's transaction."""
    if it["thread_id"] and conn.execute("SELECT 1 FROM messages WHERE id = ? AND deleted = 0",
                                        (it["thread_id"],)).fetchone():
        return it["thread_id"]
    project = conn.execute("SELECT channel_id FROM items WHERE id = ?", (it["project_id"],)).fetchone() \
        if it["project_id"] else None
    channel = project["channel_id"] if project and project["channel_id"] else \
        _projects_channel(conn, it["workspace_id"], by)
    title = f"{it['ref']} · {it['title']}" if it["ref"] else it["title"]
    body = first or (it["body"] or "").strip()[:4000] or f"Talk about {it['ref'] or 'this item'} here."
    tid = board.post(conn, channel, by, body, title=title, meta={"item": f"item_{it['id']}", **(meta or {})},
                     item_id=it["id"])
    conn.execute("UPDATE items SET thread_id = ?, revision = revision + 1, updated_at = ? WHERE id = ?",
                 (tid, db.now(), it["id"]))
    return tid


# ---------------------------------------------------------------- posts about items (MB-526)


def task_id(conn, workspace_id: int, key: str | int) -> int:
    """The item a post says it's about (create_post's task, /v1's `item`, `pointman post --task`): a ref
    (PFE-12) or an id (item_412, 412), in this workspace; else ProjectError, in a sentence to show as it is."""
    raw = str(key).strip()
    try:
        return item(conn, workspace_id, int(raw) if raw.isdigit() else raw)["id"]
    except LookupError:
        raise ProjectError(f"no task {raw} in this workspace: give a ref like MB-12 (list_tasks(query=…) finds "
                           "one by its words or number)") from None


def linked(conn, item_ids) -> dict[int, dict]:
    """What a post shows of the items it's about: {id: {id, ref, title, state, category}}, in one query."""
    ids = sorted({i for i in item_ids if i})
    if not ids:
        return {}
    rows = conn.execute(f"SELECT id, ref, title, state, category FROM items WHERE id IN ({','.join('?' * len(ids))})",
                        ids)
    return {r["id"]: {"id": f"item_{r['id']}", "ref": r["ref"], "title": r["title"], "state": r["state"],
                      "category": r["category"]} for r in rows}


def about(ids: list[int]) -> tuple[str, list]:
    """The posts about these items, as (item_id, post_id) rows and their arguments: each post that carries one
    (create_post's task, /v1's `item`, its own thread's), was given one (its tasks, post_tasks: EXT-83) or names one
    in its text (text_refs; MB-618, James, thread 1018 [19146]: agents name tasks in their words more often than
    they pass a task). A post that does more than one is there once. A post only names an item of its own workspace (text_refs.find), so of its poster's."""
    marks = ",".join("?" * len(ids))
    return (f"""SELECT item_id, id AS post_id FROM messages WHERE item_id IN ({marks})
                UNION SELECT item_id, post_id FROM post_tasks WHERE item_id IN ({marks})
                UNION SELECT CAST(target AS BIGINT), owner_id FROM text_refs
                      WHERE owner = 'post' AND field = 'body' AND kind = 'item' AND target IN ({marks})""",
            [*ids, *ids, *map(str, ids)])


# a task's posts, as its card lists and counts them (`about`): in channels (a DM's can carry or name it, but the
# card is the workspace's) and, `elsewhere`, outside its own thread. `m` is messages, `i` the item
LISTED = """m.deleted = 0 AND m.channel_id IN (SELECT id FROM channels WHERE kind = 'channel' AND deleted_at IS NULL)"""
ELSEWHERE = "COALESCE(m.thread_id, m.id) IS DISTINCT FROM i.thread_id"


def post_counts(conn, item_ids) -> dict[int, int]:
    """How many posts outside its own thread each item has (ItemOut.post_count), in one query."""
    ids = sorted({i for i in item_ids if i})
    if not ids:
        return {}
    pairs, args = about(ids)
    return dict(conn.execute(f"""SELECT i.id, COUNT(*) FROM ({pairs}) a JOIN messages m ON m.id = a.post_id
                                 JOIN items i ON i.id = a.item_id WHERE {LISTED} AND {ELSEWHERE} GROUP BY i.id""",
                             args).fetchall())


# ---------------------------------------------------------------- what the board works out


def attention(conn, it: dict, stale_after_days: float | None) -> list[str]:
    """held (set on purpose), blocked (something it needs is open), waiting (in review, on its
    reviewers), stale (open and untouched too long)."""
    out = []
    if it["held"]:
        out.append("held")
    if it["category"] in OPEN and conn.execute(
            f"""SELECT 1 FROM item_links l JOIN items t ON t.id = l.target_id
                WHERE l.item_id = ? AND l.kind = 'needs' AND t.category IN ({','.join('?' * len(OPEN))})""",
            (it["id"], *OPEN)).fetchone():
        out.append("blocked")
    if it["category"] == "review":
        out.append("waiting")
    if stale_after_days and it["category"] in ("active", "review") and \
            db.now() - it["updated_at"] > stale_after_days * 86400:
        out.append("stale")
    return out


def days(span: str | None) -> float | None:
    """"5d", "2w", "36h" → days."""
    m = re.fullmatch(r"(\d+(?:\.\d+)?)\s*([hdw])", (span or "").strip())
    if not m:
        return None
    return float(m[1]) * {"h": 1 / 24, "d": 1, "w": 7}[m[2]]
