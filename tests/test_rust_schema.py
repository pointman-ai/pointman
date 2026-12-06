"""The Rust core owning a board's schema (`--schema`, init.rs): on an empty database, started twice, it makes the same
schema as Python's core and seeds the board once (workspace 1, #general, its owner); it refuses a board that needs
Python's flatten.py or db._migrate_data's backfills. Runs with MB_TEST_CORE=rust (MB_CORE_RS_BIN)."""

from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

from messageboard.server import db, pg
from tests import both_cores
from tests.conftest import _Postgres

pytestmark = [pytest.mark.both_cores,
              pytest.mark.skipif(both_cores.CORE != "rust", reason="the Rust core's binary: MB_TEST_CORE=rust")]

# the schema as Postgres has it: every column, constraint, index, function and trigger
SHAPE = """
SELECT 'c', table_name || '.' || column_name || ' ' || data_type || ' ' || is_nullable || ' ' || coalesce(column_default, '')
  || ' ' || is_identity FROM information_schema.columns WHERE table_schema = current_schema()
UNION ALL SELECT 'k', conrelid::regclass || ' ' || conname || ' ' || pg_get_constraintdef(oid) FROM pg_constraint
  WHERE connamespace = current_schema()::regnamespace
UNION ALL SELECT 'i', indexdef FROM pg_indexes WHERE schemaname = current_schema()
UNION ALL SELECT 'f', pg_get_functiondef(p.oid) FROM pg_proc p WHERE pronamespace = current_schema()::regnamespace
UNION ALL SELECT 't', tgrelid::regclass || ' ' || pg_get_triggerdef(oid) FROM pg_trigger WHERE NOT tgisinternal
ORDER BY 1, 2"""


def empty(name: str) -> str:
    with _Postgres._connect() as a:
        a.execute(f'DROP DATABASE IF EXISTS "{name}" WITH (FORCE)')
        a.execute(f"CREATE DATABASE \"{name}\" TEMPLATE template0 ENCODING 'UTF8' LC_COLLATE 'C'")
    _Postgres.made.add(name)
    return _Postgres._url(name)


def start(url: str) -> subprocess.CompletedProcess | str:
    """The core with --schema on `url`: its first line once it listens (then stopped), or the run that ended."""
    p = subprocess.Popen([os.environ["MB_CORE_RS_BIN"], "--database-url", url, "--listen", "127.0.0.1:0", "--schema"],
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                         env={**os.environ, "MB_SECRET": "test", "MB_OWNER": "ada-lovelace"},
                         cwd=Path(__file__).parent.parent)
    line = p.stdout.readline()
    if line.startswith("listening "):
        p.terminate()
        p.wait(10)
        return line
    p.wait(10)
    return subprocess.CompletedProcess(p.args, p.returncode, line, p.stderr.read())


def rows(url: str, sql: str) -> list:
    c = pg.connect(url)
    try:
        return [tuple(r) for r in c.execute(sql).fetchall()]
    finally:
        c.close()


def test_an_empty_database_started_twice_gets_python_s_schema_and_one_seeded_board():
    rust = empty("mbt_rs_schema")
    assert start(rust).startswith("listening ")
    assert start(rust).startswith("listening ")             # again: the schema applies as before, nothing seeded twice
    python = empty("mbt_rs_schema_py")
    c = pg.connect(python)
    try:
        db.migrate(c)
    finally:
        c.close()
    assert rows(rust, SHAPE) == rows(python, SHAPE)
    assert rows(rust, "SELECT id, slug, name FROM workspaces") == [(1, "ada-lovelace", "Ada-Lovelace's board")]
    assert rows(rust, "SELECT m.handle, m.name, m.kind, w.role FROM members m JOIN workspace_members w "
                      "ON w.member_id = m.id AND w.workspace_id = 1") == [("ada-lovelace", "Ada-Lovelace", "human", "owner")]
    assert rows(rust, "SELECT workspace_id, name, kind FROM channels") == [(1, "general", "channel")]
    assert rows(rust, "SELECT move FROM core_moves_done") == [("migrate_data",)]
    # Python's core starting on it after finds nothing to do
    c = pg.connect(rust)
    try:
        db.migrate(c)
    finally:
        c.close()
    assert rows(rust, "SELECT count(*) FROM workspaces") == [(1,)]
    assert rows(rust, "SELECT count(*) FROM channels") == [(1,)]


def test_a_board_python_s_backfills_have_not_reached_is_refused():
    url = empty("mbt_rs_schema_old")
    c = pg.connect(url)
    try:
        pg.create_schema(c)                                 # the schema, but not _migrate_data
        c.execute("INSERT INTO members (handle, name, kind, created_at) VALUES ('ada', 'Ada', 'human', 0)")
    finally:
        c.close()
    ran = start(url)
    assert ran.returncode != 0 and "needs Python's backfills" in ran.stderr
    assert rows(url, "SELECT count(*) FROM workspaces") == [(0,)]


def test_a_board_from_before_the_flatter_board_is_refused():
    url = empty("mbt_rs_schema_flat")
    c = pg.connect(url)
    try:
        c.execute("CREATE TABLE messages (id bigint PRIMARY KEY, thread_id bigint)")
    finally:
        c.close()
    ran = start(url)
    assert ran.returncode != 0 and "flatten.py" in ran.stderr
    assert rows(url, "SELECT to_regclass('workspaces')") == [(None,)]
