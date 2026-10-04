"""Who still calls /api (thread 1809 [2070]): every /api request is counted by day, route and caller,
so /api can go once a day passes with none. Counted in memory and written once a minute, so a
request costs nothing more than a dictionary update.
"""

from __future__ import annotations

import threading
import time

from . import db
from .admin import hash_token

FLUSH_SECONDS = 60

SCHEMA = """
CREATE TABLE IF NOT EXISTS api_calls (            -- /api requests by day, route and caller (api_usage.py)
    day TEXT NOT NULL,                           -- UTC date
    method TEXT NOT NULL,
    route TEXT NOT NULL,                         -- the route's template (/api/requests/{rid})
    caller TEXT NOT NULL,                        -- the token's name, or "none"
    kind TEXT,                                   -- app | node | agent
    count INTEGER NOT NULL,
    last_at REAL NOT NULL,
    PRIMARY KEY (day, method, route, caller)
);
"""

_counts: dict[tuple[str, str, str], list] = {}   # (method, route, token hash) -> [count, last_at]
_lock = threading.Lock()
_flushed = time.monotonic()


def migrate(db_path) -> None:
    conn = db.connect(db_path)
    try:
        conn.executescript(SCHEMA)
    finally:
        conn.close()


def count(method: str, route: str, authorization: str | None) -> bool:
    """One /api request; True when it's time to write the counts down."""
    token = authorization.split(" ", 1)[1].strip() if authorization and " " in authorization else ""
    key = (method, route, hash_token(token) if token else "")
    with _lock:
        c = _counts.setdefault(key, [0, 0.0])
        c[0] += 1
        c[1] = time.time()
        return time.monotonic() - _flushed > FLUSH_SECONDS


def flush(db_path) -> int:
    """Write what's been counted (by the tokens' names, never the tokens) and start again."""
    global _flushed
    with _lock:
        taken = dict(_counts)
        _counts.clear()
        _flushed = time.monotonic()
    if not taken:
        return 0
    conn = db.connect(db_path)
    try:
        names = {}
        for (_, _, h) in taken:
            if h and h not in names:
                row = conn.execute("SELECT name, kind FROM tokens WHERE token_hash = ?", (h,)).fetchone()
                names[h] = (row["name"], row["kind"]) if row else ("unknown", None)
        day = time.strftime("%Y-%m-%d", time.gmtime())
        with db.transaction(conn):
            for (method, route, h), (n, last) in taken.items():
                caller, kind = names.get(h, ("none", None))
                conn.execute("""INSERT INTO api_calls (day, method, route, caller, kind, count, last_at)
                                VALUES (?, ?, ?, ?, ?, ?, ?)
                                ON CONFLICT (day, method, route, caller) DO UPDATE SET
                                    count = api_calls.count + excluded.count, last_at = excluded.last_at""",
                             (day, method, route, caller, kind, n, last))
        return len(taken)
    finally:
        conn.close()
