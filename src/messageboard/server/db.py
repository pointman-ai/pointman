"""The database: Postgres (pg.py, docs/dev/postgres.md), at MB_DATABASE_URL, or one core starts in
its data folder when that isn't set (a laptop: pgserver, the `local` extra). One connection per request.

Two halves: the board (members, channels, messages, mentions, reactions) and
the dailies (projects, assets, versions, files, notes) that messages attach.

A few pieces of SQL come from functions here (json_text/json_number for JSON in a text column,
greatest/least, group_concat, trunc, the words search), from when core also ran on SQLite; the
schema is pg.SCHEMA (init/migrate), the change feed is LISTEN (changes)."""

import json
import re
import os
from collections.abc import AsyncIterator, Callable
from contextlib import contextmanager
import sqlite3
import time
from pathlib import Path

from ..env import env

# ---------------------------------------------------------------- which database

# tests (tests/pgplugin.py): a database per board, from the board's path
postgres_url_for: Callable[[Path], str] | None = None


_embedded: dict[str, str] = {}
_servers: dict[str, object] = {}     # pgserver's handles, to stop them (stop_embedded)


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
        server = pgserver.get_server(str(data), cleanup_mode="stop")
        _servers[str(data)] = server
        admin = server.get_uri()
        with psycopg.connect(admin, autocommit=True) as a:
            if not a.execute("SELECT 1 FROM pg_database WHERE datname = 'mb'").fetchone():
                a.execute('CREATE DATABASE "mb"')
        _embedded[str(data)] = psycopg.conninfo.make_conninfo(admin, dbname="mb")
    return _embedded[str(data)]


def embedded() -> bool:
    """Core runs on its own Postgres in its data folder (no MB_DATABASE_URL): a core on one machine, not a hosted
    one (MB-1010). Tests give each board a database of their own, so they aren't."""
    return postgres_url_for is None and not env("DATABASE_URL")


def stop_embedded() -> None:
    """Stops the Postgres core started, as core stops (MB-1010). pgserver stops it from an atexit hook, which never
    runs: uvicorn ends the process with the SIGTERM it caught, once it has shut down. A process that used the same
    folder and died without stopping (killed) is left in pgserver's list and would keep it running, so the dead
    come off first; one still running keeps it. A core on MB_DATABASE_URL started none: nothing to do, and psutil
    (pgserver's, the `local` extra) isn't in its image."""
    if not _servers:
        return
    import psutil

    for data, server in list(_servers.items()):
        pids = server.global_process_id_list
        with type(server)._lock:        # pgserver's own, across processes
            pids.put([p for p in pids.get() if p == os.getpid() or psutil.pid_exists(p)])
        server.cleanup()
        _servers.pop(data)
        _embedded.pop(data, None)


def postgres_url(path: Path | None = None) -> str:
    """The Postgres database core uses: MB_DATABASE_URL, else its own in the data folder."""
    if postgres_url_for is not None:
        return postgres_url_for(Path(path) if path is not None else Path("board.db"))
    return env("DATABASE_URL") or _embedded_url(Path(path) if path is not None else Path("board.db"))


def listen_url(path: Path | None = None) -> str:
    """Where the change feed LISTENs: MB_DATABASE_LISTEN_URL when set, else the same database. Behind a transaction
    pooler (PgBouncer: hosted cores) LISTEN needs a connection of its own that is kept, so it goes direct."""
    return env("DATABASE_LISTEN_URL") or postgres_url(path)


def postgres() -> bool:
    """Core's database is Postgres (thread 1808): kept for the SQL helpers below until they're one."""
    return True


def connect(path: Path):
    """The board's database: a pg.Connection that behaves like sqlite3's (execute, rows by name and
    position, autocommit, transaction()). `path` names the board (its data folder)."""
    from . import pg

    return pg.connect(postgres_url(path))


async def moving(path: Path) -> bool:
    """Whether a move has the board (pg.move), having waited 5 s if so: each background pass asks first, so none sends
    something it can't then record, to send it again every pass. Read in a thread, at most every pg.MOVE_SECONDS."""
    import asyncio

    from . import pg

    # (a Connection holds no Postgres connection between statements, and close() only ends a transaction: none here)
    if await asyncio.to_thread(lambda: pg.move(connect(path))) is None:
        return False
    await asyncio.sleep(5)
    return True


def has_board(path: Path) -> bool:
    """Postgres holds a board: its members table, with someone in it."""
    conn = connect(path)
    try:
        return (conn.execute("SELECT to_regclass('members')").fetchone()[0] is not None
                and conn.execute("SELECT 1 FROM members LIMIT 1").fetchone() is not None)
    finally:
        conn.close()


def init(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    conn = connect(path)
    try:
        migrate(conn)
    finally:
        conn.close()


def is_postgres(conn) -> bool:
    """Every core connection is."""
    return not isinstance(conn, sqlite3.Connection)


# ---------------------------------------------------------------- SQL that differs

def json_text(col: str, path: str) -> str:
    """SQL: the value at `path` ("decision.status") in a column of JSON text, as text (an object or
    array as its JSON; NULL when it isn't there). The expression the partial indexes use."""
    return f"({col}::jsonb #>> '{{{path.replace('.', ',')}}}')"


def json_number(col: str, path: str) -> str:
    """SQL: the number at `path` in a column of JSON text (NULL when it isn't a number)."""
    p = "{" + path.replace(".", ",") + "}"
    return (f"(CASE WHEN jsonb_typeof({col}::jsonb #> '{p}') = 'number' "
            f"THEN ({col}::jsonb #>> '{p}')::double precision END)")


def greatest(*exprs: str) -> str:
    """SQL: the largest of the values (NULLs are passed over)."""
    return f"GREATEST({', '.join(exprs)})"


def group_concat(expr: str, sep: str = ",") -> str:
    """SQL: an aggregate joining the group's values with `sep`."""
    return f"string_agg(CAST({expr} AS TEXT), '{sep}')"


def trunc(expr: str) -> str:
    """SQL: a number with its fraction dropped (toward zero)."""
    return f"trunc({expr})"


def like_escape(text: str) -> str:
    """Text to find as written inside a LIKE pattern (with ESCAPE '\\'): %, _ and \\ taken literally."""
    return text.replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_")


def contains(expr: str) -> str:
    """SQL: `expr` contains a parameter's text (pass `like_escape`d text wrapped in %), any case."""
    return f"LOWER({expr}) LIKE LOWER(?) ESCAPE '\\'"


def words_search(kind: str, select: str, join: str, cond: str, typing: bool = False) -> str:
    """SQL: documents of a kind (post, item, memory) sharing words with the text (the first parameter), best first
    by BM25 (pg.words_search), each with its `relevance`; `select` and `join` from `hit` (the scored doc ids),
    `cond`'s parameters next, then the limit. typing: the last word is the start of one too (a search box)."""
    from . import pg

    return pg.words_search(kind, select, join, cond, typing)


def _errors(name: str) -> tuple:
    import psycopg

    return (getattr(sqlite3, name), {"OperationalError": psycopg.errors.SyntaxErrorOrAccessRuleViolation,
                                     "IntegrityError": psycopg.errors.IntegrityError}[name])


# for `except`: a statement the database couldn't run as written (a search query it can't parse),
# and a constraint it broke
OperationalError = _errors("OperationalError")
IntegrityError = _errors("IntegrityError")


# ---------------------------------------------------------------- the change feed

async def changes(path: Path, interval: float = 0.1) -> AsyncIterator[None]:
    """Yields each time another connection commits a change to the board (from this process or
    another: the CLI, a node's call): LISTEN, woken by the commit itself (pg.changes)."""
    from . import pg

    async for _ in pg.changes(listen_url(path)):
        yield


async def feed(path: Path) -> AsyncIterator[dict[str, set[str]]]:
    """As `changes`, with what changed: the channels notified and their payloads (pg.feed: the
    workspaces events were added in, and whether the job list changed)."""
    from . import pg

    async for got in pg.feed(listen_url(path)):
        yield got


# ---------------------------------------------------------------- the schema


def migrate(conn) -> None:
    """Bring the database up to the current schema (pg.SCHEMA), then the rows a newer version expects."""
    from . import pg

    pg.create_schema(conn)
    _migrate_data(conn)


def _migrate_data(conn) -> None:
    """What every start does after the schema: rows a newer version expects."""
    # workspaces (migrate_workspaces): every token says what it is, a board is its owner's workspace
    # (named after its owner when there is one; a new board names it when its owner first appears)
    conn.execute(f"UPDATE tokens SET kind = {TOKEN_KIND_OF} WHERE kind IS NULL")
    if conn.execute("SELECT COUNT(*) FROM workspaces").fetchone()[0] == 0:
        row = conn.execute("SELECT handle, name FROM members WHERE kind = 'human' ORDER BY id LIMIT 1").fetchone()
        slug, name = (row["handle"], f"{row['name']}'s board") if row else ("board", "Board")
        conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (1, ?, ?, ?)", (slug, name, now()))
        reset_id_sequence(conn, "workspaces")
    # a hosted workspace's core (MB_WORKSPACE_SLUG, thread 9927): named before anyone joins, since the grants
    # into it name it, and then the first person to join doesn't rename it (members_join_the_workspace). It holds
    # that one workspace and never another (thread 9793 [10642]): core-wide names and `member add` are only safe so
    if slug := workspace_slug():
        if conn.execute("SELECT COUNT(*) FROM workspaces").fetchone()[0] > 1:
            raise RuntimeError("MB_WORKSPACE_SLUG is set, but this core holds more than one workspace: a hosted "
                               "workspace's core holds exactly one")
        conn.execute("UPDATE workspaces SET slug = ?, name = ? WHERE id = 1 AND slug = 'board'", (slug, slug))
        conn.execute("CREATE UNIQUE INDEX IF NOT EXISTS workspaces_just_one ON workspaces ((true))")
    # once, on a board from before workspaces: on later starts, someone taken out of the workspace
    # (grants.remove) stays out
    if conn.execute("SELECT COUNT(*) FROM members").fetchone()[0] > 0 \
            and conn.execute("SELECT 1 FROM workspace_members LIMIT 1").fetchone() is None:
        owner = owner_member(conn)
        # everyone on a one-workspace board belongs to it: its owner, the other people, the agents
        conn.execute("""INSERT INTO workspace_members (workspace_id, member_id, role, joined_at)
                        SELECT 1, id, CASE WHEN id = ? THEN 'owner' WHEN kind IN ('agent', 'robot') THEN 'agent'
                                           ELSE 'member' END,
                               COALESCE(created_at, ?)
                        FROM members WHERE true
                        ON CONFLICT DO NOTHING""", (owner, now()))
    # v1 roles: viewer (phones) -> member, agent (the Mac) -> daemon
    conn.execute("UPDATE tokens SET role = 'member' WHERE role = 'viewer'")
    conn.execute("UPDATE tokens SET role = 'daemon' WHERE role = 'agent'")
    orphans = conn.execute("SELECT id, name, role FROM tokens WHERE member_id IS NULL").fetchall()
    for t in orphans:
        if t["role"] == "daemon":
            member = ensure_member(conn, "mac", "Mac", "robot",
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
    # @ suggestions' edges (agentrank.py) from the posts and mentions already there, once
    from . import agentrank
    agentrank.backfill(conn)
    # workflow files kept as step lists, as the graphs they expand to, once (FLOW-9: only graph files are kept)
    from . import workflow_runs, workflows
    workflows.convert_stored(conn)
    # runs the step runner had open, failed saying why, once: the graph runner took over (FLOW-10)
    workflow_runs.close_v1_runs(conn)
    # the posts file notes made, for notes deleted before MB-649: they go as a note's post goes now (pg.SCHEMA clears
    # those notes' words)
    from . import board
    board.deleted_notes_posts(conn)
    # create_post results' channels, read once for those sent before core read them (Trace 0.5.0's placing)
    from ..typed import traces
    traces.read_posted(conn)
    # stored pointman.v1 JSON onto the {id, name} Refs (TYPES-20), last: after pg.SCHEMA's TYPES-19 moves, once
    # everything above has written its rows; finds nothing after the first start
    from ..typed import storedrefs
    storedrefs.move(conn)
    # every backfill above has run: the Rust core owning a board's schema refuses one without this row (init.rs). A
    # new backfill here renames it, in both, so Rust waits for Python to have run it
    conn.execute("INSERT INTO core_moves_done (move, at) VALUES ('migrate_data', ?) ON CONFLICT DO NOTHING", (now(),))


def reset_id_sequence(conn, table: str) -> None:
    """After rows went in with ids of their own: new rows' ids carry on after the largest (Postgres
    numbers them from a sequence)."""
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
    """Whether anything still points at a stored blob: a published file, someone's profile picture or a run's log."""
    return conn.execute("SELECT 1 FROM files WHERE sha256 = ? UNION ALL SELECT 1 FROM members WHERE avatar_sha = ? "
                        "UNION ALL SELECT 1 FROM run_logs WHERE blob = ? LIMIT 1", (sha, sha, sha)).fetchone() is not None


WORKSPACE_ROLES = ("owner", "admin", "member", "guest", "agent")
TOKEN_KINDS = ("app", "node", "agent")
# a token's kind, from who holds it: the Macs' and Linux's daemons are nodes, an agent member's
# token is the agent's own, and the rest are apps signed in as a person (pg.py's tokens_kind too)
TOKEN_KIND_OF = """CASE WHEN role = 'daemon' THEN 'node'
                        WHEN member_id IN (SELECT id FROM members WHERE kind IN ('agent', 'robot'))
                             THEN 'agent'
                        ELSE 'app' END"""


EVENT_DAYS = 7      # how long the event log keeps what happened (an app away longer reloads)
IDEMPOTENT_SECONDS = 86400  # an Idempotency-Key's answer is given again for a day (v1 `once`), then goes (MB-652)


RUN_ACTIVITY_DAYS = 30
TIMING_DAYS = 30    # the apps' timings (timings.py), for the latency bench


def prune_events(conn, days: float = EVENT_DAYS) -> int:
    """The event log past `days`, runs' activity history past RUN_ACTIVITY_DAYS, the apps' timings past
    TIMING_DAYS, and Idempotency-Key answers past IDEMPOTENT_SECONDS (they hold what was posted: MB-652)."""
    conn.execute("DELETE FROM run_activity WHERE at < ?", (now() - RUN_ACTIVITY_DAYS * 86400,))
    conn.execute("DELETE FROM idempotency WHERE created_at < ?", (now() - IDEMPOTENT_SECONDS,))
    conn.execute("DELETE FROM app_timings WHERE received_at < ?", (now() - TIMING_DAYS * 86400,))
    return conn.execute("DELETE FROM events WHERE at < ?", (now() - days * 86400,)).rowcount


def workspace_slug() -> str | None:
    """MB_WORKSPACE_SLUG, checked as a slug is (board.rename's rule), or None when it isn't set."""
    slug = (env("WORKSPACE_SLUG") or "").strip()
    if slug and not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,31}", slug):
        raise RuntimeError(f"MB_WORKSPACE_SLUG {slug!r}: 1-32 lowercase letters, digits, - or _, starting with a "
                           "letter or digit")
    return slug or None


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
    """Reads that see the database at one moment, whatever commits meanwhile (a repeatable-read,
    read-only transaction). Writes inside it fail."""
    conn.begin(write=False)
    try:
        yield conn
    finally:
        conn.commit()


def last_event_id(conn) -> int:
    """The last event id ever given (pg.SCHEMA's events_head), even once the log is pruned. Read it
    in the same snapshot as the events."""
    return conn.execute("SELECT last FROM events_head").fetchone()[0]


@contextmanager
def transaction(conn):
    """BEGIN ... COMMIT, or ROLLBACK on error (connections are in autocommit mode), with the board's
    writer lock (pg.Connection.begin): one write transaction runs at a time, and what it read stays
    true until it commits."""
    conn.begin()
    try:
        yield conn
    except BaseException:
        conn.rollback()
        raise
    conn.commit()


def now() -> float:
    return time.time()


def loads(value: str | None, default=None):
    if value is None:
        return default
    return json.loads(value)


def dumps(value) -> str | None:
    return None if value is None else json.dumps(value, separators=(",", ":"))


def work_updated(conn, member_ids, lock_only: bool = False) -> None:
    """A work.updated event for each agent (MB-212; pg.SCHEMA's mb_work_updated). Call it with lock_only
    first, before writing the rows that changed, so the event log's lock comes before their row locks, as
    the event triggers take it."""
    from .pg import EVENTS_LOCK

    ids = list(member_ids)
    if ids and lock_only:
        conn.execute(f"SELECT pg_advisory_xact_lock({EVENTS_LOCK})").fetchone()
    elif ids:
        for i in ids:
            conn.execute("SELECT mb_work_updated(?)", (i,)).fetchone()
