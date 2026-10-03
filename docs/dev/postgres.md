# Core on Postgres

**Status:** ported on branch `postgres-port`, not merged, not deployed; production stays on SQLite ·
**Decision:** "Postgres everywhere" for the new architecture (thread 868) · **Built by:** a helper
agent for shipwright, after the measurements in `bench/postgres/README.md`

Core runs on SQLite (the default, unchanged) or on Postgres, from one code path. Set
`MB_DATABASE_URL=postgresql://...` and every `db.connect()` is a Postgres connection; leave it unset
and nothing changes. The whole test suite passes on both (`pytest` and `pytest --postgres`).

No SQL is translated at run time. Statements are written once in the SQL both databases take; the
few real differences sit behind small functions in `db.py`, with the Postgres side in `pg.py`.

## Running core on Postgres

```bash
uv sync --extra postgres                      # psycopg 3 (a binary wheel; nothing system-wide)
createdb --template=template0 --encoding=UTF8 --lc-collate=C --lc-ctype=C.UTF-8 board
MB_DATABASE_URL=postgresql://board@db.internal/board mb serve
```

- **Postgres 14 or newer** (`CREATE OR REPLACE TRIGGER`). Developed and tested on 16.2.
- **Collation `C`** so text sorts as SQLite sorts it (bytewise: `B` before `a`). Keep a UTF-8
  `LC_CTYPE` (`C.UTF-8` on Linux, `en_US.UTF-8` on macOS): search splits words with it.
- The schema is made on the first start and checked on every start (`db.init` → `pg.create_schema`,
  idempotent, under a lock so two servers starting together don't race).
- `MB_DATABASE_POOL` (default 32): how many Postgres connections a server process lends at once.
- `mb backup` refuses on Postgres (it snapshots the SQLite file): back up with `pg_dump`.
- The data folder still holds the blobs (or `MB_STORAGE=s3`), the media-link secret and caches;
  only `board.db` is replaced.

## Moving a board to Postgres

```bash
# stop the server first, so nothing is posted after the snapshot
mb db migrate-to-postgres postgresql://board@db.internal/board --data /data
MB_DATABASE_URL=postgresql://board@db.internal/board mb serve
```

`mb db migrate-to-postgres` (`pgcopy.copy_board`):

1. Takes a snapshot of `board.db` with SQLite's backup API (consistent even while the server
   writes) and brings the copy up to the current schema. **The SQLite file is only read.**
2. Makes the schema in Postgres and refuses unless it's empty (`--replace` empties it first).
3. Copies every table in one transaction, with `COPY`, in foreign-key order (what a row refers to
   goes in first), ids and all. Foreign keys are checked as rows go in: a broken reference in the
   SQLite file stops the copy with the table and row named, and nothing is kept. The triggers are
   off while it copies: the event log, search outbox and the rest come across as they were.
4. Builds the search index (`messages_fts`) from the posts, moves every identity sequence past the
   largest id copied, and sets the event log's counter to the last id SQLite ever gave
   (`sqlite_sequence`, which can be past the largest left after pruning). Then `ANALYZE`.
5. Checks every table: the same row count, and every row column by column by primary key. Any
   difference stops it with the row named.

Measured on a 3,000-post synthetic board (17,303 rows in 48 tables): 0.9 s end to end. The copy was
then served through `MB_DATABASE_URL`: changes, search, a new post (its id after the copied ones) and
`/v1` events from a cursor taken before the copy all worked. It hasn't been run on a copy of the
real board (the brief was not to touch production): do that first, on a snapshot, before the move.

## How the port works

### The connection (`pg.Connection`)

`db.connect(path)` returns a `pg.Connection` with the interface core already used: `execute(sql,
params)` returning a cursor (`fetchone`, `fetchall`, iteration, `rowcount`), `executemany`,
`executescript`, `commit`, `close`, and rows readable by name (any case) and by position, `keys()`
and `dict(row)` like `sqlite3.Row`. Autocommit, as core's SQLite connections are.

- **Placeholders** are the one mechanical change: `?` → `%s` and `:name` → `%(name)s`, outside
  quotes and comments (cached per statement). Parameters are bound on the server (psycopg 3's
  default), and a statement run twice on a connection is prepared.
- **A pool, per statement.** A `Connection` holds no Postgres connection: each statement borrows one
  from the pool and gives it back. A long poll waiting 55 s holds nothing; the few busy connections
  keep their prepared statements.
- **`db.transaction(conn)`** pins one connection for the transaction and takes the board's writer
  lock (`pg_advisory_xact_lock`) first: like SQLite's `BEGIN IMMEDIATE`, one write transaction at a
  time, so code written for SQLite keeps its read-then-write guarantees. Autocommit statements
  don't take it (as on SQLite, each is atomic on its own).
- **`db.snapshot(conn)`**: reads that see one moment (repeatable read, read only; a deferred `BEGIN`
  on SQLite). The event log's reader uses it.
- **Types.** Flags stay integers 0/1 on both (so the API's JSON is the same: `"deleted": 0`, not
  `false`); a Python `bool` binds as an integer. `numeric` results (`SUM` of a bigint, `AVG`) load as
  an `int` when whole, else a `float`, as SQLite returns them. JSON stays in text columns.
- **Errors:** `db.OperationalError` and `db.IntegrityError` are tuples of both drivers' classes, for
  `except`.

### What differs, and where

| Difference | SQLite | Postgres | Where |
|---|---|---|---|
| JSON in a text column | `json_extract(col, '$.a.b')` | `(col::jsonb #>> '{a,b}')` | `db.json_text`, `db.json_number` |
| Scalar max/min | `MAX(a, b)` | `GREATEST(a, b)` | `db.greatest`, `db.least` |
| Joining a group's values | `GROUP_CONCAT` | `string_agg` | `db.group_concat` |
| Truncating a number | `CAST(x AS INTEGER)` | `trunc(x)` (a cast rounds) | `db.trunc` |
| Case-insensitive contains | `LIKE` ignores case | `LIKE` doesn't | `db.contains` + `db.like_escape` (`LOWER(..) LIKE LOWER(?) ESCAPE '\'` on both) |
| Full-text search | FTS5, `bm25()` | a `tsvector` table, `ts_rank` | `db.fts_query`, `db.fts_search` |
| Change feed | `PRAGMA data_version`, polled every 0.1 s | `LISTEN`/`NOTIFY` | `db.changes` |
| Transactions | `BEGIN IMMEDIATE` | `BEGIN` + advisory lock | `db.transaction`, `db.snapshot` |
| Event log's last id | `sqlite_sequence` | `events_head` | `db.last_event_id` |
| Schema and triggers | `db.SCHEMA` + `db.migrate` | `pg.SCHEMA` (plpgsql triggers) | `db.init`, `db.migrate` |

Everything else was rewritten into SQL both take: `INSERT ... ON CONFLICT DO NOTHING/UPDATE` for
`INSERT OR IGNORE/REPLACE` (every column listed, so it's the same as SQLite's replace), `RETURNING
id` for `lastrowid`, `IS NOT DISTINCT FROM` for `IS ?`, `SUM(CASE WHEN ... THEN 1 ELSE 0 END)` for
summed comparisons, `m.deleted = 0` for `NOT m.deleted`, a window function for a bare column beside
`MAX()` (`available_members`), `CAST(? AS BIGINT) IS NULL` where a parameter is only tested for
NULL (Postgres can't type it otherwise), explicit `NULLS LAST` on nullable sort keys, and `with
db.transaction(conn)` for hand-written `BEGIN`/`COMMIT`.

### Writing SQL that runs on both (for new code)

- Use `?` or `:name` placeholders, never string formatting for values.
- `INSERT ... ON CONFLICT (...) DO UPDATE SET col = excluded.col` (qualify the table's own column in
  the expression: `GREATEST(t.col, excluded.col)` via `db.greatest`); `RETURNING id` and
  `.fetchone()[0]`, never `.lastrowid`.
- No bare columns beside an aggregate; group by the primary key if you select its row's columns.
- Flags are integers: `deleted = 0`, `wake = 1`; sum a condition with `CASE`.
- A parameter used only in `? IS NULL` needs a cast: `CAST(? AS BIGINT) IS NULL`.
- JSON fields through `db.json_text`; case-insensitive matching through `db.contains`.
- Transactions through `db.transaction` (writes) or `db.snapshot` (consistent reads), never
  `conn.execute("BEGIN")`.
- A new table or column: add it to `db.SCHEMA`/`db.migrate` **and** `pg.SCHEMA` (same column order;
  a column added to an existing table also gets an `ALTER TABLE ... ADD COLUMN IF NOT EXISTS` line
  there). `tests/test_postgres.py` fails if the two differ.
- Run `uv run pytest --postgres` before you push.

### The schema (`pg.SCHEMA`)

Every SQLite table, in SQLite's column order: ids `bigint` identity columns (`GENERATED BY DEFAULT`,
so a copied board keeps its ids), counts and sizes `bigint`, flags `integer`, Unix times `double
precision`, JSON `text`, blobs `bytea`, the same keys, unique constraints, foreign keys and
indexes. The partial index on open decisions is on the same JSON expression `db.json_text` writes,
so the planner uses it. GitHub's repo match (SQLite's `COLLATE NOCASE`) is a unique index on
`(LOWER(repo), channel_id)`, and the queries compare `LOWER(repo)`.

Triggers are plpgsql functions doing what SQLite's do: the search index, the search service's
outbox, a token's kind, a new member joining the workspace, the event log, and the change feed.

### Search

`messages_fts (message_id, doc tsvector)` with a GIN index, kept by triggers, replaces FTS5's
external-content table (its own table, so `SELECT m.*` doesn't carry it). It behaves as the search
tests define:

- **Word forms**: English Snowball stems ("deploys" finds "deployed"), through a text search
  configuration `mb_search` that drops no stopwords (FTS5's porter tokenizer keeps them too).
- **Words split where FTS5's unicode61 splits them**, at any punctuation (`mb_x` is `mb x`,
  `~/.config/x.toml` is its parts), rather than by Postgres's parser, which keeps paths and hosts
  whole. Diacritics are folded (`mb_unaccent`, a `translate()` over Latin letters: the `unaccent`
  extension isn't everywhere).
- **Each word a prefix** (typing as you go), "phrases" whole, every word or (the fallback) any.
- **Ranking**: `ts_rank` with the title (weight A) counting double the body (B), normalised by
  length; `board.search` then adds the same recency boost as on SQLite. Scores differ from bm25's
  in scale, not in what they rank first in the tests.

### The change feed

Every table has a statement trigger that `NOTIFY`s `mb_changes`. Postgres delivers it at commit, so
the long polls wake on the commit itself instead of SQLite's 0.1 s poll of `data_version`. A post
is several autocommit statements, so `pg.changes` waits for a burst to go quiet (20 ms without one,
0.1 s at most) before waking: a long poll then sees the post whole, as SQLite's poll interval made it
see it. (`board.post` in one transaction would make that wait unnecessary; that's a behaviour change
for SQLite too, so it isn't made here.)

### The event log

`/v1` events are followed by id, so ids must be in commit order: a cursor past id n must never meet
a smaller id later. SQLite gets that for free (one writer at a time). Postgres commits side by side:
with a plain identity column, a transaction holding id 5 can commit after one holding id 6, and a
reader that already moved past 6 never sees 5.

Of the two ways to fix it (track each row's transaction id and read only below the oldest open
transaction, or serialise the writers of the log), this takes the second, because it keeps the
log's ids and cursors exactly what they are on SQLite:

- Every statement that can write an event (on `messages`, `reactions`, `thread_reads`,
  `agent_runs`) first takes the log's advisory lock in a `BEFORE ... FOR EACH STATEMENT` trigger,
  held until its transaction ends. Taking it before any row changes means no deadlock with the rows
  those statements lock.
- An event's id comes from a counter row (`events_head`) updated in the same transaction: ids are
  gapless (a rolled-back transaction gives its number back), in commit order, and `events_head.last`
  is the last id ever given, read in the same snapshot as the events (it survives pruning, as
  `sqlite_sequence` does).
- The reader (`v1/events.read`) reads in a `db.snapshot`.

The cost: writes that make events (posts, reactions, thread reads, runs' updates) commit one at a
time, each holding the lock for its own few milliseconds; SQLite serialises every write anyway.

`tests/test_events_order.py` runs four writers holding transactions open for random times (on
Postgres without core's writer lock) beside autocommit posts, reactions and reads, and a reader
following the log 7 events at a time; it checks the reader saw every event once, in order. It
passes on both. Against a naive log (a plain sequence, no lock) the same test fails 3 runs out of 3.

## Tests

```bash
uv run pytest -q                       # SQLite
uv run pytest -q --postgres            # Postgres (or MB_TEST_POSTGRES=1)
```

`--postgres` starts a private Postgres 16 with `pgserver` (a pip package bundling it; nothing
installed system-wide) in a cluster under the temp directory (`MB_TEST_PGDATA` moves it), or uses
the server in `MB_TEST_DATABASE_URL`. Each board gets a database of its own, copied from a template
with the schema, dropped after its test (`tests/conftest.py`). Two tests are marked `sqlite_only`
(SQLite's own file and upgrades: `mb backup` of `board.db`, and upgrading an old SQLite schema's
`secrets` table) and are skipped there; `tests/test_postgres.py` (schema parity with SQLite, a whole board copied across
and used) runs only there.

On 2026-10-03 (after rebasing on main at 0982822): **SQLite 259 passed, 2 skipped; Postgres 259
passed, 2 skipped.**

## Speed

`bench/postgres/port_bench.py` builds the same synthetic board (12,000 posts in 20 channels, 43
members, reactions, reads) on both, then times core's own functions (M4 Max, Postgres 16.2 from
pgserver over a Unix socket, after `ANALYZE`, 200 runs each):

| Path | SQLite p50 / p95 | Postgres p50 / p95 |
|---|---|---|
| changes summary (+ Needs you) | 97.7 / 100.0 ms | 27.3 / 29.9 ms |
| a thread read (484 replies) | 0.72 / 0.75 ms | 0.42 / 0.51 ms |
| inbox | 2.80 / 2.85 ms | 3.26 / 3.71 ms |
| search, a rare word | 0.35 / 0.36 ms | 1.90 / 2.00 ms |
| search, common words | 8.67 / 9.11 ms | 3.94 / 4.32 ms |
| a post, committed | 0.34 / 0.44 ms | 0.46 / 0.58 ms |
| a post waking the long polls | 53.0 / 55.0 ms | 22.1 / 29.6 ms |

- The synthetic board's changes summary is far heavier than the real board's (2.3 ms on SQLite in
  `bench/postgres/README.md`): its random threads and mentions make the unread counts expensive.
  Compare the two columns, not the absolute numbers. The real board hasn't been benchmarked on the
  ported code (that needs a snapshot of production).
- Search for a rare word is slower on Postgres (the planner scans the 12k-row index table rather than
  the GIN index at this size); common words, the expensive case, are faster.
- Waking a long poll: 22 ms is the change feed's 20 ms quiet window; SQLite's is its 0.1 s poll.
- Without `ANALYZE` (a freshly loaded database, before autovacuum gets to it), Postgres plans with
  empty statistics: search took 12 ms. `mb db migrate-to-postgres` runs `ANALYZE` after the copy.

## What's left

- **Run the copy on a snapshot of the real board** and benchmark that (`bench/postgres/bench.py`
  style), before the move. Not done here: the brief was not to touch production.
- **Deploying:** the Docker image installs `--extra s3` only; Postgres needs `--extra postgres`, a
  Postgres server (or managed one), `MB_DATABASE_URL`, and `pg_dump` backups in place of
  `mb backup`. None of that is set up.
- **Writers that make events are serialised** (the event log's lock) and `db.transaction` takes a
  global writer lock, as SQLite does. Fine at today's scale; with many workspaces, a per-workspace
  lock (and counter) would let them write side by side.
- **Search ranking** is `ts_rank`, not bm25: the tests' cases rank the same, but a real board's
  results will order somewhat differently. Worth a look with real queries.
- **Untested SQL:** every statement the suite runs passed on Postgres, and the code was swept for
  every SQLite-only construct (above). A statement no test runs could still fail on a type Postgres
  is stricter about (a text column compared to an integer parameter, say). They fail loudly.
- `messages_open_decisions` and other partial indexes rely on every `meta` being valid JSON, as on
  SQLite.
- The agent's own local state (`agent/state.py`, on each machine) stays SQLite: it isn't core.
