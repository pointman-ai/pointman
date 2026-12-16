"""Core on Postgres (docs/dev/postgres.md): the connection db.connect gives when MB_DATABASE_URL is
set, the schema, and what Postgres does differently from SQLite.

The rest of core doesn't know which database it's on: it calls conn.execute(sql, params) and reads
rows by name or position, exactly as with sqlite3. The SQL is written once, in the SQL both databases
take (ON CONFLICT, RETURNING, COALESCE, explicit casts); where they truly differ (JSON, full-text
search, the change feed, triggers) db.py has a small function per difference, and this module holds
the Postgres side of each. The one mechanical step here is the placeholder: `?` becomes `%s`, so
parameters are bound on the server and repeated statements are prepared.

A Connection holds no Postgres connection of its own: each statement borrows one from the pool and
gives it back, so a request that waits (a long poll, 55 s) holds nothing. db.transaction() pins one
for the transaction's length and takes the board's writer lock first, as SQLite's BEGIN IMMEDIATE
does: one write transaction at a time, so code written against SQLite keeps its guarantees."""

from __future__ import annotations

import logging
import re
import threading
import time
from collections.abc import AsyncIterator
from contextvars import ContextVar
from pathlib import Path

import psycopg
from psycopg import adapt, pq
from psycopg.types.numeric import NumericLoader

from . import answer

log = logging.getLogger("messageboard.pg")

WRITER_LOCK = 0x6D62      # pg_advisory_xact_lock key: "mb", the board's one-writer lock (db.transaction)
EVENTS_LOCK = 0x6D6265    # "mbe": the event log's, so its ids are in commit order (SCHEMA: events)
MOVE_LOCK = 0x6D626D      # "mbm": a write outside a transaction holds it shared; a freeze takes it once (set_move)
SLOW_LOCK = 0.2           # seconds: a write that waits for the writer lock, or holds it, this long is logged
CHANNEL = "mb_changes"     # what every commit that changed a table NOTIFYs (db.changes)
EVENTS = "mb_events"       # an event added, with its workspace's id (MB-164: app streams wake for their own)
JOBS = "mb_jobs"           # the job list (requests) changed: node streams wake for that alone
INBOX = "mb_inbox"         # a post, a mention or a DM's members changed: what an inbox can gain from
VAULT = "mb_vault"         # a vault item, version, grant or seal changed, with its workspace's id (MB-730)
NOTES = "mb_notes"         # a note on a file changed, with its workspace's id: nodes are sent `notes` (VEL-9)
SYNCS = "mb_syncs"         # the syncs changed: nodes are sent `syncs` (VEL-9)
TOKENS = "mb_tokens"       # a token deleted, its id the payload (names repeat): its streams close (MB-1134)
BOOKKEEPING = ("events_head", "words_docs", "words_terms")      # tables of its own, filled by Postgres itself
# a /v1 request's time in the database and its statements, for its Server-Timing header (app.py,
# MB-198, MB-204): [seconds, statements], a list so statements in worker threads (which get a copy
# of the context) add to it
DB_TIME: ContextVar[list | None] = ContextVar("db_time", default=None)


# ---------------------------------------------------------------- rows


class Row(tuple):
    """A row as sqlite3.Row gives it: by position, by column name (any case), keys(), dict(row)."""

    __slots__ = ()
    _keys: tuple[str, ...] = ()
    _index: dict[str, int] = {}

    def __getitem__(self, k):
        if isinstance(k, str):
            i = self._index.get(k)
            if i is None:
                i = self._index.get(k.lower())
                if i is None:
                    raise IndexError("No item with that key")
            return tuple.__getitem__(self, i)
        return tuple.__getitem__(self, k)

    def keys(self) -> list[str]:
        return list(self._keys)

    def __repr__(self) -> str:
        return f"<Row {dict(zip(self._keys, self))}>"


_row_classes: dict[tuple[str, ...], type] = {}


def _row_factory(cursor):
    desc = cursor.description
    if desc is None:
        return tuple
    names = tuple(d.name for d in desc)
    cls = _row_classes.get(names)
    if cls is None:
        index: dict[str, int] = {}
        for i, n in enumerate(names):
            index.setdefault(n, i)
            index.setdefault(n.lower(), i)
        cls = _row_classes[names] = type("Row", (Row,), {"__slots__": (), "_keys": names, "_index": index})
    return cls


# ---------------------------------------------------------------- types


class _BoolAsInt(adapt.Dumper):
    """The board's flags are integers (0/1) on both databases, so the API's JSON stays the same: a
    Python bool binds as one."""

    oid = psycopg.postgres.types["int8"].oid

    def dump(self, obj):
        return b"1" if obj else b"0"


class _Number(NumericLoader):
    """numeric (SUM of a bigint, AVG, ROUND) as SQLite gives it: an int when whole, else a float."""

    def load(self, data):
        s = bytes(data)
        return float(s) if b"." in s or b"e" in s or b"N" in s or b"I" in s else int(s)


def _configure(raw: psycopg.Connection) -> None:
    raw.adapters.register_dumper(bool, _BoolAsInt)
    raw.adapters.register_loader("numeric", _Number)
    raw.row_factory = _row_factory
    raw.prepared_max = 1000      # every statement core runs, prepared once per connection


# ---------------------------------------------------------------- placeholders

_TOKENS = re.compile(r"'(?:[^']|'')*'|\"(?:[^\"]|\"\")*\"|--[^\n]*|\?|(?<![:\w]):([A-Za-z_]\w*)|%")
_converted: dict[str, str] = {}


def placeholders(sql: str) -> str:
    """`?` -> `%s` and `:name` -> `%(name)s` outside quotes and comments (and every % -> %%, which
    psycopg reads everywhere): the placeholder syntax, the only thing about a statement this module
    changes."""
    out = _converted.get(sql)
    if out is None:
        def sub(m: re.Match) -> str:
            t = m.group(0)
            if t == "?":
                return "%s"
            if m.group(1):
                return f"%({m.group(1)})s"
            return t.replace("%", "%%")
        out = _converted[sql] = _TOKENS.sub(sub, sql)
    return out


# ---------------------------------------------------------------- the pool


class Pool:
    """Connections to one database, reused newest first (so the busy few keep their prepared
    statements). At most `size` are lent at once; idle ones are kept."""

    def __init__(self, url: str, size: int = 32):
        self.url = url
        self._idle: list[psycopg.Connection] = []
        self._lock = threading.Lock()
        self._slots = threading.BoundedSemaphore(size)

    def _new(self) -> psycopg.Connection:
        raw = psycopg.connect(self.url, autocommit=True, prepare_threshold=1)
        _configure(raw)
        return raw

    def get(self) -> psycopg.Connection:
        if not self._slots.acquire(timeout=30):
            raise psycopg.OperationalError("no database connection free in 30 s")
        try:
            while True:
                with self._lock:
                    raw = self._idle.pop() if self._idle else None
                if raw is None:
                    return self._new()
                if not raw.closed and not raw.broken:
                    return raw
        except BaseException:
            self._slots.release()
            raise

    def put(self, raw: psycopg.Connection) -> None:
        try:
            if raw.closed or raw.broken:
                return
            if raw.info.transaction_status != pq.TransactionStatus.IDLE:
                try:
                    raw.rollback()
                except psycopg.Error:
                    raw.close()
                    return
            with self._lock:
                self._idle.append(raw)
        finally:
            self._slots.release()

    def close(self) -> None:
        with self._lock:
            idle, self._idle = self._idle, []
        for raw in idle:
            raw.close()


_pools: dict[str, Pool] = {}
_pools_lock = threading.Lock()


def pool(url: str) -> Pool:
    p = _pools.get(url)
    if p is None:
        with _pools_lock:
            p = _pools.get(url)
            if p is None:
                from ..env import env

                p = _pools[url] = Pool(url, int(env("DATABASE_POOL", "32")))
    return p


def close_pools() -> None:
    with _pools_lock:
        pools = list(_pools.values())
        _pools.clear()
    for p in pools:
        p.close()


# ---------------------------------------------------------------- connections


class Connection:
    """What db.connect returns on Postgres: execute()/executemany()/executescript()/close() as
    sqlite3.Connection has them, in autocommit mode. execute() returns psycopg's cursor (fetchone,
    fetchall, iteration, rowcount); rows are Row."""

    def __init__(self, url: str):
        self.url = url
        self._pool = pool(url)
        self._tx: psycopg.Connection | None = None
        self._locked: float | None = None   # when this connection's write transaction got the writer lock

    def execute(self, sql: str, params=None):
        _wrote(sql)
        if params:
            sql = placeholders(sql)
        else:
            params = None
        raw = self._tx
        if raw is not None:
            return _timed(raw.execute, sql, params)
        return self._alone(sql, lambda raw: _timed(raw.execute, sql, params))

    def executemany(self, sql: str, seq) -> None:
        _wrote(sql)
        sql = placeholders(sql)

        def run(raw):
            with raw.cursor() as cur:
                _timed(cur.executemany, sql, list(seq))
        if self._tx is not None:
            return run(self._tx)
        self._alone(sql, run)

    def _alone(self, sql: str, run):
        """A statement outside a transaction, on a connection of its own. One that writes (but for WHILE_MOVING's) runs
        in a transaction of its own under the move lock, taken shared, and is refused while the board moves: a freeze
        waits for those already past the check (set_move), and every later one sees it."""
        raw = self._pool.get()
        try:
            if not _WRITTEN.search(_LOCKS.sub("", sql)) or WHILE_MOVING.match(sql):
                return run(raw)
            _timed(raw.execute, "BEGIN")
            _timed(raw.execute, f"SELECT pg_advisory_xact_lock_shared({MOVE_LOCK})")
            if row := _timed(raw.execute, "SELECT state, moved_to FROM core_move").fetchone():
                raise refused(*row)
            out = run(raw)
            _timed(raw.execute, "COMMIT")
            return out
        finally:
            self._pool.put(raw)     # (rolled back if it didn't commit)

    def executescript(self, sql: str) -> None:
        """Statements without parameters, in one round trip."""
        self.execute(sql)

    # db.transaction: BEGIN with the writer lock (SQLite's BEGIN IMMEDIATE), COMMIT or ROLLBACK;
    # db.snapshot: a read-only transaction that sees one moment (SQLite's deferred BEGIN, read only)
    def begin(self, *, write: bool = True, moving: bool = False) -> None:
        """`moving`: a write that may go on while the board is frozen (a move's load, boardcopy.py)."""
        if self._tx is not None:
            raise psycopg.ProgrammingError("cannot start a transaction within a transaction")
        raw = self._pool.get()
        try:
            if write:
                _timed(raw.execute, "BEGIN")
                asked = time.perf_counter()
                _timed(raw.execute, f"SELECT pg_advisory_xact_lock({WRITER_LOCK})")
                self._locked = time.perf_counter()
                if self._locked - asked >= SLOW_LOCK:
                    log.warning("writer lock: %s waited %d ms", _caller(), (self._locked - asked) * 1000)
                # in a statement of its own, after the lock: a write that waited while a freeze committed sees it
                row = _timed(raw.execute, "SELECT state, moved_to FROM core_move").fetchone()
                if row and not (moving and row[0] == "moving"):
                    raise refused(*row)
            else:
                _timed(raw.execute, "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        except BaseException:
            self._pool.put(raw)
            raise
        self._tx = raw

    def commit(self) -> None:
        raw, self._tx = self._tx, None
        if raw is not None:
            try:
                _timed(raw.execute, "COMMIT")
            finally:
                self._pool.put(raw)
            self._held()

    def _held(self) -> None:
        """A write transaction over: logged if it held the writer lock long, as every other write waited."""
        locked, self._locked = self._locked, None
        if locked is not None and time.perf_counter() - locked >= SLOW_LOCK:
            log.warning("writer lock: %s held it %d ms", _caller(), (time.perf_counter() - locked) * 1000)

    def rollback(self) -> None:
        raw, self._tx = self._tx, None
        answer.forget()     # (rows the transaction read after its writes go with them: answer.py)
        if raw is not None:
            try:
                raw.execute("ROLLBACK")
            finally:
                self._pool.put(raw)
            self._held()

    def copy(self, sql: str):
        """COPY ... FROM STDIN inside a transaction (a table's rows, fast)."""
        if self._tx is None:
            raise psycopg.ProgrammingError("COPY runs inside a transaction (db.transaction)")
        return self._tx.cursor().copy(sql)

    def close(self) -> None:
        if self._tx is not None:
            self.rollback()

    def __enter__(self):
        return self

    def __exit__(self, *exc) -> None:
        pass


def _caller() -> str:
    """The code a transaction belongs to: the first frame outside pg.py, db.py and contextlib."""
    import traceback
    for f in reversed(traceback.extract_stack(limit=12)[:-2]):
        name = f.filename.rsplit("/", 1)[-1]
        if name not in ("pg.py", "db.py", "contextlib.py"):
            return f"{name}:{f.name}:{f.lineno}"
    return "?"


_READS = re.compile(r"\s*\(*\s*(select|with)\b", re.I)
_WRITES = re.compile(r"\b(insert|update|delete|merge|truncate|create|alter|drop)\b", re.I)
_LOCKS = re.compile(r"\bfor\s+(?:no\s+key\s+)?update\b", re.I)
# what a write outside a transaction may still do while the board moves: who's here and what they've read (a channel
# read with its threads too: board.read_channel), which a move may lose; everything else is refused (Connection._alone)
WHILE_MOVING = re.compile(r"\s*(?:(?:insert\s+into|update|delete\s+from)\s+(?:channel_presence|node_streams|node_status|"
                          r"needs_you_status|agents)\b|update\s+(?:tokens\s+set\s+last_used|members\s+set\s+(?:last_seen|"
                          r"inbox_cursor)|channel_members\s+set\s+last_read|thread_follows\s+set\s+last_read_id|"
                          r"files\s+set\s+width)\b|with\s+read\s+as\s+\(\s*update\s+channel_members\s+set\s+last_read\b[^;]*\)\s*"
                          r"update\s+thread_follows\s+f\s+set\s+last_read_id\b)", re.I)
_WRITTEN = re.compile(r'\b(?:insert\s+into|update|delete\s+from|merge\s+into|truncate(?:\s+table)?)\s+'
                      r'(?:only\s+)?(?:\w+\.)?"?(\w+)', re.I)


def _wrote(sql: str) -> None:
    """A statement that may write: the answer's rows read so far from the tables it writes are forgotten (all of them,
    for one that doesn't say: answer.py, TYPES-15)."""
    if answer.ROWS.get() is None:
        return
    sql = _LOCKS.sub("", sql)     # (a SELECT … FOR UPDATE locks rows, it doesn't change them)
    if not _READS.match(sql) or _WRITES.search(sql):
        answer.forget({t.lower() for t in _WRITTEN.findall(sql)} or None)


def _timed(call, *args):
    spent = DB_TIME.get()
    if spent is None:
        return call(*args)
    started = time.perf_counter()
    try:
        return call(*args)
    finally:
        spent[0] += time.perf_counter() - started
        spent[1] += 1


def connect(url: str) -> Connection:
    return Connection(url)


# ---------------------------------------------------------------- a board moving to another core (core_move)


MOVE_SECONDS = 5.0      # how long a core goes by what it last read of core_move (move())
_moves: dict[str, tuple[float, tuple | None]] = {}      # what it read, and when, by database


def move(conn) -> tuple | None:
    """The board's move: ('moving', None), ('moved', the core that has it now), or None as usual. Read at most every
    MOVE_SECONDS, for every call's answer (app.Moved) and background passes (which wait while there's one). A write
    transaction reads it itself, under the writer lock (begin)."""
    at, row = _moves.get(conn.url, (float("-inf"), None))
    if time.monotonic() - at >= MOVE_SECONDS:
        row = conn.execute("SELECT state, moved_to FROM core_move").fetchone()
        _moves[conn.url] = (time.monotonic(), row and tuple(row))
    return row and tuple(row)


def refused(state: str, moved_to: str | None):
    """What a write gets while the board moves: 409 moving (try again later), or 410 moved, saying where."""
    from .v1.common import ApiError

    if state == "moved":
        return ApiError(410, "moved", f"the board moved to {moved_to}", {"X-MB-Moved-To": moved_to},
                        {"movedTo": moved_to})
    return ApiError(409, "moving", "the board is moving to another core, so nothing can change until it's there: "
                    "try again in a few minutes", {"Retry-After": "60"})


def set_move(conn, state: str | None, moved_to: str | None = None) -> None:
    """`pointman core move`: freeze ('moving'), moved (to `moved_to`), or back as usual (None). Under the writer lock,
    so a write already in its transaction commits first, and every one after it reads the new state."""
    raw = conn._pool.get()
    try:
        raw.execute("BEGIN")
        raw.execute(f"SELECT pg_advisory_xact_lock({WRITER_LOCK})")
        raw.execute("DELETE FROM core_move")
        if state:
            raw.execute("INSERT INTO core_move (id, state, moved_to, at) VALUES (1, %s, %s, %s)",
                        (state, moved_to, time.time()))
        raw.execute("COMMIT")
        if state:       # and once every write outside a transaction that read the board as it was has finished
            raw.execute(f"SELECT pg_advisory_lock({MOVE_LOCK}), pg_advisory_unlock({MOVE_LOCK})")
    finally:
        conn._pool.put(raw)     # (which rolls back a transaction a failed statement left open, and so its lock)
    _moves.pop(conn.url, None)


# ---------------------------------------------------------------- the change feed


QUIET = 0.02       # a burst of commits (a post is several statements) ends after this long without one
BURST_MAX = 0.1    # ... or after this long at most (SQLite's watcher looks every 0.1 s)


async def changes(url: str) -> AsyncIterator[None]:
    """Yields each time commits changed the board (a statement trigger on every table NOTIFYs
    mb_changes, delivered at commit). A burst of commits yields once, when it's over, so a long
    poll sees a post whole rather than its first statement. Reconnects if the server goes away."""
    async for _ in feed(url, (CHANNEL,)):
        yield


async def feed(url: str, channels: tuple[str, ...] = (CHANNEL, EVENTS, JOBS, INBOX, VAULT, NOTES, SYNCS, TOKENS)
               ) -> AsyncIterator[dict[str, set[str]]]:
    """Yields what each burst of commits changed: each channel notified, with its payloads (mb_events
    carries the workspace an event is in, so streams wake only for their own: MB-164). A burst yields
    once, when it's over (QUIET, BURST_MAX). Reconnects if the server goes away."""
    import asyncio

    loop = asyncio.get_running_loop()
    while True:
        try:
            async with await psycopg.AsyncConnection.connect(url, autocommit=True) as aconn:
                for channel in channels:
                    await aconn.execute(f"LISTEN {channel}")
                while True:
                    got: dict[str, set[str]] = {}
                    async for n in aconn.notifies(stop_after=1):
                        got.setdefault(n.channel, set()).add(n.payload)
                    end = loop.time() + BURST_MAX
                    while (left := end - loop.time()) > 0:
                        more = 0
                        async for n in aconn.notifies(timeout=min(QUIET, left), stop_after=1):
                            got.setdefault(n.channel, set()).add(n.payload)
                            more += 1
                        if not more:
                            break
                    yield got
        except psycopg.Error as e:
            log.warning("change feed lost its connection (%s); reconnecting in 1 s", e)
            await asyncio.sleep(1)


# ---------------------------------------------------------------- words (BM25)

WORDS_KINDS = ("post", "item", "memory", "note", "trace")
K1, B = 1.2, 0.75       # MorpheusBench's retrievers.BM25


def words_search(kind: str, select: str, join: str, cond: str, typing: bool = False) -> str:
    """SQL: documents of a kind (post, item, memory) that share words with the text (the first parameter), best
    first, with their BM25 relevance (`relevance`), over `join` (from `hit`, the scored doc ids) and `cond`, whose
    parameters follow the text, then the limit. BM25 as the bench scores it: k1 1.2, b 0.75, idf
    ln(1 + (n - df + 0.5) / (df + 0.5)) over every document of the kind. A word the index doesn't have, 3 letters
    or more, stands for the 20 commonest words that begin with it; `typing` (a search box, as you type) extends
    the text's last word that way too, even when the index has it ("memo" finds memory)."""
    assert kind in WORDS_KINDS
    typed = ("""SELECT mb_stem(r.m[1]) AS w FROM input, regexp_matches(lower(input.t), '[a-z0-9]+', 'g')
                    WITH ORDINALITY AS r(m, n) ORDER BY r.n DESC LIMIT 1""" if typing
             else "SELECT NULL::text AS w WHERE false")
    # each term's postings through its own index lookup (LATERAL ... OFFSET 0), and each step materialised, so the
    # plan doesn't hang on statistics (a fresh rebuild, a few hundred new memories): a join here scanned every
    # posting of the kind on each search (memreview, thread 7286: 104 ms against 6.5 ms on 10.5k posts), an inlined
    # df ran once a posting (1.1 s), and the hits were looped against every post (2.8 s)
    return f"""WITH input AS (SELECT CAST(? AS text) AS t),
               asked AS (SELECT DISTINCT w FROM input, mb_words(input.t) AS w),
               known AS (SELECT a.w AS term FROM asked a
                         WHERE EXISTS (SELECT 1 FROM words_terms WHERE kind = '{kind}' AND term = a.w)),
               typed AS ({typed}),
               starts AS (SELECT w FROM asked WHERE w NOT IN (SELECT term FROM known) UNION SELECT w FROM typed),
               q AS MATERIALIZED (SELECT term FROM known
                     UNION SELECT e.term FROM starts a, LATERAL (
                         SELECT term FROM words_terms WHERE kind = '{kind}' AND term > a.w AND term < a.w || '~'
                         GROUP BY term ORDER BY count(*) DESC, term LIMIT 20) e
                     WHERE length(a.w) >= 3),
               s AS MATERIALIZED (SELECT count(*)::float8 AS n, avg(len)::float8 AS avgdl FROM words_docs
                                  WHERE kind = '{kind}'),
               t AS MATERIALIZED (SELECT q.term, (SELECT count(*) FROM words_terms x
                                                  WHERE x.kind = '{kind}' AND x.term = q.term)::float8 AS df FROM q),
               p AS MATERIALIZED (SELECT t.df, wt.doc_id, wt.tf FROM t CROSS JOIN LATERAL (
                                      SELECT x.doc_id, x.tf FROM words_terms x
                                      WHERE x.kind = '{kind}' AND x.term = t.term OFFSET 0) wt),
               hit AS MATERIALIZED (SELECT p.doc_id, sum(ln(1 + (s.n - p.df + 0.5) / (p.df + 0.5)) * p.tf * {K1 + 1}
                                             / (p.tf + {K1} * ({1 - B} + {B} * d.len / s.avgdl))) AS relevance
                       FROM p JOIN words_docs d ON d.kind = '{kind}' AND d.doc_id = p.doc_id CROSS JOIN s
                       GROUP BY p.doc_id)
               SELECT {select}, hit.relevance FROM hit {join}
               WHERE {cond}
               ORDER BY hit.relevance DESC, hit.doc_id DESC LIMIT ?"""


# ---------------------------------------------------------------- the schema

# the whole schema, one idempotent script both cores run (the Rust core include_str!s it)
SCHEMA = (Path(__file__).parent / "schema.sql").read_text(encoding="utf-8")


def create_schema(conn: Connection) -> None:
    """Every table, index and trigger, if not there yet (idempotent: runs on every start). A column
    added later goes in schema.sql's table and as an ALTER TABLE ... ADD COLUMN IF NOT EXISTS there. A board in the
    shape from before the flatter board is moved first, in the same transaction (flatten.py)."""
    from . import flatten

    raw = conn._pool.get()
    try:
        # one board's schema at a time (two servers starting together)
        raw.execute("BEGIN")
        raw.execute(f"SELECT pg_advisory_xact_lock({WRITER_LOCK})")
        moving = flatten.needed(raw)
        if moving:
            flatten.move(raw)
        raw.execute(SCHEMA.replace("EVENTS_LOCK", str(EVENTS_LOCK)))
        if moving:                          # the moved texts' references, in the same transaction
            conn._tx = raw
            try:
                flatten.refind(conn)
            finally:
                conn._tx = None
        raw.execute("COMMIT")
    finally:
        conn._pool.put(raw)


def tables(conn) -> list[str]:
    return [r[0] for r in conn.execute(
        "SELECT tablename FROM pg_tables WHERE schemaname = current_schema() ORDER BY tablename")]


def columns(conn, table: str) -> list[str]:
    return [r[0] for r in conn.execute(
        """SELECT column_name FROM information_schema.columns WHERE table_schema = current_schema()
           AND table_name = ? ORDER BY ordinal_position""", (table,))]


def reset_id_sequence(conn, table: str) -> None:
    """After rows went in with their own ids (a copied board, workspace 1): the next new row's id
    follows the largest there is. Posts' ids also number channels (channels.id's default), so theirs follow both."""
    if table in ("sign_ins", "oauth_states"):     # an MCP server's sign-in is numbered from sign_ins' (MB-1056)
        conn.execute("SELECT setval(pg_get_serial_sequence('sign_ins', 'id'), GREATEST("
                     "(SELECT COALESCE(MAX(id), 0) FROM sign_ins), (SELECT COALESCE(MAX(id), 0) FROM oauth_states)) + 1, false)")
        return
    if table == "messages":
        conn.execute("SELECT setval(pg_get_serial_sequence('messages', 'id'), GREATEST("
                     "(SELECT COALESCE(MAX(id), 0) FROM messages), (SELECT COALESCE(MAX(id), 0) FROM channels)) + 1, false)")
        return
    if conn.execute("""SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema()
                       AND table_name = ? AND column_name = 'id' AND is_identity = 'YES'""", (table,)).fetchone():
        conn.execute(f"SELECT setval(pg_get_serial_sequence('{table}', 'id'), "
                     f"COALESCE((SELECT MAX(id) FROM {table}), 0) + 1, false)")
