"""References in text (docs/dev/references.md, "Refs in text"; MB-613; James, thread 2141 [18780]): text stays as
people write it, and core finds what it names when it's written or edited, stores each as a span beside it
(`text_refs`), and sends them with the text as Refs (refs.py), so no client guesses.

- **What's found:** `@handle`, `#channel`, a task ref whose project exists here (`MB-12`), a post number (`[18715]`),
  a bare id of a kind in IDS (`flow_12`, `flowrun_40`; MB-657), `pointman://` addresses, and `https://` links. A
  Markdown link is one span over the whole `[…](…)`, labelled with the text written (loupe, 2141 [18837]). Nothing
  inside `code` or a fenced block is a reference, and neither is a name that matches nothing here.
- **Offsets** are UTF-16 code units, as Swift's NSRange and JavaScript count them.
- **Stored** per owner (`post`, `item`, `move`) and field, replaced whole on each write; by kind and target the same
  rows are each object's backlinks."""

from __future__ import annotations

import re
from urllib.parse import parse_qs, unquote

from . import board, db, projects, refkinds

FENCE = re.compile(r"```[\s\S]*?(?:```|$)|(`+)[^`\n][\s\S]*?\1")
MDLINK = re.compile(r"\[([^\]\n]{1,300})\]\(((?:pointman|messageboard|dailies)://[^)\s]+|https://[^)\s]+)\)")
URL = re.compile(r"(?:pointman|messageboard|dailies)://[^\s)\]>\"'`]+|https://[^\s)\]>\"'`]+")
MENTION = board.MENTION
CHANNEL = re.compile(r"(?<![\w&/#])#([a-z0-9][a-z0-9_-]{0,63})\b")
ITEM = re.compile(r"(?<![\w/\[#=?&.:-])([A-Z][A-Z0-9]{0,9})-([1-9]\d{0,5})(?![\w-])")
# three digits at least: [1]–[99] are a list's citations far more often than a post (patchbay, 2141 [18970])
POST = re.compile(r"(?<![\w\\\[\]])\[([1-9]\d{2,11})\](?![(\[\]])")
ADDRESS = re.compile(r"(?:pointman|messageboard|dailies)://([a-z]+)/([^?#\s]*)(?:\?([^#\s]*))?")
# a bare id (`flow_12`; MB-657): its prefix's kind, and the statement that says it's this workspace's (id, workspace)
IDS = {"flow": ("workflow", "SELECT 1 FROM workflows WHERE id = ? AND workspace_id = ?"),
       "flowrun": ("workflow_run", """SELECT 1 FROM workflow_runs r JOIN workflows w ON w.id = r.workflow_id
                                      WHERE r.id = ? AND w.workspace_id = ?""")}
BARE = re.compile(r"(?<![\w/=?&.:#-])(" + "|".join([*IDS, *refkinds.PREFIXED]) + r")_([1-9]\d{0,17})(?![\w-])")


def utf16(text: str, i: int) -> int:
    """A code-point offset as UTF-16 code units."""
    return i + sum(1 for ch in text[:i] if ord(ch) > 0xFFFF)


def _address(conn, ws: int, url: str) -> tuple[str, str] | None:
    """A pointman:// address as (kind, target): what it opens, if it's here."""
    m = ADDRESS.match(url)
    if not m:
        return None
    host, path, query = m[1], m[2].strip("/"), parse_qs(m[3] or "")
    if host == "member" and path:
        row = _member(conn, ws, path)
        return (row[1], str(row[0])) if row else None
    if host == "item" and path:
        iid = projects.ref_item(conn, ws, path)          # a ref it had before opens it too (MB-625)
        return ("item", str(iid)) if iid else None
    if host in ("thread", "message") and path.isdigit():
        post = (query.get("post") or [""])[0]
        if host == "thread" and not post.isdigit():
            return ("thread", path) if _message(conn, ws, int(path)) else None
        pid = int(post) if host == "thread" else int(path)
        return ("post", str(pid)) if _message(conn, ws, pid) else None
    if host == "channel" and path.isdigit():
        row = conn.execute("SELECT id FROM channels WHERE id = ? AND workspace_id = ?", (int(path), ws)).fetchone()
        return ("channel", path) if row else None
    if host == "asset" and (n := path.removeprefix("file_")).isdigit():     # asset/12, or its id (file_12; MB-923)
        return ("file", n)
    if host == "workflow" and path:
        return _workflow(conn, ws, path, (query.get("run") or [""])[0])
    if host == "project" and path:
        return _project(conn, ws, path, query)
    if host in refkinds.HOSTS:            # pointman://call/call_5: its id, with its prefix (never call/5)
        head, _, n = path.partition("_")
        return refkinds.here(conn, ws, refkinds.PREFIXED[head], n) if head == refkinds.HOSTS[host] else None
    if host in refkinds.NAMED and path:   # machine/NAME, extension/ID, secret/NAME, needs/PATH
        return refkinds.here(conn, ws, refkinds.NAMED[host], unquote(path))
    return None


def _project(conn, ws: int, key: str, query: dict) -> tuple[str, str] | None:
    """pointman://project/KEY, or its board at a milestone, a sprint or a label (`?milestone=N`, `?sprint=N`,
    `?label=NAME`), which a reference keeps (MB-659)."""
    row = conn.execute("SELECT id FROM items WHERE workspace_id = ? AND level = 'project' AND ref = ?",
                       (ws, key.upper())).fetchone()
    if row is None:
        return None
    if ms := (query.get("milestone") or [""])[0]:
        got = refkinds.here(conn, ws, "milestone", ms)
        return got if got and conn.execute("SELECT 1 FROM milestones WHERE id = ? AND project_id = ?",
                                           (int(got[1]), row[0])).fetchone() else None
    if sprint := (query.get("sprint") or [""])[0]:
        return refkinds.here(conn, ws, "sprint", sprint)
    if name := (query.get("label") or [""])[0]:
        return ("label", f"{key.upper()}/{name}")
    return ("item", str(row[0]))


def _workflow(conn, ws: int, path: str, run: str) -> tuple[str, str] | None:
    """pointman://workflow/flow_N, and `?run=flowrun_N` for one of its runs (MB-657): its one address, so a name
    there isn't one (shipwright, 22629 [23006])."""
    m = re.fullmatch(r"flow_([1-9]\d{0,17})", path)
    row = conn.execute("SELECT id FROM workflows WHERE workspace_id = ? AND id = ?",
                       (ws, int(m[1]))).fetchone() if m else None
    if row is None:
        return None
    if not run:
        return ("workflow", str(row[0]))
    r = re.fullmatch(r"flowrun_([1-9]\d{0,17})", run)
    if r and conn.execute("SELECT 1 FROM workflow_runs WHERE id = ? AND workflow_id = ?",
                          (int(r[1]), row[0])).fetchone():
        return ("workflow_run", r[1])
    return None


def _member(conn, ws: int, handle: str):
    row = conn.execute("""SELECT m.id, m.kind FROM members m JOIN workspace_members wm ON wm.member_id = m.id
                          WHERE wm.workspace_id = ? AND m.handle = ?""", (ws, handle.lstrip("@").lower())).fetchone()
    return (row["id"], "person" if row["kind"] == "human" else "agent") if row else None


def _message(conn, ws: int, mid: int) -> bool:
    return conn.execute("""SELECT 1 FROM messages m JOIN channels c ON c.id = m.channel_id
                           WHERE m.id = ? AND c.workspace_id = ? AND m.deleted = 0""", (mid, ws)).fetchone() is not None


def find(conn, workspace_id: int, text: str) -> list[dict]:
    """The references in `text`, in order: each {start, stop (UTF-16), kind, target, written}."""
    text = text or ""
    taken = [m.span() for m in FENCE.finditer(text)]
    out: list[tuple[int, int, str, str]] = []

    def free(a: int, b: int) -> bool:
        return all(b <= x or a >= y for x, y in taken)

    def add(a: int, b: int, kind: str, target: str) -> None:
        taken.append((a, b))
        out.append((a, b, kind, target))

    ws = workspace_id
    for m in MDLINK.finditer(text):
        if free(*m.span()):
            url = m[2]
            got = _address(conn, ws, url) if not url.startswith("https://") else ("link", url)
            if got:
                add(m.start(), m.end(), *got)
    for m in URL.finditer(text):
        if free(*m.span()):
            url = m[0].rstrip(".,;:!?")
            got = ("link", url) if url.startswith("https://") else _address(conn, ws, url)
            if got:
                add(m.start(), m.start() + len(url), *got)
    names = board.shown_names(conn, ws)
    handles = {n.lower(): h for n, h in names}
    for m in (p.finditer(text) if (p := board.shown_mentions(names)) else ()):    # @Atlas [Grokbot] (MB-948)
        if free(*m.span()) and (row := _member(conn, ws, handles[m[1].lower()])):
            add(m.start(), m.end(), row[1], str(row[0]))
    for m in MENTION.finditer(text):
        if free(*m.span()) and (row := _member(conn, ws, m[1])):
            add(m.start(), m.end(), row[1], str(row[0]))
    for m in CHANNEL.finditer(text):
        if free(*m.span()):
            row = conn.execute("""SELECT c.id FROM channels c LEFT JOIN channel_names n ON n.channel_id = c.id
                                  WHERE c.workspace_id = ? AND (c.name = ? OR n.name = ?) LIMIT 1""",
                               (ws, m[1].lower(), m[1].lower())).fetchone()
            if row:
                add(m.start(), m.end(), "channel", str(row[0]))
    for m in ITEM.finditer(text):
        if free(*m.span()):
            if iid := projects.ref_item(conn, ws, m[0]):
                add(m.start(), m.end(), "item", str(iid))
    for m in POST.finditer(text):
        if free(*m.span()) and _message(conn, ws, int(m[1])):
            add(m.start(), m.end(), "post", m[1])
    for m in BARE.finditer(text):
        if not free(*m.span()):
            continue
        if m[1] in IDS:
            kind, here = IDS[m[1]]
            if conn.execute(here, (int(m[2]), ws)).fetchone():
                add(m.start(), m.end(), kind, m[2])
        elif got := refkinds.here(conn, ws, refkinds.PREFIXED[m[1]], m[0] if m[1] == "node" else m[2]):
            add(m.start(), m.end(), *got)
    out.sort()
    return [{"start": utf16(text, a), "stop": utf16(text, b), "kind": k, "target": t, "written": text[a:b]}
            for a, b, k, t in out]


def store(conn, workspace_id: int, owner: str, owner_id: int, text: str, field: str = "body") -> list[dict]:
    """Its references found again and kept, replacing what was there (inside the caller's transaction)."""
    found = find(conn, workspace_id, text)
    conn.execute("DELETE FROM text_refs WHERE owner = ? AND owner_id = ? AND field = ?", (owner, owner_id, field))
    for f in found:
        conn.execute("""INSERT INTO text_refs (owner, owner_id, field, start, stop, kind, target, written)
                        VALUES (?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING""",
                     (owner, owner_id, field, f["start"], f["stop"], f["kind"], f["target"], f["written"][:300]))
    conn.execute("""INSERT INTO text_refs_done (owner, owner_id) VALUES (?, ?) ON CONFLICT DO NOTHING""",
                 (owner, owner_id))
    return found


def load(conn, owner: str, ids: list[int], field: str = "body") -> dict[int, list[dict]]:
    """The stored references of each of these, in order."""
    if not ids:
        return {}
    out: dict[int, list[dict]] = {}
    marks = ",".join("?" * len(ids))
    for r in conn.execute(f"""SELECT owner_id, start, stop, kind, target, written FROM text_refs
                              WHERE owner = ? AND field = ? AND owner_id IN ({marks}) ORDER BY owner_id, start""",
                          (owner, field, *ids)):
        out.setdefault(r["owner_id"], []).append(dict(r))
    return out


def backfill(conn, limit: int = 200) -> int:
    """Finds the references in up to `limit` posts and task bodies written before references were found, newest
    first: the janitor's, a batch at a time, until none are left. How many it did."""
    posts = conn.execute("""SELECT m.id, m.body, c.workspace_id FROM messages m JOIN channels c ON c.id = m.channel_id
                            WHERE m.deleted = 0 AND NOT EXISTS (SELECT 1 FROM text_refs_done d
                                                                WHERE d.owner = 'post' AND d.owner_id = m.id)
                            ORDER BY m.id DESC LIMIT ?""", (limit,)).fetchall()
    items = conn.execute("""SELECT i.id, i.body, i.workspace_id FROM items i
                            WHERE COALESCE(i.body, '') <> '' AND NOT EXISTS (SELECT 1 FROM text_refs_done d
                                                                             WHERE d.owner = 'item' AND d.owner_id = i.id)
                            ORDER BY i.id DESC LIMIT ?""", (limit,)).fetchall()
    with db.transaction(conn):
        for r in posts:
            store(conn, r["workspace_id"], "post", r["id"], r["body"] or "")
        for r in items:
            store(conn, r["workspace_id"], "item", r["id"], r["body"] or "")
    return len(posts) + len(items)
