"""A board's rows from one core to another, for a move (`pointman core move dump|load`, MB-1076).

`dump` writes a frozen board's rows: each table as COPY writes it, its sequences' values, and a manifest (each table's
columns and rows, each blob's sha256, size and type), in a tar only its owner reads. No schema, function or trigger: the
core it goes to builds its own from its schema.sql.

`load` trusts nothing in the file. It names only what the board it loads into has (a table or column it hasn't is
refused), the rows go through Postgres's COPY parser, and no SQL from the file runs. It loads only into a board that's
frozen and has no posts, replacing every row in one transaction with the triggers off, so the load makes no events,
wakes or search work of its own; the words index is rebuilt from what came, and each table's rows are counted
against the manifest before it commits.

`load(hosted=True)` is the hosted import's (MB-1086): rows that would make our server act for the old core are
cleared or switched off in the same transaction, and `report` says what, for the person who moved."""
from __future__ import annotations

import io
import json
import os
import tarfile
import tempfile
from pathlib import Path

from psycopg import sql

from . import pg

# what stays with the core it came from: the move's own state, its streams and presence, and the words index that
# load rebuilds
LEFT_OUT = {"core_move", "node_streams", "channel_presence", "words_docs", "words_terms"}
VERSION = 1
# a hosted import clears these: the App's installations were the old core's (the cloud mints tokens only for a
# cell's own), and the outboxes are work for a search service the cell doesn't reach
HOSTED_CLEARED = ("github_installations", "search_outbox", "search_outbox_items", "memory_outbox", "trace_outbox")


def dump(conn, out: Path) -> dict:
    """A frozen board's rows into `out`, from one snapshot: its manifest."""
    conn.begin(write=False)
    try:
        if not conn.execute("SELECT 1 FROM core_move").fetchone():
            raise SystemExit("freeze the board first (pointman core move freeze): a dump is of a board nobody changes")
        tables = {}
        fd = os.open(out, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        os.fchmod(fd, 0o600)        # over a file that was there too, before a byte: the dump holds token hashes
        with open(fd, "wb") as f, tarfile.open(fileobj=f, mode="w") as tar:
            for t in pg.tables(conn):
                if t in LEFT_OUT:
                    continue
                cols = pg.columns(conn, t)
                with tempfile.TemporaryFile() as part:
                    with conn.copy(_copy(t, cols, "TO STDOUT")) as rows:
                        for chunk in rows:
                            part.write(chunk)
                    info = tarfile.TarInfo(f"tables/{t}")
                    info.size = part.tell()
                    part.seek(0)
                    tar.addfile(info, part)
                tables[t] = {"columns": cols, "rows": conn.execute(f'SELECT count(*) FROM "{t}"').fetchone()[0]}
            manifest = {
                "version": VERSION, "tables": tables,
                "sequences": {r[0]: r[1] for r in conn.execute(
                    "SELECT sequencename, last_value FROM pg_sequences WHERE schemaname = current_schema() "
                    "AND last_value IS NOT NULL")},
                "blobs": [list(r) for r in conn.execute("SELECT sha256, size, mime FROM blobs ORDER BY sha256")]}
            body = json.dumps(manifest).encode()
            info = tarfile.TarInfo("manifest.json")
            info.size = len(body)
            tar.addfile(info, io.BytesIO(body))
    finally:
        conn.rollback()
    return manifest


def load(conn, path: Path, *, hosted: bool = False) -> dict:
    """Every row of this board replaced by the dump's (a frozen board with no posts): the manifest, and with
    `hosted` its `report` (hosted_rules)."""
    with tarfile.open(path, mode="r:") as tar:
        manifest = json.load(tar.extractfile("manifest.json"))
        if manifest.get("version") != VERSION:
            raise SystemExit(f"that's not a board dump this core reads (version {manifest.get('version')!r})")
        tables = manifest["tables"]
        conn.begin(moving=True)
        try:
            if (conn.execute("SELECT state FROM core_move").fetchone() or ("",))[0] != "moving":
                raise SystemExit("freeze this board first (pointman core move freeze): a load replaces every row")
            if conn.execute("SELECT 1 FROM messages LIMIT 1").fetchone():
                raise SystemExit("this board has posts: a dump loads only into a new board")
            have = set(pg.tables(conn)) - {"core_move"}
            for t, spec in tables.items():
                if t not in have or t in LEFT_OUT:
                    raise SystemExit(f"this board has no table {t!r} to load")
                if extra := sorted(set(spec["columns"]) - set(pg.columns(conn, t))):
                    raise SystemExit(f"this board's {t} has no column {extra}: is this core older than the dump's?")
            for t in sorted(have):
                conn.execute(f'ALTER TABLE "{t}" DISABLE TRIGGER USER')
            conn.execute("TRUNCATE " + ", ".join(f'"{t}"' for t in sorted(have)))
            for t in _order(conn, sorted(tables)):
                with conn.copy(_copy(t, tables[t]["columns"], "FROM STDIN")) as copy, \
                        tar.extractfile(f"tables/{t}") as rows:
                    while chunk := rows.read(1 << 20):
                        copy.write(chunk)
                if (n := conn.execute(f'SELECT count(*) FROM "{t}"').fetchone()[0]) != tables[t]["rows"]:
                    raise SystemExit(f"{t}: {n} rows loaded, the dump says {tables[t]['rows']}")
            sequences = {r[0] for r in conn.execute(
                "SELECT sequencename FROM pg_sequences WHERE schemaname = current_schema()")}
            for name, value in manifest["sequences"].items():
                if name in sequences and isinstance(value, int) and value > 0:
                    conn.execute("SELECT setval(CAST(quote_ident(?) AS regclass), ?)", (name, value))
            if hosted:      # (triggers still off: what it changes makes no events either)
                manifest["report"] = hosted_rules(conn, have)
            for t in sorted(have):
                conn.execute(f'ALTER TABLE "{t}" ENABLE TRIGGER USER')
            conn.execute("SELECT mb_words_rebuild()")
        except BaseException:
            conn.rollback()
            raise
        conn.commit()
    return manifest


def hosted_rules(conn, have: set[str]) -> list[str]:
    """What a hosted import changes in what it loaded, in plain lines: the App's installations and the search
    outboxes cleared; workflows a webhook starts switched off (their senders still call the old core), the rest
    listed. Schedules need nothing: one fires only in a minute its cron names, never for minutes gone by."""
    from . import workflows as wf

    report = []
    if "github_installations" in have and (n := conn.execute("SELECT count(*) FROM github_installations").fetchone()[0]):
        report.append(f"GitHub: {n} connection{'s' * (n != 1)} cleared; connect GitHub again in Settings")
    for t in HOSTED_CLEARED:
        if t in have:
            conn.execute(f'DELETE FROM "{t}"')
    off, on = [], []
    for row in conn.execute("SELECT * FROM workflows WHERE enabled = 1 ORDER BY id").fetchall():
        try:
            kind = wf.parse(wf.live_text(conn, row)).trigger.get("kind")
        except wf.Problems:
            kind = None
        if kind == "webhook":
            conn.execute("UPDATE workflows SET enabled = 0 WHERE id = ?", (row["id"],))
            off.append(row["name"])
        else:
            on.append(f"{row['name']} ({kind or 'unreadable'})")
    if off:
        report.append(f"Switched off, as their senders still call the old address: {_names(off)}. Give each sender "
                      "its new address, then switch it on")
    if on:
        report.append(f"Workflows still on: {_names(on)}")
    return report


def _names(names: list[str], most: int = 20) -> str:
    return ", ".join(n[:80] for n in names[:most]) + (f" and {len(names) - most} more" if len(names) > most else "")


def _copy(table: str, columns: list[str], way: str) -> sql.Composed:
    names = sql.SQL(", ").join(map(sql.Identifier, columns))
    return sql.SQL("COPY {} ({}) " + way).format(sql.Identifier(table), names)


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
        if not (ready := sorted(t for t, d in deps.items() if not d - set(out))):
            raise SystemExit(f"foreign keys go round in a circle: {sorted(deps)}")
        out += ready
        for t in ready:
            del deps[t]
    return out

