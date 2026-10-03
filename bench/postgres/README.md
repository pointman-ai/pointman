# Postgres for every core: the port and its speed (thread 868)

> **The real port followed** ([docs/dev/postgres.md](../../docs/dev/postgres.md)): core's SQL runs on
> both, `pytest --postgres` runs the suite on Postgres, and `port_bench.py` times the ported code on
> both. The shim and plugin below are the experiment that came before; nothing imports them.

The architecture PRD moves every core from SQLite to Postgres (hosted, self-hosted and the Mac app's
own private one). This experiment measures what that costs before anyone ports anything:

- **`pgcompat.py`:** a `sqlite3`-shaped connection over psycopg 3 that translates the board's SQL
  mechanically (`?` and `:name` parameters, `INSERT OR IGNORE/REPLACE`, `lastrowid` via `RETURNING`,
  `json_extract`, scalar `MAX(a, b)`, booleans summed or compared, `PRAGMA`s, `LIKE` → `ILIKE`) and
  keeps SQLite's `data_version` as a sequence that every table's trigger bumps (and `NOTIFY`s).
- **`pgplugin.py`:** `pytest -p pgplugin` runs the real test suite against Postgres through it, a
  fresh database per test.
- **`bench.py`, `explain.py`:** the hot paths on a production snapshot, SQLite against Postgres, and
  where Postgres spends its time.
- **`pipeline.py`:** the changes summary's statements through the shim, on plain psycopg, and in one
  pipeline.

```bash
uv pip install pgserver "psycopg[binary]"        # pgserver bundles Postgres 16: nothing system-wide
PYTHONPATH=bench/postgres uv run pytest -p pgplugin -q
# a read-only snapshot of the live board into bench/postgres/snap.db (it's ignored by git), then:
PYTHONPATH=bench/postgres uv run python bench/postgres/bench.py
```

## Results (2026-10-01, M4 Max, Postgres 16.2 from pgserver, local socket)

**The port is mostly mechanical:** through the shim, **130 of 151 tests pass** unchanged. What's left
is a handful of real rewrites:

| Needs a hand port | Where |
|---|---|
| A bare column beside `MAX()` (SQLite takes that row's values; Postgres wants them grouped): use `DISTINCT ON … ORDER BY` | `board.available_members` (who_is_available) and two more |
| `NOT <integer column>` (SQLite booleans are integers) | one query |
| Text into an integer column without a cast | `db.migrate`'s spawn backfill (old databases only) |
| Code and tests that open the file with `sqlite3` directly | a few tests, `migrate`'s `PRAGMA foreign_keys` dance |

The real port shouldn't ship a translation layer: port the SQL to Postgres once (the shim's rules
are the checklist), with typed parameters bound on the server so statements can be prepared.

**A private Postgres is cheap:** 33 MB of binaries plus 38 MB for an empty database; **1.9 s** the
first launch (create + start), **0.13 s** every launch after; **15 MB** of memory idle.

**Speed on the board's own data** (17,831 rows):

| Path | SQLite p50 | Postgres p50 |
|---|---|---|
| `/api/changes` summary | 2.3 ms | 7.9 ms |
| inbox | 0.21 ms | 0.33 ms |
| a thread (the biggest) | 0.55 ms | 0.50 ms |
| search | 0.85 ms | 2.1 ms |
| a reply, committed | 0.11 ms | 0.41 ms |
| **a commit waking the long polls** | **62 ms** (data_version polled every 100 ms; max 105) | **4.8 ms** (`LISTEN`/`NOTIFY`; max 7) |

- **Inside Postgres the summary costs what SQLite does:** 0.46 ms planning + 2.8 ms executing its 7
  statements. **The rest of the 7.9 ms is the shim, not round trips** (`pipeline.py`): the same 7
  statements on plain psycopg take **2.6 ms** one after another, and 2.5 ms in one pipeline, against
  9.3 ms through the shim in that run (it rewrites every statement in Python and binds parameters
  on the client). A real port, with server-side parameters and psycopg's prepared statements, runs
  the summary as fast as SQLite does (2.3 ms) without batching.
- **Every path stays in milliseconds**, against ~250 ms of network between the phone and the
  server, and live updates get about 13× quicker.
