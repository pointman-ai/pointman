"""A SQLite board into Postgres (`mb db migrate-to-postgres URL`, docs/dev/postgres.md): every table
copied with its ids, the sequences moved past them, the search index built, and every table checked
row for row against the source.

The source is never written: it's copied first (SQLite's backup API, a consistent snapshot even
while the server runs), the copy is brought up to the current schema, and that's what goes across.
The target gets the schema and must be empty (--replace empties it first). The copy is one
transaction: it all goes in, or nothing does. Foreign keys are checked as rows go in, so a board
whose SQLite file holds a broken reference stops with the table and row named."""

from __future__ import annotations

import sqlite3
import tempfile
import time
from collections.abc import Callable
from pathlib import Path

from . import agent_registry, db, github, node_binding, oauth, pg, waking

SQLITE_ONLY = ("sqlite_sequence", "sqlite_stat1", "sqlite_stat4")


def _sqlite_tables(src: sqlite3.Connection) -> list[str]:
    return [r[0] for r in src.execute("""SELECT name FROM sqlite_master WHERE type = 'table'
                                          AND name NOT LIKE 'messages_fts%' AND name NOT LIKE 'sqlite_%'""")]


def _order(conn, tables: list[str]) -> list[str]:
    """Tables with what they reference first (foreign keys), so every row's references exist."""
    deps: dict[str, set[str]] = {t: set() for t in tables}
    for child, parent in conn.execute(
            """SELECT tc.table_name, ccu.table_name FROM information_schema.table_constraints tc
               JOIN information_schema.constraint_column_usage ccu ON ccu.constraint_name = tc.constraint_name
                    AND ccu.table_schema = tc.table_schema
               WHERE tc.constraint_type = 'FOREIGN KEY' AND tc.table_schema = current_schema()"""):
        if child in deps and parent in deps and child != parent:
            deps[child].add(parent)
    out: list[str] = []
    while deps:
        ready = sorted(t for t, d in deps.items() if not d - set(out))
        if not ready:
            raise RuntimeError(f"foreign keys go round in a circle: {sorted(deps)}")
        for t in ready:
            out.append(t)
            del deps[t]
    return out


def _key(conn, table: str) -> list[str]:
    """A table's primary key columns (the order rows are copied and compared in)."""
    return [r[0] for r in conn.execute(
        """SELECT a.attname FROM pg_index i JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = ANY(i.indkey)
           WHERE i.indrelid = CAST(? AS regclass) AND i.indisprimary ORDER BY array_position(i.indkey, a.attnum)""",
        (table,))]


def _same(a, b) -> bool:
    """SQLite's value and Postgres's are the same (numbers as numbers: SQLite may keep a number as
    text in a column of any type, or an integer in a REAL one)."""
    if isinstance(a, str) and isinstance(b, (int, float)):
        try:
            return float(a) == float(b)
        except ValueError:
            return False
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return float(a) == float(b)
    if isinstance(a, memoryview):
        a = bytes(a)
    if isinstance(b, memoryview):
        b = bytes(b)
    return a == b


def copy_board(sqlite_path: Path, url: str, *, replace: bool = False,
               log: Callable[[str], None] = print) -> dict[str, int]:
    """Copy the board in `sqlite_path` into the (empty) Postgres database at `url`. Returns the rows
    copied per table. Raises if anything doesn't match."""
    started = time.monotonic()
    with tempfile.TemporaryDirectory() as tmp:
        snap = Path(tmp) / "board.db"
        live = sqlite3.connect(f"file:{sqlite_path}?mode=ro", uri=True)
        dst = sqlite3.connect(snap)
        live.backup(dst)
        live.close()
        dst.close()
        src = db.connect_sqlite(snap)
        src.executescript(db.SCHEMA)
        db.migrate(src)              # the copy at the current schema (the source file isn't touched)
        src.executescript(github.SCHEMA)
        src.executescript(agent_registry.SCHEMA)
        waking.migrate(src)
        src.executescript(oauth.SCHEMA)
        src.executescript(node_binding.SCHEMA)
        log(f"snapshot of {sqlite_path} taken and brought up to date")

        conn = pg.connect(url)
        pg.create_schema(conn)
        pg_tables = set(pg.tables(conn))
        tables = _sqlite_tables(src)
        missing = [t for t in tables if t not in pg_tables]
        if missing:
            raise RuntimeError(f"Postgres has no table for {missing}: add it to pg.SCHEMA first")
        full = [t for t in pg_tables
                if t not in pg.BOOKKEEPING and conn.execute(f"SELECT 1 FROM {t} LIMIT 1").fetchone()]
        if full and not replace:
            raise RuntimeError(f"the Postgres database isn't empty ({', '.join(sorted(full))}); "
                               "pass --replace to empty it first")
        order = _order(conn, tables)
        counts: dict[str, int] = {}
        conn.begin()
        try:
            if full:
                conn.execute(f"TRUNCATE {', '.join(sorted(pg_tables))} RESTART IDENTITY")
            for t in pg_tables:     # the copy brings the rows the triggers would have made (events, outbox)
                conn.execute(f"ALTER TABLE {t} DISABLE TRIGGER USER")
            for t in order:
                src_cols = [r["name"] for r in src.execute(f"PRAGMA table_info({t})")]
                dst_cols = pg.columns(conn, t)
                extra = [c for c in src_cols if c not in dst_cols]
                if extra:
                    raise RuntimeError(f"{t}: Postgres has no column {extra} (add it to pg.SCHEMA)")
                key = _key(conn, t) or src_cols
                cols = ", ".join(src_cols)
                n = 0
                with conn.copy(f"COPY {t} ({cols}) FROM STDIN") as copy:
                    for row in src.execute(f"SELECT {cols} FROM {t} ORDER BY {', '.join(key)}"):
                        copy.write_row(tuple(row))
                        n += 1
                counts[t] = n
                log(f"  {t}: {n}")
            for t in pg_tables:
                conn.execute(f"ALTER TABLE {t} ENABLE TRIGGER USER")
            conn.execute("INSERT INTO messages_fts (message_id, doc) SELECT id, mb_search_doc(title, body) FROM messages")
            seq = src.execute("SELECT seq FROM sqlite_sequence WHERE name = 'events'").fetchone() \
                if src.execute("SELECT 1 FROM sqlite_master WHERE name = 'sqlite_sequence'").fetchone() else None
            pg.after_copy(conn, last_event_id=seq[0] if seq else 0)
            conn.commit()
        except BaseException:
            conn.rollback()
            raise
        conn.execute("ANALYZE")        # the planner's statistics, before the first query plans on empty ones
        log("checking every row")
        check(src, conn, tables)
        src.close()
    log(f"copied {sum(counts.values())} rows in {len(counts)} tables in {time.monotonic() - started:.1f} s; "
        "every row matches")
    return counts


def check(src: sqlite3.Connection, conn, tables: list[str]) -> None:
    """Every table has the same rows on both sides (by primary key, column by column)."""
    for t in tables:
        a = src.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0]
        b = conn.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0]
        if a != b:
            raise RuntimeError(f"{t}: {a} rows in SQLite, {b} in Postgres")
        cols = [r["name"] for r in src.execute(f"PRAGMA table_info({t})")]
        key = [cols.index(k) for k in _key(conn, t)] or list(range(len(cols)))
        sel = ", ".join(cols)
        theirs = {tuple(str(y[k]) for k in key): y for y in conn.execute(f"SELECT {sel} FROM {t}")}
        for x in src.execute(f"SELECT {sel} FROM {t}"):
            y = theirs.get(tuple(str(x[k]) for k in key))
            if y is None:
                raise RuntimeError(f"{t}: the row {tuple(x[k] for k in key)} isn't in Postgres")
            for c, u, v in zip(cols, x, y):
                if not _same(u, v):
                    raise RuntimeError(f"{t} {tuple(x[k] for k in key)}, {c}: {u!r} in SQLite, {v!r} in Postgres")
    n = conn.execute("SELECT COUNT(*) FROM messages_fts").fetchone()[0]
    m = conn.execute("SELECT COUNT(*) FROM messages").fetchone()[0]
    if n != m:
        raise RuntimeError(f"the search index has {n} posts of {m}")


# ---------------------------------------------------------------- production's move (James, thread 1808)


def _with_db(url: str, name: str) -> str:
    import psycopg

    return psycopg.conninfo.make_conninfo(url, dbname=name)


def _empty(url: str) -> bool:
    conn = pg.connect(url)
    try:
        if conn.execute("SELECT to_regclass('members')").fetchone()[0] is None:
            return True
        return conn.execute("SELECT 1 FROM members LIMIT 1").fetchone() is None
    finally:
        conn.close()


def rehearse(sqlite_path: Path, url: str, log: Callable[[str], None] = print) -> dict:
    """Copy the live board into a database of its own beside `url`'s (`<name>_rehearsal`, made if need
    be, emptied each time) and check every row, while core keeps running on SQLite: the move,
    tried on the real board without switching. Returns {at, tables, rows, seconds}."""
    import psycopg

    name = psycopg.conninfo.conninfo_to_dict(url).get("dbname") or "mb"
    target = f"{name}_rehearsal"
    with psycopg.connect(_with_db(url, "postgres"), autocommit=True) as admin:
        if not admin.execute("SELECT 1 FROM pg_database WHERE datname = %s", (target,)).fetchone():
            admin.execute(f'CREATE DATABASE "{target}"')
    started = time.monotonic()
    counts = copy_board(sqlite_path, _with_db(url, target), replace=True, log=log)
    return {"at": time.time(), "tables": len(counts), "rows": sum(counts.values()),
            "seconds": round(time.monotonic() - started, 1)}


def adopt(sqlite_path: Path, url: str, log: Callable[[str], None] = print) -> bool:
    """Core's first start on Postgres: if its database is empty and the SQLite board is there, copy
    the board across (checked row for row) before serving. The SQLite file isn't touched, so it stays
    the way back. Returns whether it copied."""
    if not sqlite_path.exists() or not _empty(url):
        return False
    log(f"Postgres is empty and {sqlite_path} is here: moving the board across")
    copy_board(sqlite_path, url, log=log)
    return True
