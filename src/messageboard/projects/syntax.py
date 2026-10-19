"""Project files in TOML: parse them into canonical items, and write items back as TOML.

Spec: docs/dev/projects.md, section 2. Two kinds of file:
- a **project file**: `[project]`, `[project.<tool>]` mirrors, `[milestone.<slug>]`, `[epic.<slug>]`
  and `[task.<slug>]`;
- the **workspace file**: `[team.<slug>]`, `[initiative.<slug>]` and `[kind.<name>]`.

Canonical items are plain JSON-ready dicts with the spec's field names: dates are ISO strings, and an
item carries its `slug` and `level`. Anything wrong in a file is reported with its line and column
(ProjectFileError.problems), and nothing is half-read. Writing back goes through tomlkit, so a
person's comments and order survive when the board fills in refs or states.
"""

from __future__ import annotations

import datetime as dt
import difflib
import re
import tomllib
from dataclasses import dataclass, field

import tomlkit
from tomlkit.items import Table

from . import model as m

ITEM_LEVELS = ("epic", "task")
PROJECT_FILE_TABLES = ("project", "milestone", "epic", "task")
WORKSPACE_FILE_TABLES = ("team", "initiative", "kind")
LED_BY = ("board", "linear", "github", "jira")


@dataclass
class Problem:
    line: int
    column: int
    message: str

    def __str__(self) -> str:
        return f"line {self.line}, column {self.column}: {self.message}"

    def as_dict(self) -> dict:
        return {"line": self.line, "column": self.column, "message": self.message}


class ProjectFileError(ValueError):
    """A file that can't be applied. `problems` lists each with its line and column."""

    def __init__(self, problems: list[Problem]):
        self.problems = sorted(problems, key=lambda p: (p.line, p.column))
        super().__init__("; ".join(str(p) for p in self.problems))


@dataclass
class ProjectFile:
    project: dict
    mirrors: dict = field(default_factory=dict)       # tool → its [project.<tool>] table, as written
    milestones: dict = field(default_factory=dict)    # slug → fields
    items: list[dict] = field(default_factory=list)   # epics then tasks, in file order


# ---- where things are in the text ----------------------------------------------------------------

_HEADER = re.compile(r"^\s*\[(?!\[)\s*([^\]]+?)\s*\]\s*(?:#.*)?$")
_KEY = re.compile(r"^(\s*)([A-Za-z0-9_\-]+(?:\s*\.\s*[A-Za-z0-9_\-\"]+)*)\s*=")


def _split_dotted(s: str) -> tuple[str, ...]:
    return tuple(p.strip().strip('"').strip("'") for p in s.split("."))


class _Locator:
    """Line and column for a table or key path, found by scanning the text (tomllib gives none)."""

    def __init__(self, text: str):
        self.at: dict[tuple[str, ...], tuple[int, int]] = {}
        table: tuple[str, ...] = ()
        in_multiline = False
        for n, line in enumerate(text.splitlines(), 1):
            if in_multiline:
                if line.count('"""') % 2 == 1 or line.count("'''") % 2 == 1:
                    in_multiline = False
                continue
            h = _HEADER.match(line)
            if h:
                table = _split_dotted(h.group(1))
                for i in range(1, len(table) + 1):   # [task.a] also places [task]
                    self.at.setdefault(table[:i], (n, line.index("[") + 1))
                continue
            k = _KEY.match(line)
            if k:
                path = table + _split_dotted(k.group(2))
                self.at.setdefault(path, (n, len(k.group(1)) + 1))
                if line.count('"""') % 2 == 1 or line.count("'''") % 2 == 1:
                    in_multiline = True

    def __call__(self, *path: str) -> tuple[int, int]:
        for i in range(len(path), 0, -1):
            if path[:i] in self.at:
                return self.at[path[:i]]
        return (1, 1)


class _Checker:
    def __init__(self, text: str):
        self.where = _Locator(text)
        self.problems: list[Problem] = []

    def add(self, path: tuple[str, ...], message: str) -> None:
        line, col = self.where(*path)
        self.problems.append(Problem(line, col, message))

    def done(self) -> None:
        if self.problems:
            raise ProjectFileError(self.problems)


def _load(text: str) -> dict:
    try:
        return tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        msg = str(e)
        at = re.search(r"\(at line (\d+), column (\d+)\)", msg)
        if at:
            msg = msg[: at.start()].strip()
            raise ProjectFileError([Problem(int(at.group(1)), int(at.group(2)), msg)]) from None
        at = re.search(r"\(at end of document\)", msg)
        line = text.count("\n") + 1
        raise ProjectFileError([Problem(line, 1, msg.replace("(at end of document)", "").strip()
                                        + " at the end of the file")]) from None


def _hint(name: str, known) -> str:
    close = difflib.get_close_matches(name, list(known), n=1)
    return f" (did you mean {close[0]!r}?)" if close else ""


def _iso(v):
    if isinstance(v, dt.datetime):
        return v.isoformat()
    if isinstance(v, dt.date):
        return v.isoformat()
    if isinstance(v, dict):
        return {k: _iso(x) for k, x in v.items()}
    if isinstance(v, list):
        return [_iso(x) for x in v]
    return v


def _fields(ck: _Checker, path: tuple[str, ...], table: dict, schema: dict[str, str],
            skip: tuple[str, ...] = ()) -> dict:
    """Check `table` against `schema` and return its canonical fields."""
    out: dict = {}
    for name, value in table.items():
        if name in skip:
            continue
        kind = schema.get(name)
        at = path + (name,)
        if kind is None:
            ck.add(at, f"unknown field {name!r}{_hint(name, schema)}; put a tool's own fields under x.<tool>")
            continue
        ok = True
        if kind == "str":
            ok = isinstance(value, str)
            what = "text in quotes"
        elif kind == "member":
            ok = isinstance(value, str) and bool(m.MEMBER.match(value))
            what = 'a member, like "@james"'
        elif kind == "members":
            ok = isinstance(value, list) and all(isinstance(v, str) and m.MEMBER.match(v) for v in value)
            what = 'a list of members, like ["@james", "@pm"]'
        elif kind == "ref":
            ok = isinstance(value, str) and bool(m.SLUG.match(value) or m.REF.match(value))
            what = 'a slug in this file or a ref, like "core-model" or "MB-14"'
        elif kind == "refs":
            ok = isinstance(value, list) and all(
                isinstance(v, str) and (m.SLUG.match(v) or m.REF.match(v)) for v in value)
            what = 'a list of slugs or refs, like ["core-model", "MB-14"]'
        elif kind == "strs":
            ok = isinstance(value, list) and all(isinstance(v, str) for v in value)
            what = "a list of text"
        elif kind == "date":
            ok = isinstance(value, dt.date) and not isinstance(value, dt.datetime)
            what = "a date, like 2026-10-31 (no quotes)"
        elif kind == "number":
            ok = isinstance(value, (int, float)) and not isinstance(value, bool)
            what = "a number"
        elif kind == "duration":
            ok = isinstance(value, str) and bool(m.DURATION.match(value))
            what = 'a duration in days or weeks, like "3w" or "10d"'
        elif kind == "bool":
            ok = isinstance(value, bool)
            what = "true or false (no quotes)"
        elif kind == "table":
            ok = isinstance(value, dict)
            what = "a table, like x.linear.field = …"
        if not ok:
            ck.add(at, f"{name} should be {what}")
            continue
        if name == "body":   # the newline before a multi-line body's closing """ isn't part of it
            value = value.removesuffix("\n")
        out[name] = _iso(value)
    return out


def _check_item_semantics(ck: _Checker, path: tuple[str, ...], level: str, item: dict,
                          kinds: dict[str, dict]) -> None:
    kind = item.setdefault("kind", level)
    spec = kinds.get(kind)
    if spec is None:
        ck.add(path + ("kind",), f"unknown kind {kind!r}{_hint(kind, kinds)}")
        return
    if spec["level"] != level:
        ck.add(path + ("kind",), f"kind {kind!r} is for a {spec['level']}, not a {level}")
        return
    if "state" in item:
        name = m.state_name(kinds, kind, item["state"])
        if name is None:
            names = ", ".join(s["name"] for s in spec["states"])
            ck.add(path + ("state",), f"{kind} has no state {item['state']!r}; its states are {names}")
        else:
            item["state"] = name
    if "outcome" in item:
        if item["outcome"] not in m.OUTCOMES:
            ck.add(path + ("outcome",), f"outcome is one of {', '.join(m.OUTCOMES)}")
        elif "state" not in item or m.category(kinds, kind, item["state"]) not in m.CLOSED_CATEGORIES:
            ck.add(path + ("outcome",), "an outcome needs a done or dropped state")
    if "priority" in item and item["priority"] not in m.PRIORITIES:
        ck.add(path + ("priority",), f"priority is one of {', '.join(m.PRIORITIES)}")
    if "hill" in item and item["hill"] not in m.HILL:
        ck.add(path + ("hill",), f"hill is one of {', '.join(m.HILL)}")
    if "ref" in item and not m.REF.match(item["ref"]):
        ck.add(path + ("ref",), 'a ref looks like "MB-14"')
    for rule in item.get("done_when", ()):
        try:
            m.parse_rule(rule)
        except ValueError as e:
            ck.add(path + ("done_when",), f"done_when {rule!r}: {e}")


# ---- project files -------------------------------------------------------------------------------

def parse_project(text: str, kinds: dict[str, dict] | None = None) -> ProjectFile:
    """A project file → ProjectFile, or ProjectFileError listing every problem with its place."""
    kinds = kinds or m.DEFAULT_KINDS
    data = _load(text)
    ck = _Checker(text)

    for name in data:
        if name not in PROJECT_FILE_TABLES:
            ck.add((name,), f"unknown table [{name}]{_hint(name, PROJECT_FILE_TABLES)}; a project file "
                            f"holds [project], [milestone.*], [epic.*] and [task.*]")

    raw_project = data.get("project")
    project: dict = {}
    mirrors: dict = {}
    if not isinstance(raw_project, dict):
        ck.add(("project",), "a project file needs a [project] table with a key and a title")
    else:
        for tool in m.MIRROR_TOOLS:
            if isinstance(raw_project.get(tool), dict):
                mirrors[tool] = _iso(raw_project[tool])
        project = _fields(ck, ("project",), raw_project, m.PROJECT_FIELDS, skip=tuple(mirrors))
        if "key" not in project or not m.KEY.match(project.get("key", "")):
            ck.add(("project", "key"), 'the project needs a key in capitals, like key = "MB"')
        if "title" not in project:
            ck.add(("project",), "the project needs a title")
        kind = project.setdefault("kind", "project")
        if kinds.get(kind, {}).get("level") != "project":
            ck.add(("project", "kind"), f"{kind!r} isn't a kind of project{_hint(kind, kinds)}")
        elif "state" in project:
            name = m.state_name(kinds, kind, project["state"])
            if name is None:
                ck.add(("project", "state"), f"a project has no state {project['state']!r}")
            else:
                project["state"] = name
        if "outcome" in project:
            if project["outcome"] not in m.OUTCOMES:
                ck.add(("project", "outcome"), f"outcome is how a project closed: one of {', '.join(m.OUTCOMES)}"
                                               f"; what it's for goes in goal")
            elif m.category(kinds, kind, project.get("state", "")) not in m.CLOSED_CATEGORIES:
                ck.add(("project", "outcome"), "an outcome needs a done or dropped state")

    milestones: dict = {}
    raw_ms = data.get("milestone", {})
    if not isinstance(raw_ms, dict):
        ck.add(("milestone",), "milestones are tables: [milestone.<slug>]")
        raw_ms = {}
    for slug, table in raw_ms.items():
        path = ("milestone", slug)
        if not isinstance(table, dict):
            ck.add(path, f"milestone {slug!r} should be a table: [milestone.{slug}]")
            continue
        if not m.SLUG.match(slug):
            ck.add(path, f"{slug!r}: a slug is lowercase letters, digits and dashes")
        ms = _fields(ck, path, table, m.MILESTONE_FIELDS)
        if "title" not in ms:
            ck.add(path, f"milestone {slug!r} needs a title")
        milestones[slug] = ms

    items: list[dict] = []
    seen: dict[str, str] = {}
    refs: dict[str, str] = {}
    for level in ITEM_LEVELS:
        raw = data.get(level, {})
        if not isinstance(raw, dict):
            ck.add((level,), f"{level}s are tables: [{level}.<slug>]")
            continue
        for slug, table in raw.items():
            path = (level, slug)
            if not isinstance(table, dict):
                ck.add(path, f"{slug!r} should be a table: [{level}.{slug}]")
                continue
            if not m.SLUG.match(slug):
                ck.add(path, f"{slug!r}: a slug is lowercase letters, digits and dashes")
            if slug in seen:
                ck.add(path, f"{slug!r} is already used by [{seen[slug]}.{slug}]")
                continue
            seen[slug] = level
            item = {"slug": slug, "level": level, **_fields(ck, path, table, m.ITEM_FIELDS)}
            if "title" not in table:
                ck.add(path, f"[{level}.{slug}] needs a title")
            _check_item_semantics(ck, path, level, item, kinds)
            if "ref" in item:
                if item["ref"] in refs:
                    ck.add(path + ("ref",), f"ref {item['ref']} is also on {refs[item['ref']]!r}")
                refs[item["ref"]] = slug
            items.append(item)

    by_slug = {i["slug"]: i for i in items}
    for item in items:
        path = (item["level"], item["slug"])
        parent = item.get("parent")
        if parent is not None and not m.REF.match(parent):
            target = by_slug.get(parent)
            if target is None:
                ck.add(path + ("parent",), f"parent {parent!r} isn't in this file{_hint(parent, by_slug)}")
            elif target["level"] not in m.PARENT_LEVELS[item["level"]]:
                ck.add(path + ("parent",), f"a {item['level']}'s parent can't be a {target['level']}")
        for rel in ("needs", "relates", "duplicates"):
            for other in item.get(rel, ()):
                if other == item["slug"] or other == item.get("ref"):
                    ck.add(path + (rel,), f"{item['slug']!r} can't {rel} itself")
                elif not m.REF.match(other) and other not in by_slug:
                    ck.add(path + (rel,), f"{rel}: {other!r} isn't in this file{_hint(other, by_slug)}")
        ms = item.get("milestone")
        if ms is not None and ms not in milestones:
            ck.add(path + ("milestone",), f"milestone {ms!r} isn't in this file{_hint(ms, milestones)}")

    for item in items:   # parents that loop back
        chain, cur = {item["slug"]}, item.get("parent")
        while cur in by_slug:
            if cur in chain:
                ck.add((item["level"], item["slug"], "parent"), f"{item['slug']!r} is its own ancestor")
                break
            chain.add(cur)
            cur = by_slug[cur].get("parent")
    cycle = _needs_cycle(items)
    if cycle:
        first = by_slug[cycle[0]]
        ck.add((first["level"], first["slug"], "needs"), "needs go round in a circle: " + " → ".join(cycle))

    ck.done()
    return ProjectFile(project=project, mirrors=mirrors, milestones=milestones, items=items)


def _needs_cycle(items: list[dict]) -> list[str] | None:
    graph = {i["slug"]: [n for n in i.get("needs", ()) if not m.REF.match(n)] for i in items}
    state: dict[str, int] = {}
    stack: list[str] = []

    def visit(s: str) -> list[str] | None:
        state[s] = 1
        stack.append(s)
        for n in graph.get(s, ()):
            if state.get(n) == 1:
                return stack[stack.index(n):] + [n]
            if n in graph and n not in state:
                found = visit(n)
                if found:
                    return found
        stack.pop()
        state[s] = 2
        return None

    for s in graph:
        if s not in state:
            found = visit(s)
            if found:
                return found
    return None


# ---- the workspace file --------------------------------------------------------------------------

TEAM_FIELDS = {"title": "str", "members": "members", "led_by": "str", "sprints": "table",
               "body": "str", "x": "table"}
INITIATIVE_FIELDS = {"title": "str", "kind": "str", "state": "str", "outcome": "str", "owner": "member",
                     "start": "date", "target": "date", "deadline": "date", "why": "str", "body": "str",
                     "links": "strs", "ref": "str", "x": "table"}
# a [kind.<name>] table's own keys (any other is kept under its x)
KIND_FIELDS = {"like": "str", "level": "str", "states": "states", "done_when": "strs", "stale_after": "duration"}


def parse_workspace(text: str) -> dict:
    """The workspace file → {teams, initiatives, kinds}; kinds include the defaults it changes or adds."""
    data = _load(text)
    ck = _Checker(text)
    for name in data:
        if name not in WORKSPACE_FILE_TABLES:
            ck.add((name,), f"unknown table [{name}]{_hint(name, WORKSPACE_FILE_TABLES)}; the workspace "
                            f"file holds [team.*], [initiative.*] and [kind.*]")

    kinds = {k: dict(v) for k, v in m.DEFAULT_KINDS.items()}
    for name, table in (data.get("kind") or {}).items():
        path = ("kind", name)
        if not isinstance(table, dict):
            ck.add(path, f"kind {name!r} should be a table")
            continue
        kind: dict = {}
        if "like" in table:
            base = kinds.get(table["like"])
            if base is None:
                ck.add(path + ("like",), f"no kind {table['like']!r} to start from")
                continue
            kind = {k: (list(v) if isinstance(v, list) else v) for k, v in base.items()}
        for key, value in table.items():
            at = path + (key,)
            if key == "like":
                continue
            if key == "level":
                if value not in m.LEVELS:
                    ck.add(at, f"level is one of {', '.join(m.LEVELS)}")
                kind["level"] = value
            elif key == "states":
                states = []
                for s in value if isinstance(value, list) else ():
                    if not (isinstance(s, dict) and isinstance(s.get("name"), str)
                            and s.get("category") in m.CATEGORIES):
                        ck.add(at, 'each state is { name = "…", category = "…" } with a category from '
                                   + " · ".join(m.CATEGORIES))
                        break
                    states.append({"name": s["name"], "category": s["category"]})
                else:
                    if not isinstance(value, list) or not states:
                        ck.add(at, "states should be a list of { name, category }")
                    elif len({s["name"].lower() for s in states}) != len(states):
                        ck.add(at, "two states share a name")
                    kind["states"] = states
            elif key == "done_when":
                for rule in value if isinstance(value, list) else [value]:
                    try:
                        m.parse_rule(rule)
                    except (ValueError, AttributeError) as e:
                        ck.add(at, f"done_when {rule!r}: {e}")
                kind["done_when"] = list(value) if isinstance(value, list) else []
            elif key == "stale_after":
                if not (isinstance(value, str) and m.DURATION.match(value)):
                    ck.add(at, 'stale_after is a duration, like "5d"')
                kind["stale_after"] = value
            else:
                kind.setdefault("x", {})[key] = _iso(value)
        if "level" not in kind:
            ck.add(path, f"kind {name!r} needs a level (or like = \"task\")")
        if not kind.get("states"):
            ck.add(path, f"kind {name!r} needs states")
        kinds[name] = kind

    teams = {}
    for slug, table in (data.get("team") or {}).items():
        path = ("team", slug)
        if not isinstance(table, dict):
            ck.add(path, f"team {slug!r} should be a table")
            continue
        mirrors = {t: _iso(table[t]) for t in m.MIRROR_TOOLS if isinstance(table.get(t), dict)}
        team = _fields(ck, path, table, TEAM_FIELDS, skip=tuple(mirrors))
        if "led_by" in team and team["led_by"] not in LED_BY:
            ck.add(path + ("led_by",), f"led_by is one of {', '.join(LED_BY)}")
        if "sprints" in team:
            try:
                Cadence.from_table(team["sprints"])
            except ValueError as e:
                ck.add(path + ("sprints",), str(e))
        team["mirrors"] = mirrors
        teams[slug] = team

    initiatives = {}
    for slug, table in (data.get("initiative") or {}).items():
        path = ("initiative", slug)
        if not isinstance(table, dict):
            ck.add(path, f"initiative {slug!r} should be a table")
            continue
        item = {"slug": slug, "level": "initiative", **_fields(ck, path, table, INITIATIVE_FIELDS)}
        if "title" not in item:
            ck.add(path, f"initiative {slug!r} needs a title")
        _check_item_semantics(ck, path, "initiative", item, kinds)
        initiatives[slug] = item

    ck.done()
    return {"teams": teams, "initiatives": initiatives, "kinds": kinds}


@dataclass
class Cadence:
    """A team's sprints: `sprints = { length = "2w", first = 2026-10-05, name = "Sprint {n}" }`."""

    length_days: int
    first: dt.date
    name: str = "Sprint {n}"

    @classmethod
    def from_table(cls, t: dict) -> "Cadence":
        length, first, name = t.get("length"), t.get("first"), t.get("name", "Sprint {n}")
        if not (isinstance(length, str) and m.DURATION.match(length)):
            raise ValueError('sprints need a length, like length = "2w"')
        if isinstance(first, str):
            try:
                first = dt.date.fromisoformat(first)
            except ValueError:
                first = None
        if not isinstance(first, dt.date):
            raise ValueError("sprints need the first one's start date, like first = 2026-10-05")
        if not isinstance(name, str) or "{n}" not in name:
            raise ValueError('a sprint name needs {n} for its number, like "Sprint {n}"')
        days = int(length[:-1]) * (7 if length.endswith("w") else 1)
        return cls(days, first, name)

    def sprint(self, n: int) -> dict:
        """Sprint n (from 1): its name and dates, the same in every tool it's mirrored to."""
        start = self.first + dt.timedelta(days=(n - 1) * self.length_days)
        end = start + dt.timedelta(days=self.length_days - 1)
        return {"number": n, "name": self.name.replace("{n}", str(n)),
                "start": start.isoformat(), "end": end.isoformat()}

    def number_in(self, name: str) -> int | None:
        """The number in a sprint's name under this cadence ("Sprint 3" → 3), or None if it isn't one."""
        before, _, after = self.name.partition("{n}")
        found = re.fullmatch(re.escape(before) + r"([1-9][0-9]{0,5})" + re.escape(after), name.strip())
        return int(found.group(1)) if found else None

    def number_on(self, day: dt.date) -> int | None:
        """Which sprint `day` falls in, or None before the first."""
        if day < self.first:
            return None
        return (day - self.first).days // self.length_days + 1


# ---- writing files -------------------------------------------------------------------------------

_DATE_FIELDS = {k for k, v in {**m.ITEM_FIELDS, **m.PROJECT_FIELDS}.items() if v == "date"}


def _value(name: str, v):
    if name in _DATE_FIELDS and isinstance(v, str):
        return dt.date.fromisoformat(v)
    if name == "body" and isinstance(v, str) and "\n" in v:
        return tomlkit.string(v if v.endswith("\n") else v + "\n", multiline=True)
    if isinstance(v, list):
        a = tomlkit.array()
        for x in v:
            if isinstance(x, dict):
                it = tomlkit.inline_table()
                it.update(x)
                a.append(it)
            else:
                a.append(x)
        if v and all(isinstance(x, dict) for x in v):
            a.multiline(True)
        return a
    if isinstance(v, dict) and name == "sprints":
        it = tomlkit.inline_table()
        it.update({k: (dt.date.fromisoformat(x) if k == "first" and isinstance(x, str) else x) for k, x in v.items()})
        return it
    return v


def _leaves(prefix: tuple[str, ...], d: dict):
    for k, v in d.items():
        if isinstance(v, dict) and v:
            yield from _leaves(prefix + (k,), v)
        else:
            yield prefix + (k,), v


def _set_table(t: Table, fields: dict, order: dict[str, str]) -> None:
    """Make table `t` hold exactly `fields` (x is only changed, never cleared), keeping comments."""
    for name in list(t.keys()):
        if name not in fields and name != "x" and name in order:
            del t[name]
    for name in order:
        if name not in fields:
            continue
        new = fields[name]
        if name == "x":
            old = t.get("x")
            if old is None or _iso(old.unwrap() if hasattr(old, "unwrap") else old) != new:
                if "x" in t:
                    del t["x"]
                for path, leaf in _leaves(("x",), new):   # x.linear.estimate_scale = …
                    t.add(tomlkit.key(list(path)), _value(path[-1], leaf))
            continue
        old = t.get(name)
        old_v = _iso(old.unwrap()) if hasattr(old, "unwrap") else _iso(old)
        if old is None or old_v != new:
            t[name] = _value(name, new)


def render_project(pf: ProjectFile, base_text: str | None = None) -> str:
    """A ProjectFile as TOML. With `base_text` (the file as someone last wrote it), only what changed
    is touched, so comments and order stay; tables for items not in `pf` are taken out."""
    doc = tomlkit.parse(base_text) if base_text else tomlkit.document()
    if not base_text:
        title = pf.project.get("title", "")
        doc.add(tomlkit.comment(f"{title} ({pf.project.get('key', '')}). Edit freely: the board keeps each item"))
        doc.add(tomlkit.comment("matched by its ref, so renaming or reordering is safe."))
        doc.add(tomlkit.nl())

    if "project" not in doc:
        doc["project"] = tomlkit.table()
    project = doc["project"]
    fields = {k: v for k, v in pf.project.items() if not (k == "kind" and v == "project")}
    _set_table(project, fields, m.PROJECT_FIELDS)
    for tool, table in pf.mirrors.items():
        if tool not in project:
            project[tool] = tomlkit.table()
        _set_table(project[tool], table, {k: "" for k in table})

    for section, entries, order in (
        ("milestone", {s: f for s, f in pf.milestones.items()}, m.MILESTONE_FIELDS),
        ("epic", {i["slug"]: i for i in pf.items if i["level"] == "epic"}, m.ITEM_FIELDS),
        ("task", {i["slug"]: i for i in pf.items if i["level"] == "task"}, m.ITEM_FIELDS),
    ):
        if section in doc:
            for slug in list(doc[section].keys()):
                if slug not in entries:
                    del doc[section][slug]
            if not entries:
                del doc[section]
        if not entries:
            continue
        if section not in doc:
            doc.add(section, tomlkit.table(is_super_table=True))
        container = doc[section]
        for slug, item in entries.items():
            fields = {k: v for k, v in item.items() if k not in ("slug", "level")}
            if "kind" in fields and fields["kind"] == item.get("level"):
                del fields["kind"]
            if slug not in container:
                container[slug] = tomlkit.table()
            _set_table(container[slug], fields, order)
    return tomlkit.dumps(doc)


def render_workspace(ws: dict, base_text: str | None = None) -> str:
    """The workspace file from `{teams, initiatives, kinds}` (parse_workspace's shape). Only kinds that
    differ from the built-in ones are written. With `base_text`, only what changed is touched."""
    doc = tomlkit.parse(base_text) if base_text else tomlkit.document()
    if not base_text:
        doc.add(tomlkit.comment("The workspace: teams, their sprints, initiatives and kinds of work."))
        doc.add(tomlkit.nl())

    teams = {}
    for slug, team in (ws.get("teams") or {}).items():
        fields = {k: v for k, v in team.items() if k != "mirrors"}
        teams[slug] = (fields, team.get("mirrors") or {})
    initiatives = {s: {k: v for k, v in i.items() if k not in ("slug", "level")}
                   for s, i in (ws.get("initiatives") or {}).items()}
    for i in initiatives.values():
        if i.get("kind") == "initiative":
            del i["kind"]
    kinds = {}
    for name, kind in (ws.get("kinds") or {}).items():
        if m.DEFAULT_KINDS.get(name) == kind:
            continue
        fields = {k: v for k, v in kind.items() if k in ("level", "states", "done_when", "stale_after")}
        fields.update(kind.get("x") or {})
        kinds[name] = fields

    order_team = {k: "" for k in TEAM_FIELDS}
    order_kind = {"level": "", "states": "", "done_when": "", "stale_after": ""}
    for section, entries in (("team", teams), ("initiative", initiatives), ("kind", kinds)):
        if section in doc:
            for slug in list(doc[section].keys()):
                if slug not in entries:
                    del doc[section][slug]
            if not entries:
                del doc[section]
        if not entries:
            continue
        if section not in doc:
            doc.add(section, tomlkit.table(is_super_table=True))
        container = doc[section]
        for slug, entry in entries.items():
            if slug not in container:
                container[slug] = tomlkit.table()
            t = container[slug]
            if section == "team":
                fields, mirrors = entry
                _set_table(t, fields, order_team)
                for tool, table in mirrors.items():
                    if tool not in t:
                        t[tool] = tomlkit.table()
                    _set_table(t[tool], table, {k: "" for k in table})
            elif section == "initiative":
                _set_table(t, entry, INITIATIVE_FIELDS)
            else:
                extra = {k: "" for k in entry if k not in order_kind}
                _set_table(t, entry, {**order_kind, **extra})
    return tomlkit.dumps(doc)
