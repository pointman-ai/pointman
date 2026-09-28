"""SQLite schema and a few helpers. One connection per request; WAL lets the
agent's uploads and the phone's reads run side by side."""

import json
import sqlite3
import time
from pathlib import Path

SCHEMA = """
CREATE TABLE IF NOT EXISTS projects (
    id INTEGER PRIMARY KEY,
    slug TEXT UNIQUE NOT NULL,
    name TEXT NOT NULL,
    created_at REAL NOT NULL,
    updated_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS assets (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id),
    path TEXT NOT NULL,
    title TEXT NOT NULL,
    kind TEXT NOT NULL,
    created_at REAL NOT NULL,
    updated_at REAL NOT NULL,
    latest_version_id INTEGER,
    UNIQUE (project_id, path)
);
CREATE TABLE IF NOT EXISTS versions (
    id INTEGER PRIMARY KEY,
    asset_id INTEGER NOT NULL REFERENCES assets(id),
    number INTEGER NOT NULL,
    created_at REAL NOT NULL,
    caption TEXT,
    source TEXT,
    meta TEXT,
    fingerprint TEXT,
    published_by TEXT,
    UNIQUE (asset_id, number)
);
CREATE INDEX IF NOT EXISTS versions_created ON versions(created_at);
CREATE TABLE IF NOT EXISTS blobs (
    sha256 TEXT PRIMARY KEY,
    size INTEGER NOT NULL,
    mime TEXT,
    created_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS files (
    id INTEGER PRIMARY KEY,
    version_id INTEGER NOT NULL REFERENCES versions(id),
    role TEXT NOT NULL,
    sha256 TEXT NOT NULL REFERENCES blobs(sha256),
    name TEXT NOT NULL,
    path TEXT,
    mime TEXT,
    size INTEGER,
    width INTEGER,
    height INTEGER,
    duration REAL
);
CREATE INDEX IF NOT EXISTS files_version ON files(version_id);
CREATE TABLE IF NOT EXISTS notes (
    id INTEGER PRIMARY KEY,
    asset_id INTEGER NOT NULL REFERENCES assets(id),
    version_id INTEGER REFERENCES versions(id),
    body TEXT NOT NULL,
    timecode REAL,
    x REAL,
    y REAL,
    author TEXT,
    resolved INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0,
    created_at REAL NOT NULL,
    updated_at REAL NOT NULL,
    synced_at REAL,
    sync_info TEXT
);
CREATE INDEX IF NOT EXISTS notes_updated ON notes(updated_at);
CREATE TABLE IF NOT EXISTS requests (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    params TEXT NOT NULL DEFAULT '{}',
    status TEXT NOT NULL DEFAULT 'queued',
    progress REAL,
    message TEXT,
    result TEXT,
    created_by TEXT,
    claimed_by TEXT,
    created_at REAL NOT NULL,
    updated_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS agents (
    name TEXT PRIMARY KEY,
    last_seen REAL NOT NULL,
    info TEXT
);
CREATE TABLE IF NOT EXISTS file_index (
    agent TEXT PRIMARY KEY,
    updated_at REAL NOT NULL,
    root TEXT,
    data BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS tokens (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    role TEXT NOT NULL,
    token_hash TEXT UNIQUE NOT NULL,
    created_at REAL NOT NULL,
    last_used REAL
);
CREATE TABLE IF NOT EXISTS uploads (
    id TEXT PRIMARY KEY,
    sha256 TEXT NOT NULL,
    size INTEGER NOT NULL,
    mime TEXT,
    received INTEGER NOT NULL DEFAULT 0,
    created_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS push_devices (
    token TEXT PRIMARY KEY,
    device_name TEXT,
    environment TEXT NOT NULL DEFAULT 'development',
    created_at REAL NOT NULL
);
"""


def connect(path: Path) -> sqlite3.Connection:
    conn = sqlite3.connect(path, timeout=30, isolation_level=None, check_same_thread=False)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA journal_mode=WAL")
    conn.execute("PRAGMA foreign_keys=ON")
    conn.execute("PRAGMA busy_timeout=30000")
    return conn


def init(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    conn = connect(path)
    conn.executescript(SCHEMA)
    conn.close()


def now() -> float:
    return time.time()


def loads(value: str | None, default=None):
    if value is None:
        return default
    return json.loads(value)


def dumps(value) -> str | None:
    return None if value is None else json.dumps(value, separators=(",", ":"))
