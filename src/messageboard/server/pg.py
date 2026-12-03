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

import psycopg
from psycopg import adapt, pq
from psycopg.types.numeric import NumericLoader

from . import answer

log = logging.getLogger("messageboard.pg")

WRITER_LOCK = 0x6D62      # pg_advisory_xact_lock key: "mb", the board's one-writer lock (db.transaction)
EVENTS_LOCK = 0x6D6265    # "mbe": the event log's, so its ids are in commit order (SCHEMA: events)
SLOW_LOCK = 0.2           # seconds: a write that waits for the writer lock, or holds it, this long is logged
CHANNEL = "mb_changes"     # what every commit that changed a table NOTIFYs (db.changes)
EVENTS = "mb_events"       # an event added, with its workspace's id (MB-164: app streams wake for their own)
JOBS = "mb_jobs"           # the job list (requests) changed: node streams wake for that alone
INBOX = "mb_inbox"         # a post, a mention or a DM's members changed: what an inbox can gain from
VAULT = "mb_vault"         # a vault item, version, grant or seal changed, with its workspace's id (MB-730)
NOTES = "mb_notes"         # a note on a file changed, with its workspace's id: nodes are sent `notes` (VEL-9)
SYNCS = "mb_syncs"         # the syncs changed: nodes are sent `syncs` (VEL-9)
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
        raw = self._pool.get()
        try:
            return _timed(raw.execute, sql, params)
        finally:
            self._pool.put(raw)

    def executemany(self, sql: str, seq) -> None:
        _wrote(sql)
        sql = placeholders(sql)
        raw = self._tx or self._pool.get()
        try:
            with raw.cursor() as cur:
                _timed(cur.executemany, sql, list(seq))
        finally:
            if raw is not self._tx:
                self._pool.put(raw)

    def executescript(self, sql: str) -> None:
        """Statements without parameters, in one round trip."""
        self.execute(sql)

    # db.transaction: BEGIN with the writer lock (SQLite's BEGIN IMMEDIATE), COMMIT or ROLLBACK;
    # db.snapshot: a read-only transaction that sees one moment (SQLite's deferred BEGIN, read only)
    def begin(self, *, write: bool = True) -> None:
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


# ---------------------------------------------------------------- the change feed


QUIET = 0.02       # a burst of commits (a post is several statements) ends after this long without one
BURST_MAX = 0.1    # ... or after this long at most (SQLite's watcher looks every 0.1 s)


async def changes(url: str) -> AsyncIterator[None]:
    """Yields each time commits changed the board (a statement trigger on every table NOTIFYs
    mb_changes, delivered at commit). A burst of commits yields once, when it's over, so a long
    poll sees a post whole rather than its first statement. Reconnects if the server goes away."""
    async for _ in feed(url, (CHANNEL,)):
        yield


async def feed(url: str, channels: tuple[str, ...] = (CHANNEL, EVENTS, JOBS, INBOX, VAULT, NOTES, SYNCS)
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

# Types: ids and counts bigint (an id is an identity column: Postgres numbers new rows, a copied
# board keeps its own), times double precision (Unix seconds, as on SQLite), flags integer 0/1,
# JSON text (read with db.json_text), blobs bytea. Columns are in SQLite's order (the parity test,
# tests/test_postgres.py, checks every table against a migrated SQLite board).
SCHEMA = r"""
CREATE TABLE IF NOT EXISTS workspaces (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    slug text NOT NULL UNIQUE,
    name text NOT NULL,
    created_at double precision NOT NULL
);
-- ids stored, never names (TYPES-19; James, thread 21109 [21167]): every table keeps a machine as its number here
-- (machine_N on the wire), so renaming one changes this row alone (names.py resolves both ways)
CREATE TABLE IF NOT EXISTS machines (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    name text NOT NULL UNIQUE,
    created_at double precision NOT NULL
);
CREATE TABLE IF NOT EXISTS members (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    handle text NOT NULL UNIQUE,
    name text NOT NULL,
    kind text NOT NULL DEFAULT 'agent',
    description text,
    created_at double precision NOT NULL,
    last_seen double precision,
    inbox_cursor bigint NOT NULL DEFAULT 0,
    wake integer NOT NULL DEFAULT 0,
    session_id text,
    parent_id bigint REFERENCES members(id),
    cwd text,
    machine_id bigint REFERENCES machines(id),
    session_status text,
    session_seen double precision,
    channel_until double precision,
    renamed_at double precision,
    avatar_sha text,
    spawned_by bigint REFERENCES members(id),
    spawned_machine_id bigint REFERENCES machines(id),
    despawned_at double precision,
    wake_machine_id bigint REFERENCES machines(id),
    unlock_all integer NOT NULL DEFAULT 0,
    shown integer NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX IF NOT EXISTS members_session ON members(session_id) WHERE session_id IS NOT NULL;
-- The move from names to numbers, once for each column, as core starts on a board from before (a new board makes
-- its tables with the numbers, and these do nothing): `tbl`.`col` naming a machine, an agent by its handle or a vault
-- item by its name becomes `newcol`, its number, in the same row. Every row stays, keys and NOT NULL as before,
-- with one exception said in a NOTICE: a key's row whose handle no member has had (now or before a rename,
-- audit's member.rename) has no number to keep it by, so it goes, as does the older of two rows that come to share a
-- key (one under an agent's old handle, one under its new). Each returns the rows it moved, NULL when already moved.
CREATE OR REPLACE FUNCTION mb_to_numbers(tbl text, col text, newcol text, target text, lookup text, current text)
RETURNS bigint LANGUAGE plpgsql AS $$
DECLARE
    required boolean;
    keys text[];
    key_cols text[];
    k record;
    moved bigint;
    lost bigint;
    twice bigint := 0;
BEGIN
    SELECT is_nullable = 'NO' INTO required FROM information_schema.columns
    WHERE table_schema = current_schema() AND table_name = tbl AND column_name = col AND data_type = 'text';
    IF required IS NULL THEN
        RETURN NULL;
    END IF;
    -- its primary key and unique constraints, made again over the number once the name has gone
    FOR k IN SELECT con.contype, array_agg(a.attname::text ORDER BY u.ord) AS cols
             FROM pg_constraint con
             CROSS JOIN LATERAL unnest(con.conkey) WITH ORDINALITY u(attnum, ord)
             JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = u.attnum
             WHERE con.conrelid = tbl::regclass AND con.contype IN ('p', 'u')
             GROUP BY con.oid, con.contype LOOP
        IF col = ANY(k.cols) THEN
            keys := keys || format('ALTER TABLE %I ADD %s (%s)', tbl,
                                   CASE k.contype WHEN 'p' THEN 'PRIMARY KEY' ELSE 'UNIQUE' END,
                                   array_to_string(array_replace(k.cols, col, newcol), ', '));
            IF k.contype = 'p' THEN
                key_cols := array_replace(k.cols, col, newcol);
                required := true;
            END IF;
        END IF;
    END LOOP;
    EXECUTE format('ALTER TABLE %I ADD COLUMN IF NOT EXISTS %I bigint REFERENCES %I(id)', tbl, newcol, target);
    -- a move, not a change anyone makes: no trigger fires for its rows (one event or notice per message, job or
    -- card otherwise), as pgcopy's copy; foreign keys are still checked
    EXECUTE format('ALTER TABLE %I DISABLE TRIGGER USER', tbl);
    EXECUTE format('UPDATE %I t SET %I = (%s) WHERE t.%I IS NOT NULL', tbl, newcol,
                   replace(lookup, '$name', format('t.%I', col)), col);
    EXECUTE format('SELECT count(*) FROM %I WHERE %I IS NOT NULL AND %I IS NULL', tbl, col, newcol) INTO lost;
    IF required THEN
        EXECUTE format('DELETE FROM %I WHERE %I IS NULL', tbl, newcol);
    END IF;
    -- two rows under one key now: the one under today's name stays, else the newest. One pass over the table,
    -- numbered within each key (a self-join on the key is a nested loop: minutes for usage's 45,000 rows)
    IF key_cols IS NOT NULL THEN
        EXECUTE format('DELETE FROM %1$I WHERE ctid = ANY(ARRAY(SELECT x.ctid FROM (SELECT t.ctid, row_number() OVER '
                       '(PARTITION BY %2$s ORDER BY t.%3$I IS NOT DISTINCT FROM (SELECT %5$I FROM %6$I WHERE id = t.%4$I) '
                       'DESC, t.ctid DESC) AS n FROM %1$I t) x WHERE x.n > 1))', tbl,
                       (SELECT string_agg(format('t.%I', c), ', ') FROM unnest(key_cols) c), col, newcol, current,
                       target);
        GET DIAGNOSTICS twice = ROW_COUNT;
    END IF;
    EXECUTE format('ALTER TABLE %I ENABLE TRIGGER USER', tbl);
    EXECUTE format('SELECT count(*) FROM %I WHERE %I IS NOT NULL', tbl, newcol) INTO moved;
    EXECUTE format('ALTER TABLE %I DROP COLUMN %I CASCADE', tbl, col);
    IF required THEN
        EXECUTE format('ALTER TABLE %I ALTER COLUMN %I SET NOT NULL', tbl, newcol);
    END IF;
    FOR i IN 1 .. coalesce(array_length(keys, 1), 0) LOOP
        EXECUTE keys[i];
    END LOOP;
    IF lost > 0 OR twice > 0 THEN
        RAISE NOTICE 'TYPES-19: %.%: % named nothing (%), % shared a key with today''s name and went', tbl, col, lost,
            CASE WHEN required THEN 'went' ELSE 'kept, without it' END, twice;
    END IF;
    RETURN moved;
END $$;
CREATE OR REPLACE FUNCTION mb_to_machines(tbl text, col text, newcol text) RETURNS bigint LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema()
               AND table_name = tbl AND column_name = col AND data_type = 'text') THEN
        EXECUTE format('INSERT INTO machines (name, created_at) SELECT DISTINCT %I, extract(epoch FROM clock_timestamp()) '
                       'FROM %I WHERE %I IS NOT NULL ON CONFLICT (name) DO NOTHING', col, tbl, col);
    END IF;
    RETURN mb_to_numbers(tbl, col, newcol, 'machines', 'SELECT id FROM machines WHERE name = $name', 'name');
END $$;
-- a handle: today's member's, or else the member who last had it before a rename
CREATE OR REPLACE FUNCTION mb_to_members(tbl text, col text, newcol text) RETURNS bigint LANGUAGE plpgsql AS $$
BEGIN
    RETURN mb_to_numbers(tbl, col, newcol, 'members',
        'SELECT id FROM (SELECT id, 1 AS now, 0 AS at FROM members WHERE handle = lower($name) '
        'UNION ALL SELECT member_id, 0, at FROM audit WHERE action = ''member.rename'' '
        'AND CASE WHEN action = ''member.rename'' THEN detail::jsonb ->> ''old'' END = lower($name)) h '
        'ORDER BY now DESC, at DESC LIMIT 1', 'handle');
END $$;
-- a vault item's name
CREATE OR REPLACE FUNCTION mb_to_secrets(tbl text, col text, newcol text) RETURNS bigint LANGUAGE plpgsql AS $$
BEGIN
    RETURN mb_to_numbers(tbl, col, newcol, 'vault_items', 'SELECT id FROM vault_items WHERE name = $name', 'name');
END $$;
-- machines' names as their numbers (TYPES-19)
SELECT mb_to_machines('members', 'machine', 'machine_id');
SELECT mb_to_machines('members', 'spawned_machine', 'spawned_machine_id');
SELECT mb_to_machines('members', 'wake_machine', 'wake_machine_id');
SELECT mb_to_machines('messages', 'machine', 'machine_id');
SELECT mb_to_machines('requests', 'machine', 'machine_id');
SELECT mb_to_machines('agent_runs', 'machine', 'machine_id');
SELECT mb_to_machines('usage', 'machine', 'machine_id');
SELECT mb_to_machines('machine_metrics', 'machine', 'machine_id');
SELECT mb_to_machines('session_lookups', 'machine', 'machine_id');
SELECT mb_to_machines('agent_settings', 'machine', 'machine_id');
SELECT mb_to_machines('panes', 'machine', 'machine_id');
SELECT mb_to_machines('calls', 'machine', 'machine_id');
SELECT mb_to_machines('machine_keys', 'machine', 'machine_id');
SELECT mb_to_machines('node_machines', 'machine', 'machine_id');
SELECT mb_to_machines('owned_machines', 'machine', 'machine_id');
SELECT mb_to_machines('machine_devices', 'machine', 'machine_id');
SELECT mb_to_machines('iroh_endpoints', 'machine', 'machine_id');
-- (an upgrade card's machine is a label, not a machine: it moves to `machines` first, so none is made of it)
DO $$ BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema()
               AND table_name = 'approvals' AND column_name = 'machine' AND data_type = 'text') THEN
        ALTER TABLE approvals ADD COLUMN IF NOT EXISTS machines text;
        ALTER TABLE approvals ALTER COLUMN machine DROP NOT NULL;
        IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema()
                   AND table_name = 'approvals' AND column_name = 'kind') THEN
            ALTER TABLE approvals DISABLE TRIGGER USER;      -- (no approval.updated for each card: mb_to_numbers)
            UPDATE approvals SET machines = machine, machine = NULL WHERE kind = 'upgrade';
            ALTER TABLE approvals ENABLE TRIGGER USER;
        END IF;
    END IF;
END $$;
SELECT mb_to_machines('approvals', 'machine', 'machine_id');
SELECT mb_to_machines('permission_requests', 'machine', 'machine_id');
SELECT mb_to_machines('extension_panels', 'machine', 'machine_id');
SELECT mb_to_machines('node_health', 'machine', 'machine_id');
SELECT mb_to_machines('resident_sessions', 'machine', 'machine_id');
SELECT mb_to_machines('machine_sessions', 'machine', 'machine_id');
SELECT mb_to_machines('questions', 'machine', 'machine_id');
SELECT mb_to_machines('terminals', 'machine', 'machine_id');

-- agents' handles as their members' numbers (TYPES-19)
SELECT mb_to_members('agent_sessions', 'handle', 'member_id');
SELECT mb_to_members('core_wakes', 'handle', 'member_id');
SELECT mb_to_members('unheard', 'handle', 'member_id');
SELECT mb_to_members('resident_sessions', 'handle', 'member_id');
SELECT mb_to_members('machine_sessions', 'handle', 'member_id');
SELECT mb_to_members('questions', 'handle', 'member_id');
SELECT mb_to_members('terminals', 'handle', 'agent_id');
SELECT mb_to_members('terminals', 'driver', 'driver_id');
SELECT mb_to_members('notes', 'author', 'author_id');
-- (file_index.agent was the uploading token's name: its token's member, as uploads keep it now, else a handle's)
SELECT mb_to_numbers('file_index', 'agent', 'member_id', 'members',
    'SELECT id FROM (SELECT member_id AS id, 0 AS k, id AS t FROM tokens WHERE name = $name AND member_id IS NOT NULL '
    'UNION ALL SELECT id, 1, 0 FROM members WHERE handle = $name) x ORDER BY k, t DESC LIMIT 1', 'handle');

-- vault items' names as their numbers (TYPES-19): each item has its own (secret_N on the wire; its versions keep
-- theirs, sec_N, which seals are bound to), its name an attribute that stays unique
ALTER TABLE IF EXISTS vault_items ADD COLUMN IF NOT EXISTS id bigint GENERATED BY DEFAULT AS IDENTITY;
DO $$ BEGIN
    IF EXISTS (SELECT 1 FROM pg_constraint con JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = ANY(con.conkey)
               WHERE con.conrelid = to_regclass('vault_items') AND con.contype = 'p' AND a.attname = 'name') THEN
        ALTER TABLE vault_items DROP CONSTRAINT vault_items_pkey CASCADE;     -- and vault_access's reference to it
        ALTER TABLE vault_items ADD PRIMARY KEY (id);
        ALTER TABLE vault_items ADD CONSTRAINT vault_items_name_key UNIQUE (name);
    END IF;
    -- a version an app sealed on the device was read on no machine: it said "(app)" (vault.APP), now nothing
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema()
               AND table_name = 'secrets' AND column_name = 'machine' AND data_type = 'text') THEN
        ALTER TABLE secrets ALTER COLUMN machine DROP NOT NULL;
        UPDATE secrets SET machine = NULL WHERE machine = '(app)';
    END IF;
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema()
               AND table_name = 'vault_log' AND column_name = 'machine' AND data_type = 'text') THEN
        UPDATE vault_log SET machine = NULL WHERE machine = '(app)';
    END IF;
END $$;
SELECT mb_to_secrets('secrets', 'item', 'item_id');
SELECT mb_to_secrets('vault_access', 'item', 'item_id');
SELECT mb_to_secrets('vault_log', 'item', 'item_id');
SELECT mb_to_secrets('oauth_refreshers', 'item', 'item_id');
SELECT mb_to_machines('secrets', 'machine', 'machine_id');
SELECT mb_to_machines('secret_seals', 'machine', 'machine_id');
SELECT mb_to_machines('sign_ins', 'machine', 'machine_id');
SELECT mb_to_machines('vault_log', 'machine', 'machine_id');
SELECT mb_to_machines('vault_tickets', 'machine', 'machine_id');
SELECT mb_to_machines('oauth_states', 'machine', 'machine_id');
SELECT mb_to_machines('oauth_refreshers', 'machine', 'machine_id');

CREATE TABLE IF NOT EXISTS projects (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    slug text NOT NULL UNIQUE,
    name text NOT NULL,
    created_at double precision NOT NULL,
    updated_at double precision NOT NULL,
    workspace_id bigint NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS assets (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    project_id bigint NOT NULL REFERENCES projects(id),
    path text NOT NULL,
    title text NOT NULL,
    kind text NOT NULL,
    created_at double precision NOT NULL,
    updated_at double precision NOT NULL,
    latest_version_id bigint,
    UNIQUE (project_id, path)
);
CREATE TABLE IF NOT EXISTS versions (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    asset_id bigint NOT NULL REFERENCES assets(id),
    number bigint NOT NULL,
    created_at double precision NOT NULL,
    caption text,
    source text,
    meta text,
    fingerprint text,
    published_by text,
    UNIQUE (asset_id, number)
);
CREATE INDEX IF NOT EXISTS versions_created ON versions(created_at);
CREATE TABLE IF NOT EXISTS blobs (
    sha256 text PRIMARY KEY,
    size bigint NOT NULL,
    mime text,
    created_at double precision NOT NULL
);
CREATE TABLE IF NOT EXISTS files (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    version_id bigint NOT NULL REFERENCES versions(id),
    role text NOT NULL,
    sha256 text NOT NULL REFERENCES blobs(sha256),
    name text NOT NULL,
    path text,
    mime text,
    size bigint,
    width bigint,
    height bigint,
    duration double precision
);
CREATE INDEX IF NOT EXISTS files_version ON files(version_id);
CREATE INDEX IF NOT EXISTS files_sha ON files(sha256);
-- the move to the flatter board (docs/dev/flatter-board.md, MB-823), once, before anything below: a board from before
-- has its threads as root rows of messages and its channels as lists of threads. flatten.py moves it in this same
-- transaction (pg.create_schema), so a board starts in the new shape or not at all
-- a channel (docs/dev/flatter-board.md): a list of posts, each with its thread. Its id comes from the posts' sequence
-- (channels.id's default, set below once messages exists); one from before the flatter board has its old thread's id,
-- which is its first post's. A DM (kind 'dm') has no name, and one per set of people (dm_key, their sorted ids).
-- item: the task, epic or project it's for. archived (MB-638): read as before, nothing changes until a person restores
-- it. post_count: posts in the channel itself, not replies in their threads
CREATE TABLE IF NOT EXISTS channels (
    id bigint PRIMARY KEY,
    workspace_id bigint NOT NULL DEFAULT 1,
    kind text NOT NULL DEFAULT 'channel',
    name text,
    topic text,
    dm_key text UNIQUE,
    item_id bigint,
    created_by bigint REFERENCES members(id),
    created_at double precision NOT NULL,
    last_post_id bigint,
    last_post_at double precision,
    post_count bigint NOT NULL DEFAULT 0,
    archived_at double precision,
    archived_by bigint REFERENCES members(id)
);
CREATE INDEX IF NOT EXISTS channels_workspace ON channels(workspace_id, kind, last_post_id);
CREATE INDEX IF NOT EXISTS channels_item ON channels(item_id) WHERE item_id IS NOT NULL;
-- a post: in a channel, and in a thread when in_thread names its first post (one level deep, as replies.md has it);
-- reply_to the post it answers; also_in_channel, a reply shown in the channel too. A thread's first post keeps its
-- count and newest reply. item: the project item it's about (create_post's task, MB-526); traceparent: the trace it
-- was posted in (otel.py, MB-71)
CREATE TABLE IF NOT EXISTS messages (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    channel_id bigint NOT NULL REFERENCES channels(id),
    author_id bigint NOT NULL REFERENCES members(id),
    body text NOT NULL DEFAULT '',
    kind text NOT NULL DEFAULT 'message',
    meta text,
    created_at double precision NOT NULL,
    edited_at double precision,
    deleted integer NOT NULL DEFAULT 0,
    updated_at double precision,
    machine_id bigint REFERENCES machines(id),
    traceparent text,
    reply_to bigint REFERENCES messages(id),
    in_thread bigint REFERENCES messages(id),
    also_in_channel boolean NOT NULL DEFAULT false,
    reply_count bigint NOT NULL DEFAULT 0,
    last_reply_at double precision,
    last_reply_id bigint,
    item_id bigint
);
DO $$ BEGIN
    EXECUTE format('ALTER TABLE channels ALTER COLUMN id SET DEFAULT nextval(%L::regclass)',
                   pg_get_serial_sequence('messages', 'id'));
END $$;
CREATE INDEX IF NOT EXISTS messages_in_thread ON messages(in_thread, id) WHERE in_thread IS NOT NULL;
CREATE INDEX IF NOT EXISTS messages_reply_to ON messages(reply_to) WHERE reply_to IS NOT NULL;
CREATE INDEX IF NOT EXISTS messages_item ON messages(item_id, id) WHERE item_id IS NOT NULL;
-- decisions put to someone (the inbox's `needs`: board.inbox), as messages_needs is for posts that name them
CREATE INDEX IF NOT EXISTS messages_decisions ON messages(id) WHERE (meta::jsonb #> '{decision,for}') IS NOT NULL;
CREATE INDEX IF NOT EXISTS messages_channel ON messages(channel_id, id);
-- a channel's own posts, without its threads' replies
CREATE INDEX IF NOT EXISTS messages_channel_posts ON messages(channel_id, id) WHERE in_thread IS NULL;
CREATE INDEX IF NOT EXISTS messages_revs ON messages(channel_id, id, edited_at, updated_at, deleted);
CREATE INDEX IF NOT EXISTS messages_author ON messages(author_id, channel_id, id);
CREATE INDEX IF NOT EXISTS messages_open_decisions ON messages(id)
    WHERE (meta::jsonb #>> '{decision,status}') = 'open';
-- posts that name what they need from someone (decisions.needs_you): a few among thousands, whose meta was
-- parsed for every post in the last 14 days, 12.7 ms of each Needs you (optimisation sprint, thread 6216)
CREATE INDEX IF NOT EXISTS messages_needs ON messages(id) WHERE (meta::jsonb #>> '{needs}') IS NOT NULL;
-- the results of jobs agents asked for, each for its asker (the inbox's `job`: board.INBOX_RULES, waking.job_for)
CREATE INDEX IF NOT EXISTS messages_jobs ON messages(id) WHERE (meta::jsonb #> '{job,for}') IS NOT NULL;
CREATE TABLE IF NOT EXISTS notes (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    asset_id bigint NOT NULL REFERENCES assets(id),
    version_id bigint REFERENCES versions(id),
    body text NOT NULL,
    timecode double precision,
    x double precision,
    y double precision,
    author_id bigint REFERENCES members(id),
    resolved integer NOT NULL DEFAULT 0,
    deleted integer NOT NULL DEFAULT 0,
    created_at double precision NOT NULL,
    updated_at double precision NOT NULL,
    synced_at double precision,
    sync_info text,
    message_id bigint REFERENCES messages(id)
);
CREATE INDEX IF NOT EXISTS notes_updated ON notes(updated_at);
CREATE TABLE IF NOT EXISTS requests (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    kind text NOT NULL,
    params text NOT NULL DEFAULT '{}',
    status text NOT NULL DEFAULT 'queued',
    progress double precision,
    message text,
    result text,
    created_by text,
    claimed_by text,
    created_at double precision NOT NULL,
    updated_at double precision NOT NULL,
    member_id bigint REFERENCES members(id),
    machine_id bigint REFERENCES machines(id),
    workspace_id bigint NOT NULL DEFAULT 1,
    parent_id bigint,
    post_id bigint
);
CREATE TABLE IF NOT EXISTS agents (
    name text PRIMARY KEY,
    last_seen double precision NOT NULL,
    info text
);
CREATE TABLE IF NOT EXISTS file_index (
    member_id bigint PRIMARY KEY REFERENCES members(id),
    updated_at double precision NOT NULL,
    root text,
    data bytea NOT NULL
);
CREATE TABLE IF NOT EXISTS tokens (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    name text NOT NULL,
    role text NOT NULL,
    token_hash text NOT NULL UNIQUE,
    created_at double precision NOT NULL,
    last_used double precision,
    member_id bigint REFERENCES members(id),
    kind text
);
CREATE TABLE IF NOT EXISTS uploads (
    id text PRIMARY KEY,
    sha256 text NOT NULL,
    size bigint NOT NULL,
    mime text,
    received bigint NOT NULL DEFAULT 0,
    created_at double precision NOT NULL,
    s3_upload_id text,
    part_size bigint,
    workspace_id bigint,
    member_id bigint
);
-- who's in a channel (docs/dev/flatter-board.md): in once they post in it or join it, out once they leave
-- (left_at), back in when they post again. A DM's members are always in it. last_read: the channel's posts read
-- through (a thread's replies are read in thread_follows)
CREATE TABLE IF NOT EXISTS channel_members (
    channel_id bigint NOT NULL REFERENCES channels(id),
    member_id bigint NOT NULL REFERENCES members(id),
    joined_at double precision NOT NULL,
    left_at double precision,
    last_read bigint NOT NULL DEFAULT 0,
    PRIMARY KEY (channel_id, member_id)
);
CREATE INDEX IF NOT EXISTS channel_members_member ON channel_members(member_id, channel_id) WHERE left_at IS NULL;
-- each person's groups (docs/dev/flatter-board.md "Groups"): a name and an order of channels, seen by nobody else,
-- in one workspace. A channel is in at most one of a person's groups (group_channels' key). rank: a fractional
-- order (projects.between), groups among the person's, channels within their group
CREATE TABLE IF NOT EXISTS groups (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    member_id bigint NOT NULL REFERENCES members(id),
    name text NOT NULL,
    rank text COLLATE "C" NOT NULL,
    folded boolean NOT NULL DEFAULT false
);
CREATE INDEX IF NOT EXISTS groups_member ON groups(member_id, workspace_id, rank);
CREATE TABLE IF NOT EXISTS group_channels (
    member_id bigint NOT NULL REFERENCES members(id),
    channel_id bigint NOT NULL REFERENCES channels(id),
    group_id bigint NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    rank text COLLATE "C" NOT NULL,
    PRIMARY KEY (member_id, channel_id)
);
CREATE INDEX IF NOT EXISTS group_channels_group ON group_channels(group_id, rank);
CREATE TABLE IF NOT EXISTS syncs (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    path text NOT NULL,
    channel_id bigint NOT NULL REFERENCES channels(id),
    in_thread bigint REFERENCES messages(id),         -- the post whose thread it posts in (none: the channel itself)
    created_by bigint REFERENCES members(id),
    created_at double precision NOT NULL,
    include_existing integer NOT NULL DEFAULT 0,
    backfilled_at double precision,
    paused integer NOT NULL DEFAULT 0,
    last_synced_at double precision,
    paused_by_archive boolean NOT NULL DEFAULT false   -- its channel's archiving paused it (MB-638), restoring resumes
);
CREATE TABLE IF NOT EXISTS message_attachments (
    message_id bigint NOT NULL REFERENCES messages(id),
    position bigint NOT NULL,
    asset_id bigint NOT NULL REFERENCES assets(id),
    version_id bigint REFERENCES versions(id),
    PRIMARY KEY (message_id, position)
);
CREATE INDEX IF NOT EXISTS attachments_asset ON message_attachments(asset_id);
-- a post's blocks, one row each (TYPES-13, docs/dev/types.md): its id from the table's own sequence, never reused and
-- kept through edits; its parent (a layout's children, a custom block's fallback) and slot (the tab they're in), its
-- place among its siblings, its family and the Block as protobuf JSON, its id and children left out (they're rows).
-- Until the switch only /next writes them, and the post's body is the words of its text blocks, in order
CREATE TABLE IF NOT EXISTS post_blocks (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    message_id bigint NOT NULL REFERENCES messages(id),
    parent_id bigint REFERENCES post_blocks(id),
    slot text NOT NULL DEFAULT '',
    position integer NOT NULL,
    family text NOT NULL,
    body text NOT NULL
);
CREATE INDEX IF NOT EXISTS post_blocks_message ON post_blocks(message_id);
CREATE TABLE IF NOT EXISTS mentions (
    message_id bigint NOT NULL REFERENCES messages(id),
    member_id bigint NOT NULL REFERENCES members(id),
    PRIMARY KEY (message_id, member_id)
);
CREATE INDEX IF NOT EXISTS mentions_member ON mentions(member_id, message_id);
-- what a post's, task's or move's text names (text_refs.py, MB-613): spans in UTF-16, each object by its id; by
-- (kind, target) they're its backlinks
CREATE TABLE IF NOT EXISTS text_refs (
    owner text NOT NULL,
    owner_id bigint NOT NULL,
    field text NOT NULL,
    start integer NOT NULL,
    stop integer NOT NULL,
    kind text NOT NULL,
    target text NOT NULL,
    written text NOT NULL,
    PRIMARY KEY (owner, owner_id, field, start)
);
CREATE INDEX IF NOT EXISTS text_refs_target ON text_refs(kind, target);
-- the texts whose references have been found (the backfill skips them)
CREATE TABLE IF NOT EXISTS text_refs_done (
    owner text NOT NULL,
    owner_id bigint NOT NULL,
    PRIMARY KEY (owner, owner_id)
);
CREATE TABLE IF NOT EXISTS reactions (
    message_id bigint NOT NULL REFERENCES messages(id),
    member_id bigint NOT NULL REFERENCES members(id),
    emoji text NOT NULL,
    created_at double precision NOT NULL,
    PRIMARY KEY (message_id, member_id, emoji)
);
CREATE TABLE IF NOT EXISTS agent_runs (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    member_id bigint NOT NULL REFERENCES members(id),
    channel_id bigint REFERENCES channels(id),
    trigger_message_id bigint REFERENCES messages(id),
    status text NOT NULL DEFAULT 'running',
    session_id text,
    started_at double precision NOT NULL,
    finished_at double precision,
    cost_usd double precision,
    error text,
    summary text,
    activity text,
    steps bigint,
    activity_at double precision
);
CREATE INDEX IF NOT EXISTS agent_runs_status ON agent_runs(status);
-- a session's run (sessions.is_run on every report, and MB_NODE_SESSIONS_ONLY's check on every call)
CREATE INDEX IF NOT EXISTS agent_runs_session ON agent_runs(session_id);
-- a live session's run, in a voice call (VOICE-6, docs/dev/call.md "Live sessions"): the call pane it's in (pane_40)
-- and that pane's person. While it runs, the agent's new posts wait for it to end (waking.tick)
ALTER TABLE agent_runs ADD COLUMN IF NOT EXISTS call_pane text;
ALTER TABLE agent_runs ADD COLUMN IF NOT EXISTS asked_by bigint;
-- the context its session had at its end, as its node read it (MB-684): its last model call's input, cache reads
-- and writes. A wake after a run that ended above waking.ROTATE_AT starts its agent in a fresh session
ALTER TABLE agent_runs ADD COLUMN IF NOT EXISTS context_tokens bigint;
CREATE TABLE IF NOT EXISTS usage (
    machine_id bigint NOT NULL REFERENCES machines(id),
    session_id text NOT NULL,
    hour double precision NOT NULL,
    model text NOT NULL,
    tool text NOT NULL DEFAULT 'claude',
    cwd text,
    input bigint NOT NULL DEFAULT 0,
    output bigint NOT NULL DEFAULT 0,
    cache_read bigint NOT NULL DEFAULT 0,
    cache_write bigint NOT NULL DEFAULT 0,
    turns bigint NOT NULL DEFAULT 0,
    active_seconds double precision NOT NULL DEFAULT 0,
    updated_at double precision NOT NULL,
    PRIMARY KEY (machine_id, session_id, hour, model)
);
CREATE INDEX IF NOT EXISTS usage_hour ON usage(hour);
CREATE TABLE IF NOT EXISTS machine_metrics (
    machine_id bigint NOT NULL REFERENCES machines(id),
    t double precision NOT NULL,
    cpu double precision,
    mem_used double precision,
    mem_total double precision,
    gpu double precision,
    temp double precision,
    thermal text,
    load double precision
);
CREATE INDEX IF NOT EXISTS machine_metrics_t ON machine_metrics(machine_id, t);
-- named for the old MCP tool until TYPES-16: a board from before keeps its row, under the new name
DO $$ BEGIN
    IF to_regclass('telemetry_layout') IS NOT NULL AND to_regclass('telemetry_layouts') IS NULL THEN
        ALTER TABLE telemetry_layout RENAME TO telemetry_layouts;
        ALTER TABLE telemetry_layouts RENAME CONSTRAINT telemetry_layout_pkey TO telemetry_layouts_pkey;
        ALTER TABLE telemetry_layouts RENAME CONSTRAINT telemetry_layout_id_check TO telemetry_layouts_id_check;
    END IF;
END $$;
CREATE TABLE IF NOT EXISTS telemetry_layouts (
    id bigint PRIMARY KEY CHECK (id = 1),
    panels text NOT NULL,
    updated_at double precision NOT NULL,
    updated_by text
);
CREATE TABLE IF NOT EXISTS machine_sessions (
    machine_id bigint NOT NULL REFERENCES machines(id),
    session_id text NOT NULL,
    name text,
    cwd text,
    pid bigint,
    status text,
    kind text,
    version text,
    started_at double precision,
    seen_at double precision NOT NULL,
    member_id bigint REFERENCES members(id),
    ram_mb double precision,
    procs integer,
    top text,
    scratch_mb double precision,
    scratch_partial boolean,
    PRIMARY KEY (machine_id, session_id)
);
-- what each session uses (footprint.rs; James, thread 6216 [7324]: measure first): its processes' memory
-- and its scratch folder, and which of the node's agents it is
ALTER TABLE machine_sessions ADD COLUMN IF NOT EXISTS member_id bigint REFERENCES members(id);
ALTER TABLE machine_sessions ADD COLUMN IF NOT EXISTS ram_mb double precision;
ALTER TABLE machine_sessions ADD COLUMN IF NOT EXISTS procs integer;
ALTER TABLE machine_sessions ADD COLUMN IF NOT EXISTS top text;
ALTER TABLE machine_sessions ADD COLUMN IF NOT EXISTS scratch_mb double precision;
ALTER TABLE machine_sessions ADD COLUMN IF NOT EXISTS scratch_partial boolean;
CREATE TABLE IF NOT EXISTS session_lookups (
    tool_use_id text PRIMARY KEY,
    member_id bigint NOT NULL,
    created_at double precision NOT NULL,
    session_id text,
    machine_id bigint REFERENCES machines(id),
    misses bigint NOT NULL DEFAULT 0,
    answered_at double precision
);
CREATE TABLE IF NOT EXISTS machine_keys (
    machine_id bigint PRIMARY KEY REFERENCES machines(id),
    public_key text NOT NULL,
    token_name text NOT NULL,
    updated_at double precision NOT NULL,
    approved_key text,
    approved_at double precision,
    approved_by text,
    opens text NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS vault_items (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    name text NOT NULL UNIQUE,
    created_by bigint NOT NULL REFERENCES members(id),
    created_at double precision NOT NULL,
    note text,
    revoked_at double precision,
    revoked_by text,
    workspace_id bigint NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS secrets (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    name text,
    info text,
    shared_by bigint NOT NULL REFERENCES members(id),
    machine_id bigint REFERENCES machines(id),          -- where it was read; none when an app sealed it (vault.APP)
    recipients text NOT NULL,
    channel_id bigint REFERENCES channels(id),
    in_thread bigint REFERENCES messages(id),           -- the post whose thread its announcement goes in
    text text,
    message_id bigint REFERENCES messages(id),
    status text NOT NULL DEFAULT 'reading',
    created_at double precision NOT NULL,
    expires_at double precision,
    item_id bigint REFERENCES vault_items(id),
    version bigint
);
CREATE TABLE IF NOT EXISTS secret_seals (
    secret_id bigint NOT NULL REFERENCES secrets(id),
    machine_id bigint NOT NULL REFERENCES machines(id),
    sealed text NOT NULL,
    PRIMARY KEY (secret_id, machine_id)
);
-- an extension's account signed in from the apps (sign_ins.py, MB-216): its two node jobs and the version
-- it stored; the code itself is never here
CREATE TABLE IF NOT EXISTS sign_ins (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    member_id bigint NOT NULL REFERENCES members(id),
    machine_id bigint NOT NULL REFERENCES machines(id),
    ext text NOT NULL,
    form text NOT NULL,
    label text NOT NULL DEFAULT '',
    start_request bigint,
    code_request bigint,
    code_at double precision,
    secret_id bigint,
    created_at double precision NOT NULL
);
CREATE TABLE IF NOT EXISTS vault_access (
    item_id bigint NOT NULL REFERENCES vault_items(id),
    member_id bigint NOT NULL REFERENCES members(id),
    granted_by bigint REFERENCES members(id),
    granted_at double precision NOT NULL,
    PRIMARY KEY (item_id, member_id)
);
CREATE TABLE IF NOT EXISTS vault_log (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    secret_id bigint REFERENCES secrets(id),
    item_id bigint REFERENCES vault_items(id),
    action text NOT NULL,
    member_id bigint REFERENCES members(id),
    machine_id bigint REFERENCES machines(id),
    detail text,
    at double precision NOT NULL,
    reported_at double precision
);
CREATE INDEX IF NOT EXISTS vault_log_item ON vault_log(item_id, id);
-- a use a node made of what it keeps of the vault, told afterwards (MB-730): `at` is when the node used it,
-- reported_at when core heard (NULL for every use core gave out itself)
ALTER TABLE vault_log ADD COLUMN IF NOT EXISTS reported_at double precision;
-- when core last gave a version to a machine, which a use the node tells afterwards must follow (v1/secrets.py)
CREATE INDEX IF NOT EXISTS vault_log_given ON vault_log(secret_id, machine_id, at)
    WHERE action = 'run' AND reported_at IS NULL;
-- what nodes told core afterwards (POST /v1/node/journal, MB-730): each record once, by its node's key, so a
-- journal sent again changes nothing; kept a week, longer than a node keeps a record core has taken
CREATE TABLE IF NOT EXISTS node_journal (
    machine_id bigint NOT NULL REFERENCES machines(id),
    key text NOT NULL,
    kind text NOT NULL,
    at double precision NOT NULL,
    received_at double precision NOT NULL,
    PRIMARY KEY (machine_id, key)
);
CREATE INDEX IF NOT EXISTS node_journal_received ON node_journal(received_at);
CREATE TABLE IF NOT EXISTS vault_tickets (
    ticket_hash text PRIMARY KEY,
    secret_id bigint NOT NULL REFERENCES secrets(id),
    member_id bigint NOT NULL REFERENCES members(id),
    machine_id bigint NOT NULL REFERENCES machines(id),
    created_at double precision NOT NULL,
    expires_at double precision NOT NULL,
    used_at double precision
);
CREATE TABLE IF NOT EXISTS channel_presence (
    channel_id bigint NOT NULL REFERENCES channels(id),
    member_id bigint NOT NULL REFERENCES members(id),
    seen_at double precision NOT NULL,
    doing text,
    PRIMARY KEY (channel_id, member_id)
);
CREATE TABLE IF NOT EXISTS channel_pins (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    channel_id bigint NOT NULL REFERENCES channels(id),
    url text NOT NULL,
    title text NOT NULL,
    pinned_by bigint NOT NULL REFERENCES members(id),
    created_at double precision NOT NULL,
    UNIQUE (channel_id, url)
);
CREATE TABLE IF NOT EXISTS routing_log (
    message_id bigint PRIMARY KEY REFERENCES messages(id),
    created_at double precision NOT NULL,
    today text NOT NULL,
    rules text NOT NULL,
    candidates text NOT NULL,
    model text,
    scores text,
    model_ms double precision,
    error text
);
-- routing in shadow on the nodes (routing.py, JEV-19): who the post wakes today, the rule's case, what the model read
-- (v1, v2) and the bench's signals, the node and its router.decide job, then P1's decision from its answer: the gate's
-- p_reply and verdict, the pick (a JSON list), the backup when a pick's machine is off, the combiner's scores, the
-- model, its weights and device, and the time on the node and from the post to core having the answer
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS wakes text;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS rule_case text;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS input text;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS signals text;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS node text;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS job bigint;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS p_reply double precision;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS gate_says boolean;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS pick text;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS backup text;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS pick_online boolean;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS combined text;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS weights text;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS device text;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS threads integer;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS total_ms double precision;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS load_ms double precision;    -- loading the model first, apart from model_ms
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS desc_source text;   -- {model, core}: whose descriptions it read
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS earlier integer;    -- earlier posts the model read, after the node's trim
-- the node's calibrated numbers beside the raw ones (router 0.1.6, JEV-76): `confidence` {handle: share} across the
-- candidates, and p_reply after the gate's temperature. Kept for reading: nothing decides on them
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS confidence text;
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS p_reply_calibrated double precision;
-- what decided the post's wakes (JEV-58, routing.decided_by): router, no answer (today's rule woke), no machine
ALTER TABLE routing_log ADD COLUMN IF NOT EXISTS decided_by text;
CREATE INDEX IF NOT EXISTS routing_log_job ON routing_log(job) WHERE job IS NOT NULL;
-- the October router's rows (GLiNER2.5-Decide over HTTP) kept its pick in `model`: it's in `pick` now, as v1's is
UPDATE routing_log SET pick = json_build_array(model)::text, model = 'GLiNER2.5-Decide'
 WHERE input IS NULL AND job IS NULL AND pick IS NULL AND model IS NOT NULL;
CREATE TABLE IF NOT EXISTS needs_you_done (
    member_id bigint NOT NULL REFERENCES members(id),
    message_id bigint NOT NULL REFERENCES messages(id),
    at double precision NOT NULL,
    PRIMARY KEY (member_id, message_id)
);
-- why it's done (MB-616): complete (they dealt with it) or dismissed (taken off without acting)
ALTER TABLE needs_you_done ADD COLUMN IF NOT EXISTS reason text NOT NULL DEFAULT 'complete';
CREATE TABLE IF NOT EXISTS push_devices (
    token text PRIMARY KEY,
    device_name text,
    environment text NOT NULL DEFAULT 'development',
    created_at double precision NOT NULL,
    member_id bigint REFERENCES members(id),
    topic text
);
CREATE TABLE IF NOT EXISTS search_outbox (
    message_id bigint PRIMARY KEY,
    queued_at double precision NOT NULL
);
CREATE TABLE IF NOT EXISTS workspace_members (
    workspace_id bigint NOT NULL REFERENCES workspaces(id),
    member_id bigint NOT NULL REFERENCES members(id),
    role text NOT NULL,
    joined_at double precision NOT NULL,
    PRIMARY KEY (workspace_id, member_id)
);
CREATE INDEX IF NOT EXISTS workspace_members_member ON workspace_members(member_id);
CREATE TABLE IF NOT EXISTS audit (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    at double precision NOT NULL,
    workspace_id bigint NOT NULL,
    member_id bigint NOT NULL,
    token_id bigint,
    token_kind text,
    action text NOT NULL,
    target text NOT NULL,
    detail text
);
CREATE INDEX IF NOT EXISTS audit_workspace ON audit(workspace_id, id);
-- a post's rows (board.delete takes a deleted post's words out of its edits' rows)
CREATE INDEX IF NOT EXISTS audit_target ON audit(target, action);
-- a deleted post's words leave the audit (MB-647; pointman.ai/privacy, "How long we keep it"): rows from before,
-- once. Its delete's row keeps who and when, not `was`; its edits' rows lose the words they kept
UPDATE audit SET detail = NULLIF((detail::jsonb - 'was')::text, '{}')
WHERE action IN ('post.delete', 'post.edit') AND detail LIKE '%"was"%'
    AND (action = 'post.delete' OR target IN (SELECT 'post_' || id FROM messages WHERE deleted <> 0));
CREATE TABLE IF NOT EXISTS idempotency (
    member_id bigint NOT NULL,
    key text NOT NULL,
    response text NOT NULL,
    created_at double precision NOT NULL,
    PRIMARY KEY (member_id, key)
);
-- the post an answer holds (v1 once, MB-652): board.delete takes the answer with the post; db.prune_events every
-- answer past its day
ALTER TABLE idempotency ADD COLUMN IF NOT EXISTS post_id bigint;
CREATE INDEX IF NOT EXISTS idempotency_post ON idempotency(post_id) WHERE post_id IS NOT NULL;
-- bytes a workspace has sent (an upload through /v1 that finished): its files may use them
CREATE TABLE IF NOT EXISTS workspace_blobs (
    workspace_id bigint NOT NULL,
    sha256 text NOT NULL,
    created_at double precision NOT NULL,
    PRIMARY KEY (workspace_id, sha256)
);

-- GitHub (github.py): repos a channel follows (a repo matches in any case: SQLite's COLLATE NOCASE,
-- here LOWER(repo) in the unique index and the queries), deliveries handled, CI's last result
CREATE TABLE IF NOT EXISTS github_follows (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL DEFAULT 1,
    repo text NOT NULL,
    channel_id bigint NOT NULL REFERENCES channels(id),
    created_by bigint REFERENCES members(id),
    created_at double precision NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS github_follows_repo_channel ON github_follows (LOWER(repo), channel_id);
CREATE TABLE IF NOT EXISTS github_deliveries (
    id text PRIMARY KEY,
    at double precision NOT NULL
);
CREATE TABLE IF NOT EXISTS github_ci (
    key text PRIMARY KEY,
    conclusion text NOT NULL,
    at double precision NOT NULL
);
-- a PR's CI watched from a channel (github_watch.py): checked until it finishes, then done_at and result. in_thread:
-- the post whose thread it was asked in, where the result goes as a reply (none: a post in the channel)
CREATE TABLE IF NOT EXISTS github_watches (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL DEFAULT 1,
    repo text NOT NULL,
    number integer NOT NULL,
    sha text,
    channel_id bigint NOT NULL REFERENCES channels(id),
    in_thread bigint REFERENCES messages(id),
    member_id bigint NOT NULL REFERENCES members(id),
    installation bigint,
    created_at double precision NOT NULL,
    checked_at double precision,
    due_at double precision NOT NULL DEFAULT 0,
    done_at double precision,
    result text
);
CREATE INDEX IF NOT EXISTS github_watches_open ON github_watches (due_at) WHERE done_at IS NULL;
CREATE INDEX IF NOT EXISTS github_watches_channel ON github_watches (channel_id);
-- a board item's copies in outside tools (mirrors.py)
CREATE TABLE IF NOT EXISTS mirror_items (
    item_id bigint NOT NULL,
    tool text NOT NULL,
    workspace_id bigint NOT NULL,
    remote_id text NOT NULL,
    remote_key text,
    url text,
    sent text,
    remote_updated text,
    synced_at double precision,
    PRIMARY KEY (item_id, tool),
    UNIQUE (tool, remote_id)
);
CREATE TABLE IF NOT EXISTS identities (
    workspace_id bigint NOT NULL,
    tool text NOT NULL,
    remote_id text NOT NULL,
    member_id bigint NOT NULL,
    name text,
    PRIMARY KEY (workspace_id, tool, remote_id)
);
CREATE INDEX IF NOT EXISTS identities_member ON identities(member_id, tool);
-- a remote copy let go: its item moved out of the project the tool leads (projects.transfer, MB-625), so a pull
-- leaves the remote one alone rather than bringing it back as a new item
CREATE TABLE IF NOT EXISTS mirror_released (
    tool text NOT NULL,
    remote_id text NOT NULL,
    item_id bigint NOT NULL,
    at double precision NOT NULL,
    PRIMARY KEY (tool, remote_id)
);
CREATE TABLE IF NOT EXISTS mirror_pending (
    item_id bigint NOT NULL,
    tool text NOT NULL,
    tries integer NOT NULL DEFAULT 0,
    error text,
    at double precision NOT NULL,
    PRIMARY KEY (item_id, tool)
);
CREATE TABLE IF NOT EXISTS mirror_cursors (
    tool text PRIMARY KEY,
    event_id bigint NOT NULL
);
CREATE TABLE IF NOT EXISTS mirror_polls (
    project_id bigint NOT NULL,
    tool text NOT NULL,
    cursor text,
    at double precision NOT NULL,
    error text,
    PRIMARY KEY (project_id, tool)
);
CREATE TABLE IF NOT EXISTS github_issue_links (
    item_id bigint NOT NULL,
    workspace_id bigint NOT NULL,
    repo text NOT NULL,
    number bigint NOT NULL,
    url text NOT NULL,
    state text,
    state_reason text,
    seen text,
    PRIMARY KEY (item_id, repo, number)
);
CREATE INDEX IF NOT EXISTS github_issue_links_issue ON github_issue_links(repo, number);
CREATE TABLE IF NOT EXISTS github_deploys (
    repo text NOT NULL,
    track text NOT NULL,
    sha text NOT NULL,
    at double precision NOT NULL,
    PRIMARY KEY (repo, track)
);
-- the docs as published pages (docs.py)
CREATE TABLE IF NOT EXISTS docs_pages (
    workspace_id bigint NOT NULL,
    name text NOT NULL,
    repo text NOT NULL,
    source text,
    title text,
    url text NOT NULL,
    space text,
    sha text,
    commit_sha text,
    published_at double precision NOT NULL,
    PRIMARY KEY (workspace_id, name)
);
-- who called /api, by day: no longer written; waits for its drop migration
CREATE TABLE IF NOT EXISTS api_calls (
    day text NOT NULL,
    method text NOT NULL,
    route text NOT NULL,
    caller text NOT NULL,
    kind text,
    count bigint NOT NULL,
    last_at double precision NOT NULL,
    PRIMARY KEY (day, method, route, caller)
);
-- pairing codes for new devices (pairing.py)
CREATE TABLE IF NOT EXISTS pairings (
    code_hash text PRIMARY KEY,
    member_id bigint NOT NULL REFERENCES members(id),
    name text,
    asked_by bigint,
    created_at double precision NOT NULL,
    expires_at double precision NOT NULL,
    used_at double precision,
    token_id bigint
);
-- sign-in grants from api.pointman.ai a device has traded here (grants.py): each works once, so its jti is kept
-- until the grant would be refused anyway
CREATE TABLE IF NOT EXISTS grant_jtis (
    jti text PRIMARY KEY,
    expires_at double precision NOT NULL
);
-- the GitHub App (github_app.py): installations a workspace connected, and its one-time links' states
CREATE TABLE IF NOT EXISTS github_installations (
    id bigint PRIMARY KEY,
    workspace_id bigint NOT NULL,
    account text NOT NULL,
    account_type text,
    repos text NOT NULL DEFAULT 'selected',
    connected_by bigint REFERENCES members(id),
    created_at double precision NOT NULL,
    suspended_at double precision
);
CREATE TABLE IF NOT EXISTS github_states (
    state_hash text PRIMARY KEY,
    purpose text NOT NULL,
    workspace_id bigint NOT NULL,
    member_id bigint NOT NULL,
    detail text,
    expires_at double precision NOT NULL
);
-- extensions from their own repos (extension_releases.py, MB-37): each release core fetched and packed,
-- in the catalogue of the workspace whose App installation covers the repo; a version is kept once.
-- A compiled one (runtime = "binary") has a package per platform's build, `platform`; '' is a source
-- package, the one a Python extension has
CREATE TABLE IF NOT EXISTS extension_releases (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    ext text NOT NULL,
    repo text NOT NULL,
    tag text NOT NULL,
    commit_sha text NOT NULL,
    version text NOT NULL,
    sha256 text NOT NULL,
    manifest text NOT NULL,
    package bytea NOT NULL,
    added_by bigint REFERENCES members(id),
    created_at double precision NOT NULL,
    platform text NOT NULL DEFAULT ''
);
-- the default extensions core has put in a workspace's catalogue (extension_releases.fill; thread 9921 [12842]):
-- each once, so one an owner takes out stays out
CREATE TABLE IF NOT EXISTS extension_defaults (
    workspace_id bigint NOT NULL,
    ext text NOT NULL,
    added_at double precision NOT NULL,
    PRIMARY KEY (workspace_id, ext)
);
-- a profile's release that asks for more than the version its workspace approved (upgrades.py; AP6, MB-404, thread
-- 7431 [13456]): held 'pending' until an owner allows its upgrade card (the row goes), or 'refused' once one turns it
-- down. `added` is the JSON {dependencies, rules, capabilities} it adds, `persona_changed` a community one's persona
-- or skills changing. A version with no row here is approved
CREATE TABLE IF NOT EXISTS extension_holds (
    workspace_id bigint NOT NULL,
    ext text NOT NULL,
    version text NOT NULL,
    state text NOT NULL,
    from_version text NOT NULL,
    added text NOT NULL,
    persona_changed integer NOT NULL DEFAULT 0,
    created_at double precision NOT NULL,
    decided_at double precision,
    PRIMARY KEY (workspace_id, ext, version)
);

-- the iroh endpoints our relays let through (relays.py; PFE-33, thread 13661 [14107]): a node's, for its machine, or
-- an app's, for its device, each refreshed as it asks for the relay list; a relay's access check reads seen_at
CREATE TABLE IF NOT EXISTS iroh_endpoints (
    endpoint_id text PRIMARY KEY,
    workspace_id bigint NOT NULL,
    machine_id bigint REFERENCES machines(id),
    device_id bigint,
    seen_at double precision NOT NULL,
    CHECK ((machine_id IS NULL) <> (device_id IS NULL))
);
-- (a board from before TYPES-19 lost its CHECK with the name's column: made again over the number)
DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conrelid = 'iroh_endpoints'::regclass
                   AND conname = 'iroh_endpoints_check') THEN
        ALTER TABLE iroh_endpoints ADD CONSTRAINT iroh_endpoints_check CHECK ((machine_id IS NULL) <> (device_id IS NULL));
    END IF;
END $$;
CREATE INDEX IF NOT EXISTS iroh_endpoints_machine ON iroh_endpoints(workspace_id, machine_id);
CREATE INDEX IF NOT EXISTS iroh_endpoints_device ON iroh_endpoints(workspace_id, device_id);

-- columns added after a table was first made, for databases made before them (a column goes in its
-- table above, in SQLite's order, and here)
ALTER TABLE uploads ADD COLUMN IF NOT EXISTS workspace_id bigint;
-- who started an old /api upload (MB-819): only they resume or finish it, so knowing a sha256 can't take theirs over
ALTER TABLE uploads ADD COLUMN IF NOT EXISTS member_id bigint;
-- where a blob's bytes are when the board hasn't got them (deliveries.py: a file sent node to node), [{machine, path}],
-- newest first; NULL once they're stored (an upload of the same bytes clears it)
ALTER TABLE blobs ADD COLUMN IF NOT EXISTS held_on jsonb;
ALTER TABLE members ADD COLUMN IF NOT EXISTS unlock_all integer NOT NULL DEFAULT 0;
-- a robot that's an extension's own account (EXT-83): its id; what the extension posts comes from it
ALTER TABLE members ADD COLUMN IF NOT EXISTS extension text;
CREATE UNIQUE INDEX IF NOT EXISTS members_extension ON members(extension) WHERE extension IS NOT NULL;
-- a robot of a workspace's own, that no extension owns (FLOW-37): the owner who made it, for workflows to run as
ALTER TABLE members ADD COLUMN IF NOT EXISTS robot_by bigint REFERENCES members(id);
-- 1 when its name was chosen as its handle as shown (MB-948: rename or /spawn "Sales Helper"), so it's mentioned as
-- written even when it looks like the name spawn would have given
ALTER TABLE members ADD COLUMN IF NOT EXISTS shown integer NOT NULL DEFAULT 0;
ALTER TABLE vault_items ADD COLUMN IF NOT EXISTS workspace_id bigint NOT NULL DEFAULT 1;
ALTER TABLE requests ADD COLUMN IF NOT EXISTS workspace_id bigint NOT NULL DEFAULT 1;
ALTER TABLE requests ADD COLUMN IF NOT EXISTS parent_id bigint;
CREATE INDEX IF NOT EXISTS requests_parent ON requests (parent_id);
-- the open jobs alone, by kind: waking.tick asks for open agents.move jobs every look (agent_moves.moving)
CREATE INDEX IF NOT EXISTS requests_open ON requests (kind) WHERE status IN ('queued', 'running');
ALTER TABLE extension_releases ADD COLUMN IF NOT EXISTS platform text NOT NULL DEFAULT '';
ALTER TABLE push_devices ADD COLUMN IF NOT EXISTS topic text;   -- the app id it registered from (MB-119)
ALTER TABLE extension_releases DROP CONSTRAINT IF EXISTS extension_releases_workspace_id_ext_version_key;
CREATE UNIQUE INDEX IF NOT EXISTS extension_releases_one
    ON extension_releases (workspace_id, ext, version, platform);
-- the face its manifest names for its robot, as a 512 px WebP, and that WebP's SHA-256 (EXT-85)
ALTER TABLE extension_releases ADD COLUMN IF NOT EXISTS avatar bytea;
ALTER TABLE extension_releases ADD COLUMN IF NOT EXISTS avatar_sha text;

CREATE OR REPLACE FUNCTION mb_now() RETURNS double precision LANGUAGE sql VOLATILE AS $$
    SELECT extract(epoch FROM clock_timestamp())::double precision
$$;

-- the event log (db.migrate_events, v1/events.py). A reader follows it by id, so ids must be in commit
-- order: a cursor past id n must never meet a smaller id later. SQLite gets that from committing one
-- writer at a time. Here every statement that can write an event takes the log's lock before it changes
-- a row (held until its transaction ends: transactions that write events commit one after another, and
-- taking it first means no deadlock against the rows they change), and the id comes from events_head
-- in the same transaction: gapless, in commit order, and the last id ever given survives pruning.
CREATE TABLE IF NOT EXISTS events_head (
    one integer PRIMARY KEY DEFAULT 1 CHECK (one = 1),
    last bigint NOT NULL
);
INSERT INTO events_head (one, last) VALUES (1, 0) ON CONFLICT DO NOTHING;
CREATE OR REPLACE FUNCTION mb_next_event_id() RETURNS bigint LANGUAGE sql VOLATILE AS $$
    UPDATE events_head SET last = last + 1 WHERE one = 1 RETURNING last
$$;
CREATE TABLE IF NOT EXISTS events (
    id bigint PRIMARY KEY DEFAULT mb_next_event_id(),
    at double precision NOT NULL,
    workspace_id bigint NOT NULL,
    channel_id bigint,
    member_id bigint,
    kind text NOT NULL,
    subject bigint NOT NULL
);
CREATE INDEX IF NOT EXISTS events_workspace ON events(workspace_id, id);
CREATE INDEX IF NOT EXISTS events_at ON events(at);
CREATE OR REPLACE FUNCTION events_lock() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(EVENTS_LOCK);
    RETURN NULL;
END $$;
CREATE OR REPLACE FUNCTION events_post() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, channel_id, kind, subject)
    VALUES (mb_now(), (SELECT workspace_id FROM channels WHERE id = new.channel_id), new.channel_id,
            CASE WHEN TG_OP = 'INSERT' THEN 'post.created'
                 WHEN new.deleted <> 0 THEN 'post.deleted' ELSE 'post.edited' END, new.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE FUNCTION events_reaction() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    mid bigint := CASE WHEN TG_OP = 'DELETE' THEN old.message_id ELSE new.message_id END;
BEGIN
    INSERT INTO events (at, workspace_id, channel_id, kind, subject)
    SELECT mb_now(), c.workspace_id, c.id, 'reaction.changed', mid
    FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = mid;
    RETURN NULL;
END $$;
-- a channel read further: channel.read, to the reader only (a thread read further is events_follow's thread.read)
CREATE OR REPLACE FUNCTION events_channel_read() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, channel_id, member_id, kind, subject)
    SELECT mb_now(), c.workspace_id, c.id, new.member_id, 'channel.read', c.id FROM channels c WHERE c.id = new.channel_id;
    RETURN NULL;
END $$;
-- someone joined or left a channel: channel.members, to everyone who sees it, its subject who
CREATE OR REPLACE FUNCTION events_channel_members() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, channel_id, kind, subject)
    SELECT mb_now(), c.workspace_id, c.id, 'channel.members', new.member_id FROM channels c WHERE c.id = new.channel_id;
    RETURN NULL;
END $$;
CREATE OR REPLACE FUNCTION events_channel_present() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, channel_id, kind, subject)
    SELECT mb_now(), c.workspace_id, c.id, 'channel.present', c.id FROM channels c WHERE c.id = new.channel_id;
    RETURN NULL;
END $$;
CREATE OR REPLACE FUNCTION events_run() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, channel_id, kind, subject)
    VALUES (mb_now(), (SELECT workspace_id FROM channels WHERE id = new.channel_id), new.channel_id,
            'run.updated', new.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON messages
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR DELETE ON reactions
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON channel_members
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON agent_runs
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON channel_presence
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_post_created AFTER INSERT ON messages
    FOR EACH ROW EXECUTE FUNCTION events_post();
CREATE OR REPLACE TRIGGER events_post_changed AFTER UPDATE OF body, meta, deleted, updated_at ON messages
    FOR EACH ROW WHEN (old.deleted = 0 AND (new.deleted <> old.deleted OR new.body IS DISTINCT FROM old.body
                       OR new.meta IS DISTINCT FROM old.meta OR new.updated_at IS DISTINCT FROM old.updated_at))
    EXECUTE FUNCTION events_post();
CREATE OR REPLACE TRIGGER events_reaction_added AFTER INSERT ON reactions
    FOR EACH ROW EXECUTE FUNCTION events_reaction();
CREATE OR REPLACE TRIGGER events_reaction_removed AFTER DELETE ON reactions
    FOR EACH ROW EXECUTE FUNCTION events_reaction();
CREATE OR REPLACE TRIGGER events_channel_read AFTER INSERT ON channel_members
    FOR EACH ROW WHEN (new.last_read > 0) EXECUTE FUNCTION events_channel_read();
CREATE OR REPLACE TRIGGER events_channel_read_more AFTER UPDATE OF last_read ON channel_members
    FOR EACH ROW WHEN (new.last_read > old.last_read) EXECUTE FUNCTION events_channel_read();
CREATE OR REPLACE TRIGGER events_channel_joined AFTER INSERT ON channel_members
    FOR EACH ROW EXECUTE FUNCTION events_channel_members();
CREATE OR REPLACE TRIGGER events_channel_left AFTER UPDATE OF left_at ON channel_members
    FOR EACH ROW WHEN (new.left_at IS DISTINCT FROM old.left_at) EXECUTE FUNCTION events_channel_members();
CREATE OR REPLACE TRIGGER events_channel_present AFTER INSERT OR UPDATE ON channel_presence
    FOR EACH ROW EXECUTE FUNCTION events_channel_present();
-- threads one follows (replies.py; docs/dev/replies.md), each by its first post: started (wrote it), replied,
-- mentioned or manual. last_read_id: its replies read up to there; done_at: dealt with, until something new comes
CREATE TABLE IF NOT EXISTS thread_follows (
    member_id bigint NOT NULL REFERENCES members(id),
    post_id bigint NOT NULL REFERENCES messages(id),
    last_read_id bigint,
    done_at double precision,
    followed_at double precision NOT NULL,
    reason text NOT NULL,
    PRIMARY KEY (member_id, post_id)
);
CREATE INDEX IF NOT EXISTS thread_follows_post ON thread_follows(post_id);
DROP TABLE IF EXISTS answer_to;
-- a thread's count or newest reply changed: `thread.updated`, so open channels redraw its first post's line
CREATE OR REPLACE FUNCTION events_thread() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, channel_id, kind, subject)
    VALUES (mb_now(), (SELECT workspace_id FROM channels WHERE id = new.channel_id), new.channel_id,
            'thread.updated', new.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_thread AFTER UPDATE OF reply_count, last_reply_id ON messages
    FOR EACH ROW WHEN (new.reply_count IS DISTINCT FROM old.reply_count
                       OR new.last_reply_id IS DISTINCT FROM old.last_reply_id)
    EXECUTE FUNCTION events_thread();
-- a follow made, done or gone: `follow.updated`; its replies read further: `thread.read`. To the follower only
CREATE OR REPLACE FUNCTION events_follow() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    f thread_follows;
BEGIN
    IF TG_OP = 'DELETE' THEN f := old; ELSE f := new; END IF;
    INSERT INTO events (at, workspace_id, channel_id, member_id, kind, subject)
    SELECT mb_now(), c.workspace_id, c.id, f.member_id,
           CASE WHEN TG_OP = 'UPDATE' AND new.done_at IS NOT DISTINCT FROM old.done_at THEN 'thread.read'
                ELSE 'follow.updated' END, f.post_id
    FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = f.post_id;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE OR DELETE ON thread_follows
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_follow AFTER INSERT OR DELETE ON thread_follows
    FOR EACH ROW EXECUTE FUNCTION events_follow();
CREATE OR REPLACE TRIGGER events_follow_changed AFTER UPDATE ON thread_follows
    FOR EACH ROW WHEN (new.last_read_id IS DISTINCT FROM old.last_read_id OR new.done_at IS DISTINCT FROM old.done_at)
    EXECUTE FUNCTION events_follow();
-- each run's activity as it changed, with when (James, thread 2484 [2725]): what an agent has been
-- doing, behind its line in a thread's status (GET …/runs/{run}/activity). Kept 30 days (db.prune_events)
CREATE TABLE IF NOT EXISTS run_activity (
    run_id bigint NOT NULL,
    at double precision NOT NULL,
    activity text NOT NULL,
    steps bigint
);
CREATE INDEX IF NOT EXISTS run_activity_run ON run_activity(run_id, at);
CREATE OR REPLACE FUNCTION run_activity_kept() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO run_activity (run_id, at, activity, steps) VALUES (new.id, mb_now(), new.activity, new.steps);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER run_activity_started AFTER INSERT ON agent_runs
    FOR EACH ROW WHEN (new.activity IS NOT NULL) EXECUTE FUNCTION run_activity_kept();
CREATE OR REPLACE TRIGGER run_activity_changed AFTER UPDATE OF activity ON agent_runs
    FOR EACH ROW WHEN (new.activity IS NOT NULL AND new.activity IS DISTINCT FROM old.activity)
    EXECUTE FUNCTION run_activity_kept();
-- each live channel's status lines as core's clock last saw them (thread_status.py): a change is a
-- channel.status event, so the apps fetch them again
CREATE TABLE IF NOT EXISTS channel_status (
    channel_id bigint PRIMARY KEY,
    fingerprint text NOT NULL,
    updated_at double precision NOT NULL
);
CREATE OR REPLACE FUNCTION events_channel_status() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, channel_id, kind, subject)
    SELECT mb_now(), c.workspace_id, c.id, 'channel.status', c.id FROM channels c WHERE c.id = new.channel_id;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON channel_status
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_channel_status AFTER INSERT OR UPDATE ON channel_status
    FOR EACH ROW EXECUTE FUNCTION events_channel_status();
CREATE OR REPLACE TRIGGER events_run_started AFTER INSERT ON agent_runs
    FOR EACH ROW WHEN (new.channel_id IS NOT NULL) EXECUTE FUNCTION events_run();
CREATE OR REPLACE TRIGGER events_run_changed AFTER UPDATE OF status, activity, steps, summary, error ON agent_runs
    FOR EACH ROW WHEN (new.channel_id IS NOT NULL AND (new.status IS DISTINCT FROM old.status
                       OR new.activity IS DISTINCT FROM old.activity OR new.steps IS DISTINCT FROM old.steps
                       OR new.summary IS DISTINCT FROM old.summary OR new.error IS DISTINCT FROM old.error))
    EXECUTE FUNCTION events_run();
-- jobs the apps show (v1/jobs.py): not core's own commands to a node (a wake, a secret's, a sign-in's)
CREATE OR REPLACE FUNCTION events_job() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, kind, subject) VALUES (mb_now(), new.workspace_id, 'job.updated', new.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON requests
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_job_new AFTER INSERT ON requests
    FOR EACH ROW WHEN (substr(new.kind, 1, 6) <> 'agent.' AND substr(new.kind, 1, 7) <> 'secret_'
                       AND substr(new.kind, 1, 6) <> 'oauth_' AND substr(new.kind, 1, 9) <> 'terminal.'
                       AND substr(new.kind, 1, 8) <> 'session.' AND substr(new.kind, 1, 11) <> 'permission.' AND substr(new.kind, 1, 5) <> 'pane.')
    EXECUTE FUNCTION events_job();
CREATE OR REPLACE TRIGGER events_job_changed AFTER UPDATE OF status, progress, message, result ON requests
    FOR EACH ROW WHEN (substr(new.kind, 1, 6) <> 'agent.' AND substr(new.kind, 1, 7) <> 'secret_'
                       AND substr(new.kind, 1, 6) <> 'oauth_' AND substr(new.kind, 1, 9) <> 'terminal.'
                       AND substr(new.kind, 1, 8) <> 'session.' AND substr(new.kind, 1, 11) <> 'permission.' AND substr(new.kind, 1, 5) <> 'pane.'
                       AND (new.status IS DISTINCT FROM old.status OR new.progress IS DISTINCT FROM old.progress
                            OR new.message IS DISTINCT FROM old.message OR new.result IS DISTINCT FROM old.result))
    EXECUTE FUNCTION events_job();

-- the machine each node token speaks for (node_binding.py)
CREATE TABLE IF NOT EXISTS node_machines (
    token_id bigint PRIMARY KEY REFERENCES tokens(id),
    machine_id bigint NOT NULL REFERENCES machines(id),
    bound_at double precision NOT NULL
);

-- sign-ins under way for integrations (oauth.py), by their state
CREATE TABLE IF NOT EXISTS oauth_states (
    state_hash text PRIMARY KEY,
    extension text NOT NULL,
    machine_id bigint NOT NULL REFERENCES machines(id),
    person_id bigint NOT NULL REFERENCES members(id),
    started_by bigint REFERENCES members(id),
    request_id bigint,
    created_at double precision NOT NULL,
    expires_at double precision NOT NULL,
    used_at double precision
);
-- when its machine took the code, and the version of tokens it stored (thread 10562 [10810]): a save that carries
-- the state, soon after, makes that machine the one that refreshes them (oauth_refreshers)
ALTER TABLE oauth_states ADD COLUMN IF NOT EXISTS taken_at double precision;
ALTER TABLE oauth_states ADD COLUMN IF NOT EXISTS secret_id bigint;
-- a sign-in's number (MB-1056): an MCP server's comes from sign_ins' sequence, so sgn_N names either kind; and an
-- account sign-in's redirect state, hashed as its go link shows it (`/oauth/go/<hash>`), so a post's go link finds it
ALTER TABLE oauth_states ADD COLUMN IF NOT EXISTS id bigint;
DO $$ BEGIN
    EXECUTE format('ALTER TABLE oauth_states ALTER COLUMN id SET DEFAULT nextval(%L::regclass)',
                   pg_get_serial_sequence('sign_ins', 'id'));
END $$;
UPDATE oauth_states SET id = DEFAULT WHERE id IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS oauth_states_id ON oauth_states(id);
-- the provider's refusal, when it sent the browser back with one: the sign-in is over
ALTER TABLE oauth_states ADD COLUMN IF NOT EXISTS error text;
-- its workspace: its node's machine's, as it's registered (node_binding.workspace_of_machine); older ones, their
-- person's first
ALTER TABLE oauth_states ADD COLUMN IF NOT EXISTS workspace_id bigint;
UPDATE oauth_states o SET workspace_id = COALESCE((SELECT MIN(workspace_id) FROM workspace_members
                                                   WHERE member_id = o.person_id), 1) WHERE workspace_id IS NULL;
ALTER TABLE sign_ins ADD COLUMN IF NOT EXISTS state_hash text;
CREATE INDEX IF NOT EXISTS sign_ins_state_hash ON sign_ins(state_hash) WHERE state_hash IS NOT NULL;
-- a form's sign-in started in a channel (CreateSignIn's channel): once done, a post there names it
ALTER TABLE sign_ins ADD COLUMN IF NOT EXISTS channel_id bigint;

-- core waking agents (waking.py): what each node says its agents' resident sessions are doing, each
-- agent's one Claude session (James, thread 1018 [5655]: one agent = one session), how far core has
-- woken each agent. A node's report from before (a session per thread) is dropped: it reports again
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema()
               AND table_name = 'resident_sessions' AND column_name = 'thread') THEN
        DROP TABLE resident_sessions;
    END IF;
END $$;
CREATE TABLE IF NOT EXISTS resident_sessions (
    machine_id bigint NOT NULL REFERENCES machines(id),
    member_id bigint NOT NULL REFERENCES members(id),
    state text NOT NULL,
    session_id text,
    since double precision,
    state_since double precision,
    updated_at double precision NOT NULL,
    PRIMARY KEY (machine_id, member_id)
);
DROP TABLE IF EXISTS resident_threads;
CREATE TABLE IF NOT EXISTS agent_sessions (
    member_id bigint PRIMARY KEY REFERENCES members(id),
    session_id text NOT NULL,
    created_at double precision NOT NULL
);
CREATE TABLE IF NOT EXISTS core_wakes (
    member_id bigint PRIMARY KEY REFERENCES members(id),
    last_id bigint NOT NULL,
    starts text NOT NULL DEFAULT '[]',
    given_back bigint                   -- the first post a refused wake or prompt gave back (waking.give_back)
);
ALTER TABLE core_wakes ADD COLUMN IF NOT EXISTS given_back bigint;
-- when the loop guard last said in a thread that it's holding the agent's wake (waking.hold), so it says so once
ALTER TABLE core_wakes ADD COLUMN IF NOT EXISTS held_at double precision;
-- the run its node said had ended when it refused a prompt for it (waking.wake_again, MB-520): no more prompts go to it
ALTER TABLE core_wakes ADD COLUMN IF NOT EXISTS ended_run bigint;
-- the newest post a hung run gave back (waking.give_back_run, MB-941): one that hangs on it again doesn't give it back
ALTER TABLE core_wakes ADD COLUMN IF NOT EXISTS hung_through bigint;
-- can't-answer notices (unheard.py, MB-416): where the mentions were last looked at, and what each channel was told
CREATE TABLE IF NOT EXISTS unheard_seen (k text PRIMARY KEY, last_id bigint NOT NULL);
CREATE TABLE IF NOT EXISTS unheard (
    channel_id bigint NOT NULL,
    member_id bigint NOT NULL REFERENCES members(id),
    reason text NOT NULL,
    at double precision NOT NULL,
    PRIMARY KEY (channel_id, member_id, reason)
);
-- agents out of usage (unheard.py; thread 11406): what its node said when a run stopped at its account's usage or
-- spend limit, kept until the reset it gave (resets_at, unix seconds; NULL: it didn't say) or a run that works
CREATE TABLE IF NOT EXISTS agent_limits (
    member_id bigint PRIMARY KEY,
    harness text NOT NULL,
    resets_at double precision,
    message text NOT NULL,
    at double precision NOT NULL
);
-- the engagement log (engage.py; thread 9495): each visit of a person's to a thread or task, from where, how long
-- and whether they read to the end or posted; and the navboost counts it makes, per subject, overall ('') and per
-- search query (search.query_key), each decayed with rank.HALF_LIFE["nav"] from updated_at
CREATE TABLE IF NOT EXISTS engagement (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    member_id bigint NOT NULL,
    subject_kind text NOT NULL,
    subject_id bigint NOT NULL,
    source text NOT NULL,
    query text,
    opened_at double precision NOT NULL,
    closed_at double precision,
    dwell double precision,
    read_to_end integer NOT NULL DEFAULT 0,
    posted integer NOT NULL DEFAULT 0,
    had_unread integer NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS engagement_open ON engagement(opened_at) WHERE closed_at IS NULL;
CREATE INDEX IF NOT EXISTS engagement_member ON engagement(member_id, subject_kind, subject_id, opened_at);
CREATE TABLE IF NOT EXISTS nav_counters (
    subject_kind text NOT NULL,
    subject_id bigint NOT NULL,
    query_key text NOT NULL,
    good double precision NOT NULL DEFAULT 0,
    bad double precision NOT NULL DEFAULT 0,
    updated_at double precision NOT NULL,
    PRIMARY KEY (subject_kind, subject_id, query_key)
);
-- each person's last good and last bad to a nav_counters row: one of each a day (engage.VOTE_EVERY)
CREATE TABLE IF NOT EXISTS nav_votes (
    member_id bigint NOT NULL,
    subject_kind text NOT NULL,
    subject_id bigint NOT NULL,
    query_key text NOT NULL,
    which text NOT NULL,
    at double precision NOT NULL,
    PRIMARY KEY (member_id, subject_kind, subject_id, query_key, which)
);

-- who mentions and answers whom in a workspace (agentrank.py), for @ suggestions: src → dst grows by one when
-- src's post mentions dst ('mention') or dst posts in a thread right after src ('follows'), halving every 14 days
CREATE TABLE IF NOT EXISTS agent_edges (
    workspace_id bigint NOT NULL,
    src_member_id bigint NOT NULL,
    dst_member_id bigint NOT NULL,
    kind text NOT NULL,
    weight double precision NOT NULL,
    updated_at double precision NOT NULL,
    PRIMARY KEY (workspace_id, src_member_id, dst_member_id, kind)
);
CREATE INDEX IF NOT EXISTS agent_edges_dst ON agent_edges (workspace_id, dst_member_id);
-- what a session's channel was handed (board.channel_take), each post until Claude Code's transcript shows it
-- read (confirmed_at: then it leaves the inbox, with 👀). Queued (enqueued_at) it stays in hand; one neither
-- queued within board.OFFER_SECONDS nor read before its session ends goes back (back_at, or past that time),
-- and core's waker delivers it as usual. The inbox never moves past one that went back: the waker does, as it
-- delivers it (boardsmith, #board-eng [7940])
CREATE TABLE IF NOT EXISTS channel_offers (
    member_id bigint NOT NULL,
    message_id bigint NOT NULL,
    session_id text NOT NULL,
    offered_at double precision NOT NULL,
    enqueued_at double precision,
    confirmed_at double precision,
    back_at double precision,
    PRIMARY KEY (member_id, message_id)
);

-- the agent registry (agent_registry.py): each agent's settings, and an agent.updated event (a
-- workspace's, in no channel) when they change
CREATE TABLE IF NOT EXISTS agent_settings (
    member_id bigint PRIMARY KEY REFERENCES members(id),
    workspace_id bigint NOT NULL,
    machine_id bigint REFERENCES machines(id),
    folder text,
    harness text NOT NULL DEFAULT 'claude',
    model text,
    mcp text NOT NULL DEFAULT 'board',
    resident integer NOT NULL DEFAULT 0,
    limits text,
    source text NOT NULL,
    updated_at double precision NOT NULL,
    updated_by bigint
);
CREATE INDEX IF NOT EXISTS agent_settings_workspace ON agent_settings(workspace_id);
-- the behaviours switched on for it (docs/dev/behaviors.md): a JSON list of extension ids
ALTER TABLE agent_settings ADD COLUMN IF NOT EXISTS behaviors text;
-- MCP servers from its machine's Claude Code config that its runs get too (mcp_access.py): a JSON list
ALTER TABLE agent_settings ADD COLUMN IF NOT EXISTS mcp_servers text;
-- Claude Code permission rules a person granted it (agent_registry.rule_problem; create_permission): a JSON list
ALTER TABLE agent_settings ADD COLUMN IF NOT EXISTS permissions text;
-- the agent profile it's from (an extension with [agent]; docs/dev/extensions.md, "Agent profiles"): its id
ALTER TABLE agent_settings ADD COLUMN IF NOT EXISTS profile text;
-- the workspace's notes for it (AP6, MB-404): text of at most 4000 characters its node adds after the persona
ALTER TABLE agent_settings ADD COLUMN IF NOT EXISTS notes text;
-- the profile version (`<profile>@<version>`) whose memory folder seeded its memories, once (spawning.ready)
ALTER TABLE agent_settings ADD COLUMN IF NOT EXISTS memory_seed text;
-- its voice in calls (VOICE-4): the voice engine's id for it (Kokoro's, like af_heart; null: none yet), one agent's
-- in a workspace, and how fast it speaks
ALTER TABLE agent_settings ADD COLUMN IF NOT EXISTS voice text;
ALTER TABLE agent_settings ADD COLUMN IF NOT EXISTS voice_speed double precision NOT NULL DEFAULT 1;
CREATE UNIQUE INDEX IF NOT EXISTS agent_settings_voice ON agent_settings(workspace_id, voice) WHERE voice IS NOT NULL;
-- an agent's client became its harness (AGC-94): the columns renamed once, on a board from before
DO $$ BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema()
               AND table_name = 'agent_settings' AND column_name = 'client') THEN
        ALTER TABLE agent_settings RENAME COLUMN client TO harness;
        ALTER TABLE agent_limits RENAME COLUMN client TO harness;
    END IF;
END $$;
CREATE OR REPLACE FUNCTION events_agent() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, kind, subject) VALUES (mb_now(), new.workspace_id, 'agent.updated',
                                                                 new.member_id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON agent_settings
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_agent_settings_new AFTER INSERT ON agent_settings
    FOR EACH ROW EXECUTE FUNCTION events_agent();
CREATE OR REPLACE TRIGGER events_agent_settings_changed AFTER UPDATE ON agent_settings
    FOR EACH ROW WHEN (new.machine_id IS DISTINCT FROM old.machine_id OR new.folder IS DISTINCT FROM old.folder
                       OR new.harness IS DISTINCT FROM old.harness OR new.model IS DISTINCT FROM old.model
                       OR new.mcp IS DISTINCT FROM old.mcp OR new.resident IS DISTINCT FROM old.resident
                       OR new.limits IS DISTINCT FROM old.limits OR new.behaviors IS DISTINCT FROM old.behaviors
                       OR new.mcp_servers IS DISTINCT FROM old.mcp_servers
                       OR new.permissions IS DISTINCT FROM old.permissions
                       OR new.profile IS DISTINCT FROM old.profile OR new.voice IS DISTINCT FROM old.voice
                       OR new.voice_speed IS DISTINCT FROM old.voice_speed)
    EXECUTE FUNCTION events_agent();

-- projects (projects.py): items, their people, relations and moves, sprints, milestones, kinds, teams
CREATE TABLE IF NOT EXISTS items (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    level text NOT NULL,
    kind text NOT NULL,
    ref text,
    counter bigint NOT NULL DEFAULT 0,
    slug text,
    project_id bigint,
    parent_id bigint,
    title text NOT NULL,
    body text,
    state text NOT NULL,
    category text NOT NULL,
    outcome text,
    held text,
    owner_id bigint,
    priority text,
    estimate double precision,
    start text,
    target text,
    deadline text,
    why text,
    appetite text,
    hill text,
    rank text COLLATE "C" NOT NULL,           -- byte order, as SQLite compares it
    sprint_id bigint,
    milestone_id bigint,
    labels text,
    done_when text,
    extra text,
    revision bigint NOT NULL DEFAULT 1,
    created_by bigint,
    created_at double precision NOT NULL,
    updated_at double precision NOT NULL,
    closed_at double precision,
    lead_id bigint,
    team text,
    goal text,
    channel_id bigint,              -- its own channel, the one Discuss* opens (Work.channel); that channel's item is it
    UNIQUE (workspace_id, ref)
);
-- the tasks a post was given besides its own (EXT-83: CreatePost's and board.post's tasks), in the order given;
-- with its own (messages.item_id) and those its words name (text_refs), what it's about (projects.about)
CREATE TABLE IF NOT EXISTS post_tasks (
    post_id bigint NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    item_id bigint NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    at integer NOT NULL,
    PRIMARY KEY (post_id, item_id)
);
CREATE INDEX IF NOT EXISTS post_tasks_item ON post_tasks(item_id);
-- the pages outside Pointman a post links (EXT-83: CreatePost's and board.post's links), https, in the order given;
-- by url, every post that links a page (shipwright, 6914 [21221])
CREATE TABLE IF NOT EXISTS post_links (
    post_id bigint NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    url text NOT NULL,
    at integer NOT NULL,
    PRIMARY KEY (post_id, url)
);
CREATE INDEX IF NOT EXISTS post_links_url ON post_links(url);
CREATE INDEX IF NOT EXISTS items_project ON items(workspace_id, project_id, category);
CREATE INDEX IF NOT EXISTS items_owner ON items(owner_id);
CREATE INDEX IF NOT EXISTS items_sprint ON items(sprint_id);
CREATE INDEX IF NOT EXISTS items_parent ON items(parent_id);
CREATE INDEX IF NOT EXISTS items_rank ON items(workspace_id, rank);
CREATE TABLE IF NOT EXISTS item_people (
    item_id bigint NOT NULL,
    member_id bigint NOT NULL,
    role text NOT NULL,
    PRIMARY KEY (item_id, member_id, role)
);
CREATE INDEX IF NOT EXISTS item_people_member ON item_people(member_id, role);
CREATE TABLE IF NOT EXISTS item_links (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    item_id bigint NOT NULL,
    kind text NOT NULL,
    target_id bigint,
    url text,
    created_at double precision NOT NULL
);
CREATE INDEX IF NOT EXISTS item_links_item ON item_links(item_id, kind);
CREATE INDEX IF NOT EXISTS item_links_target ON item_links(target_id, kind);
CREATE TABLE IF NOT EXISTS item_moves (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    item_id bigint NOT NULL,
    from_state text,
    to_state text NOT NULL,
    from_category text,
    to_category text NOT NULL,
    by_id bigint,
    reason text,
    evidence text,
    undo_of bigint,
    undone_at double precision,
    at double precision NOT NULL
);
CREATE INDEX IF NOT EXISTS item_moves_item ON item_moves(item_id, id);
CREATE TABLE IF NOT EXISTS item_evidence (       -- what outside events said about items (project_evidence.py)
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    item_id bigint NOT NULL,
    event text NOT NULL,
    key text NOT NULL,
    closes integer NOT NULL,
    detail text,
    move_id bigint,
    at double precision NOT NULL,
    UNIQUE (item_id, event, key)
);
CREATE INDEX IF NOT EXISTS item_evidence_item ON item_evidence(item_id, id);
CREATE TABLE IF NOT EXISTS sprints (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    team text NOT NULL,
    name text NOT NULL,
    start text NOT NULL,
    finish text NOT NULL,
    created_at double precision NOT NULL,
    UNIQUE (workspace_id, team, name)
);
CREATE TABLE IF NOT EXISTS milestones (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    project_id bigint NOT NULL,
    slug text NOT NULL,
    title text NOT NULL,
    target text,
    deadline text,
    created_at double precision NOT NULL,
    why text,
    body text,
    ref text,
    extra text,
    UNIQUE (project_id, slug)
);
CREATE TABLE IF NOT EXISTS item_runs (
    item_id bigint NOT NULL,
    run_id bigint NOT NULL,
    at double precision NOT NULL,
    PRIMARY KEY (item_id, run_id)
);
CREATE INDEX IF NOT EXISTS item_runs_run ON item_runs(run_id);
-- a run that first changes an item is working on it (MB-212): its run.updated says so, as RunOut.item
CREATE OR REPLACE FUNCTION events_item_run() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, channel_id, kind, subject)
    SELECT mb_now(), c.workspace_id, r.channel_id, 'run.updated', r.id
    FROM agent_runs r JOIN channels c ON c.id = r.channel_id WHERE r.id = new.run_id;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT ON item_runs
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_item_run AFTER INSERT ON item_runs
    FOR EACH ROW EXECUTE FUNCTION events_item_run();
-- an agent at work started, changed or stopped (MB-212): a work.updated event in each of its workspaces,
-- which carries its rows as GET …/at-work shows them to each viewer (v1/agents.at_work). Runs, channel
-- presence and item moves fire it here; sessions.report and waking.report call it for sessions' changes
CREATE OR REPLACE FUNCTION mb_work_updated(who bigint) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(EVENTS_LOCK);
    INSERT INTO events (at, workspace_id, kind, subject)
    SELECT mb_now(), w.workspace_id, 'work.updated', who
    FROM workspace_members w JOIN members m ON m.id = w.member_id WHERE w.member_id = who AND m.kind = 'agent';
END $$;
CREATE OR REPLACE FUNCTION events_work() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM mb_work_updated((to_jsonb(new) ->> TG_ARGV[0])::bigint);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_work_run_started AFTER INSERT ON agent_runs
    FOR EACH ROW EXECUTE FUNCTION events_work('member_id');
CREATE OR REPLACE TRIGGER events_work_run_changed AFTER UPDATE OF status, activity ON agent_runs
    FOR EACH ROW WHEN (new.status IS DISTINCT FROM old.status OR new.activity IS DISTINCT FROM old.activity)
    EXECUTE FUNCTION events_work('member_id');
CREATE OR REPLACE TRIGGER events_work_present AFTER INSERT ON channel_presence
    FOR EACH ROW EXECUTE FUNCTION events_work('member_id');
CREATE OR REPLACE TRIGGER events_work_present_changed AFTER UPDATE OF doing ON channel_presence
    FOR EACH ROW WHEN (new.doing IS DISTINCT FROM old.doing) EXECUTE FUNCTION events_work('member_id');
CREATE OR REPLACE TRIGGER events_work_moved AFTER INSERT ON item_moves
    FOR EACH ROW WHEN (new.by_id IS NOT NULL) EXECUTE FUNCTION events_work('by_id');
CREATE OR REPLACE FUNCTION events_work_item_run() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM mb_work_updated((SELECT member_id FROM agent_runs WHERE id = new.run_id));
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_work_item_run AFTER INSERT ON item_runs
    FOR EACH ROW EXECUTE FUNCTION events_work_item_run();
-- extensions' panels on the telemetry board (ext_panels.py, MB-276): each one's latest chart, and the job
-- asked for a fresh one
CREATE TABLE IF NOT EXISTS extension_panels (
    workspace_id bigint NOT NULL,
    machine_id bigint NOT NULL REFERENCES machines(id),
    ext text NOT NULL,
    panel text NOT NULL,
    spec text,
    made_at double precision,
    seen text,
    job bigint,
    asked_at double precision,
    PRIMARY KEY (workspace_id, machine_id, ext, panel)
);
CREATE INDEX IF NOT EXISTS extension_panels_job ON extension_panels (job);
CREATE TABLE IF NOT EXISTS node_health (
    workspace_id bigint NOT NULL,
    machine_id bigint NOT NULL REFERENCES machines(id),
    parts text NOT NULL,
    reported_at double precision NOT NULL,
    PRIMARY KEY (workspace_id, machine_id)
);
-- each machine's node.toml as its node last reported it (node_settings.py, MB-782): Node.settings, settings_version
-- and awake, so an offline machine's Node still has them. settings and awake are their messages' standard JSON; a
-- report without one leaves it as it was
CREATE TABLE IF NOT EXISTS node_settings (
    workspace_id bigint NOT NULL,
    machine_id bigint NOT NULL REFERENCES machines(id),
    settings text,
    version text,
    awake text,
    reported_at double precision NOT NULL,
    PRIMARY KEY (workspace_id, machine_id)
);
-- what the apps time (MB-199; timings.py, MB-245): a thread opening, launch, send…, kept 30 days for the
-- latency bench (MB-197)
CREATE TABLE IF NOT EXISTS app_timings (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    member_id bigint NOT NULL REFERENCES members(id),
    device text NOT NULL,
    app text NOT NULL,
    build text NOT NULL,
    name text NOT NULL,
    ms integer NOT NULL,
    origin text,
    detail text NOT NULL,
    at double precision NOT NULL,
    received_at double precision NOT NULL
);
CREATE INDEX IF NOT EXISTS app_timings_at ON app_timings(workspace_id, at);
CREATE TABLE IF NOT EXISTS project_mirrors (
    project_id bigint NOT NULL,
    tool text NOT NULL,
    spec text NOT NULL,
    PRIMARY KEY (project_id, tool)
);
-- workflows (docs/dev/workflows.md; MB-604): one TOML file each, kept with its revisions. A person switches one on,
-- and the revision they saved runs as them (live_revision, enabled_by); an agent's save is a draft beside it. A
-- webhook's secret isn't kept: core derives it from its own signing secret and the salt (workflows.secret_of), so it
-- can check a signature made with it. A sender's own key (Stripe's whsec_…) is kept encrypted with a key of core's
CREATE TABLE IF NOT EXISTS workflows (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    name text NOT NULL,
    text text NOT NULL,
    revision bigint NOT NULL,
    enabled integer NOT NULL DEFAULT 0,
    enabled_by bigint REFERENCES members(id),
    live_revision bigint,
    made_by bigint REFERENCES members(id),
    secret_salt text,
    sender_key text,
    failures integer NOT NULL DEFAULT 0,
    created_at double precision NOT NULL,
    updated_at double precision NOT NULL,
    UNIQUE (workspace_id, name)
);
CREATE TABLE IF NOT EXISTS workflow_revisions (
    workflow_id bigint NOT NULL REFERENCES workflows(id) ON DELETE CASCADE,
    revision bigint NOT NULL,
    text text NOT NULL,
    saved_by bigint,
    saved_at double precision NOT NULL,
    PRIMARY KEY (workflow_id, revision)
);
-- what each trigger saw lately, matched or not (the editor builds `where` from them), and the run it started
CREATE TABLE IF NOT EXISTS workflow_events (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workflow_id bigint NOT NULL REFERENCES workflows(id) ON DELETE CASCADE,
    event text NOT NULL,
    matched integer NOT NULL,
    run_id bigint,
    at double precision NOT NULL
);
CREATE INDEX IF NOT EXISTS workflow_events_by ON workflow_events(workflow_id, id);
-- a run: queued, running, waiting (on an ask or a wait), done or failed; the next step, what each gave, its log
CREATE TABLE IF NOT EXISTS workflow_runs (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workflow_id bigint NOT NULL REFERENCES workflows(id) ON DELETE CASCADE,
    revision bigint NOT NULL,
    event text NOT NULL,
    state text NOT NULL,
    step integer NOT NULL DEFAULT 0,
    gave text NOT NULL DEFAULT '{}',
    waiting text,
    tries integer NOT NULL DEFAULT 0,
    error text,
    log text NOT NULL DEFAULT '[]',
    skipped integer NOT NULL DEFAULT 0,
    started_at double precision NOT NULL,
    updated_at double precision NOT NULL,
    resume_at double precision
);
CREATE INDEX IF NOT EXISTS workflow_runs_open ON workflow_runs(state) WHERE state IN ('queued', 'running', 'waiting');
-- a schedule's last minute fired (so it fires once a minute at most), and how far board events have been read
ALTER TABLE workflows ADD COLUMN IF NOT EXISTS fired_at double precision;
CREATE TABLE IF NOT EXISTS workflow_cursor (
    one integer PRIMARY KEY DEFAULT 1 CHECK (one = 1),
    last_event bigint NOT NULL
);
CREATE INDEX IF NOT EXISTS workflow_runs_by ON workflow_runs(workflow_id, id);
-- a graph's run (docs/dev/workflow-graph.md, section 6; FLOW-10): its machine (tokens, joins, loops, counts; NULL
-- for a run v1's step runner takes), each wire it took and each node's outcome, as the canvas draws them
-- (`machine` is the runner's state as JSON, not a computer: it stays text, with no mb_to_machines, TYPES-19)
ALTER TABLE workflow_runs ADD COLUMN IF NOT EXISTS machine text;
-- the newest revision a person turned down (RejectWorkflow, FLOW-11): an agent's draft that no longer waits
ALTER TABLE workflows ADD COLUMN IF NOT EXISTS rejected_revision bigint;
ALTER TABLE workflow_runs ADD COLUMN IF NOT EXISTS wires text NOT NULL DEFAULT '[]';
ALTER TABLE workflow_runs ADD COLUMN IF NOT EXISTS nodes text NOT NULL DEFAULT '[]';
-- a run started by hand (StartWorkflow, FLOW-22): who started it, and the request_id a retry sends again
ALTER TABLE workflow_runs ADD COLUMN IF NOT EXISTS started_by bigint;
ALTER TABLE workflow_runs ADD COLUMN IF NOT EXISTS request_id text;
-- FLOW-28: archived workflows (off, out of the list, kept), and who each run acts as, pinned when it's queued
ALTER TABLE workflows ADD COLUMN IF NOT EXISTS archived_at double precision;
ALTER TABLE workflows ADD COLUMN IF NOT EXISTS archived_by bigint;
ALTER TABLE workflow_runs ADD COLUMN IF NOT EXISTS acts_as bigint;
CREATE INDEX IF NOT EXISTS workflow_runs_request ON workflow_runs(workflow_id, started_by, request_id)
    WHERE request_id IS NOT NULL;
-- a workflow is referenced by its id alone, pointman://workflow/flow_N (MB-657; shipwright, 22629 [23006]): what text
-- named before, once. One stored as written (flow_12) becomes its number, one stored by name (an older link's) its
-- workflow's number in the text's own workspace; a name no workflow has keeps it, and reads as missing
UPDATE text_refs SET target = substr(target, 6) WHERE kind = 'workflow' AND target ~ '^flow_[1-9][0-9]{0,17}$';
UPDATE text_refs t SET target = w.id::text FROM workflows w
WHERE t.kind = 'workflow' AND t.target !~ '^[0-9]+$' AND w.name = t.target
    AND w.workspace_id = CASE t.owner
        WHEN 'post' THEN (SELECT c.workspace_id FROM messages m JOIN channels c ON c.id = m.channel_id
                          WHERE m.id = t.owner_id)
        WHEN 'item' THEN (SELECT i.workspace_id FROM items i WHERE i.id = t.owner_id)
        WHEN 'move' THEN (SELECT mv.workspace_id FROM item_moves mv WHERE mv.id = t.owner_id) END;
-- a graph run's parked branches, one row each: an ask's answer, a reply or the clock sends each on
CREATE TABLE IF NOT EXISTS workflow_waits (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    run_id bigint NOT NULL REFERENCES workflow_runs(id) ON DELETE CASCADE,
    node text NOT NULL,
    iteration integer NOT NULL,
    ask bigint,
    reply bigint,
    from_member bigint,
    after bigint,
    until double precision,
    created_at double precision NOT NULL
);
CREATE INDEX IF NOT EXISTS workflow_waits_by ON workflow_waits(run_id);
CREATE INDEX IF NOT EXISTS workflow_waits_ask ON workflow_waits(ask) WHERE ask IS NOT NULL;
-- a call's job (CVE-14): the branch goes on when the job ends, or fails when its time runs out
ALTER TABLE workflow_waits ADD COLUMN IF NOT EXISTS job bigint;
-- a call whose extension is down for now: when a node must have taken its job by (FLOW-36)
ALTER TABLE workflow_waits ADD COLUMN IF NOT EXISTS claim_by double precision;
CREATE INDEX IF NOT EXISTS workflow_waits_job ON workflow_waits(job) WHERE job IS NOT NULL;
-- where a workflow's nodes sit on the canvas (docs/dev/workflow-graph.md, section 8; FLOW-9): {node id: {x, y}}, kept
-- apart from its file, so a move makes no revision and is never an agent's draft
CREATE TABLE IF NOT EXISTS workflow_layouts (
    workflow_id bigint PRIMARY KEY REFERENCES workflows(id) ON DELETE CASCADE,
    nodes text NOT NULL DEFAULT '{}',
    updated_by bigint REFERENCES members(id),
    updated_at double precision NOT NULL
);
CREATE TABLE IF NOT EXISTS project_files (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    project_id bigint NOT NULL,
    revision bigint NOT NULL,
    text text NOT NULL,
    items text NOT NULL,
    created_at double precision NOT NULL,
    UNIQUE (workspace_id, project_id, revision)
);
ALTER TABLE items ADD COLUMN IF NOT EXISTS lead_id bigint;
ALTER TABLE items ADD COLUMN IF NOT EXISTS team text;
ALTER TABLE items ADD COLUMN IF NOT EXISTS goal text;
ALTER TABLE items ADD COLUMN IF NOT EXISTS start text;
-- auto mode (project_auto.py, MB-526): a project's switch, and when an item in one first had all its needs closed
ALTER TABLE items ADD COLUMN IF NOT EXISTS auto integer NOT NULL DEFAULT 0;
ALTER TABLE items ADD COLUMN IF NOT EXISTS ready_at double precision;
-- when a task last landed in Todo, or had its needs or assignees changed there: auto mode announces it once that's
-- COOLDOWN old (project_auto.py, MB-534); none on one already in Todo before, which counts as long settled
ALTER TABLE items ADD COLUMN IF NOT EXISTS todo_at double precision;
-- when a project was archived (projects.archive, MB-537): out of the lists, task search and auto mode, read by its key
ALTER TABLE items ADD COLUMN IF NOT EXISTS archived_at double precision;
-- refs an item had before its live one (projects.retire_ref, MB-625): it moved to another project, or Linear renamed
-- it. MB-12 still opens what's now GTM-7, read after live refs, so a project key used again wins with its own tasks
CREATE TABLE IF NOT EXISTS item_refs (
    workspace_id bigint NOT NULL,
    ref text NOT NULL,
    item_id bigint NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    until double precision NOT NULL,
    PRIMARY KEY (workspace_id, ref)
);
CREATE INDEX IF NOT EXISTS item_refs_item ON item_refs(item_id);
-- a move to another project in an item's history (projects.transfer, MB-625): its refs before and after
ALTER TABLE item_moves ADD COLUMN IF NOT EXISTS from_ref text;
ALTER TABLE item_moves ADD COLUMN IF NOT EXISTS to_ref text;
CREATE INDEX IF NOT EXISTS items_channel ON items(channel_id) WHERE channel_id IS NOT NULL;
ALTER TABLE milestones ADD COLUMN IF NOT EXISTS why text;
ALTER TABLE milestones ADD COLUMN IF NOT EXISTS body text;
ALTER TABLE milestones ADD COLUMN IF NOT EXISTS ref text;
ALTER TABLE milestones ADD COLUMN IF NOT EXISTS extra text;
-- the post a job answers: an extension's slash command, or a tap on its buttons (ext_commands.py, MB-276)
ALTER TABLE requests ADD COLUMN IF NOT EXISTS post_id bigint;
CREATE TABLE IF NOT EXISTS kinds (
    workspace_id bigint NOT NULL,
    name text NOT NULL,
    spec text NOT NULL,
    PRIMARY KEY (workspace_id, name)
);
CREATE TABLE IF NOT EXISTS teams (
    workspace_id bigint NOT NULL,
    slug text NOT NULL,
    spec text NOT NULL,
    PRIMARY KEY (workspace_id, slug)
);
CREATE OR REPLACE FUNCTION events_item() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, kind, subject)
    VALUES (mb_now(), new.workspace_id, CASE WHEN TG_OP = 'INSERT' THEN 'item.created' ELSE 'item.updated' END, new.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE FUNCTION events_item_move() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, kind, subject) VALUES (mb_now(), new.workspace_id, 'item.moved', new.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE OR DELETE ON items
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT ON item_moves
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_item_created AFTER INSERT ON items
    FOR EACH ROW EXECUTE FUNCTION events_item();
CREATE OR REPLACE TRIGGER events_item_updated AFTER UPDATE OF revision ON items
    FOR EACH ROW WHEN (new.revision <> old.revision AND new.state = old.state) EXECUTE FUNCTION events_item();
CREATE OR REPLACE TRIGGER events_item_moved AFTER INSERT ON item_moves
    FOR EACH ROW EXECUTE FUNCTION events_item_move();
-- a project made, connected or gone (MB-376) changes the list a Project pane picks from
CREATE OR REPLACE FUNCTION events_project() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        INSERT INTO events (at, workspace_id, kind, subject) VALUES (mb_now(), old.workspace_id, 'project.updated', old.id);
    ELSE
        INSERT INTO events (at, workspace_id, kind, subject) VALUES (mb_now(), new.workspace_id, 'project.updated', new.id);
    END IF;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_project_created AFTER INSERT ON items
    FOR EACH ROW WHEN (new.level = 'project') EXECUTE FUNCTION events_project();
CREATE OR REPLACE TRIGGER events_project_deleted AFTER DELETE ON items
    FOR EACH ROW WHEN (old.level = 'project') EXECUTE FUNCTION events_project();
-- a project archived or restored (MB-537): project.archived or project.restored, the project its subject
CREATE OR REPLACE FUNCTION events_project_archived() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, kind, subject)
    VALUES (mb_now(), new.workspace_id,
            CASE WHEN new.archived_at IS NULL THEN 'project.restored' ELSE 'project.archived' END, new.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_project_archived AFTER UPDATE OF archived_at ON items
    FOR EACH ROW WHEN (new.archived_at IS DISTINCT FROM old.archived_at) EXECUTE FUNCTION events_project_archived();

-- words for search (words.py: BM25 over posts, items and memories), as MorpheusBench's retrievers.words makes
-- them: lower case, each run of letters and digits joined by - _ or . kept whole and split into its parts,
-- stopwords out, a light stem. Tested word for word against it (tests/test_words.py).
CREATE OR REPLACE FUNCTION mb_stem(w text) RETURNS text LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE
        WHEN length(w) > 7 AND right(w, 5) = 'ingly' THEN left(w, -5)
        WHEN length(w) > 6 AND right(w, 4) = 'edly' THEN left(w, -4)
        WHEN length(w) > 5 AND right(w, 3) = 'ing' THEN left(w, -3)
        WHEN length(w) > 5 AND right(w, 3) IN ('ied', 'ies') THEN left(w, -3) || 'y'
        WHEN length(w) > 4 AND right(w, 2) IN ('ed', 'es', 'ly') THEN left(w, -2)
        WHEN length(w) > 3 AND right(w, 1) = 's' THEN left(w, -1)
        ELSE w END
$$;
CREATE OR REPLACE FUNCTION mb_words(t text) RETURNS SETOF text LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT mb_stem(x.p)
    FROM regexp_matches(lower(coalesce(t, '')), '[a-z0-9]+(?:[-_.][a-z0-9]+)*', 'g') AS m(w),
         LATERAL (SELECT m.w[1] UNION ALL SELECT regexp_split_to_table(m.w[1], '[-_.]') WHERE m.w[1] ~ '[-_.]') AS x(p)
    WHERE x.p <> ALL ('{a,an,and,are,as,at,be,been,but,by,can,could,did,do,does,for,from,had,has,have,how,i,if,in,into,is,it,its,me,my,no,not,of,on,or,our,so,that,the,their,them,then,there,these,they,this,to,was,we,were,what,when,where,which,who,why,will,with,would,you,your,about,after,all,also,any,just,more,than,up,out}'::text[])
$$;
-- the index: each document's length in words, and each word's count in it (term in C order, so a prefix is a range)
CREATE TABLE IF NOT EXISTS words_docs (
    kind text NOT NULL,
    doc_id bigint NOT NULL,
    len integer NOT NULL,
    PRIMARY KEY (kind, doc_id)
);
CREATE TABLE IF NOT EXISTS words_terms (
    kind text NOT NULL,
    term text COLLATE "C" NOT NULL,
    doc_id bigint NOT NULL,
    tf integer NOT NULL,
    PRIMARY KEY (kind, term, doc_id)
);
-- a document's postings, for the triggers that replace them: doc_id first, so a search by kind alone can't take it
-- for a term lookup (with stale statistics it did: 475 ms for two words over 400 memories)
DROP INDEX IF EXISTS words_terms_doc;
CREATE INDEX IF NOT EXISTS words_terms_by_doc ON words_terms(doc_id, kind);
CREATE OR REPLACE FUNCTION mb_words_index(p_kind text, p_id bigint, p_text text) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM words_terms WHERE kind = p_kind AND doc_id = p_id;
    DELETE FROM words_docs WHERE kind = p_kind AND doc_id = p_id;
    IF p_text IS NOT NULL THEN
        WITH counted AS (SELECT w AS term, count(*) AS tf FROM mb_words(p_text) AS w GROUP BY w),
             doc AS (INSERT INTO words_docs (kind, doc_id, len) SELECT p_kind, p_id, coalesce(sum(tf), 0) FROM counted)
        INSERT INTO words_terms (kind, term, doc_id, tf) SELECT p_kind, term, p_id, tf FROM counted;
    END IF;
END $$;
-- a post is its channel's name and its own words (the bench's thread_title + text); deleted, it's out
CREATE OR REPLACE FUNCTION mb_post_words(p_id bigint) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT coalesce(c.name, '') || ' ' || coalesce(m.body, '')
    FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.id = p_id AND m.deleted = 0
$$;
CREATE OR REPLACE FUNCTION mb_words_post() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        PERFORM mb_words_index('post', old.id, NULL);
        RETURN NULL;
    END IF;
    PERFORM mb_words_index('post', new.id, mb_post_words(new.id));
    RETURN NULL;
END $$;
-- a channel's new name is in every post's words, and its posts go to the search service again
CREATE OR REPLACE FUNCTION mb_words_channel() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    t double precision := extract(epoch FROM clock_timestamp());
BEGIN
    PERFORM mb_words_index('post', m.id, mb_post_words(m.id)) FROM messages m WHERE m.channel_id = new.id;
    INSERT INTO search_outbox (message_id, queued_at) SELECT id, t FROM messages WHERE channel_id = new.id
        ON CONFLICT (message_id) DO UPDATE SET queued_at = excluded.queued_at;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER words_post_insert AFTER INSERT ON messages FOR EACH ROW EXECUTE FUNCTION mb_words_post();
CREATE OR REPLACE TRIGGER words_post_update AFTER UPDATE OF body, deleted, channel_id ON messages
    FOR EACH ROW EXECUTE FUNCTION mb_words_post();
CREATE OR REPLACE TRIGGER words_post_delete AFTER DELETE ON messages FOR EACH ROW EXECUTE FUNCTION mb_words_post();
-- the tsvector index it replaced (ts_rank, thread 9495's and before): gone
DROP TRIGGER IF EXISTS messages_fts_insert ON messages;
DROP TRIGGER IF EXISTS messages_fts_update ON messages;
DROP TRIGGER IF EXISTS messages_fts_delete ON messages;
DROP TRIGGER IF EXISTS items_fts_insert ON items;
DROP TRIGGER IF EXISTS items_fts_update ON items;
DROP TRIGGER IF EXISTS items_fts_delete ON items;
DROP TABLE IF EXISTS messages_fts;
DROP TABLE IF EXISTS items_fts;
DROP FUNCTION IF EXISTS messages_fts_keep();
DROP FUNCTION IF EXISTS items_fts_keep();
DROP FUNCTION IF EXISTS mb_search_doc(text, text);
DROP FUNCTION IF EXISTS mb_search_text(text);
DROP FUNCTION IF EXISTS mb_unaccent(text);
DROP TEXT SEARCH CONFIGURATION IF EXISTS mb_search;
DROP TEXT SEARCH DICTIONARY IF EXISTS mb_english_stem;

-- the search service's outbox (search.py): every post that's new, edited, deleted or renamed
CREATE OR REPLACE FUNCTION search_outbox_queue() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    t double precision := extract(epoch FROM clock_timestamp());
BEGIN
    IF TG_OP = 'DELETE' THEN
        INSERT INTO search_outbox (message_id, queued_at) VALUES (old.id, t)
            ON CONFLICT (message_id) DO UPDATE SET queued_at = excluded.queued_at;
        RETURN NULL;
    END IF;
    INSERT INTO search_outbox (message_id, queued_at) VALUES (new.id, t)
        ON CONFLICT (message_id) DO UPDATE SET queued_at = excluded.queued_at;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER search_outbox_insert AFTER INSERT ON messages
    FOR EACH ROW EXECUTE FUNCTION search_outbox_queue();
CREATE OR REPLACE TRIGGER search_outbox_update AFTER UPDATE OF body, deleted, channel_id ON messages
    FOR EACH ROW EXECUTE FUNCTION search_outbox_queue();
CREATE OR REPLACE TRIGGER words_channel_renamed AFTER UPDATE OF name ON channels
    FOR EACH ROW WHEN (new.name IS DISTINCT FROM old.name) EXECUTE FUNCTION mb_words_channel();
CREATE OR REPLACE TRIGGER search_outbox_delete AFTER DELETE ON messages
    FOR EACH ROW EXECUTE FUNCTION search_outbox_queue();

-- items' words (search.ranked): ref, title and body, so a ref typed whole (AGC-16) finds its item (James, thread 9495
-- [16492]: it found posts about AGC-16 but not the task)
CREATE OR REPLACE FUNCTION mb_words_item() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        PERFORM mb_words_index('item', old.id, NULL);
    ELSE
        PERFORM mb_words_index('item', new.id, coalesce(new.ref, '') || ' ' || new.title || ' ' || coalesce(new.body, ''));
    END IF;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER words_item_insert AFTER INSERT ON items FOR EACH ROW EXECUTE FUNCTION mb_words_item();
CREATE OR REPLACE TRIGGER words_item_update AFTER UPDATE OF ref, title, body ON items
    FOR EACH ROW WHEN (old.ref IS DISTINCT FROM new.ref OR old.title IS DISTINCT FROM new.title
                       OR old.body IS DISTINCT FROM new.body)
    EXECUTE FUNCTION mb_words_item();
CREATE OR REPLACE TRIGGER words_item_delete AFTER DELETE ON items FOR EACH ROW EXECUTE FUNCTION mb_words_item();

-- agents' memories (memory.py, thread 7286): what a member keeps for itself, seen by it alone. Words through
-- the words index (kind 'memory'); meaning through memory_outbox, which search.drain sends to the search
-- service as kind 'memory' (its owner the doc's author). refs: the post ids it came from (JSON).
CREATE TABLE IF NOT EXISTS memories (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL REFERENCES workspaces(id),
    member_id bigint NOT NULL REFERENCES members(id),
    kind text NOT NULL DEFAULT 'note',
    body text NOT NULL,
    refs text NOT NULL DEFAULT '[]',
    created_at double precision NOT NULL,
    updated_at double precision NOT NULL,
    deleted integer NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS memories_member ON memories(member_id, workspace_id, updated_at) WHERE deleted = 0;
-- the board's notes (notes.py, MB-443): memories @board owns (board 1), each about a channel, read by whoever can see
-- every post it cites. Words kind 'note', and the search service's kind 'note'.
ALTER TABLE memories ADD COLUMN IF NOT EXISTS board integer NOT NULL DEFAULT 0;
ALTER TABLE memories ADD COLUMN IF NOT EXISTS about text;
ALTER TABLE memories ADD COLUMN IF NOT EXISTS channel_id bigint;
CREATE INDEX IF NOT EXISTS memories_channel ON memories(channel_id, updated_at) WHERE board = 1 AND deleted = 0;
-- each memory's refs, by post: a post found lifts the notes that cite it
CREATE TABLE IF NOT EXISTS memory_posts (
    memory_id bigint NOT NULL,
    post_id bigint NOT NULL,
    PRIMARY KEY (memory_id, post_id)
);
CREATE INDEX IF NOT EXISTS memory_posts_post ON memory_posts(post_id);
INSERT INTO memory_posts (memory_id, post_id)
    SELECT y.id, x::bigint FROM memories y, jsonb_array_elements_text(y.refs::jsonb) x
    WHERE NOT EXISTS (SELECT 1 FROM memory_posts) ON CONFLICT DO NOTHING;
-- how far each channel's notes reach (notes.py): its posts after noted_upto are new; tries: the writer's failed
-- replies for its next span (at notes.TRIES, the span is noted without notes)
CREATE TABLE IF NOT EXISTS note_channels (
    channel_id bigint PRIMARY KEY,
    noted_upto bigint NOT NULL,
    noted_at double precision NOT NULL,
    tries integer NOT NULL DEFAULT 0
);
-- where notes start (notes.start): the newest post when the writer first ran, so the posts before it are never
-- noted and a board's history isn't one large first bill (morpheus, thread 7286 [10157])
CREATE TABLE IF NOT EXISTS notes_start (
    one integer PRIMARY KEY DEFAULT 1 CHECK (one = 1),
    post_id bigint NOT NULL,
    started_at double precision NOT NULL
);
-- the writer's Message Batches (notes.tick), one in flight at a time: Anthropic's batch id, its spans by custom_id
-- ({"c<channel>-<end>": {channel_id, start, end}}, JSON), and once it has ended its tokens and what it changed
CREATE TABLE IF NOT EXISTS note_batches (
    id text PRIMARY KEY,
    model text NOT NULL,
    spans text NOT NULL,
    created_at double precision NOT NULL,
    ended_at double precision,
    input bigint NOT NULL DEFAULT 0,
    output bigint NOT NULL DEFAULT 0,
    cache_read bigint NOT NULL DEFAULT 0,
    cache_write bigint NOT NULL DEFAULT 0,
    result text
);
CREATE INDEX IF NOT EXISTS note_batches_open ON note_batches(created_at) WHERE ended_at IS NULL;
CREATE TABLE IF NOT EXISTS memory_outbox (
    memory_id bigint PRIMARY KEY,
    queued_at double precision NOT NULL
);
-- a memory's words: an agent's, its own; a note's, its channel's name, then 'YYYY-MM-DD: note', the day of the latest
-- post it cites. NULL when it's forgotten or closed.
CREATE OR REPLACE FUNCTION mb_memory_words(p_id bigint) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN y.board = 0 THEN y.body
                ELSE coalesce(c.name, '') || E'\n'
                     || coalesce(to_char(to_timestamp(last.at) AT TIME ZONE 'UTC', 'YYYY-MM-DD'), '') || ': ' || y.body END
    FROM memories y
    LEFT JOIN channels c ON c.id = y.channel_id
    LEFT JOIN LATERAL (SELECT max(m.created_at) AS at FROM memory_posts p JOIN messages m ON m.id = p.post_id
                       WHERE p.memory_id = y.id) last ON true
    WHERE y.id = p_id AND y.deleted = 0
$$;
CREATE OR REPLACE FUNCTION memory_changed() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    mid bigint := CASE WHEN TG_OP = 'DELETE' THEN old.id ELSE new.id END;
BEGIN
    DELETE FROM memory_posts WHERE memory_id = mid;
    IF TG_OP = 'DELETE' THEN
        PERFORM mb_words_index(CASE WHEN old.board = 1 THEN 'note' ELSE 'memory' END, mid, NULL);
    ELSE
        INSERT INTO memory_posts (memory_id, post_id)
            SELECT mid, x::bigint FROM jsonb_array_elements_text(new.refs::jsonb) x ON CONFLICT DO NOTHING;
        PERFORM mb_words_index(CASE WHEN new.board = 1 THEN 'note' ELSE 'memory' END, mid, mb_memory_words(mid));
    END IF;
    INSERT INTO memory_outbox (memory_id, queued_at) VALUES (mid, extract(epoch FROM clock_timestamp()))
        ON CONFLICT (memory_id) DO UPDATE SET queued_at = excluded.queued_at;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER memory_insert AFTER INSERT ON memories FOR EACH ROW EXECUTE FUNCTION memory_changed();
CREATE OR REPLACE TRIGGER memory_update AFTER UPDATE OF body, kind, about, refs, deleted, workspace_id, channel_id
    ON memories FOR EACH ROW EXECUTE FUNCTION memory_changed();
CREATE OR REPLACE TRIGGER memory_delete AFTER DELETE ON memories FOR EACH ROW EXECUTE FUNCTION memory_changed();
-- a deleted memory or note keeps no words (MB-649; pointman.ai/privacy, "How long we keep it"): rows from before,
-- once. A forgotten memory or closed channel note loses its body and about, a file's deleted note its body, and the
-- audit's note.delete rows the text they kept; each row keeps who and when (db.migrate takes those notes' posts)
UPDATE memories SET body = '', about = NULL WHERE deleted <> 0 AND (body <> '' OR about IS NOT NULL);
UPDATE notes SET body = '' WHERE deleted <> 0 AND body <> '';
UPDATE audit SET detail = NULLIF((detail::jsonb - 'text')::text, '{}')
WHERE action = 'note.delete' AND detail LIKE '%"text"%';

-- traces (MB-669, typed/traces.py): every agent run's events, sent by the node that ran it as they happen, secrets
-- already masked there. The machine a run went to (its wake's): only that machine's node sends its events
ALTER TABLE agent_runs ADD COLUMN IF NOT EXISTS machine_id bigint REFERENCES machines(id);
-- a run's events in order, from seq 0 with no gaps: the prompt, what it wrote and thought, each tool call and its
-- result, each turn's end. Text at most 16 KB (cut says it was longer: the run's log has the rest). channel_id: the
-- channel a tool call's input names (a board call's `channel`), so a run's work in another channel shows in that one's
CREATE TABLE IF NOT EXISTS run_events (
    id bigint GENERATED BY DEFAULT AS IDENTITY UNIQUE,
    run_id bigint NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    seq bigint NOT NULL,
    at double precision NOT NULL,
    kind text NOT NULL,
    model text,
    tool text,
    call text,
    parent_call text,
    request text,
    text text,
    cut integer NOT NULL DEFAULT 0,
    error integer NOT NULL DEFAULT 0,
    tokens_in bigint,
    tokens_out bigint,
    tokens_cached bigint,
    cost_usd double precision,
    ms bigint,
    channel_id bigint,
    PRIMARY KEY (run_id, seq)
);
CREATE INDEX IF NOT EXISTS run_events_channel ON run_events(channel_id, run_id) WHERE channel_id IS NOT NULL;
-- the one-off moves of stored rows core has made (db._migrate_data): each runs at the first start that has it, never again
CREATE TABLE IF NOT EXISTS core_moves_done (
    move text PRIMARY KEY,
    at double precision NOT NULL
);
-- each run's whole log, gzipped (AttachRunLog): a blob in storage (the bucket), never a file on core's disk
CREATE TABLE IF NOT EXISTS run_logs (
    run_id bigint PRIMARY KEY REFERENCES agent_runs(id) ON DELETE CASCADE,
    blob text NOT NULL,
    bytes bigint NOT NULL,
    attached_at double precision NOT NULL
);
-- which events each run.events event brought (Event.run_events): its run's seqs first_seq..last_seq. Pruned with
-- the event log
CREATE TABLE IF NOT EXISTS run_event_batches (
    event_id bigint PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
    run_id bigint NOT NULL,
    first_seq bigint NOT NULL,
    last_seq bigint NOT NULL
);
-- the runs of a channel (GetTrace)
CREATE INDEX IF NOT EXISTS agent_runs_channel ON agent_runs(channel_id);
-- the logs of a deleted thread's runs (board.forget_runs): their bytes leave storage once the delete commits
-- (typed/traces.collect_logs, from the route that deleted it, else the hourly prune)
CREATE TABLE IF NOT EXISTS run_logs_gone (
    blob text PRIMARY KEY,
    at double precision NOT NULL
);
-- a finished run's summary for the traces list (ListTraces): its totals in each thread it worked in, as of its
-- last seq then (server/traces.summarize)
CREATE TABLE IF NOT EXISTS run_summaries (
    run_id bigint PRIMARY KEY REFERENCES agent_runs(id) ON DELETE CASCADE,
    last_seq bigint NOT NULL,
    summary text NOT NULL
);
-- a finished run's turns as GetTrace draws them (typed/traces.runs_of; boardsmith, thread 23172 [23578]): `words` 1
-- with its words (for those who may read them), 0 its shape alone, as of its last seq. Any change to its events
-- (a late batch, the prune taking its words, its thread deleted) drops them, by the statement triggers below; the
-- hourly prune also drops the worded ones of runs past their workspace's trace_days
CREATE TABLE IF NOT EXISTS run_turns (
    run_id bigint NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    words integer NOT NULL,
    last_seq bigint NOT NULL,
    turns text NOT NULL,
    PRIMARY KEY (run_id, words)
);
CREATE OR REPLACE FUNCTION run_turns_stale() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM run_turns WHERE run_id IN (SELECT DISTINCT run_id FROM changed);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER run_turns_inserted AFTER INSERT ON run_events REFERENCING NEW TABLE AS changed
    FOR EACH STATEMENT EXECUTE FUNCTION run_turns_stale();
CREATE OR REPLACE TRIGGER run_turns_updated AFTER UPDATE ON run_events REFERENCING NEW TABLE AS changed
    FOR EACH STATEMENT EXECUTE FUNCTION run_turns_stale();
CREATE OR REPLACE TRIGGER run_turns_deleted AFTER DELETE ON run_events REFERENCING OLD TABLE AS changed
    FOR EACH STATEMENT EXECUTE FUNCTION run_turns_stale();
-- an event's words, in the words index as kind trace (its tool's name and its text), and the meaning of an agent's
-- own words (its prompt, text and thinking) queued for the search service (search.drain_traces), as memories' are.
-- Tool calls and results stay words alone: a machine's month of them would take the service's CPU many hours, and the
-- words index finds an exact name or error better anyway (boardsmith, thread 23172 [23332])
CREATE TABLE IF NOT EXISTS trace_outbox (
    run_event_id bigint PRIMARY KEY,
    queued_at double precision NOT NULL
);
CREATE OR REPLACE FUNCTION mb_words_trace() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        PERFORM mb_words_index('trace', old.id, NULL);
        IF old.kind IN ('prompt', 'text', 'thinking') THEN
            INSERT INTO trace_outbox (run_event_id, queued_at) VALUES (old.id, extract(epoch FROM clock_timestamp()))
                ON CONFLICT (run_event_id) DO UPDATE SET queued_at = excluded.queued_at;
        END IF;
        RETURN NULL;
    END IF;
    PERFORM mb_words_index('trace', new.id, CASE WHEN new.text IS NOT NULL THEN coalesce(new.tool, '') || ' ' || new.text END);
    IF new.kind IN ('prompt', 'text', 'thinking') THEN
        INSERT INTO trace_outbox (run_event_id, queued_at) VALUES (new.id, extract(epoch FROM clock_timestamp()))
            ON CONFLICT (run_event_id) DO UPDATE SET queued_at = excluded.queued_at;
    END IF;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER words_trace_insert AFTER INSERT ON run_events
    FOR EACH ROW WHEN (new.text IS NOT NULL) EXECUTE FUNCTION mb_words_trace();
CREATE OR REPLACE TRIGGER words_trace_delete AFTER DELETE ON run_events
    FOR EACH ROW WHEN (old.text IS NOT NULL) EXECUTE FUNCTION mb_words_trace();
-- its words taken away (typed/traces.prune, past its workspace's trace_days): out of the index, and the service told
CREATE OR REPLACE TRIGGER words_trace_update AFTER UPDATE OF text ON run_events
    FOR EACH ROW WHEN (old.text IS DISTINCT FROM new.text) EXECUTE FUNCTION mb_words_trace();
-- how many days each workspace keeps its agents' runs' words (Workspace.trace_days; James, thread 23172 [23403]):
-- 90 for a new one, 0 for good. Once, when the column comes: the workspaces @james owns keep everything, as he asked
DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema()
                   AND table_name = 'workspaces' AND column_name = 'trace_days') THEN
        ALTER TABLE workspaces ADD COLUMN trace_days integer NOT NULL DEFAULT 90;
        UPDATE workspaces SET trace_days = 0 WHERE id IN (
            SELECT w.workspace_id FROM workspace_members w JOIN members m ON m.id = w.member_id
            WHERE m.handle = 'james' AND w.role = 'owner');
        INSERT INTO audit (at, workspace_id, member_id, action, target, detail)
            SELECT extract(epoch FROM clock_timestamp()), w.id, m.id, 'workspace.update', 'ws_' || w.id,
                   '{"trace_days":{"from":90,"to":0},"why":"James''s pick, thread 23172 [23403]"}'
            FROM workspaces w, members m WHERE w.trace_days = 0 AND m.handle = 'james';
    END IF;
END $$;
-- every post, item and memory into the words index again (a board from before it, or a copy: pgcopy), a statement
-- for all of them rather than one a document (memreview, thread 7286: 10.5k posts took 12 s one by one, the
-- first start holding its locks throughout). The words are mb_post_words' and the triggers'.
CREATE OR REPLACE FUNCTION mb_words_docs() RETURNS TABLE (kind text, id bigint, t text) LANGUAGE sql STABLE AS $$
    SELECT 'post', m.id, coalesce(c.name, '') || ' ' || coalesce(m.body, '')
        FROM messages m JOIN channels c ON c.id = m.channel_id WHERE m.deleted = 0
    UNION ALL SELECT 'item', i.id, coalesce(i.ref, '') || ' ' || i.title || ' ' || coalesce(i.body, '') FROM items i
    UNION ALL SELECT CASE WHEN y.board = 1 THEN 'note' ELSE 'memory' END, y.id, mb_memory_words(y.id)
        FROM memories y WHERE y.deleted = 0
    UNION ALL SELECT 'trace', e.id, coalesce(e.tool, '') || ' ' || e.text FROM run_events e WHERE e.text IS NOT NULL
$$;
CREATE OR REPLACE FUNCTION mb_words_rebuild() RETURNS bigint LANGUAGE plpgsql AS $$
BEGIN
    TRUNCATE words_terms, words_docs;
    INSERT INTO words_terms (kind, term, doc_id, tf)
        SELECT d.kind, w, d.id, count(*) FROM mb_words_docs() d, LATERAL mb_words(d.t) AS w GROUP BY d.kind, d.id, w;
    INSERT INTO words_docs (kind, doc_id, len)
        SELECT d.kind, d.id, coalesce(n.len, 0) FROM mb_words_docs() d
        LEFT JOIN (SELECT x.kind, x.doc_id, sum(x.tf) AS len FROM words_terms x GROUP BY x.kind, x.doc_id) n
            ON n.kind = d.kind AND n.doc_id = d.id;
    -- the planner's statistics now, not when autovacuum gets to it: without them the first searches after a
    -- rebuild planned badly (5 s on 10.5k posts)
    ANALYZE words_terms;
    ANALYZE words_docs;
    RETURN (SELECT count(*) FROM words_docs);
END $$;
DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM words_docs) THEN
        PERFORM mb_words_rebuild();
    END IF;
END $$;
-- items indexed before their ref was in their words (16492) get it now, once: a few hundred items, a statement each
DO $$ BEGIN
    IF EXISTS (SELECT 1 FROM items i WHERE i.ref IS NOT NULL AND EXISTS (SELECT 1 FROM words_docs d WHERE d.kind = 'item')
               AND (SELECT w FROM mb_words(i.ref) AS w LIMIT 1) IS NOT NULL     -- a ref with no word can never match
               AND NOT EXISTS (SELECT 1 FROM words_terms t WHERE t.kind = 'item' AND t.doc_id = i.id
                               AND t.term = (SELECT w FROM mb_words(i.ref) AS w LIMIT 1))) THEN
        PERFORM mb_words_index('item', i.id, coalesce(i.ref, '') || ' ' || i.title || ' ' || coalesce(i.body, ''))
        FROM items i;
    END IF;
END $$;

-- what a person's ranked search showed (search.shown): the first 10, by position, kept 90 days, for
-- click-through by position with engagement's source=search opens
CREATE TABLE IF NOT EXISTS search_impressions (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    member_id bigint NOT NULL,
    query_key text NOT NULL,
    subject_kind text NOT NULL,
    subject_id bigint NOT NULL,
    position integer NOT NULL,
    at double precision NOT NULL
);
CREATE INDEX IF NOT EXISTS search_impressions_at ON search_impressions(at);
CREATE INDEX IF NOT EXISTS search_impressions_subject ON search_impressions(subject_kind, subject_id, query_key);

-- the search service's outbox for items (search.py), as search_outbox for posts: every item that's new,
-- edited, moved to another workspace or deleted; filled with every item when it's first made
DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_tables WHERE schemaname = current_schema() AND tablename = 'search_outbox_items') THEN
        CREATE TABLE search_outbox_items (
            item_id bigint PRIMARY KEY,
            queued_at double precision NOT NULL
        );
        INSERT INTO search_outbox_items (item_id, queued_at) SELECT id, extract(epoch FROM clock_timestamp()) FROM items;
    END IF;
END $$;
CREATE OR REPLACE FUNCTION search_outbox_items_queue() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO search_outbox_items (item_id, queued_at)
        VALUES (CASE WHEN TG_OP = 'DELETE' THEN old.id ELSE new.id END, extract(epoch FROM clock_timestamp()))
        ON CONFLICT (item_id) DO UPDATE SET queued_at = excluded.queued_at;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER search_outbox_items_insert AFTER INSERT ON items
    FOR EACH ROW EXECUTE FUNCTION search_outbox_items_queue();
CREATE OR REPLACE TRIGGER search_outbox_items_update AFTER UPDATE OF title, body, workspace_id ON items
    FOR EACH ROW EXECUTE FUNCTION search_outbox_items_queue();
CREATE OR REPLACE TRIGGER search_outbox_items_delete AFTER DELETE ON items
    FOR EACH ROW EXECUTE FUNCTION search_outbox_items_queue();

-- a token's kind, from who holds it (db.migrate_workspaces): every token made, by whatever makes it
CREATE OR REPLACE FUNCTION tokens_kind() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE tokens SET kind = CASE WHEN role = 'daemon' THEN 'node'
                                  WHEN member_id IN (SELECT id FROM members WHERE kind IN ('agent', 'robot'))
                                       THEN 'agent'
                                  ELSE 'app' END
        WHERE id = new.id;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER tokens_kind AFTER INSERT ON tokens
    FOR EACH ROW WHEN (new.kind IS NULL) EXECUTE FUNCTION tokens_kind();
-- an extension's robot holds no token (EXT-83): what the extension posts comes through the node that runs it
CREATE OR REPLACE FUNCTION tokens_not_extensions() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM members WHERE id = new.member_id AND extension IS NOT NULL) THEN
        RAISE EXCEPTION 'an extension''s robot holds no token';
    END IF;
    RETURN new;
END $$;
CREATE OR REPLACE TRIGGER tokens_not_extensions BEFORE INSERT OR UPDATE OF member_id ON tokens
    FOR EACH ROW EXECUTE FUNCTION tokens_not_extensions();

-- terminals from the apps (terminals.py, docs/dev/terminals.md, MB-259). A question an agent's pane is
-- blocked on, as a card in its channel (the post's `question`): a change of state is a question.updated
-- event, about the card's post
CREATE TABLE IF NOT EXISTS questions (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    channel_id bigint NOT NULL,
    message_id bigint NOT NULL,
    machine_id bigint NOT NULL REFERENCES machines(id),
    member_id bigint NOT NULL REFERENCES members(id),
    pane text NOT NULL,
    kind text NOT NULL,
    text text NOT NULL,
    options text NOT NULL,
    state text NOT NULL DEFAULT 'open',
    answer text,
    answered_by bigint REFERENCES members(id),
    answered_at double precision,
    request_id bigint,
    created_at double precision NOT NULL,
    updated_at double precision NOT NULL
);
CREATE INDEX IF NOT EXISTS questions_message ON questions(message_id);
CREATE INDEX IF NOT EXISTS questions_open ON questions(machine_id, pane) WHERE state = 'open';
CREATE OR REPLACE FUNCTION events_question() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, channel_id, kind, subject)
    VALUES (mb_now(), new.workspace_id, new.channel_id, 'question.updated', new.message_id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE UPDATE ON questions
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_question_changed AFTER UPDATE OF state, answer ON questions
    FOR EACH ROW WHEN (new.state IS DISTINCT FROM old.state OR new.answer IS DISTINCT FROM old.answer)
    EXECUTE FUNCTION events_question();
-- each terminal opened (a session watched, or a shell): who, where, how long and how many bytes, never
-- what. Its frames go through core's memory only (the relay); the row is its record
CREATE TABLE IF NOT EXISTS terminals (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    member_id bigint NOT NULL REFERENCES members(id),
    token_id bigint,
    machine_id bigint NOT NULL REFERENCES machines(id),
    kind text NOT NULL,
    agent_id bigint REFERENCES members(id),
    channel_id bigint,
    folder text,
    request_id bigint,
    opened_at double precision NOT NULL,
    closed_at double precision,
    close_reason text,
    bytes_up bigint NOT NULL DEFAULT 0,
    bytes_down bigint NOT NULL DEFAULT 0,
    driver_id bigint REFERENCES members(id),   -- the agent that may type here (docs/dev/agent-terminals.md), for
    driver_until double precision,             -- routing: the node decides, from the signed open or a sealed control
    driver_mode text,                          -- read, or type (and read)
    pane_ref text,                             -- the layout pane an agent opened it from (the pane's `ref`)
    command text                               -- a shell's one line it runs, as the device signed it (EXT-16)
);
ALTER TABLE terminals ADD COLUMN IF NOT EXISTS driver_id bigint REFERENCES members(id);
ALTER TABLE terminals ADD COLUMN IF NOT EXISTS driver_until double precision;
ALTER TABLE terminals ADD COLUMN IF NOT EXISTS pane_ref text;
ALTER TABLE terminals ADD COLUMN IF NOT EXISTS driver_mode text;
ALTER TABLE terminals ADD COLUMN IF NOT EXISTS command text;
CREATE INDEX IF NOT EXISTS terminals_open ON terminals(id) WHERE closed_at IS NULL;
-- panes (panes.py, docs/dev/panes.md; MB-339): a person's view of an extension's data, filled by a node
CREATE TABLE IF NOT EXISTS panes (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    member_id bigint NOT NULL REFERENCES members(id),
    opened_by bigint REFERENCES members(id),
    machine_id bigint NOT NULL REFERENCES machines(id),
    extension text NOT NULL,
    pane text NOT NULL,
    target text NOT NULL,
    key text NOT NULL,
    format text,
    title text,
    request_id bigint,
    opened_at double precision NOT NULL,
    closed_at double precision,
    close_reason text,
    token_id bigint,                    -- the app token that opened it (panes_held, after a restart too)
    bytes_down bigint,                  -- a video or call pane's, on its direct paths, as its node counted them
    bytes_up bigint,                    -- a call pane's mic, likewise (call.md)
    group_of bigint                     -- a group's member (EXT-65): its first pane, whose close by its person closes it
);
ALTER TABLE panes ADD COLUMN IF NOT EXISTS token_id bigint;
ALTER TABLE panes ADD COLUMN IF NOT EXISTS bytes_down bigint;
ALTER TABLE panes ADD COLUMN IF NOT EXISTS bytes_up bigint;
ALTER TABLE panes ADD COLUMN IF NOT EXISTS group_of bigint;
-- who controls a pane now (docs/dev/panes.md, "Remote control"; EXT-58): {machine, extension, pane, by, until,
-- reason} as its node last said, `until` null once nobody does. Each change is a pane.controlled for its person's
-- apps, which show the banner on the Mac being controlled
ALTER TABLE panes ADD COLUMN IF NOT EXISTS control text;
CREATE OR REPLACE FUNCTION events_pane_control() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, member_id, kind, subject)
    VALUES (mb_now(), new.workspace_id, new.member_id, 'pane.controlled', new.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE UPDATE OF control ON panes
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_pane_control AFTER UPDATE OF control ON panes
    FOR EACH ROW WHEN (new.control IS DISTINCT FROM old.control) EXECUTE FUNCTION events_pane_control();
CREATE INDEX IF NOT EXISTS panes_open ON panes(member_id) WHERE closed_at IS NULL;
-- what a blocks or board pane last showed its person, by what it shows (panes.key_of)
CREATE TABLE IF NOT EXISTS pane_snapshots (
    member_id bigint NOT NULL REFERENCES members(id),
    key text NOT NULL,
    format text NOT NULL,
    title text,
    content text NOT NULL,
    as_of double precision NOT NULL,
    PRIMARY KEY (member_id, key)
);
-- a person's panes and where they go, in each workspace: each of their devices its own, and one shared by
-- the devices they set to share (device_id NULL; thread 7235). device_id, unclaimed and its events are
-- below, after devices
CREATE TABLE IF NOT EXISTS layouts (
    member_id bigint NOT NULL REFERENCES members(id),
    workspace_id bigint NOT NULL,
    version bigint NOT NULL,
    layout text NOT NULL,
    updated_at double precision NOT NULL,
    updated_by bigint REFERENCES members(id),
    PRIMARY KEY (member_id, workspace_id)
);
-- a project an extension serves (project_sources.py, MB-376): its extension, the pane that shows its board and
-- that pane's target; a project with no row is core's own
CREATE TABLE IF NOT EXISTS project_sources (
    item_id bigint PRIMARY KEY REFERENCES items(id),
    extension text NOT NULL,
    open text NOT NULL,
    target text NOT NULL,
    created_at double precision NOT NULL
);
-- the Project pane replaced the board pane (James, thread 5179 [5880]): layouts move over once
UPDATE layouts SET layout = replace(layout, '"kind":"board"', '"kind":"project"')
    WHERE layout LIKE '%"kind":"board"%';
-- a person's app settings (person_config.py, MB-365): dotted keys, the same on every device of theirs;
-- a change is a `config.updated` for them, in each of their workspaces
CREATE TABLE IF NOT EXISTS person_config (
    member_id bigint PRIMARY KEY REFERENCES members(id),
    version bigint NOT NULL,
    config text NOT NULL,
    updated_at double precision NOT NULL,
    updated_by bigint REFERENCES members(id)
);
-- settings per device and per group (person_config.py; James, thread 7945 [8125]): `config` is app.toml's layer,
-- `layers` the others by their `on` ({"mobile": {...}, "iphone": {...}}), `groups` app.toml's [groups] in order
ALTER TABLE person_config ADD COLUMN IF NOT EXISTS layers text NOT NULL DEFAULT '{}';
ALTER TABLE person_config ADD COLUMN IF NOT EXISTS groups text NOT NULL DEFAULT '[]';
CREATE OR REPLACE FUNCTION events_config() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, member_id, kind, subject)
    SELECT mb_now(), wm.workspace_id, new.member_id, 'config.updated', new.version
    FROM workspace_members wm WHERE wm.member_id = new.member_id;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON person_config
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_config AFTER INSERT OR UPDATE ON person_config
    FOR EACH ROW EXECUTE FUNCTION events_config();
-- a person's own theme files (themes.py, MB-382), the same on every device of theirs: one version for all of
-- them here, and a row for each file; a change is a `themes.updated` for them, in each of their workspaces
CREATE TABLE IF NOT EXISTS person_themes (
    member_id bigint PRIMARY KEY REFERENCES members(id),
    version bigint NOT NULL,
    updated_at double precision NOT NULL,
    updated_by bigint REFERENCES members(id)
);
-- (9653467e kept them all in one JSON column here, never on main)
ALTER TABLE person_themes DROP COLUMN IF EXISTS themes;
CREATE TABLE IF NOT EXISTS person_theme_files (
    member_id bigint NOT NULL REFERENCES members(id),
    id text NOT NULL,
    toml text NOT NULL,
    updated_at double precision NOT NULL,
    PRIMARY KEY (member_id, id)
);
-- the node token whose key a person approved (vault.approve, MB-382's review): only it speaks for the machine
-- (its person's settings and themes), and a key sent with another token, even the same key, is a change to
-- approve again. Keys approved before this were sent with the token they have now
ALTER TABLE machine_keys ADD COLUMN IF NOT EXISTS approved_token_name text;
UPDATE machine_keys SET approved_token_name = token_name
    WHERE approved_key IS NOT NULL AND approved_token_name IS NULL AND approved_key = public_key;
CREATE OR REPLACE FUNCTION events_themes() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, member_id, kind, subject)
    SELECT mb_now(), wm.workspace_id, new.member_id, 'themes.updated', new.version
    FROM workspace_members wm WHERE wm.member_id = new.member_id;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON person_themes
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_themes AFTER INSERT OR UPDATE ON person_themes
    FOR EACH ROW EXECUTE FUNCTION events_themes();
-- the panes switch moved into the settings (James, thread 4841 [5634]): its rows once, then its table goes
DO $$ BEGIN
    IF to_regclass('pane_settings') IS NOT NULL THEN
        INSERT INTO person_config (member_id, version, config, updated_at, updated_by)
        SELECT member_id, 1, json_build_object('app.panes.agents', agents = 1,
                                               'app.panes.blocked', blocked::json)::text, updated_at, member_id
        FROM pane_settings ON CONFLICT (member_id) DO NOTHING;
        DROP TABLE pane_settings;
    END IF;
END $$;
CREATE INDEX IF NOT EXISTS questions_request ON questions(request_id);
-- a device's own token (security review 2026-10-07, B2): minted by pairing from a device that was one
-- itself, or marked where core runs (`pointman token device`). Only these open terminals and answer
-- sessions' questions: a token made over the API (like the one in a Mac's agent.toml) never is one
ALTER TABLE tokens ADD COLUMN IF NOT EXISTS paired_at double precision;
ALTER TABLE pairings ADD COLUMN IF NOT EXISTS device integer NOT NULL DEFAULT 0;
-- each app's own key (devices.py; docs/dev/terminals-signing.md): P-256 in its Secure Enclave, the public
-- half here, for nodes to pin by fingerprint. Terminal opens and answers are signed with it
CREATE TABLE IF NOT EXISTS devices (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    member_id bigint NOT NULL REFERENCES members(id),
    token_id bigint,
    name text NOT NULL,
    public_key text NOT NULL,
    fingerprint text NOT NULL,
    created_at double precision NOT NULL,
    share_panes boolean NOT NULL DEFAULT false
);
CREATE UNIQUE INDEX IF NOT EXISTS devices_fingerprint ON devices(member_id, fingerprint);
-- panes per device (panes.py, thread 7235): a device that doesn't share uses its own layout, and none share
-- until their person says so
ALTER TABLE devices ADD COLUMN IF NOT EXISTS share_panes boolean NOT NULL DEFAULT false;
-- a device's kind, the built-in settings group it reads (person_config.py, thread 7945; loupe [8152]): each app says
-- it when it registers; the ones from before get theirs once from their names
ALTER TABLE devices ADD COLUMN IF NOT EXISTS kind text;
UPDATE devices SET kind = CASE WHEN name ~* '(^|[^a-z])ip(hone|ad)([^a-z]|$)' THEN 'mobile' ELSE 'desktop' END
WHERE kind IS NULL;
ALTER TABLE devices ALTER COLUMN kind SET NOT NULL;
ALTER TABLE layouts ADD COLUMN IF NOT EXISTS device_id bigint REFERENCES devices(id) ON DELETE CASCADE;
ALTER TABLE layouts DROP CONSTRAINT IF EXISTS layouts_pkey;
CREATE UNIQUE INDEX IF NOT EXISTS layouts_device ON layouts(member_id, workspace_id, COALESCE(device_id, 0));
-- each person's one layout from before is nobody's yet: it goes to the first of their devices that reads
-- it (the rows there when the column comes get true; new rows false)
ALTER TABLE layouts ADD COLUMN IF NOT EXISTS unclaimed boolean NOT NULL DEFAULT true;
ALTER TABLE layouts ALTER COLUMN unclaimed SET DEFAULT false;
-- a layout.updated's subject is whose layout it is: its device's id, or 0 for the shared one (v1/events.py
-- gives it only to the apps that use it)
CREATE OR REPLACE FUNCTION events_layout() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, member_id, kind, subject)
    VALUES (mb_now(), new.workspace_id, new.member_id, 'layout.updated', COALESCE(new.device_id, 0));
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON layouts
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_layout AFTER INSERT OR UPDATE ON layouts
    FOR EACH ROW EXECUTE FUNCTION events_layout();
-- permission rules for a machine's ~/.claude/settings.json (permissions.py, docs/dev/permissions.md, MB-335):
-- a request is a card in its channel (the post's `permission`); an owner approves it signed by a device and
-- core sends that machine's node permission.add. A change of state is a permission.updated event, about
-- the card's post
CREATE TABLE IF NOT EXISTS permission_requests (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    channel_id bigint NOT NULL,
    message_id bigint NOT NULL,
    asked_by bigint NOT NULL REFERENCES members(id),
    machine_id bigint NOT NULL REFERENCES machines(id),
    rule text NOT NULL,
    list text NOT NULL,
    file text NOT NULL,
    why text NOT NULL,
    state text NOT NULL DEFAULT 'open',
    decided_by bigint REFERENCES members(id),
    decided_at double precision,
    device text,
    request_id bigint,
    result text,
    created_at double precision NOT NULL,
    updated_at double precision NOT NULL
);
CREATE INDEX IF NOT EXISTS permission_requests_message ON permission_requests(message_id);
CREATE INDEX IF NOT EXISTS permission_requests_request ON permission_requests(request_id);
CREATE OR REPLACE FUNCTION events_permission() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, channel_id, kind, subject)
    VALUES (mb_now(), new.workspace_id, new.channel_id, 'permission.updated', new.message_id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE UPDATE ON permission_requests
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_permission_changed AFTER UPDATE OF state ON permission_requests
    FOR EACH ROW WHEN (new.state IS DISTINCT FROM old.state) EXECUTE FUNCTION events_permission();
-- spawns into a folder a node didn't allow asked an owner (spawn_folders.py), until a node took any folder (James,
-- thread 649 [12181])
DROP TABLE IF EXISTS spawn_folders;
DROP FUNCTION IF EXISTS events_folder();
-- the devices each machine's node has pinned, its roots, as its last heartbeat that said so (devices.py;
-- terminals-signing.md): fingerprints only, a JSON list
CREATE TABLE IF NOT EXISTS machine_devices (
    machine_id bigint PRIMARY KEY REFERENCES machines(id),
    devices text NOT NULL,
    updated_at double precision NOT NULL
);
-- a device's join (devices.py; terminals-signing.md, "One check per device"): the envelope a device that's in
-- signed to let it in, as JSON, its signer's fingerprint and when. A leave clears it. Since VEL-100 a device is in
-- without one; old nodes still ask for chains of them (GET /v1/node/devices/{fingerprint}/chain)
ALTER TABLE devices ADD COLUMN IF NOT EXISTS join_signed text;
ALTER TABLE devices ADD COLUMN IF NOT EXISTS approved_by text;
ALTER TABLE devices ADD COLUMN IF NOT EXISTS joined_at double precision;
-- an old key that let its replacement in on the same sign-in (devices.replace):
-- the new record took its place, so pane addresses and settings leave it out (pane_agents.devices_of)
ALTER TABLE devices ADD COLUMN IF NOT EXISTS replaced_by bigint REFERENCES devices(id) ON DELETE SET NULL;
-- a device taken out (devices.leave, or removed and registered again on its sign-in; VEL-100): since then every
-- device its person registers is in at once, so a removed one is the only one that isn't. Once, when the column
-- comes: the devices a leave, a removed device or a removed machine took out before (their audit's `left`), and
-- removed devices registered again since (`device.removed`'s own fingerprint), never let in since, stay out
DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema()
                   AND table_name = 'devices' AND column_name = 'left_at') THEN
        ALTER TABLE devices ADD COLUMN left_at double precision;
        UPDATE devices SET left_at = extract(epoch FROM clock_timestamp())
        WHERE join_signed IS NULL AND fingerprint IN (
            SELECT jsonb_array_elements_text(a.detail::jsonb -> 'left') FROM audit a
            WHERE a.action IN ('device.left', 'device.removed', 'node.token.revoke') AND a.detail LIKE '%"left"%'
            UNION SELECT a.detail::jsonb ->> 'fingerprint' FROM audit a WHERE a.action = 'device.removed');
    END IF;
END $$;
-- a device removed (DELETE /v1/me/devices/{device}; devices.forget): its fingerprint and the sign-in it was on, so
-- its app registering it again there finds it out, as one that left is, until it's let in or signed in again
-- (shipwright, thread 1018 [52845]). Taken when it registers again; gone with its sign-in
CREATE TABLE IF NOT EXISTS device_removals (
    member_id bigint NOT NULL REFERENCES members(id),
    fingerprint text NOT NULL,
    token_id bigint NOT NULL REFERENCES tokens(id) ON DELETE CASCADE,
    removed_at double precision NOT NULL,
    PRIMARY KEY (member_id, fingerprint)
);
-- the nonces of the joins and leaves core took lately: each one once
CREATE TABLE IF NOT EXISTS device_nonces (
    nonce text PRIMARY KEY,
    at double precision NOT NULL
);
-- a device registered, renamed, let in, taken out or forgotten, or a machine's roots changed: a device.updated for its
-- person, in each of their workspaces (its subject the device's id; GET /v1/me/devices has them as they are)
CREATE OR REPLACE FUNCTION events_device() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        INSERT INTO events (at, workspace_id, member_id, kind, subject)
        SELECT mb_now(), wm.workspace_id, old.member_id, 'device.updated', old.id
        FROM workspace_members wm WHERE wm.member_id = old.member_id;
    ELSE
        INSERT INTO events (at, workspace_id, member_id, kind, subject)
        SELECT mb_now(), wm.workspace_id, new.member_id, 'device.updated', new.id
        FROM workspace_members wm WHERE wm.member_id = new.member_id;
    END IF;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE OR DELETE ON devices
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_device AFTER INSERT OR DELETE ON devices
    FOR EACH ROW EXECUTE FUNCTION events_device();
CREATE OR REPLACE TRIGGER events_device_changed AFTER UPDATE OF name, join_signed, left_at ON devices
    FOR EACH ROW WHEN (new.name IS DISTINCT FROM old.name OR new.join_signed IS DISTINCT FROM old.join_signed
                       OR new.left_at IS DISTINCT FROM old.left_at)
    EXECUTE FUNCTION events_device();
-- (the fingerprints that came onto or left a machine's list)
CREATE OR REPLACE FUNCTION events_roots() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE was text := CASE WHEN TG_OP = 'UPDATE' THEN old.devices ELSE '[]' END;
BEGIN
    INSERT INTO events (at, workspace_id, member_id, kind, subject)
    SELECT mb_now(), wm.workspace_id, d.member_id, 'device.updated', d.id
    FROM devices d JOIN workspace_members wm ON wm.member_id = d.member_id
    WHERE d.fingerprint IN ((SELECT jsonb_array_elements_text(new.devices::jsonb)
                             EXCEPT SELECT jsonb_array_elements_text(was::jsonb))
                            UNION (SELECT jsonb_array_elements_text(was::jsonb)
                                   EXCEPT SELECT jsonb_array_elements_text(new.devices::jsonb)));
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON machine_devices
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_roots AFTER INSERT OR UPDATE ON machine_devices
    FOR EACH ROW EXECUTE FUNCTION events_roots();

-- until a second workspace exists, a new member joins the one there is; on a new board the first
-- person is its owner, and it takes their name
CREATE OR REPLACE FUNCTION members_join_the_workspace() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (SELECT COUNT(*) FROM workspaces) = 1 THEN
        INSERT INTO workspace_members (workspace_id, member_id, role, joined_at)
            VALUES (1, new.id, CASE WHEN new.kind IN ('agent', 'robot') THEN 'agent'
                WHEN NOT EXISTS (SELECT 1 FROM workspace_members WHERE workspace_id = 1
                                 AND role = 'owner') THEN 'owner'
                ELSE 'member' END, new.created_at)
            ON CONFLICT DO NOTHING;
        UPDATE workspaces SET slug = new.handle, name = new.name || '''s board'
            WHERE id = 1 AND slug = 'board' AND new.kind = 'human';
    END IF;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER members_join_the_workspace AFTER INSERT ON members
    FOR EACH ROW EXECUTE FUNCTION members_join_the_workspace();
-- the apps follow channels and members by events, not by asking again (ionet, thread 7376 [7455]):
-- channel.created when one's made, channel.updated when it's renamed or given a topic or an item,
-- channel.archived and channel.restored (MB-638); member.created when someone joins a
-- workspace, member.updated when their name, handle, picture, description, kind or role changes, or an agent
-- is taken away or brought back. Only those columns take the events' lock (last_seen and the rest are written
-- all the time)
CREATE OR REPLACE FUNCTION events_channel() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    what text := 'channel.updated';
BEGIN
    IF TG_OP = 'INSERT' THEN
        what := 'channel.created';
    ELSIF new.archived_at IS DISTINCT FROM old.archived_at THEN
        what := CASE WHEN new.archived_at IS NULL THEN 'channel.restored' ELSE 'channel.archived' END;
    END IF;
    INSERT INTO events (at, workspace_id, channel_id, kind, subject)
    VALUES (mb_now(), new.workspace_id, new.id, what, new.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE OF name, topic, item_id, archived_at ON channels
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_channel_new AFTER INSERT ON channels
    FOR EACH ROW EXECUTE FUNCTION events_channel();
CREATE OR REPLACE TRIGGER events_channel_changed AFTER UPDATE OF name, topic, item_id, archived_at ON channels
    FOR EACH ROW WHEN (new.name IS DISTINCT FROM old.name OR new.topic IS DISTINCT FROM old.topic
                       OR new.item_id IS DISTINCT FROM old.item_id OR new.archived_at IS DISTINCT FROM old.archived_at)
    EXECUTE FUNCTION events_channel();
-- a person's groups changed (a group, or a channel's place in one): group.updated, to that person only
CREATE OR REPLACE FUNCTION events_group() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    g bigint := CASE WHEN TG_OP = 'DELETE' THEN old.id ELSE new.id END;
    who bigint := CASE WHEN TG_OP = 'DELETE' THEN old.member_id ELSE new.member_id END;
    ws bigint := CASE WHEN TG_OP = 'DELETE' THEN old.workspace_id ELSE new.workspace_id END;
BEGIN
    INSERT INTO events (at, workspace_id, member_id, kind, subject) VALUES (mb_now(), ws, who, 'group.updated', g);
    RETURN NULL;
END $$;
CREATE OR REPLACE FUNCTION events_group_channel() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    g bigint := CASE WHEN TG_OP = 'DELETE' THEN old.group_id ELSE new.group_id END;
BEGIN
    INSERT INTO events (at, workspace_id, member_id, kind, subject)
    SELECT mb_now(), gr.workspace_id, gr.member_id, 'group.updated', gr.id FROM groups gr WHERE gr.id = g;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE OR DELETE ON groups
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_group AFTER INSERT OR UPDATE OR DELETE ON groups
    FOR EACH ROW EXECUTE FUNCTION events_group();
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE OR DELETE ON group_channels
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_group_channel AFTER INSERT OR UPDATE OR DELETE ON group_channels
    FOR EACH ROW EXECUTE FUNCTION events_group_channel();
CREATE OR REPLACE FUNCTION events_member() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, kind, subject)
    SELECT mb_now(), wm.workspace_id, 'member.updated', new.id FROM workspace_members wm WHERE wm.member_id = new.id;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE UPDATE OF handle, name, kind, description, avatar_sha, despawned_at
    ON members FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_member_changed AFTER UPDATE OF handle, name, kind, description, avatar_sha,
    despawned_at ON members
    FOR EACH ROW WHEN (new.handle IS DISTINCT FROM old.handle OR new.name IS DISTINCT FROM old.name
                       OR new.kind IS DISTINCT FROM old.kind OR new.description IS DISTINCT FROM old.description
                       OR new.avatar_sha IS DISTINCT FROM old.avatar_sha
                       OR new.despawned_at IS DISTINCT FROM old.despawned_at)
    EXECUTE FUNCTION events_member();
CREATE OR REPLACE FUNCTION events_workspace_member() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, kind, subject)
    VALUES (mb_now(), new.workspace_id, CASE WHEN TG_OP = 'INSERT' THEN 'member.created' ELSE 'member.updated' END,
            new.member_id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE OF role ON workspace_members
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_member_joined AFTER INSERT ON workspace_members
    FOR EACH ROW EXECUTE FUNCTION events_workspace_member();
CREATE OR REPLACE TRIGGER events_member_role AFTER UPDATE OF role ON workspace_members
    FOR EACH ROW WHEN (new.role IS DISTINCT FROM old.role) EXECUTE FUNCTION events_workspace_member();
-- each node as core last saw it (v1/people.refresh_nodes): online or not, its version, disk and extensions'
-- states. A change is a node.updated, on the stream's comings and goings, a heartbeat that says something new,
-- and core's clock (a node that stops sending goes offline with nothing changing)
CREATE TABLE IF NOT EXISTS node_status (
    node_id bigint NOT NULL,
    workspace_id bigint NOT NULL,
    fingerprint text NOT NULL,
    updated_at double precision NOT NULL,
    PRIMARY KEY (node_id, workspace_id)
);
CREATE OR REPLACE FUNCTION events_node() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, kind, subject) VALUES (mb_now(), new.workspace_id, 'node.updated', new.node_id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON node_status
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_node AFTER INSERT OR UPDATE ON node_status
    FOR EACH ROW EXECUTE FUNCTION events_node();
-- Needs you records (needs.py, docs/dev/needs-you.md; MB-413): what waits on people, each reported by its source on
-- OSC 7501's model. id is hierarchical; a source owns the ids under its prefix (a node's machine, core, an agent)
CREATE TABLE IF NOT EXISTS needs_records (
    workspace_id bigint NOT NULL,
    id text NOT NULL,
    source text NOT NULL,
    state text NOT NULL,
    kind text,
    app text,
    title text,
    msg text,
    progress integer,
    members text NOT NULL,
    action text,
    version bigint NOT NULL,
    updated_at double precision NOT NULL,
    PRIMARY KEY (workspace_id, id)
);
-- a done record a person has seen (at a version) leaves their Needs you until it changes
CREATE TABLE IF NOT EXISTS needs_seen (
    member_id bigint NOT NULL,
    workspace_id bigint NOT NULL,
    id text NOT NULL,
    version bigint NOT NULL,
    at double precision NOT NULL,
    PRIMARY KEY (member_id, workspace_id, id)
);
-- a record a person has dismissed (at a version), whatever its state, leaves their Needs you until it changes (MB-616)
CREATE TABLE IF NOT EXISTS needs_dismissed (
    member_id bigint NOT NULL,
    workspace_id bigint NOT NULL,
    id text NOT NULL,
    version bigint NOT NULL,
    at double precision NOT NULL,
    PRIMARY KEY (member_id, workspace_id, id)
);
-- each source's last set: a node's (incarnation, rev); an older one that comes late is ignored
CREATE TABLE IF NOT EXISTS needs_sources (
    workspace_id bigint NOT NULL,
    prefix text NOT NULL,
    incarnation bigint NOT NULL,
    rev bigint NOT NULL,
    updated_at double precision NOT NULL,
    PRIMARY KEY (workspace_id, prefix)
);
-- records' versions, from one sequence: a record cleared and made again never has an old one's version
CREATE SEQUENCE IF NOT EXISTS needs_versions;
-- each person's Needs you in each workspace, as core last saw it (decisions.refresh): a change is a
-- needs_you.changed for them alone, its subject how many there are now
CREATE TABLE IF NOT EXISTS needs_you_status (
    member_id bigint NOT NULL,
    workspace_id bigint NOT NULL,
    fingerprint text NOT NULL,
    count integer NOT NULL,
    updated_at double precision NOT NULL,
    PRIMARY KEY (member_id, workspace_id)
);
CREATE OR REPLACE FUNCTION events_needs_you() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, member_id, kind, subject)
    VALUES (mb_now(), new.workspace_id, new.member_id, 'needs_you.changed', new.count);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON needs_you_status
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_needs_you AFTER INSERT OR UPDATE ON needs_you_status
    FOR EACH ROW EXECUTE FUNCTION events_needs_you();
-- your todos (todos.py, docs/dev/today.md; James, thread 7945): open until ticked, the same on every device of
-- yours. Nothing is copied from day to day: a day's list is a query (what was open at its end, what was done in it)
CREATE TABLE IF NOT EXISTS todos (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    member_id bigint NOT NULL REFERENCES members(id),
    text text NOT NULL,
    link text,
    position double precision NOT NULL,
    created_at double precision NOT NULL,
    done_at double precision
);
CREATE INDEX IF NOT EXISTS todos_member ON todos(member_id, position);
-- Today's sections move with what they show (v1/today.py): a today.updated names them, a bit each in its
-- subject (rings 1, needs_you 2, todos 4, done 8, pinned 16), for one person (who) in one workspace (ws) or in each of
-- theirs, or for a workspace's people who see a channel (ch). Its id is Today's version
CREATE OR REPLACE FUNCTION mb_today_updated(ws bigint, who bigint, ch bigint, sections integer) RETURNS void
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(EVENTS_LOCK);
    IF ws IS NULL THEN
        INSERT INTO events (at, workspace_id, member_id, kind, subject)
        SELECT mb_now(), wm.workspace_id, who, 'today.updated', sections
        FROM workspace_members wm WHERE wm.member_id = who;
    ELSE
        INSERT INTO events (at, workspace_id, channel_id, member_id, kind, subject)
        VALUES (mb_now(), ws, ch, who, 'today.updated', sections);
    END IF;
END $$;
CREATE INDEX IF NOT EXISTS events_today ON events(workspace_id, id) WHERE kind = 'today.updated';
CREATE OR REPLACE FUNCTION events_todos() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM mb_today_updated(NULL, who, NULL, 4) FROM (SELECT DISTINCT member_id AS who FROM changed) t;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE OR DELETE ON todos
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_todos_added AFTER INSERT ON todos REFERENCING NEW TABLE AS changed
    FOR EACH STATEMENT EXECUTE FUNCTION events_todos();
CREATE OR REPLACE TRIGGER events_todos_changed AFTER UPDATE ON todos REFERENCING NEW TABLE AS changed
    FOR EACH STATEMENT EXECUTE FUNCTION events_todos();
CREATE OR REPLACE TRIGGER events_todos_deleted AFTER DELETE ON todos REFERENCING OLD TABLE AS changed
    FOR EACH STATEMENT EXECUTE FUNCTION events_todos();
-- what core's other sections show: Needs you (and its ring), machines and runs starting or stopping (the
-- rings), a task done or undone and a ✅ result posted (Done today, for those who see its channel)
CREATE OR REPLACE FUNCTION events_today() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_TABLE_NAME = 'needs_you_status' THEN
        PERFORM mb_today_updated(new.workspace_id, new.member_id, NULL, 3);
    ELSIF TG_TABLE_NAME = 'node_status' THEN
        PERFORM mb_today_updated(new.workspace_id, NULL, NULL, 1);
    ELSIF TG_TABLE_NAME = 'agent_runs' THEN
        PERFORM mb_today_updated(c.workspace_id, NULL, c.id, 1) FROM channels c WHERE c.id = new.channel_id;
    ELSIF TG_TABLE_NAME = 'items' THEN
        PERFORM mb_today_updated(new.workspace_id, NULL, NULL, 8);
    ELSIF TG_TABLE_NAME = 'messages' THEN
        PERFORM mb_today_updated(c.workspace_id, NULL, c.id, 8) FROM channels c WHERE c.id = new.channel_id;
    END IF;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_today AFTER INSERT OR UPDATE ON needs_you_status
    FOR EACH ROW EXECUTE FUNCTION events_today();
CREATE OR REPLACE TRIGGER events_today AFTER INSERT OR UPDATE ON node_status
    FOR EACH ROW EXECUTE FUNCTION events_today();
CREATE OR REPLACE TRIGGER events_today_run_started AFTER INSERT ON agent_runs
    FOR EACH ROW WHEN (new.channel_id IS NOT NULL) EXECUTE FUNCTION events_today();
CREATE OR REPLACE TRIGGER events_today_run_changed AFTER UPDATE OF status ON agent_runs
    FOR EACH ROW WHEN (new.channel_id IS NOT NULL AND new.status IS DISTINCT FROM old.status)
    EXECUTE FUNCTION events_today();
CREATE OR REPLACE TRIGGER events_today AFTER UPDATE OF category ON items
    FOR EACH ROW WHEN (new.level = 'task' AND (old.category = 'done') IS DISTINCT FROM (new.category = 'done'))
    EXECUTE FUNCTION events_today();
-- a result leads its first line with ✅, after any @mentions or bold (v1/today.is_result)
CREATE OR REPLACE TRIGGER events_today AFTER INSERT ON messages
    FOR EACH ROW WHEN (new.deleted = 0 AND new.body ~ '^(\s|\*|_|@[A-Za-z0-9_-]+[,:]?)*✅')
    EXECUTE FUNCTION events_today();
-- posts you pinned (post_pins.py, docs/dev/pins.md, MB-624; James, thread 649 [19387]): yours alone, like a
-- bookmark, one per post; with_thread: with its thread. A deleted post's pin stays (its Ref says missing)
CREATE TABLE IF NOT EXISTS post_pins (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    member_id bigint NOT NULL REFERENCES members(id),
    post_id bigint NOT NULL REFERENCES messages(id),
    workspace_id bigint NOT NULL,
    with_thread boolean NOT NULL DEFAULT false,
    pinned_at double precision NOT NULL,
    UNIQUE (member_id, post_id)
);
CREATE INDEX IF NOT EXISTS post_pins_mine ON post_pins(member_id, workspace_id, id);
CREATE INDEX IF NOT EXISTS post_pins_post ON post_pins(post_id);
-- to the pinner alone: pin.added (made, or its with_thread changed) in the post's channel, so it reaches only one who
-- can see it; pin.removed with none, so it always does. And Pinned in Today (bit 16), also when a pinned post is
-- edited or deleted
CREATE OR REPLACE FUNCTION events_pin() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    pin post_pins;
BEGIN
    IF TG_OP = 'DELETE' THEN pin := old; ELSE pin := new; END IF;
    INSERT INTO events (at, workspace_id, channel_id, member_id, kind, subject)
    SELECT mb_now(), pin.workspace_id, CASE WHEN TG_OP = 'DELETE' THEN NULL ELSE m.channel_id END, pin.member_id,
           CASE WHEN TG_OP = 'DELETE' THEN 'pin.removed' ELSE 'pin.added' END, pin.post_id
    FROM messages m WHERE m.id = pin.post_id;
    PERFORM mb_today_updated(pin.workspace_id, pin.member_id, NULL, 16);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE OR DELETE ON post_pins
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_pin AFTER INSERT OR DELETE ON post_pins
    FOR EACH ROW EXECUTE FUNCTION events_pin();
CREATE OR REPLACE TRIGGER events_pin_changed AFTER UPDATE ON post_pins
    FOR EACH ROW WHEN (new.with_thread IS DISTINCT FROM old.with_thread) EXECUTE FUNCTION events_pin();
CREATE OR REPLACE FUNCTION events_pinned_post() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM mb_today_updated(p.workspace_id, p.member_id, NULL, 16) FROM post_pins p WHERE p.post_id = new.id;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_pinned_post AFTER UPDATE OF body, deleted ON messages
    FOR EACH ROW WHEN (new.body IS DISTINCT FROM old.body OR new.deleted IS DISTINCT FROM old.deleted)
    EXECUTE FUNCTION events_pinned_post();

-- the workspace's MCP servers (mcp_servers.py; James, thread 9927 [10559]), extensions of kind mcp (thread 10562
-- [10780]): core is the only place an agent's servers come from. headers and env name vault items (`secret:NAME`),
-- never values; agents is a JSON list of handles, nodes "all" or a JSON list of machines
CREATE TABLE IF NOT EXISTS mcp_servers (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    name text NOT NULL,
    transport text NOT NULL,
    url text,
    command text,
    args text,
    headers text,
    env text,
    auth text NOT NULL,
    agents text NOT NULL,
    nodes text NOT NULL,
    created_by bigint,
    created_at double precision NOT NULL,
    updated_by bigint,
    updated_at double precision NOT NULL,
    UNIQUE (workspace_id, name)
);
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE OR DELETE ON mcp_servers
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();

-- what a person said to a tool an agent asked to add (EXT-176, mcp_access.remember): find_extensions offers one they
-- declined again only after 30 days, or when they ask for it. ref is what the card asked for (a server, a connector's
-- full name, an extension's id)
CREATE TABLE IF NOT EXISTS tool_choices (
    workspace_id bigint NOT NULL,
    member_id bigint NOT NULL,
    ref text NOT NULL,
    choice text NOT NULL,
    at double precision NOT NULL,
    PRIMARY KEY (workspace_id, member_id, ref)
);
-- where each of a workspace's extensions is meant to be (ext_scope.py; James, thread 10562 [10780]): "all" or a
-- JSON list of machines, from an install in the apps or `pm add`; a node that connects is sent the installs it's
-- missing. `want`: the versions they keep to
CREATE TABLE IF NOT EXISTS extension_scopes (
    workspace_id bigint NOT NULL,
    extension text NOT NULL,
    nodes text NOT NULL,
    want text,
    updated_by bigint,
    updated_at double precision NOT NULL,
    PRIMARY KEY (workspace_id, extension)
);
-- each change to one of a workspace's extensions (an MCP server's record, a grant, where it's meant to be, a
-- sign-in): its event, extension.updated, says which and how
CREATE TABLE IF NOT EXISTS extension_changes (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    extension text NOT NULL,
    change text NOT NULL,
    at double precision NOT NULL
);
ALTER TABLE extension_changes ADD COLUMN IF NOT EXISTS by_member bigint;    -- who made it (MB-586), when someone did
CREATE OR REPLACE FUNCTION events_extension() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, kind, subject) VALUES (mb_now(), new.workspace_id, 'extension.updated',
                                                                 new.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT ON extension_changes
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_extension AFTER INSERT ON extension_changes
    FOR EACH ROW EXECUTE FUNCTION events_extension();
-- mcp.updated's table, before MCP servers were extensions (extension.updated has them now)
DROP TABLE IF EXISTS mcp_server_changes;
DROP FUNCTION IF EXISTS events_mcp_server();
-- a node's command asking to act as a person (approvals.py; James and irohnix, thread 10562 [11205], [11215]): a
-- card on that person's devices, approved signed by one of them, then calls on the card's routes, up to `lim`, for
-- two minutes. `calls` is a JSON list of {method, path, status, at}
CREATE TABLE IF NOT EXISTS approvals (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    person_id bigint NOT NULL,
    machine_id bigint REFERENCES machines(id),
    asked_by text NOT NULL,
    command text NOT NULL,
    summary text NOT NULL,
    routes text NOT NULL,
    lim integer NOT NULL,
    state text NOT NULL,
    created_at double precision NOT NULL,
    expires_at double precision NOT NULL,
    approved_at double precision,
    ends_at double precision,
    decided_by_device text,
    calls text NOT NULL DEFAULT '[]'
);
CREATE INDEX IF NOT EXISTS approvals_person ON approvals(person_id, id);
-- core's setup cards for spawns from agent profiles (AP4, MB-402; thread 7431 [13370]): kind 'setup', `setup` the
-- JSON the card shows (and its hash covers), `plan` the JSON list of calls Allow runs, {method, path, body}
ALTER TABLE approvals ADD COLUMN IF NOT EXISTS kind text NOT NULL DEFAULT 'command';
ALTER TABLE approvals ADD COLUMN IF NOT EXISTS setup text;
ALTER TABLE approvals ADD COLUMN IF NOT EXISTS plan text;
-- core's upgrade cards for a profile's release that asks for more (upgrades.py; AP6, MB-404): kind 'upgrade', `upgrade`
-- the JSON the card shows (and its hash covers): {profile, from, to, added, persona_diff?}
ALTER TABLE approvals ADD COLUMN IF NOT EXISTS upgrade text;
-- a node's read cards for `pm`'s view (approvals.py; MB-549): kind 'read', `lasts` the seconds it reads for once
-- approved (12 h at most), which its hash covers
ALTER TABLE approvals ADD COLUMN IF NOT EXISTS lasts integer;
-- a read card's asker as its node reported it (approvals.check_asker; PT-10): {command, tty, pid, at}, signed with the card
ALTER TABLE approvals ADD COLUMN IF NOT EXISTS asker text;
-- an upgrade card's machines as it shows them and its hash covers them ("mac-m4, nixos", or "" for none: upgrades.ask),
-- with no machine_id; every other card names its one machine (TYPES-19)
ALTER TABLE approvals ADD COLUMN IF NOT EXISTS machines text;
CREATE OR REPLACE FUNCTION events_approval() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO events (at, workspace_id, member_id, kind, subject)
    VALUES (mb_now(), new.workspace_id, new.person_id,
            CASE WHEN TG_OP = 'INSERT' THEN 'approval.created' ELSE 'approval.updated' END, new.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON approvals
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_approval AFTER INSERT OR UPDATE ON approvals
    FOR EACH ROW EXECUTE FUNCTION events_approval();
-- who refreshes each person's OAuth tokens (oauth.py; thread 10562 [10805]): providers rotate refresh tokens, so
-- one machine refreshes and the others use what it saves. The item is oauth.<extension>.<handle>
CREATE TABLE IF NOT EXISTS oauth_refreshers (
    item_id bigint PRIMARY KEY REFERENCES vault_items(id),
    machine_id bigint NOT NULL REFERENCES machines(id),
    since double precision NOT NULL
);

-- each node on a core process's stream now, copied for the Rust core, which can't see that process's memory
-- (node_streams.py): what its hello and updates said. Python reads its own memory, never this; it's left out of the
-- change feed below, so a node's hello wakes no long poll
CREATE TABLE IF NOT EXISTS node_streams (
    core text NOT NULL,
    conn_id text NOT NULL,
    token_name text NOT NULL,
    machine text,
    bound integer NOT NULL,
    workspace_id bigint,
    extensions text NOT NULL,
    harnesses text NOT NULL,
    since double precision NOT NULL,
    PRIMARY KEY (core, conn_id)
);
-- the request kinds it takes (its pane.open decides Today's extension sections): a row from before it reads as none
ALTER TABLE node_streams ADD COLUMN IF NOT EXISTS kinds text NOT NULL DEFAULT '[]';

-- the change feed (db.changes): a commit that changed any table wakes the long polls (NOTIFY is sent
-- at commit, once per transaction); SQLite's PRAGMA data_version does this there
CREATE OR REPLACE FUNCTION mb_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('mb_changes', '');
    RETURN NULL;
END $$;
-- streams wake only for their own (MB-164): an event names its workspace (Postgres sends one
-- notification per workspace per transaction, however many events), and the job list its own channel
CREATE OR REPLACE FUNCTION mb_event_added() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF new.workspace_id IS NOT NULL THEN
        PERFORM pg_notify('mb_events', new.workspace_id::text);
    END IF;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER mb_event_added AFTER INSERT ON events FOR EACH ROW EXECUTE FUNCTION mb_event_added();
CREATE OR REPLACE FUNCTION mb_jobs_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('mb_jobs', '');
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER mb_jobs_changed AFTER INSERT OR UPDATE OR DELETE ON requests
    FOR EACH STATEMENT EXECUTE FUNCTION mb_jobs_changed();
-- what an inbox can gain from (board.inbox: posts, their mentions, a DM's members), so a session's channel
-- and take_inbox's wait look again for that alone, not for every commit (optimisation sprint, thread 6216)
CREATE OR REPLACE FUNCTION mb_inbox_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('mb_inbox', '');
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER mb_inbox_changed AFTER INSERT OR UPDATE ON messages
    FOR EACH STATEMENT EXECUTE FUNCTION mb_inbox_changed();
CREATE OR REPLACE TRIGGER mb_inbox_changed AFTER INSERT OR UPDATE ON mentions
    FOR EACH STATEMENT EXECUTE FUNCTION mb_inbox_changed();
CREATE OR REPLACE TRIGGER mb_inbox_changed AFTER INSERT OR UPDATE ON channel_members
    FOR EACH STATEMENT EXECUTE FUNCTION mb_inbox_changed();
-- a post's router answering, or no machine there to judge it, releases its held wakes, to its pick's inbox too
-- (routing.wakes, board WAKE_RULES' routed)
CREATE OR REPLACE TRIGGER mb_inbox_changed AFTER INSERT OR UPDATE ON routing_log
    FOR EACH STATEMENT EXECUTE FUNCTION mb_inbox_changed();
-- the vault changed in a workspace (MB-730): an item revoked, a version made ready or gone, a grant or seal taken
-- away. Its nodes stop using what they keep of it until core has checked it (stream.py's vault frame)
CREATE OR REPLACE FUNCTION mb_vault_changed() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    r record;
    ws bigint;
BEGIN
    IF TG_OP = 'DELETE' THEN r := old; ELSE r := new; END IF;
    IF TG_TABLE_NAME = 'vault_items' THEN
        ws := r.workspace_id;
    ELSIF TG_TABLE_NAME = 'secret_seals' THEN
        SELECT i.workspace_id INTO ws FROM secrets s JOIN vault_items i ON i.id = s.item_id WHERE s.id = r.secret_id;
    ELSE
        SELECT workspace_id INTO ws FROM vault_items WHERE id = r.item_id;
    END IF;
    IF ws IS NOT NULL THEN
        PERFORM pg_notify('mb_vault', ws::text);
    END IF;
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER mb_vault_changed AFTER UPDATE OR DELETE ON vault_items
    FOR EACH ROW EXECUTE FUNCTION mb_vault_changed();
CREATE OR REPLACE TRIGGER mb_vault_changed AFTER UPDATE OR DELETE ON secrets
    FOR EACH ROW EXECUTE FUNCTION mb_vault_changed();
-- a seal added to a version that's ready (a reseal for a machine the extension went on): what that machine holds
-- changed, so its node counts its credentials again (VEL-15)
CREATE OR REPLACE TRIGGER mb_vault_changed AFTER INSERT OR UPDATE OR DELETE ON secret_seals
    FOR EACH ROW EXECUTE FUNCTION mb_vault_changed();
CREATE OR REPLACE TRIGGER mb_vault_changed AFTER UPDATE OR DELETE ON vault_access
    FOR EACH ROW EXECUTE FUNCTION mb_vault_changed();
-- what a node's extensions read (VEL-9): a note on a file, with its workspace, and the syncs, so core pushes `notes`
-- and `syncs` frames and no node polls. What an extension writes back itself (a note marked synced, a sync backfilled
-- or published into) isn't a change to it, so it never wakes the extension that wrote it
CREATE OR REPLACE FUNCTION mb_notes_changed() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    n notes;
BEGIN
    IF tg_op = 'DELETE' THEN
        n := old;
    ELSE
        n := new;
    END IF;
    IF tg_op = 'UPDATE' AND to_jsonb(old) - 'synced_at' - 'sync_info' - 'message_id'
                             = to_jsonb(new) - 'synced_at' - 'sync_info' - 'message_id' THEN
        RETURN NULL;
    END IF;
    PERFORM pg_notify('mb_notes', coalesce((SELECT p.workspace_id::text FROM assets a JOIN projects p ON p.id = a.project_id
                                            WHERE a.id = n.asset_id), ''));
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER mb_notes_changed AFTER INSERT OR UPDATE OR DELETE ON notes
    FOR EACH ROW EXECUTE FUNCTION mb_notes_changed();
CREATE OR REPLACE FUNCTION mb_syncs_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF tg_op = 'UPDATE' AND to_jsonb(old) - 'backfilled_at' - 'last_synced_at'
                             = to_jsonb(new) - 'backfilled_at' - 'last_synced_at' THEN
        RETURN NULL;
    END IF;
    PERFORM pg_notify('mb_syncs', '');
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER mb_syncs_changed AFTER INSERT OR UPDATE OR DELETE ON syncs
    FOR EACH ROW EXECUTE FUNCTION mb_syncs_changed();
-- machines a person added from one of their devices (machines.py, POST /v1/me/nodes; thread 9927 [11657]): each
-- one's node member and token, bound to it from the start, and the device's token that asked. Removing one
-- revokes its token (token_id goes NULL) and keeps the row, so its name stays its owner's
CREATE TABLE IF NOT EXISTS owned_machines (
    machine_id bigint PRIMARY KEY REFERENCES machines(id),
    workspace_id bigint NOT NULL REFERENCES workspaces(id),
    member_id bigint NOT NULL REFERENCES members(id),
    node_id bigint NOT NULL REFERENCES members(id),
    token_id bigint REFERENCES tokens(id) ON DELETE SET NULL,
    asked_by bigint,
    created_at double precision NOT NULL
);
-- (one name in any case: machines.add checks machines.name, since TYPES-19)
CREATE INDEX IF NOT EXISTS owned_machines_member ON owned_machines(member_id);
CREATE UNIQUE INDEX IF NOT EXISTS owned_machines_token ON owned_machines(token_id) WHERE token_id IS NOT NULL;
-- calls in channels (calls.py, docs/dev/calls.md, VOICE-16): one live a channel (starting or live), hosted by its
-- machine's node. state starting, live or ended; end_reason ended, empty, error or shutdown once ended; agents: the
-- member ids asked in, a JSON list; start_job: its call.start; transcript and transcript_file: its card's transcript
-- blocks (its latest lines, and all of it as a file when they don't fit), once posted
CREATE TABLE IF NOT EXISTS calls (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    workspace_id bigint NOT NULL,
    channel_id bigint NOT NULL REFERENCES channels(id),
    machine_id bigint NOT NULL REFERENCES machines(id),
    state text NOT NULL DEFAULT 'starting',
    started_by bigint NOT NULL REFERENCES members(id),
    started_at double precision NOT NULL,
    updated_at double precision NOT NULL,
    ended_at double precision,
    end_reason text,
    ended_by bigint REFERENCES members(id),
    detail text,
    agents text NOT NULL DEFAULT '[]',
    post_id bigint,
    start_job bigint,
    transcript bigint,
    transcript_file bigint
);
-- an agent's own call (VOICE-25): its seat joins once the run it started the call from ends (calls.tick)
ALTER TABLE calls ADD COLUMN IF NOT EXISTS starter_waits boolean NOT NULL DEFAULT false;
CREATE UNIQUE INDEX IF NOT EXISTS calls_one_live ON calls(channel_id) WHERE state <> 'ended';
CREATE INDEX IF NOT EXISTS calls_workspace ON calls(workspace_id, id);
CREATE INDEX IF NOT EXISTS calls_open ON calls(machine_id) WHERE state <> 'ended';
-- who's in a call now, only as its node reports them (ReportCall): a person's pane attached, an agent's session in
CREATE TABLE IF NOT EXISTS call_members (
    call_id bigint NOT NULL REFERENCES calls(id) ON DELETE CASCADE,
    member_id bigint NOT NULL REFERENCES members(id),
    agent boolean NOT NULL DEFAULT false,
    joined_at double precision NOT NULL,
    muted boolean NOT NULL DEFAULT false,
    hand boolean NOT NULL DEFAULT false,
    PRIMARY KEY (call_id, member_id)
);
-- everyone ever in it, in the order they first were (Call.joined): what an ended call's card shows
CREATE TABLE IF NOT EXISTS call_joined (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    call_id bigint NOT NULL REFERENCES calls(id) ON DELETE CASCADE,
    member_id bigint NOT NULL REFERENCES members(id),
    UNIQUE (call_id, member_id)
);
-- the people who joined it (JoinCall) and haven't left (LeaveCall): only they may open its pane (cairn [21502])
CREATE TABLE IF NOT EXISTS call_joins (
    call_id bigint NOT NULL REFERENCES calls(id) ON DELETE CASCADE,
    member_id bigint NOT NULL REFERENCES members(id),
    at double precision NOT NULL,
    PRIMARY KEY (call_id, member_id)
);
-- final captions, in order, from its node (CaptionCall): kept for the transcript, never any sound
CREATE TABLE IF NOT EXISTS call_captions (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    call_id bigint NOT NULL REFERENCES calls(id) ON DELETE CASCADE,
    speaker bigint NOT NULL REFERENCES members(id),
    text text NOT NULL,
    at double precision NOT NULL
);
CREATE INDEX IF NOT EXISTS call_captions_call ON call_captions(call_id, at, id);
-- what's shared in a call (VOICE-32, call-video.md): a person's camera or screen, or a video pane they opened, and
-- when, never a frame. `no` is its number on the call's paths, unique within the call; one live CAMERA and one live
-- SCREEN per person (call_shares_one), up to 4 live PANE per call (StartShare); live_at its node's first frame
CREATE TABLE IF NOT EXISTS call_shares (
    id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
    call_id bigint NOT NULL REFERENCES calls(id) ON DELETE CASCADE,
    no integer NOT NULL,
    member_id bigint NOT NULL REFERENCES members(id),
    kind text NOT NULL,
    title text NOT NULL,
    pane_id bigint,
    started_at double precision NOT NULL,
    live_at double precision,
    ended_at double precision,
    end_reason text,
    UNIQUE (call_id, no)
);
CREATE UNIQUE INDEX IF NOT EXISTS call_shares_one ON call_shares(call_id, member_id, kind)
    WHERE ended_at IS NULL AND kind <> 'pane';
CREATE INDEX IF NOT EXISTS call_shares_live ON call_shares(call_id) WHERE ended_at IS NULL;
CREATE INDEX IF NOT EXISTS call_shares_pane ON call_shares(pane_id) WHERE ended_at IS NULL AND pane_id IS NOT NULL;
-- an agent asked into a live call while it had a run going (VOICE-39): core's tick invites it once that run ends
CREATE TABLE IF NOT EXISTS call_waits (
    call_id bigint NOT NULL REFERENCES calls(id) ON DELETE CASCADE,
    member_id bigint NOT NULL REFERENCES members(id),
    since double precision NOT NULL,
    PRIMARY KEY (call_id, member_id)
);
-- the posts about a call (Post.call): its card, and what was shown in it (ShowCall)
CREATE TABLE IF NOT EXISTS call_posts (
    post_id bigint PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    call_id bigint NOT NULL REFERENCES calls(id) ON DELETE CASCADE
);
-- call.started when one is made, call.ended when it ends, call.updated on any other change it shows (each moves
-- updated_at: core's own bookkeeping, its card's and job's ids, doesn't), each in its thread's channel so only those
-- who can see the thread get it (cairn [21502])
CREATE OR REPLACE FUNCTION events_call() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND old.state = 'ended' THEN
        RETURN NULL;
    END IF;
    INSERT INTO events (at, workspace_id, channel_id, kind, subject)
    VALUES (mb_now(), new.workspace_id, new.channel_id,
            CASE WHEN TG_OP = 'INSERT' THEN 'call.started' WHEN new.state = 'ended' THEN 'call.ended'
                 ELSE 'call.updated' END, new.id);
    RETURN NULL;
END $$;
CREATE OR REPLACE TRIGGER events_lock BEFORE INSERT OR UPDATE ON calls
    FOR EACH STATEMENT EXECUTE FUNCTION events_lock();
CREATE OR REPLACE TRIGGER events_call AFTER INSERT ON calls
    FOR EACH ROW EXECUTE FUNCTION events_call();
CREATE OR REPLACE TRIGGER events_call_changed AFTER UPDATE OF updated_at ON calls
    FOR EACH ROW WHEN (new.updated_at IS DISTINCT FROM old.updated_at) EXECUTE FUNCTION events_call();
-- robots (EXT-83): core's own @board and @github, and each machine's node (owned_machines.node_id, a node token's:
-- @mac)
UPDATE members SET kind = 'robot' WHERE kind = 'agent' AND session_id IS NULL AND spawned_by IS NULL
    AND (handle IN ('board', 'github') OR id IN (SELECT node_id FROM owned_machines)
         OR id IN (SELECT member_id FROM tokens WHERE kind = 'node' OR role = 'daemon'));
DROP TRIGGER IF EXISTS mb_changed ON node_streams;   -- an earlier image's loop (a rollback) puts it there
DO $$
DECLARE t text;
BEGIN
    FOR t IN SELECT tablename FROM pg_tables WHERE schemaname = current_schema() AND tablename <> 'node_streams' LOOP
        EXECUTE format('CREATE OR REPLACE TRIGGER mb_changed AFTER INSERT OR UPDATE OR DELETE ON %I '
                       'FOR EACH STATEMENT EXECUTE FUNCTION mb_changed()', t);
    END LOOP;
END $$;
"""


def create_schema(conn: Connection) -> None:
    """Every table, index and trigger, if not there yet (idempotent: runs on every start). A column
    added later goes in SCHEMA's table and as an ALTER TABLE ... ADD COLUMN IF NOT EXISTS there. A board in the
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
