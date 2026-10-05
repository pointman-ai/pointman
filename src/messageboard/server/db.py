"""The database: Postgres (pg.py, docs/dev/postgres.md), at MB_DATABASE_URL, or one core starts in
its data folder when that isn't set (a laptop: pgserver, the `local` extra). SQLite is read only to
move an old board across (pgcopy.py). One connection per request.

Two halves: the board (members, channels, messages, mentions, reactions) and
the dailies (projects, assets, versions, files, notes) that messages attach.

Core's SQL is written once, in what both databases take. Where they differ, a function here gives
the SQL for the database in use: json_text/json_number (JSON in a text column), greatest/least
(SQLite's scalar MAX/MIN), group_concat, trunc, the full-text search (fts_query, fts_search),
the change feed (changes), transactions (transaction), and the schema (init/migrate)."""

import json
import re
import os
from collections.abc import AsyncIterator, Callable
from contextlib import contextmanager
import sqlite3
import time
from pathlib import Path

from ..env import env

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
    created_at REAL NOT NULL,
    s3_upload_id TEXT,          -- direct uploads: parts go straight to the bucket
    part_size INTEGER
);
CREATE TABLE IF NOT EXISTS members (
    id INTEGER PRIMARY KEY,
    handle TEXT UNIQUE NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'agent',
    description TEXT,
    created_at REAL NOT NULL,
    last_seen REAL,
    inbox_cursor INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS channels (
    id INTEGER PRIMARY KEY,
    name TEXT UNIQUE,
    kind TEXT NOT NULL DEFAULT 'channel',
    topic TEXT,
    project_slug TEXT,
    dm_key TEXT UNIQUE,
    created_by INTEGER REFERENCES members(id),
    created_at REAL NOT NULL,
    last_message_at REAL,
    archived INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS channel_members (
    channel_id INTEGER NOT NULL REFERENCES channels(id),
    member_id INTEGER NOT NULL REFERENCES members(id),
    last_read INTEGER NOT NULL DEFAULT 0,
    joined_at REAL NOT NULL,
    PRIMARY KEY (channel_id, member_id)
);
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY,
    channel_id INTEGER NOT NULL REFERENCES channels(id),
    author_id INTEGER NOT NULL REFERENCES members(id),
    thread_id INTEGER REFERENCES messages(id),
    body TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL DEFAULT 'message',
    meta TEXT,
    created_at REAL NOT NULL,
    edited_at REAL,
    deleted INTEGER NOT NULL DEFAULT 0,
    reply_count INTEGER NOT NULL DEFAULT 0,
    last_reply_at REAL,
    title TEXT,                 -- a thread's first post: the thread's title (forum style)
    last_post_id INTEGER,       -- a thread's first post: its newest post (for ordering and unread)
    updated_at REAL             -- changed in place without being edited (a live chart's new data)
);
CREATE INDEX IF NOT EXISTS messages_channel ON messages(channel_id, id);
-- folders or files on the Mac that are published into a thread whenever they change
CREATE TABLE IF NOT EXISTS syncs (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL,                      -- relative to the Mac's root: a folder (all of it) or one file
    channel_id INTEGER NOT NULL REFERENCES channels(id),
    thread_id INTEGER NOT NULL REFERENCES messages(id),
    created_by INTEGER REFERENCES members(id),
    created_at REAL NOT NULL,
    include_existing INTEGER NOT NULL DEFAULT 0,   -- also post what's there now (the Mac does it once)
    backfilled_at REAL,
    paused INTEGER NOT NULL DEFAULT 0,
    last_synced_at REAL
);
-- where each member has read up to in each thread
CREATE TABLE IF NOT EXISTS thread_reads (
    member_id INTEGER NOT NULL REFERENCES members(id),
    thread_id INTEGER NOT NULL REFERENCES messages(id),
    last_read INTEGER NOT NULL,
    PRIMARY KEY (member_id, thread_id)
);
CREATE INDEX IF NOT EXISTS messages_thread ON messages(thread_id, id);
CREATE TABLE IF NOT EXISTS message_attachments (
    message_id INTEGER NOT NULL REFERENCES messages(id),
    position INTEGER NOT NULL,
    asset_id INTEGER NOT NULL REFERENCES assets(id),
    version_id INTEGER REFERENCES versions(id),
    PRIMARY KEY (message_id, position)
);
CREATE INDEX IF NOT EXISTS attachments_asset ON message_attachments(asset_id);
CREATE TABLE IF NOT EXISTS mentions (
    message_id INTEGER NOT NULL REFERENCES messages(id),
    member_id INTEGER NOT NULL REFERENCES members(id),
    PRIMARY KEY (message_id, member_id)
);
CREATE INDEX IF NOT EXISTS mentions_member ON mentions(member_id, message_id);
CREATE TABLE IF NOT EXISTS reactions (
    message_id INTEGER NOT NULL REFERENCES messages(id),
    member_id INTEGER NOT NULL REFERENCES members(id),
    emoji TEXT NOT NULL,
    created_at REAL NOT NULL,
    PRIMARY KEY (message_id, member_id, emoji)
);
CREATE TABLE IF NOT EXISTS agent_runs (
    id INTEGER PRIMARY KEY,
    member_id INTEGER NOT NULL REFERENCES members(id),
    channel_id INTEGER REFERENCES channels(id),
    thread_id INTEGER REFERENCES messages(id),
    trigger_message_id INTEGER REFERENCES messages(id),
    status TEXT NOT NULL DEFAULT 'running',
    session_id TEXT,
    started_at REAL NOT NULL,
    finished_at REAL,
    cost_usd REAL,
    error TEXT,
    summary TEXT
);
CREATE INDEX IF NOT EXISTS agent_runs_status ON agent_runs(status);
CREATE TABLE IF NOT EXISTS usage (    -- tokens and working time per session, quarter hour and model (usage.py)
    machine TEXT NOT NULL,
    session_id TEXT NOT NULL,
    hour REAL NOT NULL,                 -- the start of its quarter hour (whole hours from older agents)
    model TEXT NOT NULL,
    tool TEXT NOT NULL DEFAULT 'claude',   -- the coding agent: claude, codex, gemini
    cwd TEXT,
    input INTEGER NOT NULL DEFAULT 0,
    output INTEGER NOT NULL DEFAULT 0,
    cache_read INTEGER NOT NULL DEFAULT 0,
    cache_write INTEGER NOT NULL DEFAULT 0,
    turns INTEGER NOT NULL DEFAULT 0,  -- model calls
    active_seconds REAL NOT NULL DEFAULT 0,
    updated_at REAL NOT NULL,
    PRIMARY KEY (machine, session_id, hour, model)
);
CREATE INDEX IF NOT EXISTS usage_hour ON usage(hour);
CREATE TABLE IF NOT EXISTS machine_metrics (    -- each machine's vital signs, a sample a minute (agent/machine.py)
    machine TEXT NOT NULL,
    t REAL NOT NULL,
    cpu REAL,                   -- % in use
    mem_used REAL,              -- GB
    mem_total REAL,
    gpu REAL,                   -- %
    temp REAL,                  -- °C: a Mac's battery sensor, a Linux machine's GPU
    thermal TEXT,               -- nominal, or the warning level macOS recorded
    load REAL                   -- 1-minute load average
);
CREATE INDEX IF NOT EXISTS machine_metrics_t ON machine_metrics(machine, t);
CREATE TABLE IF NOT EXISTS telemetry_layout (   -- the telemetry board's panels, in order (telemetry.py)
    id INTEGER PRIMARY KEY CHECK (id = 1),
    panels TEXT NOT NULL,
    updated_at REAL NOT NULL,
    updated_by TEXT
);
CREATE TABLE IF NOT EXISTS machine_sessions (
    machine TEXT NOT NULL,
    session_id TEXT NOT NULL,
    name TEXT,
    cwd TEXT,
    pid INTEGER,
    status TEXT,
    kind TEXT,
    version TEXT,
    started_at REAL,
    seen_at REAL NOT NULL,
    PRIMARY KEY (machine, session_id)
);
CREATE TABLE IF NOT EXISTS session_lookups (
    tool_use_id TEXT PRIMARY KEY,
    member_id INTEGER NOT NULL,
    created_at REAL NOT NULL,
    session_id TEXT,
    machine TEXT,
    misses INTEGER NOT NULL DEFAULT 0,
    answered_at REAL
);
-- secrets (vault.py): the board keeps only what each machine's key can open
CREATE TABLE IF NOT EXISTS machine_keys (
    machine TEXT PRIMARY KEY,
    public_key TEXT NOT NULL,                -- X25519, base64: the key the machine last sent
    token_name TEXT NOT NULL,                -- the agent token that sent it
    updated_at REAL NOT NULL,
    approved_key TEXT,                       -- the key secrets are sealed to, once a person approves it
    approved_at REAL,
    approved_by TEXT,
    opens TEXT NOT NULL DEFAULT ''          -- sealed formats its agent opens ("v1,age"); '' = v1 only
);
CREATE TABLE IF NOT EXISTS secrets (
    id INTEGER PRIMARY KEY,
    name TEXT,                               -- the file's name or the variables' (never a value)
    info TEXT,                               -- kind, bytes, keys
    shared_by INTEGER NOT NULL REFERENCES members(id),
    machine TEXT NOT NULL,                   -- where it was read
    recipients TEXT NOT NULL,                -- member ids that may save it
    channel_id INTEGER REFERENCES channels(id),   -- where it's announced (a vault item may not be)
    thread_id INTEGER REFERENCES messages(id),
    title TEXT,
    text TEXT,
    message_id INTEGER REFERENCES messages(id),   -- the post that announced it
    status TEXT NOT NULL DEFAULT 'reading',  -- reading | ready
    created_at REAL NOT NULL,
    expires_at REAL,                         -- NULL: kept until revoked
    item TEXT,                               -- a named secret in the vault (vault_items); NULL: a one-off share
    version INTEGER                          -- which version of that item
);
CREATE TABLE IF NOT EXISTS secret_seals (
    secret_id INTEGER NOT NULL REFERENCES secrets(id),
    machine TEXT NOT NULL,
    sealed TEXT NOT NULL,
    PRIMARY KEY (secret_id, machine)
);
-- the vault: named secrets that last, who may use each, and every use (never a value)
CREATE TABLE IF NOT EXISTS vault_items (
    name TEXT PRIMARY KEY,                   -- e.g. OPENAI_API_KEY, hetzner-ssh
    created_by INTEGER NOT NULL REFERENCES members(id),
    created_at REAL NOT NULL,
    note TEXT,
    revoked_at REAL,                         -- set: nothing can be used, and the seals are gone
    revoked_by TEXT
);
CREATE TABLE IF NOT EXISTS vault_access (
    item TEXT NOT NULL REFERENCES vault_items(name),
    member_id INTEGER NOT NULL REFERENCES members(id),
    granted_by INTEGER REFERENCES members(id),
    granted_at REAL NOT NULL,
    PRIMARY KEY (item, member_id)
);
CREATE TABLE IF NOT EXISTS vault_log (
    id INTEGER PRIMARY KEY,
    secret_id INTEGER REFERENCES secrets(id),
    item TEXT,
    action TEXT NOT NULL,                    -- stored | saved | run | resealed | granted | ungranted | revoked
    member_id INTEGER REFERENCES members(id),
    machine TEXT,
    detail TEXT,                             -- a path, a command, who for: never a value
    at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS vault_log_item ON vault_log(item, id);
CREATE TABLE IF NOT EXISTS vault_tickets (
    ticket_hash TEXT PRIMARY KEY,            -- one use by `mb vault run`, for a few minutes
    secret_id INTEGER NOT NULL REFERENCES secrets(id),
    member_id INTEGER NOT NULL REFERENCES members(id),
    machine TEXT NOT NULL,
    created_at REAL NOT NULL,
    expires_at REAL NOT NULL,
    used_at REAL
);
-- who's in a thread right now: agents reading or working in it (board.present)
CREATE TABLE IF NOT EXISTS thread_presence (
    thread_id INTEGER NOT NULL REFERENCES messages(id),
    member_id INTEGER NOT NULL REFERENCES members(id),
    seen_at REAL NOT NULL,
    doing TEXT,                              -- reading | posting | reacting | sharing a file | …
    PRIMARY KEY (thread_id, member_id)
);
-- links pinned to a thread's title bar (/pin <link> [title], pins.py)
CREATE TABLE IF NOT EXISTS thread_pins (
    id INTEGER PRIMARY KEY,
    thread_id INTEGER NOT NULL REFERENCES messages(id),
    url TEXT NOT NULL,
    title TEXT NOT NULL,
    pinned_by INTEGER NOT NULL REFERENCES members(id),
    created_at REAL NOT NULL,
    UNIQUE (thread_id, url)
);
-- routing in shadow (routing.py): for each person's post with no @mention, what today's rule wakes,
-- what the rules and the model would pick (with every candidate's score); nothing here wakes anyone
CREATE TABLE IF NOT EXISTS routing_log (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id),
    created_at REAL NOT NULL,
    today TEXT NOT NULL,                     -- JSON: every agent that had posted in the thread
    rules TEXT NOT NULL,                     -- JSON: continuation, else the last agent to post
    candidates TEXT NOT NULL,                -- JSON: what the model chose from
    model TEXT,                              -- its pick
    scores TEXT,                             -- JSON: {handle: score}
    model_ms REAL,
    error TEXT
);
-- what a person marked Done in "Needs you" (decisions.py): handled somewhere else
CREATE TABLE IF NOT EXISTS needs_you_done (
    member_id INTEGER NOT NULL REFERENCES members(id),
    message_id INTEGER NOT NULL REFERENCES messages(id),
    at REAL NOT NULL,
    PRIMARY KEY (member_id, message_id)
);
CREATE TABLE IF NOT EXISTS push_devices (
    token TEXT PRIMARY KEY,
    device_name TEXT,
    environment TEXT NOT NULL DEFAULT 'development',
    created_at REAL NOT NULL
);
"""


# ---------------------------------------------------------------- which database

# tests (tests/pgplugin.py): a database per board, from the board's path
postgres_url_for: Callable[[Path], str] | None = None


_embedded: dict[str, str] = {}


def _embedded_url(path: Path) -> str:
    """No MB_DATABASE_URL: core's own Postgres in the board's data folder (`postgres/` beside where
    board.db was), started on first use and stopped when core exits."""
    data = Path(path).expanduser().resolve().parent / "postgres"
    if str(data) not in _embedded:
        try:
            import pgserver
        except ImportError:
            raise RuntimeError("core runs on Postgres: set MB_DATABASE_URL, or install the `local` extra "
                               "(pgserver) so core starts its own in the data folder") from None
        import psycopg

        data.mkdir(parents=True, exist_ok=True)
        admin = pgserver.get_server(str(data), cleanup_mode="stop").get_uri()
        with psycopg.connect(admin, autocommit=True) as a:
            if not a.execute("SELECT 1 FROM pg_database WHERE datname = 'mb'").fetchone():
                a.execute('CREATE DATABASE "mb"')
        _embedded[str(data)] = psycopg.conninfo.make_conninfo(admin, dbname="mb")
    return _embedded[str(data)]


def postgres_url(path: Path | None = None) -> str:
    """The Postgres database core uses: MB_DATABASE_URL, else its own in the data folder."""
    if postgres_url_for is not None:
        return postgres_url_for(Path(path) if path is not None else Path("board.db"))
    return env("DATABASE_URL") or _embedded_url(Path(path) if path is not None else Path("board.db"))


def postgres() -> bool:
    """Core's database is Postgres (thread 1808): kept for the SQL helpers below until they're one."""
    return True


def connect(path: Path):
    """The board's database: a pg.Connection that behaves like sqlite3's (execute, rows by name and
    position, autocommit, transaction()). `path` names the board (its data folder)."""
    from . import pg

    return pg.connect(postgres_url(path))


def connect_sqlite(path: Path) -> sqlite3.Connection:
    conn = sqlite3.connect(path, timeout=30, isolation_level=None, check_same_thread=False)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA journal_mode=WAL")
    conn.execute("PRAGMA foreign_keys=ON")
    conn.execute("PRAGMA busy_timeout=30000")
    return conn


def init(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    conn = connect(path)
    try:
        if not is_postgres(conn):
            conn.executescript(SCHEMA)
        migrate(conn)
    finally:
        conn.close()


def is_postgres(conn) -> bool:
    return not isinstance(conn, sqlite3.Connection)


# ---------------------------------------------------------------- SQL that differs

def json_text(col: str, path: str) -> str:
    """SQL: the value at `path` ("decision.status") in a column of JSON text, as text (an object or
    array as its JSON; NULL when it isn't there). The expression the partial indexes use."""
    if postgres():
        return f"({col}::jsonb #>> '{{{path.replace('.', ',')}}}')"
    return f"json_extract({col}, '$.{path}')"


def json_number(col: str, path: str) -> str:
    """SQL: the number at `path` in a column of JSON text (NULL when it isn't a number)."""
    if postgres():
        p = "{" + path.replace(".", ",") + "}"
        return (f"(CASE WHEN jsonb_typeof({col}::jsonb #> '{p}') = 'number' "
                f"THEN ({col}::jsonb #>> '{p}')::double precision END)")
    return f"json_extract({col}, '$.{path}')"


def greatest(*exprs: str) -> str:
    """SQL: the largest of the values (SQLite's scalar MAX(a, b); give non-NULL values: a NULL
    makes SQLite's NULL and Postgres's the largest of the rest)."""
    return f"{'GREATEST' if postgres() else 'MAX'}({', '.join(exprs)})"


def least(*exprs: str) -> str:
    return f"{'LEAST' if postgres() else 'MIN'}({', '.join(exprs)})"


def group_concat(expr: str, sep: str = ",") -> str:
    """SQL: an aggregate joining the group's values with `sep`."""
    if postgres():
        return f"string_agg(CAST({expr} AS TEXT), '{sep}')"
    return f"GROUP_CONCAT({expr}, '{sep}')"


def trunc(expr: str) -> str:
    """SQL: a number with its fraction dropped (toward zero), as an integer on SQLite."""
    return f"trunc({expr})" if postgres() else f"CAST({expr} AS INTEGER)"


def like_escape(text: str) -> str:
    """Text to find as written inside a LIKE pattern (with ESCAPE '\\'): %, _ and \\ taken literally."""
    return text.replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_")


def contains(expr: str) -> str:
    """SQL: `expr` contains a parameter's text (pass `like_escape`d text wrapped in %), any case.
    SQLite's LIKE ignores (ASCII) case; Postgres's doesn't; LOWER on both sides is the same on both."""
    return f"LOWER({expr}) LIKE LOWER(?) ESCAPE '\\'"


def fts_query(terms: list[tuple[str, str]], any_word: bool) -> str | None:
    """The search words as the full-text index's query: ("word", w) a prefix, ("phrase", p) its
    words in order; all of them, or (any_word) any. None: nothing the index can look for."""
    if postgres():
        from . import pg

        return pg.fts_query(terms, any_word)
    out = ['"' + text.replace('"', "") + '"' + ("*" if kind == "word" else "") for kind, text in terms]
    return (" OR " if any_word else " ").join(out) or None


def fts_search(cond: str) -> str:
    """SQL: posts matching an fts_query (the first parameter) and `cond` (over messages m JOIN
    channels c, its parameters next), best first, each with its `relevance` (higher is better: a
    title counts double), at most the last parameter's number of them."""
    if postgres():
        from . import pg

        return pg.fts_search(cond)
    return f"""SELECT m.*, -bm25(messages_fts, 2.0, 1.0) AS relevance
               FROM messages_fts f JOIN messages m ON m.id = f.rowid
               JOIN channels c ON c.id = m.channel_id
               WHERE messages_fts MATCH ? AND {cond}
               ORDER BY bm25(messages_fts, 2.0, 1.0) LIMIT ?"""


def _errors(name: str) -> tuple:
    out = (getattr(sqlite3, name),)
    try:
        import psycopg

        out += ({"OperationalError": psycopg.errors.SyntaxErrorOrAccessRuleViolation,
                 "IntegrityError": psycopg.errors.IntegrityError}[name],)
    except ImportError:
        pass
    return out


# for `except`: a statement the database couldn't run as written (a search query FTS5 can't parse),
# and a constraint it broke, on either database
OperationalError = _errors("OperationalError")
IntegrityError = _errors("IntegrityError")


# ---------------------------------------------------------------- the change feed

async def changes(path: Path, interval: float = 0.1) -> AsyncIterator[None]:
    """Yields each time another connection commits a change to the board (from this process or
    another: the CLI, a backup). SQLite: PRAGMA data_version, checked every `interval` seconds.
    Postgres: LISTEN, woken by the commit itself (pg.changes)."""
    import asyncio

    if url := postgres_url(path):
        from . import pg

        async for _ in pg.changes(url):
            yield
        return
    conn = connect_sqlite(path)
    try:
        last = conn.execute("PRAGMA data_version").fetchone()[0]
        while True:
            await asyncio.sleep(interval)
            now = conn.execute("PRAGMA data_version").fetchone()[0]
            if now != last:
                last = now
                yield
    finally:
        conn.close()


# ---------------------------------------------------------------- the schema


def _columns(conn, table: str) -> set[str]:
    return {r["name"] for r in conn.execute(f"PRAGMA table_info({table})")}


def migrate(conn) -> None:
    """Bring the database up to the current schema (on SQLite, from a dailies (v1) database on),
    then the data steps both databases share."""
    if is_postgres(conn):
        from . import pg

        pg.create_schema(conn)
    else:
        _migrate_sqlite(conn)
    _migrate_data(conn)


def _migrate_sqlite(conn: sqlite3.Connection) -> None:
    """SQLite's schema, column by column as it grew (old boards are upgraded in place)."""
    if "member_id" not in _columns(conn, "tokens"):
        conn.execute("ALTER TABLE tokens ADD COLUMN member_id INTEGER REFERENCES members(id)")
    if "member_id" not in _columns(conn, "requests"):
        conn.execute("ALTER TABLE requests ADD COLUMN member_id INTEGER REFERENCES members(id)")
    if "message_id" not in _columns(conn, "notes"):
        conn.execute("ALTER TABLE notes ADD COLUMN message_id INTEGER REFERENCES messages(id)")
    if "wake" not in _columns(conn, "members"):
        conn.execute("ALTER TABLE members ADD COLUMN wake INTEGER NOT NULL DEFAULT 0")
    if "title" not in _columns(conn, "messages"):
        # the board becomes a forum: every top-level message starts a thread with a title,
        # and everything before the switch counts as read
        conn.execute("ALTER TABLE messages ADD COLUMN title TEXT")
        conn.execute("ALTER TABLE messages ADD COLUMN last_post_id INTEGER")
        from .board import derive_title

        for m in conn.execute("SELECT id, body FROM messages WHERE thread_id IS NULL").fetchall():
            names = [r[0] for r in conn.execute("""SELECT a.title FROM message_attachments ma
                                                   JOIN assets a ON a.id = ma.asset_id WHERE ma.message_id = ?
                                                   ORDER BY ma.position""", (m["id"],))]
            last = conn.execute("SELECT MAX(id) FROM messages WHERE thread_id = ?", (m["id"],)).fetchone()[0]
            conn.execute("UPDATE messages SET title = ?, last_post_id = ? WHERE id = ?",
                         (derive_title(m["body"], names), last or m["id"], m["id"]))
        conn.execute("""INSERT OR IGNORE INTO thread_reads (member_id, thread_id, last_read)
                        SELECT mb.id, m.id, m.last_post_id FROM members mb, messages m WHERE m.thread_id IS NULL""")
    conn.execute("CREATE INDEX IF NOT EXISTS messages_threads ON messages(channel_id, last_post_id) "
                 "WHERE thread_id IS NULL")
    if "session_id" not in _columns(conn, "members"):
        # agent sessions as members of their own (sessions.py)
        for col in ("session_id TEXT", "parent_id INTEGER REFERENCES members(id)", "cwd TEXT", "machine TEXT",
                    "session_status TEXT", "session_seen REAL"):
            conn.execute(f"ALTER TABLE members ADD COLUMN {col}")
    conn.execute("CREATE UNIQUE INDEX IF NOT EXISTS members_session ON members(session_id) "
                 "WHERE session_id IS NOT NULL")
    if "updated_at" not in _columns(conn, "messages"):
        conn.execute("ALTER TABLE messages ADD COLUMN updated_at REAL")
    if "machine" not in _columns(conn, "messages"):
        # which computer a post came from (board.post), shown beside its author
        conn.execute("ALTER TABLE messages ADD COLUMN machine TEXT")
    if "channel_until" not in _columns(conn, "members"):
        # a session with the board's Claude Code channel attached (mb channel): until when
        conn.execute("ALTER TABLE members ADD COLUMN channel_until REAL")
    if "s3_upload_id" not in _columns(conn, "uploads"):
        conn.execute("ALTER TABLE uploads ADD COLUMN s3_upload_id TEXT")
        conn.execute("ALTER TABLE uploads ADD COLUMN part_size INTEGER")
    if "renamed_at" not in _columns(conn, "members"):
        conn.execute("ALTER TABLE members ADD COLUMN renamed_at REAL")      # board.rename: once a day at most
    if "member_id" not in _columns(conn, "push_devices"):
        conn.execute("ALTER TABLE push_devices ADD COLUMN member_id INTEGER REFERENCES members(id)")
    if "avatar_sha" not in _columns(conn, "members"):
        # a profile picture (avatars.py): a 512 px WebP blob
        conn.execute("ALTER TABLE members ADD COLUMN avatar_sha TEXT")
    if "machine" not in _columns(conn, "requests"):
        # requests only one computer can do (secrets: its files, its key)
        conn.execute("ALTER TABLE requests ADD COLUMN machine TEXT")
    if "spawned_by" not in _columns(conn, "members"):
        # agents spawned from the board: who spawned them (who may despawn them), and where they run
        for col in ("spawned_by INTEGER REFERENCES members(id)", "spawned_machine TEXT", "despawned_at REAL"):
            conn.execute(f"ALTER TABLE members ADD COLUMN {col}")
        conn.execute("""UPDATE members SET
                          spawned_by = (SELECT json_extract(r.params, '$.spawned_by') FROM requests r WHERE r.kind = 'spawn'
                                        AND json_extract(r.params, '$.handle') = members.handle ORDER BY r.id DESC LIMIT 1),
                          spawned_machine = (SELECT r.machine FROM requests r WHERE r.kind = 'spawn'
                                             AND json_extract(r.params, '$.handle') = members.handle ORDER BY r.id DESC LIMIT 1)
                        WHERE EXISTS (SELECT 1 FROM requests r WHERE r.kind = 'spawn'
                                      AND json_extract(r.params, '$.handle') = members.handle)""")
    if "approved_key" not in _columns(conn, "machine_keys"):
        # machines need a person's approval before anything is sealed to their key; the keys
        # already in use (the first Mac's) are grandfathered in
        for col in ("approved_key TEXT", "approved_at REAL", "approved_by TEXT"):
            conn.execute(f"ALTER TABLE machine_keys ADD COLUMN {col}")
        conn.execute("UPDATE machine_keys SET approved_key = public_key, approved_at = updated_at, "
                     "approved_by = 'in use before approvals'")
    if "opens" not in _columns(conn, "machine_keys"):
        conn.execute("ALTER TABLE machine_keys ADD COLUMN opens TEXT NOT NULL DEFAULT ''")
    if any(r["name"] in ("expires_at", "channel_id") and r["notnull"]
           for r in conn.execute("PRAGMA table_info(secrets)")):
        # a secret lasts until revoked unless it was stored with an expiry, and a vault item needn't
        # be announced in a channel
        # (SQLite's way to change a column: a new table, copied, swapped in, with foreign keys off
        # so secret_seals keeps pointing at "secrets")
        cols = ", ".join(r["name"] for r in conn.execute("PRAGMA table_info(secrets)"))
        create = re.search(r"CREATE TABLE IF NOT EXISTS secrets \(.*?\n\);", SCHEMA, re.S)[0]
        conn.execute("PRAGMA foreign_keys=OFF")
        conn.execute(create.replace("IF NOT EXISTS secrets", "secrets_new"))
        conn.execute(f"INSERT INTO secrets_new ({cols}) SELECT {cols} FROM secrets")
        conn.execute("DROP TABLE secrets")
        conn.execute("ALTER TABLE secrets_new RENAME TO secrets")
        conn.execute("PRAGMA foreign_keys=ON")
    if "item" not in _columns(conn, "secrets"):
        for col in ("item TEXT", "version INTEGER"):     # named secrets in the vault
            conn.execute(f"ALTER TABLE secrets ADD COLUMN {col}")
    if "wake_machine" not in _columns(conn, "members"):
        # each machine says which agents it wakes, without switching off another machine's:
        # those on before belong to the machine whose sessions were seen last
        conn.execute("ALTER TABLE members ADD COLUMN wake_machine TEXT")
        conn.execute("""UPDATE members SET wake_machine = (SELECT machine FROM machine_sessions
                        ORDER BY seen_at DESC LIMIT 1) WHERE wake = 1 AND session_id IS NULL""")
    if "activity" not in _columns(conn, "agent_runs"):
        # what a woken session is doing now, from its transcript (wake.py Follower)
        for col in ("activity TEXT", "steps INTEGER", "activity_at REAL"):
            conn.execute(f"ALTER TABLE agent_runs ADD COLUMN {col}")
    # every app's long poll runs board.change_summary on every change: these keep it, and Needs you,
    # from reading every message's row (at 12k messages: 17 -> 12 ms, and Needs you 9 -> 0.4 ms)
    conn.execute("CREATE INDEX IF NOT EXISTS messages_revs ON messages(channel_id, id, edited_at, updated_at, deleted)")
    conn.execute("CREATE INDEX IF NOT EXISTS messages_author ON messages(author_id, thread_id, id)")
    conn.execute("CREATE INDEX IF NOT EXISTS messages_open_decisions ON messages(id) "
                 "WHERE json_extract(meta, '$.decision.status') = 'open'")
    # search (board.search): posts' text and threads' titles, with word forms ("deploys" finds
    # "deployed"), kept in step with messages by triggers; built from what's there the first time
    if conn.execute("SELECT 1 FROM sqlite_master WHERE name = 'messages_fts'").fetchone() is None:
        conn.execute("""CREATE VIRTUAL TABLE messages_fts USING fts5(title, body, content='messages',
                        content_rowid='id', tokenize='porter unicode61 remove_diacritics 2')""")
        conn.execute("INSERT INTO messages_fts(messages_fts) VALUES ('rebuild')")
    conn.executescript("""
        CREATE TRIGGER IF NOT EXISTS messages_fts_insert AFTER INSERT ON messages BEGIN
            INSERT INTO messages_fts(rowid, title, body) VALUES (new.id, new.title, new.body);
        END;
        CREATE TRIGGER IF NOT EXISTS messages_fts_delete AFTER DELETE ON messages BEGIN
            INSERT INTO messages_fts(messages_fts, rowid, title, body) VALUES ('delete', old.id, old.title, old.body);
        END;
        CREATE TRIGGER IF NOT EXISTS messages_fts_update AFTER UPDATE OF title, body ON messages BEGIN
            INSERT INTO messages_fts(messages_fts, rowid, title, body) VALUES ('delete', old.id, old.title, old.body);
            INSERT INTO messages_fts(rowid, title, body) VALUES (new.id, new.title, new.body);
        END;""")
    # the search service's outbox (search.py): every post that's new, edited, deleted or renamed
    # waits here until the service has it; a new database starts with every post queued
    if conn.execute("SELECT 1 FROM sqlite_master WHERE name = 'search_outbox'").fetchone() is None:
        conn.execute("CREATE TABLE search_outbox (message_id INTEGER PRIMARY KEY, queued_at REAL NOT NULL)")
        conn.execute("INSERT INTO search_outbox (message_id, queued_at) SELECT id, ? FROM messages", (now(),))
    conn.executescript("""
        CREATE TRIGGER IF NOT EXISTS search_outbox_insert AFTER INSERT ON messages BEGIN
            INSERT OR REPLACE INTO search_outbox (message_id, queued_at) VALUES (new.id, unixepoch('subsec'));
        END;
        CREATE TRIGGER IF NOT EXISTS search_outbox_update AFTER UPDATE OF title, body, deleted, channel_id ON messages
        BEGIN
            INSERT OR REPLACE INTO search_outbox (message_id, queued_at) VALUES (new.id, unixepoch('subsec'));
            -- a thread's new title is part of every reply's text in the index
            INSERT OR REPLACE INTO search_outbox (message_id, queued_at)
                SELECT id, unixepoch('subsec') FROM messages WHERE thread_id = new.id AND old.title IS NOT new.title;
        END;
        CREATE TRIGGER IF NOT EXISTS search_outbox_delete AFTER DELETE ON messages BEGIN
            INSERT OR REPLACE INTO search_outbox (message_id, queued_at) VALUES (old.id, unixepoch('subsec'));
        END;""")
    migrate_workspaces(conn)
    migrate_events(conn)


def _migrate_data(conn) -> None:
    """What every start does after the schema, on either database: rows a newer version expects."""
    # workspaces (migrate_workspaces): every token says what it is, a board is its owner's workspace
    # (named after its owner when there is one; a new board names it when its owner first appears)
    conn.execute(f"UPDATE tokens SET kind = {TOKEN_KIND_OF} WHERE kind IS NULL")
    if conn.execute("SELECT COUNT(*) FROM workspaces").fetchone()[0] == 0:
        row = conn.execute("SELECT handle, name FROM members WHERE kind = 'human' ORDER BY id LIMIT 1").fetchone()
        slug, name = (row["handle"], f"{row['name']}'s board") if row else ("board", "Board")
        conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (1, ?, ?, ?)", (slug, name, now()))
        reset_id_sequence(conn, "workspaces")
    if conn.execute("SELECT COUNT(*) FROM members").fetchone()[0] > 0:
        owner = owner_member(conn)
        # everyone on a one-workspace board belongs to it: its owner, the other people, the agents
        conn.execute("""INSERT INTO workspace_members (workspace_id, member_id, role, joined_at)
                        SELECT 1, id, CASE WHEN id = ? THEN 'owner' WHEN kind = 'agent' THEN 'agent' ELSE 'member' END,
                               COALESCE(created_at, ?)
                        FROM members WHERE true
                        ON CONFLICT DO NOTHING""", (owner, now()))
    # v1 roles: viewer (phones) -> member, agent (the Mac) -> daemon
    conn.execute("UPDATE tokens SET role = 'member' WHERE role = 'viewer'")
    conn.execute("UPDATE tokens SET role = 'daemon' WHERE role = 'agent'")
    orphans = conn.execute("SELECT id, name, role FROM tokens WHERE member_id IS NULL").fetchall()
    for t in orphans:
        if t["role"] == "daemon":
            member = ensure_member(conn, "mac", "Mac", "agent",
                                   "The Mac: publishes new work from ~/Documents/youtube and renders Resolve previews.")
        else:
            member = owner_member(conn)
        conn.execute("UPDATE tokens SET member_id = ? WHERE id = ?", (member, t["id"]))
    if conn.execute("SELECT COUNT(*) FROM channels").fetchone()[0] == 0:
        conn.execute("INSERT INTO channels (name, kind, topic, created_at) VALUES ('general', 'channel', ?, ?)",
                     ("Anything that isn't about one project", now()))
    # members made from a woken run's own session (named "board @x thread N" by the Mac) are retired:
    # the run speaks as its agent, and these got woken in their own right (sessions.is_run)
    conn.execute("""UPDATE members SET wake = 0, despawned_at = ? WHERE session_id IS NOT NULL
                    AND LOWER(name) LIKE 'board @%' AND despawned_at IS NULL""", (now(),))


def reset_id_sequence(conn, table: str) -> None:
    """After rows went in with ids of their own: new rows' ids carry on after the largest (Postgres
    numbers them from a sequence; SQLite needs nothing)."""
    if is_postgres(conn):
        from . import pg

        pg.reset_id_sequence(conn, table)


def owner_name() -> str:
    import pwd

    try:
        full = pwd.getpwuid(os.getuid()).pw_gecos.split(",")[0].strip()
    except KeyError:
        full = ""
    return full or "Me"


def owner_handle() -> str:
    import re

    first = owner_name().split()[0].lower() if owner_name() != "Me" else "me"
    return re.sub(r"[^a-z0-9_-]", "", first) or "me"


def blob_in_use(conn, sha: str) -> bool:
    """Whether anything still points at a stored blob: a published file or someone's profile picture."""
    return conn.execute("SELECT 1 FROM files WHERE sha256 = ? UNION ALL SELECT 1 FROM members WHERE avatar_sha = ? "
                        "LIMIT 1", (sha, sha)).fetchone() is not None


WORKSPACE_ROLES = ("owner", "admin", "member", "guest", "agent")
TOKEN_KINDS = ("app", "node", "agent")
# a token's kind, from who holds it: the Macs' and Linux's daemons are nodes, an agent member's
# token is the agent's own, and the rest are apps signed in as a person (pg.py's tokens_kind too)
TOKEN_KIND_OF = """CASE WHEN role = 'daemon' THEN 'node'
                        WHEN member_id IN (SELECT id FROM members WHERE kind = 'agent') THEN 'agent'
                        ELSE 'app' END"""


def migrate_workspaces(conn) -> None:
    """Workspaces (API v1, docs/dev/api-v1.md): every channel and project belongs to one, and people
    and agents are members of it with a role. A board from before workspaces becomes its owner's
    workspace, whole: same rows, same ids, nothing renumbered (the rows: _migrate_data). Every token
    says what it is: an app (signed in as a person), a node (runs agents), or an agent's own.
    SQLite's tables and triggers; Postgres has them in pg.SCHEMA."""
    conn.executescript("""
        CREATE TABLE IF NOT EXISTS workspaces (
            id INTEGER PRIMARY KEY,
            slug TEXT NOT NULL UNIQUE,
            name TEXT NOT NULL,
            created_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS workspace_members (
            workspace_id INTEGER NOT NULL REFERENCES workspaces(id),
            member_id INTEGER NOT NULL REFERENCES members(id),
            role TEXT NOT NULL,                  -- owner | admin | member | guest | agent
            joined_at REAL NOT NULL,
            PRIMARY KEY (workspace_id, member_id)
        );
        CREATE INDEX IF NOT EXISTS workspace_members_member ON workspace_members(member_id);
        -- who did what (audit.py), for a workspace's owners
        CREATE TABLE IF NOT EXISTS audit (
            id INTEGER PRIMARY KEY,
            at REAL NOT NULL,
            workspace_id INTEGER NOT NULL,
            member_id INTEGER NOT NULL,
            token_id INTEGER,
            token_kind TEXT,
            action TEXT NOT NULL,
            target TEXT NOT NULL,
            detail TEXT
        );
        CREATE INDEX IF NOT EXISTS audit_workspace ON audit(workspace_id, id);
        -- a write that may be retried (POST with an Idempotency-Key): the first answer, kept a day
        CREATE TABLE IF NOT EXISTS idempotency (
            member_id INTEGER NOT NULL,
            key TEXT NOT NULL,
            response TEXT NOT NULL,
            created_at REAL NOT NULL,
            PRIMARY KEY (member_id, key)
        );
        -- bytes a workspace has sent (an upload through /v1 that finished): its files may use them.
        -- Blobs are shared by content, so without this, knowing a hash would be enough to get a file.
        CREATE TABLE IF NOT EXISTS workspace_blobs (
            workspace_id INTEGER NOT NULL,
            sha256 TEXT NOT NULL,
            created_at REAL NOT NULL,
            PRIMARY KEY (workspace_id, sha256)
        );
        CREATE INDEX IF NOT EXISTS files_sha ON files(sha256);""")
    if "workspace_id" not in _columns(conn, "requests"):
        # jobs belong to a workspace too (all of today's to the first)
        conn.execute("ALTER TABLE requests ADD COLUMN workspace_id INTEGER NOT NULL DEFAULT 1")
    if "parent_id" not in _columns(conn, "requests"):
        # a part of a job split across machines (splits.py): the job it's part of
        conn.execute("ALTER TABLE requests ADD COLUMN parent_id INTEGER")
    conn.execute("CREATE INDEX IF NOT EXISTS requests_parent ON requests(parent_id)")
    if "workspace_id" not in _columns(conn, "vault_items"):
        # the vault's items belong to a workspace too (all of today's to the first)
        conn.execute("ALTER TABLE vault_items ADD COLUMN workspace_id INTEGER NOT NULL DEFAULT 1")
    if "workspace_id" not in _columns(conn, "uploads"):
        # an upload through /v1 belongs to its workspace (one through /api has none)
        conn.execute("ALTER TABLE uploads ADD COLUMN workspace_id INTEGER")
    for table in ("channels", "projects"):
        if "workspace_id" not in _columns(conn, table):
            # existing rows, and rows made by code from before workspaces, belong to the first one
            conn.execute(f"ALTER TABLE {table} ADD COLUMN workspace_id INTEGER NOT NULL DEFAULT 1")
    conn.execute("CREATE INDEX IF NOT EXISTS channels_workspace ON channels(workspace_id, id)")
    if "kind" not in _columns(conn, "tokens"):
        conn.execute("ALTER TABLE tokens ADD COLUMN kind TEXT")
    # every token made, by whatever makes it (pairing, mb member add, a spawn), gets its kind
    conn.execute(f"""CREATE TRIGGER IF NOT EXISTS tokens_kind AFTER INSERT ON tokens WHEN new.kind IS NULL BEGIN
                         UPDATE tokens SET kind = {TOKEN_KIND_OF} WHERE id = new.id;
                     END""")
    # until a second workspace exists, a new member joins the one there is (the trigger checks)
    # (and on a new board, the first person is its owner, and it takes their name)
    conn.execute("""CREATE TRIGGER IF NOT EXISTS members_join_the_workspace AFTER INSERT ON members
                    WHEN (SELECT COUNT(*) FROM workspaces) = 1 BEGIN
                        INSERT OR IGNORE INTO workspace_members (workspace_id, member_id, role, joined_at)
                        VALUES (1, new.id, CASE WHEN new.kind = 'agent' THEN 'agent'
                            WHEN NOT EXISTS (SELECT 1 FROM workspace_members WHERE workspace_id = 1
                                             AND role = 'owner') THEN 'owner'
                            ELSE 'member' END, new.created_at);
                        UPDATE workspaces SET slug = new.handle, name = new.name || '''s board'
                            WHERE id = 1 AND slug = 'board' AND new.kind = 'human';
                    END""")
    if "unlock_all" not in _columns(conn, "members"):
        # everything the apps unlock (themes, backgrounds), for testing; owners and admins set it
        conn.execute("ALTER TABLE members ADD COLUMN unlock_all INTEGER NOT NULL DEFAULT 0")
        # once, for the workspace's owner, who asked to try every look (thread 649 [2061])
        conn.execute("UPDATE members SET unlock_all = 1 WHERE id IN "
                     "(SELECT member_id FROM workspace_members WHERE role = 'owner')")


EVENT_DAYS = 7      # how long the event log keeps what happened (an app away longer reloads)


def migrate_events(conn) -> None:
    """What happened, in order, for the apps to follow live (API v1's events, v1/events.py): new
    threads and posts, edits, deletes, reactions, reading a thread (seen only by its reader, so
    their other apps clear it too), and agents' runs starting, changing and finishing. Triggers write it, so every surface (/api, /v1, MCP, the CLI)
    records the same events in the same transaction as the change. Who may see an event is decided
    when it's read: the channel's viewers, or only `member_id` when that's set.

    Ids only go up (AUTOINCREMENT, never reused after pruning) and SQLite commits one writer at a
    time, so ids are in commit order and a cursor never skips an event. Postgres commits side by
    side, so there (pg.SCHEMA) every statement that can write an event first takes the event log's
    lock, held until its transaction ends, and ids come from a counter row in the same transaction:
    in commit order, without gaps (docs/dev/postgres.md)."""
    channel_ws = "(SELECT workspace_id FROM channels WHERE id = {})"
    # jobs the apps show: not core's own commands to a node (a wake, a secret's, a sign-in's)
    shown_job = ("substr({0}.kind, 1, 6) != 'agent.' AND substr({0}.kind, 1, 7) != 'secret_' "
                 "AND substr({0}.kind, 1, 6) != 'oauth_'")
    conn.executescript(f"""
        CREATE TABLE IF NOT EXISTS events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            at REAL NOT NULL,
            workspace_id INTEGER NOT NULL,
            channel_id INTEGER,
            member_id INTEGER,
            kind TEXT NOT NULL,
            subject INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS events_workspace ON events(workspace_id, id);
        CREATE INDEX IF NOT EXISTS events_at ON events(at);
        CREATE TRIGGER IF NOT EXISTS events_post_created AFTER INSERT ON messages BEGIN
            INSERT INTO events (at, workspace_id, channel_id, kind, subject)
            VALUES (unixepoch('subsec'), {channel_ws.format("new.channel_id")}, new.channel_id,
                    CASE WHEN new.thread_id IS NULL THEN 'thread.created' ELSE 'post.created' END, new.id);
        END;
        CREATE TRIGGER IF NOT EXISTS events_post_changed AFTER UPDATE OF body, meta, title, deleted, updated_at ON messages
        WHEN old.deleted = 0 AND (new.deleted != old.deleted OR new.body IS NOT old.body OR new.meta IS NOT old.meta
                                  OR new.title IS NOT old.title OR new.updated_at IS NOT old.updated_at) BEGIN
            INSERT INTO events (at, workspace_id, channel_id, kind, subject)
            VALUES (unixepoch('subsec'), {channel_ws.format("new.channel_id")}, new.channel_id,
                    CASE WHEN new.deleted THEN 'post.deleted' ELSE 'post.edited' END, new.id);
        END;
        CREATE TRIGGER IF NOT EXISTS events_reaction_added AFTER INSERT ON reactions BEGIN
            INSERT INTO events (at, workspace_id, channel_id, kind, subject)
            SELECT unixepoch('subsec'), c.workspace_id, c.id, 'reaction.changed', new.message_id
            FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = new.message_id;
        END;
        CREATE TRIGGER IF NOT EXISTS events_reaction_removed AFTER DELETE ON reactions BEGIN
            INSERT INTO events (at, workspace_id, channel_id, kind, subject)
            SELECT unixepoch('subsec'), c.workspace_id, c.id, 'reaction.changed', old.message_id
            FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = old.message_id;
        END;
        CREATE TRIGGER IF NOT EXISTS events_thread_read AFTER INSERT ON thread_reads BEGIN
            INSERT INTO events (at, workspace_id, channel_id, member_id, kind, subject)
            SELECT unixepoch('subsec'), c.workspace_id, c.id, new.member_id, 'thread.read', new.thread_id
            FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = new.thread_id;
        END;
        CREATE TRIGGER IF NOT EXISTS events_thread_read_more AFTER UPDATE OF last_read ON thread_reads
        WHEN new.last_read > old.last_read BEGIN
            INSERT INTO events (at, workspace_id, channel_id, member_id, kind, subject)
            SELECT unixepoch('subsec'), c.workspace_id, c.id, new.member_id, 'thread.read', new.thread_id
            FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = new.thread_id;
        END;
        CREATE TRIGGER IF NOT EXISTS events_job_new AFTER INSERT ON requests
        WHEN {shown_job.format("new")} BEGIN
            INSERT INTO events (at, workspace_id, kind, subject)
            VALUES (unixepoch('subsec'), new.workspace_id, 'job.updated', new.id);
        END;
        CREATE TRIGGER IF NOT EXISTS events_job_changed AFTER UPDATE OF status, progress, message, result ON requests
        WHEN {shown_job.format("new")} AND (new.status IS NOT old.status OR new.progress IS NOT old.progress
             OR new.message IS NOT old.message OR new.result IS NOT old.result) BEGIN
            INSERT INTO events (at, workspace_id, kind, subject)
            VALUES (unixepoch('subsec'), new.workspace_id, 'job.updated', new.id);
        END;
        CREATE TRIGGER IF NOT EXISTS events_thread_present AFTER INSERT ON thread_presence BEGIN
            INSERT INTO events (at, workspace_id, channel_id, kind, subject)
            SELECT unixepoch('subsec'), c.workspace_id, c.id, 'thread.present', new.thread_id
            FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = new.thread_id;
        END;
        CREATE TRIGGER IF NOT EXISTS events_thread_present_moved AFTER UPDATE ON thread_presence BEGIN
            INSERT INTO events (at, workspace_id, channel_id, kind, subject)
            SELECT unixepoch('subsec'), c.workspace_id, c.id, 'thread.present', new.thread_id
            FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = new.thread_id;
        END;
        CREATE TRIGGER IF NOT EXISTS events_run_started AFTER INSERT ON agent_runs WHEN new.channel_id IS NOT NULL BEGIN
            INSERT INTO events (at, workspace_id, channel_id, kind, subject)
            VALUES (unixepoch('subsec'), {channel_ws.format("new.channel_id")}, new.channel_id, 'run.updated', new.id);
        END;
        CREATE TRIGGER IF NOT EXISTS events_run_changed AFTER UPDATE OF status, activity, steps, summary, error ON agent_runs
        WHEN new.channel_id IS NOT NULL AND (new.status IS NOT old.status OR new.activity IS NOT old.activity
             OR new.steps IS NOT old.steps OR new.summary IS NOT old.summary OR new.error IS NOT old.error) BEGIN
            INSERT INTO events (at, workspace_id, channel_id, kind, subject)
            VALUES (unixepoch('subsec'), {channel_ws.format("new.channel_id")}, new.channel_id, 'run.updated', new.id);
        END;""")


def prune_events(conn, days: float = EVENT_DAYS) -> int:
    return conn.execute("DELETE FROM events WHERE at < ?", (now() - days * 86400,)).rowcount


def owner_member(conn) -> int:
    """The person who runs this board: MB_OWNER (a handle) if set, else the first human member,
    else one made from this machine's user (first run on the Mac). On a server the OS user is
    root, so it must not decide who the owner is."""
    from ..env import env

    if handle := (env("OWNER") or "").lstrip("@").lower():
        row = conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()
        return row["id"] if row else ensure_member(conn, handle, handle.title(), "human", None)
    row = conn.execute("SELECT id FROM members WHERE kind = 'human' ORDER BY id LIMIT 1").fetchone()
    if row:
        return row["id"]
    return ensure_member(conn, owner_handle(), owner_name(), "human", None)


def ensure_member(conn, handle: str, name: str, kind: str, description: str | None) -> int:
    row = conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()
    if row:
        return row["id"]
    return conn.execute("INSERT INTO members (handle, name, kind, description, created_at) VALUES (?, ?, ?, ?, ?) "
                        "RETURNING id", (handle, name, kind, description, now())).fetchone()[0]


@contextmanager
def snapshot(conn):
    """Reads that see the database at one moment, whatever commits meanwhile (a deferred BEGIN on
    SQLite; a repeatable-read, read-only transaction on Postgres). Writes inside it fail on Postgres."""
    if is_postgres(conn):
        conn.begin(write=False)
        try:
            yield conn
        finally:
            conn.commit()
        return
    conn.execute("BEGIN")
    try:
        yield conn
    finally:
        conn.execute("COMMIT")


def last_event_id(conn) -> int:
    """The last event id ever given (migrate_events), even once the log is pruned. Read it in the
    same snapshot as the events."""
    if is_postgres(conn):
        return conn.execute("SELECT last FROM events_head").fetchone()[0]
    return conn.execute("""SELECT COALESCE((SELECT MAX(id) FROM events),
                                           (SELECT seq FROM sqlite_sequence WHERE name = 'events'), 0)""").fetchone()[0]


@contextmanager
def transaction(conn):
    """BEGIN IMMEDIATE ... COMMIT, or ROLLBACK on error (connections are in autocommit mode). On
    Postgres: BEGIN and the board's writer lock (pg.Connection.begin), so here too one write
    transaction runs at a time and what it read stays true until it commits."""
    if is_postgres(conn):
        conn.begin()
        try:
            yield conn
        except BaseException:
            conn.rollback()
            raise
        conn.commit()
        return
    conn.execute("BEGIN IMMEDIATE")
    try:
        yield conn
    except BaseException:
        conn.execute("ROLLBACK")
        raise
    conn.execute("COMMIT")


def now() -> float:
    return time.time()


def loads(value: str | None, default=None):
    if value is None:
        return default
    return json.loads(value)


def dumps(value) -> str | None:
    return None if value is None else json.dumps(value, separators=(",", ":"))
