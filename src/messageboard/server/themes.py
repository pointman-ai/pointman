"""Theme files (docs/dev/themes.md; James, thread 5827 [6198]; MB-382): each theme is one TOML file, checked
against themes/schema.toml, the one list of keys the apps, core and the CLI share. The built-in ones are
themes/*.toml; a person's own are kept here (`person_themes`), the same on every device of theirs. A change
is a `themes.updated` for their apps (pg.SCHEMA's trigger) and a `themes` frame to the nodes of the machines
they approved, which keep ~/.config/pointman/themes/ in step (node/src/themes.rs)."""

from __future__ import annotations

import functools
import json
import math
import re
import tomllib
from dataclasses import dataclass
from pathlib import Path

from . import audit, db

# matched whole (fullmatch): `$` would also take a trailing newline, which the node's Rust doesn't
ID = re.compile(r"[a-z][a-z0-9-]{1,31}")
COLOR = re.compile(r"#[0-9A-Fa-f]{6}([0-9A-Fa-f]{2})?")
UNLOCK = re.compile(r"(days_in_a_row|days_on_board|decisions_answered):[0-9]+")
MAX_BYTES = 64 * 1024       # one file
MAX_THEMES = 50             # a person's
MAX_TOTAL = 2 << 20         # all of a person's: escaped as JSON with \u escapes (at most 3 × UTF-8's size), their
                            # list stays under the stream's 8 MiB answer to a node (stream.MAX_REPLY)


def folder() -> Path | None:
    """themes/ where core runs (the image's /app), else the repo's: the one with schema.toml."""
    for p in (Path.cwd() / "themes", Path(__file__).resolve().parents[3] / "themes"):
        if (p / "schema.toml").is_file():
            return p
    return None


@functools.cache
def _schema(path: Path) -> dict:
    return tomllib.loads(path.read_text())


def schema() -> dict:
    where = folder()
    if where is None:
        raise RuntimeError("no themes/schema.toml where core runs: the image copies the repo's themes/")
    return _schema(where / "schema.toml")


def builtin_ids() -> set[str]:
    where = folder()
    return {p.stem for p in where.glob("*.toml") if p.name != "schema.toml"} if where else set()


# ------------------------------------------------------------------------------------------------ checks

@dataclass(frozen=True)
class Problem:
    path: str               # the key: hues.accent, scene.layer[2].size ("" for the file itself)
    message: str
    line: int | None = None

    def __str__(self) -> str:
        where = f"line {self.line}: " if self.line else ""
        return f"{where}{self.path}: {self.message}" if self.path else f"{where}{self.message}"

    def out(self) -> dict:
        return {"path": self.path, "line": self.line, "message": self.message}


HEADER = re.compile(r"^\[(\[?)\s*([A-Za-z0-9_.-]+)\s*\]\]?\s*(#.*)?$")
KEY = re.compile(r"^([A-Za-z0-9_-]+|\"[^\"]*\")\s*=")


class Lines:
    """Where each table and key is in the file: the line a problem names (tomllib keeps none)."""

    def __init__(self, text: str):
        self.tables: dict[tuple[str, int | None], int] = {}
        self.keys: dict[tuple[str, int | None, str], int] = {}
        table, index, seen = "", None, {}
        for n, raw in enumerate(text.splitlines(), 1):
            s = raw.strip()
            if m := HEADER.match(s):
                table = m.group(2)
                index = seen[table] = seen.get(table, -1) + 1 if m.group(1) else None
                self.tables.setdefault((table, index), n)
            elif m := KEY.match(s):
                self.keys.setdefault((table, index, m.group(1).strip('"')), n)

    def table(self, table: str, index: int | None = None) -> int | None:
        return self.tables.get((table, index))

    def key(self, table: str, index: int | None, key: str) -> int | None:
        return self.keys.get((table, index, key))


def check(text: str, sch: dict | None = None) -> tuple[dict | None, list[Problem]]:
    """The file as TOML and every problem with it (none: it's a theme). Each names its key and line."""
    try:
        doc = tomllib.loads(text)
        return doc, Checker(sch or schema(), Lines(text)).file(doc)
    except tomllib.TOMLDecodeError as e:
        m = re.search(r"at line (\d+)", str(e))
        return None, [Problem("", f"isn't TOML: {re.sub(r' [(]at line.*', '', str(e))}",
                              int(m.group(1)) if m else None)]
    except RecursionError:
        return None, [Problem("", "isn't a theme: its arrays or tables are nested too deep")]


def check_theme(theme_id: str, text: str) -> list[Problem]:
    """Every problem with `text` as the theme of yours called `theme_id` (its file's name)."""
    if not ID.fullmatch(theme_id or ""):
        return [Problem("theme.id", f"{theme_id!r} isn't an id: a-z, 0-9 and -, 2 to 32, starting with a letter")]
    try:
        size = len(text.encode())
    except UnicodeEncodeError:
        return [Problem("", "isn't text: it has a lone surrogate (\\ud800 to \\udfff), which UTF-8 can't hold")]
    if size > MAX_BYTES:
        return [Problem("", f"a theme is at most {MAX_BYTES // 1024} KB")]
    doc, problems = check(text)
    if doc is None or problems:
        return problems
    lines = Lines(text)
    said = doc["theme"]["id"]
    if said != theme_id:
        return [Problem("theme.id", f"is {said!r}, but this is {theme_id!r}: a theme's id is its file's name",
                        lines.key("theme", None, "id"))]
    if theme_id in builtin_ids():
        return [Problem("theme.id", f"{theme_id} is a built-in theme's: yours need their own, like "
                        f"`pointman themes new my-{theme_id} --from {theme_id}`", lines.key("theme", None, "id"))]
    return []


class Checker:
    def __init__(self, sch: dict, lines: Lines):
        self.sch, self.lines = sch, lines
        self.sections = {k: v for k, v in sch.items() if isinstance(v, dict) and k not in ("file", "layer")}
        self.kinds = sch.get("layer", {})
        self.system = set(sch.get("system_colors", []))
        self.problems: list[Problem] = []

    def say(self, path: str, message: str, line: int | None) -> None:
        self.problems.append(Problem(path, message, line))

    def file(self, doc: dict) -> list[Problem]:
        top = self.sch.get("file", {})
        for key, value in doc.items():
            if key in top:
                self.value(key, value, top[key], self.lines.key("", None, key))
            elif key in self.sections:
                if isinstance(value, dict):
                    self.table(key, None, value, self.sections[key].get("keys", {}))
                else:
                    self.say(key, f"is a table: [{key}]", self.lines.key("", None, key))
            else:
                self.say(key, f"isn't part of a theme: it has {', '.join([*top, *self.sections])}",
                         self.lines.table(key) or self.lines.key("", None, key))
        for key, spec in top.items():
            if spec.get("required") and key not in doc:
                self.say(key, "is missing", None)
        for name, sec in self.sections.items():
            if sec.get("required") and name not in doc:
                self.say(name, f"is missing: every theme has [{name}]", None)
        return self.problems

    def table(self, table: str, index: int | None, value: dict, keys: dict, name: str | None = None,
              called: str | None = None) -> None:
        """A table's keys against the schema's; `name` is how a problem calls it (a layer: scene.layer[i])."""
        name = name or table
        for k, v in value.items():
            line = self.lines.key(table, index, k)
            if k in keys:
                self.value(f"{name}.{k}", v, keys[k], line)
            else:
                self.say(f"{name}.{k}", f"isn't a key of {called or f'[{name}]'}: it takes {', '.join(keys)}", line)
        for k, spec in keys.items():
            if spec.get("required") and k not in value:
                self.say(f"{name}.{k}", "is missing", self.lines.table(table, index))

    def value(self, path: str, v, spec: dict, line: int | None) -> None:
        bad = self.wrong(v, spec, line, path)
        if bad:
            self.say(path, bad, line)

    def wrong(self, v, spec: dict, line: int | None, path: str) -> str | None:
        """What's wrong with `v` as `spec`'s type, if anything."""
        t, lo, hi = spec.get("type"), spec.get("min"), spec.get("max")
        if t == "int":
            if not isinstance(v, int) or isinstance(v, bool):
                return f"is a whole number, not {shown(v)}"
            if "values" in spec and v not in spec["values"]:
                return f"is {' or '.join(map(str, spec['values']))}, not {v}"
            return in_range(v, lo, hi)
        if t == "number":
            if not isinstance(v, (int, float)) or isinstance(v, bool) or not math.isfinite(v):
                return f"is a number, not {shown(v)}"
            return in_range(v, lo, hi)
        if t == "bool":
            return None if isinstance(v, bool) else f"is true or false, not {shown(v)}"
        if t == "string":
            if not isinstance(v, str):
                return f"is text, not {shown(v)}"
            if (lo is not None and len(v) < lo) or (hi is not None and len(v) > hi):
                return f"is {count(lo, hi)} characters, not {len(v)}"
            return None
        if t == "id":
            if not isinstance(v, str) or not ID.fullmatch(v):
                return f"is an id (a-z, 0-9 and -, 2 to 32, starting with a letter), not {shown(v)}"
            # `reserved`: ids the apps use themselves (the look `automatic`)
            return f"can't be {v}: the apps use that id themselves" if v in spec.get("reserved", []) else None
        if t == "enum":
            return None if v in spec.get("values", []) else f"is one of {', '.join(spec['values'])}, not {shown(v)}"
        if t == "unlock":
            return None if isinstance(v, str) and (v == "" or UNLOCK.fullmatch(v)) else \
                f"is days_in_a_row:N, days_on_board:N or decisions_answered:N, not {shown(v)}"
        if t == "color":
            return None if self.color(v) or (v == "" and spec.get("default") == "") else self.not_color(v)
        if t == "colors":
            if not isinstance(v, list):
                return f"is a list of colours, not {shown(v)}"
            if (lo is not None and len(v) < lo) or (hi is not None and len(v) > hi):
                return f"is {count(lo, hi)} colours, not {len(v)}"
            return next((f"item {i + 1} {self.not_color(c)}" for i, c in enumerate(v) if not self.color(c)), None)
        if t == "color_or_colors":
            if isinstance(v, list):     # min/max count a list's colours (2 at least); a single one isn't counted
                least = max(2, lo or 2)
                if len(v) < least or (hi is not None and len(v) > hi):
                    return f"is a colour, or a list of {count(least, hi)}, not a list of {len(v)}"
                return next((f"item {i + 1} {self.not_color(c)}" for i, c in enumerate(v) if not self.color(c)), None)
            return None if self.color(v) else self.not_color(v)
        if t in ("stops", "glows"):
            want = {"stops": ("color", "at"), "glows": ("color", "x", "y")}[t]
            if not isinstance(v, list) or (t == "stops" and not v):
                return f"is a list of {{{', '.join(want)}}}, not {shown(v)}"
            for i, item in enumerate(v, 1):
                if not isinstance(item, dict):
                    return f"item {i} is {{{', '.join(want)}}}, not {shown(item)}"
                if set(item) != set(want):
                    return f"item {i} has {', '.join(item) or 'nothing'}: it takes {', '.join(want)}"
                if not self.color(item["color"]):
                    return f"item {i}'s color {self.not_color(item['color'])}"
                for k in want[1:]:
                    n = item[k]
                    if not isinstance(n, (int, float)) or isinstance(n, bool) or not 0 <= n <= 1:
                        return f"item {i}'s {k} is a number from 0 to 1, not {shown(n)}"
            return None
        if t == "layers":
            if not isinstance(v, list) or not all(isinstance(x, dict) for x in v):
                return f"is [[{path}]] tables, not {shown(v)}"
            if (lo is not None and len(v) < lo) or (hi is not None and len(v) > hi):
                over = self.lines.table(path, int(hi)) if hi is not None and len(v) > hi else None
                self.say(path, f"is {count(lo, hi)} layers, not {len(v)}", over)    # the first one over
                return None
            table = path    # scene.layer: each is a [[scene.layer]]
            for i, layer in enumerate(v):
                name = f"{path}[{i}]"
                kind = layer.get("kind")
                if kind is None:
                    self.say(f"{name}.kind", f"is missing: one of {', '.join(self.kinds)}", self.lines.table(table, i))
                elif not isinstance(kind, str) or kind not in self.kinds:
                    self.say(f"{name}.kind", f"is one of {', '.join(self.kinds)}, not {shown(kind)}",
                             self.lines.key(table, i, "kind"))
                else:
                    self.table(table, i, {k: x for k, x in layer.items() if k != "kind"},
                               self.kinds[kind].get("keys", {}), name, f"a {kind} layer")
            return None
        return f"has a type themes/schema.toml says ({t}) that core doesn't know"

    def color(self, v) -> bool:
        if not isinstance(v, str):
            return False
        if v.startswith("system."):
            return v[7:] in self.system
        return bool(COLOR.fullmatch(v))

    def not_color(self, v) -> str:
        return f"is a colour (\"#RRGGBB\", \"#RRGGBBAA\" or \"system.<name>\"), not {shown(v)}"


def shown(v) -> str:
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, str):
        return json.dumps(v, ensure_ascii=False)     # quoted, a newline as \n
    if isinstance(v, dict):
        return "a table"
    if isinstance(v, list):
        return "a list"
    return str(v)


def in_range(v, lo, hi) -> str | None:
    if (lo is not None and v < lo) or (hi is not None and v > hi):
        return f"is {count(lo, hi)}, not {v}"
    return None


def count(lo, hi) -> str:
    if lo is not None and hi is not None:
        return str(lo) if lo == hi else f"{lo} to {hi}"
    return f"at least {lo}" if lo is not None else f"at most {hi}"


# ------------------------------------------------------------------------------------------------ storage

class Refused(Exception):
    def __init__(self, status: int, message: str, problems: list[Problem] | None = None):
        super().__init__(message)
        self.status, self.message, self.problems = status, message, problems or []


def get(conn, member_id: int) -> dict:
    """{person, version, themes: [{id, toml, updated_at}] by id, updated_at, updated_by}."""
    person = conn.execute("SELECT handle FROM members WHERE id = ?", (member_id,)).fetchone()
    row = conn.execute("SELECT * FROM person_themes WHERE member_id = ?", (member_id,)).fetchone()
    by = None
    if row and row["updated_by"]:
        m = conn.execute("SELECT handle FROM members WHERE id = ?", (row["updated_by"],)).fetchone()
        by = m["handle"] if m else None
    files = conn.execute("SELECT id, toml, updated_at FROM person_theme_files WHERE member_id = ? ORDER BY id",
                         (member_id,)).fetchall()
    return {"person": person["handle"] if person else None, "version": row["version"] if row else 0,
            "themes": [{"id": f["id"], "toml": f["toml"], "updated_at": f["updated_at"]} for f in files],
            "updated_at": row["updated_at"] if row else None, "updated_by": by}


def version(conn, member_id: int) -> int:
    """Their themes' version (0 for none yet), as `themes.updated` carries it: an app fetches them once it moved."""
    row = conn.execute("SELECT version FROM person_themes WHERE member_id = ?", (member_id,)).fetchone()
    return row["version"] if row else 0


def save(conn, member_id: int, version: int, theme_id: str, text: str | None, by: int) -> dict:
    """Set the theme `theme_id` to `text` (None: delete it), if `version` is the one they read (0 for none
    yet). Each file is a row of its own, so a save writes only that one (with the version, in person_themes).
    A `themes.updated` goes to their apps (pg.SCHEMA's trigger); an audit row says which."""
    if text is not None:
        problems = check_theme(theme_id, text)
        if problems:
            more = f" (and {len(problems) - 1} more)" if len(problems) > 1 else ""
            raise Refused(400, f"{theme_id}.toml: {problems[0]}{more}", problems)
    t = db.now()
    with db.transaction(conn):
        row = conn.execute("SELECT version FROM person_themes WHERE member_id = ? FOR UPDATE",
                           (member_id,)).fetchone()
        if (row["version"] if row else 0) != version:
            raise Refused(409, f"your themes are at version {row['version'] if row else 0} now: read them again")
        was = conn.execute("SELECT toml FROM person_theme_files WHERE member_id = ? AND id = ?",
                           (member_id, theme_id)).fetchone()
        if text is None:
            if was is None:
                raise Refused(404, f"you have no theme called {theme_id}")
            conn.execute("DELETE FROM person_theme_files WHERE member_id = ? AND id = ?", (member_id, theme_id))
        else:
            if was is not None and was["toml"] == text:
                return get(conn, member_id)
            if was is None and conn.execute("SELECT count(*) FROM person_theme_files WHERE member_id = ?",
                                            (member_id,)).fetchone()[0] >= MAX_THEMES:
                raise Refused(400, f"you have {MAX_THEMES} themes, the most there can be: delete one first")
            others = conn.execute("""SELECT COALESCE(sum(octet_length(toml)), 0) FROM person_theme_files
                                     WHERE member_id = ? AND id <> ?""", (member_id, theme_id)).fetchone()[0]
            if others + len(text.encode()) > MAX_TOTAL:
                raise Refused(400, f"your themes would come to {(others + len(text.encode())) // 1024} KB, over the "
                                   f"{MAX_TOTAL >> 20} MB there can be: make room first")
            conn.execute("""INSERT INTO person_theme_files (member_id, id, toml, updated_at) VALUES (?, ?, ?, ?)
                            ON CONFLICT (member_id, id) DO UPDATE SET toml = excluded.toml,
                            updated_at = excluded.updated_at""", (member_id, theme_id, text, t))
        if row is None:
            conn.execute("""INSERT INTO person_themes (member_id, version, updated_at, updated_by)
                            VALUES (?, 1, ?, ?)""", (member_id, t, by))
        else:
            conn.execute("""UPDATE person_themes SET version = version + 1, updated_at = ?, updated_by = ?
                            WHERE member_id = ?""", (t, by, member_id))
        audit.record(conn, by, "themes.set", f"member:{member_id}",
                     {"theme": theme_id, "deleted": text is None})
    return get(conn, member_id)
