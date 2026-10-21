"""The projects a Project pane can show (MB-376; James, thread 5179 [5880], [5881]): core's own (native), and
ones an extension serves, kept only as `{extension, open, target}` (Linear: `{team}`), so core holds nothing
tracker-specific (extensions don't change core). A project an extension serves is a project item with a row
here; its items live in the tracker, and the pane opens the extension's board pane with that target."""

from __future__ import annotations

import json
import re

from . import audit, db
from . import projects as pj

EXTENSION = re.compile(r"^[a-z][a-z0-9-]{1,40}$")
OPEN = re.compile(r"^[a-z][a-z0-9_-]{0,40}$")
MAX_TARGET = 2048          # bytes of JSON


class Refused(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status, self.message = status, message


# a project, with where its board comes from (`i`: its item, `s`: its project_sources row)
PROJECT = """SELECT i.ref, i.title, i.archived_at, s.extension, s.open, s.target FROM items i
             LEFT JOIN project_sources s ON s.item_id = i.id"""


def listing(conn, workspace_id: int, archived: bool = False) -> list[dict]:
    """Every live project in the workspace (`archived`: every archived one instead; MB-537), with where its board
    comes from."""
    rows = conn.execute(f"""{PROJECT} WHERE i.workspace_id = ? AND i.level = 'project'
                            AND i.archived_at IS {'NOT NULL' if archived else 'NULL'} ORDER BY i.ref""",
                        (workspace_id,))
    return [_out(r) for r in rows]


def one(conn, item_id: int) -> dict:
    """A project, by its item's id, as listing() gives it."""
    return _out(conn.execute(f"{PROJECT} WHERE i.id = ?", (item_id,)).fetchone())


def _out(r) -> dict:
    return {"key": r["ref"], "name": r["title"],
            "source": "native" if r["extension"] is None else
            {"extension": r["extension"], "open": r["open"], "target": db.loads(r["target"], {}) or {}},
            "archived_at": r["archived_at"]}


def checked(source) -> dict | None:
    """None for a native project, else the extension's {extension, open, target}, each checked."""
    if source == "native":
        return None
    if not isinstance(source, dict):
        raise Refused(400, 'source: "native", or {"extension": …, "open": …, "target": {…}}')
    ext, opn, target = source.get("extension"), source.get("open") or "board", source.get("target") or {}
    if not isinstance(ext, str) or not EXTENSION.match(ext):
        raise Refused(400, "source.extension: an extension's id, like linear")
    if not isinstance(opn, str) or not OPEN.match(opn):
        raise Refused(400, "source.open: the id of the extension's pane that shows the board")
    if not isinstance(target, dict) or len(json.dumps(target)) > MAX_TARGET:
        raise Refused(400, f"source.target: an object of at most {MAX_TARGET} bytes, like {{\"team\": \"ALA\"}}")
    return {"extension": ext, "open": opn, "target": target}


def connect(conn, workspace_id: int, key: str, name: str | None, source, by: int) -> dict:
    """A project the Project pane can show: a new native one, or one an extension serves. Inside the
    caller's transaction; audited."""
    key = (key or "").strip().upper()
    if not pj.KEY.match(key):
        raise Refused(400, "key: 2-10 capitals and digits, like MB or ALA")
    src = checked(source)
    if conn.execute("SELECT 1 FROM items WHERE workspace_id = ? AND ref = ?", (workspace_id, key)).fetchone():
        raise Refused(409, f"{key} is taken: pick another key")
    title = (name or "").strip()[:200] or key
    try:
        iid = pj.create(conn, workspace_id, by, level="project", title=title, key=key)
    except pj.ProjectError as e:
        raise Refused(400, str(e)) from None
    if src is not None:
        conn.execute("""INSERT INTO project_sources (item_id, extension, open, target, created_at)
                        VALUES (?, ?, ?, ?, ?)""", (iid, src["extension"], src["open"], json.dumps(src["target"]), db.now()))
    audit.record(conn, by, "project.connected", key, {"source": src or "native"}, workspace_id=workspace_id)
    return {"key": key, "name": title, "source": src or "native"}


def disconnect(conn, workspace_id: int, key: str, principal) -> None:
    """A project an extension serves, gone from the panes (its items are the tracker's, untouched). A native
    one isn't disconnected here: it has items of core's, which go through its file."""
    try:
        it = pj.item(conn, workspace_id, key.upper())
    except LookupError:
        raise Refused(404, f"no project {key.upper()}") from None
    if it["level"] != "project":
        raise Refused(404, f"no project {key.upper()}")
    if conn.execute("SELECT 1 FROM project_sources WHERE item_id = ?", (it["id"],)).fetchone() is None:
        raise Refused(409, f"{it['ref']} is core's own project: change it through its file, not here")
    conn.execute("DELETE FROM project_sources WHERE item_id = ?", (it["id"],))
    pj.delete(conn, it, principal)
