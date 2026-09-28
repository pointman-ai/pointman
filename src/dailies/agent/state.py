"""What the agent has seen and published, kept on the Mac so restarts don't
republish everything."""

import sqlite3
import threading
import time
from pathlib import Path

SCHEMA = """
CREATE TABLE IF NOT EXISTS files (
    path TEXT PRIMARY KEY,
    size INTEGER NOT NULL,
    mtime REAL NOT NULL,
    status TEXT NOT NULL,          -- seen | queued | processing | published | failed | skipped
    asset_id INTEGER,
    version_id INTEGER,
    error TEXT,
    attempts INTEGER NOT NULL DEFAULT 0,
    updated_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS kv (key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE IF NOT EXISTS note_sync (
    note_id INTEGER PRIMARY KEY,
    updated_at REAL NOT NULL,
    info TEXT
);
"""


class State:
    def __init__(self, path: Path):
        path.parent.mkdir(parents=True, exist_ok=True)
        self._conn = sqlite3.connect(path, check_same_thread=False, isolation_level=None, timeout=30)
        self._conn.row_factory = sqlite3.Row
        self._conn.execute("PRAGMA journal_mode=WAL")
        self._conn.executescript(SCHEMA)
        self._lock = threading.Lock()

    def execute(self, sql: str, args=()):
        with self._lock:
            return self._conn.execute(sql, args).fetchall()

    # ------------------------------------------------------------ kv

    def get(self, key: str, default: str | None = None) -> str | None:
        rows = self.execute("SELECT value FROM kv WHERE key = ?", (key,))
        return rows[0]["value"] if rows else default

    def set(self, key: str, value) -> None:
        self.execute("INSERT INTO kv (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                     (key, str(value)))

    # ------------------------------------------------------------ files

    def file(self, path: str) -> sqlite3.Row | None:
        rows = self.execute("SELECT * FROM files WHERE path = ?", (path,))
        return rows[0] if rows else None

    def all_files(self) -> dict[str, sqlite3.Row]:
        return {r["path"]: r for r in self.execute("SELECT * FROM files")}

    def mark(self, path: str, size: int, mtime: float, status: str, *, asset_id=None, version_id=None,
             error=None, bump_attempts: bool = False) -> None:
        self.execute("""
            INSERT INTO files (path, size, mtime, status, asset_id, version_id, error, attempts, updated_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(path) DO UPDATE SET size = excluded.size, mtime = excluded.mtime, status = excluded.status,
                asset_id = COALESCE(excluded.asset_id, files.asset_id),
                version_id = COALESCE(excluded.version_id, files.version_id),
                error = excluded.error,
                attempts = CASE WHEN ? THEN files.attempts + 1 WHEN excluded.status = 'published' THEN 0
                                ELSE files.attempts END,
                updated_at = excluded.updated_at""",
            (path, size, mtime, status, asset_id, version_id, error, 1 if bump_attempts else 0, time.time(),
             bump_attempts))

    def mark_many_seen(self, entries: list[tuple[str, int, float]]) -> None:
        t = time.time()
        with self._lock:
            self._conn.execute("BEGIN")
            self._conn.executemany(
                "INSERT OR IGNORE INTO files (path, size, mtime, status, updated_at) VALUES (?, ?, ?, 'seen', ?)",
                [(p, s, m, t) for p, s, m in entries])
            self._conn.execute("COMMIT")

    def counts(self) -> dict[str, int]:
        return {r["status"]: r["n"] for r in self.execute("SELECT status, COUNT(*) n FROM files GROUP BY status")}

    def failures(self, limit: int = 20) -> list[dict]:
        return [dict(r) for r in self.execute(
            "SELECT path, error, attempts, updated_at FROM files WHERE status = 'failed' "
            "ORDER BY updated_at DESC LIMIT ?", (limit,))]

    # ------------------------------------------------------------ notes

    def note_state(self, note_id: int) -> sqlite3.Row | None:
        rows = self.execute("SELECT * FROM note_sync WHERE note_id = ?", (note_id,))
        return rows[0] if rows else None

    def set_note_state(self, note_id: int, updated_at: float, info: str | None) -> None:
        self.execute("""INSERT INTO note_sync (note_id, updated_at, info) VALUES (?, ?, ?)
                        ON CONFLICT(note_id) DO UPDATE SET updated_at = excluded.updated_at, info = excluded.info""",
                     (note_id, updated_at, info))
