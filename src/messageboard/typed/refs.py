"""Every reference by its id or its name (TYPES-20, docs/dev/types.md "References: {id, name}"), for every door: a
request's Refs resolved on the way in, each answer's filled on the way out (routes, MCP and slash commands call
`called`).

- In, `resolve`: a Ref gives its id, its name, or both. Each one that gives only its name gets its id (a past name, a
  moved task's old ref, finds it too); a name nothing has is refused (404), and so is a pair that names two things
  (422: task_412 is MB-12, not MB-13). Each that gives only its id gets its name, when there is one (an id nothing has
  is the call's own 404). An implementation then reads `.id`, and `.name` where /v1 wants a handle or a ref.
- Out, `fill`: every Ref of a kind with a name gets both halves, one query per kind an answer names, so a reader never
  makes a second call to show a name.

Members, machines and vault items resolve through names.py (TYPES-19's storage); the rest from their own tables here.
A device's name is its short name in pane addresses (iphone), among the caller's own devices: an agent's are its
person's, which only the call knows (pane_agents.pick), so a device it names by name is left for the call."""

from __future__ import annotations

import re
from collections import defaultdict
from functools import cache

from google.protobuf import descriptor as _descriptor

from pointman.v1 import options_pb2, refs_pb2

from ..server.v1.common import ApiError

INT = re.compile(r"_([1-9][0-9]*)$")


def number(id_: str) -> int | None:
    """core's number in an id (task_412 -> 412; any kind's, an item's of any level)."""
    m = INT.search(id_ or "")
    return int(m.group(1)) if m else None


# ---------------------------------------------------------------- the kinds, from refs.proto


def kind_of(name: str) -> str:
    """TaskRef -> task, FileVersionRef -> file_version."""
    return re.sub(r"(?<!^)(?=[A-Z])", "_", name.removesuffix("Ref")).lower()


@cache
def named() -> dict[str, str]:
    """Each Ref with a name, by its message's full name: its kind."""
    return {d.full_name: kind_of(d.name) for d in refs_pb2.DESCRIPTOR.message_types_by_name.values()
            if d.name.endswith("Ref") and d.name != "ObjectRef" and "name" in d.fields_by_name}


@cache
def prefix(kind: str) -> str:
    d = refs_pb2.DESCRIPTOR.message_types_by_name[f"{''.join(p.capitalize() for p in kind.split('_'))}Ref"]
    return d.GetOptions().Extensions[options_pb2.id_prefix]


LEVEL_PREFIX = {"initiative": "init", "project": "project", "epic": "epic", "task": "task"}


# ---------------------------------------------------------------- each kind: numbers to names, names to numbers


def _rows(x, sql: str, args) -> list:
    args = list(args)
    return x.c.execute(sql.format(marks=",".join("?" * len(args))), args).fetchall() if args else []


def _ws(x) -> int | None:
    return x.w.id if x.w is not None else None


def _visible(x) -> tuple[str, tuple]:
    """SQL on `ch` for the channels the reader may see named, by Linked's rule (convert.visible); with no reader (core's
    own frame for a node), all of them."""
    if getattr(x, "p", None) is None:
        return "1 = 1", ()
    from .convert import visible
    return visible(x.p.member_id)


def _names(x, kind: str, numbers: set[int]) -> dict[int, str]:
    """{number: name} for those there are; an item's (and a level's) by its key, ref or slug. Those the answer read
    already (answer.py, TYPES-15) come from its rows, by Linked's rule of whom the reader may see; the rest are read."""
    have = _had(x, kind, numbers)
    rest = numbers - set(have)
    return {**have, **(_read_names(x, kind, rest) if rest else {})}


def _had(x, kind: str, numbers: set[int]) -> dict[int, str]:
    from ..server import answer
    rows, ws = answer.rows(), _ws(x)
    if rows is None or ws is None or not numbers:
        return {}
    if kind == "workspace":
        slug = getattr(x.w, "slug", None)
        return {ws: slug} if slug and ws in numbers else {}
    if kind == "channel":
        return {n: r["name"] for n in numbers if (r := rows.channel(n, ws)) is not None and r["name"]}
    if kind == "member" and getattr(x, "p", None) is not None:
        wrote = rows.authors(ws)
        return {n: r["handle"] for n in numbers if (r := rows.members.get(n)) is not None and "handle" in r.keys()
                and ((n, ws) in rows.here or n in wrote)}
    if kind in ("item", *LEVEL_PREFIX):
        out = {}
        for n in numbers:
            if (r := rows.item(n, ws, "level", "ref", "slug")) is not None:
                if name := (r["slug"] if r["level"] == "initiative" else r["ref"]):
                    out[n] = name
        return out
    return {}


def _read_names(x, kind: str, numbers: set[int]) -> dict[int, str]:
    from ..server import names
    if kind == "member":    # only those the reader may see named, as Linked has them; anyone else is their id alone
        if x.w is None or x.p is None:   # no reader: core's own frame for a node (stream.command_frame), all named
            return names.member_names(x.c, numbers)
        from .convert import member_seen
        may, args = member_seen(x)
        return {r["id"]: r["handle"] for r in x.c.execute(
            f"SELECT m.id, m.handle FROM members m WHERE m.id IN ({','.join('?' * len(numbers))}) AND {may}",
            (*numbers, *args))} if numbers else {}
    if kind == "machine":
        return names.machine_names(x.c, numbers)
    if kind == "secret":
        return names.secret_names(x.c, _ws(x), numbers) if _ws(x) is not None else {}
    if kind == "workspace":
        return {r["id"]: r["slug"] for r in _rows(x, "SELECT id, slug FROM workspaces WHERE id IN ({marks})", numbers)}
    # an item, channel or workflow is named only in the call's workspace: one from another keeps its id alone, so its
    # call refuses it by that id rather than by another workspace's name (refsc-work [25072])
    here = "" if _ws(x) is None else f" AND workspace_id = {int(_ws(x))}"
    if kind in ("item", *LEVEL_PREFIX):
        return {r["id"]: r["slug"] if r["level"] == "initiative" else r["ref"]
                for r in _rows(x, "SELECT id, level, ref, slug FROM items WHERE id IN ({marks})" + here, numbers)
                if (r["slug"] if r["level"] == "initiative" else r["ref"])}
    if kind == "channel":   # and only one the reader may see: any other is its id alone (shipwright [25190])
        vis, args = _visible(x)
        return {r["id"]: r["name"] for r in x.c.execute(
            f"SELECT ch.id, ch.name FROM channels ch WHERE ch.id IN ({','.join('?' * len(numbers))}){here} AND {vis}",
            (*numbers, *args)) if r["name"]} if numbers else {}
    if kind == "workflow":
        return {r["id"]: r["name"] for r in _rows(x, "SELECT id, name FROM workflows WHERE id IN ({marks})" + here,
                                                  numbers)}
    if kind == "device":
        from ..server import pane_agents
        out = {}
        for member in {r["member_id"] for r in _rows(x, "SELECT member_id FROM devices WHERE id IN ({marks})",
                                                       numbers)}:
            out |= {d["id"]: d["slug"] for d in pane_agents.devices_of(x.c, member) if d["id"] in numbers}
        return out
    return {}


def _ids(x, kind: str, given: set[str]) -> dict[str, tuple[int, str]]:
    """{name as given: (number, the id's prefix)} for those there are: a past name finds it too."""
    from ..server import names
    if kind in ("member", "machine", "secret"):
        lookup = {"member": lambda: names.member_ids(x.c, given), "machine": lambda: names.machine_ids(x.c, given),
                  "secret": lambda: names.secret_ids(x.c, _ws(x), given)}[kind]
        try:
            found = lookup()
        except names.NotFound:
            found = {}
            for g in given:   # the batch stops at the first it doesn't know: the others one by one
                try:
                    found[g] = getattr(names, kind)(x.c, *(() if kind != "secret" else (_ws(x),)), name=g)
                except names.NotFound:
                    pass
        return {g: (n, prefix(kind)) for g, n in found.items()}
    if kind == "workspace":
        return {r["slug"]: (r["id"], "ws") for r in _rows(x, "SELECT id, slug FROM workspaces WHERE slug IN ({marks})",
                                                           given)}
    if kind in ("item", *LEVEL_PREFIX):
        from ..server import projects as pj
        out = {}
        for g in given:
            try:
                row = pj.item(x.c, _ws(x), g)
            except LookupError:
                continue
            out[g] = (row["id"], LEVEL_PREFIX.get(row["level"], "task"))
        if kind == "initiative" or kind == "item":
            for r in _rows(x, f"""SELECT id, slug FROM items WHERE level = 'initiative' AND workspace_id = {int(_ws(x) or 0)}
                                  AND slug IN ({{marks}})""", [g for g in given if g not in out]):
                out[r["slug"]] = (r["id"], "init")
        return out
    if kind == "channel":   # the call's workspace's channel by that name (a past one too), one the reader may see:
        out, ws = {}, int(_ws(x) or 0)   # any other is "no channel X", as for one nobody has (shipwright [25190])
        vis, args = _visible(x)
        for g in given:
            r = x.c.execute(f"""SELECT ch.id FROM channels ch WHERE ch.name = ? AND ch.deleted_at IS NULL
                                AND ch.kind <> 'dm' AND ch.workspace_id = ? AND {vis}""",
                            (g.lower(), ws, *args)).fetchone() or \
                x.c.execute(f"""SELECT n.channel_id AS id FROM channel_names n JOIN channels ch ON ch.id = n.channel_id
                                WHERE n.name = ? AND ch.workspace_id = ? AND {vis}""", (g.lower(), ws, *args)).fetchone()
            if r is not None:
                out[g] = (r["id"], "ch")
        return out
    if kind == "workflow":
        return {r["name"]: (r["id"], "flow") for r in _rows(
            x, f"SELECT id, name FROM workflows WHERE workspace_id = {int(_ws(x) or 0)} AND name IN ({{marks}})", given)}
    if kind == "device":
        from ..server import pane_agents
        if x.p is None or getattr(x.p, "kind", "") != "human":
            return {}
        return {d["slug"]: (d["id"], "dev") for d in pane_agents.devices_of(x.c, x.p.member_id) if d["slug"] in given}
    return {}


# ---------------------------------------------------------------- walking a message's Refs


@cache
def _holds(d: _descriptor.Descriptor) -> bool:
    """Whether a message can hold a named Ref anywhere inside it, so a walk skips what can't."""
    seen: set[str] = set()

    def inner(m) -> bool:
        if m.full_name in named():
            return True
        if m.full_name in seen or m.full_name.startswith("google."):
            return False
        seen.add(m.full_name)
        return any(f.message_type is not None and inner(f.message_type) for f in m.fields)
    return inner(d)


def refs_in(msg, path: str = "") -> list[tuple[str, str, object]]:
    """(where, kind, ref) for every named Ref set inside a message, in order."""
    out = []
    d = msg.DESCRIPTOR
    if d.full_name in named():
        return [(path, named()[d.full_name], msg)]
    for f, v in msg.ListFields():
        m = f.message_type
        if m is None or not _holds(m):
            continue
        where = f"{path}.{f.name}" if path else f.name
        if m.GetOptions().map_entry:
            vf = m.fields_by_name["value"]
            if vf.message_type is not None and _holds(vf.message_type):
                for k, item in v.items():
                    out += refs_in(item, f"{where}[{k}]")
        elif f.is_repeated:
            for i, item in enumerate(v):
                out += refs_in(item, f"{where}[{i}]")
        else:
            out += refs_in(v, where)
    return out


# ---------------------------------------------------------------- in and out


# A request's Ref that may name what isn't there yet, by name alone: the ask for a vault item, its first version, a
# machine you add (its call makes it, and refuses a name one has: 409), a secret your machine stores (TYPES-14).
MAY_BE_NEW = {("pointman.v1.AskSecretRequest", "secret"), ("pointman.v1.CreateSecretVersionRequest", "secret"),
              ("pointman.v1.CreateMyMachineRequest", "my_machine.machine"),
              ("pointman.v1.SaveWorkflowRequest", "workflow"), ("pointman.v1.TestWorkflowRequest", "workflow"),
              ("pointman.v1.UpdateProjectFileRequest", "project"), ("pointman.v1.RegisterAgentRequest", "machine"),
              ("pointman.v1.CreatePermissionRequest", "machine"),   # a person's rule waits for a node core hasn't met
              ("pointman.v1.StoreSecretRequest", "secret")}


def resolve(req, x, skip: tuple[str, ...] = ("workspace",)) -> None:
    """A request's Refs, each with its id: a name looked up (404 when nothing has it), a pair checked (422 when it names
    two things). A device named by name by an agent is left for its call, and so is a name MAY_BE_NEW (its id empty);
    `workspace`, the call's own, was resolved before it (workspace_key)."""
    by_kind: dict[str, list] = defaultdict(list)
    for where, kind, ref in refs_in(req):
        if ref.name and where not in skip:
            by_kind[kind].append((where, ref))
    for kind, refs in by_kind.items():
        found = _ids(x, kind, {r.name for _, r in refs})
        for where, ref in refs:
            got = found.get(ref.name)
            if got is None:
                if not ref.id and (kind == "device" or (req.DESCRIPTOR.full_name, where) in MAY_BE_NEW):
                    continue
                raise ApiError(404, "not_found", f"{where}: no {kind.replace('_', ' ')} {ref.name}")
            n, pfx = got
            if kind in LEVEL_PREFIX and pfx != LEVEL_PREFIX[kind]:
                raise ApiError(404, "not_found", f"{where}: no {kind} {ref.name} (it's {pfx}_{n})")
            want = f"{pfx}_{n}"
            if ref.id and ref.id != want:
                said = f"{ref.name} is {want}, not {ref.id}"
                raise ApiError(422, "invalid_request", f"{where}: {said}",
                               more={"violations": [{"field": where, "message": said}]})
            ref.id = want
    fill(req, x, skip)


def fill(out, x, skip: tuple[str, ...] = ()):
    """An answer with every named Ref's both halves (one query per kind it names); what isn't there is left as it is."""
    if out is None or not hasattr(out, "DESCRIPTOR") or not _holds(out.DESCRIPTOR):
        return out
    want_names: dict[str, set[int]] = defaultdict(set)
    want_ids: dict[str, set[str]] = defaultdict(set)
    found = [(w, k, r) for w, k, r in refs_in(out) if w not in skip]
    for _, kind, ref in found:
        if ref.id and not ref.name and (n := number(ref.id)) is not None:
            want_names[kind].add(n)
        elif ref.name and not ref.id:
            want_ids[kind].add(ref.name)
    names_of = {k: _names(x, k, ns) for k, ns in want_names.items()}
    ids_of = {k: _ids(x, k, gs) for k, gs in want_ids.items()}
    for _, kind, ref in found:
        if ref.id and not ref.name:
            if (name := names_of.get(kind, {}).get(number(ref.id))) is not None:
                ref.name = name
        elif ref.name and not ref.id:
            if (got := ids_of.get(kind, {}).get(ref.name)) is not None:
                ref.id = f"{got[1]}_{got[0]}"
    return out


@cache
def on_machine() -> frozenset[str]:
    """The requests of the methods marked `from_machine` (options.proto, TYPES-14), which work on the caller's own
    machine."""
    from .doors import descriptors

    return frozenset(m.input_type.lstrip(".") for f in descriptors().file for s in f.service for m in s.method
                     if m.options.Extensions[options_pb2.from_machine])


def called(fn, req, x):
    """An implementation called through any door: its request resolved, its answer filled. An async one's answer is
    filled once awaited (`afill`). One on the caller's own machine is refused first when core can't tell which, before
    any name in it is looked up (Call.machine)."""
    if req.DESCRIPTOR.full_name in on_machine():
        x.machine()
    resolve(req, x)
    out = fn(req, x)
    if hasattr(out, "__await__"):
        return afill(out, x)
    return fill(out, x)


async def afill(awaitable, x):
    return fill(await awaitable, x)


def workspace_key(c, p, ref) -> str:
    """A request's WorkspaceRef as the ws_N its call checks the caller's membership of: its slug looked up, a pair
    checked (as resolve does)."""
    if ref.name:
        row = c.execute("SELECT id FROM workspaces WHERE slug = ?", (ref.name.lower(),)).fetchone()
        if row is None:
            raise ApiError(404, "not_found", f"workspace: no workspace {ref.name}")
        want = f"ws_{row['id']}"
        if ref.id and ref.id != want:
            raise ApiError(422, "invalid_request", f"workspace: {ref.name} is {want}, not {ref.id}")
        ref.id = want
    return ref.id
