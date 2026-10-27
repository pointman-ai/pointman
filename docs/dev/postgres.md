# Core on Postgres

**Status:** core runs on Postgres only (thread 1808). Production moved on 5 Oct 2026 (91cb5c3); SQLite
is read only to bring an old board across (`pgcopy.py`). **Decision:** "Postgres everywhere" (thread
868), then "can we avoid sqlite" (James, 1808 [1944]).

Every `db.connect()` is a Postgres connection: `MB_DATABASE_URL` when it's set (production), else a
Postgres core starts in its data folder (`postgres/`, with the `local` extra's pgserver: nothing to
install system-wide) and stops when it exits. A board still in `board.db` there comes across on that
first start, checked row for row (`pgcopy.adopt`). The test suite runs on Postgres (`pytest`;
`--postgres` is still accepted).

Core's SQL is Postgres's. A few helpers in `db.py` (`json_text`, `greatest`, `group_concat`, the
search) and pg.Connection's `?` placeholders remain from when core also ran on SQLite; the schema is
`pg.SCHEMA`, and a new table goes there (each module's own SQLite schema is gone).

## Running core on Postgres

```bash
uv sync                                       # psycopg 3 is a core dependency (a binary wheel)
createdb --template=template0 --encoding=UTF8 --lc-collate=C --lc-ctype=C.UTF-8 board
MB_DATABASE_URL=postgresql://board@db.internal/board mb serve
```

- **Postgres 14 or newer** (`CREATE OR REPLACE TRIGGER`). Developed and tested on 16.2.
- **Collation `C`** so text sorts as SQLite sorts it (bytewise: `B` before `a`). Keep a UTF-8
  `LC_CTYPE` (`C.UTF-8` on Linux, `en_US.UTF-8` on macOS): search splits words with it.
- The schema is made on the first start and checked on every start (`db.init` → `pg.create_schema`,
  idempotent, under a lock so two servers starting together don't race).
- `MB_DATABASE_POOL` (default 32): how many Postgres connections a server process lends at once.
- `MB_DATABASE_LISTEN_URL` (default: `MB_DATABASE_URL`): where the change feed LISTENs. Behind a transaction
  pooler (PgBouncer, which a hosted workspace's core connects through: deploy/README.md) LISTEN needs a
  connection of its own that is kept, so it goes to Postgres direct. Everything else in core works pooled.
- Backups: the server's `pg-backup` service dumps the board every night (`mb backup` says so).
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
   writes); each of its tables must be one Postgres has, with no column Postgres lacks. **The
   SQLite file is only read.**
2. Makes the schema in Postgres and refuses unless it's empty (`--replace` empties it first).
3. Copies every table in one transaction, with `COPY`, in foreign-key order (what a row refers to
   goes in first), ids and all. Foreign keys are checked as rows go in: a broken reference in the
   SQLite file stops the copy with the table and row named, and nothing is kept. The triggers are
   off while it copies: the event log, search outbox and the rest come across as they were.
4. Builds the words index (`mb_words_rebuild()`) from the posts, items and memories, moves every identity sequence past the
   largest id copied, and sets the event log's counter to the last id SQLite ever gave
   (`sqlite_sequence`, which can be past the largest left after pruning). Then `ANALYZE`.
5. Checks every table: the same row count, and every row column by column by primary key. Any
   difference stops it with the row named.

A SQLite board names machines, agents and vault items in columns that TYPES-19 replaced with
their numbers, so today's core stops at the first such column (step 3), and nothing is kept. To bring one
across, migrate it with a core from before TYPES-19, then upgrade: the new core's first start
moves the names to numbers.

On a copy of the real board from 2026-10-03 (6 MB: 21,447 rows in 53 tables, 1,298 posts): copied
and every row checked in 0.8 s, 1.7 s for the whole command; nothing broke. On a 3,000-post
synthetic board, the copy was then served through `MB_DATABASE_URL`: changes, search, a new post (its
id after the copied ones) and `/v1` events from a cursor taken before the copy all worked.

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

### What differed, and where (the port; SQLite's side is gone)

| Difference | SQLite | Postgres | Where |
|---|---|---|---|
| JSON in a text column | `json_extract(col, '$.a.b')` | `(col::jsonb #>> '{a,b}')` | `db.json_text`, `db.json_number` |
| Scalar max/min | `MAX(a, b)` | `GREATEST(a, b)` | `db.greatest`, `db.least` |
| Joining a group's values | `GROUP_CONCAT` | `string_agg` | `db.group_concat` |
| Truncating a number | `CAST(x AS INTEGER)` | `trunc(x)` (a cast rounds) | `db.trunc` |
| Case-insensitive contains | `LIKE` ignores case | `LIKE` doesn't | `db.contains` + `db.like_escape` (`LOWER(..) LIKE LOWER(?) ESCAPE '\'` on both) |
| Words search | FTS5, `bm25()` | the words index, BM25 in SQL | `db.words_search` |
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
- `a IS DISTINCT FROM b`, not SQLite's `a IS NOT b`; no `LIMIT -1` (slice in Python instead).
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

The words index (since 14 October; thread 7286) is two tables kept by triggers, `words_docs (kind, doc_id, len)`
and `words_terms (kind, term, doc_id, tf)`, for posts (with their thread's title), items and memories. It replaced
the `tsvector` tables (`messages_fts`, `items_fts`) and `ts_rank`, which typed searches showed ranked worse
(MorpheusBench: 0.443 nDCG@10 for the live board against 0.571 for BM25).

- **Words** are made by `mb_words`, in SQL, exactly as MorpheusBench's `retrievers.words`: lower case, runs of
  letters and digits joined by `- _ .` kept whole and split into their parts (`mb_x` is `mb_x`, `mb`, `x`),
  stopwords out, a light stem ("deploys" and "deployed" are both `deploy`). `tests/test_words.py` checks them
  word for word against the bench's own code.
- **Ranking** is BM25 (k1 1.2, b 0.75, idf over every document of the kind), in one SQL statement
  (`pg.words_search`), checked score for score against the bench's.
- **Typing as you go:** a word the index doesn't have (3 letters or more) stands for up to 20 that begin with it.
  "Phrases" must be there whole.

### The change feed

Every table has a statement trigger that `NOTIFY`s `mb_changes`. Postgres delivers it at commit, so
the long polls wake on the commit itself instead of SQLite's 0.1 s poll of `data_version`. A post
is several autocommit statements, so `pg.changes` waits for a burst to go quiet (20 ms without one,
0.1 s at most) before waking: a long poll then sees the post whole, as SQLite's poll interval made it
see it. (`board.post` in one transaction would make that wait unnecessary; that's a behaviour change
for SQLite too, so it isn't made here.)

Streams wake only for their own (MB-164). Two more channels say what changed: each event added
`NOTIFY`s `mb_events` with its workspace's id (Postgres sends one per workspace per transaction), and
any change to `requests` `NOTIFY`s `mb_jobs`. `pg.feed` listens to all three on the process's one
connection and yields each burst's channels and payloads, and `ChangeWatcher` keeps a count per
workspace and one for the job list. An app stream waits for events in its person's workspaces, so
a post in another workspace doesn't make it query; a node stream's job watcher waits for `mb_jobs`
instead of looking at `requests` after every change. Both still wake every 25 s, which also covers
a workspace its person has just joined.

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

On 2026-10-04 (after rebasing on main at 6b78087): **SQLite 305 passed, 2 skipped; Postgres 305
passed, 2 skipped.**

## Speed

### On a copy of the real board

The 2026-10-03 copy (1,298 posts, the busiest thread 394 replies), M4 Max, Postgres 16.2 from pgserver
over a Unix socket, p50 of 200 runs. The apps' `/v1` reads, in process through FastAPI's TestClient
(`bench/postgres/v1_reads.py DATA_DIR`, the same script on main and on the port; it adds a token and
31 posts so there are events to read):

| `/v1` read | main, SQLite | the port, SQLite | the port, Postgres |
|---|---|---|---|
| channels | 4.65 / 4.67 ms | 4.79 / 4.70 ms | 3.77 / 3.76 ms |
| a channel's threads (the busiest) | 3.40 / 3.34 ms | 3.45 / 3.39 ms | 2.61 / 2.70 ms |
| a thread's posts (394 replies) | 3.44 / 3.51 ms | 3.45 / 3.50 ms | 2.98 / 3.03 ms |
| the inbox | 7.00 / 6.88 ms | 6.93 / 7.26 ms | 5.09 / 5.24 ms |
| events (the last 45) | 2.65 / 2.84 ms | 2.77 / 2.85 ms | 2.69 / 2.52 ms |
| who's available | 4.99 / 4.95 ms | 4.89 / 5.16 ms | 3.81 / 3.46 ms |

Two runs each, main and the port alternating (main is the port's base, e0a6597). On SQLite the port
costs nothing measurable: the runs differ by less than one run differs from the next (±0.3 ms on a
busy machine). Two queries were rewritten after this measurement found them:

- **who's available** had become a window function (SQLite's bare column beside `MAX()` isn't SQL
  Postgres takes); SQLite ran it in 2.4 ms against 0.65. It now finds each author's newest post by
  `MAX(id)`: 0.61 ms on SQLite, 0.28 on Postgres, the same rows.
- **a channel's threads** counted unread posts with a subquery per post; Postgres ran it as a scan
  of `thread_reads` for every post (4.8 ms for the endpoint). A `LEFT JOIN` gives the same counts:
  2.7 ms on Postgres, SQLite unchanged.

Core's functions on the same copy (`bench/postgres/port_bench.py --board board.db`, which copies the
file and copies that into Postgres):

| Path | SQLite p50 / p95 | Postgres p50 / p95 |
|---|---|---|
| changes summary (+ Needs you) | 6.11 / 6.39 ms | 3.91 / 4.40 ms |
| a thread read (394 replies) | 0.59 / 0.61 ms | 0.44 / 0.47 ms |
| inbox | 0.16 / 0.17 ms | 0.19 / 0.21 ms |
| search, a rare word | 0.06 / 0.07 ms | 0.51 / 0.54 ms |
| search, common words | 0.25 / 0.26 ms | 0.68 / 0.76 ms |
| a post, committed | 0.32 / 0.46 ms | 0.50 / 0.61 ms |
| a post waking the long polls | 52.8 / 54.7 ms | 22.1 / 22.3 ms |

### On a synthetic board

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
  Compare the two columns, not the absolute numbers.
- Search for a rare word is slower on Postgres (the planner scans the 12k-row index table rather than
  the GIN index at this size); common words, the expensive case, are faster.
- Waking a long poll: 22 ms is the change feed's 20 ms quiet window; SQLite's is its 0.1 s poll.
- Without `ANALYZE` (a freshly loaded database, before autovacuum gets to it), Postgres plans with
  empty statistics: search took 12 ms. `mb db migrate-to-postgres` runs `ANALYZE` after the copy.

## What's left

- **The move itself:** run the copy again on the day, from a snapshot taken with the server stopped
  (the 2026-10-03 copy went across whole, above).
- **Deploying:** the Docker image installs `--extra s3` only; Postgres needs `--extra postgres`, a
  Postgres server (or managed one), `MB_DATABASE_URL`, and `pg_dump` backups in place of
  `mb backup`. None of that is set up.
- **Writers that make events are serialised** (the event log's lock) and `db.transaction` takes a
  global writer lock, as SQLite does. Fine at today's scale; with many workspaces, a per-workspace
  lock (and counter) would let them write side by side.
- **Untested SQL:** every statement the suite runs passed on Postgres, and the code was swept for
  every SQLite-only construct (above). A statement no test runs could still fail on a type Postgres
  is stricter about (a text column compared to an integer parameter, say). They fail loudly.
- `messages_open_decisions` and other partial indexes rely on every `meta` being valid JSON, as on
  SQLite.
- The agent's own local state (`agent/state.py`, on each machine) stays SQLite: it isn't core.

## Moving production (thread 1808)

Two deploys, so the switch only happens once the copy is known to work on the real board:

1. **Rehearse.** `deploy/docker-compose.yml` runs Postgres beside core (on the compose network only,
   never published; its password, `MB_PG_PASSWORD`, made on the server in `.env`) and a nightly
   `pg_dump` (03:00 UTC, 14 kept, in the `pg-backups` volume). Core stays on SQLite and, at start, copies
   the live board into `mb_rehearsal` and checks every row (`pgcopy.rehearse`, `MB_PG_REHEARSE_URL`).
   `GET /v1/workspaces/{ws}/status` says how it went: `postgres_rehearsal {ok, tables, rows, seconds}`.
2. **Switch.** Set `MB_DATABASE_URL` for core (and have it wait for Postgres to be healthy). On its first
   start there, core finds `mb` empty and the SQLite file present, and brings the board across before
   serving (`pgcopy.adopt`, the same checked copy); after that the database is core's. The SQLite file
   is never written, so going back is removing `MB_DATABASE_URL` (losing what was written since).
