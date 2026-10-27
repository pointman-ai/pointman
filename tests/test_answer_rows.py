"""What one answer has read already (answer.py, TYPES-15): a rolled-back transaction's reads don't outlive it, and a
kept channel counts only in its own workspace, as kept items do."""

import pytest

from messageboard.server import answer, board, db


@pytest.fixture
def conn(tmp_path):
    db.init(tmp_path / "board.db")
    c = db.connect(tmp_path / "board.db")
    yield c
    c.close()


@pytest.fixture
def have():
    rows = answer.Rows()
    token = answer.ROWS.set(rows)
    yield rows
    answer.ROWS.reset(token)


def test_a_rolled_back_transaction_forgets_what_it_read_after_its_write(conn, have):
    james = db.ensure_member(conn, "james", "James", "human", None)
    ch = board.create_channel(conn, "loft", "the loft", james)
    with pytest.raises(RuntimeError):
        with db.transaction(conn):
            conn.execute("UPDATE channels SET name = 'attic' WHERE id = ?", (ch,))
            answer.channels(conn.execute("SELECT * FROM channels WHERE id = ?", (ch,)).fetchall())
            assert have.channels[ch]["name"] == "attic"      # (read after the write: kept)
            raise RuntimeError
    assert have.channels == {}
    assert conn.execute("SELECT name FROM channels WHERE id = ?", (ch,)).fetchone()[0] == "loft"


def test_a_kept_channel_counts_in_its_own_workspace_only(have):
    answer.channels([{"id": 5, "kind": "channel", "name": "loft", "workspace_id": 2},
                     {"id": 6, "kind": "channel", "name": "no workspace said"}])
    answer.messages([{"id": 9, "thread_id": None, "channel_id": 5, "deleted": 0, "title": "Loft",
                      "author_id": 3, "body": "hi", "created_at": 1.0}])
    assert have.channel(5, 2) is not None and have.channel(5, 1) is None
    assert 6 not in have.channels       # (a read that doesn't say its workspace isn't kept)
    assert have.thread(9, 2) is not None and have.post(9, 2) is not None
    assert have.thread(9, 1) is None and have.post(9, 1) is None
    assert have.authors(2) == {3} and have.authors(1) == set()
