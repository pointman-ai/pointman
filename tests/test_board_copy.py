"""A board's rows from one core to another (boardcopy.py, `pointman core move dump|load`): data only, into a new
frozen board, refusing what that board hasn't, and making nothing of the load's own."""
import io
import json
import re
import tarfile

import pytest
from fastapi.testclient import TestClient

from messageboard.server import boardcopy, db, pg
from messageboard.server.app import create_app
from tests.test_board import channel_posts, env, new_channel, say  # noqa: F401  (env is a fixture)
from tests.test_core_move import move
from tests.test_server import upload


def rows(conn) -> dict:
    """Every row of every table a dump carries, and the sequences' values."""
    return {t: sorted(map(tuple, conn.execute(f'SELECT * FROM "{t}"')), key=repr) for t in pg.tables(conn)
            if t not in boardcopy.LEFT_OUT} | {"(sequences)": sorted(map(tuple, conn.execute(
                "SELECT sequencename, last_value FROM pg_sequences WHERE schemaname = current_schema()")))}


def test_a_frozen_board_s_rows_load_into_a_new_frozen_board_and_nothing_else_is_made(env, tmp_path):
    c, james, a, b, dump = env["client"], env["james"], env["data"], tmp_path / "b", tmp_path / "board.dump"
    ch = new_channel(c, james, "cuts", "first")["id"]
    say(c, james, ch, "second")
    upload(c, james, b"a file of its own")
    with pytest.raises(SystemExit, match="freeze the board first"):
        move(a, "dump", str(dump))
    move(a, "freeze")
    dump.write_text("an older file anyone reads")
    dump.chmod(0o644)
    move(a, "dump", str(dump))
    assert dump.stat().st_mode & 0o777 == 0o600
    with pytest.raises(SystemExit, match="freeze this board first"):
        move(b, "load", str(dump))
    move(b, "freeze")
    move(b, "load", str(dump))
    a_conn, b_conn = db.connect(a / "board.db"), db.connect(b / "board.db")
    assert rows(b_conn) == rows(a_conn)     # the same rows, and no event, wake or outbox row of the load's own
    assert b_conn.execute("SELECT count(*) FROM words_docs").fetchone()[0] > 0     # the words index rebuilt
    assert pg.move(b_conn)[0] == "moving"
    with pytest.raises(SystemExit, match="has posts"):
        move(b, "load", str(dump))
    move(b, "unfreeze")
    with TestClient(create_app(b)) as on_b:     # the same token there; new ids carry on after the board's
        assert [p["id"] for p in channel_posts(on_b, james, ch)] == [p["id"] for p in channel_posts(c, james, ch)]
        assert int(say(on_b, james, ch, "third")["id"].removeprefix("post_")) > max(
            int(p["id"].removeprefix("post_")) for p in channel_posts(c, james, ch))


def dump_of(path, manifest: dict) -> None:
    with tarfile.open(path, "w") as tar:
        body = json.dumps(manifest).encode()
        info = tarfile.TarInfo("manifest.json")
        info.size = len(body)
        tar.addfile(info, io.BytesIO(body))


@pytest.mark.parametrize("tables, says", [
    ({"nope": {"columns": ["x"], "rows": 0}}, "no table 'nope'"),
    ({"core_move": {"columns": ["id"], "rows": 0}}, "no table 'core_move'"),
    ({"members": {"columns": ["id", "evil"], "rows": 0}}, "no column ['evil']"),
])
def test_a_load_refuses_a_table_or_column_its_board_hasnt_and_changes_nothing(tmp_path, tables, says):
    b, dump = tmp_path / "b", tmp_path / "board.dump"
    dump_of(dump, {"version": 1, "tables": tables, "sequences": {}, "blobs": []})
    move(b, "freeze")
    was = rows(db.connect(b / "board.db"))
    with pytest.raises(SystemExit, match=re.escape(says)):
        move(b, "load", str(dump))
    assert rows(db.connect(b / "board.db")) == was
