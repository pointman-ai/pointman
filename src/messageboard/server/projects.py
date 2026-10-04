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
  own id, `ALA-1893`). Ids (`item_412`) never change; refs can.
- **Moves** are the only way state changes, by hand or on evidence, and each is in `item_moves`.
"""

from __future__ import annotations

import json
import re

from ..projects import model as spec
from . import audit, board, db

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

SCHEMA = """
CREATE TABLE IF NOT EXISTS items (               -- initiatives, projects, epics, tasks (projects.py)
    id INTEGER PRIMARY KEY,
    workspace_id INTEGER NOT NULL,
    level TEXT NOT NULL,
    kind TEXT NOT NULL,
    ref TEXT,                                    -- MB-14 (a project's is its key, MB)
    counter INTEGER NOT NULL DEFAULT 0,          -- a project's: the last number it gave out
    slug TEXT,                                   -- its name in its project's file
    project_id INTEGER,                          -- the project it's in (a project: itself)
    parent_id INTEGER,
    title TEXT NOT NULL,
    body TEXT,
    state TEXT NOT NULL,
    category TEXT NOT NULL,
    outcome TEXT,
    held TEXT,                                   -- set on purpose, with why
    owner_id INTEGER,
    priority TEXT,
    estimate REAL,
    target TEXT,                                 -- dates as YYYY-MM-DD
    deadline TEXT,
    why TEXT,
    appetite TEXT,
    hill TEXT,
    rank TEXT NOT NULL,
    sprint_id INTEGER,
    milestone_id INTEGER,
    labels TEXT,                                 -- JSON list
    done_when TEXT,                              -- JSON list (unset: the kind's)
    extra TEXT,                                  -- JSON: x.<tool>.*, kept intact
    revision INTEGER NOT NULL DEFAULT 1,
    created_by INTEGER,
    created_at REAL NOT NULL,
    updated_at REAL NOT NULL,
    closed_at REAL,
    lead_id INTEGER,                             -- a project's lead (with its owner)
    team TEXT,                                   -- a project's team (the workspace file's [team.<slug>])
    goal TEXT,                                   -- what it's for, in a sentence (a project's, an initiative's)
    thread_id INTEGER,                           -- its own thread, made when first asked for
    channel_id INTEGER,                          -- a project's: where its items' threads go (else #projects)
    UNIQUE (workspace_id, ref)
);
CREATE INDEX IF NOT EXISTS items_project ON items(workspace_id, project_id, category);
CREATE INDEX IF NOT EXISTS items_owner ON items(owner_id);
CREATE INDEX IF NOT EXISTS items_sprint ON items(sprint_id);
CREATE INDEX IF NOT EXISTS items_parent ON items(parent_id);
CREATE INDEX IF NOT EXISTS items_rank ON items(workspace_id, rank);
CREATE TABLE IF NOT EXISTS item_people (         -- doers and reviewers
    item_id INTEGER NOT NULL,
    member_id INTEGER NOT NULL,
    role TEXT NOT NULL,                          -- doer | reviewer
    PRIMARY KEY (item_id, member_id, role)
);
CREATE INDEX IF NOT EXISTS item_people_member ON item_people(member_id, role);
CREATE TABLE IF NOT EXISTS item_links (          -- relations to items (needs, relates, duplicates) and links out
    id INTEGER PRIMARY KEY,
    item_id INTEGER NOT NULL,
    kind TEXT NOT NULL,                          -- needs | relates | duplicates | link
    target_id INTEGER,                           -- an item (relations)
    url TEXT,                                    -- a PR, a thread, a file, a page (links)
    created_at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS item_links_item ON item_links(item_id, kind);
CREATE INDEX IF NOT EXISTS item_links_target ON item_links(target_id, kind);
CREATE TABLE IF NOT EXISTS item_moves (          -- every state change: who, why, on what evidence
    id INTEGER PRIMARY KEY,
    workspace_id INTEGER NOT NULL,
    item_id INTEGER NOT NULL,
    from_state TEXT,
    to_state TEXT NOT NULL,
    from_category TEXT,
    to_category TEXT NOT NULL,
    by_id INTEGER,                               -- the member (none: an automation)
    reason TEXT,
    evidence TEXT,                               -- JSON: what moved it ({"event": "pr.merged", "url": …})
    undo_of INTEGER,                             -- a move that undid that one
    undone_at REAL,
    at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS item_moves_item ON item_moves(item_id, id);
CREATE TABLE IF NOT EXISTS sprints (
    id INTEGER PRIMARY KEY,
    workspace_id INTEGER NOT NULL,
    team TEXT NOT NULL,
    name TEXT NOT NULL,
    start TEXT NOT NULL,
    finish TEXT NOT NULL,
    created_at REAL NOT NULL,
    UNIQUE (workspace_id, team, name)
);
CREATE TABLE IF NOT EXISTS milestones (
    id INTEGER PRIMARY KEY,
    workspace_id INTEGER NOT NULL,
    project_id INTEGER NOT NULL,
    slug TEXT NOT NULL,
    title TEXT NOT NULL,
    target TEXT,
    deadline TEXT,
    created_at REAL NOT NULL,
    why TEXT,
    body TEXT,
    ref TEXT,                                    -- its leading tool's id
    extra TEXT,                                  -- JSON: x.<tool>.*
    UNIQUE (project_id, slug)
);
CREATE TABLE IF NOT EXISTS item_runs (            -- agents' runs that changed an item: who's at work on it
    item_id INTEGER NOT NULL,
    run_id INTEGER NOT NULL,
    at REAL NOT NULL,
    PRIMARY KEY (item_id, run_id)
);
CREATE INDEX IF NOT EXISTS item_runs_run ON item_runs(run_id);
CREATE TABLE IF NOT EXISTS project_mirrors (     -- a project file's [project.<tool>] tables: how it's mirrored
    project_id INTEGER NOT NULL,
    tool TEXT NOT NULL,                          -- github | linear | jira
    spec TEXT NOT NULL,                          -- JSON, as the file has it (the tool maps read it)
    PRIMARY KEY (project_id, tool)
);
CREATE TABLE IF NOT EXISTS project_files (       -- each project file core served or took, as items: the base
    id INTEGER PRIMARY KEY,                      -- an edit to it is diffed against (If-Match: its revision)
    workspace_id INTEGER NOT NULL,
    project_id INTEGER NOT NULL,                 -- 0: the workspace file
    revision INTEGER NOT NULL,
    text TEXT NOT NULL,
    items TEXT NOT NULL,                         -- JSON: {project, mirrors, milestones, items}, canonical
    created_at REAL NOT NULL,
    UNIQUE (workspace_id, project_id, revision)
);
CREATE TABLE IF NOT EXISTS kinds (               -- a workspace's own kinds, or its changes to the built-in ones
    workspace_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    spec TEXT NOT NULL,                          -- JSON: level, like, states, done_when, stale_after
    PRIMARY KEY (workspace_id, name)
);
CREATE TABLE IF NOT EXISTS teams (
    workspace_id INTEGER NOT NULL,
    slug TEXT NOT NULL,
    spec TEXT NOT NULL,                          -- JSON: title, members, sprints, led_by, …
    PRIMARY KEY (workspace_id, slug)
);
CREATE TRIGGER IF NOT EXISTS events_item_created AFTER INSERT ON items BEGIN
    INSERT INTO events (at, workspace_id, kind, subject) VALUES (unixepoch('subsec'), new.workspace_id,
                                                                 'item.created', new.id);
END;
CREATE TRIGGER IF NOT EXISTS events_item_updated AFTER UPDATE OF revision ON items
WHEN new.revision != old.revision AND new.state = old.state BEGIN   -- a move is its own event
    INSERT INTO events (at, workspace_id, kind, subject) VALUES (unixepoch('subsec'), new.workspace_id,
                                                                 'item.updated', new.id);
END;
CREATE TRIGGER IF NOT EXISTS events_item_moved AFTER INSERT ON item_moves BEGIN
    INSERT INTO events (at, workspace_id, kind, subject) VALUES (unixepoch('subsec'), new.workspace_id,
                                                                 'item.moved', new.id);
END;
"""


class ProjectError(ValueError):
    pass


class Conflict(ProjectError):
    def __init__(self, message: str, revision: int):
        super().__init__(message)
        self.revision = revision


ADDED = {"items": ("lead_id INTEGER", "team TEXT", "goal TEXT", "thread_id INTEGER", "channel_id INTEGER"),
         "milestones": ("why TEXT", "body TEXT", "ref TEXT", "extra TEXT")}


def migrate(db_path) -> None:
    """SQLite's tables and triggers (Postgres has them in pg.SCHEMA)."""
    conn = db.connect(db_path)
    try:
        if not db.is_postgres(conn):
            conn.executescript(SCHEMA)
            for table, cols in ADDED.items():
                have = {r["name"] for r in conn.execute(f"PRAGMA table_info({table})")}
                for col in cols:
                    if col.split()[0] not in have:
                        conn.execute(f"ALTER TABLE {table} ADD COLUMN {col}")
    finally:
        conn.close()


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


FIELDS = ("title", "body", "held", "owner_id", "priority", "estimate", "target", "deadline", "why", "appetite",
          "hill", "labels", "done_when", "extra", "sprint_id", "milestone_id", "parent_id", "kind", "slug",
          "lead_id", "team", "goal", "channel_id")
DATE = re.compile(r"^\d{4}-\d{2}-\d{2}$")


def item(conn, workspace_id: int, key: str | int) -> dict:
    """An item by id (int, or `item_412`) or by ref (`MB-14`, a project's key `MB`)."""
    if isinstance(key, int) or (isinstance(key, str) and key.startswith("item_") and key[5:].isdigit()):
        row = conn.execute("SELECT * FROM items WHERE id = ? AND workspace_id = ?",
                           (int(key) if isinstance(key, int) else int(key[5:]), workspace_id)).fetchone()
    else:
        row = conn.execute("SELECT * FROM items WHERE ref = ? AND workspace_id = ?",
                           (str(key).upper(), workspace_id)).fetchone()
    if row is None:
        raise LookupError(f"no item {key}")
    return dict(row)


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
    for d in ("target", "deadline"):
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
            proj = conn.execute("SELECT ref, counter FROM items WHERE id = ?", (project_id,)).fetchone()
            conn.execute("UPDATE items SET counter = counter + 1 WHERE id = ?", (project_id,))
            ref = f"{proj['ref']}-{proj['counter'] + 1}"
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
    cols = {k_: v for k_, v in fields.items() if (k_ in FIELDS or k_ in ("outcome", "closed_at")) and k_ != "kind"}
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


def move(conn, it: dict, to: str, by: int | None, *, reason: str | None = None, evidence: dict | None = None,
         outcome: str | None = None, undo_of: int | None = None) -> int:
    """Change an item's state (the only way): to a state of its kind by name, or to a category (its
    kind's first state there). Closing it sets its outcome. Logged; returns the move's id."""
    k = kind(conn, it["workspace_id"], it["kind"])
    s = state_for(k, to)
    if s["name"] == it["state"]:
        raise ProjectError(f"it's already {s['name']}")
    if outcome is not None and outcome not in OUTCOMES:
        raise ProjectError(f"outcome: one of {', '.join(OUTCOMES)}")
    closing = s["category"] in ("done", "dropped")
    outcome = (outcome or ("completed" if s["category"] == "done" else "not_planned")) if closing else None
    t = db.now()
    mid = conn.execute("""INSERT INTO item_moves (workspace_id, item_id, from_state, to_state, from_category, to_category,
                                                  by_id, reason, evidence, undo_of, at)
                          VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (it["workspace_id"], it["id"], it["state"], s["name"], it["category"], s["category"], by,
                        (reason or "")[:1000] or None, db.dumps(evidence) if evidence else None, undo_of,
                        t)).fetchone()[0]
    conn.execute("""UPDATE items SET state = ?, category = ?, outcome = ?, closed_at = ?, revision = revision + 1,
                    updated_at = ? WHERE id = ?""",
                 (s["name"], s["category"], outcome, t if closing else None, t, it["id"]))
    return mid


def undo(conn, workspace_id: int, move_id: int, by: int | None) -> int:
    """Put an item back where a move took it from, if nothing has moved it since. Logged as a move."""
    m = conn.execute("SELECT * FROM item_moves WHERE id = ? AND workspace_id = ?", (move_id, workspace_id)).fetchone()
    if m is None:
        raise LookupError("no such move")
    if m["undone_at"] is not None:
        raise ProjectError("that move was undone already")
    it = item(conn, workspace_id, m["item_id"])
    if it["state"] != m["to_state"]:
        raise ProjectError(f"it's moved on since (it's {it['state']} now)")
    back = move(conn, it, m["from_state"], by, reason="undo", undo_of=move_id)
    conn.execute("UPDATE item_moves SET undone_at = ? WHERE id = ?", (db.now(), move_id))
    return back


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
    row = conn.execute("SELECT id FROM channels WHERE name = ? AND workspace_id = ?", (name, workspace_id)).fetchone()
    if row:
        return row[0]
    cid = board.create_channel(conn, name, "Threads for project items: each item's talk, PRs and runs", by)
    conn.execute("UPDATE channels SET workspace_id = ? WHERE id = ?", (workspace_id, cid))
    return cid


def thread_for(conn, it: dict, by: int) -> int:
    """The item's own thread, made the first time it's asked for: in its project's channel (else
    #projects), titled with its ref. Inside the caller's transaction."""
    if it["thread_id"] and conn.execute("SELECT 1 FROM messages WHERE id = ? AND deleted = 0",
                                        (it["thread_id"],)).fetchone():
        return it["thread_id"]
    project = conn.execute("SELECT channel_id FROM items WHERE id = ?", (it["project_id"],)).fetchone() \
        if it["project_id"] else None
    channel = project["channel_id"] if project and project["channel_id"] else \
        _projects_channel(conn, it["workspace_id"], by)
    title = f"{it['ref']} · {it['title']}" if it["ref"] else it["title"]
    body = (it["body"] or "").strip()[:4000] or f"Talk about {it['ref'] or 'this item'} here."
    tid = board.post(conn, channel, by, body, title=title, meta={"item": f"item_{it['id']}"})
    conn.execute("UPDATE items SET thread_id = ?, revision = revision + 1, updated_at = ? WHERE id = ?",
                 (tid, db.now(), it["id"]))
    return tid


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
