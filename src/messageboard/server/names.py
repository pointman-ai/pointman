"""Names in, names out, ids stored (TYPES-19; James, thread 21109 [21167]: "on the internals we should be storing IDs
as the names can ofcourse change"). Every table keeps a member, a machine and a vault item as its number; this is
where a reference becomes that number, and a number its name again for an answer.

- **A reference** gives its id (`mem_7`, `machine_4`, `secret_5`), its name (`scene`, `mac-m4`, `OPENAI_API_KEY`), or
  both when they name the same one (docs/dev/types.md, "References"). None of it is protobuf: the typed layer passes
  a Ref's two fields, and the stores use the same functions.
- **What fails** raises: NotFound (none given, an id of another kind, or nothing by that id or name) and Disagree (a
  pair naming two things). The typed layer answers them 404 and 422.
- **No name is shaped like an id** (`mem_5`): id_shaped() says so, and every kind's new names are refused with it, so
  an id is never mistaken for a name.
"""

from __future__ import annotations

import re
import time

ID_SHAPED = re.compile(r"[a-z]+_[0-9]+")         # refs.toml's every name: !matches('^[a-z]+_[0-9]+$')

# each kind: its id's prefix, its table, and the column holding its name
KINDS = {"member": ("mem", "members", "handle"),
         "machine": ("machine", "machines", "name"),
         "secret": ("secret", "vault_items", "name")}


class NotFound(LookupError):
    """Nothing by what was given (or nothing given): `kind`, and `given` as it came."""

    def __init__(self, kind: str, given: str | None, said: str | None = None):
        self.kind, self.given = kind, given
        super().__init__(said or (f"no {kind} {given}" if given else f"give a {kind}'s id or its name"))


class Disagree(ValueError):
    """An id and a name that name two things: `kind`, `id`, `name`, and the name the id has (`its`)."""

    def __init__(self, kind: str, id: str, name: str, its: str):
        self.kind, self.id, self.name, self.its = kind, id, name, its
        super().__init__(f"{id} is {its}, not {name}")


def id_shaped(name: str) -> bool:
    """Whether a name would read as an id (`mem_5`, `machine_4`): no new name of any kind may be."""
    return bool(ID_SHAPED.fullmatch(name or ""))


def shaped(name: str) -> str:
    """Why a name shaped like an id is refused, for the error each kind's own check raises."""
    return f"{name} looks like an id (letters, _ and digits, like mem_5): a name never does, so the two can't mix"


def number(kind: str, id: str) -> int | None:
    """An id's number when it's this kind's (`machine_4` is 4), else None."""
    prefix, _, n = (id or "").partition("_")
    if prefix != KINDS[kind][0] or not (n.isascii() and n.isdigit()) or len(n) > 18 or n.startswith("0"):
        return None
    return int(n)


def ident(kind: str, n: int) -> str:
    """A number's id on the wire: machine_4."""
    return f"{KINDS[kind][0]}_{n}"


def handle_of(c, name: str) -> str:
    """The handle a member's name stands for: @scene and Scene are scene, and a handle as shown, `Atlas [Grokbot]`,
    is the handle of the member who chose it as shown (in any case), as mentions find it (board.shown_names). Any
    other name, a person's own (James Briggs), stands for no handle, so it finds nobody (MB-948)."""
    name = name.lstrip("@")
    if re.fullmatch(r"[A-Za-z0-9_-]+", name):
        return name.lower()
    from . import board     # (it imports this module)
    row = c.execute("SELECT handle FROM members WHERE handle = ? AND shown = 1 AND lower(name) = lower(?)",
                    (board.slug_of(name), name)).fetchone()
    return row[0] if row else name


def _clean(c, kind: str, name: str | None) -> str | None:
    if not name:
        return None
    return handle_of(c, name) if kind == "member" else name


def _one(c, kind: str, id: str | None, name: str | None, ws: int | None = None) -> int:
    _, table, col = KINDS[kind]
    name = _clean(c, kind, name)
    scope, args = ("", ()) if ws is None else (" AND workspace_id = ?", (ws,))
    if id:
        n = number(kind, id)
        row = n is not None and c.execute(f"SELECT {col} FROM {table} WHERE id = ?{scope}", (n, *args)).fetchone()
        if not row:
            raise NotFound(kind, id)
        if name is not None and row[0] != name:
            raise Disagree(kind, id, name, row[0])
        return n
    if name is None:
        raise NotFound(kind, None)
    row = c.execute(f"SELECT id FROM {table} WHERE {col} = ?{scope}", (name, *args)).fetchone()
    if row is None:
        raise NotFound(kind, name)
    return row[0]


def _names(c, kind: str, ns, ws: int | None = None) -> dict[int, str]:
    _, table, col = KINDS[kind]
    ns = sorted({int(n) for n in ns if n is not None})
    if not ns:
        return {}
    scope, args = ("", ()) if ws is None else (" AND workspace_id = ?", (ws,))
    return {r[0]: r[1] for r in c.execute(f"SELECT id, {col} FROM {table} WHERE id IN ({','.join('?' * len(ns))}){scope}",
                                          (*ns, *args))}


def _ids(c, kind: str, names, ws: int | None = None, strict: bool = True) -> dict[str, int]:
    from . import answer
    _, table, col = KINDS[kind]
    want = {n: _clean(c, kind, n) for n in names if n}
    if not want:
        return {}
    known = answer.numbers(kind, ws)     # what this answer has looked up already (TYPES-20): once each
    have = {v: known[v] for v in want.values() if known is not None and v in known}
    scope, args = ("", ()) if ws is None else (" AND workspace_id = ?", (ws,))
    if vals := sorted(set(want.values()) - set(have)):
        have.update((r[1], r[0]) for r in c.execute(f"SELECT id, {col} FROM {table} WHERE {col} IN "
                                                    f"({','.join('?' * len(vals))}){scope}", (*vals, *args)))
        if known is not None:
            known.update(have)
    if strict:
        for given, clean in want.items():
            if clean not in have:
                raise NotFound(kind, given)
    return {given: have[clean] for given, clean in want.items() if clean in have}


# ---------------------------------------------------------------- a reference: its number

def member(c, id: str | None = None, name: str | None = None) -> int:
    """members.id, from mem_N or a handle (with or without @, any case)."""
    return _one(c, "member", id, name)


def machine(c, id: str | None = None, name: str | None = None) -> int:
    """machines.id, from machine_N or its name exactly."""
    return _one(c, "machine", id, name)


def secret(c, ws: int, id: str | None = None, name: str | None = None) -> int:
    """vault_items.id in workspace ws, from secret_N or its name."""
    return _one(c, "secret", id, name, ws)


# ---------------------------------------------------------------- many at once, for answers and lists

def member_names(c, ids) -> dict[int, str]:
    """{number: handle}; numbers no member has are left out."""
    return _names(c, "member", ids)


def machine_names(c, ids) -> dict[int, str]:
    return _names(c, "machine", ids)


def secret_names(c, ws: int, ids) -> dict[int, str]:
    return _names(c, "secret", ids, ws)


def machine_ids(c, names) -> dict[str, int]:
    return _ids(c, "machine", names)


def secret_ids(c, ws: int, names) -> dict[str, int]:
    return _ids(c, "secret", names, ws)


def found_ids(c, kind: str, names, ws: int | None = None) -> dict[str, int]:
    """{name as given: number} for those of `names` there are (a member, a machine, or a secret of workspace ws), in
    one statement: the others are left out, not NotFound."""
    return _ids(c, kind, names, ws, strict=False)


# ---------------------------------------------------------------- the stores' own

def machine_number(c, name: str, make: bool = True) -> int | None:
    """The number of the machine called `name`, for a store. make=True only where a node says which machine it is
    itself (its binding, its reports, a session or a key it sends): made the first time core hears of it, as its name
    was simply written before. With make=False, None for a name none has: a probe. A name a person, a file or a
    request gives goes through known_machine instead, which fails rather than make one. Core's every call says which
    (test_types19_machine_names); the default is the tests' own, a machine as its node's report makes it."""
    if not name:
        return None
    row = c.execute("SELECT id FROM machines WHERE name = ?", (name,)).fetchone()
    if row is not None or not make:
        return row[0] if row else None
    return c.execute("""INSERT INTO machines (name, created_at) VALUES (?, ?)
                        ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id""",
                     (name, time.time())).fetchone()[0]


def known_machine(c, name: str | None) -> int | None:
    """The number of the machine called `name` where a person, a file or a request names it (a workflow step, a job's
    machine, a pane, a /spawn), or core's own row does: NotFound, "no machine called X", for a name no machine has, so
    a typo or a machine's name from before its rename fails plainly rather than making an empty machine whose jobs no
    node ever takes (shipwright, thread 24392 [25179]). None for none given."""
    n = machine_number(c, name, make=False)
    if n is None and name:
        raise NotFound("machine", name, f"no machine called {name}")
    return n


def machine_named(col: str, as_: str | None = None) -> str:
    """SQL for a read that gives a machine by its name, as it did before: the name of the machine numbered in `col`
    (`r.machine_id`), under `as_` (by default the column's old name: `machine`, `wake_machine`)."""
    return f"(SELECT name FROM machines WHERE id = {col}) AS {as_ or col.rpartition('.')[2].removesuffix('_id')}"


def member_machines(m: str = "members") -> str:
    """SQL to read after a member's `*` (`m` its table or alias): its machine, spawned_machine and wake_machine by
    name, as its row gave them before."""
    return ", ".join(machine_named(f"{m}.{c}_id") for c in ("machine", "spawned_machine", "wake_machine"))


# a job (requests), call or pane with its machine by name, as `SELECT * FROM requests` gave it before:
# f"{names.JOBS} WHERE id = ?"
JOBS = f"SELECT *, {machine_named('requests.machine_id')} FROM requests"
CALLS = f"SELECT *, {machine_named('calls.machine_id')} FROM calls"
PANES = f"SELECT *, {machine_named('panes.machine_id')} FROM panes"


def machine_is(col: str, lower: bool = False) -> str:
    """SQL: the machine numbered in `col` is the one named by a ? (any case with lower=True: give the name lowered)."""
    return f"{col} IN (SELECT id FROM machines WHERE lower(name) = ?)" if lower else \
        f"{col} = (SELECT id FROM machines WHERE name = ?)"


def member_number(c, handle: str | None) -> int | None:
    """The number of the member with this handle (with or without @), for a store; None for a handle nobody has."""
    if not handle:
        return None
    row = c.execute("SELECT id FROM members WHERE handle = ?", (handle.lstrip("@").lower(),)).fetchone()
    return row[0] if row else None
