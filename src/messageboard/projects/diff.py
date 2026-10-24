"""From an edited project file to the operations core applies (spec section 7).

A three-way diff: what the file's author changed (`base` → `parsed`) is applied to the items as they
are now (`current`). A field both the author and someone else (a person, an agent, evidence) changed
since `base`, to different values, is a conflict, and core answers 409 with it. Without a base
(no revision sent) the diff is two-way against `current`, and nothing is dropped.

Items are matched by ref, or by slug when the file has no ref for them yet. Operations:
- `{"op": "create", "slug", "level", "fields"}`: fields may name other new items by slug;
- `{"op": "update", "ref", "fields"}`: `None` clears a field, and `slug` renames;
- `{"op": "move", "ref", "to", "outcome"?, "reason": "file"}`: the only way state changes;
- `{"op": "drop", "ref"}`: an open item taken out of the file is moved to dropped (not_planned).
Creates come first, epics before tasks, so a task's parent exists when it's made.
"""

from __future__ import annotations

from . import model as m

COMPARED = tuple(f for f in m.ITEM_FIELDS if f not in ("ref", "state", "outcome", "x"))


def _clean(v):
    return None if v in (None, [], {}, "") else v


def _local(items: list[dict], slug_of: dict[str, str]) -> list[dict]:
    """Links to items of this project by slug, whether the file wrote a slug or a ref."""
    out = []
    for i in items:
        i = dict(i)
        if i.get("parent") in slug_of:
            i["parent"] = slug_of[i["parent"]]
        for rel in ("needs", "relates", "duplicates"):
            if i.get(rel):
                i[rel] = [slug_of.get(r, r) for r in i[rel]]
        out.append(i)
    return out


def _same(a: dict, b: dict) -> bool:
    """The same item as written, an empty field the same as a missing one."""
    return all(_clean(a.get(k)) == _clean(b.get(k)) for k in set(a) | set(b))


def _index(items: list[dict] | None) -> tuple[dict, dict]:
    by_ref, by_slug = {}, {}
    for i in items or ():
        if i.get("ref"):
            by_ref[i["ref"]] = i
        by_slug[i["slug"]] = i
    return by_ref, by_slug


def _match(item: dict, by_ref: dict, by_slug: dict) -> dict | None:
    if item.get("ref"):
        return by_ref.get(item["ref"])
    return by_slug.get(item["slug"])


def diff(parsed: list[dict], current: list[dict], base: list[dict] | None = None,
         kinds: dict[str, dict] | None = None) -> tuple[list[dict], list[dict]]:
    """(operations, conflicts). `parsed` is ProjectFile.items; `current` and `base` are the project's
    items now and at the revision the file was read from, in the same canonical shape."""
    kinds = kinds or m.DEFAULT_KINDS
    slug_of = {i["ref"]: i["slug"] for i in list(current) + list(base or ()) if i.get("ref")}
    parsed, current = _local(parsed, slug_of), _local(current, slug_of)
    base = _local(base, slug_of) if base is not None else None
    cur_ref, cur_slug = _index(current)
    base_ref, base_slug = _index(base)
    creates, updates, moves, drops, conflicts = [], [], [], [], []
    matched: set[str] = set()

    for p in parsed:
        c = _match(p, cur_ref, cur_slug)
        if c is None:
            if p.get("ref"):
                b = base_ref.get(p["ref"])
                if b is not None and _same(p, b):
                    continue   # it left the project since the file was read (moved to another, MB-625), untouched here
                conflicts.append({"ref": p["ref"], "field": "ref",
                                  "message": f"{p['ref']} isn't an item in this project"
                                             + (" any more: it moved or went since that revision" if b else "")})
                continue
            fields = {k: v for k, v in p.items() if k not in ("slug", "level") and _clean(v) is not None}
            creates.append({"op": "create", "slug": p["slug"], "level": p["level"], "fields": fields})
            continue
        ref = c["ref"]
        matched.add(ref)
        b = _match(p, base_ref, base_slug) if base is not None else c
        if b is None:   # made since the file was read, and the file names it by slug: two-way for it
            b = c
        fields = {}
        for f in COMPARED + ("slug",):
            if f == "kind":
                pv = p.get("kind", p["level"])
                bv, cv = b.get("kind", b.get("level")), c.get("kind", c.get("level"))
            else:
                pv, bv, cv = _clean(p.get(f)), _clean(b.get(f)), _clean(c.get(f))
            if pv == bv:
                continue
            if cv != bv and cv != pv:
                conflicts.append({"ref": ref, "field": f, "base": bv, "file": pv, "current": cv})
                continue
            if pv != cv:
                fields[f] = pv
        px, bx, cx = p.get("x") or {}, b.get("x") or {}, c.get("x") or {}
        for tool, pv in px.items():   # x changes per tool table and is never cleared by leaving it out
            if pv == bx.get(tool):
                continue
            if cx.get(tool) != bx.get(tool) and cx.get(tool) != pv:
                conflicts.append({"ref": ref, "field": f"x.{tool}", "base": bx.get(tool), "file": pv,
                                  "current": cx.get(tool)})
            elif pv != cx.get(tool):
                fields[f"x.{tool}"] = pv
        if fields:
            updates.append({"op": "update", "ref": ref, "fields": fields})

        # state: never cleared by leaving it out; a change is a move
        if p.get("state"):
            kind = p.get("kind", p["level"])
            ps = m.state_name(kinds, kind, p["state"]) or p["state"]
            bs, cs = b.get("state"), c.get("state")
            po = p.get("outcome")
            if (ps, po) != (bs, b.get("outcome")) or base is None:
                if cs != bs and cs != ps:
                    conflicts.append({"ref": ref, "field": "state", "base": bs, "file": ps, "current": cs})
                elif ps != cs or (po and po != c.get("outcome")):
                    move = {"op": "move", "ref": ref, "to": ps, "reason": "file"}
                    if po:
                        move["outcome"] = po
                    moves.append(move)

    if base is not None:   # items the file's author took out: drop the ones still open
        for b in base:
            ref = b.get("ref")
            if not ref or ref in matched:
                continue
            c = cur_ref.get(ref)
            if c is None:
                continue
            cat = m.category(kinds, c.get("kind", c.get("level")), c.get("state", "")) if c.get("state") else None
            if cat in m.CLOSED_CATEGORIES:
                continue
            drops.append({"op": "drop", "ref": ref})

    return _parents_first(creates) + updates + moves + drops, conflicts


def _parents_first(creates: list[dict]) -> list[dict]:
    """New items ordered so each one's parent (if it's new too) is made before it."""
    new = {o["slug"] for o in creates}
    done: set[str] = set()
    out: list[dict] = []
    pending = sorted(creates, key=lambda o: m.LEVELS.index(o["level"]))
    while pending:
        rest = []
        for o in pending:
            parent = o["fields"].get("parent")
            if parent in new and parent not in done:
                rest.append(o)
            else:
                out.append(o)
                done.add(o["slug"])
        if len(rest) == len(pending):   # a loop: parse_project reports those, so just keep order
            out.extend(rest)
            break
        pending = rest
    return out


def from_api(items: list[dict], kinds: dict[str, dict] | None = None) -> list[dict]:
    """One project's items as core's API gives them (ItemOut) → canonical items for `diff` and
    `render_project`. Only file fields are kept (what core works out, like category or rank, isn't).
    Links inside the project become slugs (the API gives a parent's id, and needs as refs or ids), and
    a link to the project itself means no parent. Handles get their @. A `done_when` that is just
    the kind's rules (which the API fills in) is left out. Items with no slug get one from the title."""
    kinds = kinds or m.DEFAULT_KINDS
    keep = set(m.ITEM_FIELDS) | {"slug", "level"}
    project_ids = {i["id"] for i in items if i.get("level") == "project"}
    mine = [i for i in items if i.get("level") in ("epic", "task")]
    taken = {i["slug"] for i in mine if i.get("slug")}
    slug_of: dict[str, str] = {}
    for i in mine:
        slug = i.get("slug")
        if not slug:
            slug = m.slugify(i["title"], taken)
            taken.add(slug)
        slug_of[i["id"]] = slug
        if i.get("ref"):
            slug_of[i["ref"]] = slug
    out = []
    for i in mine:
        c = {k: v for k, v in i.items() if k in keep and _clean(v) is not None}
        c["slug"] = slug_of[i["id"]]
        if "done_when" in c and c["done_when"] == kinds.get(c.get("kind"), {}).get("done_when"):
            del c["done_when"]                    # the kind's rules, which the API fills in: not the item's own
        if c.get("owner"):                        # the API's handles are bare; files write @handle
            c["owner"] = "@" + c["owner"].lstrip("@")
        for role in ("doers", "reviewers"):
            if role in c:
                c[role] = ["@" + h.lstrip("@") for h in c[role]]
        if c.get("parent") in project_ids:
            del c["parent"]
        elif "parent" in c:
            c["parent"] = slug_of.get(c["parent"], c["parent"])
        for rel in ("needs", "relates", "duplicates"):
            if rel in c:
                c[rel] = [slug_of.get(r, r) for r in c[rel]]
        out.append(c)
    return out
