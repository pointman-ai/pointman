"""Old boards in SQLite files come across into Postgres whole (`mb db migrate-to-postgres`, and core's
first start: pgcopy.py). Core runs on Postgres only (thread 1808), so a SQLite board here is made the
way old ones were: core's tables, filled by core's code, written into a SQLite file."""

import sqlite3

import pytest

from messageboard.server import board, db, engage, pg, pgcopy


def sqlite_board(path, monkeypatch=None, fill=None):
    """A SQLite board at `path`: a board made and filled by core (on Postgres), every table of it
    written into a SQLite file with the same columns, as an old board's file had them."""
    made = path.parent / "made" / "board.db"
    db.init(made)
    conn = db.connect(made)
    if fill:
        fill(conn)
    path.parent.mkdir(parents=True, exist_ok=True)
    out = sqlite3.connect(path)
    for t in pg.tables(conn):
        if t in pg.BOOKKEEPING or t in ("messages_fts", "events_head"):
            continue
        cols = pg.columns(conn, t)
        out.execute(f"CREATE TABLE {t} ({', '.join(cols)})")
        rows = [tuple(bytes(v) if isinstance(v, memoryview) else v for v in r)
                for r in conn.execute(f"SELECT {', '.join(cols)} FROM {t}").fetchall()]
        out.executemany(f"INSERT INTO {t} VALUES ({', '.join('?' * len(cols))})", rows)
    out.commit()
    out.close()
    conn.close()


def fill(conn):
    ids = {h: db.ensure_member(conn, h, h.title(), kind, None)
           for h, kind in (("james", "human"), ("scene", "agent"), ("editor", "agent"))}
    eng = board.create_channel(conn, "board-eng", "the board", ids["james"])
    root = board.post(conn, eng, ids["james"], "Shall we move to Postgres? @scene", title="Postgres everywhere")
    reply = board.post(conn, eng, ids["scene"], "Deployed the router to the server", thread_id=root,
                       meta={"decision": {"status": "open", "for": [ids["james"]]}})
    board.toggle_reaction(conn, reply, ids["james"], "👍")
    board.mark_thread_read(conn, root, ids["editor"])
    dm = board.dm(conn, [ids["james"], ids["editor"]])
    board.post(conn, dm, ids["editor"], "a private word")
    board.edit(conn, reply, ids["scene"], "Deployed the router to the new server")
    conn.execute("INSERT INTO file_index (agent, updated_at, root, data) VALUES ('mac', 1.5, '/x', ?)", (b"\x00\x01",))
    engage.close(conn, ids["james"], engage.open_(conn, 1, ids["james"], "thread", root, "search", "postgres"), 30, True)


def test_a_sqlite_board_copies_into_postgres_whole(tmp_path, monkeypatch):
    src = tmp_path / "s" / "board.db"
    sqlite_board(src, monkeypatch, fill)
    target = db.postgres_url(tmp_path / "p" / "board.db")      # a new board's database: not empty
    with pytest.raises(RuntimeError, match="isn't empty"):
        pgcopy.copy_board(src, target, log=lambda _: None)
    counts = pgcopy.copy_board(src, target, replace=True, log=lambda _: None)
    s = sqlite3.connect(src)
    for t, n in counts.items():
        assert n == s.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0], t
    assert counts["messages"] == 3 and counts["reactions"] == 1

    conn = db.connect(tmp_path / "p" / "board.db")
    james = board.member_by_handle(conn, "james")["id"]
    eng = conn.execute("SELECT id FROM channels WHERE name = 'board-eng'").fetchone()[0]
    # the search index was built: word forms, the title
    found = [r["body"] for r in board.search(conn, james, "deploys")]
    assert found == ["Deployed the router to the new server"]
    assert board.search(conn, james, "postgres")[0]["title"] == "Postgres everywhere"
    # new rows carry on after the copied ids
    last = conn.execute("SELECT MAX(id) FROM messages").fetchone()[0]
    assert board.post(conn, eng, james, "and the next one") == last + 1
    assert db.ensure_member(conn, "loupe", "Loupe", "agent", None) == 4
    # the open decision is still found through its index's expression
    from messageboard.server import decisions
    assert [r["body"] for r, _ in decisions.needs_you(conn, james)] == ["Deployed the router to the new server"]
    assert bytes(conn.execute("SELECT data FROM file_index").fetchone()[0]) == b"\x00\x01"


def test_production_moves_by_a_rehearsal_then_core_adopting_the_board(tmp_path, monkeypatch):
    """James, thread 1808: the live board is copied into a database of its own first (core stays on
    SQLite), then core's first start on an empty Postgres brings it across before serving."""
    import psycopg

    src = tmp_path / "s" / "board.db"
    sqlite_board(src, monkeypatch, fill)
    base = db.postgres_url(tmp_path / "p" / "board.db")
    name = "mbt_move_" + tmp_path.name[-12:].replace("-", "_").lower()
    url = psycopg.conninfo.make_conninfo(base, dbname=name)
    admin = psycopg.conninfo.make_conninfo(base, dbname="postgres")
    with psycopg.connect(admin, autocommit=True) as a:
        a.execute(f'CREATE DATABASE "{name}"')                    # empty: no schema, no rows
    try:
        out = pgcopy.rehearse(src, url, log=lambda _: None)
        assert out["rows"] > 0 and out["tables"] > 20
        assert pgcopy._empty(url)                                  # the rehearsal left the real one alone
        assert pgcopy.adopt(src, url, log=lambda _: None) is True
        assert not pgcopy._empty(url)
        assert pgcopy.adopt(src, url, log=lambda _: None) is False    # once only: then it's core's
        assert pgcopy.adopt(tmp_path / "nothing.db", url, log=lambda _: None) is False
        conn = pg.connect(url)
        assert conn.execute("SELECT COUNT(*) FROM messages").fetchone()[0] == 3
        conn.close()
    finally:
        pg.close_pools()
        with psycopg.connect(admin, autocommit=True) as a:
            a.execute(f'DROP DATABASE IF EXISTS "{name}" WITH (FORCE)')
            a.execute(f'DROP DATABASE IF EXISTS "{name}_rehearsal" WITH (FORCE)')
