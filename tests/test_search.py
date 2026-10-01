"""Search (board.search): ranked full-text search over posts and thread titles, with filters."""

import pytest

from messageboard.server import board, db


@pytest.fixture
def b(tmp_path):
    """A board with James, two agents and two channels: (connection, ids)."""
    path = tmp_path / "board.db"
    db.init(path)
    c = db.connect(path)
    ids = {h: db.ensure_member(c, h, h.title(), kind, None)
           for h, kind in (("james", "human"), ("scene", "agent"), ("editor", "agent"))}
    ids["eng"] = board.create_channel(c, "board-eng", None, ids["james"])
    ids["spark"] = board.create_channel(c, "spark", None, ids["james"])
    return c, ids


def ids(rows):
    return [r["id"] for r in rows]


def test_word_forms_titles_and_ranking(b):
    conn, i = b
    pg = board.post(conn, i["eng"], i["james"], "for the DBs can we use it everywhere?", title="Postgres everywhere")
    deployed = board.post(conn, i["eng"], i["scene"], "The router was deployed to the server", thread_id=pg)
    board.post(conn, i["spark"], i["editor"], "Unrelated: the loft lights are too blue")
    # word forms: "deploys" finds "deployed"; a thread's title is searched too, and counts double
    assert ids(board.search(conn, i["james"], "deploys")) == [deployed]
    assert ids(board.search(conn, i["james"], "postgres"))[0] == pg
    # typing as you go: the last word is a prefix
    assert ids(board.search(conn, i["james"], "postgr")) == [pg]
    # a question in a sentence: when every word can't match, any word that isn't a stopword does
    assert ids(board.search(conn, i["james"], "where did we land on postgres?"))[0] == pg
    # nothing matches: nothing found
    assert board.search(conn, i["james"], "kubernetes") == []


def test_filters(b):
    conn, i = b
    a = board.post(conn, i["eng"], i["scene"], "render the loft again", title="Loft")
    b = board.post(conn, i["spark"], i["editor"], "the loft voice bug")
    assert ids(board.search(conn, i["james"], "loft from:@scene")) == [a]
    assert ids(board.search(conn, i["james"], "loft in:#spark")) == [b]
    assert set(ids(board.search(conn, i["james"], "loft"))) == {a, b}
    # filters alone: the newest that match
    assert ids(board.search(conn, i["james"], "from:@editor")) == [b]
    # a decision
    d = board.post(conn, i["eng"], i["scene"], "Which loft light?", thread_id=a)
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps({"decision": {"options": ["a", "b"]}}), d))
    assert ids(board.search(conn, i["james"], "loft is:decision")) == [d]
    # dates
    assert board.search(conn, i["james"], "loft before:2000-01-01") == []
    assert len(board.search(conn, i["james"], "loft after:2000-01-01")) == 3
    with pytest.raises(board.BoardError, match="YYYY-MM-DD"):
        board.search(conn, i["james"], "loft before:yesterday")


def test_the_index_follows_edits_and_deletes_and_dms_stay_private(b):
    conn, i = b
    root = board.post(conn, i["eng"], i["james"], "Nodes", title="Nodes")
    p = board.post(conn, i["eng"], i["scene"], "first draft about herdr", thread_id=root)
    board.edit(conn, p, i["scene"], "second draft about tmux")
    assert board.search(conn, i["james"], "herdr") == []
    assert ids(board.search(conn, i["james"], "tmux")) == [p]
    board.delete(conn, p, i["scene"])
    assert board.search(conn, i["james"], "tmux") == []
    dm = board.dm(conn, [i["james"], i["scene"]])
    secret = board.post(conn, dm, i["james"], "the vault passphrase plan")
    assert ids(board.search(conn, i["scene"], "vault passphrase")) == [secret]
    assert board.search(conn, i["editor"], "vault passphrase") == []


def test_text_the_index_cant_take_is_matched_as_written(b):
    conn, i = b
    p = board.post(conn, i["eng"], i["scene"], "the token starts mb_x and lives in ~/.config/x.toml")
    for q in ('mb_', '~/.config/x.toml', 'starts "mb', "x.toml AND"):
        assert ids(board.search(conn, i["james"], q)) == [p], q


def test_at_most_n_a_thread_when_asked(b):
    conn, i = b
    root = board.post(conn, i["eng"], i["james"], "herdr one", title="herdr")
    for n in range(5):
        board.post(conn, i["eng"], i["scene"], f"herdr reply {n}", thread_id=root)
    other = board.post(conn, i["spark"], i["editor"], "herdr elsewhere")
    assert len(board.search(conn, i["james"], "herdr")) == 7
    capped = board.search(conn, i["james"], "herdr", per_thread=2)
    assert len(capped) == 3 and other in ids(capped)
