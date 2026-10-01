"""pytest -p pgplugin: the board's tests, unchanged, against Postgres (through pgcompat)."""

import hashlib
import os
import sys
from pathlib import Path

import pgserver
import psycopg

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))
import pgcompat  # noqa: E402

from messageboard.server import db  # noqa: E402

SERVER = pgserver.get_server(str(HERE / "testcluster"), cleanup_mode="stop")
ADMIN = SERVER.get_uri()


def uri(name: str) -> str:
    return psycopg.conninfo.make_conninfo(ADMIN, dbname=name)


def _admin():
    return psycopg.connect(ADMIN, autocommit=True)


MIGRATE_ISSUES: list[str] = []


def build_template():
    with _admin() as a:
        a.execute("DROP DATABASE IF EXISTS mb_template")
        a.execute("CREATE DATABASE mb_template")
    with psycopg.connect(uri("mb_template"), autocommit=True) as c:
        for stmt in pgcompat.schema(db.SCHEMA):
            if stmt.upper().startswith(("INSERT", "CREATE")):
                c.execute(pgcompat.Translator({}, set())(stmt, False)[0])
        pgcompat.install_changes(c)
    class Tolerant(pgcompat.Connection):
        """migrate() upgrades old databases; on a fresh schema its backfills do nothing, but some
        don't type-check on Postgres. Record them (hand-port items) and carry on."""
        def execute(self, sql, params=None):
            try:
                return super().execute(sql, params)
            except Exception as e:
                MIGRATE_ISSUES.append(str(e).split("\n")[0])
                return pgcompat.Cursor.__new__(pgcompat.Cursor)
    conn = Tolerant(uri("mb_template"))
    db.migrate(conn)
    conn.close()
    if MIGRATE_ISSUES:
        print("migrate() statements that need a hand port:", *MIGRATE_ISSUES, sep="\n  ")


if os.environ.get("PG_REBUILD_TEMPLATE", "1") == "1":
    build_template()

_made: set[str] = set()
MIGRATE_ISSUES: list[str] = []


def name_for(path) -> str:
    return "t" + hashlib.md5(str(Path(path).resolve()).encode()).hexdigest()[:16]


def ensure(path) -> str:
    name = name_for(path)
    if name not in _made:
        with _admin() as a:
            if not a.execute("SELECT 1 FROM pg_database WHERE datname = %s", (name,)).fetchone():
                a.execute(f"CREATE DATABASE {name} TEMPLATE mb_template")
        _made.add(name)
    return name


def pg_connect(path):
    return pgcompat.Connection(uri(ensure(path)))


def pg_init(path):
    Path(path).parent.mkdir(parents=True, exist_ok=True)
    ensure(path)


db.connect = pg_connect
db.init = pg_init
