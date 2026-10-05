"""Evidence moves items (docs/dev/projects.md section 4): core's side of `projects/evidence.py`.

`apply(conn, workspace_id, event, detail, refs)` records what an outside event (a push, a PR, a
deploy, an agent run, a decision) says about each item it names, and makes the moves the rules give.
For example, a bug's merged PR moves it to Done, while a feature also waits for its deploy.
- **Once per delivery:** each piece of evidence counts once, keyed by its sha or URL, because webhooks
  retry.
- **Only closing evidence counts toward done_when.** A PR that's only "Part of MB-12" can start
  MB-12's work but never finish it.
- **Parents:** when an item closes, its parent hears `children.closed`.

It runs inside the caller's transaction. The GitHub App's webhooks (github_evidence.py) call it.
"""

from __future__ import annotations

import json

from .. import projects as syntax
from ..projects.evidence import Ref
from . import db
from . import projects as pj

SCHEMA = """
CREATE TABLE IF NOT EXISTS item_evidence (       -- what outside events said about items (project_evidence.py)
    id INTEGER PRIMARY KEY,
    workspace_id INTEGER NOT NULL,
    item_id INTEGER NOT NULL,
    event TEXT NOT NULL,                         -- pr.merged, deploy.succeeded, run.started…
    key TEXT NOT NULL,                           -- the same delivery again has the same key: a sha, a URL
    closes INTEGER NOT NULL,                     -- 0: it only names the item ("Part of MB-12")
    detail TEXT,                                 -- JSON: url, title, sha, branch…
    move_id INTEGER,                             -- the move it made, if any
    at REAL NOT NULL,
    UNIQUE (item_id, event, key)
);
CREATE INDEX IF NOT EXISTS item_evidence_item ON item_evidence(item_id, id);
"""


def migrate(db_path) -> None:
    """SQLite's table (Postgres has it in pg.SCHEMA)."""
    conn = db.connect(db_path)
    try:
        if not db.is_postgres(conn):
            conn.executescript(SCHEMA)
    finally:
        conn.close()


def apply(conn, workspace_id: int, event: str, detail: dict, refs: list[Ref], *, by: int | None = None) -> list[dict]:
    """Record `event` for each item `refs` name, and make the moves it causes. Refs to items this
    workspace doesn't have are skipped. Returns the moves made: [{ref, from, to, move}]."""
    made: list[dict] = []
    for r in refs:
        try:
            it = pj.item(conn, workspace_id, r.ref)
        except LookupError:
            continue
        made += _record(conn, it, event, detail or {}, r.closes, by)
    return made


def _key(detail: dict) -> str:
    return str(detail.get("key") or detail.get("sha") or detail.get("url") or detail.get("id") or "")[:500]


def _record(conn, it: dict, event: str, detail: dict, closes: bool, by: int | None, depth: int = 0) -> list[dict]:
    row = conn.execute("""INSERT INTO item_evidence (workspace_id, item_id, event, key, closes, detail, at)
                          VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT (item_id, event, key) DO NOTHING RETURNING id""",
                       (it["workspace_id"], it["id"], event, _key(detail), 1 if closes else 0,
                        db.dumps(detail) if detail else None, db.now())).fetchone()
    if row is None:
        return []                                # this delivery counted already
    eid = row[0]
    seen = [(e, json.loads(d) if d else {}) for e, d in conn.execute(
        "SELECT event, detail FROM item_evidence WHERE item_id = ? AND closes = 1 AND id <> ? ORDER BY id",
        (it["id"], eid))]
    kind = pj.kind(conn, it["workspace_id"], it["kind"])
    reviewers = conn.execute("SELECT 1 FROM item_people WHERE item_id = ? AND role = 'reviewer' LIMIT 1",
                             (it["id"],)).fetchone()
    item = {"level": it["level"], "kind": it["kind"], "state": it["state"], "held": it["held"],
            "done_when": json.loads(it["done_when"]) if it.get("done_when") else None,
            "reviewers": ["?"] if reviewers else []}
    move = syntax.move_for(item, event, detail=detail, seen=seen, closes=closes, kinds={it["kind"]: kind})
    if move is None or move["to"] == it["state"]:
        return []
    mid = pj.move(conn, it, move["to"], by, reason=move["reason"], evidence={"event": event, **detail},
                  outcome=move.get("outcome"))
    conn.execute("UPDATE item_evidence SET move_id = ? WHERE id = ?", (mid, eid))
    made = [{"ref": it["ref"], "from": it["state"], "to": move["to"], "move": mid}]
    return made + after_move(conn, pj.item(conn, it["workspace_id"], it["id"]), by, depth)


def after_move(conn, it: dict, by: int | None = None, depth: int = 0) -> list[dict]:
    """Once `it` (as it is now) has closed, its parent hears children.closed if every child is closed,
    so an epic finishes with its last task. Moves made by hand or by a file call this too."""
    if it["category"] not in ("done", "dropped") or not it["parent_id"] or depth >= 10:
        return []
    open_children = conn.execute("SELECT COUNT(*) FROM items WHERE parent_id = ? AND category NOT IN ('done', 'dropped')",
                                 (it["parent_id"],)).fetchone()[0]
    if open_children:
        return []
    parent = pj.item(conn, it["workspace_id"], it["parent_id"])
    if leading_tool(conn, parent):
        return []                                # Linear decides there: Spark keeps epics open on purpose ([1586])
    # keyed by this close, not the child: a child reopened and closed again counts again (shipwright)
    return _record(conn, parent, "children.closed", {"key": f"item_{it['id']}@{it['closed_at']}", "title": it["title"]},
                   True, by, depth + 1)


def leading_tool(conn, it: dict) -> str | None:
    """The outside tool that leads `it`'s project, or None when the board leads. A project is led by a
    tool when its file's `[project.<tool>]` says mode = "lead" (Linear's default), or its team's
    `led_by` names one. There the tool's own automations decide when parents close."""
    pid = it["id"] if it["level"] == "project" else it.get("project_id")
    if pid is None:
        return None
    for row in conn.execute("SELECT tool, spec FROM project_mirrors WHERE project_id = ? ORDER BY tool", (pid,)):
        spec = db.loads(row["spec"], {}) or {}
        if (spec.get("mode") or ("lead" if row["tool"] == "linear" else "copy")) == "lead":
            return row["tool"]
    project = it if it["level"] == "project" else pj.item(conn, it["workspace_id"], pid)
    if project.get("team"):
        row = conn.execute("SELECT spec FROM teams WHERE workspace_id = ? AND slug = ?",
                           (project["workspace_id"], project["team"])).fetchone()
        led = ((db.loads(row["spec"], {}) or {}) if row else {}).get("led_by")
        if led and led != "board":
            return led
    return None
