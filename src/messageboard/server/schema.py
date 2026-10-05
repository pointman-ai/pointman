"""Core's whole schema, made in one place (db.init → pg.create_schema): the board's tables and every
module's, all in pg.SCHEMA since core runs on Postgres only (thread 1808).

Core runs this on start, and the tests' template database is made the same way, so a new module's
tables can't be missed: they go in pg.SCHEMA.
"""

from __future__ import annotations

from pathlib import Path

from . import db, node_binding


def create(db_path: Path) -> None:
    db.init(db_path)
    conn = db.connect(db_path)
    try:
        node_binding.seed(conn)              # bindings for node tokens from before binding (node_binding.py)
    finally:
        conn.close()
