"""What the apps time, kept for the latency bench (MB-245, the core half of loupe's MB-199; shape in
thread 2255 [3494]).

Each app sends a batch about once a minute: `{device, app, build, items: [{name, ms, from, detail,
at}]}`, where a name is what was waited for (`thread`, `launch`, `send`, `inbox`, `channel`,
`needs-you`, `today`) and `from` says where a thread came from (`cache`, `prefetched`, `cold`,
`disk`). Core keeps every item that makes sense and drops the rest without failing the batch: an app
keeps a batch that fails and sends it again, so one bad item mustn't hold the others back for good.
They're kept 30 days (db.prune_events) and read back by owners and admins (`GET …/timings`, MB-197's
bench).
"""

from __future__ import annotations

import re
from datetime import datetime

from . import db

MAX_ITEMS = 200
NAME = re.compile(r"[a-z][a-z0-9-]{0,31}")
MAX_MS = 24 * 3600 * 1000          # longer than a day is a clock that jumped, not a wait


def when(value) -> float | None:
    """An item's `at` (ISO 8601, as the apps write it) as seconds since the epoch; None if it isn't one."""
    if not isinstance(value, str) or not value:
        return None
    try:
        t = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    return t.timestamp() if t.tzinfo else None


def kept(item: dict) -> tuple | None:
    """(name, ms, origin, detail, at) for an item worth keeping, else None."""
    name, ms, at = item.get("name"), item.get("ms"), when(item.get("at"))
    if not isinstance(name, str) or not NAME.fullmatch(name) or at is None:
        return None
    if isinstance(ms, bool) or not isinstance(ms, (int, float)) or not 0 <= ms <= MAX_MS:
        return None
    origin = item.get("from")                      # a word: new places a thread comes from need no change here
    origin = origin if isinstance(origin, str) and NAME.fullmatch(origin) else None
    detail = item.get("detail")
    detail = detail[:200] if isinstance(detail, str) else ""
    return name, int(round(ms)), origin, detail, at


def record(conn, workspace_id: int, member_id: int, device: str, app: str, build: str, items: list[dict]) -> int:
    """Keep a batch's items (inside the caller's transaction). Returns how many were kept."""
    rows = [r for r in (kept(i) for i in items if isinstance(i, dict)) if r]
    received = db.now()
    for name, ms, origin, detail, at in rows:
        conn.execute("""INSERT INTO app_timings (workspace_id, member_id, device, app, build, name, ms, origin,
                                                 detail, at, received_at)
                        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)""",
                     (workspace_id, member_id, device[:80], app[:20], build[:60], name, ms, origin, detail, at,
                      received))
    return len(rows)


def read(conn, workspace_id: int, *, name: str | None = None, since: float | None = None,
         before: int | None = None, limit: int = 500) -> list:
    """A workspace's timings, newest first: one name, at or after `since`, older than the id `before`
    (paging). One more than `limit`, so the caller can tell there's another page."""
    where, args = ["t.workspace_id = ?"], [workspace_id]
    if name:
        where.append("t.name = ?")
        args.append(name)
    if since is not None:
        where.append("t.at >= ?")
        args.append(since)
    if before is not None:
        where.append("t.id < ?")
        args.append(before)
    return conn.execute(f"""SELECT t.*, m.handle FROM app_timings t JOIN members m ON m.id = t.member_id
                            WHERE {' AND '.join(where)} ORDER BY t.id DESC LIMIT ?""",
                        (*args, limit + 1)).fetchall()
