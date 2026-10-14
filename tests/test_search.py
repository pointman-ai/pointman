"""Search (board.search): BM25 over posts and their threads' titles (the words index), with filters; and
search.search, which adds meaning for a question."""

import time

import httpx
import pytest

from messageboard.server import board, db, search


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
    # word forms: "deploys" finds "deployed"; a thread's title is in every post of it (as the bench has it)
    assert ids(board.search(conn, i["james"], "deploys")) == [deployed]
    assert set(ids(board.search(conn, i["james"], "postgres"))) == {pg, deployed}
    # BM25: the post with the rarer word, and more of it, first
    assert ids(board.search(conn, i["james"], "postgres everywhere DBs"))[0] == pg
    # typing as you go: a word the index doesn't have is the start of one
    assert set(ids(board.search(conn, i["james"], "postgr"))) == {pg, deployed}
    # a question in a sentence: stopwords don't count
    assert ids(board.search(conn, i["james"], "where did we land on the router?")) == [deployed]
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


class FakeService:
    """The search service, as core sees it: answers with a fixed ranking, records what it's sent."""

    def __init__(self, ranking=(), fail=False):
        self.ranking, self.fail, self.asked, self.upserts, self.deletes = list(ranking), fail, [], [], []

    def search(self, q, channel_ids, limit, author_id=None, after=None, before=None):
        if self.fail:
            raise httpx.ConnectError("down")
        self.asked.append({"q": q, "channels": channel_ids, "author": author_id, "after": after, "before": before})
        return self.ranking

    def upsert(self, docs):
        if self.fail:
            raise httpx.ConnectError("down")
        self.upserts.extend(docs)

    def delete(self, ids):
        self.deletes.extend(ids)


def test_meaning_only_for_a_question_fused_and_checked_again(b, monkeypatch):
    monkeypatch.setenv("MB_SEARCH_RECENCY", "0")
    conn, i = b
    words = board.post(conn, i["eng"], i["scene"], "the upload stalled on HTTP/2")
    meaning = board.post(conn, i["eng"], i["editor"], "pasted screenshots hung before sending")
    dm = board.dm(conn, [i["scene"], i["editor"]])
    private = board.post(conn, dm, i["scene"], "a private note about uploads")
    svc = FakeService(ranking=[meaning, private])
    # typed words: words alone, and the service isn't asked (MorpheusBench's board searches)
    assert ids(search.search(conn, i["james"], "uploads hang", 10, svc)) == [words] and svc.asked == []
    # a question: meaning too, fused alike; the DM the service returned is dropped
    found = ids(search.search(conn, i["james"], "why did uploads hang", 10, svc))
    assert set(found) == {meaning, words} and private not in found
    assert svc.asked[0]["channels"] == search.visible_channels(conn, i["james"])
    # found both ways beats either alone
    svc.ranking = [meaning, private, words]
    assert ids(search.search(conn, i["james"], "why did uploads hang", 10, svc)) == [words, meaning]
    # filters go to the service, and come back checked: from: an author, before:/after: dates
    search.search(conn, i["james"], "why uploads from:@editor after:2000-01-01", 10, svc)
    assert svc.asked[-1]["author"] == i["editor"] and svc.asked[-1]["after"] is not None
    assert ids(search.search(conn, i["james"], "why uploads from:@editor", 10, svc)) == [meaning]
    # a number: words only
    assert ids(search.search(conn, i["james"], str(words), 10, svc))[0] == words
    # the service down: words alone, no error; without a service: words alone
    assert ids(search.search(conn, i["james"], "why upload", 10, FakeService(fail=True))) == [words]
    assert ids(search.search(conn, i["james"], "why upload", 10, None)) == [words]


def test_a_number_brings_its_post_first_whatever_its_age(b, monkeypatch):
    monkeypatch.setenv("MB_SEARCH_RECENCY", "0.05")
    conn, i = b
    old = board.post(conn, i["eng"], i["james"], "The memory plan", title="Memory")
    conn.execute("UPDATE messages SET created_at = created_at - 30 * 86400 WHERE id = ?", (old,))
    newer = board.post(conn, i["eng"], i["scene"], f"see thread {old} for the plan")
    assert ids(search.search(conn, i["james"], f"thread {old}", 10))[:2] == [old, newer]


def test_a_rebuild_sends_the_newest_first(b):
    conn, i = b
    posts = [board.post(conn, i["eng"], i["james"], f"post {n}", title=f"T{n}") for n in range(5)]
    conn.execute("DELETE FROM search_outbox")
    search.rebuild(conn)                  # every post queued at the same time
    svc = FakeService()
    search.drain(conn, svc, batch=2)
    assert [d["id"] for d in svc.upserts] == sorted(posts, reverse=True)[:2]


def test_newer_posts_a_little_higher(b, monkeypatch):
    conn, i = b
    old = board.post(conn, i["eng"], i["scene"], "the router is off")
    new = board.post(conn, i["eng"], i["scene"], "the router is off")
    conn.execute("UPDATE messages SET created_at = created_at - 30 * 86400 WHERE id = ?", (new,))
    monkeypatch.setenv("MB_SEARCH_RECENCY", "0")
    assert ids(search.search(conn, i["james"], "router", 10)) == [new, old]       # a tie: the higher id
    monkeypatch.setenv("MB_SEARCH_RECENCY", "0.05")
    assert ids(search.search(conn, i["james"], "router", 10)) == [old, new]       # 30 days older: lower


def test_the_outbox_keeps_the_service_current(b):
    conn, i = b
    conn.execute("DELETE FROM search_outbox")
    root = board.post(conn, i["eng"], i["james"], "first", title="Nodes")
    reply = board.post(conn, i["eng"], i["scene"], "herdr is fine", thread_id=root)
    svc = FakeService()
    assert search.drain(conn, svc) == 2
    # each as MorpheusBench embedded it: channel and thread, then id, time, author (an agent marked) and words
    when = lambda pid: time.strftime("%Y-%m-%dT%H:%MZ", time.gmtime(board.message(conn, pid)["created_at"]))
    assert [(d["id"], d["text"]) for d in svc.upserts] == [
        (root, f"#board-eng › Nodes\n[{root}] {when(root)} @james: first"),
        (reply, f"#board-eng › Nodes\n[{reply}] {when(reply)} @scene (agent): herdr is fine")]
    assert search.drain(conn, svc) == 0
    # an edit, a renamed thread (its replies carry the title), a delete
    board.edit(conn, reply, i["scene"], "herdr is the backend")
    conn.execute("UPDATE messages SET title = 'Nodes and herdr' WHERE id = ?", (root,))
    board.delete(conn, root, i["james"])
    svc = FakeService()
    search.drain(conn, svc)
    assert [(d["id"], d["text"].split("\n")[0]) for d in svc.upserts] == [(reply, "#board-eng › Nodes and herdr")]
    assert svc.deletes == [root]
    # the service down: the posts stay queued for the next try
    board.post(conn, i["eng"], i["scene"], "one more", thread_id=reply)
    with pytest.raises(httpx.ConnectError):
        search.drain(conn, FakeService(fail=True))
    assert conn.execute("SELECT COUNT(*) FROM search_outbox").fetchone()[0] == 1
    # a rebuild queues everything
    assert search.rebuild(conn) == conn.execute("SELECT COUNT(*) FROM messages").fetchone()[0]
