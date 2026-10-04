"""Project files in core (MB-14 phase 2; docs/dev/projects.md section 7): a project as its TOML file,
and a file applied back as one transaction.

- **Out:** `export` gives a project's items in the file syntax's canonical shape (messageboard/projects,
  pm's): slugs for links inside the project, refs for the rest, `@handles`, an item's own `done_when`.
  Each file served is kept (`project_files`) under a revision, as the base an edit is diffed against.
- **In:** `apply` parses a file (every problem with its line and column), diffs it three ways (what
  its author changed since the revision they read, against what's there now), and applies the result
  in one transaction, or nothing: a field someone else changed meanwhile is a conflict.
- Taking an item out of the file drops it (moved to dropped, not_planned), never deletes it. State
  changes only by moves, logged as "file".
"""

from __future__ import annotations

import json

from .. import projects as syntax
from . import db
from . import projects as pj

KEEP = 100   # file revisions kept per project, for edits made from an older one


class FileProblems(pj.ProjectError):
    """A file that can't be applied: problems with their line and column (422)."""

    def __init__(self, problems: list[dict]):
        super().__init__("; ".join(f"line {p['line']}, column {p['column']}: {p['message']}" if p.get("line")
                                   else p["message"] for p in problems))
        self.problems = problems


class FileConflict(pj.ProjectError):
    """Fields changed both in the file and on the board since the file's revision (409)."""

    def __init__(self, conflicts: list[dict], revision: int):
        super().__init__(f"{len(conflicts)} field(s) changed on the board since this file was read")
        self.conflicts, self.revision = conflicts, revision


def kinds(conn, workspace_id: int) -> dict[str, dict]:
    """Every kind the workspace has (built-in and its own), resolved, in the syntax's shape."""
    names = set(pj.KINDS) | {r[0] for r in conn.execute("SELECT name FROM kinds WHERE workspace_id = ?",
                                                        (workspace_id,))}
    return {n: pj.kind(conn, workspace_id, n) for n in sorted(names)}


def _put(d: dict, key: str, value) -> None:
    if value not in (None, [], {}, ""):
        d[key] = value


def export(conn, project: dict, *, dropped: bool = False) -> tuple[dict, dict[str, int]]:
    """The project as its file has it ({project, mirrors, milestones, items}), and its items' ids by
    slug and by ref. Dropped items are out of the file (what links to one names it by ref); `dropped`
    keeps them, for the diff, so a file that names one again brings it back."""
    pid, ws = project["id"], project["workspace_id"]
    rows = [dict(r) for r in conn.execute(
        f"""SELECT * FROM items WHERE project_id = ? AND level IN ('epic', 'task')
            {'' if dropped else "AND category != 'dropped'"}
            ORDER BY CASE level WHEN 'epic' THEN 0 ELSE 1 END, rank, id""", (pid,))]
    every = [project] + rows
    ids = [r["id"] for r in every]
    marks = ",".join("?" * len(ids))
    people: dict[int, dict[str, list[int]]] = {}
    for r in conn.execute(f"SELECT item_id, role, member_id FROM item_people WHERE item_id IN ({marks}) "
                          f"ORDER BY item_id, member_id", ids):
        people.setdefault(r["item_id"], {}).setdefault(r["role"], []).append(r["member_id"])
    who = {m for r in every for m in (r["owner_id"], r["lead_id"]) if m}
    who |= {m for p in people.values() for ms in p.values() for m in ms}
    handles = {r[0]: "@" + r[1] for r in conn.execute(
        f"SELECT id, handle FROM members WHERE id IN ({','.join('?' * len(who))})", list(who))} if who else {}
    here = {r["id"]: r["slug"] for r in rows}
    rels: dict[int, dict[str, list]] = {}
    for r in conn.execute(f"""SELECT l.item_id, l.kind, l.url, l.target_id, t.ref FROM item_links l
                              LEFT JOIN items t ON t.id = l.target_id WHERE l.item_id IN ({marks})
                              ORDER BY l.id""", ids):
        if r["kind"] == "link":
            rels.setdefault(r["item_id"], {}).setdefault("links", []).append(r["url"])
        elif r["target_id"] in here or r["ref"]:
            rels.setdefault(r["item_id"], {}).setdefault(r["kind"], []).append(here.get(r["target_id"]) or r["ref"])
    sprints = {r[0]: r[1] for r in conn.execute("SELECT id, name FROM sprints WHERE workspace_id = ?", (ws,))}
    ms_rows = [dict(r) for r in conn.execute("SELECT * FROM milestones WHERE project_id = ? ORDER BY id", (pid,))]
    ms_slug = {m["id"]: m["slug"] for m in ms_rows}
    refs = {r["id"]: r["ref"] for r in conn.execute(
        f"SELECT id, ref FROM items WHERE id IN ({','.join('?' * len(ps))})", ps)} \
        if (ps := [r["parent_id"] for r in rows if r["parent_id"] and r["parent_id"] not in here and r["parent_id"] != pid]) \
        else {}

    def common(r: dict, out: dict) -> dict:
        _put(out, "owner", handles.get(r["owner_id"]))
        for f in ("target", "deadline", "why", "appetite", "body"):
            _put(out, f, r[f])
        _put(out, "links", rels.get(r["id"], {}).get("links"))
        _put(out, "x", db.loads(r["extra"]))
        return out

    proj = {"key": project["ref"], "title": project["title"], "kind": project["kind"], "state": project["state"]}
    _put(proj, "outcome", project["outcome"])
    _put(proj, "lead", handles.get(project["lead_id"]))
    _put(proj, "team", project["team"])
    if project["parent_id"]:
        ini = conn.execute("SELECT slug FROM items WHERE id = ?", (project["parent_id"],)).fetchone()
        _put(proj, "initiative", ini["slug"] if ini else None)
    common(project, proj)

    items = []
    for r in rows:
        it = {"slug": r["slug"], "level": r["level"], "title": r["title"], "kind": r["kind"], "state": r["state"]}
        _put(it, "outcome", r["outcome"])
        _put(it, "held", r["held"])
        p = people.get(r["id"], {})
        _put(it, "doers", [handles[m] for m in p.get("doer", []) if m in handles])
        _put(it, "reviewers", [handles[m] for m in p.get("reviewer", []) if m in handles])
        if r["parent_id"] and r["parent_id"] != pid:
            _put(it, "parent", here.get(r["parent_id"]) or refs.get(r["parent_id"]))
        _put(it, "sprint", sprints.get(r["sprint_id"]))
        _put(it, "milestone", ms_slug.get(r["milestone_id"]))
        for rel in ("needs", "relates", "duplicates"):
            _put(it, rel, rels.get(r["id"], {}).get(rel))
        for f in ("hill", "priority", "estimate", "ref"):
            _put(it, f, r[f])
        _put(it, "labels", db.loads(r["labels"]))
        _put(it, "done_when", db.loads(r["done_when"]))
        items.append(common(r, it))

    milestones = {}
    for m in ms_rows:
        out = {"title": m["title"]}
        for f in ("target", "deadline", "why", "body", "ref"):
            _put(out, f, m[f])
        _put(out, "x", db.loads(m["extra"]))
        milestones[m["slug"]] = out
    mirrors = {r["tool"]: json.loads(r["spec"]) for r in conn.execute(
        "SELECT tool, spec FROM project_mirrors WHERE project_id = ? ORDER BY tool", (pid,))}
    index = {r["slug"]: r["id"] for r in rows} | {r["ref"]: r["id"] for r in rows if r["ref"]}
    return {"project": proj, "mirrors": mirrors, "milestones": milestones, "items": items}, index


def _file(data: dict) -> syntax.ProjectFile:
    return syntax.ProjectFile(project=data["project"], mirrors=data["mirrors"], milestones=data["milestones"],
                              items=data["items"])


def _same(a: dict, b: dict) -> bool:
    return json.dumps(a, sort_keys=True) == json.dumps(b, sort_keys=True)


def _keep(conn, project: dict, data: dict, text: str) -> int:
    """Keep this file under the next revision (or the last one, if it says the same); its revision."""
    last = conn.execute("""SELECT revision, items FROM project_files WHERE project_id = ?
                           ORDER BY revision DESC LIMIT 1""", (project["id"],)).fetchone()
    if last and _same(json.loads(last["items"]), data):
        conn.execute("UPDATE project_files SET text = ? WHERE project_id = ? AND revision = ?",
                     (text, project["id"], last["revision"]))
        return last["revision"]
    rev = (last["revision"] if last else 0) + 1
    conn.execute("""INSERT INTO project_files (workspace_id, project_id, revision, text, items, created_at)
                    VALUES (?, ?, ?, ?, ?, ?)""",
                 (project["workspace_id"], project["id"], rev, text, json.dumps(data, sort_keys=True), db.now()))
    conn.execute("DELETE FROM project_files WHERE project_id = ? AND revision <= ?", (project["id"], rev - KEEP))
    return rev


def read(conn, project: dict) -> tuple[str, int]:
    """The project's file now, and its revision (send it back as If-Match with an edit). Inside the
    caller's transaction. The text keeps the comments and order of the last file applied."""
    data, _ = export(conn, project)
    last = conn.execute("""SELECT revision, text, items FROM project_files WHERE project_id = ?
                           ORDER BY revision DESC LIMIT 1""", (project["id"],)).fetchone()
    if last and _same(json.loads(last["items"]), data):
        return last["text"], last["revision"]
    text = syntax.render_project(_file(data), base_text=last["text"] if last else None)
    return text, _keep(conn, project, data, text)


# ---------------------------------------------------------------- applying a file


def _merge(parsed: dict, current: dict, base: dict | None, fields, where: str, conflicts: list) -> dict:
    """Three-way, field by field, as the syntax's diff does items: what the file changed since `base`,
    unless the board changed it too, to something else. Without a base, the file wins."""
    base = current if base is None else base
    out = {}
    for f in fields:
        pv, bv, cv = parsed.get(f), base.get(f), current.get(f)
        if pv == bv:
            continue
        if cv != bv and cv != pv:
            conflicts.append({"ref": where, "field": f, "base": bv, "file": pv, "current": cv})
        elif pv != cv:
            out[f] = pv
    return out


class _Apply:
    def __init__(self, conn, project: dict, by: int | None, index: dict[str, int]):
        self.conn, self.project, self.by, self.ws = conn, project, by, project["workspace_id"]
        self.ids = dict(index)
        self.members: dict[str, int] = {}

    def member(self, handle: str | None) -> int | None:
        if not handle:
            return None
        h = handle.lstrip("@").lower()
        if h not in self.members:
            row = self.conn.execute("""SELECT m.id FROM members m JOIN workspace_members wm ON wm.member_id = m.id
                                       WHERE wm.workspace_id = ? AND m.handle = ?""", (self.ws, h)).fetchone()
            if row is None:
                raise pj.ProjectError(f"no member @{h} in this workspace")
            self.members[h] = row[0]
        return self.members[h]

    def item(self, key: str) -> int:
        """An item named in the file: a slug here, or a ref anywhere in the workspace."""
        if key in self.ids:
            return self.ids[key]
        try:
            return pj.item(self.conn, self.ws, key)["id"]
        except LookupError:
            raise pj.ProjectError(f"no item {key}") from None

    def sprint(self, name: str | None) -> int | None:
        if not name:
            return None
        row = self.conn.execute("SELECT id FROM sprints WHERE workspace_id = ? AND name = ? ORDER BY id DESC",
                                (self.ws, name)).fetchone()
        if row is None:
            raise pj.ProjectError(f"no sprint {name!r}: sprints come from the workspace file")
        return row[0]

    def milestone(self, slug: str | None) -> int | None:
        if not slug:
            return None
        row = self.conn.execute("SELECT id FROM milestones WHERE project_id = ? AND slug = ?",
                                (self.project["id"], slug)).fetchone()
        if row is None:
            raise pj.ProjectError(f"no milestone {slug!r} in {self.project['ref']}")
        return row[0]

    def changes(self, fields: dict) -> tuple[dict, dict, dict]:
        """A file's fields → core's columns, people and relations."""
        cols, people, rels = {}, {}, {}
        for f, v in fields.items():
            if f in ("owner", "lead"):
                cols[f + "_id"] = self.member(v)
            elif f in ("doers", "reviewers"):
                people[f] = [self.member(h) for h in v or ()]
            elif f in ("needs", "relates", "duplicates"):
                rels[f] = [self.item(k) for k in v or ()]
            elif f == "links":
                rels["links"] = list(v or ())
            elif f == "parent":
                cols["parent_id"] = self.item(v) if v else self.project["id"]
            elif f == "sprint":
                cols["sprint_id"] = self.sprint(v)
            elif f == "milestone":
                cols["milestone_id"] = self.milestone(v)
            elif f == "initiative":
                row = self.conn.execute("""SELECT id FROM items WHERE workspace_id = ? AND level = 'initiative'
                                           AND slug = ?""", (self.ws, v)).fetchone() if v else None
                if v and row is None:
                    raise pj.ProjectError(f"no initiative {v!r}: initiatives come from the workspace file")
                cols["parent_id"] = row[0] if row else None
            elif f == "x":
                cols["extra"] = v
            elif f in ("title", "kind", "slug", "held", "team", "priority", "estimate", "target", "deadline",
                       "why", "appetite", "hill", "labels", "done_when", "body"):
                cols[f] = v
        return cols, people, rels

    def create(self, op: dict) -> str:
        f = dict(op["fields"])
        later = {r: f.pop(r) for r in ("needs", "relates", "duplicates") if r in f}
        cols, people, rels = self.changes({k: v for k, v in f.items() if k not in ("state", "outcome", "ref")})
        cols.setdefault("parent_id", self.project["id"])
        title, kind = cols.pop("title", None) or op["slug"], cols.pop("kind", None)
        cols.pop("slug", None)
        iid = pj.create(self.conn, self.ws, self.by, level=op["level"], title=title, kind_name=kind,
                        ref=f.get("ref"), state=f.get("state"), outcome=f.get("outcome"),
                        parent_id=cols.pop("parent_id"), slug=op["slug"], doers=people.get("doers", ()),
                        reviewers=people.get("reviewers", ()), links=rels.get("links", ()), **cols)
        self.ids[op["slug"]] = iid
        ref = self.conn.execute("SELECT ref FROM items WHERE id = ?", (iid,)).fetchone()[0]
        if ref:
            self.ids[ref] = iid
        self.later.append((iid, later))
        return ref

    def run(self, ops: list[dict]) -> dict[str, str]:
        """The diff's operations, in its order (creates first, parents before children); relations to
        new items once they all exist. Returns the refs the new items got, by slug."""
        made, self.later = {}, []
        for op in ops:
            if op["op"] == "create":
                made[op["slug"]] = self.create(op)
                continue
            it = pj.item(self.conn, self.ws, op["ref"])
            if op["op"] == "update":
                fields = dict(op["fields"])
                xs = {k[2:]: fields.pop(k) for k in list(fields) if k.startswith("x.")}
                cols, people, rels = self.changes(fields)
                if xs:
                    extra = db.loads(it["extra"]) or {}
                    for tool, v in xs.items():
                        if v is None:
                            extra.pop(tool, None)
                        else:
                            extra[tool] = v
                    cols["extra"] = extra
                pj.update(self.conn, it, self.by, cols, people=people or None, relations=rels or None)
            elif op["op"] == "move":
                if pj.state_for(pj.kind(self.conn, self.ws, it["kind"]), op["to"])["name"] == it["state"]:
                    self.conn.execute("UPDATE items SET outcome = ?, revision = revision + 1 WHERE id = ?",
                                      (op.get("outcome"), it["id"]))   # only the outcome changed
                else:
                    pj.move(self.conn, it, op["to"], self.by, reason="file", outcome=op.get("outcome"))
            elif op["op"] == "drop":
                pj.move(self.conn, it, "dropped", self.by, reason="taken out of the file", outcome="not_planned")
        for iid, rels in self.later:
            if rels:
                pj._relations(self.conn, self.ws, iid, **{k: [self.item(x) for x in v] for k, v in rels.items()})
        return made


def apply(conn, workspace_id: int, key: str, text: str, by: int | None, revision: int | None) -> dict:
    """Apply a project file (making the project if it's new). Inside the caller's transaction: on any
    error, raise, and the caller rolls everything back. Returns {project, revision, text, operations,
    created}."""
    ks = kinds(conn, workspace_id)
    try:
        pf = syntax.parse_project(text, ks)
    except syntax.ProjectFileError as e:
        raise FileProblems([p.as_dict() for p in e.problems]) from None
    pf.project.setdefault("kind", "project")   # left out, a project is a plain one
    if pf.project.get("key") != key.upper():
        raise FileProblems([{"line": 0, "column": 0,
                             "message": f"this file is for {pf.project.get('key')}, not {key.upper()}"}])
    try:
        project = pj.item(conn, workspace_id, key)
    except LookupError:
        project = None
    if project is not None and project["level"] != "project":
        raise pj.ProjectError(f"{key} isn't a project")

    conflicts: list[dict] = []
    ops: list[dict] = []
    if project is None:
        if revision is not None:
            raise LookupError(f"no project {key}")
        pid = pj.create(conn, workspace_id, by, level="project", title=pf.project["title"], key=key.upper())
        project = pj.item(conn, workspace_id, pid)
        ops.append({"op": "create", "ref": key.upper(), "level": "project"})
    current, index = export(conn, project, dropped=True)
    base = None
    if revision is not None:
        row = conn.execute("SELECT items FROM project_files WHERE project_id = ? AND revision = ?",
                           (project["id"], revision)).fetchone()
        if row is None:
            raise FileConflict([{"ref": key.upper(), "field": "revision",
                                 "message": f"revision {revision} is too old: read the file again"}],
                               _latest(conn, project))
        base = json.loads(row["items"])

    # the project's own fields and its mirrors, three ways; then its milestones; then the items (the diff)
    pfields = [f for f in syntax.model.PROJECT_FIELDS if f not in ("key", "state", "outcome", "x")]
    pchanges = _merge(pf.project, current["project"], base and base["project"], pfields, key.upper(), conflicts)
    px = _merge(pf.project.get("x") or {}, current["project"].get("x") or {},
                (base["project"].get("x") or {}) if base else None, set(pf.project.get("x") or {}), key.upper(),
                conflicts)
    mirrors = _merge(pf.mirrors, current["mirrors"], base and base["mirrors"],
                     set(pf.mirrors) | set(current["mirrors"]) | set((base or {}).get("mirrors") or {}),
                     key.upper(), conflicts)
    pstate = None
    if pf.project.get("state"):
        ps, bs, cs = pf.project["state"], (base or current)["project"].get("state"), current["project"]["state"]
        if ps != bs or base is None:
            if cs != bs and cs != ps:
                conflicts.append({"ref": key.upper(), "field": "state", "base": bs, "file": ps, "current": cs})
            elif ps != cs:
                pstate = (ps, pf.project.get("outcome"))

    ms_ops = []
    bms = (base or {}).get("milestones")
    for slug in list(pf.milestones) + [s for s in current["milestones"] if s not in pf.milestones]:
        p, c = pf.milestones.get(slug), current["milestones"].get(slug)
        b = bms.get(slug) if bms is not None else c
        if p is None:
            if bms is not None and b is not None:   # its author took it out
                ms_ops.append(("delete", slug, None))
        elif c is None:
            ms_ops.append(("create", slug, p))
        else:
            ch = _merge(p, c, b or c, syntax.model.MILESTONE_FIELDS, f"milestone {slug}", conflicts)
            if ch:
                ms_ops.append(("update", slug, ch))

    item_ops, item_conflicts = syntax.diff(pf.items, current["items"], base["items"] if base else None, ks)
    conflicts += item_conflicts
    if conflicts:
        raise FileConflict(conflicts, _latest(conn, project))

    # apply, all in the caller's transaction
    run = _Apply(conn, project, by, index)
    if pchanges or px:
        cols, _, rels = run.changes(pchanges)
        if px:
            extra = db.loads(project["extra"]) or {}
            extra.update(px)
            cols["extra"] = {k: v for k, v in extra.items() if v is not None}
        pj.update(conn, project, by, cols, relations=rels or None)
        ops.append({"op": "update", "ref": key.upper(), "fields": {**pchanges, **{f"x.{k}": v for k, v in px.items()}}})
    if pstate:
        project = pj.item(conn, workspace_id, project["id"])
        pj.move(conn, project, pstate[0], by, reason="file", outcome=pstate[1])
        ops.append({"op": "move", "ref": key.upper(), "to": pstate[0]})
    for tool, spec in mirrors.items():
        if spec is None:
            conn.execute("DELETE FROM project_mirrors WHERE project_id = ? AND tool = ?", (project["id"], tool))
        else:
            conn.execute("""INSERT INTO project_mirrors (project_id, tool, spec) VALUES (?, ?, ?)
                            ON CONFLICT (project_id, tool) DO UPDATE SET spec = excluded.spec""",
                         (project["id"], tool, json.dumps(spec)))
    for what, slug, fields in ms_ops:
        _milestone(conn, project, what, slug, fields)
        ops.append({"op": f"milestone.{what}", "slug": slug})
    made = run.run(item_ops)
    ops += item_ops

    project = pj.item(conn, workspace_id, project["id"])
    data, _ = export(conn, project)
    out = syntax.render_project(_file(data), base_text=text)
    rev = _keep(conn, project, data, out)
    return {"project": key.upper(), "revision": rev, "text": out, "operations": ops, "created": made}


def _latest(conn, project: dict) -> int:
    row = conn.execute("SELECT MAX(revision) FROM project_files WHERE project_id = ?", (project["id"],)).fetchone()
    return row[0] or 0


def _milestone(conn, project: dict, what: str, slug: str, fields: dict | None) -> None:
    cols = ("title", "target", "deadline", "why", "body", "ref")
    if what == "delete":
        mid = conn.execute("SELECT id FROM milestones WHERE project_id = ? AND slug = ?", (project["id"], slug)).fetchone()[0]
        conn.execute("UPDATE items SET milestone_id = NULL WHERE milestone_id = ?", (mid,))
        conn.execute("DELETE FROM milestones WHERE id = ?", (mid,))
        return
    vals = {c: fields.get(c) for c in cols if c in fields}
    if "x" in fields:
        vals["extra"] = db.dumps(fields["x"]) if fields["x"] else None
    if what == "create":
        conn.execute(f"""INSERT INTO milestones (workspace_id, project_id, slug, created_at{''.join(', ' + c for c in vals)})
                         VALUES (?, ?, ?, ?{', ?' * len(vals)})""",
                     (project["workspace_id"], project["id"], slug, db.now(), *vals.values()))
    elif vals:
        conn.execute(f"UPDATE milestones SET {', '.join(c + ' = ?' for c in vals)} WHERE project_id = ? AND slug = ?",
                     (*vals.values(), project["id"], slug))
